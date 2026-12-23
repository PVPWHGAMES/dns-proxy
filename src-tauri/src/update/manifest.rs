//! 更新清单：自建源下发的 `latest.json` 结构、解析与版本比较。
//!
//! 客户端只认这里的字段，不再把 GitHub releases 的响应结构当协议。
//! 清单是唯一的安装包来源描述，前端既拿不到 URL 也拿不到哈希。

use serde::{Deserialize, Serialize};

/// 当前客户端能完整理解的清单协议版本
pub const SUPPORTED_SCHEMA: u32 = 1;

/// 更新清单
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct UpdateManifest {
    /// 协议版本，用于将来演进；高于 [`SUPPORTED_SCHEMA`] 时拒绝自动安装
    #[serde(default = "default_schema")]
    pub schema: u32,
    #[serde(default)]
    pub channel: String,
    /// 目标版本号，如 `1.2.8`
    pub version: String,
    #[serde(default)]
    pub published_at: String,
    #[serde(default)]
    pub notes: String,
    /// AList 上的安装包路径（如 `/vip/PVPWHGAME/updates/stable/1.2.8/x.exe`）
    ///
    /// 非空时由客户端运行时换取 `sign` 再下载：AList 的 `/d/` 直链带动态签名，
    /// 签名不能写进清单当长期 URL。
    #[serde(default)]
    pub installer_path: String,
    /// 直链地址（GitHub 回退或未来的静态站点用），非空时优先于 `installer_path`
    #[serde(default)]
    pub installer_url: String,
    #[serde(default)]
    pub installer_size: u64,
    /// 安装包 SHA256（64 位十六进制）
    ///
    /// 必填：自建源没有 GitHub 的 `digest` 兜底，没有哈希就拒绝自动安装。
    #[serde(default)]
    pub installer_sha256: String,
    #[serde(default)]
    pub page_url: String,
    #[serde(default)]
    pub mandatory: bool,
    #[serde(default)]
    pub min_supported_version: String,
}

fn default_schema() -> u32 {
    SUPPORTED_SCHEMA
}

impl UpdateManifest {
    /// 能否自动下载安装；不能时返回给用户看的原因
    ///
    /// 这里只做「能不能下载」的判断，不判断是否有新版本 —— 两者是独立结论：
    /// GitHub 回退源经常没有哈希，此时仍然应该提示有新版本，只是不能自动装。
    pub fn install_ready(&self) -> Result<(), String> {
        if self.schema > SUPPORTED_SCHEMA {
            return Err(format!(
                "更新清单协议版本 {} 高于当前客户端支持的 {}，请前往下载页面手动安装",
                self.schema, SUPPORTED_SCHEMA
            ));
        }
        if self.installer_path.trim().is_empty() && self.installer_url.trim().is_empty() {
            return Err("更新清单没有提供安装包地址".to_string());
        }
        if !is_valid_sha256(&self.installer_sha256) {
            return Err("更新清单提供的 SHA256 无效，为安全起见拒绝自动安装".to_string());
        }
        Ok(())
    }
}

/// 校验 64 位十六进制 SHA256（大小写均可）
pub fn is_valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// 解析清单文本
pub fn parse_latest_json(body: &str) -> Result<UpdateManifest, String> {
    let manifest: UpdateManifest =
        serde_json::from_str(body).map_err(|e| format!("更新清单格式错误: {}", e))?;
    if manifest.version.trim().is_empty() {
        return Err("更新清单缺少 version 字段".to_string());
    }
    if manifest.installer_path.trim().is_empty() && manifest.installer_url.trim().is_empty() {
        return Err("更新清单缺少安装包地址（installer_path 或 installer_url）".to_string());
    }
    Ok(manifest)
}

/// `latest` 是否比 `current` 新
///
/// 按点分段比较数字，预发布后缀（如 `1.3.0-beta`）只丢弃不参与比较：
/// 这样 `1.3.0-beta` 不会被误判为比正式版 `1.3.0` 新（semver 里预发布低于同号正式版），
/// 而 `1.2.8` 用户仍能收到更高版本号的预发布。
pub fn is_newer(current: &str, latest: &str) -> bool {
    let current_parts = numeric_parts(current);
    let latest_parts = numeric_parts(latest);
    for i in 0..std::cmp::max(current_parts.len(), latest_parts.len()) {
        let c = current_parts.get(i).copied().unwrap_or(0);
        let l = latest_parts.get(i).copied().unwrap_or(0);
        if l > c {
            return true;
        }
        if l < c {
            return false;
        }
    }
    false
}

/// 去掉 `v` 前缀与预发布后缀后取出各段数字
fn numeric_parts(version: &str) -> Vec<u32> {
    version
        .trim()
        .trim_start_matches(['v', 'V'])
        .split('-')
        .next()
        .unwrap_or_default()
        .split('.')
        .filter_map(|s| s.parse().ok())
        .collect()
}

/// 清单与安装包的 `version` 是否一致
///
/// 允许一侧带 `v` 前缀，但数字部分必须完全相同：这是防止前端伪造版本号去装
/// 清单里另一份文件的关键约束。
pub fn same_version(a: &str, b: &str) -> bool {
    numeric_parts(a) == numeric_parts(b) && !numeric_parts(a).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> String {
        r#"{
            "schema": 1,
            "channel": "stable",
            "version": "1.2.8",
            "published_at": "2026-10-20T10:00:00+08:00",
            "notes": "修复缓存过期处理",
            "installer_path": "/vip/PVPWHGAME/updates/stable/1.2.8/DNS Proxy_1.2.8_x64-setup.exe",
            "installer_size": 32123456,
            "installer_sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "page_url": "",
            "mandatory": false,
            "min_supported_version": "1.0.0"
        }"#
        .to_string()
    }

    #[test]
    fn parses_full_manifest() {
        let m = parse_latest_json(&sample()).expect("应解析成功");
        assert_eq!(m.version, "1.2.8");
        assert_eq!(m.installer_size, 32123456);
        assert!(m.install_ready().is_ok());
    }

    #[test]
    fn rejects_manifest_without_version() {
        let body = r#"{"installer_path":"/a/b.exe"}"#;
        assert!(parse_latest_json(body).is_err());
    }

    #[test]
    fn rejects_manifest_without_any_installer_location() {
        let body = r#"{"version":"1.2.8"}"#;
        assert!(parse_latest_json(body).is_err());
    }

    #[test]
    fn sha256_must_be_64_hex() {
        assert!(is_valid_sha256(
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        ));
        assert!(!is_valid_sha256("abc123"));
        assert!(!is_valid_sha256(
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdeg"
        ));
    }

    #[test]
    fn install_is_refused_without_valid_sha256() {
        let mut m = parse_latest_json(&sample()).unwrap();
        m.installer_sha256 = String::new();
        assert!(m.install_ready().is_err());
    }

    #[test]
    fn install_is_refused_for_future_schema() {
        let mut m = parse_latest_json(&sample()).unwrap();
        m.schema = SUPPORTED_SCHEMA + 1;
        assert!(m.install_ready().is_err());
    }

    #[test]
    fn compares_versions_numerically() {
        assert!(is_newer("1.2.7", "1.2.8"));
        assert!(is_newer("1.2.7", "1.3.0"));
        assert!(is_newer("1.2.9", "1.2.10"));
        assert!(!is_newer("1.2.8", "1.2.8"));
        assert!(!is_newer("1.2.8", "1.2.7"));
        assert!(is_newer("1.2.7", "v1.2.8"));
    }

    #[test]
    fn prerelease_suffix_is_ignored_when_comparing() {
        // 同号的预发布不算更新
        assert!(!is_newer("1.2.8", "1.2.8-beta.1"));
        assert!(!is_newer("1.3.0", "1.3.0-beta"));
        // 更高版本号的预发布仍算更新
        assert!(is_newer("1.2.8", "1.3.0-beta"));
    }

    #[test]
    fn same_version_ignores_v_prefix_only() {
        assert!(same_version("1.2.8", "v1.2.8"));
        assert!(!same_version("1.2.8", "1.2.9"));
        assert!(!same_version("1.2.8", ""));
    }
}
