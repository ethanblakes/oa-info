//! 远程 Git 仓库只读直查模块（免全量工作区检出，同时兼容 HTTP(S) 与 SSH）：
//!
//! - 首次查询时在 `{cache_dir}/oa-info/git-cache/` 执行超轻量无 Blob 裸克隆
//!   （`git clone --bare --filter=blob:none`，老旧 Git 服务端自动降级 `--bare --depth=1`）；
//! - 后续按需 `git fetch` 增量同步（60 秒冷却），目录检索纯本地毫秒级完成，读文件时按需拉取单个 blob；
//! - **SSH 仓库**（`git@...` / `ssh://...`）：自动复用本机 `~/.ssh/` 密钥与 `ssh-agent`；
//! - **HTTP(S) 仓库**：优先复用本机 Git Credential Manager；认证失败时返回 [`GitError::AuthRequired`]，
//!   由桌面端弹出账号/Token 验证框并可选加密保存至系统钥匙串（`SecretKind::GitAuth`）；
//! - 凭证仅通过临时 HTTP Basic Header 传递，**绝不写入本地裸仓 `.git/config` 或 `config.json`**；
//! - 严格只读：仅封装 `ls-tree` / `show` / `log` / `branch`，绝不执行任何写操作。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// 同一仓库增量 fetch 最小冷却间隔（60 秒）。
const FETCH_COOLDOWN: Duration = Duration::from_secs(60);
/// 单次读取源码最大字节数（128 KiB）。
const MAX_READ_BYTES: usize = 128 * 1024;
/// 单次 diff 最大字符数。
const MAX_DIFF_CHARS: usize = 40_000;

/// 明确的二进制文件扩展名黑名单。
const BINARY_EXTS: &[&str] = &[
    ".jar", ".war", ".ear", ".class", ".zip", ".tar", ".gz", ".7z", ".rar", ".exe", ".dll", ".so",
    ".dylib", ".png", ".jpg", ".jpeg", ".gif", ".bmp", ".ico", ".webp", ".pdf", ".doc", ".docx",
    ".xls", ".xlsx", ".ppt", ".pptx", ".ttf", ".otf", ".woff", ".woff2", ".mp3", ".mp4", ".avi",
];

/// Git HTTP(S) 认证凭证（账号 + 密码或 Personal Access Token；绝不打印日志或写入 config.json）。
#[derive(Clone, Serialize, Deserialize)]
pub struct GitCreds {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for GitCreds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitCreds")
            .field("username", &self.username)
            .field("password", &"***")
            .finish()
    }
}

/// Git 操作错误类型。
#[derive(Debug, Clone)]
pub enum GitError {
    /// HTTP(S) 仓库需要账号密码或 Personal Access Token 认证。
    AuthRequired(String),
    /// 本机未找到 git 命令行工具。
    MissingCli(String),
    /// 其他错误（网络不可达、SSH 密钥未配置、路径/分支不存在等）。
    Failed(String),
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AuthRequired(m) | Self::MissingCli(m) | Self::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for GitError {}

pub type GitResult<T> = std::result::Result<T, GitError>;

/// 判断是否为 SSH 协议的 Git 地址（`git@host:...` 或 `ssh://...`）。
pub fn is_ssh_url(url: &str) -> bool {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("ssh://")
        || lower.starts_with("git@")
        || (!lower.starts_with("http://")
            && !lower.starts_with("https://")
            && trimmed.contains(':')
            && trimmed.contains('@'))
}

static GIT_BIN_CACHE: OnceLock<PathBuf> = OnceLock::new();

/// 探测本机可用的 `git` 可执行文件路径（成功结果进程级缓存，避免每次调用额外派生探测进程）。
pub fn find_git_binary() -> GitResult<PathBuf> {
    if let Some(cached) = GIT_BIN_CACHE.get() {
        return Ok(cached.clone());
    }
    if command_exists("git") {
        let pb = PathBuf::from("git");
        let _ = GIT_BIN_CACHE.set(pb.clone());
        return Ok(pb);
    }
    #[cfg(windows)]
    {
        let candidates = [
            r"C:\Program Files\Git\cmd\git.exe",
            r"C:\Program Files\Git\bin\git.exe",
            r"C:\Program Files (x86)\Git\cmd\git.exe",
            r"C:\Program Files (x86)\Git\bin\git.exe",
        ];
        for p in candidates {
            let pb = PathBuf::from(p);
            if pb.exists() {
                let _ = GIT_BIN_CACHE.set(pb.clone());
                return Ok(pb);
            }
        }
    }
    Err(GitError::MissingCli(
        "本机未找到 git 命令行工具，请安装 Git（Windows 推荐 Git for Windows）后重试。".to_string(),
    ))
}

fn command_exists(bin: &str) -> bool {
    let mut cmd = Command::new(bin);
    cmd.arg("--version");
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

/// 规范化仓库内相对路径，拦截 `..` 越界。
pub fn sanitize_repo_path(subpath: &str) -> GitResult<String> {
    let clean = subpath
        .trim()
        .replace('\\', "/")
        .trim_start_matches('/')
        .trim_end_matches('/')
        .to_string();
    for seg in clean.split('/') {
        if seg == ".." {
            return Err(GitError::Failed("路径不允许包含 `..` 越界段。".to_string()));
        }
    }
    Ok(clean)
}

/// 判断 Git stderr 是否属于 HTTP(S) 认证失败。
pub fn is_git_auth_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("authentication failed")
        || lower.contains("could not read username")
        || lower.contains("could not read password")
        || lower.contains("terminal prompts disabled")
        || lower.contains("http basic: access denied")
        || lower.contains("invalid username or password")
        || lower.contains("logon failed")
        || lower.contains("returned error: 401")
        || lower.contains("returned error: 403")
        || stderr.contains("认证失败")
        || stderr.contains("权限不足")
}

/// 执行只读 Git 命令（自动禁用交互提示，支持 HTTP Basic Header 与 SSH BatchMode）。
fn run_git(
    args: &[&str],
    repo_url_for_auth: &str,
    creds: Option<&GitCreds>,
) -> GitResult<Vec<u8>> {
    let bin = find_git_binary()?;
    let mut cmd = Command::new(bin);
    apply_no_window(&mut cmd);
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.env("GCM_INTERACTIVE", "never");

    let ssh_mode = is_ssh_url(repo_url_for_auth);
    if ssh_mode {
        if std::env::var_os("GIT_SSH_COMMAND").is_none() {
            cmd.env(
                "GIT_SSH_COMMAND",
                "ssh -o BatchMode=yes -o StrictHostKeyChecking=accept-new",
            );
        }
    } else {
        // 通过环境变量注入临时 Git 配置，避免 Authorization 头暴露在进程命令行参数中
        if let Some(c) = creds {
            let encoded = BASE64.encode(format!("{}:{}", c.username, c.password));
            cmd.env("GIT_CONFIG_COUNT", "3")
                .env("GIT_CONFIG_KEY_0", "http.sslVerify")
                .env("GIT_CONFIG_VALUE_0", "false")
                .env("GIT_CONFIG_KEY_1", "credential.helper")
                .env("GIT_CONFIG_VALUE_1", "")
                .env("GIT_CONFIG_KEY_2", "http.extraHeader")
                .env("GIT_CONFIG_VALUE_2", format!("Authorization: Basic {encoded}"));
        } else {
            cmd.env("GIT_CONFIG_COUNT", "1")
                .env("GIT_CONFIG_KEY_0", "http.sslVerify")
                .env("GIT_CONFIG_VALUE_0", "false");
        }
    }

    cmd.args(args);

    let output = cmd
        .output()
        .map_err(|e| GitError::Failed(format!("启动 git 命令失败：{e}")))?;

    if output.status.success() {
        return Ok(output.stdout);
    }

    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !ssh_mode && is_git_auth_error(&stderr) {
        return Err(GitError::AuthRequired(if stderr.is_empty() {
            "Git HTTP(S) 仓库需要账号密码或 Personal Access Token 认证".to_string()
        } else {
            stderr
        }));
    }
    if ssh_mode
        && (stderr.to_ascii_lowercase().contains("permission denied")
            || stderr.to_ascii_lowercase().contains("publickey"))
    {
        return Err(GitError::Failed(format!(
            "SSH 密钥认证失败：请确认本机已配置对应 Git 服务器的 SSH Key（~/.ssh/）并已加入 ssh-agent。原始错误：{stderr}"
        )));
    }
    Err(GitError::Failed(if stderr.is_empty() {
        format!("git 命令执行失败（退出码：{:?}）", output.status.code())
    } else {
        stderr
    }))
}

fn cache_dir_for_url(git_url: &str) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(git_url.trim().as_bytes());
    let hex: String = hasher
        .finalize()
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("oa-info")
        .join("git-cache")
        .join(format!("repo-{hex}.git"))
}

struct RepoLockEntry {
    lock: Arc<Mutex<Option<Instant>>>,
}

static REPO_LOCKS: OnceLock<Mutex<HashMap<String, RepoLockEntry>>> = OnceLock::new();

fn repo_lock_for(key: &str) -> Arc<Mutex<Option<Instant>>> {
    let map_lock = REPO_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = map_lock.lock().unwrap_or_else(|e| e.into_inner());
    map.entry(key.to_string())
        .or_insert_with(|| RepoLockEntry {
            lock: Arc::new(Mutex::new(None)),
        })
        .lock
        .clone()
}

/// 确保目标 Git 仓库已轻量裸缓存至本地，并按需增量 fetch 最新分支/提交。
fn ensure_repo_cached(git_url: &str, creds: Option<&GitCreds>) -> GitResult<PathBuf> {
    let url = git_url.trim();
    if url.is_empty() {
        return Err(GitError::Failed("客户卡片未配置 Git 地址。".to_string()));
    }
    let dir = cache_dir_for_url(url);
    let dir_str = dir.to_string_lossy().to_string();
    let lock = repo_lock_for(&dir_str);
    let mut last_fetch = lock.lock().unwrap_or_else(|e| e.into_inner());

    let head_exists = dir.join("HEAD").exists();
    if !head_exists {
        if dir.exists() {
            let _ = fs::remove_dir_all(&dir);
        }
        if let Some(parent) = dir.parent() {
            let _ = fs::create_dir_all(parent);
        }
        // 优先尝试无 Blob 裸克隆（极速、极省空间）
        let blobless = run_git(
            &["clone", "--bare", "--filter=blob:none", url, &dir_str],
            url,
            creds,
        );
        match blobless {
            Ok(_) => {
                *last_fetch = Some(Instant::now());
                return Ok(dir);
            }
            Err(GitError::AuthRequired(e)) => {
                let _ = fs::remove_dir_all(&dir);
                return Err(GitError::AuthRequired(e));
            }
            Err(GitError::MissingCli(e)) => return Err(GitError::MissingCli(e)),
            Err(_) => {
                // 老旧 Git 服务端不支持 partial clone，自动降级为浅克隆 --depth=1 --bare
                let _ = fs::remove_dir_all(&dir);
                run_git(&["clone", "--bare", "--depth=1", url, &dir_str], url, creds)?;
                *last_fetch = Some(Instant::now());
                return Ok(dir);
            }
        }
    }

    let need_fetch = last_fetch
        .map(|t| t.elapsed() >= FETCH_COOLDOWN)
        .unwrap_or(true);
    if need_fetch {
        let fetch_res = run_git(
            &[
                "--git-dir",
                &dir_str,
                "fetch",
                "--prune",
                "origin",
                "+refs/heads/*:refs/heads/*",
                "+refs/tags/*:refs/tags/*",
            ],
            url,
            creds,
        );
        match fetch_res {
            Ok(_) => {
                *last_fetch = Some(Instant::now());
            }
            Err(GitError::AuthRequired(e)) => return Err(GitError::AuthRequired(e)),
            Err(_) => {
                // 回退简单 fetch
                let _ = run_git(&["--git-dir", &dir_str, "fetch", "--prune"], url, creds);
                *last_fetch = Some(Instant::now());
            }
        }
    }
    Ok(dir)
}

fn list_branches(dir: &Path, url: &str) -> Vec<String> {
    let dir_str = dir.to_string_lossy();
    run_git(
        &["--git-dir", &dir_str, "branch", "--format=%(refname:short)"],
        url,
        None,
    )
    .ok()
    .map(|bytes| {
        String::from_utf8_lossy(&bytes)
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect()
    })
    .unwrap_or_default()
}

/// 列出 Git 指定分支与目录的内容。
pub fn git_list(
    git_url: &str,
    subpath: &str,
    git_ref: Option<&str>,
    recursive: bool,
    max_entries: usize,
    creds: Option<&GitCreds>,
) -> GitResult<Value> {
    let dir = ensure_repo_cached(git_url, creds)?;
    let dir_str = dir.to_string_lossy().to_string();
    let clean_sub = sanitize_repo_path(subpath)?;
    let target_ref = git_ref
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("HEAD");

    let tree_spec = if clean_sub.is_empty() {
        target_ref.to_string()
    } else {
        format!("{target_ref}:{clean_sub}")
    };

    let mut args = vec!["--git-dir", &dir_str, "ls-tree"];
    if recursive {
        args.push("-r");
    }
    args.push(&tree_spec);

    let stdout = run_git(&args, git_url, creds)?;
    let text = String::from_utf8_lossy(&stdout);
    let mut entries_all: Vec<Value> = Vec::new();
    for line in text.lines() {
        let Some((meta, name)) = line.split_once('\t') else {
            continue;
        };
        let mut parts = meta.split_whitespace();
        let _mode = parts.next();
        let obj_type = parts.next().unwrap_or("");
        let is_dir = obj_type == "tree";
        let full_path = if clean_sub.is_empty() {
            name.to_string()
        } else {
            format!("{clean_sub}/{name}")
        };
        entries_all.push(json!({
            "path": full_path,
            "is_dir": is_dir,
        }));
    }

    let total = entries_all.len();
    let limit = max_entries.clamp(1, 500);
    let truncated = total > limit;
    let items: Vec<Value> = entries_all.into_iter().take(limit).collect();

    Ok(json!({
        "git_url": git_url,
        "ref": target_ref,
        "branches": list_branches(&dir, git_url),
        "recursive": recursive,
        "total": total,
        "returned": items.len(),
        "truncated": truncated,
        "entries": items,
    }))
}

/// 按文件名或 Java 类名在 Git 仓库中检索文件路径（本地毫秒级检索）。
pub fn git_find_files(
    git_url: &str,
    keyword: &str,
    subpath: &str,
    git_ref: Option<&str>,
    max_results: usize,
    creds: Option<&GitCreds>,
) -> GitResult<Value> {
    let kw = keyword.trim();
    if kw.is_empty() {
        return Err(GitError::Failed("缺少必填参数 keyword（文件名或类名关键词）".to_string()));
    }
    let dir = ensure_repo_cached(git_url, creds)?;
    let dir_str = dir.to_string_lossy().to_string();
    let clean_sub = sanitize_repo_path(subpath)?;
    let target_ref = git_ref
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("HEAD");

    let mut args = vec!["--git-dir", &dir_str, "ls-tree", "-r", "--name-only", target_ref];
    if !clean_sub.is_empty() {
        args.push("--");
        args.push(&clean_sub);
    }

    let stdout = run_git(&args, git_url, creds)?;
    let all_files: Vec<String> = String::from_utf8_lossy(&stdout)
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect();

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
        "git_url": git_url,
        "ref": target_ref,
        "keyword": kw,
        "scanned_files_total": all_files.len(),
        "matched_total": total_matched,
        "returned": files.len(),
        "files": files,
    }))
}

/// 按需读取 Git 仓库中指定源码文件（blobless 模式下仅拉取该单个文件）。
pub fn git_read_file(
    git_url: &str,
    file_path: &str,
    git_ref: Option<&str>,
    start_line: Option<usize>,
    end_line: Option<usize>,
    creds: Option<&GitCreds>,
) -> GitResult<Value> {
    let fp = sanitize_repo_path(file_path)?;
    if fp.is_empty() {
        return Err(GitError::Failed("缺少必填参数 file_path".to_string()));
    }
    let lower_fp = fp.to_ascii_lowercase();
    if BINARY_EXTS.iter().any(|ext| lower_fp.ends_with(ext)) {
        return Err(GitError::Failed(format!(
            "文件「{fp}」属于二进制格式，已跳过读取。"
        )));
    }

    let dir = ensure_repo_cached(git_url, creds)?;
    let dir_str = dir.to_string_lossy().to_string();
    let target_ref = git_ref
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("HEAD");
    let spec = format!("{target_ref}:{fp}");

    let stdout = run_git(&["--git-dir", &dir_str, "show", &spec], git_url, creds)?;
    if stdout.iter().take(4096).any(|&b| b == 0) {
        return Err(GitError::Failed(format!(
            "文件「{fp}」检测到二进制内容（NUL 字节），已拒绝读取。"
        )));
    }

    let total_bytes = stdout.len();
    let text = String::from_utf8_lossy(&stdout);
    let lines: Vec<&str> = text.lines().collect();
    let total_lines = lines.len();

    let start = start_line.unwrap_or(1).max(1);
    let default_end = (start + 299).min(total_lines.max(1));
    let end = end_line
        .unwrap_or(default_end)
        .min(total_lines)
        .max(start.saturating_sub(1));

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
        "git_url": git_url,
        "ref": target_ref,
        "file_path": fp,
        "total_bytes": total_bytes,
        "total_lines": total_lines,
        "start_line": start,
        "end_line": actual_end,
        "truncated": truncated,
        "content": out_buf,
    }))
}

/// 查询 Git 仓库或指定文件的提交历史（传入 `diff_commit` 时返回该次提交的源码 Diff）。
pub fn git_log(
    git_url: &str,
    subpath: &str,
    git_ref: Option<&str>,
    limit: usize,
    include_changed_paths: bool,
    diff_commit: Option<&str>,
    creds: Option<&GitCreds>,
) -> GitResult<Value> {
    let dir = ensure_repo_cached(git_url, creds)?;
    let dir_str = dir.to_string_lossy().to_string();
    let clean_sub = sanitize_repo_path(subpath)?;
    let target_ref = git_ref
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("HEAD");

    if let Some(commit) = diff_commit.map(str::trim).filter(|s| !s.is_empty()) {
        let mut args = vec!["--git-dir", &dir_str, "show", "--stat", "--patch", commit];
        if !clean_sub.is_empty() {
            args.push("--");
            args.push(&clean_sub);
        }
        let stdout = run_git(&args, git_url, creds)?;
        let raw_diff = String::from_utf8_lossy(&stdout);
        let truncated = raw_diff.chars().count() > MAX_DIFF_CHARS;
        let diff_text: String = raw_diff.chars().take(MAX_DIFF_CHARS).collect();
        return Ok(json!({
            "git_url": git_url,
            "commit": commit,
            "truncated": truncated,
            "diff": diff_text,
        }));
    }

    let limit_str = limit.clamp(1, 50).to_string();
    let mut args = vec![
        "--git-dir",
        &dir_str,
        "log",
        "-n",
        limit_str.as_str(),
        "--date=iso-strict",
        "--pretty=format:%H | %an | %ad | %s",
    ];
    if include_changed_paths {
        args.push("--name-status");
    }
    args.push(target_ref);
    if !clean_sub.is_empty() {
        args.push("--");
        args.push(&clean_sub);
    }

    let stdout = run_git(&args, git_url, creds)?;
    let log_text = String::from_utf8_lossy(&stdout).to_string();

    Ok(json!({
        "git_url": git_url,
        "ref": target_ref,
        "limit": limit.clamp(1, 50),
        "include_changed_paths": include_changed_paths,
        "log": log_text,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_url_detection_works_for_standard_forms() {
        assert!(is_ssh_url("git@gitlab.example.com:team/oa-custom.git"));
        assert!(is_ssh_url("ssh://git@10.12.20.1:2222/team/repo.git"));
        assert!(!is_ssh_url("https://gitlab.example.com/team/repo.git"));
        assert!(!is_ssh_url("http://10.12.20.1:8080/team/repo.git"));
    }

    #[test]
    fn sanitize_repo_path_blocks_traversal() {
        assert_eq!(sanitize_repo_path("/src/com/Foo.java").unwrap(), "src/com/Foo.java");
        assert_eq!(sanitize_repo_path("src\\Main.java").unwrap(), "src/Main.java");
        assert!(sanitize_repo_path("../secret").is_err());
    }

    #[test]
    fn auth_error_detection_matches_git_http_errors() {
        assert!(is_git_auth_error("fatal: Authentication failed for 'https://git.local/a.git'"));
        assert!(is_git_auth_error("fatal: could not read Username for 'https://git.local': terminal prompts disabled"));
        assert!(is_git_auth_error("remote: HTTP Basic: Access denied"));
        assert!(!is_git_auth_error("fatal: path 'foo.java' does not exist in 'HEAD'"));
    }
}
