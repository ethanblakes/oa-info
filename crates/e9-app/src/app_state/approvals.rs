//! 业务数据 AI 访问审批、代码仓认证弹窗与本地缓存清理。

use super::*;
impl RootView {
    /// 打开「业务数据 AI 访问权限」设置（直接进入设置中心 → AI 与 MCP 权限）。
    pub fn open_business_data_manager(&mut self, cx: &mut Context<Self>) {
        self.settings_tab = SettingsTab::McpAndSecurity;
        self.mode = Mode::Settings;
        cx.notify();
    }

    /// 关闭「业务数据 AI 访问权限」管理弹窗。
    pub fn close_business_data_manager(&mut self, cx: &mut Context<Self>) {
        self.business_data_manager_open = false;
        cx.notify();
    }

    /// 立即关闭某项业务数据免询问权限（关闭无需倒计时，立即生效）。
    pub fn on_disable_business_data_scope(
        &mut self,
        scope: BusinessDataScope,
        cx: &mut Context<Self>,
    ) {
        self.config.business_data.set(scope, false);
        self.mcp_registry
            .set_business_data_permissions(self.config.business_data);
        let cfg = self.config.clone();
        self.persist_config(cfg, cx);
        cx.notify();
    }

    /// 一键关闭全部业务数据免询问权限。
    pub fn on_disable_all_business_data(&mut self, cx: &mut Context<Self>) {
        self.config.business_data = Default::default();
        self.mcp_registry
            .set_business_data_permissions(self.config.business_data);
        let cfg = self.config.clone();
        self.persist_config(cfg, cx);
        cx.notify();
    }

    /// 打开「开启业务数据免询问权限」醒目警告 + 5 秒倒计时 + 免责声明确认弹窗。
    pub fn open_business_data_consent(
        &mut self,
        scope: BusinessDataScope,
        approval_ticket_id: Option<u64>,
        ai_reason: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.business_data_consent_gen += 1;
        let gen = self.business_data_consent_gen;
        self.business_data_consent = Some(BusinessDataConsentState {
            scope,
            countdown_secs: 5,
            approval_ticket_id,
            ai_reason,
        });
        cx.notify();

        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let keep_going = this
                .update(cx, |view, cx| {
                    if view.business_data_consent_gen != gen {
                        return false;
                    }
                    let Some(state) = view.business_data_consent.as_mut() else {
                        return false;
                    };
                    if state.countdown_secs > 0 {
                        state.countdown_secs -= 1;
                        cx.notify();
                    }
                    state.countdown_secs > 0
                })
                .unwrap_or(false);
            if !keep_going {
                break;
            }
        })
        .detach();
    }

    /// 取消开启业务数据免询问权限。
    pub fn on_business_data_consent_cancel(&mut self, cx: &mut Context<Self>) {
        self.business_data_consent_gen += 1;
        if let Some(state) = self.business_data_consent.take() {
            if let Some(ticket_id) = state.approval_ticket_id {
                self.mcp_registry.resolve_pending_approval(ticket_id, false);
            }
        }
        cx.notify();
    }

    /// 5 秒倒计时结束后确认开启业务数据免询问权限并落盘配置。
    pub fn on_business_data_consent_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.business_data_consent.as_ref() else {
            return;
        };
        if state.countdown_secs > 0 {
            return;
        }
        let scope = state.scope;
        let ticket_id = state.approval_ticket_id;
        self.business_data_consent_gen += 1;
        self.business_data_consent = None;

        self.config.business_data.set(scope, true);
        self.mcp_registry
            .set_business_data_permissions(self.config.business_data);
        let cfg = self.config.clone();
        self.persist_config(cfg, cx);
        if let Some(tid) = ticket_id {
            self.mcp_registry.resolve_pending_approval(tid, true);
        }
        cx.notify();
    }

    /// 处理 AI 单次业务数据访问审批（true = 仅放行本次调用，false = 拒绝）。
    pub fn on_business_data_call_decision(&mut self, approved: bool, cx: &mut Context<Self>) {
        if let Some(prompt) = self.business_data_call_prompt.take() {
            self.mcp_registry
                .resolve_pending_approval(prompt.ticket_id, approved);
        }
        cx.notify();
    }

    /// 取消 SVN 账号密码验证弹窗。
    pub fn on_svn_auth_cancel(&mut self, cx: &mut Context<Self>) {
        self.pending_svn_auth_ticket = None;
        if let Some(p) = self.svn_auth_prompt.take() {
            self.mcp_registry.resolve_pending_svn_auth(p.ticket_id, None);
        }
        cx.notify();
    }

    /// 提交 SVN 账号密码验证弹窗（唤醒等待中的 MCP 线程重试）。
    pub fn on_svn_auth_submit(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.svn_auth_prompt.as_ref() else {
            return;
        };
        let username = p.username.read(cx).value().trim().to_string();
        let password = p.password.read(cx).value().to_string();
        if username.is_empty() || password.is_empty() {
            if let Some(p_mut) = self.svn_auth_prompt.as_mut() {
                p_mut.error = Some("请输入完整的 SVN 账号和密码。".into());
            }
            cx.notify();
            return;
        }
        let ticket_id = p.ticket_id;
        let save = p.save;
        self.svn_auth_prompt = None;
        self.pending_svn_auth_ticket = None;
        self.mcp_registry.resolve_pending_svn_auth(
            ticket_id,
            Some(SvnAuthSubmission {
                creds: e9_core::svn::SvnCreds { username, password },
                save,
            }),
        );
        cx.notify();
    }

    /// 在 render 阶段（拥有 Window 句柄时）消费待初始化的 SVN 认证票据，构建输入框。
    pub(super) fn sync_pending_svn_auth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.svn_auth_prompt.is_some() {
            return;
        }
        let Some(ticket) = self.pending_svn_auth_ticket.take() else {
            return;
        };
        let (user_ph, pass_ph) = match ticket.kind {
            RepoAuthKind::Git => ("Git 账号", "密码或 Personal Access Token"),
            RepoAuthKind::Svn => ("SVN 账号", "SVN 密码"),
        };
        let username = cx.new(|cx| InputState::new(window, cx).placeholder(user_ph));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(pass_ph)
        });
        self.svn_auth_prompt = Some(SvnAuthPromptState {
            ticket_id: ticket.id,
            kind: ticket.kind,
            customer_name: ticket.customer_name,
            svn_url: ticket.svn_url,
            username,
            password,
            save: true,
            error: None,
        });
    }

    /// 事件驱动监听 MCP 业务数据审批队列与代码仓认证队列（空闲时零轮询）。
    pub(super) fn start_business_data_approval_poller(&mut self, cx: &mut Context<Self>) {
        let registry = self.mcp_registry.clone();
        let wakeup_rx = registry.ui_wakeup_receiver();
        cx.spawn(async move |this, cx| loop {
            if wakeup_rx.recv().await.is_err() {
                break;
            }
            let ticket = registry.peek_pending_approval();
            let svn_ticket = registry.peek_pending_svn_auth();
            let alive = this
                .update(cx, |view, cx| {
                    // 清理已超时的 SVN 认证弹窗
                    if let Some(p) = &view.svn_auth_prompt {
                        let still_waiting = svn_ticket
                            .as_ref()
                            .map(|t| t.id == p.ticket_id)
                            .unwrap_or(false);
                        if !still_waiting {
                            view.svn_auth_prompt = None;
                            cx.notify();
                        }
                    }
                    if view.svn_auth_prompt.is_none() && view.pending_svn_auth_ticket.is_none() {
                        if let Some(st) = svn_ticket {
                            view.pending_svn_auth_ticket = Some(st);
                            cx.notify();
                        }
                    }

                    // 若当前弹窗对应的票据已超时被 MCP 侧清理，自动关闭失效弹窗
                    if let Some(prompt) = &view.business_data_call_prompt {
                        let still_waiting = ticket
                            .as_ref()
                            .map(|t| t.id == prompt.ticket_id)
                            .unwrap_or(false);
                        if !still_waiting {
                            view.business_data_call_prompt = None;
                            cx.notify();
                        }
                    }
                    if let Some(consent) = &view.business_data_consent {
                        if let Some(tid) = consent.approval_ticket_id {
                            let still_waiting = ticket
                                .as_ref()
                                .map(|t| t.id == tid)
                                .unwrap_or(false);
                            if !still_waiting {
                                view.business_data_consent_gen += 1;
                                view.business_data_consent = None;
                                cx.notify();
                            }
                        }
                    }

                    // 若当前没有展示中的审批弹窗且队列有新请求，立即弹出
                    if view.business_data_call_prompt.is_none()
                        && view.business_data_consent.is_none()
                    {
                        if let Some(t) = ticket {
                            match t.kind {
                                BusinessApprovalKind::SingleCall {
                                    tool_name,
                                    scope,
                                    env_name,
                                    summary,
                                    params_preview,
                                } => {
                                    view.business_data_call_prompt =
                                        Some(BusinessDataCallPromptState {
                                            ticket_id: t.id,
                                            scope,
                                            tool_name,
                                            env_name,
                                            summary,
                                            params_preview,
                                        });
                                    cx.notify();
                                }
                                BusinessApprovalKind::EnableScope { scope, reason } => {
                                    view.open_business_data_consent(
                                        scope,
                                        Some(t.id),
                                        Some(reason),
                                        cx,
                                    );
                                }
                            }
                        }
                    }
                })
                .is_ok();
            if !alive {
                break;
            }
        })
        .detach();
    }

    /// 后台统计本地缓存（Git 裸仓与日志缓存）占用字节数。
    pub fn refresh_cache_usage(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let bytes = cx
                .background_executor()
                .spawn(async move { config::compute_cache_usage_bytes() })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.cache_usage_bytes = bytes;
                cx.notify();
            });
        })
        .detach();
    }

    /// 后台一键清理本地缓存（Git 裸仓缓存与 E9 日志缓存）。
    pub fn clear_local_cache(&mut self, cx: &mut Context<Self>) {
        self.cache_toast = Some(SharedString::from("正在清理本地缓存…"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let freed = config::clear_local_cache();
                    let remaining = config::compute_cache_usage_bytes();
                    (freed, remaining)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                let (freed, remaining) = outcome;
                view.cache_usage_bytes = remaining;
                view.cache_toast = Some(match freed {
                    Ok(n) if n > 0 => SharedString::from(format!(
                        "已清理本地缓存，释放 {}",
                        config::format_bytes(n)
                    )),
                    Ok(_) => SharedString::from("本地缓存为空，无需清理。"),
                    Err(e) => SharedString::from(e.to_string()),
                });
                cx.notify();
            });
        })
        .detach();
    }

}
