//! 检查新版本，不在应用内下载安装。
pub mod manifest;
pub mod source;

/// 返回给前端的更新信息
#[derive(serde::Serialize, Clone)]
pub struct UpdateInfo {
    pub has_update: bool,
    pub current_version: String,
    pub latest_version: String,
    pub release_notes: String,
    pub published_at: String,
    /// 清单来源：自建源 / GitHub / 本地缓存
    pub source: String,
}

/// 检查更新
///
/// `force` 为真时跳过本地缓存有效期，用于用户手动点击；自动检查保持默认。
#[tauri::command]
pub async fn check_update(force: Option<bool>) -> Result<UpdateInfo, String> {
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let fetch = source::fetch_manifest(force.unwrap_or(false)).await?;
    let manifest = fetch.manifest;

    Ok(UpdateInfo {
        has_update: manifest::is_newer(&current_version, &manifest.version),
        current_version,
        latest_version: manifest.version,
        release_notes: if manifest.notes.trim().is_empty() {
            "无更新说明".to_string()
        } else {
            manifest.notes
        },
        published_at: manifest.published_at,
        source: match fetch.source.as_str() {
            "alist" => "自建源",
            "github" => "GitHub",
            _ => "本地缓存",
        }
        .to_string(),
    })
}
