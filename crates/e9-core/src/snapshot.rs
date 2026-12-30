//! 离线快照导出（.zip）与离线挂载回放引擎（支持 E9 与 E10）。
//!
//! 设计目标「一包两用」：
//! 1. **直接解压给任意 AI IDE / Coding Agent 当代码库读**：
//!    - `README.md`：环境摘要与目录导航
//!    - `workflows/index.md` + `workflows/{id}_{name}/overview.md` + `fields.md` + `layouts/*.js`
//!    - `ecode/...`：按真实目录树还原的 `.js` / `.css` / `.json` 源码文件
//!    - `system/*.md`：基础只读目录摘要
//! 2. **导回外网 `oa-info` 挂载为只读离线环境 + MCP 服务**：
//!    - `manifest.json` + `raw/queries/*.json` + `raw/workflows/...` + `raw/ecode/...`
//!    - 离线挂载后支持工作台浏览与全部核心 MCP 查询工具回放，零网络依赖。
//!
//! 安全约束：所有导出数据均经 `mask_value` / `clean_for_ai` 脱敏，绝不包含密码、Cookie 或 Token。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::config::{Environment, SystemKind};
use crate::e10;
use crate::error::{E9Error, Result};
use crate::http::OaClient;
use crate::query::{
    execute, find, get_ecode_file, get_ecode_tree, get_workflow_form_js, workflow_overview,
    ExecuteRequest, QueryOutcome,
};

/// 当前快照格式版本号。
pub const SNAPSHOT_VERSION: u32 = 1;

/// 离线快照清单（落盘为 zip 根目录 `manifest.json`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotManifest {
    pub version: u32,
    pub snapshot_id: String,
    pub env_name: String,
    pub system_kind: SystemKind,
    pub base_url: String,
    #[serde(default)]
    pub tenant_key: Option<String>,
    #[serde(default)]
    pub tenant_name: Option<String>,
    pub exported_at_unix: u64,
    pub exported_at_display: String,
    #[serde(default)]
    pub cached_queries: Vec<String>,
    #[serde(default)]
    pub cached_workflows: Vec<SnapshotWorkflowMeta>,
    #[serde(default)]
    pub ecode_files_count: usize,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// 快照中已深度采集的单条流程元信息。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotWorkflowMeta {
    pub workflow_id: String,
    pub name: String,
    #[serde(default)]
    pub form_id: String,
    #[serde(default)]
    pub form_js_keys: Vec<String>,
}

/// 离线快照中缓存的单条 e-code 文件索引项。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotEcodeEntry {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub parent_id: String,
    #[serde(default)]
    pub project_name: String,
}

/// 导出配置选项。
#[derive(Debug, Clone)]
pub struct ExportOptions {
    /// 是否采集基础只读目录（流程清单/建模清单/角色/应用/ESB 等）。
    pub include_base_catalog: bool,
    /// 是否采集全量 e-code 源码。
    pub include_ecode: bool,
    /// 指定深度采集的流程 ID 列表（手动填写）。
    pub workflow_ids: Vec<String>,
    /// 是否自动深度采集全部流程（受 `max_workflows` 上限保护）。
    pub all_workflows: bool,
    /// 深度采集流程时是否拉取表单/布局 JS 源码。
    pub include_form_js: bool,
    /// 深度采集流程上限（0 表示不限 / 全量采集，默认 0）。
    pub max_workflows: usize,
    /// 请求节流间隔（毫秒，默认 300ms，避免压垮客户 OA）。
    pub throttle_ms: u64,
    /// 断点续传源快照路径（Some 时自动继承已采集的目录/e-code/流程，跳过已完成项继续采集）。
    pub resume_from: Option<PathBuf>,
    /// E10 当前租户 key（可选，仅记录元数据）。
    pub tenant_key: Option<String>,
    /// E10 当前租户名称（可选，仅记录元数据）。
    pub tenant_name: Option<String>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            include_base_catalog: true,
            include_ecode: true,
            workflow_ids: Vec::new(),
            all_workflows: false,
            include_form_js: true,
            max_workflows: 0,
            throttle_ms: 300,
            resume_from: None,
            tenant_key: None,
            tenant_name: None,
        }
    }
}

/// 导出进度事件（供桌面端实时刷新进度文案）。
#[derive(Debug, Clone)]
pub struct ExportProgress {
    pub stage: String,
    pub done: usize,
    pub total: usize,
}

/// 导出完成摘要。
#[derive(Debug, Clone)]
pub struct ExportReport {
    pub output_path: PathBuf,
    pub manifest: SnapshotManifest,
    pub cancelled: bool,
}

/// 已加载到内存的只读离线快照（线程安全，可共享给桌面端工作台与 MCP 服务）。
#[derive(Debug, Clone)]
pub struct OfflineSnapshot {
    /// 虚拟环境 ID（`offline:{snapshot_id}`）。
    pub env_id: String,
    /// 来源 zip 文件路径。
    pub file_path: PathBuf,
    /// 清单元数据。
    pub manifest: SnapshotManifest,
    /// `raw/queries/{query_id}.json`
    queries: HashMap<String, Value>,
    /// `raw/workflows/{wf_id}/overview.json`
    workflow_overviews: HashMap<String, Value>,
    /// `raw/workflows/{wf_id}/layouts.json`（E10）
    workflow_layouts: HashMap<String, Value>,
    /// `(wf_id, node_or_layout_id)` → form JS JSON
    workflow_form_js: HashMap<(String, String), Value>,
    /// `raw/ecode/index.json`
    ecode_index: Vec<SnapshotEcodeEntry>,
    /// `file_id` → `get_ecode_file` JSON
    ecode_files: HashMap<String, Value>,
}

impl OfflineSnapshot {
    /// 从 `.zip` 文件加载离线快照到内存（不持有文件句柄）。
    pub fn load(path: &Path) -> Result<Self> {
        let file = File::open(path)
            .map_err(|e| E9Error::Config(format!("无法打开离线快照文件：{e}")))?;
        let mut archive = ZipArchive::new(file)
            .map_err(|e| E9Error::Config(format!("无效的离线快照压缩包：{e}")))?;

        let manifest_text = read_zip_string(&mut archive, "manifest.json")
            .ok_or_else(|| E9Error::Config("压缩包缺少 manifest.json，不是有效的 OA 离线快照。".to_string()))?;
        let manifest: SnapshotManifest = serde_json::from_str(&manifest_text)
            .map_err(|e| E9Error::Config(format!("解析 manifest.json 失败：{e}")))?;

        let mut queries = HashMap::new();
        let mut workflow_overviews = HashMap::new();
        let mut workflow_layouts = HashMap::new();
        let mut workflow_form_js = HashMap::new();
        let mut ecode_index = Vec::new();
        let mut ecode_files = HashMap::new();

        for i in 0..archive.len() {
            let Ok(mut entry) = archive.by_index(i) else {
                continue;
            };
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().to_string();
            if !name.starts_with("raw/") || !name.ends_with(".json") {
                continue;
            }
            let mut text = String::new();
            if entry.read_to_string(&mut text).is_err() {
                continue;
            }
            let Ok(val) = serde_json::from_str::<Value>(&text) else {
                continue;
            };

            if let Some(rest) = name.strip_prefix("raw/queries/") {
                if let Some(qid) = rest.strip_suffix(".json") {
                    queries.insert(qid.to_string(), val);
                }
            } else if name == "raw/ecode/index.json" {
                if let Ok(list) = serde_json::from_value::<Vec<SnapshotEcodeEntry>>(val) {
                    ecode_index = list;
                }
            } else if let Some(rest) = name.strip_prefix("raw/ecode/files/") {
                if let Some(fid) = rest.strip_suffix(".json") {
                    ecode_files.insert(fid.to_string(), val);
                }
            } else if let Some(rest) = name.strip_prefix("raw/workflows/") {
                let parts: Vec<&str> = rest.split('/').collect();
                if parts.len() == 2 {
                    let wf_id = parts[0];
                    let file_name = parts[1];
                    if file_name == "overview.json" {
                        workflow_overviews.insert(wf_id.to_string(), val);
                    } else if file_name == "layouts.json" {
                        workflow_layouts.insert(wf_id.to_string(), val);
                    } else if let Some(key) = file_name
                        .strip_prefix("form_js_")
                        .and_then(|s| s.strip_suffix(".json"))
                    {
                        workflow_form_js.insert((wf_id.to_string(), key.to_string()), val);
                    }
                }
            }
        }

        let env_id = format!("offline:{}", manifest.snapshot_id);
        Ok(Self {
            env_id,
            file_path: path.to_path_buf(),
            manifest,
            queries,
            workflow_overviews,
            workflow_layouts,
            workflow_form_js,
            ecode_index,
            ecode_files,
        })
    }

    /// 展示名（如「浙江医药正式 [离线快照]」）。
    pub fn display_name(&self) -> String {
        if let Some(tn) = self.manifest.tenant_name.as_deref().filter(|s| !s.is_empty()) {
            format!("{} · {} [离线]", self.manifest.env_name, tn)
        } else {
            format!("{} [离线]", self.manifest.env_name)
        }
    }

    /// 查询缓存的 E9 `QueryOutcome`。
    pub fn query_e9(&self, query_id: &str) -> Result<QueryOutcome> {
        let val = self.queries.get(query_id).ok_or_else(|| {
            E9Error::query_failed(format!(
                "离线快照中未采集查询「{query_id}」。当前已采集的查询：{}",
                self.cached_query_hint()
            ))
        })?;
        serde_json::from_value::<QueryOutcome>(val.clone())
            .map_err(|_| E9Error::UnexpectedResponse)
    }

    /// 查询缓存的 E10 原始 JSON。
    pub fn query_e10(&self, query_id: &str) -> Result<Value> {
        self.queries.get(query_id).cloned().ok_or_else(|| {
            E9Error::query_failed(format!(
                "离线快照中未采集 E10 查询「{query_id}」。当前已采集的查询：{}",
                self.cached_query_hint()
            ))
        })
    }

    /// 查询缓存的流程全景概览（E9 / E10 通用）。
    pub fn workflow_overview(&self, wf_id: &str) -> Result<Value> {
        let id = wf_id.trim();
        self.workflow_overviews.get(id).cloned().ok_or_else(|| {
            let avail: Vec<String> = self
                .manifest
                .cached_workflows
                .iter()
                .take(10)
                .map(|w| format!("{}({})", w.name, w.workflow_id))
                .collect();
            E9Error::query_failed(format!(
                "离线快照中未深度采集流程「{id}」。已深度采集的流程：{}",
                if avail.is_empty() {
                    "无（导出时未勾选流程深度采集）".to_string()
                } else {
                    avail.join("、")
                }
            ))
        })
    }

    /// 查询缓存的表单前端 JS（E9 按 `node_id`；E10 按 `layout_multi_id`）。
    pub fn workflow_form_js(&self, wf_id: &str, node_or_layout_id: &str) -> Result<Value> {
        let wf = wf_id.trim();
        let key = node_or_layout_id.trim();
        if let Some(v) = self.workflow_form_js.get(&(wf.to_string(), key.to_string())) {
            return Ok(v.clone());
        }
        // E10 场景调用方可能只传 layout_multi_id 未传 workflow_id，按后缀兜底匹配。
        if let Some((_, v)) = self
            .workflow_form_js
            .iter()
            .find(|((_, k), _)| k == key)
        {
            return Ok(v.clone());
        }
        Err(E9Error::query_failed(format!(
            "离线快照中未找到流程「{wf}」/ 节点或布局「{key}」的表单 JS。"
        )))
    }

    /// 查询缓存的 E10 表单布局列表（按 `workflow_id` 或 `form_id` 匹配）。
    pub fn e10_form_layouts(&self, wf_id: Option<&str>, form_id: &str) -> Result<Value> {
        if let Some(wf) = wf_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(v) = self.workflow_layouts.get(wf) {
                return Ok(v.clone());
            }
        }
        if let Some(meta) = self
            .manifest
            .cached_workflows
            .iter()
            .find(|w| w.form_id == form_id.trim())
        {
            if let Some(v) = self.workflow_layouts.get(&meta.workflow_id) {
                return Ok(v.clone());
            }
        }
        Err(E9Error::query_failed(format!(
            "离线快照中未找到表单「{form_id}」的布局列表。"
        )))
    }

    /// 查询缓存的 E10 表单字段（从对应流程的 `overview.json` 提取）。
    pub fn e10_form_fields(&self, form_id: &str) -> Result<Value> {
        if let Some(meta) = self
            .manifest
            .cached_workflows
            .iter()
            .find(|w| w.form_id == form_id.trim())
        {
            if let Some(ov) = self.workflow_overviews.get(&meta.workflow_id) {
                if let Some(fields) = ov.get("fields") {
                    return Ok(fields.clone());
                }
            }
        }
        Err(E9Error::query_failed(format!(
            "离线快照中未找到表单「{form_id}」的表结构字段。"
        )))
    }

    /// 查询缓存的 e-code 文件列表（支持按关键词过滤）。
    pub fn list_ecode(&self, keyword: &str) -> Value {
        let kw = keyword.trim().to_lowercase();
        let files: Vec<&SnapshotEcodeEntry> = self
            .ecode_index
            .iter()
            .filter(|e| {
                kw.is_empty()
                    || e.name.to_lowercase().contains(&kw)
                    || e.path.to_lowercase().contains(&kw)
                    || e.project_name.to_lowercase().contains(&kw)
            })
            .collect();
        json!({
            "mode": "offline_snapshot",
            "system_kind": self.manifest.system_kind.as_str(),
            "count": files.len(),
            "files": files,
            "hint": "从 files[].id 取文件 ID 调用 e9_get_ecode / e10_get_ecode 读取完整源码。",
        })
    }

    /// 读取缓存的单个 e-code 文件源码 JSON。
    pub fn get_ecode_file(&self, file_id: &str) -> Result<Value> {
        let id = file_id.trim();
        self.ecode_files.get(id).cloned().ok_or_else(|| {
            E9Error::query_failed(format!("离线快照中未找到 e-code 文件「{id}」。"))
        })
    }

    fn cached_query_hint(&self) -> String {
        if self.manifest.cached_queries.is_empty() {
            "无".to_string()
        } else {
            self.manifest.cached_queries.join("、")
        }
    }
}

/// 导出离线快照 `.zip`（同步执行，应在后台线程调用）。
pub fn export_snapshot(
    env: &Environment,
    client: &OaClient,
    output_path: &Path,
    opts: &ExportOptions,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(ExportProgress),
) -> Result<ExportReport> {
    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let snapshot_id = format!("{}-{}", sanitize_slug(&env.name), now_unix);
    let exported_at_display = format_unix_utc8(now_unix);

    let mut manifest = SnapshotManifest {
        version: SNAPSHOT_VERSION,
        snapshot_id,
        env_name: env.name.clone(),
        system_kind: env.system_kind,
        base_url: env.base_url.clone(),
        tenant_key: opts.tenant_key.clone(),
        tenant_name: opts.tenant_name.clone(),
        exported_at_unix: now_unix,
        exported_at_display,
        cached_queries: Vec::new(),
        cached_workflows: Vec::new(),
        ecode_files_count: 0,
        warnings: Vec::new(),
    };

    // 写入临时文件，完成后原子替换，避免中断留下损坏 zip。
    let tmp_path = output_path.with_extension("zip.tmp");
    if let Some(parent) = tmp_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file = File::create(&tmp_path)
        .map_err(|e| E9Error::Config(format!("无法创建导出文件：{e}")))?;
    let mut zip = ZipWriter::new(file);
    let zip_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let mut discovered_workflows: Vec<(String, String)> = Vec::new();
    let mut cancelled = false;
    let mut resume = ResumeState::default();

    if let Some(resume_path) = opts.resume_from.as_ref().filter(|p| p.exists()) {
        on_progress(ExportProgress {
            stage: "正在加载已有快照断点，准备续传…".to_string(),
            done: 0,
            total: 1,
        });
        load_resume_checkpoint(
            resume_path,
            env.system_kind,
            &mut zip,
            zip_opts,
            &mut manifest,
            &mut discovered_workflows,
            &mut resume,
        )?;
    }

    match env.system_kind {
        SystemKind::E9 => {
            export_e9(
                client,
                opts,
                cancel,
                &mut on_progress,
                &mut zip,
                zip_opts,
                &mut manifest,
                &mut discovered_workflows,
                &mut resume,
                &mut cancelled,
            )?;
        }
        SystemKind::E10 => {
            export_e10(
                client,
                opts,
                cancel,
                &mut on_progress,
                &mut zip,
                zip_opts,
                &mut manifest,
                &mut discovered_workflows,
                &mut resume,
                &mut cancelled,
            )?;
        }
    }

    // 写入 manifest.json 与 README.md
    let manifest_json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| E9Error::Config(format!("序列化 manifest 失败：{e}")))?;
    write_zip_text(&mut zip, zip_opts, "manifest.json", &manifest_json)?;
    let readme = build_readme(&manifest, &discovered_workflows);
    write_zip_text(&mut zip, zip_opts, "README.md", &readme)?;

    zip.finish()
        .map_err(|e| E9Error::Config(format!("写入压缩包失败：{e}")))?;

    if output_path.exists() {
        let _ = std::fs::remove_file(output_path);
    }
    std::fs::rename(&tmp_path, output_path)
        .map_err(|e| E9Error::Config(format!("保存离线包失败：{e}")))?;

    Ok(ExportReport {
        output_path: output_path.to_path_buf(),
        manifest,
        cancelled,
    })
}

#[derive(Default)]
struct ResumeState {
    written_paths: HashSet<String>,
    done_queries: HashSet<String>,
    done_ecode_ids: HashSet<String>,
    done_workflow_ids: HashSet<String>,
}

fn load_resume_checkpoint(
    resume_path: &Path,
    expected_kind: SystemKind,
    zip: &mut ZipWriter<File>,
    zip_opts: SimpleFileOptions,
    manifest: &mut SnapshotManifest,
    discovered_workflows: &mut Vec<(String, String)>,
    resume: &mut ResumeState,
) -> Result<()> {
    let file = File::open(resume_path)
        .map_err(|e| E9Error::Config(format!("无法打开续传快照文件：{e}")))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| E9Error::Config(format!("无效的续传快照压缩包：{e}")))?;

    if let Some(prev_text) = read_zip_string(&mut archive, "manifest.json") {
        if let Ok(prev) = serde_json::from_str::<SnapshotManifest>(&prev_text) {
            if prev.system_kind != expected_kind {
                return Err(E9Error::Config(format!(
                    "续传快照系统类型（{}）与当前环境（{}）不一致，无法续传。",
                    prev.system_kind.as_str(),
                    expected_kind.as_str()
                )));
            }
            manifest.snapshot_id = prev.snapshot_id;
            manifest.cached_queries = prev.cached_queries;
            manifest.cached_workflows = prev.cached_workflows;
            manifest.ecode_files_count = prev.ecode_files_count;
            for q in &manifest.cached_queries {
                resume.done_queries.insert(q.clone());
            }
            for wf in &manifest.cached_workflows {
                resume.done_workflow_ids.insert(wf.workflow_id.clone());
            }
        }
    }

    for i in 0..archive.len() {
        let Ok(mut entry) = archive.by_index(i) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        // manifest.json / README.md / raw/ecode/index.json 将在本次采集末尾重新生成
        if name == "manifest.json" || name == "README.md" || name == "raw/ecode/index.json" {
            continue;
        }
        let mut buf = Vec::new();
        if entry.read_to_end(&mut buf).is_err() {
            continue;
        }
        // 从已有缓存恢复流程清单，以便跳过基础目录时仍能续采剩余深度流程
        if name == "raw/queries/wf.path.list.json" {
            if let Ok(outcome) = serde_json::from_slice::<QueryOutcome>(&buf) {
                for row in &outcome.rows {
                    let id = json_scalar(&row.raw, &["id", "workflowid", "workflowId"]);
                    let wf_name = json_scalar(&row.raw, &["workflowname", "workflowName", "name"]);
                    if !id.is_empty() {
                        discovered_workflows.push((id, wf_name));
                    }
                }
            }
        } else if name == "raw/queries/e10.wf.list.json" {
            if let Ok(val) = serde_json::from_slice::<Value>(&buf) {
                if let Some(rows) = val.pointer("/data/datas").and_then(Value::as_array) {
                    for r in rows {
                        let id = json_scalar(r, &["id"]);
                        let title = json_scalar(r, &["title", "name"]);
                        if !id.is_empty() {
                            discovered_workflows.push((id, title));
                        }
                    }
                }
            }
        } else if let Some(rest) = name.strip_prefix("raw/ecode/files/") {
            if let Some(fid) = rest.strip_suffix(".json") {
                resume.done_ecode_ids.insert(fid.to_string());
            }
        }

        if resume.written_paths.insert(name.clone()) {
            zip.start_file(&name, zip_opts)
                .map_err(|e| E9Error::Config(format!("续传写入压缩包失败：{e}")))?;
            zip.write_all(&buf)
                .map_err(|e| E9Error::Config(format!("续传写入压缩包失败：{e}")))?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn export_e9(
    client: &OaClient,
    opts: &ExportOptions,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(ExportProgress),
    zip: &mut ZipWriter<File>,
    zip_opts: SimpleFileOptions,
    manifest: &mut SnapshotManifest,
    discovered_workflows: &mut Vec<(String, String)>,
    resume: &mut ResumeState,
    cancelled: &mut bool,
) -> Result<()> {
    // 1. 基础目录采集
    if opts.include_base_catalog {
        const E9_BASE_QUERIES: &[&str] = &[
            "wf.wftype.list",
            "wf.path.list",
            "sys.role.list",
            "sys.rightgroup.list",
            "cube.app.list",
            "int.schedule.list",
            "int.datasource.list",
        ];
        for (idx, qid) in E9_BASE_QUERIES.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                *cancelled = true;
                return Ok(());
            }
            if resume.done_queries.contains(*qid) {
                on_progress(ExportProgress {
                    stage: format!("基础目录（断点跳过）：{qid}"),
                    done: idx + 1,
                    total: E9_BASE_QUERIES.len(),
                });
                continue;
            }
            on_progress(ExportProgress {
                stage: format!("基础目录：{qid}"),
                done: idx + 1,
                total: E9_BASE_QUERIES.len(),
            });
            let Some(item) = find(qid) else { continue };
            let req = ExecuteRequest {
                item,
                filters: &[],
                page: 1,
                page_size: Some(200),
                data_key: None,
            };
            match execute(client, &req) {
                Ok(mut outcome) => {
                    // 对 wf.path.list 自动翻页拉全，避免流程超过 200 条时被截断遗漏
                    if *qid == "wf.path.list" {
                        if let (Some(total), Some(dk)) =
                            (outcome.total, outcome.data_key.clone())
                        {
                            let mut next_page: u32 = 2;
                            while (outcome.rows.len() as u64) < total
                                && !cancel.load(Ordering::Relaxed)
                            {
                                throttle(opts.throttle_ms);
                                let page_req = ExecuteRequest {
                                    item,
                                    filters: &[],
                                    page: next_page,
                                    page_size: Some(200),
                                    data_key: Some(&dk),
                                };
                                match execute(client, &page_req) {
                                    Ok(more) if !more.rows.is_empty() => {
                                        outcome.rows.extend(more.rows);
                                        next_page += 1;
                                    }
                                    _ => break,
                                }
                            }
                        }
                        for row in &outcome.rows {
                            let id = json_scalar(&row.raw, &["id", "workflowid", "workflowId"]);
                            let name = json_scalar(&row.raw, &["workflowname", "workflowName", "name"]);
                            if !id.is_empty() {
                                discovered_workflows.push((id, name));
                            }
                        }
                    }
                    if let Ok(json_str) = serde_json::to_string_pretty(&outcome) {
                        write_zip_text(zip, zip_opts, &format!("raw/queries/{qid}.json"), &json_str)?;
                    }
                    let md = outcome_to_markdown(item.title, &outcome);
                    let md_path = if *qid == "wf.path.list" {
                        "workflows/index.md".to_string()
                    } else {
                        format!("system/{qid}.md")
                    };
                    write_zip_text(zip, zip_opts, &md_path, &md)?;
                    manifest.cached_queries.push((*qid).to_string());
                }
                Err(e) => {
                    manifest.warnings.push(format!("基础目录 {qid} 采集失败：{e}"));
                }
            }
            throttle(opts.throttle_ms);
        }
    }

    // 2. e-code 全量源码采集
    if opts.include_ecode && !cancel.load(Ordering::Relaxed) {
        on_progress(ExportProgress {
            stage: "正在扫描 E9 e-code 目录树…".to_string(),
            done: 0,
            total: 1,
        });
        let mut entries: Vec<SnapshotEcodeEntry> = Vec::new();
        let mut seen_folders: HashSet<String> = HashSet::new();
        let mut seen_files: HashSet<String> = HashSet::new();

        if let Ok(root) = get_ecode_tree(client, "", "") {
            let mut stack: Vec<(String, String, String, String)> = Vec::new();
            if let Some(types) = root.get("typeList").and_then(Value::as_array) {
                for t in types {
                    let tid = json_scalar(t, &["id"]);
                    let tname = json_scalar(t, &["name", "title"]);
                    if !tid.is_empty() {
                        stack.push((String::new(), tid, sanitize_path_segment(&tname), tname));
                    }
                }
            }
            while let Some((folder_id, type_id, rel_dir, proj_name)) = stack.pop() {
                if cancel.load(Ordering::Relaxed) {
                    *cancelled = true;
                    break;
                }
                let visit_key = format!("{type_id}:{folder_id}");
                if !seen_folders.insert(visit_key) {
                    continue;
                }
                throttle(opts.throttle_ms);
                let Ok(node) = get_ecode_tree(client, &folder_id, &type_id) else {
                    continue;
                };
                if let Some(folders) = node.get("childFolder").and_then(Value::as_array) {
                    for f in folders {
                        let fid = json_scalar(f, &["id"]);
                        let fname = json_scalar(f, &["name", "title"]);
                        if !fid.is_empty() {
                            let next_dir = if rel_dir.is_empty() {
                                sanitize_path_segment(&fname)
                            } else {
                                format!("{rel_dir}/{}", sanitize_path_segment(&fname))
                            };
                            stack.push((fid, type_id.clone(), next_dir, proj_name.clone()));
                        }
                    }
                }
                if let Some(files) = node.get("childFile").and_then(Value::as_array) {
                    for f in files {
                        let fid = json_scalar(f, &["id"]);
                        let fname = json_scalar(f, &["name", "title"]);
                        if !fid.is_empty() && seen_files.insert(fid.clone()) {
                            let safe_name = sanitize_path_segment(&fname);
                            let rel_path = if rel_dir.is_empty() {
                                safe_name
                            } else {
                                format!("{rel_dir}/{safe_name}")
                            };
                            entries.push(SnapshotEcodeEntry {
                                id: fid,
                                name: fname,
                                path: rel_path,
                                parent_id: folder_id.clone(),
                                project_name: proj_name.clone(),
                            });
                        }
                    }
                }
            }
        }

        let total_files = entries.len();
        for (idx, entry) in entries.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                *cancelled = true;
                break;
            }
            if resume.done_ecode_ids.contains(&entry.id) {
                on_progress(ExportProgress {
                    stage: format!("E9 e-code（断点跳过）：{}", entry.name),
                    done: idx + 1,
                    total: total_files.max(1),
                });
                continue;
            }
            on_progress(ExportProgress {
                stage: format!("正在下载 E9 e-code ({}/{})：{}", idx + 1, total_files, entry.name),
                done: idx + 1,
                total: total_files.max(1),
            });
            match get_ecode_file(client, &entry.id) {
                Ok(val) => {
                    if let Ok(js) = serde_json::to_string_pretty(&val) {
                        write_zip_text(
                            zip,
                            zip_opts,
                            &format!("raw/ecode/files/{}.json", entry.id),
                            &js,
                        )?;
                    }
                    let content = val
                        .get("content")
                        .or_else(|| val.pointer("/data/content"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    write_zip_text(zip, zip_opts, &format!("ecode/{}", entry.path), content)?;
                    manifest.ecode_files_count += 1;
                }
                Err(e) => {
                    manifest
                        .warnings
                        .push(format!("e-code 文件 {}({}) 下载失败：{e}", entry.name, entry.id));
                }
            }
            throttle(opts.throttle_ms);
        }
        if let Ok(idx_json) = serde_json::to_string_pretty(&entries) {
            write_zip_text(zip, zip_opts, "raw/ecode/index.json", &idx_json)?;
        }
    }

    // 3. 流程深度采集
    let target_wf_ids = resolve_target_workflows(opts, discovered_workflows);
    let total_wf = target_wf_ids.len();
    for (idx, (wf_id, hint_name)) in target_wf_ids.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            *cancelled = true;
            break;
        }
        if resume.done_workflow_ids.contains(&wf_id) {
            on_progress(ExportProgress {
                stage: format!("深度流程（断点跳过）：{wf_id} {hint_name}"),
                done: idx + 1,
                total: total_wf.max(1),
            });
            continue;
        }
        on_progress(ExportProgress {
            stage: format!("正在深度采集流程 ({}/{})：{} {}", idx + 1, total_wf, wf_id, hint_name),
            done: idx + 1,
            total: total_wf.max(1),
        });
        match workflow_overview(client, &wf_id, true) {
            Ok(ov) => {
                let wf_name = ov
                    .pointer("/base_info/workflowname")
                    .or_else(|| ov.pointer("/base_info/workflowName"))
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        if hint_name.is_empty() {
                            format!("workflow_{wf_id}")
                        } else {
                            hint_name.clone()
                        }
                    });
                let form_id = json_scalar(&ov, &["form_id", "formId"]);
                let dir = format!("workflows/{}_{}", sanitize_path_segment(&wf_id), sanitize_path_segment(&wf_name));

                if let Ok(s) = serde_json::to_string_pretty(&ov) {
                    write_zip_text(zip, zip_opts, &format!("raw/workflows/{wf_id}/overview.json"), &s)?;
                }
                write_zip_text(
                    zip,
                    zip_opts,
                    &format!("{dir}/overview.md"),
                    &format!("# {wf_name} (ID: {wf_id})\n\n```json\n{}\n```\n", serde_json::to_string_pretty(&ov).unwrap_or_default()),
                )?;

                let mut form_js_keys = Vec::new();
                if opts.include_form_js {
                    if let Some(nodes) = ov.get("nodes").and_then(Value::as_array) {
                        for node in nodes {
                            if cancel.load(Ordering::Relaxed) {
                                *cancelled = true;
                                break;
                            }
                            let node_id = json_scalar(node, &["nodeid", "nodeId", "id"]);
                            let node_name = json_scalar(node, &["nodename", "nodeName", "name"]);
                            if node_id.is_empty() {
                                continue;
                            }
                            throttle(opts.throttle_ms);
                            if let Ok(js_val) = get_workflow_form_js(
                                client,
                                &wf_id,
                                &node_id,
                                if form_id.is_empty() { None } else { Some(form_id.as_str()) },
                                None,
                                "0",
                                "1",
                            ) {
                                if let Ok(s) = serde_json::to_string_pretty(&js_val) {
                                    write_zip_text(
                                        zip,
                                        zip_opts,
                                        &format!("raw/workflows/{wf_id}/form_js_{node_id}.json"),
                                        &s,
                                    )?;
                                }
                                let code = js_val
                                    .get("js_code")
                                    .or_else(|| js_val.get("script"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("");
                                if !code.trim().is_empty() {
                                    let fname = format!(
                                        "{dir}/layouts/node_{}_{}.js",
                                        sanitize_path_segment(&node_id),
                                        sanitize_path_segment(&node_name)
                                    );
                                    write_zip_text(zip, zip_opts, &fname, code)?;
                                }
                                form_js_keys.push(node_id);
                            }
                        }
                    }
                }
                manifest.cached_workflows.push(SnapshotWorkflowMeta {
                    workflow_id: wf_id,
                    name: wf_name,
                    form_id,
                    form_js_keys,
                });
            }
            Err(e) => {
                manifest
                    .warnings
                    .push(format!("流程 {wf_id} 深度采集失败：{e}"));
            }
        }
        throttle(opts.throttle_ms);
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn export_e10(
    client: &OaClient,
    opts: &ExportOptions,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(ExportProgress),
    zip: &mut ZipWriter<File>,
    zip_opts: SimpleFileOptions,
    manifest: &mut SnapshotManifest,
    discovered_workflows: &mut Vec<(String, String)>,
    resume: &mut ResumeState,
    cancelled: &mut bool,
) -> Result<()> {
    // 1. E10 基础目录采集
    if opts.include_base_catalog {
        const E10_BASE_QUERIES: &[&str] = &[
            "e10.info",
            "e10.tenants",
            "e10.version",
            "e10.apps",
            "e10.wf.list",
            "e10.wf.forms",
            "e10.ebuilder.forms",
            "e10.esb.interfaces",
            "e10.org.tree",
        ];
        for (idx, qid) in E10_BASE_QUERIES.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                *cancelled = true;
                return Ok(());
            }
            if resume.done_queries.contains(*qid) {
                on_progress(ExportProgress {
                    stage: format!("E10 基础目录（断点跳过）：{qid}"),
                    done: idx + 1,
                    total: E10_BASE_QUERIES.len(),
                });
                continue;
            }
            on_progress(ExportProgress {
                stage: format!("正在采集 E10 基础目录：{qid}"),
                done: idx + 1,
                total: E10_BASE_QUERIES.len(),
            });
            let Some(ep) = e10::find_endpoint(qid) else { continue };
            match e10::execute_with_params(client, ep, &[]) {
                Ok(val) => {
                    let cleaned = e10::clean_for_ai(&val);
                    if *qid == "e10.wf.list" {
                        if let Some(rows) = cleaned.pointer("/data/datas").and_then(Value::as_array) {
                            for r in rows {
                                let id = json_scalar(r, &["id"]);
                                let title = json_scalar(r, &["title", "name"]);
                                if !id.is_empty() {
                                    discovered_workflows.push((id, title));
                                }
                            }
                        }
                    }
                    if let Ok(js) = serde_json::to_string_pretty(&cleaned) {
                        write_zip_text(zip, zip_opts, &format!("raw/queries/{qid}.json"), &js)?;
                    }
                    let md = e10_value_to_markdown(ep.title, &cleaned);
                    let md_path = if *qid == "e10.wf.list" {
                        "workflows/index.md".to_string()
                    } else {
                        format!("system/{qid}.md")
                    };
                    write_zip_text(zip, zip_opts, &md_path, &md)?;
                    manifest.cached_queries.push((*qid).to_string());
                }
                Err(e) => {
                    manifest.warnings.push(format!("E10 目录 {qid} 采集失败：{e}"));
                }
            }
            throttle(opts.throttle_ms);
        }
    }

    // 2. E10 e-code 全量源码采集
    if opts.include_ecode && !cancel.load(Ordering::Relaxed) {
        on_progress(ExportProgress {
            stage: "正在扫描 E10 e-code 项目列表…".to_string(),
            done: 0,
            total: 1,
        });
        let mut entries: Vec<SnapshotEcodeEntry> = Vec::new();
        let mut seen_folders: HashSet<String> = HashSet::new();
        let mut seen_files: HashSet<String> = HashSet::new();

        if let Ok(root) = e10::list_ecode(client, None, "") {
            let mut stack: Vec<(String, String, String)> = Vec::new();
            if let Some(list) = root.pointer("/projects/data/list").and_then(Value::as_array) {
                for p in list {
                    let pid = json_scalar(p, &["id"]);
                    let pname = json_scalar(p, &["projectName", "name"]);
                    if !pid.is_empty() {
                        stack.push((pid, sanitize_path_segment(&pname), pname));
                    }
                }
            }
            while let Some((parent_id, rel_dir, proj_name)) = stack.pop() {
                if cancel.load(Ordering::Relaxed) {
                    *cancelled = true;
                    break;
                }
                if !seen_folders.insert(parent_id.clone()) {
                    continue;
                }
                throttle(opts.throttle_ms);
                let Ok(node) = e10::list_ecode(client, Some(&parent_id), "") else {
                    continue;
                };
                if let Some(folders) = node.pointer("/tree/data/folders").and_then(Value::as_array) {
                    for f in folders {
                        let fid = json_scalar(f, &["id"]);
                        let fname = json_scalar(f, &["name"]);
                        if !fid.is_empty() {
                            stack.push((
                                fid,
                                format!("{rel_dir}/{}", sanitize_path_segment(&fname)),
                                proj_name.clone(),
                            ));
                        }
                    }
                }
                if let Some(codes) = node.pointer("/tree/data/codes").and_then(Value::as_array) {
                    for c in codes {
                        let cid = json_scalar(c, &["id"]);
                        let cname = json_scalar(c, &["name"]);
                        if !cid.is_empty() && seen_files.insert(cid.clone()) {
                            entries.push(SnapshotEcodeEntry {
                                id: cid,
                                name: cname.clone(),
                                path: format!("{rel_dir}/{}", sanitize_path_segment(&cname)),
                                parent_id: parent_id.clone(),
                                project_name: proj_name.clone(),
                            });
                        }
                    }
                }
            }
        }

        let total_files = entries.len();
        for (idx, entry) in entries.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                *cancelled = true;
                break;
            }
            if resume.done_ecode_ids.contains(&entry.id) {
                on_progress(ExportProgress {
                    stage: format!("E10 e-code（断点跳过）：{}", entry.name),
                    done: idx + 1,
                    total: total_files.max(1),
                });
                continue;
            }
            on_progress(ExportProgress {
                stage: format!("正在下载 E10 e-code ({}/{})：{}", idx + 1, total_files, entry.name),
                done: idx + 1,
                total: total_files.max(1),
            });
            match e10::get_ecode_file(client, &entry.id) {
                Ok(val) => {
                    if let Ok(js) = serde_json::to_string_pretty(&val) {
                        write_zip_text(
                            zip,
                            zip_opts,
                            &format!("raw/ecode/files/{}.json", entry.id),
                            &js,
                        )?;
                    }
                    let content = val.get("content").and_then(Value::as_str).unwrap_or("");
                    write_zip_text(zip, zip_opts, &format!("ecode/{}", entry.path), content)?;
                    manifest.ecode_files_count += 1;
                }
                Err(e) => {
                    manifest
                        .warnings
                        .push(format!("E10 e-code 文件 {}({}) 下载失败：{e}", entry.name, entry.id));
                }
            }
            throttle(opts.throttle_ms);
        }
        if let Ok(idx_json) = serde_json::to_string_pretty(&entries) {
            write_zip_text(zip, zip_opts, "raw/ecode/index.json", &idx_json)?;
        }
    }

    // 3. E10 流程深度采集
    let target_wf_ids = resolve_target_workflows(opts, discovered_workflows);
    let total_wf = target_wf_ids.len();
    for (idx, (wf_id, hint_name)) in target_wf_ids.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            *cancelled = true;
            break;
        }
        if resume.done_workflow_ids.contains(&wf_id) {
            on_progress(ExportProgress {
                stage: format!("E10 深度流程（断点跳过）：{wf_id} {hint_name}"),
                done: idx + 1,
                total: total_wf.max(1),
            });
            continue;
        }
        on_progress(ExportProgress {
            stage: format!("正在深度采集 E10 流程 ({}/{})：{} {}", idx + 1, total_wf, wf_id, hint_name),
            done: idx + 1,
            total: total_wf.max(1),
        });
        match e10::workflow_overview(client, &wf_id, true) {
            Ok(ov) => {
                let wf_name = if !hint_name.is_empty() {
                    hint_name.clone()
                } else {
                    format!("workflow_{wf_id}")
                };
                let form_id = json_scalar(&ov, &["form_id", "formId"]);
                let dir = format!("workflows/{}_{}", sanitize_path_segment(&wf_id), sanitize_path_segment(&wf_name));

                if let Ok(s) = serde_json::to_string_pretty(&ov) {
                    write_zip_text(zip, zip_opts, &format!("raw/workflows/{wf_id}/overview.json"), &s)?;
                }
                write_zip_text(
                    zip,
                    zip_opts,
                    &format!("{dir}/overview.md"),
                    &format!("# {wf_name} (ID: {wf_id})\n\n```json\n{}\n```\n", serde_json::to_string_pretty(&ov).unwrap_or_default()),
                )?;

                let mut form_js_keys = Vec::new();
                if opts.include_form_js && !form_id.is_empty() {
                    throttle(opts.throttle_ms);
                    if let Ok(layouts_val) = e10::list_form_layouts(client, &form_id, Some(&wf_id), "workflow") {
                        if let Ok(s) = serde_json::to_string_pretty(&layouts_val) {
                            write_zip_text(zip, zip_opts, &format!("raw/workflows/{wf_id}/layouts.json"), &s)?;
                        }
                        if let Some((_, rows)) = e10::extract_table(&layouts_val) {
                            for row in rows {
                                if cancel.load(Ordering::Relaxed) {
                                    *cancelled = true;
                                    break;
                                }
                                let lid = json_scalar(&row.raw, &["id", "layoutMultiId"]);
                                let lname = json_scalar(&row.raw, &["name", "title"]);
                                if lid.is_empty() {
                                    continue;
                                }
                                throttle(opts.throttle_ms);
                                if let Ok(js_val) = e10::get_form_layout_js(
                                    client,
                                    &form_id,
                                    &lid,
                                    Some(&wf_id),
                                    "workflow",
                                ) {
                                    if let Ok(s) = serde_json::to_string_pretty(&js_val) {
                                        write_zip_text(
                                            zip,
                                            zip_opts,
                                            &format!("raw/workflows/{wf_id}/form_js_{lid}.json"),
                                            &s,
                                        )?;
                                    }
                                    let code = js_val
                                        .get("js_code")
                                        .or_else(|| js_val.get("js"))
                                        .and_then(Value::as_str)
                                        .unwrap_or("");
                                    if !code.trim().is_empty() {
                                        let fname = format!(
                                            "{dir}/layouts/layout_{}_{}.js",
                                            sanitize_path_segment(&lid),
                                            sanitize_path_segment(&lname)
                                        );
                                        write_zip_text(zip, zip_opts, &fname, code)?;
                                    }
                                    form_js_keys.push(lid);
                                }
                            }
                        }
                    }
                }
                manifest.cached_workflows.push(SnapshotWorkflowMeta {
                    workflow_id: wf_id,
                    name: wf_name,
                    form_id,
                    form_js_keys,
                });
            }
            Err(e) => {
                manifest
                    .warnings
                    .push(format!("E10 流程 {wf_id} 深度采集失败：{e}"));
            }
        }
        throttle(opts.throttle_ms);
    }

    Ok(())
}

fn resolve_target_workflows(
    opts: &ExportOptions,
    discovered: &[(String, String)],
) -> Vec<(String, String)> {
    let name_map: BTreeMap<&str, &str> = discovered
        .iter()
        .map(|(id, name)| (id.as_str(), name.as_str()))
        .collect();
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    if !opts.workflow_ids.is_empty() {
        for raw in &opts.workflow_ids {
            let id = raw.trim();
            if !id.is_empty() && seen.insert(id.to_string()) {
                let name = name_map.get(id).copied().unwrap_or("").to_string();
                out.push((id.to_string(), name));
            }
        }
    } else if opts.all_workflows {
        let limit = if opts.max_workflows == 0 {
            discovered.len()
        } else {
            opts.max_workflows.min(discovered.len())
        };
        for (id, name) in discovered.iter().take(limit) {
            if seen.insert(id.clone()) {
                out.push((id.clone(), name.clone()));
            }
        }
    }
    out
}

fn build_readme(manifest: &SnapshotManifest, discovered_workflows: &[(String, String)]) -> String {
    let tenant_line = match (&manifest.tenant_name, &manifest.tenant_key) {
        (Some(name), Some(key)) => format!("- 租户：{name} (`{key}`)\n"),
        _ => String::new(),
    };
    let mut s = format!(
        "# OA 离线信息快照：{}\n\n\
         - 系统类型：`{}`\n\
         - 服务器地址：`{}`\n\
         {tenant_line}\
         - 导出时间：`{}`\n\
         - 已采集基础目录：{} 项\n\
         - 已采集 e-code 源码：{} 个文件（见 `ecode/`）\n\
         - 已深度采集流程：{} 条（见 `workflows/`，总发现 {} 条流程）\n\n\
         ## 给 AI Agent / 开发者的使用说明\n\n\
         1. **直接用 AI IDE 打开本目录**：可直接检索 `workflows/index.md`、`workflows/*/overview.md`、`workflows/*/layouts/*.js` 与 `ecode/` 下的真实源码文件。\n\
         2. **导回 `oa-info` 挂载为离线 MCP 环境**：在外网电脑打开 `oa-info` → 点击「导入离线快照」选择本 `.zip`，即可通过 MCP 工具（`e9_workflow_overview` / `e9_get_ecode` / `e10_query` 等）按需查询，无需连接客户内网。\n\n\
         > 安全说明：本快照所有数据均经过自动脱敏，不包含任何密码、Cookie 或 Token。\n",
        manifest.env_name,
        manifest.system_kind.as_str(),
        manifest.base_url,
        manifest.exported_at_display,
        manifest.cached_queries.len(),
        manifest.ecode_files_count,
        manifest.cached_workflows.len(),
        discovered_workflows.len(),
    );
    if !manifest.warnings.is_empty() {
        s.push_str("\n## 采集过程提示\n\n");
        for w in &manifest.warnings {
            s.push_str(&format!("- {w}\n"));
        }
    }
    s
}

fn outcome_to_markdown(title: &str, outcome: &QueryOutcome) -> String {
    let mut md = format!("# {title}\n\n");
    if outcome.columns.is_empty() {
        md.push_str("```json\n");
        md.push_str(&serde_json::to_string_pretty(&outcome.raw).unwrap_or_default());
        md.push_str("\n```\n");
        return md;
    }
    md.push('|');
    for c in &outcome.columns {
        md.push_str(&format!(" {} |", escape_md(&c.title)));
    }
    md.push_str("\n|");
    for _ in &outcome.columns {
        md.push_str(" --- |");
    }
    md.push('\n');
    for r in &outcome.rows {
        md.push('|');
        for cell in &r.cells {
            md.push_str(&format!(" {} |", escape_md(cell)));
        }
        md.push('\n');
    }
    md
}

fn e10_value_to_markdown(title: &str, val: &Value) -> String {
    if let Some((cols, rows)) = e10::extract_table(val) {
        let mut md = format!("# {title}\n\n|");
        for c in &cols {
            md.push_str(&format!(" {} |", escape_md(&c.title)));
        }
        md.push_str("\n|");
        for _ in &cols {
            md.push_str(" --- |");
        }
        md.push('\n');
        for r in &rows {
            md.push('|');
            for cell in &r.cells {
                md.push_str(&format!(" {} |", escape_md(cell)));
            }
            md.push('\n');
        }
        return md;
    }
    format!(
        "# {title}\n\n```json\n{}\n```\n",
        serde_json::to_string_pretty(val).unwrap_or_default()
    )
}

fn escape_md(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ").replace('\r', "")
}

fn json_scalar(v: &Value, keys: &[&str]) -> String {
    for k in keys {
        if let Some(val) = v.get(*k) {
            match val {
                Value::String(s) if !s.trim().is_empty() => return s.trim().to_string(),
                Value::Number(n) => return n.to_string(),
                _ => {}
            }
        }
    }
    String::new()
}

fn sanitize_path_segment(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            other => other,
        })
        .take(64)
        .collect();
    if cleaned.is_empty() {
        "unnamed".to_string()
    } else {
        cleaned
    }
}

fn sanitize_slug(raw: &str) -> String {
    let s: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(24)
        .collect();
    if s.is_empty() {
        "oa".to_string()
    } else {
        s
    }
}

fn write_zip_text(
    zip: &mut ZipWriter<File>,
    opts: SimpleFileOptions,
    path: &str,
    content: &str,
) -> Result<()> {
    zip.start_file(path, opts)
        .map_err(|e| E9Error::Config(format!("写入压缩包条目 {path} 失败：{e}")))?;
    zip.write_all(content.as_bytes())
        .map_err(|e| E9Error::Config(format!("写入压缩包内容 {path} 失败：{e}")))?;
    Ok(())
}

fn read_zip_string(archive: &mut ZipArchive<File>, path: &str) -> Option<String> {
    let mut entry = archive.by_name(path).ok()?;
    let mut text = String::new();
    entry.read_to_string(&mut text).ok()?;
    Some(text)
}

fn throttle(ms: u64) {
    if ms > 0 {
        thread::sleep(Duration::from_millis(ms));
    }
}

/// 将 Unix 秒格式化为简易 `YYYY-MM-DD HH:MM:SS +08:00`（零外部时间 crate 依赖）。
fn format_unix_utc8(secs: u64) -> String {
    let local = secs.saturating_add(8 * 3600);
    let days = (local / 86_400) as i64;
    let rem = local % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{min:02}:{sec:02}")
}

/// Howard Hinnant 算法：自 1970-01-01 的天数 → `(year, month, day)`。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}
