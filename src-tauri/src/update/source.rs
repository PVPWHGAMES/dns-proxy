//! 更新源：自建 AList 清单为主源，GitHub releases 为回退源。
//!
//! AList 的 `/d/` 直链必须带 `sign`，而 `sign` 是当场签发的动态值，
//! 所以清单和安装包都要先走 `/api/fs/get` 换签名。这条链路对匿名访客可用，
//! 因此客户端不需要内嵌任何凭据。

use crate::update::manifest::{parse_latest_json, UpdateManifest, SUPPORTED_SCHEMA};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 自建更新源（AList）
pub const ALIST_BASE: &str = "https://mg.412789.xyz";
/// 稳定通道清单路径
///
/// 远端目录结构：`DNSProxy/latest.json` + `DNSProxy/<版本号>/<安装包>`。
/// 客户端只硬编码这一个清单地址，安装包位置由清单里的 `installer_path` 决定。
const ALIST_MANIFEST_PATH: &str = "/vip/PVPWHGAME/DNSProxy/latest.json";
/// GitHub 回退源
const GITHUB_LATEST_API: &str = "https://api.github.com/repos/PVPWHGAMES/dns-proxy/releases/latest";
/// 是否允许回退到 GitHub
const ALLOW_GITHUB_FALLBACK: bool = true;
/// 非强制检查时的缓存有效期：挡住连点按钮造成的重复请求，同时保持版本信息足够新
const CACHE_TTL: Duration = Duration::from_secs(60);
/// 清单体积很小，但链路上要经过服务器转 115，给足余量
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(120);

/// 清单获取结果
pub struct ManifestFetch {
    pub manifest: UpdateManifest,
    /// `alist` / `github` / `cache`，用于界面显示来源便于排障
    pub source: String,
}

/// 构造带系统代理的 HTTP 客户端
///
/// 更新检查与下载共用一套代理逻辑，避免两处各写一遍后行为不一致。
pub fn build_http_client(total_timeout: Duration) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(total_timeout)
        .user_agent("dns-proxy")
        .danger_accept_invalid_certs(false);

    if let Ok(proxy_url) = std::env::var("HTTP_PROXY").or_else(|_| std::env::var("http_proxy")) {
        if let Ok(proxy) = reqwest::Proxy::http(&proxy_url) {
            builder = builder.proxy(proxy);
        }
    }
    if let Ok(proxy_url) = std::env::var("HTTPS_PROXY").or_else(|_| std::env::var("https_proxy")) {
        if let Ok(proxy) = reqwest::Proxy::https(&proxy_url) {
            builder = builder.proxy(proxy);
        }
    }

    builder
        .build()
        .map_err(|e| format!("创建 HTTP 客户端失败: {}", e))
}

/// AList 统一响应包装
#[derive(Deserialize)]
struct AlistResponse<T> {
    code: i64,
    #[serde(default)]
    message: String,
    /// 失败时服务端返回 `data: null`；`Option` 本身即允许字段缺失
    data: Option<T>,
}

/// `/api/fs/get` 里我们需要的字段
#[derive(Deserialize)]
struct AlistFile {
    #[serde(default)]
    sign: String,
    #[serde(default)]
    size: u64,
}

/// 缓存文件结构
#[derive(Serialize, Deserialize)]
struct CachedManifest {
    fetched_at: u64,
    source: String,
    /// 归一化后的清单 JSON（无论主源还是回退源都存成同一种格式）
    body: String,
}

/// 匿名获取 AList 文件签名
///
/// 该接口对访客开放，返回的 `sign` 可直接拼到 `/d/<path>?sign=` 上。
pub async fn alist_fs_get(client: &reqwest::Client, path: &str) -> Result<(String, u64), String> {
    let endpoint = format!("{}/api/fs/get", ALIST_BASE);
    let response = client
        .post(&endpoint)
        .json(&serde_json::json!({ "path": path, "password": "" }))
        .send()
        .await
        .map_err(|e| format!("请求更新服务器失败: {}", e))?;

    if !response.status().is_success() {
        return Err(format!("更新服务器返回 HTTP {}", response.status()));
    }

    let parsed: AlistResponse<AlistFile> = response
        .json()
        .await
        .map_err(|e| format!("解析更新服务器响应失败: {}", e))?;

    if parsed.code != 200 {
        return Err(format!(
            "更新服务器拒绝访问该文件: {}（code {}）",
            parsed.message, parsed.code
        ));
    }
    let file = parsed
        .data
        .ok_or_else(|| "更新服务器没有返回文件信息".to_string())?;
    if file.sign.is_empty() {
        return Err("更新服务器没有签发下载签名".to_string());
    }
    Ok((file.sign, file.size))
}

/// 用 AList 路径与签名拼出真实下载地址
///
/// 用 `Url` 的 query 编码而不是手拼字符串：`sign` 里可能出现 `+` `/` `=`，
/// 手拼会被服务器当成空格的替换或路径分隔而验签失败。
pub fn signed_download_url(path: &str, sign: &str) -> Result<String, String> {
    let base = reqwest::Url::parse(ALIST_BASE).map_err(|e| format!("更新源地址无效: {}", e))?;
    let mut url = base
        .join(&format!("/d{}", path))
        .map_err(|e| format!("拼接下载地址失败: {}", e))?;
    url.query_pairs_mut().append_pair("sign", sign);
    Ok(url.to_string())
}

fn cache_path() -> std::path::PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("dns-proxy")
        .join("update-manifest-stable.json")
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn read_cache() -> Option<(u64, String, UpdateManifest)> {
    let raw = std::fs::read_to_string(cache_path()).ok()?;
    let cached: CachedManifest = serde_json::from_str(&raw).ok()?;
    let manifest = parse_latest_json(&cached.body).ok()?;
    Some((cached.fetched_at, cached.source, manifest))
}

fn write_cache(manifest: &UpdateManifest, source: &str) {
    let Ok(body) = serde_json::to_string(manifest) else {
        return;
    };
    let cached = CachedManifest {
        fetched_at: now_unix(),
        source: source.to_string(),
        body,
    };
    let Ok(text) = serde_json::to_string(&cached) else {
        return;
    };
    let path = cache_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, text);
}

/// 读取上一次成功获取的清单
///
/// 安装时用它反查 URL 与哈希：前端只传版本号，地址与哈希一律来自这份缓存，
/// 因此前端无法把下载导向任意地址。
pub fn load_cached_manifest() -> Option<UpdateManifest> {
    read_cache().map(|(_, _, manifest)| manifest)
}

/// 获取清单：主源 → 回退源 → 本地缓存
pub async fn fetch_manifest(force: bool) -> Result<ManifestFetch, String> {
    if !force {
        if let Some((fetched_at, source, manifest)) = read_cache() {
            if now_unix().saturating_sub(fetched_at) < CACHE_TTL.as_secs() {
                return Ok(ManifestFetch { manifest, source });
            }
        }
    }

    let client = build_http_client(MANIFEST_TIMEOUT)?;
    let mut errors: Vec<String> = Vec::new();

    match fetch_alist_manifest(&client).await {
        Ok(manifest) => {
            write_cache(&manifest, "alist");
            return Ok(ManifestFetch {
                manifest,
                source: "alist".to_string(),
            });
        }
        Err(e) => errors.push(format!("自建源: {}", e)),
    }

    if ALLOW_GITHUB_FALLBACK {
        match fetch_github_manifest(&client).await {
            Ok(manifest) => {
                write_cache(&manifest, "github");
                return Ok(ManifestFetch {
                    manifest,
                    source: "github".to_string(),
                });
            }
            Err(e) => errors.push(format!("GitHub: {}", e)),
        }
    }

    // 两个源都失败时退回上次成功的结果：用户至少能看到版本信息，
    // 但来源标成 cache，界面上可以据此提示「可能不是最新」。
    if let Some((_, _, manifest)) = read_cache() {
        return Ok(ManifestFetch {
            manifest,
            source: "cache".to_string(),
        });
    }

    Err(format!("获取更新清单失败：{}", errors.join("；")))
}

async fn fetch_alist_manifest(client: &reqwest::Client) -> Result<UpdateManifest, String> {
    let (sign, _) = alist_fs_get(client, ALIST_MANIFEST_PATH).await?;
    let url = signed_download_url(ALIST_MANIFEST_PATH, &sign)?;
    let response = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("下载更新清单失败: {}", e))?;
    if !response.status().is_success() {
        return Err(format!("下载更新清单失败: HTTP {}", response.status()));
    }
    let body = response
        .text()
        .await
        .map_err(|e| format!("读取更新清单失败: {}", e))?;
    parse_latest_json(&body)
}

async fn fetch_github_manifest(client: &reqwest::Client) -> Result<UpdateManifest, String> {
    let response = client
        .get(GITHUB_LATEST_API)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|e| format!("请求 GitHub API 失败: {}", e))?;
    if !response.status().is_success() {
        return Err(format!("GitHub API 返回 HTTP {}", response.status()));
    }
    let release: serde_json::Value = response
        .json()
        .await
        .map_err(|e| format!("解析 GitHub 响应失败: {}", e))?;

    let version = release["tag_name"]
        .as_str()
        .ok_or_else(|| "GitHub 响应缺少 tag_name".to_string())?
        .trim_start_matches(['v', 'V'])
        .to_string();

    let asset = release["assets"].as_array().and_then(|assets| {
        assets.iter().find(|asset| {
            asset["name"]
                .as_str()
                .map(|name| name.to_ascii_lowercase().ends_with(".exe"))
                .unwrap_or(false)
        })
    });

    // GitHub 只在较新的发布上提供 digest；缺失时留空，由 install_ready 拒绝自动安装，
    // 但仍然把「有新版本」告知用户。
    let sha256 = asset
        .and_then(|a| a["digest"].as_str())
        .unwrap_or_default()
        .trim_start_matches("sha256:")
        .to_string();

    Ok(UpdateManifest {
        schema: SUPPORTED_SCHEMA,
        channel: "stable".to_string(),
        version,
        published_at: release["published_at"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        notes: release["body"].as_str().unwrap_or_default().to_string(),
        installer_path: String::new(),
        installer_url: asset
            .and_then(|a| a["browser_download_url"].as_str())
            .unwrap_or_default()
            .to_string(),
        installer_size: asset.and_then(|a| a["size"].as_u64()).unwrap_or_default(),
        installer_sha256: sha256,
        page_url: release["html_url"].as_str().unwrap_or_default().to_string(),
        mandatory: false,
        min_supported_version: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_is_query_encoded() {
        let url = signed_download_url("/vip/a b/x.exe", "ab+cd/ef=").expect("应能拼接");
        assert!(
            url.starts_with("https://mg.412789.xyz/d/vip/a%20b/x.exe?"),
            "{}",
            url
        );
        // `+` `/` `=` 都被编码，避免服务端把 + 当空格
        assert!(url.contains("sign=ab%2Bcd%2Fef%3D"), "{}", url);
    }

    #[test]
    fn cache_roundtrip_keeps_manifest_fields() {
        let manifest = parse_latest_json(
            r#"{"version":"1.2.8","installer_path":"/a/b.exe",
                "installer_sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "installer_size":123}"#,
        )
        .expect("应解析");
        write_cache(&manifest, "alist");
        let cached = read_cache().expect("应能读回");
        assert_eq!(cached.0 > 0, true);
        assert_eq!(cached.1, "alist");
        assert_eq!(cached.2.version, "1.2.8");
        assert_eq!(cached.2.installer_size, 123);
    }
}
