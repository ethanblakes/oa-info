---
task_id: e9-login-v1
stage: TASK-05
author: 知识沉淀师
date: 2026-12-25
run_mode: manual
---

# 知识沉淀：e9-login-v1（Rust + GPUI 泛微 E9 登录桌面应用）

> 提炼来源：`01-requirement/requirement-report.md`、`02-design/{tech-design,execution-plan}.md`、
> `03-code/{change-report,review-report,spike-findings-draft}.md`、`04-e2e/{test-report,added-cases,e2e-checklist}.md`、
> `analysis/{har-findings,gpui-research}.md`、`spike/README.md`（均位于 artifacts/e9-login-v1/ 与项目根）。
> 本文件只追加不覆盖；本次为首次沉淀（2026-12-25，CODE-REVIEW PASSED + TASK-04 99 passed/0 failed 后）。

## 2026-12-25 | e9-login-v1 | E9 登录协议 × GPUI 桌面应用全流程交付

### 业务知识（E9 登录协议，可复用于任意 E9 集成）

- **现代登录链路 6 步**：`POST /api/hrm/login/getLoginForm {loginid, langid:"7"}`（首个响应 Set-Cookie 建立会话）→ `hasValidateCode=="1"` 时 `GET /weaver/weaver.file.MakeValidateCode?seriesnum_=<ts>&validateCodeKey=<key>` 取 JPEG（刷新=换 seriesnum_，须带会话 Cookie）→ `openRSA=="1"` 时 `GET /rsa/weaver.rsa.GetRsaInfo?ts=<ts>` → `POST /api/hrm/login/checkLogin`（form-urlencoded 13 字段）→ `POST remindLogin` → `GET getAccountList?__random__=<ts>`（`status=="1"` 且 `data.userid` 存在才算会话有效）。权威规格：`analysis/har-findings.md`（两份 HAR + 只读探测 + 参考实现三方交叉验证）。
- **RSA 变换**：`base64(RSA_PKCS1v15(值+rsa_code)) + rsa_flag`（flag 典型值 "``RSA``"，末尾追加一次）；openRSA=1 时 **loginid 与 password 双值都加密**；值+rsa_code 整体拼接后按 240 chars 分段、各段加密再 base64 顺序拼接（正常凭证单段）；openRSA=0 明文提交，HTTP+openRSA=0 必须醒目警告并显式确认。
- **判定顺序与字段数**：checkLogin 先判 `loginstatus!="true"` → 失败（服务器 msg 截断 200 + sumpasswordwrong），**然后**才判 `authUrl 存在 || qysflag==-100`（数字/字符串两态）→ 额外身份校验；表单为 **13 字段**（需求报告「12」为笔误，以规格/参考实现为准）。remindLogin 三条件 `status!="1" / isUpPswd=="true" / (passwdReminder=="1" 且 canpass!="1")` → 强制改密拒绝。checkLogin 的 userid 与 getAccountList 的 userid 交叉核对，不一致清 jar + AccountMismatch。
- **会话 Cookie**：`ecology_JSessionid`（会话级、无 Expires）+ 集群部署 `__clusterSessionCookieName`/`__clusterSessionIDCookieName`（cookie jar 自动处理）。**`isEnableRandomCode` 与登录验证码无关**（两台样本均 false 但 hasValidateCode=1），登录验证码以 `getLoginForm.loginSetting.hasValidateCode` 为准。
- **请求头与重定向**：`X-Requested-With: XMLHttpRequest`、`Referer={base}/wui/index.html`、`Origin={base origin}`、表单 `Content-Type: application/x-www-form-urlencoded; charset=UTF-8`；手动重定向 ≤6 跳**仅同源**（origin 比对在下一跳请求发起前，跨源=SSO 拒绝且 Cookie 不外发）；303 或 301/302+POST → GET 弃 body，307/308 保持方法体；401→会话失效、403→无权限。
- **客户端护栏防账号锁定**：登录间隔 ≥3s（Instant 单调钟）、单会话失败 ≥5 次 → 桌面化适配锁定 10 分钟（冷却结束重建引擎计数归零、成功立即归零）；**失败消费 challenge**——setting 在网络请求前 `take()` 置 None，失败后必须重新 prepare（验证码失效语义）。
- **HAR 证据局限**：两份登录 HAR 的 Cookie 均被导出清洗、且无真正登录提交（`checkCasIsDeployed hasSession:true` 表示抓包时会话已登录）——协议缺口须用只读探测 + 已验证参考实现（`e9-workflow-helper/lib/oa/connection.ts`）交叉补齐，不能只信 HAR。
- **JS 真值语义须保留**：getAccountList `userid` 字符串 `"0"` 为真（放行）、数字 `0` 为假（失效）；JS 参考实现移植到 Rust 时此类语义已用测试锁定（e9-core protocol.rs），后续协议改动须保持。

### 技术决策

- **D1 GPUI×reqwest 互操作**：`reqwest::blocking` 跑在 GPUI `BackgroundExecutor`（`cx.spawn → background_executor().spawn(async{blocking work}) → this.update`），应用代码零 tokio——blocking Client 内部自管 runtime 线程，调用方只需是普通线程；spike 实测 PASS 无需降级。唯一禁忌「在 tokio 上下文内调 blocking」在此架构中不可能发生。
- **D2 TLS 指纹固定必须在握手期**：rustls 自定义 `ServerCertVerifier`（`PinnedVerifier`：pinned=Some 比对叶子 SHA-256、=None 委托 rustls-platform-verifier OS 信任库严格校验）；**拒绝** `danger_accept_invalid_certs` + 应用层校验（tls_info 校验发生在请求已发出之后，密码可能已经过中间人）。TOFU 用 `CapturingVerifier` 捕获即中止（记录叶子 DER 后一律 Err），零应用数据外发。
- **退出登录必须删两条钥匙串条目**（密码+Cookie，`{env_id}:password`/`{env_id}:cookies`）：保留密码则无验证码环境重启即静默自动登录，无法满足「退出后再启动回到登录态」验收；删除环境同理。
- **workspace 双 crate**：`e9-core`（协议/安全/编排，同步 API、零 GUI 依赖）+ `e9-app`（GPUI）——协议层可脱离 gpui 快速编译与 fixture 测试，后续采集模块直接复用 core 的 OaClient/EnvSession。
- **pre-1.0 crate 版本钉定**：`gpui-kit =1.1.0`（精确钉 gpui =0.3.0/gpui_platform =0.3.0）+ Cargo.lock 提交；0.x minor 视为不兼容，升级走独立任务；版本经 crates.io API + docs.rs 当日在线复核（非模型记忆）；工具链取依赖 MSRV 交集上沿（本项目 stable ≥1.88，keyring 约束）。
- **release 体积 profile**：`lto="fat"/opt-level="z"/codegen-units=1/strip="symbols"`，**不设 panic="abort"**（GPUI 依赖 unwind 崩溃恢复，稳定性优先于体积）；reqwest 关默认只开 `blocking,cookies,json,rustls,charset,system-proxy`、cookie_store 关 public_suffix、image 只开验证码格式；实测主应用 stripped 16.0MiB（组件库全量仅比裸 spike 多 ~0.8MB），远低于 30MB 目标。

### 改造模式

- **CR-001 陈旧回调守卫（GPUI 多环境共享表单的通用陷阱）**：异步 `on_done` 必须在**会话归位 map + busy remove 之后、UI 应用之前**校验活动环境——`stale = guard_stale && env_id!="__config__" && active_env!=env_id`，陈旧仅跳过 UI 应用（会话已归位，跳过安全）。缺此守卫会致旧环境结果污染共享 login_form/mode，最严重为跨环境密码预填可把 A 环境真实密码提交到 B 服务器。
- **守卫豁免 + 回调内部守卫分层**：配置管理流（环境编辑保存/删除确认）的 on_done 须无条件应用 config（编辑非活动环境时 env_id≠active_env，统一守卫会致内存 config 与磁盘脱节/编辑器卡死），经 `run_env_core_always` 豁免；但**回调内部对共享会话态的写入各自按 is_active/active_env 守卫**。全局非敏感告知（固定文案 notice）可豁免。
- **会话状态在 work 闭包内完成**：logout 清 account / submit 成功写 account+钥匙串 / 401 清空均在后台 work 闭包内完成，前台守卫只决定 UI 应用——这是「陈旧跳过不丢会话状态」成立的前提。
- **明文警告双层兜底**：UI prepare/login 双路径强制确认对话框 + core submit 守卫独立兜底（`PlaintextNotAcked`），即使 UI 逻辑被绕过 core 仍拒绝；startup 无验证码场景回 NeedManualLogin，不替用户确认明文。
- **mock 注入点 + 零依赖真实握手测试**：`OaClient::with_client` 注入 reqwest Client 指向本地 `std::net::TcpListener` 一次性 HTTP server；TLS 测试用本地 rustls server + **运行时生成自签证书**（手写最小 X.509 DER + rsa crate 签名，零新增依赖）验证真实握手期行为；连接失败用确定性 accept-close 模拟（释放端口再绑法在并行下会被抢占）。
- **RSA 测试口径**：PKCS1v15 **加密**填充随机，密文不可能与参考逐字节相同——「等价」必须执行为**解密等价**（测试私钥解密 == 值+rsa_code）+ **结构等价**（240 分段顺序、末尾 flag 恰好一次）；测试密钥对运行时生成、私钥仅内存、fixture 不存私钥。

### 踩坑记录

- **gpui-kit 1.1.0 组件名是 `Input` 不是 TextInput**：`component::input::{Input, InputState}`；`InputState::new(window,cx).masked(true).placeholder(...)`；读 `.read(cx).value()`，写 `set_value(v,window,cx)`（需 `&mut Window`）。
- **GPUI 图片渲染要 BGRA**：`image::load_from_memory → to_rgba8 → 逐像素 swap(0,2) → RenderImage::new(vec![image::Frame::new(buf)]) → img(Arc<RenderImage>)`；gpui 依赖 image 0.25 与应用侧类型统一，Frame 可直接传递。
- **gpui 0.3.0 无可写字体回退栈 API**（TextSystem），中文靠 OS 回退（Windows DirectWrite 实测正常）；**gpui_platform_linux x11/wayland feature 可共存**（default 全开，运行时按 WAYLAND_DISPLAY/DISPLAY 选择）——修正调研「互斥」说法，源码核实优先于文档调研。
- **GPUI 入口细节**：`gpui_kit::application().with_assets(assets::Assets)` 缺 assets 图标渲染空白；`gpui_kit::init(cx)` + `component::set_locale("zh-CN")` 组件中文文案；`open_window` 返回 Task 须 `detach_and_log_err`；Div `on_click` 需先 `.id(...)` 变 Stateful；显式 use 需 `AppContext as _`/`TaskExt as _`。
- **reqwest 0.13.5**：`.form()` 在独立 `form` feature 后（default-features=false 须显式加，或 `url::form_urlencoded` 手工编码 body——e9-core 采用后者）；default-tls 已是 rustls+aws-lc-rs+platform-verifier，无需额外 TLS 栈。
- **aws-lc-rs 构建**：Windows 需 NASM，本机无则 `AWS_LC_SYS_PREBUILT_NASM=1` 下载预编译 NASM；mac/Linux 交叉**即使 cargo check 也需目标平台 C 工具链**（aws-lc-sys native C，报 `failed to find tool "cc"/"x86_64-linux-gnu-gcc"`），CI 三端矩阵为验证路径，cargo-zigbuild 可补齐本机 Linux 交叉。
- **cookie_store 0.22 序列化**：`save_json/load_json` 已弃用，用 `serde::json::{save_incl_expired_and_nonpersistent, load}`——**导出必须含会话级 Cookie**（ecology_JSessionid 无 Expires），否则往返丢失致 B+C 启动验证失效；导出为 pretty JSON 尾换行、HttpOnly 保留在 raw_cookie 串内、空 jar 导出 `"[]\n"`。
- **keyring 4.2.0**：default feature v1（`Entry::new/set_password/get_password/delete_credential`，`NoEntry→None`）；**O-1 Windows 凭据管理器并发可见性缺失**——12 线程×20 轮直压探针 `get_miss=4/del_miss=15` 零 API 错误，刚写入条目对后续读/删短暂不可见；后端特性非逻辑缺陷，生产顺序操作 fail-safe，测试用 keyring_guard 串行化涉钥匙串用例。
- **rustls-platform-verifier 0.7.1**：`Verifier::new(provider)` 带 CryptoProvider 参数；显式 `builder_with_provider(aws_lc_rs::default_provider())` 避免多 provider feature 歧义；`ServerCertVerifier` 含 `root_hint_subjects()` 默认方法须委托 inner。
- **rsa 0.10.0 API 已变**：`PublicKey::from_public_key_der(spki)` + `pkcs1v15_encrypt`（features `pkcs1v15`+`getrandom`）；240 chars 分段需 ≥2048-bit 密钥（1024-bit 单段上限 117 字节）；240 中文=720 字节超块须报 RsaEncrypt 而非 panic；加密失败**禁止静默降级明文**。
- **Windows 锁屏截图布局偏移可能是伪影**：PrintWindow/DWM/DPI 捕获 mismatch 使居中内容呈现右下偏移+边缘裁切——用几何反推布局视口（表单左缘×2+列宽）与捕获宽度之比落在 125%/150% DPI 缩放区间即可判定，勿急于判布局缺陷，留实机目视确认。

### 流程改进

- **spike 风险先行门禁**：最高风险未验证项（executor 互操作/IME/TLS 栈/体积）最先派发独立 spike crate（空 `[workspace]` 脱离主工程），主 developer 亲自执行拿第一手证据；失败回报修订不擅自换框架；**spike 钉死 API 用法后再派发 UI 并行任务**，避免返工。本次 D1/D2 全过零降级，spike 结论（API/版本/体积）直接成为实现权威。
- **grilling 澄清路径**：用户显式调用 `mattpocock-skills:grilling` 两轮拷问走完设计树，替代 `superpowers:brainstorming`——用户显式技能选择优先（记入 decisions[]）；信息已充分仍须完成用户明确确认（回复「开始」）才路由下一阶段。
- **验收诚实三态**：静态镜像 / 运行实测 / not-run 分层标注（43 项=38 PASS+5 not-run+0 FAIL），not-run 明示归属 TASK-04 单测或 E2E 人工门禁、不计为 PASS；reviewer 逐项计数核对（R6）防验收虚报。
- **不可测项不改生产代码**：GPUI Context 守卫无安全生产缝 → core 不变量单测 + reviewer 静态重放 + E2E 人工三场景；时间门控（10min 自然到期）→ rebuild 等价单测 + E2E 顺带验证；无路径注入缝（config_path 指向真实用户目录）→ 不单测归人工，避免污染用户配置。
- **人工模式修复轮最小化**：CODE-REVIEW P1 打回 → developer 只修必需项（本轮 2 文件均在 whitelist）→ 复审聚焦闭合+无回归而非全量重审；P2 可选项不阻断、记录为观察项。
- **真实凭证测试纪律**：凭证只运行时输入，不进代码/日志/fixture/截图；**禁止向真实服务器提交错误密码探测**（防账号锁定），spike/探测用占位账号只读端点；E2E 密码错误步骤验证码错误优先、接近锁定阈值即停。