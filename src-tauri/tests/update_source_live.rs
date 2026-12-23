//! 真实更新源链路验证（需联网，默认忽略）。
//!
//! 覆盖「匿名取签名 → 拉清单 → 解析 → 安装包可下载」这条真实链路。
//! 默认不跑，因为它依赖线上服务器内容；发布后手动执行一次确认接线正确：
//!
//! ```text
//! cargo test --test update_source_live -- --ignored --test-threads=1 --nocapture
//! ```

use dns_proxy_lib::update::{manifest, source};

#[tokio::test]
#[ignore = "需要联网访问自建更新源"]
async fn alist_manifest_is_reachable_and_parsable() {
    let fetch = source::fetch_manifest(true).await.expect("应能获取更新清单");
    assert_eq!(
        fetch.source, "alist",
        "主源应可用，实际来源: {}",
        fetch.source
    );
    assert!(!fetch.manifest.version.is_empty());
    fetch
        .manifest
        .install_ready()
        .expect("清单应具备自动安装条件");
    assert!(manifest::is_valid_sha256(&fetch.manifest.installer_sha256));
}

#[tokio::test]
#[ignore = "需要联网访问自建更新源"]
async fn installer_is_anonymously_downloadable() {
    let cached = source::load_cached_manifest().expect("请先运行上一个用例写入清单缓存");
    assert!(
        !cached.installer_path.trim().is_empty(),
        "自建源清单应带 installer_path"
    );

    let client = source::build_http_client(std::time::Duration::from_secs(120))
        .expect("应能创建客户端");
    let (sign, size) = source::alist_fs_get(&client, cached.installer_path.trim())
        .await
        .expect("匿名应能取到签名");
    assert!(!sign.is_empty(), "签名不应为空");
    assert!(size > 0, "服务器应报告安装包大小");

    // 只读第一块数据：证明签名地址真的能下载，又不把整包拉一遍
    let url = source::signed_download_url(cached.installer_path.trim(), &sign).expect("应能拼地址");
    let mut response = client.get(url).send().await.expect("下载请求应发出");
    assert!(
        response.status().is_success(),
        "匿名下载应返回 2xx，实际 HTTP {}",
        response.status()
    );
    let chunk = response.chunk().await.expect("应能读取数据").expect("应有数据");
    assert!(!chunk.is_empty(), "首个数据块不应为空");
}
