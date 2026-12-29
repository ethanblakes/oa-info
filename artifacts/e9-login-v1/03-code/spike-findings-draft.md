---
task_id: e9-login-v1
stage: TASK-03
author: 开发工程师
date: 2026-12-25
run_mode: manual
---

# PT-01 spike 结论（spike-findings-draft）

> 风险门禁结论：**通过**。GPUI x reqwest::blocking 互操作（D1）与 rustls 指纹信任（D2）
> 均在 Windows 实测验证；无需降级 D1-B（专用 tokio 线程）或 ring provider。
> 完整钉死 API 用法见 `spike/README.md`；运行证据截图 `03-code/spike-evidence.png`。

## 1. 验证矩阵（2026-12-25 Windows 11 实测）

| 验证项 | 结果 | 运行证据 |
|---|---|---|
| D1 互操作：blocking 请求在 BackgroundExecutor 完成并回前台更新 UI | PASS | 自动模式 stdout：`getLoginForm HTTP 200：hasValidateCode=1 openRSA=0（blocking 请求已在后台线程完成并回前台）` |
| 验证码 JPEG 渲染 | PASS | `验证码 HTTP 200 image/jpeg 112x38 2427 字节（RenderImage id=0）`；截图可见验证码图片 |
| 验证码刷新换图 | PASS | 第二次取图 `2431 字节（RenderImage id=1）`，id 与字节数均变化 |
| keyring 写/读/删往返 | PASS | `keyring 写/读/删往返成功（Windows 凭据管理器）`（锁屏状态下亦成功） |
| rustls/aws-lc-rs TLS 栈编译 + 严格校验 | PASS | HTTPS 200；Windows 构建需 NASM：本机无 NASM/cmake，`AWS_LC_SYS_PREBUILT_NASM=1`（aws-lc-sys 下载预编译 NASM）成功，无需 ring 降级 |
| TOFU 捕获探针（零应用数据外发） | PASS | `TOFU 捕获成功（握手已中止…）指纹 35:A7:A8:5B:C3:DC:DD:24:…`（oai.zmc.link 叶子证书） |
| 中文渲染（OS 字体回退） | PASS | 截图：中文标题/输入框占位符/按钮/日志全部正常渲染 |
| 中文 IME 输入 | **人工验证项（未测）** | 验证时会话锁屏无法自动输入；需用户交互模式运行 spike，微软拼音输入中文并点「读回输入」。上游已知边缘 bug：gpui #989（候选窗定位）等 |
| release stripped 体积 | 见 §3 | spike 与主应用对照实测 |

自动模式探测为**只读、无凭证**：getLoginForm 用占位账号 `spike_probe`，不提交密码；
MakeValidateCode/GetRsaInfo 类只读端点。未向样本服务器提交任何错误密码（防账号锁定）。

## 2. 钉死的关键 API（版本 + 用法，全部编译+运行验证）

- **gpui-kit =1.1.0**（钉 gpui 0.3.0 / gpui-component 1.1.0）：
  - 入口 `gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(|cx| { gpui_kit::init(cx); gpui_kit::open_window(opts, cx, |window, cx| cx.new(...)).detach_and_log_err(cx); })`
  - **输入组件名是 `component::input::Input`（不是 TextInput）**；`InputState::new(window, cx).masked(true).placeholder(...)`；读 `.read(cx).value()`；写 `set_value(v, window, cx)`
  - `component::button::{Button, ButtonVariants as _}`：`.primary().label(...).loading(bool).on_click(cx.listener(...))`
  - `component::set_locale("zh-CN")` 组件文案中文
  - 桥接：`cx.spawn(async move |this, cx| { cx.background_executor().spawn(async move { work() }).await; let _ = this.update(cx, ...); }).detach()`（Context::spawn 闭包 = AsyncFnOnce(WeakEntity, &mut AsyncApp)）
  - 图片：JPEG → `image::load_from_memory` → `to_rgba8` → **逐像素 swap(0,2)（RGBA→BGRA）** → `RenderImage::new(vec![image::Frame::new(buf)])` → `img(Arc<RenderImage>)`
  - Div on_click 需先 `.id(...)`；显式 use 时需 `AppContext as _` / `TaskExt as _`
- **reqwest 0.13.5**：`.form()` 在独立 `form` feature 后（default-features=false 须显式加，或手工 `url::form_urlencoded` 编码——e9-core 采用后者）；blocking builder 支持 use_preconfigured_tls/cookie_provider/redirect(Policy::none())/timeout/connect_timeout
- **rustls 0.23.49 + rustls-platform-verifier 0.7.1**：`Verifier::new(Arc<CryptoProvider>)`（带 provider 参数）；ServerCertVerifier trait 含 `root_hint_subjects()` 默认方法；`builder_with_provider(aws_lc_rs::default_provider())`
- **keyring 4.2.0**：`Entry::new("e9-info", user)` + set_password/get_password/delete_credential；Windows 凭据管理器锁屏下可用
- **gpui_platform_linux 0.3.0**：x11/wayland feature 可共存（default 全开），运行时按 WAYLAND_DISPLAY/DISPLAY 选择；**修正了调研中「互斥 feature」的说法**
- gpui 0.3.0 TextSystem 无可写字体回退栈 API；中文靠 OS 回退（Windows DirectWrite 实测正常）

## 3. release stripped 体积实测

profile：lto="fat" / opt-level="z" / codegen-units=1 / strip="symbols"（不设 panic=abort）。

| 产物 | 体积 | 说明 |
|---|---|---|
| spike/target/release/e9-spike.exe | **16,006,144 B ≈ 15.3 MiB** | GPUI 渲染栈 + rustls + reqwest + keyring + image（stripped） |
| target/release/e9-info.exe | **16,800,256 B ≈ 16.0 MiB** | 主应用（gpui-kit 组件库 + e9-core 全量，stripped） |

**结论：远低于 tech-design 30MB 体积目标**（组件库全量仅比 spike 多 ~0.8MB）。
release 启动冒烟实测：窗口「E9 信息采集」正常创建（D3D11 / NVIDIA GPU），
日志落 `%APPDATA%/e9-info/logs/app.log` 仅事件无凭证；截图 `03-code/app-startup-evidence.png`。
观察项：锁屏会话下 PrintWindow 截图登录表单居中位置偏移，需实机交互确认是否为首帧布局/合成问题（见 change-report 遗留）。

## 4. 阻塞与降级

无。D1-B（专用 tokio 线程 + channel）与 ring provider 降级路径均未触发。

## 5. 人工验证项（移交 E2E 清单 #11）

1. 中文 IME：交互模式 spike 或主应用登录表单，微软拼音输入中文账号，观察候选窗定位/组合串/读回值。
2. 两台样本服务器真实登录（凭证运行时输入）——E2E #1/#2。