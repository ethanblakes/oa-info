//! 跨平台自动检测更新、SHA-256 校验与一键替换重启引擎（Windows / macOS / Linux）。
//!
//! 兼容两种更新源格式：
//! 1. 标准 `latest.json` 清单（由 GitHub Actions 发版时自动生成，也支持企业内网静态 HTTP 托管）；
//! 2. GitHub Releases API（`https://api.github.com/repos/<owner>/<repo>/releases/latest`）。
//!
//! 构建期可通过环境变量 `OA_INFO_UPDATE_URL` 注入默认更新源地址；
//! 运行期亦可在界面配置自定义更新源覆盖默认地址。

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crate::error::{E9Error, Result};

/// 当前应用版本号（来自 Cargo.toml）。
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 默认国内免代理加速更新清单地址（Cloudflare Worker 自定义域，自动回退官方 GitHub 源）。
pub const CF_UPDATE_URL: &str = "https://oa-update.ppzhuya.com/latest.json";

/// 默认官方 GitHub Releases 更新清单地址（固定指向 `ethanblakes/oa-info`；作兜底源）。
pub const BUILTIN_UPDATE_URL: &str =
    "https://github.com/ethanblakes/oa-info/releases/latest/download/latest.json";

/// 构建期覆盖更新源（未设置 `OA_INFO_UPDATE_URL` 时默认优先走 [`CF_UPDATE_URL`]，失败自动回退 [`BUILTIN_UPDATE_URL`]）。
pub const DEFAULT_UPDATE_URL: &str = match option_env!("OA_INFO_UPDATE_URL") {
    Some(url) if !url.is_empty() => url,
    _ => CF_UPDATE_URL,
};

/// 当前编译目标的平台标识键（与 GitHub Actions 产物名一一对应）。
pub fn current_platform_key() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x86_64"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "macos-aarch64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "macos-x86_64"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "linux-x86_64"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    )))]
    {
        "unknown"
    }
}

/// 单个平台的更新包条目。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformAsset {
    pub url: String,
    #[serde(default)]
    pub sha256: Option<String>,
}

/// 标准 `latest.json` 清单格式。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    #[serde(default)]
    pub pub_date: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub platforms: HashMap<String, PlatformAsset>,
}

/// 检测到可用的新版本信息。
#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub pub_date: String,
    pub notes: String,
    pub download_url: String,
    pub sha256: Option<String>,
    pub has_update: bool,
}

/// 解析有效更新源地址（默认固定指向官方仓库 `ethanblakes/oa-info`）。
pub fn resolve_update_url(configured: &str) -> String {
    let trimmed = configured.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    DEFAULT_UPDATE_URL.to_string()
}

/// 比较语义版本号（忽略前导 `v`/`V` 与预发布后缀），判断 `remote` 是否严格高于 `current`。
pub fn is_newer_version(remote: &str, current: &str) -> bool {
    parse_semver(remote) > parse_semver(current)
}

fn parse_semver(raw: &str) -> (u64, u64, u64) {
    let cleaned = raw
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()
        .unwrap_or("");
    let mut parts = cleaned.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(0);
    let patch = parts.next().unwrap_or(0);
    (major, minor, patch)
}

/// 解析有效更新源列表（支持逗号/分号分隔的多源自动故障转移，末尾自动附带官方 GitHub 兜底源）。
pub fn resolve_update_urls(configured: &str) -> Vec<String> {
    let raw = if configured.trim().is_empty() {
        DEFAULT_UPDATE_URL
    } else {
        configured
    };
    let mut urls: Vec<String> = raw
        .split([',', ';', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect();
    if !urls.iter().any(|u| u == BUILTIN_UPDATE_URL) {
        urls.push(BUILTIN_UPDATE_URL.to_string());
    }
    urls
}

/// 检查更新（同步 HTTP 请求，应在后台线程调用；支持逗号分隔多源按顺序自动回退）。
pub fn check_for_update(update_url: &str) -> Result<UpdateInfo> {
    let candidates = resolve_update_urls(update_url);
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(format!("oa-info/{CURRENT_VERSION}"))
        .build()
        .map_err(|_| E9Error::Network)?;

    let mut last_err = E9Error::Network;
    for url in &candidates {
        if !url.starts_with("http://") && !url.starts_with("https://") {
            last_err = E9Error::Config("更新源地址必须以 http:// 或 https:// 开头。".to_string());
            continue;
        }
        let resp = match client.get(url).header("X-OA-Client", "oa-info").send() {
            Ok(r) => r,
            Err(e) => {
                last_err = if e.is_timeout() {
                    E9Error::Timeout
                } else {
                    E9Error::Network
                };
                continue;
            }
        };
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            last_err = E9Error::HttpStatus(status);
            continue;
        }
        let body: Value = match resp.json() {
            Ok(v) => v,
            Err(_) => {
                last_err =
                    E9Error::Config("更新清单格式无效（服务端未返回有效 JSON）。".to_string());
                continue;
            }
        };
        match parse_update_response(&body, current_platform_key(), CURRENT_VERSION) {
            Ok(info) => return Ok(info),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

/// 解析 `latest.json` 或 GitHub Releases API 响应体（纯函数，便于单测）。
pub fn parse_update_response(
    body: &Value,
    platform_key: &str,
    current_version: &str,
) -> Result<UpdateInfo> {
    // 形态 1：标准 latest.json（含 `version` 与 `platforms`）
    if let Ok(manifest) = serde_json::from_value::<UpdateManifest>(body.clone()) {
        if !manifest.version.trim().is_empty() && !manifest.platforms.is_empty() {
            let asset = manifest.platforms.get(platform_key).ok_or_else(|| {
                E9Error::Config(format!(
                    "更新清单中未包含当前平台（{platform_key}）的安装包。"
                ))
            })?;
            let has_update = is_newer_version(&manifest.version, current_version);
            return Ok(UpdateInfo {
                current_version: current_version.to_string(),
                latest_version: manifest.version.trim_start_matches(['v', 'V']).to_string(),
                pub_date: manifest.pub_date,
                notes: manifest.notes,
                download_url: asset.url.clone(),
                sha256: asset.sha256.clone(),
                has_update,
            });
        }
    }

    // 形态 2：GitHub Releases API（`/repos/{owner}/{repo}/releases/latest`）
    if let Some(tag) = body.get("tag_name").and_then(Value::as_str) {
        let version = tag.trim().trim_start_matches(['v', 'V']).to_string();
        let pub_date = body
            .get("published_at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let notes = body
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let expected_prefix = format!("oa-info-{platform_key}");
        let download_url = body
            .get("assets")
            .and_then(Value::as_array)
            .and_then(|assets| {
                assets.iter().find_map(|a| {
                    let name = a.get("name").and_then(Value::as_str)?;
                    if name.starts_with(&expected_prefix) {
                        a.get("browser_download_url")
                            .and_then(Value::as_str)
                            .map(ToString::to_string)
                    } else {
                        None
                    }
                })
            })
            .ok_or_else(|| {
                E9Error::Config(format!(
                    "Release {tag} 中未找到当前平台（{platform_key}）的构建产物。"
                ))
            })?;
        let has_update = is_newer_version(&version, current_version);
        return Ok(UpdateInfo {
            current_version: current_version.to_string(),
            latest_version: version,
            pub_date,
            notes,
            download_url,
            sha256: None,
            has_update,
        });
    }

    Err(E9Error::UnexpectedResponse)
}

/// 更新包下载实时进度。
#[derive(Debug, Clone)]
pub struct DownloadProgress {
    pub stage: String,
    pub downloaded: u64,
    pub total: Option<u64>,
}

/// 下载更新包、校验 SHA-256、解压新二进制并触发自替换重启（调用成功后进程应立即退出）。
pub fn download_and_apply_update(info: &UpdateInfo) -> Result<()> {
    download_and_apply_update_with_progress(info, |_| {})
}

/// 带流式进度回调的下载并应用更新。
pub fn download_and_apply_update_with_progress(
    info: &UpdateInfo,
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<()> {
    let dl_url = info.download_url.trim();
    if !dl_url.starts_with("https://") && !dl_url.starts_with("http://") {
        return Err(E9Error::Config(
            "更新包下载地址无效（必须以 https:// 或 http:// 开头）。".to_string(),
        ));
    }
    let expected_sha = info
        .sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if dl_url.starts_with("http://") && expected_sha.is_none() {
        return Err(E9Error::Config(
            "安全拒绝：明文 HTTP 更新包必须提供 SHA-256 校验值，禁止无校验替换可执行文件。"
                .to_string(),
        ));
    }
    if let Some(hex) = expected_sha {
        if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(E9Error::Config(
                "更新清单中的 SHA-256 格式无效，已中止更新。".to_string(),
            ));
        }
    }

    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(300))
        .user_agent(format!("oa-info/{CURRENT_VERSION}"))
        .build()
        .map_err(|e| E9Error::Config(format!("初始化下载客户端失败：{e}")))?;

    on_progress(DownloadProgress {
        stage: format!("正在连接下载 v{} 更新包…", info.latest_version),
        downloaded: 0,
        total: None,
    });

    // 支持断流自动重试与 HTTP Range 断点续传（最多 3 次，应对 GitHub CDN 偶发连接重置）
    const MAX_ATTEMPTS: usize = 3;
    let mut bytes: Vec<u8> = Vec::new();
    let mut total: Option<u64> = None;
    let mut last_err: Option<String> = None;

    for attempt in 1..=MAX_ATTEMPTS {
        let downloaded_so_far = bytes.len() as u64;
        if attempt > 1 {
            on_progress(DownloadProgress {
                stage: format!(
                    "连接中断，正在第 {attempt}/{MAX_ATTEMPTS} 次续传 v{}…",
                    info.latest_version
                ),
                downloaded: downloaded_so_far,
                total,
            });
            std::thread::sleep(Duration::from_millis(800));
        }

        let mut req = client
            .get(&info.download_url)
            .header("X-OA-Client", "oa-info");
        if downloaded_so_far > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={downloaded_so_far}-"));
        }

        let mut resp = match req.send() {
            Ok(r) => r,
            Err(e) => {
                last_err = Some(if e.is_timeout() {
                    "连接更新服务器超时".to_string()
                } else {
                    "无法连接更新服务器，请检查网络连接".to_string()
                });
                continue;
            }
        };

        let status = resp.status().as_u16();
        if status == 206 {
            // 服务端支持断点续传
            if total.is_none() {
                total = resp
                    .content_length()
                    .map(|rem| downloaded_so_far + rem);
            }
        } else if (200..300).contains(&status) {
            // 服务端未走 206，则从头接收
            bytes.clear();
            total = resp.content_length();
            if let Some(len) = total.filter(|&l| l <= 256 * 1024 * 1024) {
                bytes.reserve(len as usize);
            }
        } else {
            return Err(E9Error::Config(format!(
                "更新服务器返回异常状态码 HTTP {status}，请稍后重试。"
            )));
        }

        let mut buf = [0u8; 64 * 1024];
        let mut stream_err: Option<String> = None;
        loop {
            match resp.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    bytes.extend_from_slice(&buf[..n]);
                    on_progress(DownloadProgress {
                        stage: format!("正在下载 v{} 更新包…", info.latest_version),
                        downloaded: bytes.len() as u64,
                        total,
                    });
                }
                Err(_) => {
                    stream_err = Some("下载流中断，正在重试".to_string());
                    break;
                }
            }
        }

        if let Some(err_msg) = stream_err {
            last_err = Some(err_msg);
            continue;
        }
        if let Some(expected_total) = total {
            if (bytes.len() as u64) < expected_total {
                last_err = Some(format!(
                    "下载不完整（已收 {} / {} 字节）",
                    bytes.len(),
                    expected_total
                ));
                continue;
            }
        }
        last_err = None;
        break;
    }

    if let Some(err_msg) = last_err {
        return Err(E9Error::Config(format!(
            "{err_msg}。请检查当前网络连接后重试。"
        )));
    }

    let downloaded = bytes.len() as u64;
    on_progress(DownloadProgress {
        stage: "下载完成，正在校验 SHA-256 并解压替换…".to_string(),
        downloaded,
        total: total.or(Some(downloaded)),
    });

    // 若清单提供了 SHA-256，严格校验完整性
    if let Some(expected_hex) = info.sha256.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let actual_hex: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if !actual_hex.eq_ignore_ascii_case(expected_hex) {
            return Err(E9Error::Config(
                "下载的更新包 SHA-256 校验失败，已中止更新。".to_string(),
            ));
        }
    }

    let work_dir = std::env::temp_dir().join(format!(
        "oa-info-update-{}-{}",
        info.latest_version,
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&work_dir);
    fs::create_dir_all(&work_dir)
        .map_err(|e| E9Error::Config(format!("无法创建临时更新目录：{e}")))?;

    let staged_bin = if info.download_url.to_lowercase().ends_with(".zip") {
        let zip_path = work_dir.join("update.zip");
        fs::write(&zip_path, &bytes)
            .map_err(|e| E9Error::Config(format!("保存更新压缩包失败：{e}")))?;
        extract_binary_from_zip(&zip_path, &work_dir)?
    } else {
        let bin_name = if cfg!(windows) {
            "oa-info.exe"
        } else {
            "oa-info"
        };
        let dst = work_dir.join(bin_name);
        fs::write(&dst, &bytes)
            .map_err(|e| E9Error::Config(format!("保存更新程序失败：{e}")))?;
        dst
    };

    let current_exe = std::env::current_exe()
        .map_err(|e| E9Error::Config(format!("无法定位当前程序路径：{e}")))?;
    apply_and_relaunch(&staged_bin, &current_exe)
}

fn extract_binary_from_zip(zip_path: &Path, out_dir: &Path) -> Result<PathBuf> {
    let file = File::open(zip_path)
        .map_err(|e| E9Error::Config(format!("无法打开更新压缩包：{e}")))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| E9Error::Config(format!("解压更新包失败：{e}")))?;
    let target_name = if cfg!(windows) {
        "oa-info.exe"
    } else {
        "oa-info"
    };

    for i in 0..archive.len() {
        let Ok(mut entry) = archive.by_index(i) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let file_name = Path::new(entry.name())
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        if file_name.eq_ignore_ascii_case(target_name) {
            let dst = out_dir.join(target_name);
            let mut out = File::create(&dst)
                .map_err(|e| E9Error::Config(format!("写入新版本程序失败：{e}")))?;
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .map_err(|e| E9Error::Config(format!("读取更新压缩包内容失败：{e}")))?;
            out.write_all(&buf)
                .map_err(|e| E9Error::Config(format!("写入新版本程序失败：{e}")))?;
            return Ok(dst);
        }
    }
    Err(E9Error::Config(format!(
        "更新压缩包中未找到可执行文件 {target_name}。"
    )))
}

#[cfg(windows)]
fn apply_and_relaunch(staged_bin: &Path, current_exe: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let work_dir = staged_bin.parent().unwrap_or_else(|| Path::new("."));
    let script_path = work_dir.join("apply_update.cmd");
    let src = staged_bin.display();
    let dst = current_exe.display();
    let dir = work_dir.display();
    // 等待当前进程退出后重试覆盖，覆盖成功后拉起新版本并清理整个临时更新目录。
    let script = format!(
        "@echo off\r\n\
         chcp 65001 >nul\r\n\
         for /L %%i in (1,1,10) do (\r\n\
           ping 127.0.0.1 -n 2 >nul\r\n\
           move /Y \"{src}\" \"{dst}\" >nul 2>&1 && goto :launch\r\n\
         )\r\n\
         :launch\r\n\
         start \"\" \"{dst}\"\r\n\
         cd /d \"%TEMP%\" >nul 2>&1\r\n\
         rd /s /q \"{dir}\" >nul 2>&1\r\n"
    );
    fs::write(&script_path, script)
        .map_err(|e| E9Error::Config(format!("生成更新脚本失败：{e}")))?;

    Command::new("cmd")
        .args(["/C", &script_path.to_string_lossy()])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| E9Error::Config(format!("启动更新程序失败：{e}")))?;
    Ok(())
}

#[cfg(not(windows))]
fn apply_and_relaunch(staged_bin: &Path, current_exe: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(staged_bin)
        .map_err(|e| E9Error::Config(format!("读取新程序权限失败：{e}")))?
        .permissions();
    perms.set_mode(0o755);
    fs::set_permissions(staged_bin, perms)
        .map_err(|e| E9Error::Config(format!("设置新程序可执行权限失败：{e}")))?;

    // 先复制到目标同目录再原子 rename，避免跨挂载点 EXDEV 错误。
    let sibling_tmp = current_exe.with_extension("new");
    fs::copy(staged_bin, &sibling_tmp)
        .map_err(|e| E9Error::Config(format!("复制新版本程序失败：{e}")))?;
    fs::rename(&sibling_tmp, current_exe)
        .map_err(|e| E9Error::Config(format!("替换当前程序失败：{e}")))?;

    if let Some(work_dir) = staged_bin.parent() {
        let _ = fs::remove_dir_all(work_dir);
    }

    Command::new(current_exe)
        .spawn()
        .map_err(|e| E9Error::Config(format!("重启新版本失败：{e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn semver_comparison_handles_v_prefix_and_prerelease() {
        assert!(is_newer_version("v0.2.0", "0.1.14"));
        assert!(is_newer_version("0.1.15", "v0.1.14"));
        assert!(!is_newer_version("0.1.14", "0.1.14"));
        assert!(!is_newer_version("0.1.13", "0.1.14"));
    }

    #[test]
    fn parse_update_response_supports_manifest_and_github_api() {
        let manifest = json!({
            "version": "0.2.0",
            "pub_date": "2026-12-31",
            "notes": "release notes",
            "platforms": {
                "windows-x86_64": {
                    "url": "https://example.com/oa-info.zip",
                    "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                }
            }
        });
        let info = parse_update_response(&manifest, "windows-x86_64", "0.1.14").expect("manifest");
        assert!(info.has_update);
        assert_eq!(info.latest_version, "0.2.0");
        assert!(info.sha256.is_some());

        let gh = json!({
            "tag_name": "v0.2.1",
            "published_at": "2026-12-31T00:00:00Z",
            "body": "notes",
            "assets": [
                {
                    "name": "oa-info-windows-x86_64.zip",
                    "browser_download_url": "https://github.com/example/oa-info.zip"
                }
            ]
        });
        let gh_info = parse_update_response(&gh, "windows-x86_64", "0.1.14").expect("gh");
        assert!(gh_info.has_update);
        assert_eq!(gh_info.latest_version, "0.2.1");
    }

    #[test]
    fn download_rejects_unverified_http_and_invalid_sha256() {
        let http_no_sha = UpdateInfo {
            current_version: "0.1.14".into(),
            latest_version: "0.1.15".into(),
            pub_date: String::new(),
            notes: String::new(),
            download_url: "http://10.0.0.1/oa-info.zip".into(),
            sha256: None,
            has_update: true,
        };
        let err = download_and_apply_update(&http_no_sha).unwrap_err();
        assert!(err.to_string().contains("SHA-256"));

        let bad_sha = UpdateInfo {
            download_url: "https://example.com/oa-info.zip".into(),
            sha256: Some("not-a-valid-hex".into()),
            ..http_no_sha
        };
        let err2 = download_and_apply_update(&bad_sha).unwrap_err();
        assert!(err2.to_string().contains("SHA-256"));
    }

    #[test]
    fn resolve_update_urls_splits_and_appends_official_fallback() {
        let urls = resolve_update_urls("https://update.example.com/latest.json");
        assert_eq!(urls.len(), 2);
        assert_eq!(urls[0], "https://update.example.com/latest.json");
        assert_eq!(urls[1], BUILTIN_UPDATE_URL);

        let dedup = resolve_update_urls(BUILTIN_UPDATE_URL);
        assert_eq!(dedup, vec![BUILTIN_UPDATE_URL.to_string()]);
    }
}
