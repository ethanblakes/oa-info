//! PT-01 风险门禁 spike：验证 GPUI x reqwest::blocking 互操作、验证码渲染、
//! keyring 往返、rustls/aws-lc-rs TLS 栈。只读探测样本服务器，不使用真实凭证。
//!
//! 人工验证项（需用户操作）：
//! 1. 在「账号」输入框用微软拼音输入中文，观察候选窗定位与组合串行为。
//! 2. 点击各按钮观察结果日志；验证码图片应可见且刷新换图。

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    div, img, px, size, App, Bounds, Context, Entity, RenderImage, SharedString, TitlebarOptions,
    Window, WindowBounds, WindowOptions,
};
use sha2::{Digest as _, Sha256};

/// 样本服务器（公开只读探测地址，见 analysis/har-findings.md）。
const BASE: &str = "https://oai.zmc.link";

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// 指纹固定 verifier：有 pin 比对叶子 SHA-256；无 pin 委托 OS 信任库严格校验。
#[derive(Debug)]
struct PinnedVerifier {
    inner: Arc<dyn rustls::client::danger::ServerCertVerifier>,
    pinned: Option<[u8; 32]>,
}

impl rustls::client::danger::ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        intermediates: &[rustls::pki_types::CertificateDer<'_>],
        server_name: &rustls::pki_types::ServerName<'_>,
        ocsp_response: &[u8],
        now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        if let Some(pin) = self.pinned {
            let fp: [u8; 32] = Sha256::digest(end_entity.as_ref()).into();
            if fp == pin {
                return Ok(rustls::client::danger::ServerCertVerified::assertion());
            }
            return Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ));
        }
        self.inner
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.inner.supported_verify_schemes()
    }

    fn root_hint_subjects(&self) -> Option<&[rustls::DistinguishedName]> {
        self.inner.root_hint_subjects()
    }
}

/// TOFU 捕获 verifier：记录叶子 DER 后一律拒绝，握手在证书阶段中止，零应用数据外发。
#[derive(Debug)]
struct CapturingVerifier {
    captured: Arc<Mutex<Option<Vec<u8>>>>,
    schemes: Vec<rustls::SignatureScheme>,
}

impl rustls::client::danger::ServerCertVerifier for CapturingVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        *self.captured.lock().unwrap() = Some(end_entity.as_ref().to_vec());
        Err(rustls::Error::InvalidCertificate(
            rustls::CertificateError::ApplicationVerificationFailure,
        ))
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        unreachable!("capturing verifier always aborts at verify_server_cert")
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        unreachable!("capturing verifier always aborts at verify_server_cert")
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.schemes.clone()
    }
}

fn aws_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// 严格 TLS（OS 信任库）+ Cookie jar 的 blocking Client。
fn build_strict_client() -> Result<reqwest::blocking::Client, String> {
    let provider = aws_provider();
    let inner = rustls_platform_verifier::Verifier::new(provider.clone())
        .map_err(|e| format!("platform verifier 初始化失败: {e}"))?;
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("rustls 协议版本失败: {e}"))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedVerifier {
            inner: Arc::new(inner),
            pinned: None,
        }))
        .with_no_client_auth();
    reqwest::blocking::Client::builder()
        .use_preconfigured_tls(config)
        .cookie_store(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("client 构建失败: {e}"))
}

struct SpikeView {
    account: Entity<InputState>,
    password: Entity<InputState>,
    client: reqwest::blocking::Client,
    captcha: Option<Arc<RenderImage>>,
    validate_code_key: String,
    logs: Vec<SharedString>,
    busy: bool,
    /// 自动验证模式（E9_SPIKE_AUTO=1）：启动后依次执行 probe→captcha→keyring→tofu。
    auto: bool,
    auto_step: u8,
}

impl SpikeView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let account =
            cx.new(|cx| InputState::new(window, cx).placeholder("账号（在此输入中文测试 IME）"));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("密码（掩码测试）")
        });
        let client = build_strict_client().expect("strict client");
        let auto = std::env::var("E9_SPIKE_AUTO").is_ok();
        let mut view = Self {
            account,
            password,
            client,
            captcha: None,
            validate_code_key: String::new(),
            logs: vec!["spike 就绪。请先点「探测登录接口」建立会话，再取验证码。".into()],
            busy: false,
            auto,
            auto_step: 0,
        };
        if view.auto {
            view.log("自动验证模式：probe→captcha→keyring→tofu".into(), cx);
            view.on_probe(cx);
        }
        view
    }

    fn log(&mut self, line: String, cx: &mut Context<Self>) {
        println!("[spike] {line}");
        self.logs.push(line.into());
        if self.logs.len() > 10 {
            self.logs.remove(0);
        }
        cx.notify();
    }

    /// 自动模式推进：每步完成后触发下一步；全部完成后保留窗口供截图取证。
    fn auto_advance(&mut self, cx: &mut Context<Self>) {
        if !self.auto {
            return;
        }
        self.auto_step += 1;
        match self.auto_step {
            1 => self.on_captcha(cx),
            2 => self.on_keyring(cx),
            3 => self.on_tofu(cx),
            4 => self.on_captcha(cx), // 第二次取验证码：验证刷新换图
            _ => {
                let ok = self.captcha.is_some();
                println!("[spike] AUTO DONE captcha_rendered={ok}");
                self.log(
                    format!("自动验证完成 captcha_rendered={ok}（两次取图 id 见上，应不同）"),
                    cx,
                );
            }
        }
    }

    /// D1 统一桥接：同步阻塞工作放 background_executor，结果回前台更新。
    fn run_core<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
        on_done: impl FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
    ) {
        if self.busy {
            self.log("正在处理上一次操作，请稍候。".into(), cx);
            return;
        }
        self.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { work() }).await;
            let _ = this.update(cx, |view, cx| {
                view.busy = false;
                on_done(view, result, cx);
                cx.notify();
                view.auto_advance(cx);
            });
        })
        .detach();
    }

    fn on_probe(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        self.run_core(
            cx,
            move || {
                let resp = client
                    .post(format!("{BASE}/api/hrm/login/getLoginForm"))
                    .header("X-Requested-With", "XMLHttpRequest")
                    .header("Referer", format!("{BASE}/wui/index.html"))
                    .header("Origin", BASE)
                    .form(&[("loginid", "spike_probe"), ("langid", "7")])
                    .send()
                    .map_err(|e| format!("请求失败: {e}"))?;
                let status = resp.status().as_u16();
                let json: serde_json::Value = resp
                    .json()
                    .map_err(|e| format!("HTTP {status}，JSON 解析失败: {e}"))?;
                let setting = json
                    .get("loginSetting")
                    .ok_or_else(|| format!("HTTP {status}，无 loginSetting"))?;
                let key = setting
                    .get("validateCodeKey")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let has = setting
                    .get("hasValidateCode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("?");
                let rsa = setting
                    .get("openRSA")
                    .and_then(|v| v.as_str())
                    .unwrap_or("?");
                Ok((
                    format!("getLoginForm HTTP {status}：hasValidateCode={has} openRSA={rsa}"),
                    key,
                ))
            },
            |view, result, cx| match result {
                Ok((line, key)) => {
                    view.validate_code_key = key;
                    view.log(
                        format!("{line}（blocking 请求已在后台线程完成并回前台）"),
                        cx,
                    );
                }
                Err(e) => view.log(format!("探测失败: {e}"), cx),
            },
        );
    }

    fn on_captcha(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let key = self.validate_code_key.clone();
        self.run_core(
            cx,
            move || {
                let mut url = format!(
                    "{BASE}/weaver/weaver.file.MakeValidateCode?seriesnum_={}",
                    now_millis()
                );
                if !key.is_empty() {
                    url.push_str(&format!("&validateCodeKey={key}"));
                }
                let resp = client
                    .get(&url)
                    .header("X-Requested-With", "XMLHttpRequest")
                    .header("Referer", format!("{BASE}/wui/index.html"))
                    .send()
                    .map_err(|e| format!("验证码请求失败: {e}"))?;
                let status = resp.status().as_u16();
                let mime = resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .to_string();
                let bytes = resp.bytes().map_err(|e| format!("读 body 失败: {e}"))?;
                if !mime.starts_with("image/") {
                    return Err(format!("HTTP {status}，非图片 content-type: {mime}"));
                }
                let img =
                    image::load_from_memory(&bytes).map_err(|e| format!("图片解码失败: {e}"))?;
                let (w, h) = (img.width(), img.height());
                let mut buf = img.to_rgba8();
                for pixel in buf.chunks_exact_mut(4) {
                    pixel.swap(0, 2); // RGBA -> BGRA（gpui RenderImage 要求）
                }
                let render = Arc::new(RenderImage::new(vec![image::Frame::new(buf)]));
                Ok((
                    render,
                    format!("验证码 HTTP {status} {mime} {w}x{h} {} 字节", bytes.len()),
                ))
            },
            |view, result, cx| match result {
                Ok((render, line)) => {
                    let id = render.id.0;
                    view.captcha = Some(render);
                    view.log(format!("{line}（RenderImage id={id}）"), cx);
                }
                Err(e) => view.log(e, cx),
            },
        );
    }

    fn on_keyring(&mut self, cx: &mut Context<Self>) {
        self.run_core(
            cx,
            || {
                let entry = keyring::Entry::new("e9-info", "__probe__")
                    .map_err(|e| format!("Entry::new 失败: {e}"))?;
                let probe = format!("probe-{}", now_millis());
                entry
                    .set_password(&probe)
                    .map_err(|e| format!("set 失败: {e}"))?;
                let got = entry.get_password().map_err(|e| format!("get 失败: {e}"))?;
                if got != probe {
                    return Err("读回值不一致".into());
                }
                entry
                    .delete_credential()
                    .map_err(|e| format!("delete 失败: {e}"))?;
                Ok("keyring 写/读/删往返成功（Windows 凭据管理器）".to_string())
            },
            |view, result, cx| match result {
                Ok(line) => view.log(line, cx),
                Err(e) => view.log(format!("keyring 失败: {e}"), cx),
            },
        );
    }

    fn on_tofu(&mut self, cx: &mut Context<Self>) {
        self.run_core(
            cx,
            || {
                let captured: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
                let provider = aws_provider();
                let config = rustls::ClientConfig::builder_with_provider(provider.clone())
                    .with_safe_default_protocol_versions()
                    .map_err(|e| format!("协议版本失败: {e}"))?
                    .dangerous()
                    .with_custom_certificate_verifier(Arc::new(CapturingVerifier {
                        captured: captured.clone(),
                        schemes: provider
                            .signature_verification_algorithms
                            .supported_schemes(),
                    }))
                    .with_no_client_auth();
                let client = reqwest::blocking::Client::builder()
                    .use_preconfigured_tls(config)
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(15))
                    .build()
                    .map_err(|e| format!("capture client 构建失败: {e}"))?;
                let result = client.get(BASE).send();
                let der = captured
                    .lock()
                    .unwrap()
                    .take()
                    .ok_or_else(|| format!("未捕获证书（请求结果: {result:?}）"))?;
                let fp: [u8; 32] = Sha256::digest(&der).into();
                let hex: Vec<String> = fp.iter().map(|b| format!("{b:02X}")).collect();
                Ok(format!(
                    "TOFU 捕获成功（握手已中止，零应用数据外发）指纹 {}:{}",
                    hex[..4].join(":"),
                    hex[4..].join(":")
                ))
            },
            |view, result, cx| match result {
                Ok(line) => view.log(line, cx),
                Err(e) => view.log(format!("TOFU 失败: {e}"), cx),
            },
        );
    }

    fn on_read_inputs(&mut self, cx: &mut Context<Self>) {
        let account = self.account.read(cx).value();
        let password_len = self.password.read(cx).value().len();
        // 账号可能含中文（IME 验证）；密码只报告长度，不回显。
        self.log(
            format!("账号输入读回：「{account}」，密码长度 {password_len}"),
            cx,
        );
    }
}

impl Render for SpikeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.busy;
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(16.))
            .size_full()
            .child(
                div()
                    .text_lg()
                    .child("E9 spike：GPUI x reqwest::blocking 风险验证"),
            )
            .child(div().text_sm().child(
                "人工验证：在账号框用微软拼音输入中文，观察候选窗定位/组合串；然后点「读回输入」。",
            ))
            .child(Input::new(&self.account))
            .child(Input::new(&self.password))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .child(
                        Button::new("probe")
                            .primary()
                            .label("探测登录接口")
                            .loading(busy)
                            .on_click(cx.listener(|view, _, _, cx| view.on_probe(cx))),
                    )
                    .child(
                        Button::new("captcha")
                            .label("获取/刷新验证码")
                            .on_click(cx.listener(|view, _, _, cx| view.on_captcha(cx))),
                    )
                    .child(
                        Button::new("keyring")
                            .label("keyring 往返")
                            .on_click(cx.listener(|view, _, _, cx| view.on_keyring(cx))),
                    )
                    .child(
                        Button::new("tofu")
                            .label("TOFU 捕获探针")
                            .on_click(cx.listener(|view, _, _, cx| view.on_tofu(cx))),
                    )
                    .child(
                        Button::new("read")
                            .label("读回输入")
                            .on_click(cx.listener(|view, _, _, cx| view.on_read_inputs(cx))),
                    ),
            )
            .children(self.captcha.clone().map(|render| {
                div()
                    .child(img(render))
                    .child(div().text_xs().child("验证码图片（再点按钮应换图）"))
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(self.logs.iter().map(|l| div().text_sm().child(l.clone()))),
            )
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx: &mut App| {
            gpui_kit::init(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(980.), px(720.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("E9 spike".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(760.), px(560.))),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| SpikeView::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}
