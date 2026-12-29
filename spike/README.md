# PT-01 spike：GPUI x reqwest::blocking 风险验证（e9-login-v1）

独立 crate（空 `[workspace]` 脱离主工程），验证 tech-design D1/D2 的两大未验证风险。
**结论：全部技术验证通过（Windows 实测），中文 IME 输入为人工验证项（见下）。**

## 运行方式

```bash
cd spike
# Windows 本机无 NASM 时用预编译 NASM（aws-lc-sys 需要）：
AWS_LC_SYS_PREBUILT_NASM=1 cargo run            # 交互模式（人工 IME 验证用）
E9_SPIKE_AUTO=1 AWS_LC_SYS_PREBUILT_NASM=1 cargo run   # 自动验证（probe→captcha→keyring→tofu→刷新验证码）
AWS_LC_SYS_PREBUILT_NASM=1 cargo build --release       # stripped 体积实测
```

自动模式只读探测 `https://oai.zmc.link`（getLoginForm 用占位账号 `spike_probe`，
**不提交任何真实凭证/密码**，防账号锁定）；结果打印 stdout 并显示在窗口日志区。

## 验证结果（2026-12-25 Windows 11 实测）

| 项 | 结果 | 证据 |
|---|---|---|
| GPUI x reqwest::blocking 互操作（D1） | PASS | `cx.spawn → background_executor().spawn(async { blocking 请求 }) → this.update` 回前台更新标签；getLoginForm HTTP 200（hasValidateCode=1 openRSA=0） |
| 验证码 JPEG 渲染 + 刷新 | PASS | HTTP 200 image/jpeg 112x38；两次取图 RenderImage id=0→1、字节 2427→2431（换图）；窗口截图可见验证码图片（03-code/spike-evidence.png） |
| keyring 写/读/删往返 | PASS | Windows 凭据管理器 service="e9-info" user="__probe__" set/get/delete 成功（锁屏状态下亦成功） |
| rustls/aws-lc-rs TLS 栈编译 + 严格校验 | PASS | aws-lc-rs provider + rustls-platform-verifier 0.7.1 `Verifier::new(provider)`；HTTPS 200；Windows 构建需 NASM（本机无 → `AWS_LC_SYS_PREBUILT_NASM=1` 下载预编译 NASM 成功），**无需 ring 降级** |
| TOFU 捕获探针 | PASS | CapturingVerifier 记录叶子 DER 后一律 Err，握手中止零应用数据外发；捕获 oai.zmc.link 指纹 35:A7:A8:5B:… |
| 中文渲染 | PASS | 窗口内中文标题/占位符/按钮/日志全部正常渲染（OS DirectWrite 字体回退，无需显式字体栈） |
| 中文 IME 输入 | **人工验证项** | 需用户在账号框用微软拼音输入中文，观察候选窗定位/组合串，点「读回输入」确认读回值。开发机验证时会话锁屏，无法自动输入 |
| release stripped 体积 | 见下方实测记录 | lto=fat / opt-level=z / codegen-units=1 / strip=symbols |

## 钉死的 API 用法（gpui-kit 1.1.0 / gpui 0.3.0，全部编译+运行验证）

```rust
// 入口（main.rs）
gpui_kit::application()
    .with_assets(gpui_kit::assets::Assets)      // 组件图标字体资产，缺了图标渲染空白
    .run(|cx: &mut App| {
        gpui_kit::init(cx);                     // = gpui_component::init（theme/input/dialog/… 全量注册）
        gpui_kit::component::set_locale("zh-CN"); // 组件内置文案简体中文
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| View::new(window, cx)))
            .detach_and_log_err(cx);            // open_window 返回 Task，须 detach
    });

// 输入框：组件名是 Input（不是 TextInput！）
use gpui_kit::component::input::{Input, InputState};
let state = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("…").default_value("…"));
// 渲染：Input::new(&state)；读值：state.read(cx).value() -> SharedString
// 写值：state.update(cx, |s, cx| s.set_value(v, window, cx))  // 需要 &mut Window

// 按钮
use gpui_kit::component::button::{Button, ButtonVariants as _};
Button::new("id").primary().label("…").loading(busy)
    .on_click(cx.listener(|view, _, window, cx| view.action(cx)))

// 异步桥接（D1，Context::spawn 的闭包是 AsyncFnOnce(WeakEntity<T>, &mut AsyncApp)）
cx.spawn(async move |this, cx| {
    let result = cx.background_executor().spawn(async move { work() }).await; // Send future
    let _ = this.update(cx, |view, cx| { /* 更新状态 */ cx.notify(); });
}).detach();

// 验证码图片（BGRA！）
let mut buf = image::load_from_memory(&bytes)?.to_rgba8();
for p in buf.chunks_exact_mut(4) { p.swap(0, 2); }        // RGBA -> BGRA
let render = Arc::new(RenderImage::new(vec![image::Frame::new(buf)]));
// 渲染：img(render)  // img 接受 Arc<RenderImage>（ImageSource::Render）

// TLS（rustls 0.23.49 + rustls-platform-verifier 0.7.1）
let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
let inner = rustls_platform_verifier::Verifier::new(provider.clone())?;  // 注意：带 provider 参数
let config = rustls::ClientConfig::builder_with_provider(provider)
    .with_safe_default_protocol_versions()?
    .dangerous().with_custom_certificate_verifier(Arc::new(PinnedVerifier { inner: Arc::new(inner), pinned }))
    .with_no_client_auth();
reqwest::blocking::Client::builder().use_preconfigured_tls(config)
    .cookie_provider(jar).redirect(Policy::none()).timeout(15s).connect_timeout(10s).build()?;
// ServerCertVerifier trait 含 root_hint_subjects() 默认方法（委托 inner）
```

其他钉死事实：
- `gpui_kit::*` = gpui 全量 re-export；`gpui_kit::component` = gpui-component；`gpui_kit::platform` = gpui_platform。
- reqwest 0.13.5 的 `.form()` 在独立 `form` feature 后（default-features=false 时必须显式加 `"form"`，
  或如 e9-core 用 `url::form_urlencoded` 手工编码 body）。
- gpui 依赖 image 0.25.1，与应用侧 image 0.25 类型统一（Frame 可直接传递）。
- `BackgroundExecutor::spawn` 要求 `Future + Send`；另有 `spawn_dedicated`（专用 OS 线程）可作备选。
- Div 的 on_click 需先 `.id("…")` 变 Stateful（StatefulInteractiveElement）。
- main.rs 显式 use 时需 `AppContext as _`（cx.new）与 `TaskExt as _`（detach_and_log_err）；prelude 已含。
- gpui_platform_linux 0.3.0：x11/wayland feature **可共存**（default 全开），运行时按
  WAYLAND_DISPLAY/DISPLAY 选择；gpui-kit 默认固定启用 wayland。**不存在互斥 feature 问题**。
- gpui 0.3.0 TextSystem 无可写字体回退栈 API；中文靠 OS 回退（Windows 实测正常）。

## 版本（Cargo.lock 钉定）

gpui-kit =1.1.0 / gpui 0.3.0 / gpui-component 1.1.0 / reqwest 0.13.5 / keyring 4.2.0 /
rustls 0.23.49 / rustls-platform-verifier 0.7.1 / image 0.25.x / sha2 0.11.x / base64 0.23.x。

## release stripped 体积实测

- spike release：**16,006,144 B ≈ 15.3 MiB**；主应用 e9-info.exe release：**16,800,256 B ≈ 16.0 MiB**。
- 远低于 30MB 目标。详见 `artifacts/e9-login-v1/03-code/spike-findings-draft.md`。

## 遗留 / 人工验证项

1. **中文 IME**：交互模式运行 spike，账号框微软拼音输入中文 → 观察候选窗定位/组合串 →
   点「读回输入」看读回值。已知上游边缘 bug（gpui #989 候选窗定位等），若复现记录现象回报。
2. checkLogout 真实参数（HAR 未覆盖）——E2E 人工核实（不属 spike 范围）。