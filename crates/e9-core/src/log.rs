//! 泛微 E9 二开/系统日志只读获取模块：探测、Range 秒读尾部、分块断点续传缓存与检索。
//!
//! 仅允许访问 `/log/` 与 `/weaver/` 路径，复用 `OaClient` 的完整登录态 Cookie（需系统管理员身份，
//! 否则 E9 服务端通常对 `/log/` 返回 404）。
//!
//! 特性：
//! - 历史归档文件名自动探测（兼容 `_yyMMdd` 如 `_261230`、`_yyyyMMdd`、`.yyyy-MM-dd`、`.zip`、`.gz` 等）；
//! - 优先利用 HTTP `Range` 仅拉取末尾若干 KB，避免 100MB+ 大日志全量下载；
//! - 全文搜索支持本地分块断点续传缓存与当天日志增量追加；
//! - 自动识别 UTF-8 / GB18030(GBK) 编码，支持 `.zip` / `.gz` 归档直接检索。

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flate2::read::GzDecoder;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{E9Error, Result};
use crate::http::OaClient;

const PROBE_TIMEOUT: Duration = Duration::from_secs(15);
const CHUNK_TIMEOUT: Duration = Duration::from_secs(40);
const CHUNK_SIZE: u64 = 2 * 1024 * 1024; // 2 MB per Range chunk
const MAX_CHUNK_RETRIES: usize = 3;
const MAX_TAIL_BYTES: u64 = 2 * 1024 * 1024;
const MIN_TAIL_BYTES: u64 = 4 * 1024;
const DEFAULT_MAX_DOWNLOAD_BYTES: u64 = 64 * 1024 * 1024;
const HARD_MAX_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024;

/// 单文件并发下载锁表（按缓存目录 key 隔离）。
fn cache_locks() -> &'static Mutex<HashMap<String, Arc<Mutex<()>>>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock_for_cache(key: &str) -> Arc<Mutex<()>> {
    let mut map = cache_locks().lock().unwrap_or_else(|e| e.into_inner());
    map.entry(key.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

/// 校验并规范化 E9 日志路径：仅允许 `/log/...` 与 `/weaver/...`，拒绝路径穿越。
pub fn validate_log_path(raw: &str) -> Result<String> {
    let trimmed = raw.trim().replace('\\', "/");
    if trimmed.is_empty() {
        return Err(E9Error::Config("日志路径不能为空".to_string()));
    }
    if trimmed.contains("..")
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(E9Error::Config(
            "日志路径包含非法字符或路径穿越片段（..）".to_string(),
        ));
    }
    let normalized = if trimmed.starts_with('/') {
        trimmed
    } else {
        format!("/{trimmed}")
    };
    let lower = normalized.to_ascii_lowercase();
    if !(lower.starts_with("/log/") || lower.starts_with("/weaver/")) {
        return Err(E9Error::Config(
            "仅允许读取 /log/ 或 /weaver/ 目录下的日志文件".to_string(),
        ));
    }
    Ok(normalized)
}

/// 解析日期字符串（支持 `YYYY-MM-DD`、`YYYYMMDD`、`YYMMDD`、`YYYY-MM`、`YYYYMM`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedDate {
    Day {
        year4: String,
        year2: String,
        month2: String,
        day2: String,
    },
    Month {
        year4: String,
        year2: String,
        month2: String,
    },
}

pub fn parse_log_date(raw: &str) -> Result<ParsedDate> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    match digits.len() {
        8 => {
            let year4 = digits[0..4].to_string();
            let year2 = digits[2..4].to_string();
            let month2 = digits[4..6].to_string();
            let day2 = digits[6..8].to_string();
            Ok(ParsedDate::Day {
                year4,
                year2,
                month2,
                day2,
            })
        }
        6 => {
            let a: u32 = digits[0..4].parse().unwrap_or(0);
            let b: u32 = digits[4..6].parse().unwrap_or(0);
            // 区分 YYYYMM（如 202612）与 YYMMDD（如 261230）
            if (1990..=2099).contains(&a) && (1..=12).contains(&b) {
                Ok(ParsedDate::Month {
                    year4: digits[0..4].to_string(),
                    year2: digits[2..4].to_string(),
                    month2: digits[4..6].to_string(),
                })
            } else {
                let year2 = digits[0..2].to_string();
                let year4 = format!("20{year2}");
                let month2 = digits[2..4].to_string();
                let day2 = digits[4..6].to_string();
                Ok(ParsedDate::Day {
                    year4,
                    year2,
                    month2,
                    day2,
                })
            }
        }
        _ => Err(E9Error::Config(format!(
            "无法解析日期「{raw}」，请使用 YYYY-MM-DD、YYYYMMDD、YYMMDD（如 261230）或 YYYY-MM 格式"
        ))),
    }
}

/// 根据基础日志路径和日期生成常见历史归档候选路径（按常见程度排序）。
pub fn build_date_candidates(base_path: &str, date_raw: &str) -> Result<Vec<String>> {
    let base = validate_log_path(base_path)?;
    let parsed = parse_log_date(date_raw)?;
    let mut out = Vec::new();
    match parsed {
        ParsedDate::Day {
            year4,
            year2,
            month2,
            day2,
        } => {
            let yymmdd = format!("{year2}{month2}{day2}");
            let yyyymmdd = format!("{year4}{month2}{day2}");
            let yyyy_mm_dd = format!("{year4}-{month2}-{day2}");
            let yyyymm = format!("{year4}{month2}");
            for suffix in [
                format!("_{yymmdd}"),
                format!("_{yyyymmdd}"),
                format!("_{yyyy_mm_dd}"),
                format!(".{yyyy_mm_dd}"),
                format!(".{yyyymmdd}"),
                format!(".{yymmdd}"),
                format!("-{yyyy_mm_dd}"),
                format!("-{yyyymmdd}"),
                format!("_{yymmdd}.log"),
                format!("_{yyyymmdd}.log"),
                format!(".{yyyy_mm_dd}.log"),
                format!("_{yymmdd}.zip"),
                format!("_{yyyymmdd}.zip"),
                format!("_{yyyy_mm_dd}.zip"),
                format!("_{yyyymm}.zip"),
                format!("_{yymmdd}.gz"),
                format!("_{yyyymmdd}.gz"),
                format!(".{yyyy_mm_dd}.gz"),
            ] {
                out.push(format!("{base}{suffix}"));
            }
        }
        ParsedDate::Month {
            year4,
            year2,
            month2,
        } => {
            let yyyymm = format!("{year4}{month2}");
            let yyyy_mm = format!("{year4}-{month2}");
            let yymm = format!("{year2}{month2}");
            for suffix in [
                format!("_{yyyymm}.zip"),
                format!("_{yyyy_mm}.zip"),
                format!("_{yymm}.zip"),
                format!("_{yyyymm}"),
                format!(".{yyyy_mm}"),
                format!("_{yyyymm}.gz"),
            ] {
                out.push(format!("{base}{suffix}"));
            }
        }
    }
    Ok(out)
}

/// 单个日志文件的探测结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogProbeInfo {
    pub path: String,
    pub exists: bool,
    pub status: u16,
    pub size_bytes: Option<u64>,
    pub accept_ranges: bool,
    pub content_type: Option<String>,
    pub last_modified: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// 解析 `Content-Range: bytes 0-0/123456` 中的总长度。
fn parse_content_range_total(header_val: &str) -> Option<u64> {
    let slash = header_val.rsplit('/').next()?;
    if slash == "*" {
        return None;
    }
    slash.trim().parse::<u64>().ok()
}

/// 探测单个日志文件（优先 HEAD，若 405 或缺少大小/Range 信息则以 `Range: bytes=0-0` 复探）。
pub fn probe_log(client: &OaClient, raw_path: &str) -> Result<LogProbeInfo> {
    let path = validate_log_path(raw_path)?;
    let resp = client.send_raw(Method::HEAD, &path, None, PROBE_TIMEOUT)?;
    let status = resp.status().as_u16();

    if status == 401 {
        return Err(E9Error::SessionExpired);
    }
    if status == 403 {
        return Ok(LogProbeInfo {
            path,
            exists: false,
            status,
            size_bytes: None,
            accept_ranges: false,
            content_type: None,
            last_modified: None,
            hint: Some("无权限访问该路径（HTTP 403）".to_string()),
        });
    }

    let mut size_bytes = resp
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());
    let mut accept_ranges = resp
        .headers()
        .get(reqwest::header::ACCEPT_RANGES)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_ascii_lowercase().contains("bytes"))
        .unwrap_or(false);
    let mut content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let mut last_modified = resp
        .headers()
        .get(reqwest::header::LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    // 若 HEAD 被拒绝（405）或虽 200 但未返回 Content-Length / Accept-Ranges，则发 1 字节 Range GET 确认
    if status == 405 || ((200..300).contains(&status) && (size_bytes.is_none() || !accept_ranges)) {
        if let Ok(r2) = client.send_raw(Method::GET, &path, Some("bytes=0-0"), PROBE_TIMEOUT) {
            let s2 = r2.status().as_u16();
            if s2 == 206 {
                accept_ranges = true;
                if let Some(cr) = r2
                    .headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                {
                    if let Some(total) = parse_content_range_total(cr) {
                        size_bytes = Some(total);
                    }
                }
                if content_type.is_none() {
                    content_type = r2
                        .headers()
                        .get(reqwest::header::CONTENT_TYPE)
                        .and_then(|v| v.to_str().ok())
                        .map(|s| s.to_string());
                }
                if last_modified.is_none() {
                    last_modified = r2
                        .headers()
                        .get(reqwest::header::LAST_MODIFIED)
                        .and_then(|v| v.to_str().ok())
                        .map(|s| s.to_string());
                }
                return Ok(LogProbeInfo {
                    path,
                    exists: true,
                    status: 206,
                    size_bytes,
                    accept_ranges,
                    content_type,
                    last_modified,
                    hint: None,
                });
            } else if status == 405 && (200..300).contains(&s2) {
                size_bytes = r2
                    .headers()
                    .get(reqwest::header::CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok());
                return Ok(LogProbeInfo {
                    path,
                    exists: true,
                    status: s2,
                    size_bytes,
                    accept_ranges: false,
                    content_type,
                    last_modified,
                    hint: Some("服务端不支持 Range 分片，将使用流式读取".to_string()),
                });
            }
        }
    }

    if (200..300).contains(&status) {
        // 某些 OA 登录失效时可能 200 返回 HTML 登录页而非日志文件，给出温和提示
        let html_hint = content_type
            .as_deref()
            .map(|ct| ct.to_ascii_lowercase().contains("text/html"))
            .unwrap_or(false)
            .then(|| "返回类型为 text/html，请确认登录态是否有效或路径是否为真实日志文件".to_string());
        return Ok(LogProbeInfo {
            path,
            exists: true,
            status,
            size_bytes,
            accept_ranges,
            content_type,
            last_modified,
            hint: html_hint,
        });
    }

    let hint = if status == 404 {
        Some(
            "文件不存在，或当前登录账号非系统管理员（E9 对非管理员访问 /log/ 会返回 404）"
                .to_string(),
        )
    } else if matches!(status, 301 | 302 | 303 | 307 | 308) {
        Some("服务端返回重定向，可能是会话已失效或需重新登录".to_string())
    } else {
        Some(format!("服务端返回 HTTP {status}"))
    };

    Ok(LogProbeInfo {
        path,
        exists: false,
        status,
        size_bytes: None,
        accept_ranges: false,
        content_type,
        last_modified,
        hint,
    })
}

/// 探测基础日志路径（及可选指定日期的候选历史归档文件）。
pub fn probe_log_with_date(
    client: &OaClient,
    base_path: &str,
    date: Option<&str>,
) -> Result<(LogProbeInfo, Vec<LogProbeInfo>)> {
    let base_info = probe_log(client, base_path)?;
    let mut found_archives = Vec::new();
    if let Some(d) = date.map(str::trim).filter(|s| !s.is_empty()) {
        let candidates = build_date_candidates(base_path, d)?;
        for cand in candidates {
            if let Ok(info) = probe_log(client, &cand) {
                if info.exists {
                    found_archives.push(info);
                }
            }
        }
    }
    Ok((base_info, found_archives))
}

/// 自动解码日志字节（优先 UTF-8，若含非法 UTF-8 字节则按 GB18030 解码）。
pub fn decode_log_bytes(bytes: &[u8]) -> (String, &'static str) {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return (s.to_string(), "utf-8");
    }
    // 去掉末尾可能因字节截断导致的 1~3 字节残缺 UTF-8 尾巴再尝试一次
    for trim in 1..=3.min(bytes.len()) {
        if let Ok(s) = std::str::from_utf8(&bytes[..bytes.len() - trim]) {
            return (s.to_string(), "utf-8");
        }
    }
    let (cow, _, _) = encoding_rs::GB18030.decode(bytes);
    (cow.into_owned(), "gb18030")
}

/// 尾部读取结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogTailResult {
    pub path: String,
    pub size_bytes: Option<u64>,
    pub fetched_bytes: usize,
    pub used_range: bool,
    pub encoding: String,
    pub returned_lines: usize,
    pub content: String,
}

/// 读取日志文件末尾 `max_lines` 行（优先使用 HTTP Range 仅拉取末尾 `max_bytes` 字节）。
pub fn tail_log(
    client: &OaClient,
    env_id: &str,
    raw_path: &str,
    max_lines: usize,
    max_bytes: u64,
) -> Result<LogTailResult> {
    let path = validate_log_path(raw_path)?;
    let max_lines = max_lines.clamp(1, 2000);
    let max_bytes = max_bytes.clamp(MIN_TAIL_BYTES, MAX_TAIL_BYTES);

    // 压缩包需要先缓存到本地再解压取尾
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".zip") || lower.ends_with(".gz") {
        let sync = sync_log_to_cache(client, env_id, &path, DEFAULT_MAX_DOWNLOAD_BYTES)?;
        let (text, enc) = read_cached_text(&sync.cache_file, &path)?;
        let lines: Vec<&str> = text.lines().collect();
        let start_idx = lines.len().saturating_sub(max_lines);
        let content = lines[start_idx..].join("\n");
        return Ok(LogTailResult {
            path,
            size_bytes: sync.remote_size,
            fetched_bytes: sync.downloaded_bytes as usize,
            used_range: sync.used_range,
            encoding: enc.to_string(),
            returned_lines: lines.len() - start_idx,
            content,
        });
    }

    let probe = probe_log(client, &path)?;
    if !probe.exists {
        return Err(E9Error::Config(format!(
            "无法读取日志 {path}（HTTP {}）：{}",
            probe.status,
            probe.hint.unwrap_or_else(|| "文件不可访问".to_string())
        )));
    }

    if probe.accept_ranges {
        if let Some(total) = probe.size_bytes {
            if total == 0 {
                return Ok(LogTailResult {
                    path,
                    size_bytes: Some(0),
                    fetched_bytes: 0,
                    used_range: true,
                    encoding: "utf-8".to_string(),
                    returned_lines: 0,
                    content: String::new(),
                });
            }
            let start = total.saturating_sub(max_bytes);
            let range_hdr = format!("bytes={start}-{}", total - 1);
            let resp = client.send_raw(Method::GET, &path, Some(&range_hdr), CHUNK_TIMEOUT)?;
            let st = resp.status().as_u16();
            if st == 206 || (200..300).contains(&st) {
                let mut buf = Vec::with_capacity((total - start).min(max_bytes) as usize);
                resp.take(max_bytes + 64 * 1024)
                    .read_to_end(&mut buf)
                    .map_err(|_| E9Error::Network)?;
                let (decoded, enc) = decode_log_bytes(&buf);
                let mut lines: Vec<&str> = decoded.lines().collect();
                // 非文件头切片时丢弃第一行残缺行
                if start > 0 && lines.len() > 1 {
                    lines.remove(0);
                }
                let slice_start = lines.len().saturating_sub(max_lines);
                let content = lines[slice_start..].join("\n");
                return Ok(LogTailResult {
                    path,
                    size_bytes: Some(total),
                    fetched_bytes: buf.len(),
                    used_range: st == 206,
                    encoding: enc.to_string(),
                    returned_lines: lines.len() - slice_start,
                    content,
                });
            }
        }
    }

    // 回退：服务端不支持 Range，流式读取并用滚动窗口保留最后 max_bytes
    let resp = client.send_raw(Method::GET, &path, None, Duration::from_secs(60))?;
    let st = resp.status().as_u16();
    if st == 401 {
        return Err(E9Error::SessionExpired);
    }
    if !(200..300).contains(&st) {
        return Err(E9Error::HttpStatus(st));
    }
    let cap = max_bytes as usize;
    let mut ring = Vec::with_capacity(cap.min(512 * 1024));
    let mut chunk = [0u8; 32 * 1024];
    let mut total_read: usize = 0;
    let mut reader = resp.take(DEFAULT_MAX_DOWNLOAD_BYTES);
    loop {
        let n = reader.read(&mut chunk).map_err(|_| E9Error::Network)?;
        if n == 0 {
            break;
        }
        total_read += n;
        ring.extend_from_slice(&chunk[..n]);
        if ring.len() > cap * 2 {
            let drain = ring.len() - cap;
            ring.drain(..drain);
        }
    }
    if ring.len() > cap {
        let drain = ring.len() - cap;
        ring.drain(..drain);
    }
    let (decoded, enc) = decode_log_bytes(&ring);
    let mut lines: Vec<&str> = decoded.lines().collect();
    if total_read > ring.len() && lines.len() > 1 {
        lines.remove(0);
    }
    let slice_start = lines.len().saturating_sub(max_lines);
    let content = lines[slice_start..].join("\n");
    Ok(LogTailResult {
        path,
        size_bytes: probe.size_bytes.or(Some(total_read as u64)),
        fetched_bytes: total_read,
        used_range: false,
        encoding: enc.to_string(),
        returned_lines: lines.len() - slice_start,
        content,
    })
}

/// 缓存同步结果。
#[derive(Debug, Clone)]
pub struct CacheSyncResult {
    pub cache_file: PathBuf,
    pub downloaded_bytes: u64,
    pub remote_size: Option<u64>,
    pub used_range: bool,
    pub truncated: bool,
}

fn cache_dir_for(env_id: &str, path: &str) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(env_id.as_bytes());
    hasher.update(b":");
    hasher.update(path.as_bytes());
    let hex: String = hasher.finalize()[..12]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("oa-info")
        .join("log-cache")
        .join(hex)
}

/// 断点续传 + 增量追加同步远程日志到本地缓存文件。
pub fn sync_log_to_cache(
    client: &OaClient,
    env_id: &str,
    raw_path: &str,
    max_download_bytes: u64,
) -> Result<CacheSyncResult> {
    let path = validate_log_path(raw_path)?;
    let max_download_bytes = max_download_bytes.clamp(1024 * 1024, HARD_MAX_DOWNLOAD_BYTES);
    let dir = cache_dir_for(env_id, &path);
    fs::create_dir_all(&dir)
        .map_err(|e| E9Error::Config(format!("创建日志缓存目录失败：{e}")))?;

    let lock = lock_for_cache(&dir.to_string_lossy());
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());

    let data_path = dir.join("data.bin");
    let probe = probe_log(client, &path)?;
    if !probe.exists {
        return Err(E9Error::Config(format!(
            "无法下载日志 {path}（HTTP {}）：{}",
            probe.status,
            probe.hint.unwrap_or_else(|| "文件不可访问".to_string())
        )));
    }

    let mut local_len = fs::metadata(&data_path).map(|m| m.len()).unwrap_or(0);
    // 远程文件被轮转/截断变小时，重置本地缓存
    if let Some(remote_sz) = probe.size_bytes {
        if local_len > remote_sz {
            let _ = fs::remove_file(&data_path);
            local_len = 0;
        }
    }

    if probe.accept_ranges {
        let remote_sz = probe.size_bytes.unwrap_or(0);
        let target_end = remote_sz.min(max_download_bytes);
        let truncated = remote_sz > max_download_bytes;

        if local_len < target_end {
            let mut file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&data_path)
                .map_err(|e| E9Error::Config(format!("打开日志缓存文件失败：{e}")))?;
            file.seek(SeekFrom::Start(local_len))
                .map_err(|e| E9Error::Config(format!("定位日志缓存偏移失败：{e}")))?;

            let mut offset = local_len;
            while offset < target_end {
                let end = (offset + CHUNK_SIZE - 1).min(target_end - 1);
                let range_hdr = format!("bytes={offset}-{end}");
                let mut ok = false;
                let mut last_err = E9Error::Network;
                for _attempt in 0..MAX_CHUNK_RETRIES {
                    match client.send_raw(Method::GET, &path, Some(&range_hdr), CHUNK_TIMEOUT) {
                        Ok(mut resp) => {
                            let st = resp.status().as_u16();
                            if st == 401 {
                                return Err(E9Error::SessionExpired);
                            }
                            if st == 206 {
                                let mut chunk_buf = Vec::new();
                                if resp.read_to_end(&mut chunk_buf).is_ok() && !chunk_buf.is_empty()
                                {
                                    file.write_all(&chunk_buf).map_err(|e| {
                                        E9Error::Config(format!("写入日志缓存失败：{e}"))
                                    })?;
                                    offset += chunk_buf.len() as u64;
                                    ok = true;
                                    break;
                                }
                            } else {
                                last_err = E9Error::HttpStatus(st);
                            }
                        }
                        Err(e) => {
                            last_err = e;
                        }
                    }
                }
                if !ok {
                    // 保留已下载的部分字节供下次续传
                    let _ = file.flush();
                    return Err(last_err);
                }
            }
            let _ = file.flush();
            local_len = offset;
        }

        return Ok(CacheSyncResult {
            cache_file: data_path,
            downloaded_bytes: local_len,
            remote_size: probe.size_bytes,
            used_range: true,
            truncated,
        });
    }

    // 服务端不支持 Range：整文件流式拉取（带字节上限保护）
    let resp = client.send_raw(Method::GET, &path, None, Duration::from_secs(90))?;
    let st = resp.status().as_u16();
    if st == 401 {
        return Err(E9Error::SessionExpired);
    }
    if !(200..300).contains(&st) {
        return Err(E9Error::HttpStatus(st));
    }
    let tmp_path = dir.join("data.bin.tmp");
    let mut out = File::create(&tmp_path)
        .map_err(|e| E9Error::Config(format!("创建临时缓存文件失败：{e}")))?;
    let mut reader = resp.take(max_download_bytes);
    let written = std::io::copy(&mut reader, &mut out).map_err(|_| E9Error::Network)?;
    let _ = out.flush();
    drop(out);
    let _ = fs::rename(&tmp_path, &data_path);
    let truncated = probe
        .size_bytes
        .map(|sz| sz > written)
        .unwrap_or(written >= max_download_bytes);

    Ok(CacheSyncResult {
        cache_file: data_path,
        downloaded_bytes: written,
        remote_size: probe.size_bytes.or(Some(written)),
        used_range: false,
        truncated,
    })
}

/// 读取本地缓存文件为文本（自动解压 `.zip` / `.gz` 并转码 UTF-8 / GB18030）。
fn read_cached_text(cache_file: &Path, remote_path: &str) -> Result<(String, &'static str)> {
    let lower = remote_path.to_ascii_lowercase();
    if lower.ends_with(".zip") {
        let f = File::open(cache_file)
            .map_err(|e| E9Error::Config(format!("读取 zip 缓存失败：{e}")))?;
        let mut archive = zip::ZipArchive::new(f)
            .map_err(|e| E9Error::Config(format!("解析日志 zip 归档失败：{e}")))?;
        let mut merged = String::new();
        let mut enc = "utf-8";
        for i in 0..archive.len() {
            let entry = archive
                .by_index(i)
                .map_err(|e| E9Error::Config(format!("读取 zip 条目失败：{e}")))?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().to_string();
            let mut buf = Vec::new();
            entry
                .take(DEFAULT_MAX_DOWNLOAD_BYTES)
                .read_to_end(&mut buf)
                .map_err(|e| E9Error::Config(format!("解压 zip 条目失败：{e}")))?;
            let (text, e) = decode_log_bytes(&buf);
            enc = e;
            if archive.len() > 1 {
                merged.push_str(&format!("\n===== [zip:{name}] =====\n"));
            }
            merged.push_str(&text);
        }
        return Ok((merged, enc));
    }

    if lower.ends_with(".gz") {
        let f = File::open(cache_file)
            .map_err(|e| E9Error::Config(format!("读取 gz 缓存失败：{e}")))?;
        let gz = GzDecoder::new(f);
        let mut buf = Vec::new();
        gz.take(DEFAULT_MAX_DOWNLOAD_BYTES)
            .read_to_end(&mut buf)
            .map_err(|e| E9Error::Config(format!("解压 gz 日志失败：{e}")))?;
        return Ok(decode_log_bytes(&buf));
    }

    let bytes =
        fs::read(cache_file).map_err(|e| E9Error::Config(format!("读取日志缓存失败：{e}")))?;
    Ok(decode_log_bytes(&bytes))
}

/// 单条搜索命中结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogMatch {
    pub line_number: usize,
    pub snippet: String,
}

/// 日志搜索结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogSearchResult {
    pub path: String,
    pub keyword: String,
    pub encoding: String,
    pub remote_size: Option<u64>,
    pub downloaded_bytes: u64,
    pub used_range: bool,
    pub truncated_download: bool,
    pub total_lines: usize,
    pub total_matches: usize,
    pub matches: Vec<LogMatch>,
}

/// 断点续传/增量同步日志到本地缓存后，按关键字搜索并返回上下文。
#[allow(clippy::too_many_arguments)]
pub fn search_log(
    client: &OaClient,
    env_id: &str,
    raw_path: &str,
    keyword: &str,
    context_lines: usize,
    max_matches: usize,
    from_tail: bool,
    max_download_bytes: u64,
) -> Result<LogSearchResult> {
    let kw = keyword.trim();
    if kw.is_empty() {
        return Err(E9Error::Config("搜索关键字不能为空".to_string()));
    }
    let path = validate_log_path(raw_path)?;
    let context_lines = context_lines.min(20);
    let max_matches = max_matches.clamp(1, 200);

    let sync = sync_log_to_cache(client, env_id, &path, max_download_bytes)?;
    let (text, enc) = read_cached_text(&sync.cache_file, &path)?;
    let lines: Vec<&str> = text.lines().collect();
    let total_lines = lines.len();
    let kw_lower = kw.to_ascii_lowercase();

    let mut hit_indices: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter_map(|(idx, line)| {
            if line.to_ascii_lowercase().contains(&kw_lower) {
                Some(idx)
            } else {
                None
            }
        })
        .collect();

    let total_matches = hit_indices.len();
    if from_tail {
        hit_indices.reverse();
    }
    hit_indices.truncate(max_matches);
    if from_tail {
        // 输出按行号正序，阅读更自然
        hit_indices.reverse();
    }

    let matches: Vec<LogMatch> = hit_indices
        .into_iter()
        .map(|idx| {
            let start = idx.saturating_sub(context_lines);
            let end = (idx + context_lines + 1).min(total_lines);
            let snippet = (start..end)
                .map(|i| {
                    let marker = if i == idx { ">" } else { " " };
                    format!("{marker} {:>6} | {}", i + 1, lines[i])
                })
                .collect::<Vec<_>>()
                .join("\n");
            LogMatch {
                line_number: idx + 1,
                snippet,
            }
        })
        .collect();

    Ok(LogSearchResult {
        path,
        keyword: kw.to_string(),
        encoding: enc.to_string(),
        remote_size: sync.remote_size,
        downloaded_bytes: sync.downloaded_bytes,
        used_range: sync.used_range,
        truncated_download: sync.truncated,
        total_lines,
        total_matches,
        matches,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_log_path_checks_prefix_and_traversal() {
        assert_eq!(
            validate_log_path("/log/customlog/newbee/newbeelog").unwrap(),
            "/log/customlog/newbee/newbeelog"
        );
        assert_eq!(
            validate_log_path("weaver/weaver.log").unwrap(),
            "/weaver/weaver.log"
        );
        assert!(validate_log_path("/WEB-INF/prop/weaver.properties").is_err());
        assert!(validate_log_path("/log/../../WEB-INF/web.xml").is_err());
        assert!(validate_log_path("/log/customlog?foo=1").is_err());
    }

    #[test]
    fn build_date_candidates_supports_yymmdd_and_yyyymmdd() {
        let c1 = build_date_candidates("/log/customlog/newbee/newbeelog", "2026-12-30").unwrap();
        assert_eq!(c1[0], "/log/customlog/newbee/newbeelog_261230");
        assert!(c1.contains(&"/log/customlog/newbee/newbeelog_20261230".to_string()));
        assert!(c1.contains(&"/log/customlog/newbee/newbeelog.2026-12-30".to_string()));
        assert!(c1.contains(&"/log/customlog/newbee/newbeelog_202612.zip".to_string()));

        let c2 = build_date_candidates("/log/customlog/newbee/newbeelog", "261230").unwrap();
        assert_eq!(c2[0], "/log/customlog/newbee/newbeelog_261230");
        assert!(c2.contains(&"/log/customlog/newbee/newbeelog_20261230".to_string()));

        let c3 = build_date_candidates("/log/customlog/customlog", "2023-05").unwrap();
        assert_eq!(c3[0], "/log/customlog/customlog_202305.zip");
    }

    #[test]
    fn decode_log_bytes_handles_utf8_and_gbk() {
        let (s, enc) = decode_log_bytes("2026-12-30 测试日志".as_bytes());
        assert_eq!(enc, "utf-8");
        assert_eq!(s, "2026-12-30 测试日志");

        let (gbk_bytes, _, _) = encoding_rs::GB18030.encode("2026-12-30 中文报错");
        let (s2, enc2) = decode_log_bytes(&gbk_bytes);
        assert_eq!(enc2, "gb18030");
        assert_eq!(s2, "2026-12-30 中文报错");
    }
}
