//! 远程 SVN 仓库只读直查模块（免全量检出）：
//!
//! - 自动探测本机 `svn` 命令行工具（优先 PATH，其次 Windows TortoiseSVN 默认路径）；
//! - 未传账号密码时自动复用小乌龟（TortoiseSVN）在 `%APPDATA%\Subversion\auth\` 中缓存的登录态；
//! - 若遇到认证失败（`E170001` / `E215004` / 401 / 403），返回 [`SvnError::AuthRequired`]，
//!   由桌面端弹出账号密码验证框并可选保存至系统钥匙串（`SecretKind::SvnAuth`）；
//! - 严格只读：仅封装 `svn list` / `svn cat` / `svn log` / `svn diff`，绝不执行任何写操作。

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// 目录树缓存有效期（5 分钟，避免同一仓库反复递归 `svn list -R`）。
const TREE_CACHE_TTL: Duration = Duration::from_secs(300);
/// 单次读取源码最大字节数（128 KiB）。
const MAX_READ_BYTES: usize = 128 * 1024;
/// 单次 diff 最大字符数。
const MAX_DIFF_CHARS: usize = 40_000;

/// 明确的二进制文件扩展名黑名单（跳过读取，避免二进制乱码污染 AI 上下文）。
const BINARY_EXTS: &[&str] = &[
    ".jar", ".war", ".ear", ".class", ".zip", ".tar", ".gz", ".7z", ".rar", ".exe", ".dll", ".so",
    ".dylib", ".png", ".jpg", ".jpeg", ".gif", ".bmp", ".ico", ".webp", ".pdf", ".doc", ".docx",
    ".xls", ".xlsx", ".ppt", ".pptx", ".ttf", ".otf", ".woff", ".woff2", ".mp3", ".mp4", ".avi",
];

/// SVN 认证凭证（仅内存与系统钥匙串流转，绝不打印日志或写入 config.json）。
#[derive(Clone, Serialize, Deserialize)]
pub struct SvnCreds {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for SvnCreds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SvnCreds")
            .field("username", &self.username)
            .field("password", &"***")
            .finish()
    }
}

/// SVN 操作错误类型。
#[derive(Debug, Clone)]
pub enum SvnError {
    /// 需要账号密码认证（未缓存凭证或已保存凭证失效）。
    AuthRequired(String),
    /// 本机未找到 svn 命令行工具。
    MissingCli(String),
    /// 其他错误（网络不可达、路径不存在、二进制文件等）。
    Failed(String),
}

impl std::fmt::Display for SvnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AuthRequired(m) | Self::MissingCli(m) | Self::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for SvnError {}

pub type SvnResult<T> = std::result::Result<T, SvnError>;

static SVN_BIN_CACHE: OnceLock<PathBuf> = OnceLock::new();

/// 探测本机可用的 `svn` 可执行文件路径（成功结果进程级缓存，避免每次调用额外派生探测进程）。
pub fn find_svn_binary() -> SvnResult<PathBuf> {
    if let Some(cached) = SVN_BIN_CACHE.get() {
        return Ok(cached.clone());
    }
    // 1) 尝试直接从 PATH 查找
    if command_exists("svn") {
        let pb = PathBuf::from("svn");
        let _ = SVN_BIN_CACHE.set(pb.clone());
        return Ok(pb);
    }
    // 2) Windows 常见 TortoiseSVN / VisualSVN / SlikSvn 安装路径
    #[cfg(windows)]
    {
        let candidates = [
            r"C:\Program Files\TortoiseSVN\bin\svn.exe",
            r"C:\Program Files (x86)\TortoiseSVN\bin\svn.exe",
            r"C:\Program Files\SlikSvn\bin\svn.exe",
            r"C:\Program Files\VisualSVN\bin\svn.exe",
        ];
        for p in candidates {
            let pb = PathBuf::from(p);
            if pb.exists() {
                let _ = SVN_BIN_CACHE.set(pb.clone());
                return Ok(pb);
            }
        }
    }
    Err(SvnError::MissingCli(
        "本机未找到 svn 命令行工具。请在安装或修复 TortoiseSVN（小乌龟）时勾选「command line client tools」，或安装 Subversion CLI 后重试。".to_string(),
    ))
}

fn command_exists(bin: &str) -> bool {
    let mut cmd = Command::new(bin);
    cmd.arg("--version").arg("--quiet");
    apply_no_window(&mut cmd);
    cmd.output().is_ok_and(|o| o.status.success())
}

#[cfg(windows)]
fn apply_no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn apply_no_window(_cmd: &mut Command) {}

/// 拼接 SVN 仓库根地址与子路径，自动防止路径穿越（`..`）。
pub fn join_svn_url(base_url: &str, subpath: &str) -> SvnResult<String> {
    let base = base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err(SvnError::Failed("客户卡片未配置 SVN 地址。".to_string()));
    }
    let clean_sub = subpath.trim().trim_start_matches('/').trim_end_matches('/');
    if clean_sub.is_empty() {
        return Ok(base.to_string());
    }
    for seg in clean_sub.split('/') {
        if seg == ".." {
            return Err(SvnError::Failed("子路径不允许包含 `..` 越界段。".to_string()));
        }
    }
    Ok(format!("{base}/{clean_sub}"))
}

/// 判断 SVN stderr 是否属于认证/授权失败。
pub fn is_svn_auth_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("e170001")
        || lower.contains("e215004")
        || lower.contains("authentication failed")
        || lower.contains("authorization failed")
        || lower.contains("no more credentials")
        || lower.contains("unable to connect") && (lower.contains("401") || lower.contains("403"))
        || stderr.contains("认证失败")
        || stderr.contains("无法认证")
        || stderr.contains("授权失败")
        || stderr.contains("没有更多凭证")
}

/// 执行只读 SVN 子命令（自动注入 `--non-interactive` 与自签名证书信任参数）。
///
/// 优先使用 `--password-from-stdin` 传递密码，避免明文密码暴露在进程命令行参数中；
/// 若遇到极老旧 SVN 客户端不支持该选项，自动回退一次。
fn run_svn(args: &[&str], creds: Option<&SvnCreds>) -> SvnResult<Vec<u8>> {
    let bin = find_svn_binary()?;
    let output = run_svn_once(&bin, args, creds, true)?;
    let output = if !output.status.success() && creds.is_some() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.to_ascii_lowercase().contains("password-from-stdin") {
            run_svn_once(&bin, args, creds, false)?
        } else {
            output
        }
    } else {
        output
    };

    if output.status.success() {
        return Ok(output.stdout);
    }

    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if is_svn_auth_error(&stderr) {
        return Err(SvnError::AuthRequired(if stderr.is_empty() {
            "SVN 仓库需要账号密码认证".to_string()
        } else {
            stderr
        }));
    }
    Err(SvnError::Failed(if stderr.is_empty() {
        format!("svn 命令执行失败（退出码：{:?}）", output.status.code())
    } else {
        stderr
    }))
}

fn run_svn_once(
    bin: &PathBuf,
    args: &[&str],
    creds: Option<&SvnCreds>,
    password_via_stdin: bool,
) -> SvnResult<std::process::Output> {
    let mut cmd = Command::new(bin);
    apply_no_window(&mut cmd);
    cmd.arg("--non-interactive");
    cmd.arg("--trust-server-cert-failures=unknown-ca,cn-mismatch,expired,not-yet-valid,other");
    if let Some(c) = creds {
        cmd.arg("--username").arg(&c.username);
        if password_via_stdin {
            cmd.arg("--password-from-stdin");
        } else {
            cmd.arg("--password").arg(&c.password);
        }
        cmd.arg("--no-auth-cache");
    }
    cmd.args(args);

    if password_via_stdin {
        if let Some(c) = creds {
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = cmd
                .spawn()
                .map_err(|e| SvnError::Failed(format!("启动 svn 命令失败：{e}")))?;
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(c.password.as_bytes());
                let _ = stdin.write_all(b"\n");
            }
            return child
                .wait_with_output()
                .map_err(|e| SvnError::Failed(format!("等待 svn 命令失败：{e}")));
        }
    }

    cmd.output()
        .map_err(|e| SvnError::Failed(format!("启动 svn 命令失败：{e}")))
}

/// 列出 SVN 指定目录的内容（支持单层或递归）。
pub fn svn_list(
    base_url: &str,
    subpath: &str,
    recursive: bool,
    max_entries: usize,
    creds: Option<&SvnCreds>,
) -> SvnResult<Value> {
    let url = join_svn_url(base_url, subpath)?;
    let depth = if recursive { "infinity" } else { "immediates" };
    let stdout = run_svn(&["list", "--depth", depth, &url], creds)?;
    let text = String::from_utf8_lossy(&stdout);
    let all_lines: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect();
    let total = all_lines.len();
    let limit = max_entries.clamp(1, 500);
    let truncated = total > limit;
    let items: Vec<Value> = all_lines
        .into_iter()
        .take(limit)
        .map(|p| {
            let is_dir = p.ends_with('/');
            json!({
                "path": p.trim_end_matches('/'),
                "is_dir": is_dir,
            })
        })
        .collect();
    Ok(json!({
        "url": url,
        "recursive": recursive,
        "total": total,
        "returned": items.len(),
        "truncated": truncated,
        "entries": items,
    }))
}

struct TreeCacheEntry {
    fetched_at: Instant,
    paths: Vec<String>,
}

static TREE_CACHE: OnceLock<Mutex<HashMap<String, TreeCacheEntry>>> = OnceLock::new();

fn get_or_fetch_tree(url: &str, creds: Option<&SvnCreds>) -> SvnResult<Vec<String>> {
    let cache = TREE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(map) = cache.lock() {
        if let Some(entry) = map.get(url) {
            if entry.fetched_at.elapsed() < TREE_CACHE_TTL {
                return Ok(entry.paths.clone());
            }
        }
    }
    let stdout = run_svn(&["list", "--depth", "infinity", url], creds)?;
    let text = String::from_utf8_lossy(&stdout);
    let paths: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.ends_with('/'))
        .map(ToString::to_string)
        .collect();
    if let Ok(mut map) = cache.lock() {
        map.insert(
            url.to_string(),
            TreeCacheEntry {
                fetched_at: Instant::now(),
                paths: paths.clone(),
            },
        );
    }
    Ok(paths)
}

/// 按关键词/Java 类名在 SVN 仓库中检索文件路径（内置 5 分钟目录树缓存）。
pub fn svn_find_files(
    base_url: &str,
    keyword: &str,
    subpath: &str,
    max_results: usize,
    creds: Option<&SvnCreds>,
) -> SvnResult<Value> {
    let kw = keyword.trim();
    if kw.is_empty() {
        return Err(SvnError::Failed("缺少必填参数 keyword（文件名或类名关键词）".to_string()));
    }
    let url = join_svn_url(base_url, subpath)?;
    let all_files = get_or_fetch_tree(&url, creds)?;
    // 支持传 Java 全限定名（com.sxebu.bip.action.Foo -> 同时匹配 com/sxebu/bip/action/Foo 或 Foo）
    let normalized_kw = kw.replace('.', "/").to_ascii_lowercase();
    let short_name = kw
        .rsplit(['.', '/', '\\'])
        .next()
        .unwrap_or(kw)
        .to_ascii_lowercase();

    let limit = max_results.clamp(1, 200);
    let mut exact_matches: Vec<String> = Vec::new();
    let mut partial_matches: Vec<String> = Vec::new();

    for path in &all_files {
        let lower = path.to_ascii_lowercase();
        if lower.contains(&normalized_kw) {
            exact_matches.push(path.clone());
        } else if !short_name.is_empty() && lower.contains(&short_name) {
            partial_matches.push(path.clone());
        }
    }

    exact_matches.extend(partial_matches);
    let total_matched = exact_matches.len();
    let files: Vec<String> = exact_matches.into_iter().take(limit).collect();

    Ok(json!({
        "url": url,
        "keyword": kw,
        "scanned_files_total": all_files.len(),
        "matched_total": total_matched,
        "returned": files.len(),
        "files": files,
    }))
}

/// 远程免检出直接读取 SVN 指定源码文件（支持版本号与按行号范围切片）。
pub fn svn_read_file(
    base_url: &str,
    file_path: &str,
    revision: Option<&str>,
    start_line: Option<usize>,
    end_line: Option<usize>,
    creds: Option<&SvnCreds>,
) -> SvnResult<Value> {
    let fp = file_path.trim();
    if fp.is_empty() {
        return Err(SvnError::Failed("缺少必填参数 file_path".to_string()));
    }
    let lower_fp = fp.to_ascii_lowercase();
    if BINARY_EXTS.iter().any(|ext| lower_fp.ends_with(ext)) {
        return Err(SvnError::Failed(format!(
            "文件「{fp}」属于二进制格式，已跳过读取。"
        )));
    }

    let url = join_svn_url(base_url, fp)?;
    let rev_clean = revision.map(str::trim).filter(|s| !s.is_empty());
    let stdout = if let Some(rev) = rev_clean {
        run_svn(&["cat", "-r", rev, &url], creds)?
    } else {
        run_svn(&["cat", &url], creds)?
    };

    // 检查前 4KB 是否含 NUL 字节以拦截未在扩展名黑名单中的二进制文件
    if stdout.iter().take(4096).any(|&b| b == 0) {
        return Err(SvnError::Failed(format!(
            "文件「{fp}」检测到二进制内容（NUL 字节），已拒绝读取。"
        )));
    }

    let total_bytes = stdout.len();
    let text = String::from_utf8_lossy(&stdout);
    let lines: Vec<&str> = text.lines().collect();
    let total_lines = lines.len();

    let start = start_line.unwrap_or(1).max(1);
    let default_end = (start + 299).min(total_lines.max(1));
    let end = end_line.unwrap_or(default_end).min(total_lines).max(start.saturating_sub(1));

    let mut out_buf = String::new();
    let mut actual_end = start.saturating_sub(1);
    let mut truncated = end < total_lines;

    if start <= total_lines {
        for (idx, line) in lines[(start - 1)..end].iter().enumerate() {
            let line_no = start + idx;
            let formatted = format!("{line_no:>4} | {line}\n");
            if out_buf.len() + formatted.len() > MAX_READ_BYTES {
                truncated = true;
                break;
            }
            out_buf.push_str(&formatted);
            actual_end = line_no;
        }
    }

    Ok(json!({
        "url": url,
        "file_path": fp,
        "revision": rev_clean.unwrap_or("HEAD"),
        "total_bytes": total_bytes,
        "total_lines": total_lines,
        "start_line": start,
        "end_line": actual_end,
        "truncated": truncated,
        "content": out_buf,
    }))
}

/// 查询 SVN 仓库或指定文件的提交历史（可选查询某次修订版本的代码 Diff）。
pub fn svn_log(
    base_url: &str,
    subpath: &str,
    limit: usize,
    include_changed_paths: bool,
    diff_revision: Option<&str>,
    creds: Option<&SvnCreds>,
) -> SvnResult<Value> {
    let url = join_svn_url(base_url, subpath)?;

    // 若指定了 diff_revision，则直接返回该次提交的源码变更 Diff
    if let Some(rev) = diff_revision.map(str::trim).filter(|s| !s.is_empty()) {
        let rev_num = rev.trim_start_matches(['r', 'R']);
        let stdout = run_svn(&["diff", "-c", rev_num, &url], creds)?;
        let raw_diff = String::from_utf8_lossy(&stdout);
        let truncated = raw_diff.chars().count() > MAX_DIFF_CHARS;
        let diff_text: String = raw_diff.chars().take(MAX_DIFF_CHARS).collect();
        return Ok(json!({
            "url": url,
            "revision": rev_num,
            "truncated": truncated,
            "diff": diff_text,
        }));
    }

    let limit_str = limit.clamp(1, 50).to_string();
    let mut args = vec!["log", "-l", limit_str.as_str()];
    if include_changed_paths {
        args.push("-v");
    }
    args.push(&url);

    let stdout = run_svn(&args, creds)?;
    let log_text = String::from_utf8_lossy(&stdout).to_string();

    Ok(json!({
        "url": url,
        "limit": limit.clamp(1, 50),
        "include_changed_paths": include_changed_paths,
        "log": log_text,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_svn_url_handles_slashes_and_blocks_traversal() {
        assert_eq!(
            join_svn_url("https://svn.example.com/repo/", "/src/Main.java").unwrap(),
            "https://svn.example.com/repo/src/Main.java"
        );
        assert_eq!(
            join_svn_url("https://svn.example.com/repo", "").unwrap(),
            "https://svn.example.com/repo"
        );
        assert!(join_svn_url("https://svn.example.com/repo", "../secret").is_err());
    }

    #[test]
    fn auth_error_detection_recognizes_standard_svn_codes() {
        assert!(is_svn_auth_error("svn: E170001: Authentication failed"));
        assert!(is_svn_auth_error("svn: E215004: No more credentials or we tried too many times."));
        assert!(is_svn_auth_error("svn: E170013: Unable to connect ... 401 Unauthorized"));
        assert!(!is_svn_auth_error("svn: E200009: Could not list all targets"));
    }
}
