//! 登录状态机（E9/E10）、TLS 信任确认、保活循环与环境管理。

use super::*;
impl RootView {
    /// 启动检查（B+C 分流）：钥匙串 Cookie 验证 → 自动登录 → 验证码等待。
    /// E10 环境单独走 E10 会话校验，避免误调 E9 登录接口返回 401 提示「登录已失效」。
    pub fn start_startup(&mut self, env: Environment, cx: &mut Context<Self>) {
        self.query.reset_all();
        self.active_env = Some(env.id.clone());
        self.mode = Mode::Login;
        self.login_form.reset_session_state();
        if env.system_kind == SystemKind::E10 {
            self.start_e10_startup(env, cx);
            return;
        }
        self.login_form.status = Some("正在验证会话…".into());
        self.login_form.pending_account = Some(env.login_id.clone());
        let secrets = Arc::clone(&self.secrets);
        let env_for_work = env.clone();
        let env_id = env.id.clone();
        let ai_cfg = self.config.captcha_ai.clone();
        let allow_captcha_auto = !self.captcha_auto_failed_envs.contains(&env_id);
        self.run_env_core(
            &env_id,
            cx,
            move |old_session| {
                // 旧会话作废：startup_check 按最新配置重建引擎与 jar。
                drop(old_session);
                let ai_key = if allow_captcha_auto && ai_cfg.enabled {
                    secrets
                        .get(AI_KEYRING_ENV_ID, SecretKind::AiApiKey)
                        .ok()
                        .flatten()
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let ai_opt = if allow_captcha_auto && ai_cfg.enabled && !ai_key.trim().is_empty() {
                    Some((&ai_cfg, ai_key.as_str()))
                } else {
                    None
                };
                let (session, outcome) =
                    session::startup_check_with_captcha_ai(&env_for_work, &secrets, ai_opt);
                // 密码预填只在内存流转（读自钥匙串，不回显不落盘）。
                let password = secrets
                    .get(&env_for_work.id, SecretKind::Password)
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let captcha_img = match &outcome {
                    StartupOutcome::NeedCaptcha { captcha, .. } => decode_captcha(captcha).ok(),
                    _ => None,
                };
                (session, (outcome, password, captcha_img))
            },
            move |view, (outcome, password, captcha_img), cx| {
                view.apply_startup(&env, outcome, password, captcha_img, cx);
            },
        );
    }

    /// 应用启动检查结果（§5.11 Boot/Checking/AutoLogin 分支）。
    pub(super) fn apply_startup(
        &mut self,
        env: &Environment,
        outcome: StartupOutcome,
        password: String,
        captcha_img: Option<Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        self.login_form.status = None;
        self.login_form.pending_account = Some(env.login_id.clone());
        self.login_form.pending_password = Some(password);
        // 恢复护栏展示（会话可能仍处于冷却期）。
        if let Some(session) = self.sessions.get(&env.id) {
            self.login_form.failures = session.engine.failures();
            if let Some(remaining) = session.engine.cooldown_remaining() {
                self.login_form.cooldown_secs = Some(ceil_secs(remaining));
                self.start_cooldown_ticker(env.id.clone(), cx);
            }
        }
        match outcome {
            StartupOutcome::SessionValid(_) | StartupOutcome::AutoLoginOk(_) => {
                // core 已把 account 写入会话并持久化 Cookie，同步到 MCP 连接注册表。
                self.captcha_auto_failed_envs.remove(&env.id);
                self.sync_mcp_env(&env.id);
                self.mode = Mode::Main;
            }
            StartupOutcome::AutoLoginCaptchaFailed { reason } => {
                // 严格只尝试过一次自动登录：登记熔断、发系统通知并留给用户手动登录。
                self.captcha_auto_failed_envs.insert(env.id.clone());
                self.login_form.error = Some(reason.clone().into());
                crate::tray::notify("OA 自动登录失败", &format!("「{}」{reason}", env.name));
            }
            StartupOutcome::NeedCaptcha {
                captcha,
                plaintext_warning,
            } => {
                self.login_form.has_captcha = true;
                self.login_form.captcha = captcha_img;
                self.login_form.prepared_for = Some(env.login_id.clone());
                self.login_form.plaintext_warning = plaintext_warning;
                self.login_form.clear_code = true;
                if self.login_form.captcha.is_none() {
                    self.login_form.error =
                        Some("验证码图片解码失败，请点击图片位置刷新重试。".into());
                } else {
                    self.trigger_captcha_ai_fill(env.id.clone(), captcha.bytes, captcha.mime, cx);
                }
            }
            StartupOutcome::NeedManualLogin { reason } => {
                self.login_form.notice = Some(reason.into());
            }
            StartupOutcome::Rejected(e) => {
                self.dialog = Some(DialogState::Reject {
                    message: e.to_string(),
                });
            }
            StartupOutcome::TlsPrompt => {
                self.start_tls_capture(env.id.clone(), RetryOp::Startup, cx);
            }
            StartupOutcome::Failed(e) => {
                self.apply_error(env.id.clone(), e, RetryOp::Startup, cx);
            }
        }
    }

    /// TLS 证书捕获（TOFU 探针，零应用数据外发）→ 弹信任/指纹变更对话框。
    pub(super) fn start_tls_capture(&mut self, env_id: String, retry: RetryOp, cx: &mut Context<Self>) {
        let Some(env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        let id_for_done = env_id.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |session| {
                let result = (|| -> e9_core::Result<(String, String)> {
                    let base = config::validate_base_url(&env.base_url)?;
                    let der = tls::capture_peer_cert(&base)?;
                    let fp = tls::sha256_fingerprint(&der);
                    let hex: String = fp.iter().map(|b| format!("{b:02x}")).collect();
                    let display = tls::format_fingerprint(&fp);
                    Ok((hex, display))
                })();
                (session, result)
            },
            move |view, result, cx| match result {
                Ok((hex, display)) => {
                    let old = view
                        .env_by_id(&id_for_done)
                        .and_then(|e| e.trusted_fingerprint.clone());
                    view.dialog = Some(match old {
                        Some(old_hex) if old_hex != hex => DialogState::FingerprintChanged {
                            env_id: id_for_done,
                            old_display: hex_display(&old_hex),
                            new_hex: hex,
                            new_display: display,
                            retry,
                        },
                        _ => DialogState::TlsTrust {
                            env_id: id_for_done,
                            hex,
                            display,
                            retry,
                        },
                    });
                    cx.notify();
                }
                Err(e) => {
                    view.login_form.error = Some(format!("无法获取服务器证书：{e}").into());
                    cx.notify();
                }
            },
        );
    }

    /// 用户确认信任证书：存指纹（小写无冒号 hex）→ 重建 Client → 重试原操作。
    pub fn on_trust_confirm(
        &mut self,
        env_id: String,
        hex: String,
        retry: RetryOp,
        cx: &mut Context<Self>,
    ) {
        self.dialog = None;
        let Some(mut env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        env.trusted_fingerprint = Some(hex);
        let mut cfg = self.config.clone();
        if let Some(target) = cfg.environments.iter_mut().find(|e| e.id == env_id) {
            target.trusted_fingerprint = env.trusted_fingerprint.clone();
        }
        // 引擎重建后明文确认状态归零，须重新确认。
        self.login_form.plaintext_acked = false;
        let cfg_for_done = cfg.clone();
        let env_for_done = env.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |session| {
                let save = config::save(&cfg);
                let (session, rebuild) = match session {
                    Some(mut session) => {
                        let result = session.rebuild_client(&env);
                        (Some(session), result)
                    }
                    None => (None, Ok(())),
                };
                (session, (save, rebuild))
            },
            move |view, (save, rebuild), cx| {
                view.config = cfg_for_done;
                if let Err(e) = save {
                    view.login_form.notice =
                        Some(format!("指纹已确认，但写入配置失败：{e}").into());
                }
                if let Err(e) = rebuild {
                    view.login_form.error = Some(e.to_string().into());
                    return;
                }
                match retry {
                    RetryOp::Startup => view.start_startup(env_for_done, cx),
                    RetryOp::Prepare => {
                        let account = view.login_form.account.read(cx).value().trim().to_string();
                        let account = if account.is_empty() {
                            env_for_done.login_id.clone()
                        } else {
                            account
                        };
                        view.start_prepare(env_for_done, account, cx);
                    }
                }
            },
        );
    }

    /// 取消信任：保持拒绝，回到登录表单提示。
    pub fn on_trust_cancel(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        self.login_form.notice =
            Some("已取消信任该服务器证书，未建立连接。可核实证书后重试。".into());
        cx.notify();
    }

    /// 登录准备：prepare（清 jar → 取配置 → 能力判定 → 验证码），后台解码图片。
    pub fn start_prepare(&mut self, env: Environment, account: String, cx: &mut Context<Self>) {
        self.login_form.status = Some("正在获取登录配置…".into());
        let env_for_work = env.clone();
        let account_for_work = account.clone();
        let env_id = env.id.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |session| {
                let mut session = match session {
                    Some(session) => session,
                    None => match build_session(&env_for_work) {
                        Ok(session) => session,
                        Err(e) => return (None, Err(e)),
                    },
                };
                let result = match session.engine.prepare(&account_for_work) {
                    Ok(prepared) => Ok((
                        prepared
                            .captcha
                            .as_ref()
                            .and_then(|c| decode_captcha(c).ok()),
                        prepared.captcha,
                        prepared.plaintext_warning,
                    )),
                    Err(e) => Err(e),
                };
                (Some(session), result)
            },
            move |view, result, cx| view.apply_prepare(env, account, result, cx),
        );
    }

    /// 应用 prepare 结果：展示验证码 / 无验证码直接提交 / 明文警告弹对话框。
    pub(super) fn apply_prepare(
        &mut self,
        env: Environment,
        account: String,
        result: e9_core::Result<(Option<Arc<RenderImage>>, Option<Captcha>, bool)>,
        cx: &mut Context<Self>,
    ) {
        self.login_form.status = None;
        match result {
            Ok((captcha_img, captcha_raw, plaintext_warning)) => {
                let has_captcha = captcha_raw.is_some();
                self.login_form.prepared_for = Some(account.clone());
                self.login_form.has_captcha = has_captcha;
                self.login_form.captcha = captcha_img;
                self.login_form.plaintext_warning = plaintext_warning;
                self.login_form.clear_code = true;
                if has_captcha && self.login_form.captcha.is_none() {
                    self.login_form.error =
                        Some("验证码图片解码失败，请点击图片位置刷新重试。".into());
                    return;
                }
                if let Some(cap) = captcha_raw {
                    self.trigger_captcha_ai_fill(env.id.clone(), cap.bytes, cap.mime, cx);
                } else if plaintext_warning && !self.login_form.plaintext_acked {
                    // HTTP 明文：必须用户确认后才提交。
                    self.dialog = Some(DialogState::Plaintext);
                } else {
                    let password = self.login_form.password.read(cx).value().to_string();
                    self.start_submit(env, account, password, String::new(), cx);
                }
                // 有验证码：AI 仅自动填充，等待用户核对后点「登录」提交。
            }
            Err(e) => {
                self.login_form.prepared_for = None;
                self.apply_error(env.id.clone(), e, RetryOp::Prepare, cx);
            }
        }
    }

    /// 「登录」按钮：无 pending → prepare；已有 pending → 提交（含明文确认分支）。
    pub fn on_login_clicked(&mut self, cx: &mut Context<Self>) {
        if self.dialog.is_some() {
            return;
        }
        let Some(env) = self.active_env_clone() else {
            self.login_form.error = Some("请先创建并选择一个环境。".into());
            cx.notify();
            return;
        };
        if env.system_kind == SystemKind::E10 {
            self.on_e10_login_clicked(env, cx);
            return;
        }
        if self.is_busy(&env.id) {
            self.login_form.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        let account = self.login_form.account.read(cx).value().trim().to_string();
        let password = self.login_form.password.read(cx).value().to_string();
        let code = self.login_form.code.read(cx).value().trim().to_string();
        self.login_form.error = None;
        self.login_form.notice = None;
        if account.is_empty() || password.is_empty() {
            self.login_form.error = Some(E9Error::EmptyFields.to_string().into());
            cx.notify();
            return;
        }
        if let Some(secs) = self.login_form.cooldown_secs {
            self.login_form.error = Some(
                E9Error::TooManyFailures {
                    cooldown_secs: secs,
                }
                .to_string()
                .into(),
            );
            cx.notify();
            return;
        }
        let prepared = self.login_form.prepared_for.as_deref() == Some(account.as_str())
            && self.sessions.contains_key(&env.id);
        if !prepared {
            self.start_prepare(env, account, cx);
            return;
        }
        if self.login_form.has_captcha && code.is_empty() {
            self.login_form.error = Some(E9Error::EmptyFields.to_string().into());
            cx.notify();
            return;
        }
        if self.login_form.plaintext_warning && !self.login_form.plaintext_acked {
            self.dialog = Some(DialogState::Plaintext);
            cx.notify();
            return;
        }
        self.start_submit(env, account, password, code, cx);
    }

    /// 提交登录：成功后钥匙串持久化（密码 + Cookie）并进入主骨架；
    /// 失败展示服务器文案并自动刷新验证码（setting 已消费，须重新 prepare）。
    pub fn start_submit(
        &mut self,
        env: Environment,
        account: String,
        password: String,
        code: String,
        cx: &mut Context<Self>,
    ) {
        self.login_form.status = Some("正在登录…".into());
        let secrets = Arc::clone(&self.secrets);
        let env_for_work = env.clone();
        let account_for_work = account.clone();
        let account_for_done = account.clone();
        let env_id = env.id.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |session| {
                let Some(mut session) = session else {
                    return (None, (Err(E9Error::NeedPrepare), 0, None));
                };
                let result = session.engine.submit(&account_for_work, &password, &code);
                if let Ok(account) = &result {
                    // 登录成功：Cookie + 密码只经钥匙串持久化（唯一落盘通道）。
                    let json = session.engine.client.jar.export_json();
                    let _ = secrets.set(&env_for_work.id, SecretKind::Cookies, &json);
                    let _ = secrets.set(&env_for_work.id, SecretKind::Password, &password);
                    session.account = Some(account.clone());
                }
                let failures = session.engine.failures();
                let cooldown = session.engine.cooldown_remaining().map(ceil_secs);
                (Some(session), (result, failures, cooldown))
            },
            move |view, (result, failures, cooldown), cx| {
                view.login_form.status = None;
                view.login_form.failures = failures;
                match result {
                    Ok(_) => {
                        view.query.reset_all();
                        view.login_form.error = None;
                        view.login_form.notice = None;
                        view.login_form.cooldown_secs = None;
                        view.login_form.prepared_for = None;
                        view.login_form.captcha = None;
                        view.login_form.has_captcha = false;
                        // 账号与配置不一致时回写 login_id（非敏感）。
                        if view
                            .env_by_id(&env.id)
                            .is_some_and(|e| e.login_id != account_for_done)
                        {
                            if let Some(target) =
                                view.config.environments.iter_mut().find(|e| e.id == env.id)
                            {
                                target.login_id = account_for_done.clone();
                            }
                            let cfg = view.config.clone();
                            view.persist_config(cfg, cx);
                        }
                        view.sync_mcp_env(&env.id);
                        view.mode = Mode::Main;
                    }
                    Err(e) => {
                        // setting 已消费（守卫类错误除外，但统一重新 prepare 最稳妥）。
                        view.login_form.prepared_for = None;
                        if let Some(secs) = cooldown {
                            view.login_form.cooldown_secs = Some(secs);
                            view.start_cooldown_ticker(env.id.clone(), cx);
                        }
                        match e {
                            E9Error::TooFrequent
                            | E9Error::EmptyFields
                            | E9Error::PlaintextNotAcked
                            | E9Error::UserChanged
                            | E9Error::NeedPrepare
                            | E9Error::TooManyFailures { .. } => {
                                view.login_form.error = Some(e.to_string().into());
                            }
                            other => {
                                // 401/TLS/拒绝类由 apply_error 发起后续操作或对话框，
                                // 不再叠加自动刷新（避免 busy 冲突覆盖错误文案）。
                                let refreshable = !matches!(
                                    other,
                                    E9Error::SessionExpired
                                        | E9Error::TlsUntrusted
                                        | E9Error::FingerprintChanged
                                        | E9Error::Reject(_)
                                        | E9Error::SsoRedirect
                                        | E9Error::LegacyOrInvalid
                                        | E9Error::ExtraAuthRequired
                                        | E9Error::ForcePasswordChange
                                );
                                view.apply_error(env.id.clone(), other, RetryOp::Prepare, cx);
                                // 密码/验证码错误等：自动刷新验证码（冷却期与对话框期间不刷新）。
                                let blocked = view.dialog.is_some() || cooldown.is_some();
                                if refreshable && !blocked {
                                    view.start_prepare(env.clone(), account_for_done.clone(), cx);
                                }
                            }
                        }
                    }
                }
            },
        );
    }

    /// 明文警告「仍要继续」：ack_plaintext（后台）后按当前输入提交。
    pub fn on_plaintext_confirm(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        let Some(env) = self.active_env_clone() else {
            return;
        };
        let account = self.login_form.account.read(cx).value().trim().to_string();
        let password = self.login_form.password.read(cx).value().to_string();
        let code = self.login_form.code.read(cx).value().trim().to_string();
        if self.login_form.has_captcha && code.is_empty() {
            self.login_form.error = Some(E9Error::EmptyFields.to_string().into());
            cx.notify();
            return;
        }
        self.login_form.plaintext_acked = true;
        let env_id = env.id.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |mut session| {
                if let Some(session) = &mut session {
                    session.engine.ack_plaintext();
                }
                (session, ())
            },
            move |view, _, cx| view.start_submit(env, account, password, code, cx),
        );
    }

    /// 明文警告「取消」：不提交。
    pub fn on_plaintext_cancel(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        self.login_form.notice = Some("已取消：未确认明文传输警告，登录未提交。".into());
        cx.notify();
    }

    /// 点击验证码图片刷新：重新 prepare（core 内部换 seriesnum_ 取新图）。
    pub fn on_refresh_captcha(&mut self, cx: &mut Context<Self>) {
        let Some(env) = self.active_env_clone() else {
            return;
        };
        if self.is_busy(&env.id) {
            return;
        }
        let account = self.login_form.account.read(cx).value().trim().to_string();
        let account = if account.is_empty() {
            env.login_id.clone()
        } else {
            account
        };
        if env.system_kind == SystemKind::E10 {
            self.start_e10_prepare(env, cx);
            return;
        }
        self.start_prepare(env, account, cx);
    }

    /// E10 启动检查：先验证钥匙串 Cookie 是否有效；无效则自动准备 E10 RSA 公钥与图形验证码。
    pub(super) fn start_e10_startup(&mut self, env: Environment, cx: &mut Context<Self>) {
        self.login_form.status = Some("正在验证 E10 会话…".into());
        self.login_form.pending_account = Some(env.login_id.clone());
        let secrets = Arc::clone(&self.secrets);
        let env_for_work = env.clone();
        let env_id = env.id.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |_| {
                let password = secrets
                    .get(&env_for_work.id, SecretKind::Password)
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let cookie_json = secrets
                    .get(&env_for_work.id, SecretKind::Cookies)
                    .ok()
                    .flatten();
                let jar = cookie_json
                    .as_deref()
                    .and_then(|s| SessionJar::import_json(s).ok())
                    .unwrap_or_default();
                let trust = env_for_work
                    .trusted_fingerprint
                    .as_deref()
                    .and_then(parse_fingerprint)
                    .map(TrustMode::Pinned)
                    .unwrap_or(TrustMode::Strict);
                let client = match OaClient::new(&env_for_work, jar, trust) {
                    Ok(c) => c,
                    Err(e) => return (None, (Err(e), password, None, None)),
                };
                if cookie_json.is_some() && e9_core::e10::verify_session(&client).is_ok() {
                    let acc = e9_core::Account {
                        userid: String::new(),
                        username: env_for_work.login_id.clone(),
                        deptname: "E10".to_string(),
                    };
                    let session = EnvSession {
                        env_id: env_for_work.id.clone(),
                        engine: LoginEngine::new(client),
                        account: Some(acc),
                        busy: false,
                    };
                    return (Some(session), (Ok(true), password, None, None));
                }
                let prep = e9_core::e10::prepare_login(&client);
                let captcha_img = prep
                    .as_ref()
                    .ok()
                    .and_then(|p| p.captcha_bytes.as_deref())
                    .and_then(|b| decode_png_bgra(b).ok());
                let session = EnvSession {
                    env_id: env_for_work.id.clone(),
                    engine: LoginEngine::new(client),
                    account: None,
                    busy: false,
                };
                match prep {
                    Ok(p) => (Some(session), (Ok(false), password, Some(p), captcha_img)),
                    Err(e) => (Some(session), (Err(e), password, None, None)),
                }
            },
            move |view, (result, password, prepared, captcha_img), cx| {
                view.login_form.status = None;
                view.login_form.pending_account = Some(env.login_id.clone());
                view.login_form.pending_password = Some(password);
                match result {
                    Ok(true) => {
                        view.sync_mcp_env(&env.id);
                        view.refresh_e10_tenants(env.id.clone(), cx);
                        view.mode = Mode::Main;
                    }
                    Ok(false) => {
                        if let Some(p) = prepared {
                            let cap_bytes = p.captcha_bytes.clone();
                            view.login_form.has_captcha = p.image_token.is_some();
                            view.login_form.captcha = captcha_img;
                            view.login_form.prepared_for = Some(env.login_id.clone());
                            view.login_form.clear_code = true;
                            view.e10_prepared.insert(env.id.clone(), p);
                            if let Some(bytes) = cap_bytes {
                                view.trigger_captcha_ai_fill(
                                    env.id.clone(),
                                    bytes,
                                    String::new(),
                                    cx,
                                );
                            }
                        }
                    }
                    Err(e) => {
                        view.login_form.error = Some(format!("E10 登录初始化失败：{e}").into());
                    }
                }
            },
        );
    }

    /// E10 刷新验证码 / 重新拉取公钥。
    pub(super) fn start_e10_prepare(&mut self, env: Environment, cx: &mut Context<Self>) {
        self.login_form.status = Some("正在获取 E10 验证码…".into());
        let env_for_work = env.clone();
        let env_id = env.id.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |session| {
                let session = match session {
                    Some(s) => s,
                    None => match build_session(&env_for_work) {
                        Ok(s) => s,
                        Err(e) => return (None, Err(e)),
                    },
                };
                let prep = e9_core::e10::prepare_login(&session.engine.client);
                let out = prep.map(|p| {
                    let img = p
                        .captcha_bytes
                        .as_deref()
                        .and_then(|b| decode_png_bgra(b).ok());
                    (p, img)
                });
                (Some(session), out)
            },
            move |view, result, cx| {
                view.login_form.status = None;
                match result {
                    Ok((p, img)) => {
                        let cap_bytes = p.captcha_bytes.clone();
                        view.login_form.has_captcha = p.image_token.is_some();
                        view.login_form.captcha = img;
                        view.login_form.clear_code = true;
                        view.e10_prepared.insert(env.id.clone(), p);
                        if let Some(bytes) = cap_bytes {
                            view.trigger_captcha_ai_fill(env.id.clone(), bytes, String::new(), cx);
                        }
                    }
                    Err(e) => {
                        view.login_form.error = Some(format!("刷新 E10 验证码失败：{e}").into());
                    }
                }
            },
        );
    }

    /// E10 点击「登录」提交：`pclogin` → `checkTicket` → 保存钥匙串。
    pub(super) fn on_e10_login_clicked(&mut self, env: Environment, cx: &mut Context<Self>) {
        let account = self.login_form.account.read(cx).value().trim().to_string();
        let password = self.login_form.password.read(cx).value().to_string();
        let code = self.login_form.code.read(cx).value().trim().to_string();
        self.login_form.error = None;
        self.login_form.notice = None;
        if account.is_empty() || password.is_empty() {
            self.login_form.error = Some(E9Error::EmptyFields.to_string().into());
            cx.notify();
            return;
        }
        let Some(prepared) = self.e10_prepared.get(&env.id).cloned() else {
            self.start_e10_prepare(env, cx);
            return;
        };
        if prepared.image_token.is_some() && code.is_empty() {
            self.login_form.error = Some("请输入验证码。".into());
            cx.notify();
            return;
        }
        self.login_form.status = Some("正在登录 E10…".into());
        let secrets = Arc::clone(&self.secrets);
        let env_for_work = env.clone();
        let env_id = env.id.clone();
        let account_for_done = account.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |session| {
                let Some(mut session) = session else {
                    return (None, Err(E9Error::NeedPrepare));
                };
                let res = e9_core::e10::submit_login(
                    &session.engine.client,
                    &prepared,
                    &account,
                    &password,
                    &code,
                );
                if let Ok(ref acc) = res {
                    let json = session.engine.client.jar.export_json();
                    let _ = secrets.set(&env_for_work.id, SecretKind::Cookies, &json);
                    let _ = secrets.set(&env_for_work.id, SecretKind::Password, &password);
                    session.account = Some(acc.clone());
                }
                (Some(session), res)
            },
            move |view, result, cx| {
                view.login_form.status = None;
                match result {
                    Ok(_) => {
                        view.login_form.error = None;
                        view.login_form.notice = None;
                        view.login_form.captcha = None;
                        view.login_form.has_captcha = false;
                        view.e10_prepared.remove(&env.id);
                        if view
                            .env_by_id(&env.id)
                            .is_some_and(|e| e.login_id != account_for_done)
                        {
                            if let Some(target) =
                                view.config.environments.iter_mut().find(|e| e.id == env.id)
                            {
                                target.login_id = account_for_done.clone();
                            }
                            let cfg = view.config.clone();
                            view.persist_config(cfg, cx);
                        }
                        view.sync_mcp_env(&env.id);
                        view.refresh_e10_tenants(env.id.clone(), cx);
                        view.mode = Mode::Main;
                    }
                    Err(e) => {
                        view.login_form.error = Some(e.to_string().into());
                        // 登录失败后刷新验证码（token 已消费）
                        view.start_e10_prepare(env.clone(), cx);
                    }
                }
            },
        );
    }

    /// 退出登录：checkLogout best-effort + 清两条钥匙串条目 → 回登录表单。
    pub fn on_logout(&mut self, cx: &mut Context<Self>) {
        let Some(env) = self.active_env_clone() else {
            return;
        };
        let secrets = Arc::clone(&self.secrets);
        let env_for_work = env.clone();
        let env_id = env.id.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |session| match session {
                Some(mut session) => {
                    let result = session::logout(&env_for_work, &secrets, &mut session);
                    (Some(session), result)
                }
                None => (None, Ok(())),
            },
            move |view, result, cx| match result {
                Ok(()) => {
                    view.cached_accounts.remove(&env.id);
                    view.mcp_registry.remove(&env.id);
                    view.query.reset_all();
                    view.mode = Mode::Login;
                    view.login_form.reset_session_state();
                    // 密码条目已删除（D4）：清空密码输入，仅保留账号预填。
                    view.login_form.pending_account = Some(env.login_id.clone());
                    view.login_form.pending_password = Some(String::new());
                    view.login_form.notice = Some("已退出登录。".into());
                    cx.notify();
                }
                Err(e) => {
                    view.login_form.error = Some(e.to_string().into());
                    cx.notify();
                }
            },
        );
    }

    /// 统一错误分流：401 → 回登录态；TLS → 捕获+对话框；拒绝类 → 提示对话框；其余 → 文案。
    pub(super) fn apply_error(&mut self, env_id: String, e: E9Error, retry: RetryOp, cx: &mut Context<Self>) {
        match e {
            E9Error::SessionExpired => {
                self.start_session_expired(env_id, cx);
            }
            E9Error::TlsUntrusted | E9Error::FingerprintChanged => {
                self.start_tls_capture(env_id, retry, cx);
            }
            E9Error::Reject(_)
            | E9Error::SsoRedirect
            | E9Error::LegacyOrInvalid
            | E9Error::ExtraAuthRequired
            | E9Error::ForcePasswordChange => {
                self.dialog = Some(DialogState::Reject {
                    message: e.to_string(),
                });
                cx.notify();
            }
            other => {
                self.login_form.error = Some(other.to_string().into());
                cx.notify();
            }
        }
    }

    /// 供界面展示的全局保活状态短文案（如「保活 2m」/「保活已关」）。
    pub fn keepalive_badge_label(&self) -> String {
        format_keepalive_badge(&self.config.keepalive)
    }

    /// 按当前全局配置启动（或重启）后台定时保活循环。
    pub(super) fn start_keepalive_loop(&mut self, cx: &mut Context<Self>) {
        self.keepalive_gen += 1;
        if !self.config.keepalive.enabled {
            return;
        }
        let gen = self.keepalive_gen;
        let interval_secs = self.config.keepalive.clamped_interval_secs();

        enum KeepaliveEvent {
            Healthy(String),
            ReloggedIn(String, String, e9_core::Account),
            Degraded(String, String),
            Expired(String, String, bool),
        }

        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_secs(interval_secs))
                .await;

            let snapshot = this
                .update(cx, |view, _| {
                    if view.keepalive_gen != gen || !view.config.keepalive.enabled {
                        return None;
                    }
                    let targets: Vec<(Environment, OaClient)> = view
                        .config
                        .environments
                        .iter()
                        .filter_map(|env| {
                            if view.busy_envs.contains(&env.id) {
                                return None;
                            }
                            let session = view.sessions.get(&env.id)?;
                            session.account.as_ref()?;
                            Some((env.clone(), session.engine.client.clone()))
                        })
                        .collect();
                    Some((
                        Arc::clone(&view.secrets),
                        Arc::clone(&view.relogin),
                        targets,
                    ))
                })
                .ok()
                .flatten();

            let Some((secrets, relogin, targets)) = snapshot else {
                break;
            };
            if targets.is_empty() {
                continue;
            }

            let events = cx
                .background_executor()
                .spawn(async move {
                    let mut out = Vec::new();
                    for (env, client) in targets {
                        match session::keepalive_client(&client, env.system_kind, &env.id, &secrets)
                        {
                            Ok(()) => {
                                tracing::debug!(env_id = %env.id, "会话保活成功");
                                out.push(KeepaliveEvent::Healthy(env.id));
                            }
                            Err(E9Error::SessionExpired) => {
                                // 会话已失效：若无验证码则尝试自动静默重登；有验证码则直接交由用户手动处理。
                                match relogin.try_relogin_once(&env, &client, &secrets) {
                                    SilentReloginOutcome::Ok(account) => {
                                        tracing::info!(
                                            env_id = %env.id,
                                            "保活检测到会话失效，已无验证码自动静默重登成功"
                                        );
                                        out.push(KeepaliveEvent::ReloggedIn(
                                            env.id, env.name, account,
                                        ));
                                    }
                                    SilentReloginOutcome::TransientError(te) => {
                                        tracing::debug!(
                                            env_id = %env.id,
                                            error = %te,
                                            "自动静默重登遇到临时连接异常，标记为连接异常等待下轮重试"
                                        );
                                        out.push(KeepaliveEvent::Degraded(
                                            env.id,
                                            short_conn_error(&te),
                                        ));
                                    }
                                    SilentReloginOutcome::NeedCaptcha => {
                                        out.push(KeepaliveEvent::Expired(env.id, env.name, true));
                                    }
                                    SilentReloginOutcome::NeedManualLogin(_) => {
                                        out.push(KeepaliveEvent::Expired(env.id, env.name, false));
                                    }
                                }
                            }
                            Err(e) if session::is_transient_error(&e) => {
                                // 服务器重启/超时/断网/5xx：标记为「连接异常」，不清理登录态。
                                tracing::debug!(
                                    env_id = %env.id,
                                    error = %e,
                                    "会话保活连接异常，标记为连接异常等待恢复"
                                );
                                out.push(KeepaliveEvent::Degraded(env.id, short_conn_error(&e)));
                            }
                            Err(e) => {
                                tracing::debug!(
                                    env_id = %env.id,
                                    error = %e,
                                    "会话保活请求失败（忽略）"
                                );
                            }
                        }
                    }
                    out
                })
                .await;

            if events.is_empty() {
                continue;
            }
            let updated = this
                .update(cx, |view, cx| {
                    if view.keepalive_gen != gen {
                        return;
                    }
                    for ev in events {
                        match ev {
                            KeepaliveEvent::Healthy(env_id) => {
                                view.mcp_registry.clear_degraded(&env_id);
                            }
                            KeepaliveEvent::ReloggedIn(env_id, env_name, account) => {
                                if let Some(session) = view.sessions.get_mut(&env_id) {
                                    session.account = Some(account);
                                }
                                view.sync_mcp_env(&env_id);
                                tracing::info!(env_id = %env_id, env_name = %env_name, "环境已自动恢复连接");
                            }
                            KeepaliveEvent::Degraded(env_id, reason) => {
                                if view.is_env_connected(&env_id) {
                                    view.mcp_registry.mark_degraded(&env_id, reason);
                                }
                            }
                            KeepaliveEvent::Expired(env_id, env_name, need_captcha) => {
                                view.handle_keepalive_expired(env_id, env_name, need_captcha, cx);
                            }
                        }
                    }
                    cx.notify();
                })
                .is_ok();
            if !updated {
                break;
            }
        })
        .detach();
    }

    /// 保活检测到某个环境已退出登录且无法自动重登：发送 Windows 系统通知并清理该环境会话。
    pub(super) fn handle_keepalive_expired(
        &mut self,
        env_id: String,
        env_name: String,
        need_captcha: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.is_env_connected(&env_id) {
            return;
        }
        tracing::warn!(env_id = %env_id, need_captcha, "保活检测到会话已退出登录");
        let notify_body = if need_captcha {
            format!("环境「{env_name}」登录状态已失效且需要验证码，请手动重新登录。")
        } else {
            format!("环境「{env_name}」登录状态已失效，请重新登录。")
        };
        crate::tray::notify("OA 会话已退出登录", &notify_body);

        let is_active = self.active_env.as_deref() == Some(env_id.as_str());
        if is_active && self.mode == Mode::Main {
            self.start_session_expired(env_id, cx);
            return;
        }

        self.cached_accounts.remove(&env_id);
        self.mcp_registry.remove(&env_id);
        if let Some(session) = self.sessions.get_mut(&env_id) {
            session.account = None;
            session.engine.client.jar.clear();
        }
        let secrets = Arc::clone(&self.secrets);
        let id_for_del = env_id.clone();
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = secrets.delete(&id_for_del, SecretKind::Cookies) {
                    tracing::warn!(error = %e, "清理失效会话 Cookie 失败");
                }
            })
            .detach();
        if is_active {
            self.login_form.error = Some(notify_body.into());
        }
        cx.notify();
    }

    /// 打开全局会话保活设置弹窗。
    pub fn open_keepalive_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cfg = &self.config.keepalive;
        let minutes_text = format_keepalive_minutes_input(cfg.clamped_interval_secs());
        let minutes = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如：2")
                .default_value(minutes_text)
        });
        self.keepalive_editor = Some(KeepaliveEditorState {
            enabled: cfg.enabled,
            minutes,
            error: None,
        });
        cx.notify();
    }

    /// 切换全局保活开关。
    pub fn on_keepalive_toggle(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if let Some(editor) = self.keepalive_editor.as_mut() {
            editor.enabled = enabled;
            editor.error = None;
            cx.notify();
        }
    }

    /// 点击保活间隔快捷按钮（填入对应分钟数）。
    pub fn on_keepalive_preset(
        &mut self,
        minutes: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = self.keepalive_editor.as_mut() {
            editor.enabled = true;
            editor.error = None;
            let val = minutes.to_string();
            editor
                .minutes
                .update(cx, |state, cx| state.set_value(val, window, cx));
            cx.notify();
        }
    }

    /// 取消全局保活设置。
    pub fn on_keepalive_cancel(&mut self, cx: &mut Context<Self>) {
        self.keepalive_editor = None;
        cx.notify();
    }

    /// 校验并保存全局保活设置，立即重启保活定时器。
    pub fn on_keepalive_save(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.keepalive_editor.as_ref() else {
            return;
        };
        let enabled = editor.enabled;
        let raw_minutes = editor.minutes.read(cx).value().to_string();
        let interval_secs = match parse_keepalive_minutes(&raw_minutes) {
            Ok(secs) => secs,
            Err(msg) => {
                if let Some(editor) = self.keepalive_editor.as_mut() {
                    editor.error = Some(msg.into());
                }
                cx.notify();
                return;
            }
        };

        self.config.keepalive = KeepaliveConfig {
            enabled,
            interval_secs,
        };
        self.keepalive_editor = None;
        self.start_keepalive_loop(cx);

        let cfg = self.config.clone();
        self.run_env_core(
            "__config__",
            cx,
            move |_| (None, config::save(&cfg)),
            |view, result, cx| {
                if let Err(e) = result {
                    view.login_form.notice = Some(format!("保活配置保存失败：{e}").into());
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    /// 任意 401：清账号/jar/Cookie 条目（保留密码预填），回登录表单，不自动重登。
    pub(super) fn start_session_expired(&mut self, env_id: String, cx: &mut Context<Self>) {
        self.cached_accounts.remove(&env_id);
        self.mcp_registry.remove(&env_id);
        let secrets = Arc::clone(&self.secrets);
        self.run_env_core(
            &env_id,
            cx,
            move |session| {
                let session = session.map(|mut session| {
                    session::on_session_expired(&secrets, &mut session);
                    session
                });
                (session, ())
            },
            |view, _, cx| {
                view.query.reset_all();
                view.mode = Mode::Login;
                view.login_form.reset_session_state();
                view.login_form.error = Some(E9Error::SessionExpired.to_string().into());
                cx.notify();
            },
        );
    }

    /// 冷却倒计时：每秒后台 timer → 前台刷新剩余秒数；到期/换环境/环境删除即停。
    pub(super) fn start_cooldown_ticker(&mut self, env_id: String, cx: &mut Context<Self>) {
        self.cooldown_gen += 1;
        let gen = self.cooldown_gen;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let keep_going = this
                .update(cx, |view, cx| {
                    if view.cooldown_gen != gen
                        || view.active_env.as_deref() != Some(env_id.as_str())
                    {
                        return false;
                    }
                    // 在途操作期间会话被取出：跳过本 tick，不视为冷却结束。
                    if view.is_busy(&env_id) {
                        return true;
                    }
                    let Some(session) = view.sessions.get(&env_id) else {
                        return false;
                    };
                    match session.engine.cooldown_remaining() {
                        Some(remaining) => {
                            view.login_form.cooldown_secs = Some(ceil_secs(remaining));
                            cx.notify();
                            true
                        }
                        None => {
                            view.login_form.cooldown_secs = None;
                            view.login_form.failures = 0;
                            view.login_form.notice = Some("冷却已结束，可以重新登录。".into());
                            cx.notify();
                            false
                        }
                    }
                })
                .unwrap_or(false);
            if !keep_going {
                break;
            }
        })
        .detach();
    }

    /// 在多环境登录页选中某个环境卡片（不自动退出其他已登录环境）。
    pub fn on_select_login_env(&mut self, env_id: String, cx: &mut Context<Self>) {
        if self.active_env.as_deref() == Some(env_id.as_str()) {
            return;
        }
        if self.offline_snapshots.contains_key(&env_id) {
            self.active_env = Some(env_id);
            self.login_form.reset_session_state();
            cx.notify();
            return;
        }
        let Some(env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        self.active_env = Some(env_id.clone());
        self.config.last_active = Some(env_id.clone());
        let cfg = self.config.clone();
        self.persist_config(cfg, cx);
        self.login_form.reset_session_state();
        self.login_form.pending_account = Some(env.login_id.clone());
        self.login_form.pending_password = Some(String::new());
        if !self.is_env_connected(&env_id) && !self.is_busy(&env_id) {
            self.start_startup(env, cx);
        } else {
            cx.notify();
        }
    }

    /// 切换环境：已有登录会话直接展示；否则对该环境跑启动检查。
    pub fn on_env_switch(&mut self, env_id: String, cx: &mut Context<Self>) {
        self.query.reset_all();
        if self.is_busy(&env_id) {
            self.login_form.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        let Some(env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        self.active_env = Some(env_id.clone());
        self.config.last_active = Some(env_id.clone());
        let cfg = self.config.clone();
        self.persist_config(cfg, cx);
        self.login_form.reset_session_state();
        self.login_form.pending_account = Some(env.login_id.clone());
        self.login_form.pending_password = Some(String::new());
        if self
            .sessions
            .get(&env_id)
            .is_some_and(|session| session.account.is_some())
        {
            self.mode = Mode::Main;
            cx.notify();
            return;
        }
        self.start_startup(env, cx);
    }

    /// 打开新增环境弹窗并预选归属客户。
    pub fn open_env_editor_for_customer(
        &mut self,
        customer_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_env_editor_inner(None, Some(customer_id), window, cx);
    }

    /// 打开环境编辑器（None = 新增；Some = 编辑）。
    pub fn open_env_editor(
        &mut self,
        editing: Option<Environment>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let preset_customer = editing.as_ref().and_then(|e| e.customer_id.clone());
        self.open_env_editor_inner(editing, preset_customer, window, cx);
    }

    pub(super) fn open_env_editor_inner(
        &mut self,
        editing: Option<Environment>,
        customer_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (editing_id, system_kind, name, base_url, login_id) = match &editing {
            Some(env) => (
                Some(env.id.clone()),
                env.system_kind,
                env.name.clone(),
                env.base_url.clone(),
                env.login_id.clone(),
            ),
            None => (
                None,
                SystemKind::E9,
                String::new(),
                String::new(),
                String::new(),
            ),
        };
        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("环境名称（如：生产 OA）")
                .default_value(name)
        });
        let url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://oa.example.com:8080")
                .default_value(base_url)
        });
        let login_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("登录账号")
                .default_value(login_id)
        });
        self.env_editor = Some(EnvEditorState {
            editing_id,
            system_kind,
            customer_id,
            name: name_input,
            base_url: url_input,
            login_id: login_input,
            error: None,
        });
        cx.notify();
    }

    /// 切换环境编辑器中的系统版本（E9 / E10）。
    pub fn on_env_editor_set_kind(&mut self, kind: SystemKind, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.env_editor {
            editor.system_kind = kind;
            cx.notify();
        }
    }

    /// 切换环境编辑器中的归属客户卡片。
    pub fn on_env_editor_set_customer(
        &mut self,
        customer_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = &mut self.env_editor {
            editor.customer_id = customer_id;
            cx.notify();
        }
    }

    /// 保存环境（新增/编辑）：validate_base_url 校验 → 后台原子写 config。
    pub fn on_env_editor_save(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.env_editor else {
            return;
        };
        let name = editor.name.read(cx).value().trim().to_string();
        let base_raw = editor.base_url.read(cx).value().trim().to_string();
        let login_id = editor.login_id.read(cx).value().trim().to_string();
        let system_kind = editor.system_kind;
        let customer_id = editor.customer_id.clone();
        let editing_id = editor.editing_id.clone();
        if name.is_empty() {
            if let Some(editor) = &mut self.env_editor {
                editor.error = Some("请填写环境名称。".into());
            }
            cx.notify();
            return;
        }
        if let Err(e) = config::validate_base_url(&base_raw) {
            if let Some(editor) = &mut self.env_editor {
                editor.error = Some(e.to_string().into());
            }
            cx.notify();
            return;
        }
        let base_url = base_raw.trim_end_matches('/').to_string();
        let (env, is_new, base_changed) = match &editing_id {
            Some(id) => {
                let Some(mut env) = self.env_by_id(id).cloned() else {
                    return;
                };
                let base_changed = env.base_url != base_url;
                env.name = name;
                env.system_kind = system_kind;
                env.base_url = base_url;
                env.login_id = login_id;
                env.customer_id = customer_id;
                if base_changed {
                    // 地址变更：旧指纹不再适用（安全默认回到严格校验）。
                    env.trusted_fingerprint = None;
                }
                (env, false, base_changed)
            }
            None => (
                Environment {
                    id: uuid::Uuid::new_v4().to_string(),
                    name,
                    system_kind,
                    base_url,
                    login_id,
                    trusted_fingerprint: None,
                    customer_id,
                },
                true,
                true,
            ),
        };
        let mut cfg = self.config.clone();
        if is_new {
            cfg.environments.push(env.clone());
        } else if let Some(target) = cfg.environments.iter_mut().find(|e| e.id == env.id) {
            *target = env.clone();
        }
        let cfg_for_done = cfg.clone();
        let env_for_done = env.clone();
        let env_id = env.id.clone();
        // 配置管理流：on_done 须始终应用 config 并关闭编辑器（豁免陈旧性守卫）。
        self.run_env_core_always(
            &env_id,
            cx,
            move |session| {
                let result = config::save(&cfg);
                // 新建或地址变更：丢弃旧会话（客户端指向旧配置）。
                let keep = if base_changed { None } else { session };
                (keep, result)
            },
            move |view, result, cx| match result {
                Ok(()) => {
                    view.config = cfg_for_done;
                    view.mcp_registry
                        .set_environments(view.config.environments.clone());
                    view.env_editor = None;
                    let becomes_active = view.active_env.is_none() && is_new;
                    if becomes_active {
                        view.active_env = Some(env_for_done.id.clone());
                        view.config.last_active = Some(env_for_done.id.clone());
                        let cfg = view.config.clone();
                        view.persist_config(cfg, cx);
                    }
                    let is_active = view.active_env.as_deref() == Some(env_for_done.id.as_str());
                    if base_changed || is_new {
                        view.sessions.remove(&env_for_done.id);
                        view.cached_accounts.remove(&env_for_done.id);
                        view.mcp_registry.remove(&env_for_done.id);
                        if is_active {
                            view.start_startup(env_for_done, cx);
                        }
                    } else {
                        view.sync_mcp_env(&env_for_done.id);
                        if is_active {
                            view.login_form.pending_account = Some(env_for_done.login_id.clone());
                        }
                    }
                    cx.notify();
                }
                Err(e) => {
                    if let Some(editor) = &mut view.env_editor {
                        editor.error = Some(e.to_string().into());
                    }
                    cx.notify();
                }
            },
        );
    }

    /// 取消环境编辑。
    pub fn on_env_editor_cancel(&mut self, cx: &mut Context<Self>) {
        self.env_editor = None;
        cx.notify();
    }

    /// 请求删除环境：弹确认对话框（明示清凭证）。
    pub fn on_delete_request(&mut self, env_id: String, cx: &mut Context<Self>) {
        let Some(env) = self.env_by_id(&env_id) else {
            return;
        };
        self.dialog = Some(DialogState::DeleteEnv {
            env_id,
            name: env.name.clone(),
        });
        cx.notify();
    }

    /// 确认删除：config 移除 + 两条钥匙串条目删除 + 会话移除。
    pub fn on_delete_confirm(&mut self, env_id: String, cx: &mut Context<Self>) {
        self.dialog = None;
        let mut cfg = self.config.clone();
        cfg.environments.retain(|e| e.id != env_id);
        if cfg.last_active.as_deref() == Some(env_id.as_str()) {
            cfg.last_active = cfg.environments.first().map(|e| e.id.clone());
        }
        let cfg_for_done = cfg.clone();
        let secrets = Arc::clone(&self.secrets);
        let id_for_work = env_id.clone();
        let id_for_call = env_id.clone();
        // 配置管理流：on_done 须始终应用 config 移除（豁免陈旧性守卫）。
        self.run_env_core_always(
            &id_for_call,
            cx,
            move |_session| {
                // 会话直接丢弃（closure 不返回即从 map 移除）。
                let saved = config::save(&cfg);
                let deleted_password = secrets.delete(&id_for_work, SecretKind::Password);
                let deleted_cookies = secrets.delete(&id_for_work, SecretKind::Cookies);
                (None, saved.and(deleted_password).and(deleted_cookies))
            },
            move |view, result, cx| {
                view.config = cfg_for_done;
                view.mcp_registry
                    .set_environments(view.config.environments.clone());
                view.sessions.remove(&env_id);
                view.cached_accounts.remove(&env_id);
                view.mcp_registry.remove(&env_id);
                if let Err(e) = result {
                    view.login_form.notice =
                        Some(format!("环境已删除，但清理时出现问题：{e}").into());
                }
                if view.active_env.as_deref() == Some(env_id.as_str()) {
                    view.query.reset_all();
                    view.active_env = view.config.last_active.clone();
                    view.login_form.reset_session_state();
                    if let Some(env) = view.active_env_clone() {
                        view.start_startup(env, cx);
                    } else {
                        view.mode = Mode::Login;
                        view.login_form.pending_account = Some(String::new());
                        view.login_form.pending_password = Some(String::new());
                    }
                }
                cx.notify();
            },
        );
    }

    /// 关闭一般对话框（拒绝提示「知道了」/删除取消等）。
    pub fn on_dialog_close(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        cx.notify();
    }

    /// 复制服务器地址到剪贴板（拒绝提示里引导用户去 OA 原页面）。
    pub fn on_copy_address(&mut self, address: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(address));
        self.login_form.notice = Some("服务器地址已复制到剪贴板。".into());
        cx.notify();
    }

    // ───────────────────────── 查询工作台（tech-design §5.8） ─────────────────────────

    /// 复制源码查看器中的完整代码到剪贴板。
    pub fn on_copy_code_preview(&mut self, code: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(code));
        self.query.status_text = Some("完整源码已复制到剪贴板 ✓".into());
        cx.notify();
    }

}
