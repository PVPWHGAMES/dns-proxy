//! 系统 DNS 接管
//!
//! 把本机各在用网卡的 DNS 指向本地代理，并在停止或退出时精确还原。
//!
//! 这个模块会改动系统网络配置，还原失败会让整机域名解析失效，因此：
//! - 接管前先把原始配置落盘（`%APPDATA%\dns-proxy\dns-takeover.json`）
//! - 进程异常退出后，下次启动会先读该文件还原，避免残留
//! - IPv4 区分「静态配置」与「DHCP 自动下发」，还原时分别用原地址与重置，
//!   不能一律重置为 DHCP —— 那会抹掉用户手工配置的 DNS
//!
//! 所有 PowerShell 交互都走临时文件而不是命令行参数或 stdout：
//! 网卡别名可能含中文、空格与括号，命令行拼接容易被 quoting 破坏，
//! 控制台编码也可能把中文别名写坏。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use tracing::{info, warn};

/// 接管后指向的本地代理地址
const LOCAL_V4: &str = "127.0.0.1";
const LOCAL_V6: &str = "::1";

/// 单个网卡的原始 DNS 配置
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdapterDns {
    pub if_index: u32,
    pub alias: String,
    /// None 表示 DNS 由 DHCP/RA 自动下发；Some 表示静态配置的服务器列表
    pub v4: Option<Vec<String>>,
    /// 原始 IPv6 DNS 列表（仅用于展示与判断是否曾配置）
    pub v6: Vec<String>,
}

impl AdapterDns {
    /// 网卡当前 DNS 是否指向本机代理
    ///
    /// 快照存的是「原始配置」，一旦把 127.0.0.1 / ::1 当成原始值存进去，
    /// 之后还原也只会把本机代理地址写回网卡，整机解析再也回不来，
    /// 所以采集阶段必须先识别出这种残留接管。
    fn points_at_local_proxy(&self) -> bool {
        self.v4.iter().flatten().any(|server| server == LOCAL_V4)
            || self.v6.iter().any(|server| server == LOCAL_V6)
    }
}

/// 一次接管前的系统 DNS 快照
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DnsSnapshot {
    pub taken_at: String,
    pub adapters: Vec<AdapterDns>,
    #[serde(default)]
    adapter_ids: std::collections::BTreeMap<u32, String>,
}

impl DnsSnapshot {
    /// 摘要，供界面展示
    pub fn summary(&self) -> String {
        self.adapters
            .iter()
            .map(|adapter| {
                let original = match &adapter.v4 {
                    Some(servers) => servers.join(","),
                    None => "自动获取".to_string(),
                };
                format!("{} ({})", adapter.alias, original)
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// 待还原快照的落盘位置
pub fn pending_path() -> PathBuf {
    crate::config::AppConfig::config_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("dns-takeover.json")
}

/// 运行 PowerShell，返回其标准输出
fn run_powershell(script: &str) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("启动 PowerShell 失败: {}", e))?;

    if !output.status.success() {
        return Err(format!(
            "PowerShell 执行失败（退出码 {:?}）: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }

    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// 一次调用用的临时文件路径
fn temp_file(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("dns-proxy-{}-{}", std::process::id(), name))
}

/// 读取 PowerShell 用 UTF8 写出的 JSON 文件
fn read_json_file(path: &Path) -> Result<serde_json::Value, String> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("读取 {} 失败: {}", path.display(), e))?;
    let _ = std::fs::remove_file(path);
    serde_json::from_str(content.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("解析结果失败: {}（原始内容: {}）", e, content))
}

/// 把可能是单个对象或数组的 JSON 值统一成数组
///
/// PowerShell 的 ConvertTo-Json 会把单元素数组塌缩成对象，必须在此兼容。
fn as_array(value: serde_json::Value) -> Vec<serde_json::Value> {
    match value {
        serde_json::Value::Array(items) => items,
        serde_json::Value::Null => Vec::new(),
        other => vec![other],
    }
}

/// 按逗号切分 PowerShell 传来的服务器列表
fn split_servers(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

/// 解析 PowerShell 采集的网卡列表。
///
/// 网卡发现以 Win32_NetworkAdapterConfiguration 的 IPEnabled 为准；
/// Get-NetAdapter 和 DnsClient 模块在精简系统或部分 Windows 版本中可能缺失，
/// 不能把它们当成网卡存在的前置条件。
fn parse_adapters(value: serde_json::Value) -> Result<Vec<AdapterDns>, String> {
    let raw_adapters = value
        .get("adapters")
        .cloned()
        .ok_or_else(|| "采集结果缺少 adapters 字段".to_string())?;

    let mut adapters = Vec::new();
    for item in as_array(raw_adapters) {
        let if_index = item
            .get("if_index")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| "采集结果缺少 if_index".to_string())? as u32;
        let alias = item
            .get("alias")
            .and_then(|v| v.as_str())
            .filter(|alias| !alias.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("接口 {}", if_index));
        let v4_auto = item
            .get("v4_auto")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let v4_raw = item.get("v4").and_then(|v| v.as_str()).unwrap_or_default();
        let v6_raw = item.get("v6").and_then(|v| v.as_str()).unwrap_or_default();

        let configured_servers = split_servers(v4_raw);
        adapters.push(AdapterDns {
            if_index,
            alias,
            v4: if v4_auto {
                None
            } else {
                Some(
                    configured_servers
                        .iter()
                        .filter(|server| !server.contains(':'))
                        .cloned()
                        .collect(),
                )
            },
            v6: split_servers(v6_raw),
        });
    }

    Ok(adapters)
}

/// 把仍指向本机代理的网卡按「没有原始记录」处理，返回被处理的网卡名
///
/// 拓扑变更（例如移除 Hyper-V 虚拟网卡）会让 `127.0.0.1` 继承到新的物理网卡上，
/// 而快照里记录的旧接口索引已经不存在，程序无法得知该网卡的真实原始 DNS。
/// 此时若把本机代理地址原样存成「原始配置」，退出还原只会再把代理地址写回去。
/// 因此剥离代理地址：还有其它服务器就保留，否则退回自动获取。
fn normalize_residual(adapters: &mut [AdapterDns]) -> Vec<String> {
    let mut normalized = Vec::new();

    for adapter in adapters.iter_mut() {
        if !adapter.points_at_local_proxy() {
            continue;
        }

        normalized.push(adapter.alias.clone());

        let remaining: Vec<String> = adapter
            .v4
            .take()
            .unwrap_or_default()
            .into_iter()
            .filter(|server| server != LOCAL_V4)
            .collect();
        adapter.v4 = if remaining.is_empty() {
            None
        } else {
            Some(remaining)
        };
        adapter.v6.retain(|server| server != LOCAL_V6);
    }

    normalized
}

/// 采集当前在用网卡的 DNS 配置
pub fn capture() -> Result<DnsSnapshot, String> {
    let out = temp_file("capture.json");
    let _ = std::fs::remove_file(&out);
    let out_literal = out.to_string_lossy().replace('\'', "''");

    let script = format!(
        r#"
$ErrorActionPreference = 'Stop'
# 只用 Win32_NetworkAdapterConfiguration 判断在用网卡：
# - 不依赖 Get-NetAdapter / DnsClient 模块，兼容精简系统与旧版 Windows；
# - 不再按 InterfaceIndex 与另一张 WMI 表关联，该字段在部分机器上为 NULL，
#   一旦关联失败会把所有网卡一起筛掉，表现为「获取不到网卡」。
# IPEnabled 只代表协议已启用，断开的 Wi-Fi/VPN 同样为 true；因此再用可路由
# IPv4 或默认网关确认网卡确实在用，避免断开网卡残留的 127.0.0.1 阻断保存。
$items = @()
Get-CimInstance Win32_NetworkAdapterConfiguration -Filter 'IPEnabled=True' -ErrorAction Stop | ForEach-Object {{
  $i = [int]$_.InterfaceIndex
  if ($i -le 0) {{ return }}
  $ipv4 = @($_.IPAddress | Where-Object {{ $_ -match '^\d{{1,3}}(\.\d{{1,3}}){{3}}$' -and $_ -notlike '169.254.*' }})
  $gateway = @($_.DefaultIPGateway | Where-Object {{ -not [string]::IsNullOrWhiteSpace([string]$_) }})
  # 纯 IPv6 网络没有 IPv4 地址，此时按默认网关判断仍算在用。
  if ($ipv4.Count -eq 0 -and $gateway.Count -eq 0) {{ return }}
  $raw = $_.DNSServerSearchOrder
  $staticV4 = (Get-ItemProperty -LiteralPath ('HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\' + $_.SettingID) -ErrorAction Stop).NameServer
  $alias = if ([string]::IsNullOrWhiteSpace([string]$_.Description)) {{ "接口 $i" }} else {{ [string]$_.Description }}
  $items += [pscustomobject]@{{
    if_index = $i
    alias    = $alias
    adapter_id = [string]$_.SettingID
    v4_auto  = [string]::IsNullOrWhiteSpace([string]$staticV4)
    v4       = (([string]$staticV4 -split '[,\s]+') -join ',')
    # WMI 的 DNSServerSearchOrder 同时包含 IPv4/IPv6；IPv6 配置只用于残留检测。
    v6       = if ($null -eq $raw) {{ '' }} else {{ (@($raw | Where-Object {{ $_ -like '*:*' }}) -join ',') }}
  }}
}}
@{{ adapters = @($items) }} | ConvertTo-Json -Compress -Depth 5 | Set-Content -Path '{out}' -Encoding UTF8
"#,
        out = out_literal
    );

    run_powershell(&script)?;
    let value = read_json_file(&out)?;

    let adapter_ids = as_array(value["adapters"].clone())
        .into_iter()
        .filter_map(|item| {
            let index = u32::try_from(item["if_index"].as_u64()?).ok()?;
            let id = item["adapter_id"].as_str()?;
            (!id.is_empty()).then(|| (index, id.to_owned()))
        })
        .collect();
    let mut adapters = parse_adapters(value)?;

    // 仍指向本机代理的网卡：走到这里说明内存与落盘都没有可用的还原记录
    // （网卡被删除后重建、新网卡继承了旧地址等），已经拿不到真实的原始 DNS。
    // 既不能把 127.0.0.1 当成原始值存下来，也不能把用户永久卡在无法接管的状态，
    // 因此按「自动获取」记录，退出时重置为自动获取。
    let inherited = normalize_residual(&mut adapters);
    if !inherited.is_empty() {
        warn!(
            adapters = %inherited.join("、"),
            "网卡 DNS 仍指向本机代理且没有可还原记录，已按自动获取处理"
        );
    }

    info!(
        count = adapters.len(),
        detail = %DnsSnapshot {
            taken_at: String::new(),
            adapters: adapters.clone(),
            adapter_ids: Default::default(),
        }
        .summary(),
        "已采集系统 DNS 配置"
    );

    Ok(DnsSnapshot {
        taken_at: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        adapters,
        adapter_ids,
    })
}

/// 执行一份计划脚本，返回失败信息
fn run_plan_script(plan: &DnsSnapshot, body: &str) -> Result<(), String> {
    let plan_file = temp_file("plan.json");
    let result_file = temp_file("result.json");
    let _ = std::fs::remove_file(&result_file);

    let adapters: Vec<_> = plan.adapters.iter().map(|adapter| serde_json::json!({
        "if_index": adapter.if_index,
        "alias": adapter.alias,
        "v4_auto": adapter.v4.is_none(),
        "v4": adapter.v4.as_deref().unwrap_or_default().join(","),
    })).collect();
    let plan_json = serde_json::json!({"adapters": adapters, "adapter_ids": plan.adapter_ids}).to_string();
    std::fs::write(&plan_file, plan_json).map_err(|e| format!("写入计划失败: {}", e))?;

    let script = format!(
        r#"
$ErrorActionPreference = 'Stop'
$plan = Get-Content -LiteralPath '{plan}' -Raw -Encoding UTF8 | ConvertFrom-Json
$ok = 0
$fail = 0
$skipped = @()
$msgs = @()
{body}
@{{
  ok = $ok
  fail = $fail
  skipped = @($skipped)
  messages = @($msgs)
}} | ConvertTo-Json -Compress -Depth 4 | Set-Content -Path '{result}' -Encoding UTF8
"#,
        plan = plan_file.to_string_lossy().replace('\'', "''"),
        result = result_file.to_string_lossy().replace('\'', "''"),
        body = body
    );

    let outcome = run_powershell(&script);
    let _ = std::fs::remove_file(&plan_file);

    // 脚本自身失败时也要把结果文件清掉，避免残留影响下一次读取
    let value = match outcome {
        Ok(_) => read_json_file(&result_file)?,
        Err(e) => {
            let _ = std::fs::remove_file(&result_file);
            return Err(e);
        }
    };

    let fail = value.get("fail").and_then(|v| v.as_u64()).unwrap_or(0);
    let messages: Vec<String> = value
        .get("messages")
        .cloned()
        .map(as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|item| item.as_str().map(str::to_string))
        .collect();

    // 已消失的网卡（索引对不上）只记录、不算失败：否则快照永远清不掉，接管被卡死
    let skipped: Vec<String> = value
        .get("skipped")
        .cloned()
        .map(as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|item| item.as_str().map(str::to_string))
        .collect();
    if !skipped.is_empty() {
        info!(
            count = skipped.len(),
            detail = %skipped.join(" ;; "),
            "计划中的网卡已不存在，还原时已跳过"
        );
    }

    if fail > 0 || !messages.is_empty() {
        return Err(format!("{} 项操作失败: {}", fail, messages.join(" ;; ")));
    }

    Ok(())
}

/// 把各网卡 DNS 指向本地代理
pub fn takeover(snapshot: &DnsSnapshot) -> Result<(), String> {
    if snapshot.adapters.is_empty() {
        return Err("没有可接管的在用网卡".to_string());
    }

    let body = format!(
        r#"
foreach ($a in @($plan.adapters)) {{
  $i = [int]$a.if_index
  $expected = [string]$plan.adapter_ids.PSObject.Properties[[string]$i].Value
  $adapter = Get-CimInstance Win32_NetworkAdapterConfiguration -Filter "InterfaceIndex = $i" -ErrorAction Stop
  if (!$expected -or [string]$adapter.SettingID -ne $expected) {{
    $fail++
    $msgs += "网卡身份无法验证: $i"
    continue
  }}
  try {{
    $dns = Get-DnsClientServerAddress -InterfaceIndex $i -AddressFamily IPv4 -ErrorAction Stop
    Set-DnsClientServerAddress -InputObject $dns -ServerAddresses @('{v4}') -ErrorAction Stop
    $ok++
  }} catch {{
    $fail++
    $msgs += ("index " + $i + ": " + $_.Exception.Message)
  }}
}}
"#,
        v4 = LOCAL_V4,
    );

    run_plan_script(snapshot, &body)
}

/// 按快照还原各网卡 DNS
fn restore_script() -> &'static str {
    r#"
# 网卡可能已被删除（例如移除了 Hyper-V 虚拟网卡）：跳过而不是算作失败，
# 否则一个消失的索引会让整份快照永远清不掉，后续接管被永久阻断。
$existing = @{}
try {
  Get-CimInstance Win32_NetworkAdapterConfiguration -ErrorAction Stop | ForEach-Object {
    $existing[[int]$_.InterfaceIndex] = $_
  }
} catch {
  $fail++
  $msgs += ("读取网卡列表失败: " + $_.Exception.Message)
}
foreach ($a in @($plan.adapters)) {
  $index = [int]$a.if_index
  if (-not $existing.ContainsKey($index)) {
    $skipped += "index $index ($($a.alias))"
    continue
  }
  $adapter = $existing[$index]
  $expected = [string]$plan.adapter_ids.PSObject.Properties[[string]$index].Value
  if ($expected -and [string]$adapter.SettingID -ne $expected) {
    $skipped += "index $index (网卡已替换)"
    continue
  }
  try {
    $dns = Get-DnsClientServerAddress -InterfaceIndex $index -AddressFamily IPv4 -ErrorAction Stop
    $current = @($dns.ServerAddresses | Where-Object { $_ })
    if ($current.Count -ne 1 -or $current[0] -ne '127.0.0.1') {
      $skipped += "index $index (DNS 已变化)"
      continue
    }
    if ($a.v4_auto) {
      Set-DnsClientServerAddress -InputObject $dns -ResetServerAddresses -ErrorAction Stop
    } else {
      $servers = @($a.v4 -split ',' | Where-Object { $_ -ne '' })
      if ($servers.Count -eq 0) { throw '恢复快照缺少原静态 DNS' }
      Set-DnsClientServerAddress -InputObject $dns -ServerAddresses $servers -ErrorAction Stop
    }
    $ok++
  } catch {
    $fail++
    $msgs += "IPv4 $($a.if_index): $($_.Exception.Message)"
  }

}
"#
}

pub fn restore(snapshot: &DnsSnapshot) -> Result<(), String> {
    run_plan_script(snapshot, restore_script())
}

/// 落盘待还原快照，供异常退出后自愈
pub fn save_pending(snapshot: &DnsSnapshot) -> Result<(), String> {
    let path = pending_path();
    let json =
        serde_json::to_string_pretty(snapshot).map_err(|e| format!("序列化快照失败: {}", e))?;
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| format!("创建 DNS 恢复快照 {} 失败：{error}", path.display()))?;
    file.write_all(json.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("写入 DNS 恢复快照 {} 失败：{error}", path.display()))
}

/// 读取待还原快照
pub fn load_pending() -> Result<Option<DnsSnapshot>, String> {
    let path = pending_path();
    let content = match std::fs::read_to_string(&path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("读取 DNS 恢复快照 {} 失败：{error}", path.display())),
    };
    serde_json::from_str(&content)
        .map(Some)
        .map_err(|error| format!("DNS 恢复快照 {} 无法解析：{error}", path.display()))
}

/// 清除待还原快照
fn clear_pending() -> Result<(), String> {
    match std::fs::remove_file(pending_path()) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("清理 DNS 恢复快照失败：{error}")),
    }
}

pub struct Watchdog(std::process::Child);

impl Watchdog {
    pub fn start() -> Result<Self, String> {
        use std::io::{BufRead, BufReader};
        use std::process::Stdio;
        let mut child = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
            .args(["--dns-watchdog", &std::process::id().to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("启动 DNS 恢复进程失败：{e}"))?;
        use std::io::Write;
        child.stdin.as_mut().ok_or("恢复进程输入不可用")?
            .write_all(b"\x01").map_err(|e| format!("恢复进程握手失败：{e}"))?;
        let mut output = BufReader::new(child.stdout.take().ok_or("恢复进程输出不可用")?);
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            if output.read_line(&mut line).is_ok() {
                let _ = sender.send(line);
            }
        });
        match receiver.recv_timeout(std::time::Duration::from_secs(30)) {
            Ok(line) if line.trim() == "ready" => Ok(Self(child)),
            Ok(line) if !line.trim().is_empty() => Err(line.trim().to_owned()),
            _ => Err("DNS 恢复进程未确认接管，请检查恢复快照与网卡状态".to_owned()),
        }
    }

    pub fn restore(&mut self) -> Result<(), String> {
        drop(self.0.stdin.take());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            if let Some(status) = self.0.try_wait().map_err(|e| e.to_string())? {
                return if status.success() { Ok(()) } else { Err("恢复进程未完成还原，已保留快照".into()) };
            }
            if std::time::Instant::now() >= deadline {
                return Err("恢复进程仍在处理，请稍后重试".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

fn lock_recovery() -> Result<std::fs::File, String> {
    let path = pending_path().with_extension("lock");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false)
        .open(path).map_err(|e| e.to_string())?;
    file.try_lock().map_err(|e| format!("另一个 DNS 进程正在接管或恢复：{e:?}"))?;
    Ok(file)
}

fn wait_for_parent(pid: u32) -> Result<windows::Win32::Foundation::HANDLE, String> {
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
    unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }.map_err(|e| e.to_string())
}

pub fn watchdog_main() -> i32 {
    use std::io::{Read, Write};
    use windows::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::WaitForSingleObject;

    let result = (|| -> Result<(), String> {
        let pid = std::env::args().nth(2).and_then(|s| s.parse::<u32>().ok()).ok_or("缺少主进程标识")?;
        let parent = wait_for_parent(pid)?;
        let _parent_guard = scope_handle::Owned(parent);
        let mut byte = [0];
        std::io::stdin().read_exact(&mut byte).map_err(|e| format!("未收到主进程握手：{e}"))?;
        if byte != [1] {
            return Err("恢复进程握手无效".into());
        }
        let (stop, stopped) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut byte = [0];
            let _ = std::io::stdin().read(&mut byte);
            let _ = stop.send(());
        });
        let _lock = lock_recovery()?;
        recover_pending_locked()?;
        let snapshot = capture()?;
        if stopped.try_recv().is_ok() || unsafe { WaitForSingleObject(parent, 0) } != WAIT_TIMEOUT {
            return Err("主进程已退出，未接管 DNS".into());
        }
        save_pending(&snapshot)?;
        if let Err(error) = takeover(&snapshot) {
            return match recover_pending_locked() {
                Ok(()) => Err(error),
                Err(restore) => Err(format!("接管失败：{error}；恢复失败：{restore}")),
            };
        }
        let _ = writeln!(std::io::stdout(), "ready");
        loop {
            if !matches!(stopped.recv_timeout(std::time::Duration::from_millis(100)), Err(std::sync::mpsc::RecvTimeoutError::Timeout)) {
                break;
            }
            if unsafe { WaitForSingleObject(parent, 0) } == WAIT_OBJECT_0 {
                break;
            }
        }
        recover_pending_locked()
    })();
    return match result {
        Ok(()) => 0,
        Err(error) => {
            let _ = writeln!(std::io::stdout(), "{}", error.replace(['\r', '\n'], " "));
            1
        }
    };

    mod scope_handle {
        use windows::Win32::Foundation::CloseHandle;
        pub struct Owned(pub windows::Win32::Foundation::HANDLE);
        impl Drop for Owned {
            fn drop(&mut self) { let _ = unsafe { CloseHandle(self.0) }; }
        }
    }
}

/// 启动时自愈：上次异常退出留下的快照先还原掉
///
/// 否则网卡 DNS 会一直停在 127.0.0.1，而代理进程已经不在，整机解析全废。
/// 还原失败时保留快照并返回错误，由调用方决定是否继续接管。
pub fn recover_pending() -> Result<(), String> {
    let _lock = lock_recovery()?;
    recover_pending_locked()
}

fn recover_pending_locked() -> Result<(), String> {
    let Some(snapshot) = load_pending()? else {
        return Ok(());
    };

    warn!(
        taken_at = %snapshot.taken_at,
        detail = %snapshot.summary(),
        "发现上次未还原的 DNS 接管记录，正在恢复"
    );

    match restore(&snapshot) {
        Ok(()) => {
            clear_pending()?;
            info!("上次的 DNS 接管已恢复");
            Ok(())
        }
        Err(error) => {
            warn!(%error, "恢复上次 DNS 接管失败，将保留快照以便重试");
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot_with(adapters: Vec<AdapterDns>) -> DnsSnapshot {
        DnsSnapshot {
            taken_at: "2026-01-01 00:00:00".to_string(),
            adapters,
            adapter_ids: Default::default(),
        }
    }

    #[test]
    fn watchdog_handle_observes_forced_exit_of_test_process() {
        use std::process::Stdio;
        use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows::Win32::System::Threading::WaitForSingleObject;

        let mut child = Command::new("cmd.exe")
            .args(["/d", "/c", "pause"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let handle = wait_for_parent(child.id()).unwrap();
        let before = unsafe { WaitForSingleObject(handle, 0) };
        child.kill().unwrap();
        let after = unsafe { WaitForSingleObject(handle, 5000) };
        let _ = child.wait();
        unsafe { CloseHandle(handle) }.unwrap();
        assert_eq!(before, WAIT_TIMEOUT);
        assert_eq!(after, WAIT_OBJECT_0);
    }

    #[test]
    fn recovery_preserves_changed_dns_and_reused_adapter_index() {
        let mut snapshot = snapshot_with((1..=5).map(|if_index| AdapterDns {
            if_index,
            alias: format!("测试网卡 {if_index}"),
            v4: (if_index != 2).then(|| vec!["192.168.0.1".into(), "192.168.0.2".into()]),
            v6: Vec::new(),
        }).collect());
        snapshot.adapter_ids = (1..=5).map(|i| (i, format!("adapter-{i}"))).collect();
        let stubs = r#"
$writes = [System.Collections.Generic.List[string]]::new()
function Get-CimInstance {
  param($ClassName, $ErrorAction)
  foreach ($i in 1..4) {
    $id = if ($i -eq 4) { 'replacement' } else { "adapter-$i" }
    [pscustomobject]@{ InterfaceIndex = $i; SettingID = $id }
  }
}
function Get-DnsClientServerAddress {
  param($InterfaceIndex, $AddressFamily, $ErrorAction)
  $addresses = if ($InterfaceIndex -eq 3) { @('127.0.0.1', '9.9.9.9') } else { @('127.0.0.1') }
  [pscustomobject]@{ Index = $InterfaceIndex; ServerAddresses = $addresses }
}
function Set-DnsClientServerAddress {
  param($InputObject, $ServerAddresses, [switch]$ResetServerAddresses, $ErrorAction)
  $writes.Add("$($InputObject.Index):$($ResetServerAddresses.IsPresent):$($ServerAddresses -join ',')")
}
"#;
        let assertions = r#"
if ($fail -ne 0 -or ($writes -join ';') -ne '1:False:192.168.0.1,192.168.0.2;2:True:') {
  throw "恢复计划写入了错误的网卡或地址: $($writes -join ';')；$($msgs -join ';')"
}
"#;
        run_plan_script(&snapshot, &format!("{stubs}\n{}\n{assertions}", restore_script())).unwrap();
    }

    #[test]
    fn single_element_json_array_is_normalized() {
        // PowerShell 的 ConvertTo-Json 会把单元素数组塌缩成对象
        let single = serde_json::json!({ "if_index": 4 });
        assert_eq!(as_array(single).len(), 1);

        let many = serde_json::json!([{ "if_index": 4 }, { "if_index": 20 }]);
        assert_eq!(as_array(many).len(), 2);

        assert!(as_array(serde_json::Value::Null).is_empty());
    }

    #[test]
    fn split_servers_ignores_empty_entries() {
        assert_eq!(split_servers(""), Vec::<String>::new());
        assert_eq!(
            split_servers("223.5.5.5,202.103.224.68"),
            vec!["223.5.5.5".to_string(), "202.103.224.68".to_string()]
        );
        assert_eq!(split_servers(" , "), Vec::<String>::new());
    }

    #[test]
    fn wmi_only_adapter_is_available_for_takeover() {
        // 精简 Windows 可能没有 Get-NetAdapter/DnsClient 的完整输出；只要 WMI
        // 报告 IPEnabled，仍必须保留该网卡以便 DNS 接管。
        let adapters = parse_adapters(serde_json::json!({
            "adapters": [{
                "if_index": 12,
                "alias": "Realtek PCIe GbE Family Controller",
                "v4_auto": false,
                "v4": "192.168.1.1,2606:4700:4700::1111",
                "v6": "2606:4700:4700::1111"
            }]
        }))
        .expect("仅有 WMI 字段的网卡应可解析");

        assert_eq!(adapters.len(), 1);
        assert_eq!(adapters[0].if_index, 12);
        assert_eq!(adapters[0].v4, Some(vec!["192.168.1.1".to_string()]));
        assert_eq!(adapters[0].v6, vec!["2606:4700:4700::1111".to_string()]);
    }

    #[test]
    fn missing_adapter_name_uses_interface_index() {
        let adapters = parse_adapters(serde_json::json!({
            "adapters": [{ "if_index": 7, "v4_auto": true, "v4": "", "v6": "" }]
        }))
        .expect("缺少别名不应妨碍网卡发现");

        assert_eq!(adapters[0].alias, "接口 7");
        assert_eq!(adapters[0].v4, None);
    }

    #[test]
    fn takeover_script_only_requires_ipv4_dns_cmdlet() {
        // 部分 Windows 的 DnsClient 模块没有 AddressFamily 参数；IPv6 设置失败
        // 不能阻止 IPv4 DNS 接管，否则主网卡会被回滚到原始 DNS。
        let source = include_str!("system_dns.rs");
        let takeover = source
            .split("/// 按快照还原各网卡 DNS")
            .next()
            .expect("应包含接管逻辑");
        assert!(!takeover.contains("-AddressFamily IPv6"));
    }

    #[test]
    fn capture_script_uses_only_adapter_configuration() {
        // Win32_NetworkAdapter.InterfaceIndex 在部分机器上为 NULL，用它过滤会把
        // 所有网卡一起筛掉，表现为「获取不到网卡」；采集只能看配置表自身字段。
        let source = include_str!("system_dns.rs");
        let capture = source
            .split("/// 执行一份计划脚本")
            .next()
            .expect("应包含采集逻辑");
        assert!(
            !capture.contains("NetConnectionStatus"),
            "不得依赖 Win32_NetworkAdapter 的链接状态字段"
        );
        assert!(capture.contains("Get-CimInstance Win32_NetworkAdapterConfiguration"));
    }

    #[test]
    fn capture_script_keeps_only_adapters_actually_in_use() {
        // 断开的 Wi-Fi/VPN 常仍为 IPEnabled，甚至保留上次写入的 127.0.0.1。
        // 用可路由 IPv4 或默认网关确认在用，排除这类网卡。
        let source = include_str!("system_dns.rs");
        let capture = source
            .split("/// 执行一份计划脚本")
            .next()
            .expect("应包含采集逻辑");
        assert!(capture.contains("169.254."), "应排除 APIPA 自动专用地址");
        assert!(
            capture.contains("DefaultIPGateway"),
            "纯 IPv6 网络需按默认网关判断在用"
        );
    }

    #[test]
    fn capture_script_never_hard_blocks_on_residual_proxy_dns() {
        // 移除 Hyper-V 虚拟网卡后 127.0.0.1 会被继承到物理网卡，且快照里
        // 记录的旧索引已不存在；此时再硬阻断会让用户永远无法接管。
        let source = include_str!("system_dns.rs");
        let capture = source
            .split("/// 执行一份计划脚本")
            .next()
            .expect("应包含采集逻辑");
        assert!(
            !capture.contains("已中止本次接管"),
            "残留代理地址不应再阻断接管，应退回自动获取"
        );
    }

    /// 没有可还原记录时，代理地址必须被剥离，不能当成原始配置存下来
    #[test]
    fn residual_proxy_dns_without_record_falls_back_to_automatic() {
        let mut adapters = vec![
            AdapterDns {
                if_index: 31,
                alias: "RZ608 Wi-Fi 6E 80MHz".to_string(),
                v4: Some(vec!["127.0.0.1".to_string()]),
                v6: Vec::new(),
            },
            AdapterDns {
                if_index: 4,
                alias: "以太网 2".to_string(),
                v4: Some(vec!["10.99.0.1".to_string()]),
                v6: Vec::new(),
            },
        ];

        let normalized = normalize_residual(&mut adapters);

        assert_eq!(normalized, vec!["RZ608 Wi-Fi 6E 80MHz".to_string()]);
        assert_eq!(
            adapters[0].v4, None,
            "拿不到原始配置时必须退回自动获取，绝不能把 127.0.0.1 存成原始值"
        );
        assert_eq!(
            adapters[1].v4,
            Some(vec!["10.99.0.1".to_string()]),
            "正常网卡不受影响"
        );
    }

    /// 混入代理地址时保留其余服务器，只剔掉本机代理
    #[test]
    fn residual_mixed_servers_keep_non_proxy_entries() {
        let mut adapters = vec![AdapterDns {
            if_index: 31,
            alias: "WLAN".to_string(),
            v4: Some(vec!["223.5.5.5".to_string(), "127.0.0.1".to_string()]),
            v6: vec!["::1".to_string(), "fec0:0:0:ffff::1".to_string()],
        }];

        normalize_residual(&mut adapters);

        assert_eq!(adapters[0].v4, Some(vec!["223.5.5.5".to_string()]));
        assert_eq!(adapters[0].v6, vec!["fec0:0:0:ffff::1".to_string()]);
    }

    /// 网卡被删除（拓扑变更）不能让整份快照永远还原不了
    #[test]
    fn restore_skips_adapters_that_no_longer_exist() {
        let source = include_str!("system_dns.rs");
        let restore = source
            .split("/// 按快照还原各网卡 DNS")
            .nth(1)
            .expect("应包含还原逻辑");
        assert!(restore.contains("$existing.ContainsKey($index)"));
        assert!(restore.contains("$skipped +="), "跳过的网卡应单独记录");
    }

    /// 摘要要区分「静态配置」与「自动获取」，否则还原错误无从察觉
    #[test]
    fn summary_distinguishes_static_from_automatic() {
        let snapshot = snapshot_with(vec![
            AdapterDns {
                if_index: 32,
                alias: "vEthernet (vlan_wan)".to_string(),
                v4: Some(vec!["223.5.5.5".to_string()]),
                v6: Vec::new(),
            },
            AdapterDns {
                if_index: 20,
                alias: "vEthernet (vlan_lan)".to_string(),
                v4: None,
                v6: Vec::new(),
            },
        ]);

        let summary = snapshot.summary();
        assert!(summary.contains("223.5.5.5"), "摘要应含静态地址");
        assert!(summary.contains("自动获取"), "摘要应标明自动获取项");
    }

    /// 快照必须能完整往返，否则异常退出后无法还原
    #[test]
    fn snapshot_round_trips_through_json() {
        let snapshot = snapshot_with(vec![AdapterDns {
            if_index: 4,
            alias: "以太网 2".to_string(),
            v4: Some(vec!["10.99.0.1".to_string()]),
            v6: vec!["fec0:0:0:ffff::1".to_string()],
        }]);

        let json = serde_json::to_string(&snapshot).expect("应能序列化");
        let restored: DnsSnapshot = serde_json::from_str(&json).expect("应能反序列化");

        assert_eq!(restored.adapters, snapshot.adapters);
        assert_eq!(restored.adapters[0].alias, "以太网 2");
    }

    /// 自动获取项必须序列化成 null，不能被写成空列表而丢掉语义
    #[test]
    fn automatic_dns_is_serialized_as_null() {
        let snapshot = snapshot_with(vec![AdapterDns {
            if_index: 20,
            alias: "auto".to_string(),
            v4: None,
            v6: Vec::new(),
        }]);

        let json = serde_json::to_string(&snapshot).expect("应能序列化");
        assert!(
            json.contains("\"v4\":null"),
            "自动获取必须落成 null，还原时才知道该重置而不是写空地址: {}",
            json
        );
    }

    /// 采集到本机代理地址必须判定为残留接管：否则它会被当成原始配置存下来，
    /// 之后的还原只会把 127.0.0.1 写回网卡
    #[test]
    fn adapter_pointing_at_local_proxy_is_detected() {
        let stale_v4 = AdapterDns {
            if_index: 4,
            alias: "以太网 2".to_string(),
            v4: Some(vec!["127.0.0.1".to_string()]),
            v6: Vec::new(),
        };
        assert!(
            stale_v4.points_at_local_proxy(),
            "IPv4 指向代理应判定为残留"
        );

        let stale_v6 = AdapterDns {
            if_index: 20,
            alias: "vEthernet (vlan_lan)".to_string(),
            v4: None,
            v6: vec!["::1".to_string()],
        };
        assert!(
            stale_v6.points_at_local_proxy(),
            "IPv6 指向代理应判定为残留"
        );

        // 混在正常地址里也算残留，否则漏判一次就丢掉原始配置
        let mixed = AdapterDns {
            if_index: 32,
            alias: "vEthernet (vlan_wan)".to_string(),
            v4: Some(vec!["223.5.5.5".to_string(), "127.0.0.1".to_string()]),
            v6: Vec::new(),
        };
        assert!(mixed.points_at_local_proxy(), "含代理地址即应判定为残留");

        let clean = AdapterDns {
            if_index: 32,
            alias: "vEthernet (vlan_wan)".to_string(),
            v4: Some(vec!["223.5.5.5".to_string(), "202.103.224.68".to_string()]),
            v6: vec!["fec0:0:0:ffff::1".to_string()],
        };
        assert!(!clean.points_at_local_proxy(), "正常配置不应误判");
    }
}
