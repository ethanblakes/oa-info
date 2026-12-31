//! 客户卡片管理、离线快照导出/挂载、应用自动更新与 AI 验证码配置。

use super::*;
impl RootView {
    /// 查找环境关联的客户卡片。
    pub fn customer_for_env(&self, env: &Environment) -> Option<&CustomerCard> {
        let cid = env.customer_id.as_deref()?;
        self.config.customers.iter().find(|c| c.id == cid)
    }

    /// 查找某个客户卡片关联的全部环境。
    pub fn envs_for_customer(&self, customer_id: &str) -> Vec<&Environment> {
        self.config
            .environments
            .iter()
            .filter(|e| e.customer_id.as_deref() == Some(customer_id))
            .collect()
    }

    /// 顶部「查询工作台」Tab 点击：优先进入当前在线环境，否则自动挑选第一个在线环境。
    pub fn on_open_workbench_tab(&mut self, cx: &mut Context<Self>) {
        if let Some(active) = self.active_env.clone() {
            if self.is_env_connected(&active) {
                self.mode = Mode::Main;
                cx.notify();
                return;
            }
        }
        if let Some(first_online) = self
            .config
            .environments
            .iter()
            .find(|e| self.is_env_connected(&e.id))
            .map(|e| e.id.clone())
            .or_else(|| self.offline_snapshots.keys().next().cloned())
        {
            self.on_enter_workbench(first_online, cx);
            return;
        }
        self.mode = Mode::Login;
        self.login_form.notice = Some("请先登录至少一个 OA 环境后再进入查询工作台。".into());
        cx.notify();
    }

    /// 从客户卡片点击关联环境胶囊：已在线直进工作台，未在线定位该环境并打开登录页。
    pub fn on_open_env_from_customer(&mut self, env_id: String, cx: &mut Context<Self>) {
        if self.is_env_connected(&env_id) {
            self.on_enter_workbench(env_id, cx);
        } else {
            self.on_select_login_env(env_id, cx);
            self.mode = Mode::Login;
            cx.notify();
        }
    }

    /// 返回多环境登录页（保留所有已登录会话不断开）。
    pub fn on_open_login_hub(&mut self, cx: &mut Context<Self>) {
        self.mode = Mode::Login;
        self.mcp_toast = None;
        cx.notify();
    }

    /// 打开「客户与代码仓」视图。
    pub fn on_open_customers(&mut self, cx: &mut Context<Self>) {
        self.customer_toast = None;
        self.mode = Mode::Customers;
        cx.notify();
    }

    /// 打开新增/编辑客户卡片弹窗。
    pub fn open_customer_editor(
        &mut self,
        editing: Option<CustomerCard>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (editing_id, name, system_info, svn_url, git_url, notes) = match editing {
            Some(c) => (Some(c.id), c.name, c.system_info, c.svn_url, c.git_url, c.notes),
            None => (
                None,
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ),
        };
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如：浙江医药")
                .default_value(name)
        });
        let system_info = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如：E9 9.00.2409 / SQL Server / JDK 1.8")
                .default_value(system_info)
        });
        let svn_url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://svn.example.com/repo")
                .default_value(svn_url)
        });
        let git_url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://git.example.com/org/project（可选）")
                .default_value(git_url)
        });
        let notes = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("负责人、部署说明、注意事项等")
                .default_value(notes)
        });
        self.customer_editor = Some(CustomerEditorState {
            editing_id,
            name,
            system_info,
            svn_url,
            git_url,
            notes,
            error: None,
        });
        cx.notify();
    }

    /// 取消客户卡片编辑。
    pub fn on_customer_editor_cancel(&mut self, cx: &mut Context<Self>) {
        self.customer_editor = None;
        cx.notify();
    }

    /// 保存客户卡片（原子写 config.json 并同步 MCP）。
    pub fn on_customer_editor_save(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.customer_editor else {
            return;
        };
        let name = editor.name.read(cx).value().trim().to_string();
        if name.is_empty() {
            if let Some(editor) = &mut self.customer_editor {
                editor.error = Some("请填写客户名称。".into());
            }
            cx.notify();
            return;
        }
        let card = CustomerCard {
            id: editor
                .editing_id
                .clone()
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            name,
            system_info: editor.system_info.read(cx).value().trim().to_string(),
            svn_url: editor.svn_url.read(cx).value().trim().to_string(),
            git_url: editor.git_url.read(cx).value().trim().to_string(),
            notes: editor.notes.read(cx).value().trim().to_string(),
        };
        let is_edit = editor.editing_id.is_some();
        if is_edit {
            if let Some(target) = self.config.customers.iter_mut().find(|c| c.id == card.id) {
                *target = card;
            }
        } else {
            self.config.customers.push(card);
        }
        self.mcp_registry.set_customers(self.config.customers.clone());
        let cfg = self.config.clone();
        self.customer_editor = None;
        self.customer_toast = Some("客户卡片已保存".into());
        self.persist_config(cfg, cx);
        cx.notify();
    }

    /// 删除指定客户卡片并解绑关联环境，同步 MCP。
    pub fn on_delete_customer(&mut self, id: String, cx: &mut Context<Self>) {
        self.config.customers.retain(|c| c.id != id);
        let mut affected_envs = Vec::new();
        for env in &mut self.config.environments {
            if env.customer_id.as_deref() == Some(id.as_str()) {
                env.customer_id = None;
                affected_envs.push(env.id.clone());
            }
        }
        self.mcp_registry.set_customers(self.config.customers.clone());
        self.mcp_registry
            .set_environments(self.config.environments.clone());
        for env_id in affected_envs {
            self.sync_mcp_env(&env_id);
        }
        let cfg = self.config.clone();
        self.customer_toast = Some("客户卡片已删除（已解绑关联环境）".into());
        self.persist_config(cfg, cx);
        cx.notify();
    }

    /// 复制客户卡片中的 SVN / Git 等文本到剪贴板。
    pub fn on_copy_customer_text(
        &mut self,
        text: String,
        label: &'static str,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
        self.customer_toast = Some(SharedString::from(format!("{label}已复制到剪贴板")));
        cx.notify();
    }

    /// 直接进入某个已登录环境的工作台。
    pub fn on_enter_workbench(&mut self, env_id: String, cx: &mut Context<Self>) {
        if !self.is_env_connected(&env_id) {
            self.on_env_switch(env_id, cx);
            return;
        }
        if self.active_env.as_deref() != Some(env_id.as_str()) {
            self.query.reset_all();
            self.active_env = Some(env_id.clone());
            self.config.last_active = Some(env_id);
            let cfg = self.config.clone();
            self.persist_config(cfg, cx);
        }
        self.mode = Mode::Main;
        cx.notify();
    }

    /// 退出指定环境的登录（不影响其他已登录环境）。
    pub fn on_logout_env(&mut self, env_id: String, cx: &mut Context<Self>) {
        let Some(env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        let secrets = Arc::clone(&self.secrets);
        let env_for_work = env.clone();
        let env_id_for_done = env_id.clone();
        self.run_env_core_always(
            &env_id,
            cx,
            move |session| match session {
                Some(mut session) => {
                    let result = session::logout(&env_for_work, &secrets, &mut session);
                    (Some(session), result)
                }
                None => (None, Ok(())),
            },
            move |view, result, cx| {
                view.cached_accounts.remove(&env_id_for_done);
                view.mcp_registry.remove(&env_id_for_done);
                if let Err(e) = result {
                    view.login_form.error = Some(e.to_string().into());
                } else {
                    if view.active_env.as_deref() == Some(env_id_for_done.as_str()) {
                        view.query.reset_all();
                        view.mode = Mode::Login;
                        view.login_form.reset_session_state();
                        view.login_form.pending_account = Some(env.login_id.clone());
                        view.login_form.pending_password = Some(String::new());
                    }
                    view.login_form.notice = Some(format!("环境「{}」已退出登录。", env.name).into());
                }
                cx.notify();
            },
        );
    }

    /// 按 id 查环境配置。
    pub fn env_by_id(&self, id: &str) -> Option<&Environment> {
        self.config.environments.iter().find(|e| e.id == id)
    }

    /// 当前活动环境（克隆，供后台 closure 移动；若选中离线快照则返回其虚拟只读环境元数据）。
    pub fn active_env_clone(&self) -> Option<Environment> {
        let id = self.active_env.as_deref()?;
        if let Some(env) = self.env_by_id(id) {
            return Some(env.clone());
        }
        let snap = self.offline_snapshots.get(id)?;
        Some(Environment {
            id: snap.env_id.clone(),
            name: snap.display_name(),
            system_kind: snap.manifest.system_kind,
            base_url: snap.manifest.base_url.clone(),
            login_id: String::new(),
            trusted_fingerprint: None,
            customer_id: None,
        })
    }

    // ───────────────────────── 离线快照导出与导入 ─────────────────────────

    /// 打开离线快照导出弹窗。
    pub fn open_snapshot_export(
        &mut self,
        env_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        if !self.is_env_connected(&env_id) || self.is_offline_snapshot(&env_id) {
            return;
        }
        let workflow_ids = cx.new(|cx| {
            InputState::new(window, cx).placeholder("例如：12, 45, 88（留空则不定向深采）")
        });
        self.snapshot_export = Some(SnapshotExportState {
            env_id,
            env_name: env.name,
            include_base_catalog: true,
            include_ecode: true,
            all_workflows: false,
            include_form_js: true,
            throttle_ms: 300,
            workflow_ids,
            exporting: false,
            cancel: Arc::new(AtomicBool::new(false)),
            progress_text: None,
            progress_done: 0,
            progress_total: 0,
            started_at: None,
            done_notice: None,
            error: None,
        });
        cx.notify();
    }

    /// 关闭离线快照导出弹窗。
    pub fn on_snapshot_export_close(&mut self, cx: &mut Context<Self>) {
        if self
            .snapshot_export
            .as_ref()
            .is_some_and(|s| s.exporting)
        {
            return;
        }
        self.snapshot_export = None;
        cx.notify();
    }

    /// 取消进行中的离线快照导出。
    pub fn on_snapshot_export_cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.snapshot_export.as_mut() {
            state.cancel.store(true, Ordering::Relaxed);
            state.progress_text = Some("正在取消并打包已完成部分…".into());
            cx.notify();
        }
    }

    /// 选择保存位置并开始全新导出离线快照 `.zip`。
    pub fn on_snapshot_export_start(&mut self, cx: &mut Context<Self>) {
        self.run_snapshot_export(false, cx);
    }

    /// 从已有离线快照 `.zip` 断点续传（自动跳过已采集的基础目录、e-code 与流程）。
    pub fn on_snapshot_export_resume(&mut self, cx: &mut Context<Self>) {
        self.run_snapshot_export(true, cx);
    }

    pub(super) fn run_snapshot_export(&mut self, is_resume: bool, cx: &mut Context<Self>) {
        let (env_id, include_base, include_ecode, all_workflows, include_form_js, throttle_ms, raw_wf_ids) = {
            let Some(state) = self.snapshot_export.as_ref() else {
                return;
            };
            if state.exporting {
                return;
            }
            (
                state.env_id.clone(),
                state.include_base_catalog,
                state.include_ecode,
                state.all_workflows,
                state.include_form_js,
                state.throttle_ms,
                state.workflow_ids.read(cx).value().to_string(),
            )
        };
        let Some(env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        let Some(client) = self
            .sessions
            .get(&env_id)
            .filter(|s| s.account.is_some())
            .map(|s| s.engine.client.clone())
        else {
            if let Some(state) = self.snapshot_export.as_mut() {
                state.error = Some("当前环境会话不可用，请重新登录后再导出。".into());
            }
            cx.notify();
            return;
        };

        let workflow_ids: Vec<String> = raw_wf_ids
            .split([',', '，', ';', '；', '\n', ' '])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
        let cur_tenant = self.mcp_registry.current_e10_tenant(&env_id);
        let mut opts = ExportOptions {
            include_base_catalog: include_base,
            include_ecode,
            workflow_ids,
            all_workflows,
            include_form_js,
            max_workflows: 0,
            throttle_ms,
            resume_from: None,
            tenant_key: cur_tenant.as_ref().map(|t| t.tenant_key.clone()),
            tenant_name: cur_tenant.as_ref().map(|t| t.tenant_name.clone()),
        };

        let default_name = format!(
            "{}-{}-snapshot.zip",
            env.name
                .chars()
                .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                    '_'
                } else {
                    c
                })
                .collect::<String>(),
            env.system_kind.as_str()
        );
        // 异步在后台线程弹出原生文件对话框，绝不在 GPUI UI 线程同步阻塞（防 Win32 消息重入崩溃）。
        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_executor()
                .spawn(async move {
                    if is_resume {
                        crate::file_dialog::pick_open_zip_path()
                    } else {
                        crate::file_dialog::pick_save_zip_path(&default_name)
                    }
                })
                .await;
            let Some(output_path) = picked else {
                return;
            };
            if is_resume {
                opts.resume_from = Some(output_path.clone());
            }
            let cancel = Arc::new(AtomicBool::new(false));
            let cancel_for_ui = Arc::clone(&cancel);
            let started = this
                .update(cx, |view, cx| {
                    let Some(state) = view.snapshot_export.as_mut() else {
                        return false;
                    };
                    if state.exporting {
                        return false;
                    }
                    state.cancel = cancel_for_ui;
                    state.exporting = true;
                    state.error = None;
                    state.done_notice = None;
                    state.progress_text = Some("正在初始化离线采集…".into());
                    state.progress_done = 0;
                    state.progress_total = 0;
                    state.started_at = Some(std::time::Instant::now());
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !started {
                return;
            }

            let shared_progress: Arc<Mutex<Option<(String, usize, usize)>>> =
                Arc::new(Mutex::new(None));
            let prog_writer = Arc::clone(&shared_progress);
            let prog_reader = Arc::clone(&shared_progress);
            let done_flag = Arc::new(AtomicBool::new(false));
            let done_reader = Arc::clone(&done_flag);

            // 轮询进度文本与进度条回 UI（200ms 刷新，同时驱动已用时间/ETA 实时更新）
            let this_poll = this.clone();
            cx.spawn(async move |cx| {
                while !done_reader.load(Ordering::Relaxed) {
                    cx.background_executor()
                        .timer(Duration::from_millis(200))
                        .await;
                    let latest = prog_reader.lock().ok().and_then(|mut g| g.take());
                    let ok = this_poll
                        .update(cx, |view, cx| {
                            if let Some(s) = view.snapshot_export.as_mut() {
                                if s.exporting {
                                    if let Some((stage, done, total)) = latest {
                                        s.progress_text = Some(stage.into());
                                        s.progress_done = done;
                                        s.progress_total = total;
                                    }
                                    cx.notify();
                                }
                            }
                        })
                        .is_ok();
                    if !ok {
                        break;
                    }
                }
            })
            .detach();

            let res = cx
                .background_executor()
                .spawn(async move {
                    snapshot::export_snapshot(&env, &client, &output_path, &opts, &cancel, |p| {
                        if let Ok(mut g) = prog_writer.lock() {
                            *g = Some((p.stage, p.done, p.total));
                        }
                    })
                })
                .await;
            done_flag.store(true, Ordering::Relaxed);
            let _ = this.update(cx, |view, cx| {
                if let Some(s) = view.snapshot_export.as_mut() {
                    s.exporting = false;
                    s.progress_text = None;
                    s.progress_done = 0;
                    s.progress_total = 0;
                    s.started_at = None;
                    match res {
                        Ok(report) => {
                            let status_word = if report.cancelled {
                                "已取消，已保存已完成部分"
                            } else {
                                "离线快照导出成功 ✓"
                            };
                            s.done_notice = Some(
                                format!(
                                    "{status_word}：{}（目录 {} 项 · e-code {} 个 · 深度流程 {} 条）",
                                    report.output_path.display(),
                                    report.manifest.cached_queries.len(),
                                    report.manifest.ecode_files_count,
                                    report.manifest.cached_workflows.len(),
                                )
                                .into(),
                            );
                        }
                        Err(e) => {
                            s.error = Some(format!("导出失败：{e}").into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 导入离线快照 `.zip` 并立即挂载到环境列表与 MCP 服务。
    pub fn on_import_offline_snapshot(&mut self, cx: &mut Context<Self>) {
        // 异步在后台线程弹出原生文件选择对话框，绝不在 GPUI UI 线程同步阻塞。
        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_executor()
                .spawn(async move { crate::file_dialog::pick_open_zip_path() })
                .await;
            let Some(path) = picked else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                view.login_form.error = None;
                view.login_form.notice = Some("正在加载离线快照…".into());
                cx.notify();
            });

            let path_str = path.to_string_lossy().to_string();
            let loaded = cx
                .background_executor()
                .spawn(async move { OfflineSnapshot::load(&path) })
                .await;
            let _ = this.update(cx, |view, cx| {
                match loaded {
                    Ok(snap) => {
                        let arc = Arc::new(snap);
                        let env_id = arc.env_id.clone();
                        let display = arc.display_name();
                        view.mcp_registry
                            .upsert(LiveConnection::from_offline(Arc::clone(&arc)));
                        view.offline_snapshots.insert(env_id.clone(), arc);
                        view.active_env = Some(env_id);
                        if !view.config.offline_snapshots.contains(&path_str) {
                            view.config.offline_snapshots.push(path_str);
                            let cfg = view.config.clone();
                            view.persist_config(cfg, cx);
                        }
                        view.login_form.error = None;
                        view.login_form.notice = Some(
                            format!("已挂载离线快照「{display}」，可直接进入工作台或通过 MCP 查询。").into(),
                        );
                    }
                    Err(e) => {
                        view.login_form.notice = None;
                        view.login_form.error = Some(format!("导入离线快照失败：{e}").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 移除已挂载的离线快照（仅卸载内存与配置引用，不删除磁盘上的 `.zip` 文件）。
    pub fn on_remove_offline_snapshot(&mut self, env_id: String, cx: &mut Context<Self>) {
        let removed = self.offline_snapshots.remove(&env_id);
        self.mcp_registry.remove(&env_id);
        if let Some(snap) = removed {
            let p_str = snap.file_path.to_string_lossy().to_string();
            self.config.offline_snapshots.retain(|s| s != &p_str);
            let cfg = self.config.clone();
            self.persist_config(cfg, cx);
            if self.active_env.as_deref() == Some(env_id.as_str()) {
                self.query.reset_all();
                self.active_env = self.config.environments.first().map(|e| e.id.clone());
                self.mode = Mode::Login;
            }
            self.login_form.notice = Some(format!("已移除离线快照「{}」。", snap.display_name()).into());
        }
        cx.notify();
    }

    // ───────────────────────── 应用内自动检测更新 ─────────────────────────

    /// 启动时后台静默检测新版本（失败完全忽略，不打扰用户）。
    pub(super) fn check_update_silently(&mut self, cx: &mut Context<Self>) {
        let url = updater::DEFAULT_UPDATE_URL.to_string();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { updater::check_for_update(&url) })
                .await;
            if let Ok(info) = res {
                let _ = this.update(cx, |view, cx| {
                    if info.has_update {
                        tracing::info!(latest = %info.latest_version, "检测到新版本可用");
                    }
                    view.available_update = Some(info);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // ───────────────────────── 验证码 AI 识图（仅自动填充，绝不自动提交） ─────────────────────────

    /// 打开验证码 AI 识图设置弹窗（API Key 从系统钥匙串读取预填）。
    pub fn open_captcha_ai_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cfg = &self.config.captcha_ai;
        let saved_key = self
            .secrets
            .get(AI_KEYRING_ENV_ID, SecretKind::AiApiKey)
            .ok()
            .flatten()
            .unwrap_or_default();
        let base_url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://dashscope.aliyuncs.com/compatible-mode/v1")
                .default_value(cfg.base_url.clone())
        });
        let api_key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("sk-...")
                .default_value(saved_key)
        });
        let model = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如：qwen-vl-max / gpt-4o-mini")
                .default_value(cfg.model.clone())
        });
        self.captcha_ai_editor = Some(CaptchaAiEditorState {
            enabled: cfg.enabled,
            base_url,
            api_key,
            model,
            error: None,
        });
        cx.notify();
    }

    /// 取消验证码 AI 识图设置。
    pub fn on_captcha_ai_cancel(&mut self, cx: &mut Context<Self>) {
        self.captcha_ai_editor = None;
        cx.notify();
    }

    /// 校验并保存验证码 AI 识图配置（非敏感配置写 config.json，API Key 写系统钥匙串）。
    pub fn on_captcha_ai_save(&mut self, cx: &mut Context<Self>) {
        let (enabled, base_url, api_key, model) = {
            let Some(ed) = self.captcha_ai_editor.as_ref() else {
                return;
            };
            (
                ed.enabled,
                ed.base_url.read(cx).value().trim().to_string(),
                ed.api_key.read(cx).value().trim().to_string(),
                ed.model.read(cx).value().trim().to_string(),
            )
        };

        if enabled {
            if let Err(e) = captcha_ai::build_completions_url(&base_url) {
                if let Some(ed) = self.captcha_ai_editor.as_mut() {
                    ed.error = Some(e.to_string().into());
                }
                cx.notify();
                return;
            }
            if model.is_empty() {
                if let Some(ed) = self.captcha_ai_editor.as_mut() {
                    ed.error = Some("开启自动识图时必须填写识图模型名称。".into());
                }
                cx.notify();
                return;
            }
            if api_key.is_empty() {
                if let Some(ed) = self.captcha_ai_editor.as_mut() {
                    ed.error = Some("开启自动识图时必须填写 API Key。".into());
                }
                cx.notify();
                return;
            }
        }

        self.config.captcha_ai = CaptchaAiConfig {
            enabled,
            base_url,
            model,
        };
        self.captcha_ai_editor = None;
        let cfg = self.config.clone();
        self.persist_config(cfg, cx);

        let secrets = Arc::clone(&self.secrets);
        cx.background_executor()
            .spawn(async move {
                if api_key.is_empty() {
                    let _ = secrets.delete(AI_KEYRING_ENV_ID, SecretKind::AiApiKey);
                } else if let Err(e) = secrets.set(AI_KEYRING_ENV_ID, SecretKind::AiApiKey, &api_key)
                {
                    tracing::warn!(error = %e, "保存 AI 识图 API Key 失败");
                }
            })
            .detach();
        cx.notify();
    }

    /// 验证码加载完成后按配置在后台调用 AI 识别并自动填充验证码输入框（绝不自动提交登录）。
    pub(super) fn trigger_captcha_ai_fill(
        &mut self,
        env_id: String,
        image_bytes: Vec<u8>,
        mime: String,
        cx: &mut Context<Self>,
    ) {
        self.captcha_ai_gen += 1;
        let gen = self.captcha_ai_gen;
        let cfg = self.config.captcha_ai.clone();
        if !cfg.enabled
            || cfg.base_url.trim().is_empty()
            || cfg.model.trim().is_empty()
            || image_bytes.is_empty()
        {
            return;
        }
        self.login_form.notice = Some("正在调用 AI 自动识别验证码…".into());
        cx.notify();

        let secrets = Arc::clone(&self.secrets);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let key = secrets
                        .get(AI_KEYRING_ENV_ID, SecretKind::AiApiKey)
                        .ok()
                        .flatten()
                        .unwrap_or_default();
                    captcha_ai::recognize_captcha(&cfg, &key, &image_bytes, &mime)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.captcha_ai_gen != gen
                    || view.active_env.as_deref() != Some(env_id.as_str())
                    || view.mode != Mode::Login
                    || !view.login_form.has_captcha
                {
                    return;
                }
                match res {
                    Ok(code) => {
                        view.login_form.pending_code = Some(code);
                        view.login_form.notice =
                            Some("AI 已自动识别并填充验证码，请核对后手动点击登录。".into());
                    }
                    Err(e) => {
                        view.login_form.notice =
                            Some(format!("AI 识图未成功（{e}），请手动输入验证码。").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 检查更新弹窗打开（固定向官方 GitHub Releases 检查）。
    pub fn open_update_dialog(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.update_dialog = Some(UpdateDialogState {
            checking: false,
            downloading: false,
            status: None,
            downloaded_bytes: 0,
            total_bytes: None,
            started_at: None,
            error: None,
        });
        cx.notify();
        if self.available_update.is_none() {
            self.on_check_update_manual(cx);
        }
    }

    /// 关闭「检查更新」弹窗。
    pub fn on_update_dialog_close(&mut self, cx: &mut Context<Self>) {
        if self.update_dialog.as_ref().is_some_and(|s| s.downloading) {
            return;
        }
        self.update_dialog = None;
        cx.notify();
    }

    /// 立即向官方 GitHub Releases 检查新版本。
    pub fn on_check_update_manual(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.update_dialog.as_ref() {
            if state.checking || state.downloading {
                return;
            }
        } else {
            return;
        }

        let url = updater::DEFAULT_UPDATE_URL.to_string();
        if let Some(state) = self.update_dialog.as_mut() {
            state.checking = true;
            state.error = None;
            state.status = Some("正在检查远程版本…".into());
        }
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { updater::check_for_update(&url) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Some(state) = view.update_dialog.as_mut() {
                    state.checking = false;
                    match res {
                        Ok(info) => {
                            let has_upd = info.has_update;
                            let ver = info.latest_version.clone();
                            view.available_update = Some(info);
                            state.error = None;
                            state.status = Some(if has_upd {
                                format!("发现新版本 v{ver}，点击下方按钮即可自动下载并更新。").into()
                            } else {
                                format!("当前已是最新版本（v{ver}）。").into()
                            });
                        }
                        Err(e) => {
                            state.status = None;
                            state.error = Some(format!("检查更新失败：{e}").into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 一键下载新版本、校验 SHA-256 并自动替换重启。
    pub fn on_download_and_apply_update(&mut self, cx: &mut Context<Self>) {
        let Some(info) = self.available_update.clone().filter(|u| u.has_update) else {
            return;
        };
        if let Some(state) = self.update_dialog.as_mut() {
            if state.downloading {
                return;
            }
            state.downloading = true;
            state.error = None;
            state.downloaded_bytes = 0;
            state.total_bytes = None;
            state.started_at = Some(std::time::Instant::now());
            state.status = Some(
                format!(
                    "正在连接下载 v{} 更新包…",
                    info.latest_version
                )
                .into(),
            );
        }
        cx.notify();

        let shared_prog: Arc<Mutex<Option<updater::DownloadProgress>>> =
            Arc::new(Mutex::new(None));
        let prog_writer = Arc::clone(&shared_prog);
        let prog_reader = Arc::clone(&shared_prog);
        let done_flag = Arc::new(AtomicBool::new(false));
        let done_reader = Arc::clone(&done_flag);

        cx.spawn(async move |this, cx| {
            while !done_reader.load(Ordering::Relaxed) {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let latest = prog_reader.lock().ok().and_then(|mut g| g.take());
                let ok = this
                    .update(cx, |view, cx| {
                        if let Some(s) = view.update_dialog.as_mut() {
                            if s.downloading {
                                if let Some(p) = latest {
                                    s.status = Some(p.stage.into());
                                    s.downloaded_bytes = p.downloaded;
                                    s.total_bytes = p.total;
                                }
                                cx.notify();
                            }
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    updater::download_and_apply_update_with_progress(&info, |p| {
                        if let Ok(mut g) = prog_writer.lock() {
                            *g = Some(p);
                        }
                    })
                })
                .await;
            done_flag.store(true, Ordering::Relaxed);
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(()) => {
                        tracing::info!("更新包已就绪，正在退出当前进程以完成替换重启");
                        std::process::exit(0);
                    }
                    Err(e) => {
                        if let Some(state) = view.update_dialog.as_mut() {
                            state.downloading = false;
                            state.status = None;
                            state.downloaded_bytes = 0;
                            state.total_bytes = None;
                            state.started_at = None;
                            state.error = Some(format!("下载或应用更新失败：{e}").into());
                        }
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// 指定环境是否有在途操作。
    pub fn is_busy(&self, env_id: &str) -> bool {
        self.busy_envs.contains(env_id)
    }

    /// 当前活动环境是否忙。
    pub fn active_busy(&self) -> bool {
        self.active_env
            .as_deref()
            .is_some_and(|id| self.is_busy(id))
    }

    /// 把待写入的输入值刷进输入 Entity（set_value 需要 Window，只能在 render 期执行）。
    pub(super) fn apply_pending_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(account) = self.login_form.pending_account.take() {
            self.login_form
                .account
                .update(cx, |state, cx| state.set_value(account, window, cx));
        }
        if let Some(password) = self.login_form.pending_password.take() {
            self.login_form
                .password
                .update(cx, |state, cx| state.set_value(password, window, cx));
        }
        if self.login_form.clear_code {
            self.login_form.clear_code = false;
            self.login_form
                .code
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        if let Some(code) = self.login_form.pending_code.take() {
            self.login_form
                .code
                .update(cx, |state, cx| state.set_value(code, window, cx));
        }
    }

    /// 统一桥接（§4.3）：同步 core 放后台线程，结果回前台。
    ///
    /// `work` 收到从 map 取出的会话（可能为 None），返回（会话, 结果）；
    /// 完成后会话放回 map 再调用 `on_done`。busy 期间拒绝同环境新操作。
    ///
    /// 陈旧性守卫（CR-001）：在途操作期间用户可能已切换环境，此时跳过 `on_done`，
    /// 避免旧环境结果覆盖共享 login_form/mode（与冷却 ticker 的 active_env 守卫一致）。
    /// 会话在守卫前已归位 map，跳过仅丢弃 UI 应用；`"__config__"` 伪环境豁免。
    /// 配置管理流（环境编辑保存/删除确认）须始终应用 config 变更，
    /// 改用 [`Self::run_env_core_always`]。
    pub fn run_env_core<T: Send + 'static>(
        &mut self,
        env_id: &str,
        cx: &mut Context<Self>,
        work: impl FnOnce(Option<EnvSession>) -> (Option<EnvSession>, T) + Send + 'static,
        on_done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.run_env_core_inner(env_id, cx, work, on_done, true);
    }

    /// 同 [`Self::run_env_core`]，但环境已非活动时 `on_done` 仍执行（豁免陈旧性守卫）。
    ///
    /// 仅供配置管理流（环境编辑保存/删除确认）：其 on_done 须无条件应用 config
    /// 变更并关闭编辑器；对共享 login_form/mode 的改写已在回调内部按 active_env 守卫。
    pub(super) fn run_env_core_always<T: Send + 'static>(
        &mut self,
        env_id: &str,
        cx: &mut Context<Self>,
        work: impl FnOnce(Option<EnvSession>) -> (Option<EnvSession>, T) + Send + 'static,
        on_done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.run_env_core_inner(env_id, cx, work, on_done, false);
    }

    /// 统一桥接实现：`guard_stale` 控制是否启用陈旧性守卫（见 [`Self::run_env_core`]）。
    pub(super) fn run_env_core_inner<T: Send + 'static>(
        &mut self,
        env_id: &str,
        cx: &mut Context<Self>,
        work: impl FnOnce(Option<EnvSession>) -> (Option<EnvSession>, T) + Send + 'static,
        on_done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        guard_stale: bool,
    ) {
        if self.busy_envs.contains(env_id) {
            self.login_form.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        self.busy_envs.insert(env_id.to_string());
        let env_id = env_id.to_string();
        let session = self.sessions.remove(&env_id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (session, result) = cx
                .background_executor()
                .spawn(async move { work(session) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.busy_envs.remove(&env_id);
                if let Some(session) = session {
                    view.sessions.insert(env_id.clone(), session);
                }
                // 陈旧结果只归位会话，不应用到 UI（跨环境密码预填/验证码/mode 污染）。
                let stale = guard_stale
                    && env_id != "__config__"
                    && view.active_env.as_deref() != Some(env_id.as_str());
                if !stale {
                    on_done(view, result, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 后台保存配置（config.json 原子写也走统一桥接）。
    pub(super) fn persist_config(&mut self, cfg: AppConfig, cx: &mut Context<Self>) {
        self.run_env_core(
            "__config__",
            cx,
            move |_| (None, config::save(&cfg)),
            |view, result, cx| {
                if let Err(e) = result {
                    view.login_form.notice = Some(format!("配置保存失败：{e}").into());
                    cx.notify();
                }
            },
        );
    }

}
