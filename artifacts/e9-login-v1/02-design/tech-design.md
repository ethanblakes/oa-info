---
task_id: e9-login-v1
stage: TASK-02
author: 架构师
date: 2026-12-25
run_mode: manual
---

# 技术方案：e9-info v1 —— Rust + GPUI 泛微 E9 登录桌面应用

> 需求权威：`artifacts/e9-login-v1/01-requirement/requirement-report.md`（用户已定案，不重议）。
> 协议权威：`analysis/har-findings.md`（两份 HAR + 只读探测 + 参考实现三方交叉验证）。
> 协议事实来源：`E:\WorkSpace\next\e9-workflow-helper\lib\oa\connection.ts`（只读参考，Rust 实现镜像其语义与护栏）。
> 本应用为纯 HTTP 客户端，不新增对外 HTTP API（state decisions 已记录，api-docs 子任务不适用）。

## 一、背景与目标

### 1.1 背景

E9 二开开发者/运维需在多个 E9 环境间切换。v1 交付「登录能力 + 主窗口骨架」，为后续采集模块铺路。
项目为**全新代码库**（`E:\WorkSpace\Rust\e9-info` 目前只有 analysis/ 与 artifacts/，无 Cargo 工程）。

### 1.2 目标

- 多环境管理（增删改、切换、会话隔离）
- 完整登录链路：会话验证 → 自动登录 → 验证码交互 → 登录成功（FR-2/FR-3）
- 凭证安全：密码/Cookie 只进 OS 钥匙串；TLS 严格 + 按环境指纹信任（FR-1/FR-6）
- 能力边界明确拒绝 + 简体中文可操作提示（FR-4）
- 主窗口骨架：侧边栏 + 内容区 + 账号卡片（FR-7）
- 包体积、流畅度、稳定性优先（用户定案）

**非目标**：信息采集本体、USB key/动态密码/滑块/SM2/SSO/强制改密/传输加密、老版 E9、移动端/Web、多语言。

### 1.3 名词解释

| 术语 | 含义 |
|------|------|
| loginSetting | getLoginForm 返回的登录配置（验证码开关/RSA 开关/USB/动态密码等） |
| openRSA | "1" 时账号密码均需 RSA 变换后提交 |
| TOFU | Trust On First Use，首次连接捕获证书指纹、用户确认后固定 |
| 护栏 | 登录间隔 ≥3s、单会话失败 ≥5 次暂停（防账号锁定） |
| B+C 启动 | Cookie 落盘 + 启动验证 + 无效自动登录 + 有验证码等待输入 |

---

## 二、现状与输入结论

- 协议链路已闭环（har-findings.md §最终登录协议），无缺口；会话 Cookie 名 `ecology_JSessionid`（探测确认，集群 Cookie 由 jar 自动处理）。
- 两台样本服务器：`https://oai.zmc.link`（openRSA=0 + 图片验证码）、`http://47.102.252.167:8080`（openRSA=1 + 图片验证码）。
- GPUI 已独立发布（gpui 0.3.0），gpui-kit 1.1.0 单依赖钉住匹配 gpui；登录表单组件齐全（input/form/button/dialog/notification/sidebar…）。
- **两大未验证风险**：GPUI executor 与 reqwest/tokio 互操作（官方文档未覆盖）、GPUI 中文 IME 边缘 bug（2026-12 仍在修）。→ 本方案以 spike 先行验证（见 §九 PT-01）。
- 参考实现关键语义（必须镜像）：手动重定向 ≤6 次仅同源、303/301/302-POST 转 GET、401 清会话、验证码与登录共享 Cookie、失败消费 challenge、userid 交叉核对、3s/5 次护栏、跨源重定向不带 Cookie。

---

## 三、技术选型与版本钉定（2026-12-25 在线复核）

以下版本均于 2026-12-25 通过 crates.io API + docs.rs 逐一核实（非模型记忆）。

| crate | 钉定版本 | 复核结论 |
|---|---|---|
| gpui | =0.3.0 | 2026-12-09 发布；由 gpui-kit 精确钉住，不单独声明 |
| gpui_platform | =0.3.0 | 提供 `application()` / `current_platform()` 入口 |
| gpui-kit | 1.1.0 | 2026-12-21 发布；deps 确认 `gpui =0.3.0`、`gpui_platform =0.3.0`；default features = gpui-pre + component + assets + x11 + web-threads |
| gpui-component | 1.1.0 | 由 gpui-kit `component` feature 引入；模块含 input/form/button/dialog/notification/sidebar/alert/checkbox/spinner/theme |
| reqwest | 0.13.5 | **default-tls 已是 rustls**（aws-lc-rs + rustls-platform-verifier）；blocking ClientBuilder 确认支持 cookie_provider / redirect / use_preconfigured_tls / tls_info / add_root_certificate |
| rsa | 0.10.0 | API 已变：`PublicKey::from_public_key_der(spki)` + `pkcs1v15_encrypt(plaintext)`（OS RNG，需 features `pkcs1v15`+`getrandom`）；`RsaPublicKey` 为别名 |
| keyring | 4.2.0 | default feature = v1（Windows native / Apple keychain / zbus secret-service）；`Entry::new/set_password/get_password/delete_credential` 确认存在；MSRV 1.88 |
| cookie_store | 0.22.1 | default features 含 public_suffix + serde_json；**关默认、只开 serde_json**（单主机 OA 无需 public suffix 列表，省体积） |
| rustls | 0.23.49 | 与 reqwest 内部 ^0.23.4 兼容；自定义 ServerCertVerifier 用 |
| rustls-platform-verifier | 0.7.1 | reqwest 接受 >=0.6,<0.8；严格模式委托 OS 信任库 |
| image | 0.25.10 | 验证码解码；关默认只开 jpeg/png/gif/bmp/webp |
| tokio | 不直接依赖 | reqwest::blocking 内部自带 current-thread runtime；应用代码零 tokio（见 §4.3 决策） |
| base64 / sha2 / thiserror / serde / serde_json / dirs / url / uuid / tracing / tracing-subscriber | 0.23.1 / 0.11.3 / 2.0.24 / 1.0.230 / 1.0.157 / 7.0.0 / 2.5.9 / 1.30.0 / 0.1.45 / 0.3.24 | 均为当日 max_stable |

工具链：stable Rust ≥ 1.88（keyring MSRV；gpui 无 MSRV 保证，取交集上沿）。`rust-toolchain.toml` 钉 stable 通道。

### 3.1 关键决策对比

**D1：异步互操作 —— reqwest::blocking 跑在 GPUI BackgroundExecutor（✅ 采用） vs 专用 tokio 线程 + channel**

| 方案 | 优点 | 缺点 | 结论 |
|---|---|---|---|
| A. reqwest::blocking + `cx.background_executor().spawn` | 应用代码零 tokio；blocking Client 内部自管 runtime 线程，与 GPUI executor 无耦合；包体积最小；代码最简 | 每请求占用一个后台线程（登录应用并发极低，可接受） | ✅ 采用，spike 验证 |
| B. 专用 std::thread + tokio Runtime + crossbeam channel | 真异步、可取消 | 多一层桥接与生命周期管理；tokio full 增体积；官方未覆盖的互操作面更大 | ❌ 备选（A 失败时降级） |

理由：reqwest::blocking 的 runtime 在 Client 内部独立线程，调用方只需是普通线程（GPUI background executor 正是线程池）；唯一禁忌「在 tokio 上下文内调 blocking」在本架构中不可能发生。稳定性与体积双收益。**PT-01 spike 必须实测此路径**；若失败，降级 B 并回报主线程修订方案。

**D2：TLS 指纹信任 —— rustls 自定义 ServerCertVerifier（✅） vs danger_accept_invalid_certs + 应用层校验**

应用层校验（tls_info 拿 peer cert 再比对）发生在**请求已发出之后**，密码/Cookie 可能已经过中间人连接，不可接受。
采用：`PinnedVerifier` 在 **TLS 握手期间**校验——未固定指纹时委托 rustls-platform-verifier（OS 信任库，严格）；已固定时比对叶子证书 SHA-256，相等放行、不等拒绝（含「CA 有效但指纹变了」也拒绝 → 重新警告）。握手失败即无数据外泄。
reqwest 0.13 默认已是 rustls，`use_preconfigured_tls(rustls::ClientConfig)` 注入自定义 verifier，无额外 TLS 栈。
首次信任（TOFU）：用「捕获即中止」探针 verifier 抓取叶子 DER（握手在证书校验阶段即失败，**不发送任何应用数据**），展示指纹对话框，用户确认后写入 config 并重建 Client。

**D3：工程结构 —— workspace 双 crate（✅） vs 单 crate**

`e9-core`（协议/安全/编排，无 GUI 依赖）+ `e9-app`（GPUI UI）。协议层可脱离 gpui 快速编译与 fixture 测试（TASK-04 友好），后续采集模块直接复用 core。

**D4：退出登录清两条钥匙串条目（密码 + Cookie）**

验收 §7 要求「退出登录后…再启动回到登录态」。若保留密码，无验证码环境启动即静默自动登录，无法满足验收。故 logout 同时删除密码条目（删除环境 likewise）。记录为设计决策。

**D5：失败护栏的桌面化适配**

参考实现失败 ≥5 次后依赖「临时会话过期」解锁。桌面会话长驻，适配为：失败计数达 5 → 锁定 10 分钟（镜像参考 pending 10min 语义），冷却结束重建引擎（计数归零）；成功登录立即归零。UI 显示剩余冷却时间。

---

## 四、整体架构

### 4.1 目录树（文件级）

```text
E:/WorkSpace/Rust/e9-info/
├── Cargo.toml                      # workspace: members = ["crates/e9-core", "crates/e9-app"]，release profile 统一
├── rust-toolchain.toml             # stable（≥1.88）
├── .gitignore                      # target/ 等
├── README.md                       # 构建/运行/三端说明
├── .github/workflows/build.yml     # CI 三端矩阵构建
├── spike/                          # PT-01 一次性原型（独立 crate，不入 workspace）
│   ├── Cargo.toml
│   ├── src/main.rs
│   └── README.md                   # spike 结论
└── crates/
    ├── e9-core/                    # 协议 + 安全 + 编排（同步 API，无 gpui 依赖）
    │   ├── Cargo.toml
    │   └── src/
    │       ├── lib.rs              # 模块声明 + 公共 re-export
    │       ├── error.rs            # E9Error + 中文提示映射
    │       ├── config.rs           # AppConfig/Environment + config.json 原子读写
    │       ├── secrets.rs          # SecretStore：keyring 封装 + 内存降级
    │       ├── cookies.rs          # SessionJar：reqwest CookieStore 实现 + 导入导出
    │       ├── tls.rs              # 指纹 verifier + TOFU 捕获 + Client 构建
    │       ├── http.rs             # OaClient：请求头/手动重定向/状态码语义
    │       ├── rsa.rs              # GetRsaInfo + RSA 变换（分段 PKCS1v15）
    │       ├── protocol.rs         # 6 个协议端点 + 能力边界判定
    │       ├── login.rs            # LoginEngine：prepare/submit + 护栏
    │       └── session.rs          # EnvSession + B+C 启动编排 + 401/登出
    └── e9-app/                     # GPUI 桌面应用（bin: e9-info）
        ├── Cargo.toml
        └── src/
            ├── main.rs             # 入口：Application/窗口/字体/主题/日志初始化
            ├── app_state.rs        # RootView Entity：全局状态 + 异步桥接 + 事件分发
            └── ui/
                ├── mod.rs
                ├── login_view.rs   # 登录表单（环境选择/账号/密码/验证码/警告/错误）
                ├── env_view.rs     # 环境管理（列表/增删改/切换）
                ├── main_view.rs    # 主骨架：侧边栏 + 内容区 + 账号卡片 + 退出
                └── dialogs.rs      # TLS 信任/指纹变更/明文警告/拒绝提示 对话框
```

### 4.2 模块依赖与数据流

```mermaid
flowchart TD
    subgraph e9-app["e9-app（GPUI 前台）"]
        MAIN[main.rs] --> ROOT[app_state.rs RootView Entity]
        ROOT --> LV[login_view]
        ROOT --> EV[env_view]
        ROOT --> MV[main_view]
        ROOT --> DG[dialogs]
    end
    subgraph core["e9-core（同步，跑在 BackgroundExecutor 线程）"]
        SES[session.rs EnvSession/启动编排] --> ENG[login.rs LoginEngine]
        ENG --> PROTO[protocol.rs 端点+能力判定]
        PROTO --> HTTP[http.rs OaClient]
        PROTO --> RSA[rsa.rs 变换]
        HTTP --> TLS[tls.rs PinnedVerifier]
        HTTP --> JAR[cookies.rs SessionJar]
        SES --> SEC[secrets.rs SecretStore]
        SES --> CFG[config.rs AppConfig]
    end
    ROOT -- "cx.spawn + background_executor().spawn" --> SES
    SES -- "Result/Outcome → this.update(cx) → cx.notify()" --> ROOT
    SEC -- "密码/Cookie（仅此通道）" --> KR[(OS 钥匙串)]
    CFG -- "非敏感配置" --> CJ[(config.json)]
    HTTP -- "HTTPS/HTTP" --> OA[(E9 服务器)]
```

### 4.3 GPUI ↔ 网络互操作（D1 落地）

```rust
// app_state.rs 中的统一桥接模式（所有 core 调用都走这一个模式）
fn run_core<F, T>(&self, cx: &mut Context<RootView>, work: F, on_done: impl FnOnce(&mut RootView, Result<T>, &mut Context<RootView>) + 'static)
where F: FnOnce() -> Result<T> + Send + 'static, T: Send + 'static
{
    cx.spawn(async move |this, cx| {
        let result = cx.background_executor().spawn(async move { work() }).await; // 阻塞 HTTP 在后台线程
        this.update(cx, |view, cx| { on_done(view, result, cx); cx.notify(); }).ok();
    }).detach();
}
```

- core 全部为**同步函数**（reqwest::blocking），在 background 线程池执行；UI 永不阻塞。
- 每环境一个 `busy` 标志（镜像参考 `locked`）：有在途操作时拒绝新操作，提示「正在处理上一次操作，请稍候」。
- 取消语义：GPUI Task drop-to-cancel 只丢弃结果；在途 HTTP 由 15s 超时兜底，不做强制中断（v1 可接受）。
- 验证码图片：core 返回原始字节 → 前台 `image` 解码 → `gpui::RenderImage`（像素格式按 gpui 要求转换，spike 实测）→ `img()` 渲染。

---

## 五、详细设计（函数级）

### 5.1 error.rs —— 错误类型与中文提示

```rust
#[derive(Debug, thiserror::Error)]
pub enum E9Error {
    Network,                    // 「无法连接 OA，请确认当前网络可访问该服务器地址。」
    Timeout,                    // 「连接 OA 超时，请检查网络或服务器状态后重试。」
    TlsUntrusted,               // 「服务器证书不受信任。如确认为自建证书，可在弹窗中选择信任。」（触发 TOFU 流程）
    FingerprintChanged,         // 「服务器证书指纹已变更，可能存在中间人攻击。请核实后重新确认信任。」
    SessionExpired,             // 「登录已失效，请重新登录。」（401 / getAccountList 无效）
    NoPermission,               // 「当前 OA 账号无权访问此接口。」（403）
    HttpStatus(u16),            // 「OA 接口返回 HTTP {0}，请稍后重试。」
    TooManyRedirects,           // 「OA 重定向次数过多，请联系管理员检查服务器配置。」
    RedirectMissingLocation,    // 「OA 重定向响应缺少地址，请联系管理员。」
    SsoRedirect,                // 「OA 要求跳转外部认证页面（SSO），本工具暂不支持，请使用 OA 原登录页面。」
    InvalidJson,                // 「OA 未返回有效数据，可能已跳转到登录页面，请重试。」
    LegacyOrInvalid,            // 「该服务器未返回现代登录接口数据（可能为老版 E9），本工具暂不支持。」
    Reject(RejectReason),       // 能力边界拒绝，见 5.6 表
    ServerLoginFailed{msg:String, sum_wrong:String}, // 直接展示服务器 msg（截断 200 字符）+ 已错误次数
    ExtraAuthRequired,          // 「OA 要求额外身份校验，请在 OA 原登录页面完成认证。」（authUrl/qysflag=-100）
    ForcePasswordChange,        // 「OA 要求修改密码或处理账号状态，请先在 OA 原页面处理。」
    AccountMismatch,            // 「OA 返回的登录账号不一致，请重新登录。」
    NeedPrepare,                // 「请先获取验证码，再提交登录。」
    UserChanged,                // 「账号已变更，请重新获取验证码。」
    TooFrequent,                // 「操作过于频繁，请 3 秒后再试。」
    TooManyFailures{cooldown_secs:u64}, // 「登录失败次数较多，为防账号锁定已暂停，请 {0} 秒后再试。」
    PlaintextNotAcked,          // 「HTTP 明文传输警告未确认，请先确认是否继续。」
    EmptyFields,                // 「请填写账号、密码和验证码。」
    RsaInfo,                    // 「无法获取 OA 登录加密配置，请稍后重试。」
    RsaEncrypt,                 // 「登录加密失败（密钥长度不足或数据异常），请联系管理员。」
    CaptchaInvalid,             // 「OA 验证码接口未返回图片，请刷新重试。」
    CaptchaTooLarge,            // 「OA 验证码图片大小异常，请联系管理员。」
    Keyring(String),            // 「系统钥匙串操作失败：{0}。凭证将仅保存在内存中。」
    Config(String),             // 「配置读写失败：{0}。」
    Busy,                       // 「正在处理上一次操作，请稍候。」
}
pub enum RejectReason { UsbKey, DynamicPassword, NonImageCaptcha, Sm2, Sso, ForceChangePassword, ExtraAuth, EncryptedTrans, Legacy }
```

规则：`Display` 输出上表中文文案（可操作、告知下一步）；服务器 msg 原样展示但截断 200 字符；
**任何错误的 Debug/日志输出不得包含密码、Cookie、表单值**（ServerLoginFailed 的 msg 为服务器文案，可展示）。

### 5.2 config.rs —— 非敏感配置

```rust
pub struct AppConfig { pub version: u32 /*=1*/, pub environments: Vec<Environment>, pub last_active: Option<String> }
pub struct Environment {
    pub id: String,                    // uuid v4
    pub name: String,                  // 显示名
    pub base_url: String,              // http(s)://host[:port]，无尾斜杠、无 path/query/ userinfo（校验同参考 config()）
    pub login_id: String,              // 账号（非敏感）
    pub trusted_fingerprint: Option<String>, // SHA-256 hex（小写无冒号存储，展示时冒号分组）
}
pub fn config_path() -> PathBuf                       // dirs::config_dir()/e9-info/config.json
pub fn load() -> Result<AppConfig>                    // 不存在 → 默认空配置；损坏 → 备份为 config.json.bak 并重建（提示）
pub fn save(cfg: &AppConfig) -> Result<()>            // 原子写：同目录临时文件 + rename
pub fn validate_base_url(s: &str) -> Result<url::Url> // 仅 http/https；禁 userinfo/query/hash；去尾斜杠
```

**禁止字段**：密码、Cookie、任何凭证。config.json 损坏不崩溃。

### 5.3 secrets.rs —— 钥匙串 + 内存降级

```rust
pub enum SecretKind { Password, Cookies }
pub struct SecretStore { backend: Backend, memory: std::collections::HashMap<(String, SecretKind), String> }
enum Backend { Keyring, MemoryOnly }
impl SecretStore {
    pub fn probe() -> Self;                 // 启动时写/读/删一条探针条目（service="e9-info", user="__probe__"）；失败 → MemoryOnly
    pub fn is_persistent(&self) -> bool;    // false → UI 常驻横幅「系统钥匙串不可用，凭证仅保存在内存，重启后需重新登录。」
    pub fn get(&self, env_id: &str, kind: SecretKind) -> Result<Option<String>>;
    pub fn set(&self, env_id: &str, kind: SecretKind, value: &str) -> Result<()>;
    pub fn delete(&self, env_id: &str, kind: SecretKind) -> Result<()>; // NoEntry 视为成功
}
// keyring 条目：service="e9-info"，user="{env_id}:password" / "{env_id}:cookies" —— 每环境两条
```

- Keyring 后端：`keyring::Entry::new("e9-info", user)?.set_password/get_password/delete_credential`；`Error::NoEntry` → Ok(None)。
- MemoryOnly：全部走 HashMap；`is_persistent()=false`。
- 运行中 keyring 突然失败（如 Linux 锁屏后 secret-service 拒绝）：该次操作降级写内存 + 一次性提示，不崩溃。
- **日志零凭证**：本模块不打任何 value 相关日志。

### 5.4 cookies.rs —— 会话 Cookie jar

```rust
#[derive(Clone)]
pub struct SessionJar(std::sync::Arc<std::sync::RwLock<cookie_store::CookieStore>>);
impl reqwest::cookie::CookieStore for SessionJar {
    fn cookies(&self, url: &url::Url) -> Option<reqwest::header::HeaderValue>;      // store.matches(url) → Cookie 头
    fn set_cookies(&self, headers: &mut dyn Iterator<Item = &HeaderValue>, url: &url::Url); // store.store_response_cookies(...)
}
impl SessionJar {
    pub fn new() -> Self;                       // CookieStore::default()（关 public_suffix）
    pub fn export_json(&self) -> String;        // serde_json 序列化（含 HttpOnly/集群 Cookie 全量）
    pub fn import_json(s: &str) -> Result<Self>;// 反序列化失败 → 空 jar（视为会话失效）
    pub fn clear(&self);                        // 清空（登出/401/prepare 重置）
}
```

- 每环境一个独立 SessionJar（FR-1 会话隔离）；reqwest `cookie_provider(jar.clone())` 自动随每个手动重定向跳附带 Cookie。
- 持久化时机：登录成功、启动验证成功后 → `export_json` → `secrets.set(env, Cookies, json)`。**唯一落盘通道是钥匙串**。

### 5.5 tls.rs —— 严格校验 + 指纹固定 + TOFU

```rust
pub fn sha256_fingerprint(der: &[u8]) -> [u8; 32];
pub fn format_fingerprint(fp: &[u8; 32]) -> String;   // "AB:CD:…" 大写冒号分组展示

pub struct PinnedVerifier {
    inner: std::sync::Arc<dyn rustls::client::danger::ServerCertVerifier>, // rustls-platform-verifier（OS 信任库）
    pinned: Option<[u8; 32]>,
}
impl rustls::client::danger::ServerCertVerifier for PinnedVerifier {
    // verify_server_cert：pinned=Some → sha256(end_entity.as_ref())==pin ? Ok(assertion) : Err(FingerprintChanged 语义的 InvalidCertificate)
    //                     pinned=None → inner.verify_server_cert(...)（严格）
    // verify_tls12_signature / verify_tls13_signature / supported_verify_schemes → 委托 inner
}

pub struct CapturingVerifier { captured: Arc<Mutex<Option<Vec<u8>>>> }
// verify_server_cert：记录 end_entity DER 后一律返回 Err → 握手在证书阶段中止，零应用数据外发

pub enum TrustMode { Strict, Pinned([u8; 32]) }
pub fn build_client(jar: &SessionJar, trust: TrustMode) -> Result<reqwest::blocking::Client>;
// rustls::ClientConfig::builder_with_provider(aws_lc_rs default_provider)
//   .dangerous().with_custom_certificate_verifier(Arc::new(PinnedVerifier{..}))
//   .with_no_client_auth();
// reqwest::blocking::Client::builder()
//   .use_preconfigured_tls(config)
//   .cookie_provider(jar.clone())
//   .redirect(reqwest::redirect::Policy::none())   // 手动重定向
//   .timeout(Duration::from_secs(15)).connect_timeout(Duration::from_secs(10))
//   .build()

pub fn capture_peer_cert(base: &url::Url) -> Result<Vec<u8>>;
// 用 CapturingVerifier 建一次性 Client，GET base；预期 TLS 失败；返回捕获的叶子 DER（无捕获 → Network 错误）
```

流程：
- 默认 Strict。证书错误（reqwest error 链含 rustls InvalidCertificate）→ UI 弹「证书不受信任」→ `capture_peer_cert` → 展示指纹 → 用户确认 → `env.trusted_fingerprint=hex` 存 config → 重建 Pinned Client。
- 已固定指纹但校验失败 → 「指纹已变更」警告 → 重新捕获展示新旧指纹 → 用户显式确认才更新；取消则保持拒绝。
- CryptoProvider：显式 `builder_with_provider(rustls::crypto::aws_lc_rs::default_provider())`，避免多 provider feature 歧义。aws-lc-rs Windows 构建风险见 §八（spike 验证；备选 ring provider）。

### 5.6 http.rs —— OaClient（镜像参考 oaRequest）

```rust
pub struct OaClient { http: reqwest::blocking::Client, base: url::Url, pub jar: SessionJar }
pub struct OaResponse { pub status: u16, pub content_type: Option<String>, pub body: Vec<u8> }
impl OaClient {
    pub fn new(env: &Environment, jar: SessionJar, trust: TrustMode) -> Result<Self>;
    pub fn get(&self, path: &str) -> Result<OaResponse>;
    pub fn post_form(&self, path: &str, form: &[(&str, &str)]) -> Result<OaResponse>;
    pub fn get_json(&self, path: &str) -> Result<serde_json::Value>;
    pub fn post_json(&self, path: &str, form: &[(&str, &str)]) -> Result<serde_json::Value>;
    fn request(&self, method: Method, path: &str, form: Option<&[(&str, &str)]>) -> Result<OaResponse>;
}
```

`request` 语义（逐条镜像 connection.ts:52-84）：
1. 循环 ≤6 跳；每跳带 headers：`Accept: application/json, image/*, */*`、`X-Requested-With: XMLHttpRequest`、`Referer: {base}/wui/index.html`、`Origin: {base origin}`；POST 加 `Content-Type: application/x-www-form-urlencoded; charset=UTF-8`（Cookie 由 cookie_provider 自动附加）。
2. 301/302/303/307/308：Location 缺失 → RedirectMissingLocation；`Url::join` 解析后 **origin（scheme+host+port）必须等于 base origin**，否则 SsoRedirect（跨源不带 Cookie、直接拒绝）；303 或 301/302+POST → 转 GET 弃 body；307/308 保持方法与 body。
3. 401 → SessionExpired；403 → NoPermission；其他非 2xx → HttpStatus(status)。
4. 超过 6 跳 → TooManyRedirects。
5. reqwest 错误分类：is_timeout → Timeout；is_connect → Network；TLS 证书错误 → TlsUntrusted / FingerprintChanged（按当前 TrustMode 区分）；其余 → Network。
6. JSON 解析失败 → InvalidJson。
7. 日志：仅 method + path（去 query）+ status + 错误变体名；**不记录 body/headers 值**。

### 5.7 rsa.rs —— RSA 变换（镜像 har-findings §3 + 参考 login）

```rust
pub struct RsaInfo { pub rsa_pub: String, pub rsa_code: String, pub rsa_flag: String }
pub fn fetch_rsa_info(client: &OaClient) -> Result<RsaInfo>;
// GET /rsa/weaver.rsa.GetRsaInfo?ts={millis}；rsa_pub/rsa_flag 非空、rsa_code 为字符串，否则 RsaInfo
pub fn rsa_transform(value: &str, info: &RsaInfo) -> Result<String>;
// 1. spki = base64::decode(rsa_pub) → rsa::PublicKey::from_public_key_der(&spki)（失败 → RsaEncrypt）
// 2. full = format!("{value}{rsa_code}")
// 3. 按 chars 每 240 个分段（正常账号密码单段；分段路径用 2048-bit 测试密钥覆盖）
// 4. 每段 key.pkcs1v15_encrypt(seg.as_bytes()) → base64::encode → 顺序拼接
// 5. 末尾追加一次 rsa_flag（正常为 "``RSA``"）
```

- loginid 与 password **都**变换（openRSA=="1" 时）。
- 240 分段需 ≥2048-bit 密钥；1024-bit 密钥单段上限 117 字节，常规凭证远小于此。分段语义按规格字面实现（见 §十 遗留问题 2）。
- 加密失败 → RsaEncrypt（不 panic、不重试明文降级——**禁止静默降级明文**）。

### 5.8 protocol.rs —— 端点与能力判定

```rust
pub struct LoginSetting {
    pub validate_code_key: String, pub validate_type: String, pub open_rsa: String,
    pub has_validate_code: String, pub user_usb_type: String, pub show_dynamic_pwd: String,
    pub num_validate_wrong: String,
} // serde 从 loginSetting  camelCase 映射；字段缺失按 "" 处理

pub fn check_capabilities(s: &LoginSetting) -> Result<()>;      // 见下表，全部 Err(E9Error::Reject(..))
pub fn get_login_form(c: &OaClient, login_id: &str) -> Result<LoginSetting>;
// POST /api/hrm/login/getLoginForm {loginid, langid:"7"}；loginSetting 缺失 → LegacyOrInvalid；
// HTTP 404 / 非 JSON → LegacyOrInvalid（老版接口下限）
pub struct Captcha { pub bytes: Vec<u8>, pub mime: String }
pub fn fetch_captcha(c: &OaClient, key: &str) -> Result<Captcha>;
// GET /weaver/weaver.file.MakeValidateCode?seriesnum_={millis}&validateCodeKey={key}
// content-type 必须 ∈ {image/jpeg,png,gif,bmp,webp}（否则 CaptchaInvalid）；>1MiB → CaptchaTooLarge
pub enum CheckLoginResult { Success { userid: String }, Failed { msg: String, sum_wrong: String }, ExtraAuthRequired }
pub fn check_login(c: &OaClient, s: &LoginSetting, loginid_enc: &str, password_enc: &str, code: &str) -> Result<CheckLoginResult>;
pub fn remind_login(c: &OaClient) -> Result<()>;
// POST /api/hrm/login/remindLogin {logintype:"1", appid:"", service:""}
// status!="1" || isUpPswd=="true" || (passwdReminder=="1" && canpass!="1") → ForcePasswordChange
pub struct Account { pub userid: String, pub username: String, pub deptname: String }
pub fn get_account_list(c: &OaClient) -> Result<Account>;
// GET /api/hrm/login/getAccountList?__random__={millis}
// String(status)!="1" || data.userid 缺失 → SessionExpired；userid/username/deptname 全转字符串
pub fn check_logout(c: &OaClient) -> Result<()>;
// POST /api/hrm/login/checkLogout {logintype:"1", appid:"", service:""}（best-effort，参数待 E2E 核实，见 §十）
```

**check_login 表单字段（13 个，镜像参考实现；需求报告写「12」为笔误，以规格/参考实际字段为准）**：

| 字段 | 值 |
|---|---|
| islanguid | "7" |
| loginid | openRSA=1 ? rsa_transform(loginid) : 原值 |
| userpassword | openRSA=1 ? rsa_transform(password) : 原值 |
| dynamicPassword | "" |
| tokenAuthKey | "" |
| validatecode | 用户输入（无验证码时 ""） |
| validateCodeKey | setting.validate_code_key（无则 ""） |
| logintype | "1" |
| messages | "" |
| isie | "false" |
| appid | "" |
| service | "" |
| isRememberPassword | "false" |

判定顺序（镜像参考 login）：`loginstatus!="true"` → Failed（msg 截断 200）；**然后** `authUrl 存在 || qysflag==-100（数字或字符串）` → ExtraAuthRequired。

**能力边界判定表（check_capabilities + 链路各点，FR-4 全覆盖）**：

| 条件 | 判定点 | RejectReason / 错误 | 中文提示要点 |
|---|---|---|---|
| userUsbType != "0"（非空时） | get_login_form 后 | UsbKey | 需要 USB key，去 OA 原页面 |
| showDynamicPwd == "1" | 同上 | DynamicPassword | 需要动态密码，去 OA 原页面 |
| hasValidateCode=="1" && validateType!="0" | 同上 | NonImageCaptcha | 非图片验证码（滑块等），去 OA 原页面 |
| SM2-only（GetRsaInfo 404 且 openRSA=1） | fetch_rsa_info | Sm2 | 国密加密暂不支持，去 OA 原页面 |
| 跨源重定向 | http.rs | SsoRedirect | SSO 外部认证，去 OA 原页面 |
| remindLogin 三条件 | remind_login | ForcePasswordChange | 强制改密/账号状态，先去 OA 处理 |
| authUrl / qysflag==-100 | check_login | ExtraAuthRequired | 额外身份校验，去 OA 原页面 |
| isEnableEncryptedTrans=true | v1 不探测该开关；若 checkLogin 返回加密相关错误文案则原样展示 | EncryptedTrans（预留） | 传输加密暂不支持 |
| getLoginForm 404/非预期 | get_login_form | LegacyOrInvalid | 老版 E9 不支持 |
| HTTP + openRSA=="0" | prepare 返回值 | **非拒绝**：PlaintextWarning | 醒目警告「密码将明文传输」，用户确认后可继续 |

### 5.9 login.rs —— LoginEngine（护栏 + 编排）

```rust
pub struct LoginEngine {
    pub client: OaClient,
    setting: Option<LoginSetting>, pending_user: Option<String>,
    last_login: Option<std::time::Instant>, failures: u32,
    locked_until: Option<std::time::Instant>,   // D5：5 次失败 → now+10min
    plaintext_ack: bool,
}
pub enum PrepareOutcome { NoCaptcha, Captcha(Captcha), PlaintextWarning }
impl LoginEngine {
    pub fn new(client: OaClient) -> Self;
    pub fn prepare(&mut self, login_id: &str) -> Result<PrepareOutcome>;
    // jar.clear()（新会话）→ get_login_form → check_capabilities（Reject 直接抛）
    // → hasValidateCode=="1" ? fetch_captcha : 无
    // → 记录 setting/pending_user；http+openRSA=="0" → 返回 PlaintextWarning（仍需验证码时返回 Captcha 并附警告标志，见下）
    pub fn ack_plaintext(&mut self);            // 用户在警告对话框点「继续」
    pub fn submit(&mut self, login_id: &str, password: &str, code: &str) -> Result<Account>;
    pub fn verify_session(&self) -> Result<Account>;   // get_account_list
    pub fn failures(&self) -> u32;
    pub fn cooldown_remaining(&self) -> Option<std::time::Duration>;
}
```

`submit` 顺序（逐条镜像参考 login:133-165）：
1. setting 缺失 → NeedPrepare；pending_user != login_id → UserChanged。
2. locked_until 未到 → TooManyFailures{剩余秒}；距 last_login <3s → TooFrequent。
3. 空字段校验（loginid/password/需要验证码时 code）→ EmptyFields。
4. HTTP+openRSA=0 且 !plaintext_ack → PlaintextNotAcked。
5. 记录 last_login；**消费 setting（置 None，失败后必须重新 prepare）**。
6. openRSA=="1" → fetch_rsa_info + rsa_transform 双值；否则明文。
7. check_login：Failed → failures+=1（达 5 → locked_until=now+10min）→ ServerLoginFailed；ExtraAuthRequired → 同名错误。
8. remind_login → ForcePasswordChange 则抛。
9. get_account_list → Account；`String(userid) != account.userid` → 清 jar + AccountMismatch。
10. 成功：failures=0、locked_until=None、返回 Account。

`PrepareOutcome` 说明：PlaintextWarning 与 Captcha 可叠加——结构改为 `PrepareOutcome { captcha: Option<Captcha>, plaintext_warning: bool }` 更准确，实现以此为准（伪代码见 execution-plan PT-04）。

### 5.10 session.rs —— EnvSession + B+C 启动 + 登出/401

```rust
pub struct EnvSession { pub env_id: String, pub engine: LoginEngine, pub account: Option<Account>, pub busy: bool }
pub enum StartupOutcome {
    SessionValid(Account),
    AutoLoginOk(Account),
    NeedCaptcha { captcha: Captcha, plaintext_warning: bool },  // 预填账号密码，等待用户输入验证码
    NeedManualLogin { reason: String },                          // 无密码/密码错误/钥匙串无条目 → 回登录表单并显示原因
    Rejected(E9Error),                                           // 能力边界
    TlsPrompt,                                                   // 证书不受信任 → 走 TOFU 对话框后重试
    Failed(E9Error),
}
pub fn startup_check(env: &Environment, secrets: &SecretStore) -> StartupOutcome;
pub fn logout(env: &Environment, secrets: &SecretStore, session: &mut EnvSession);
pub fn on_session_expired(secrets: &SecretStore, session: &mut EnvSession);
```

**startup_check（FR-3 B+C，顺序固定）**：
1. `secrets.get(env, Cookies)` → import_json → 建 jar/Client（TrustMode 按 env.trusted_fingerprint）。
2. `get_account_list` 成功 → 持久化刷新后的 Cookie → SessionValid。
3. 无效（SessionExpired/无 Cookie 条目）→ `secrets.get(env, Password)`：
   - 无密码 → NeedManualLogin{「未保存密码，请输入」}。
   - 有密码 → engine.prepare(login_id)：Reject → Rejected；TLS 错误 → TlsPrompt；
     - 无验证码 → engine.submit(自动) → 成功 AutoLoginOk（持久化 Cookie）；ServerLoginFailed → NeedManualLogin{服务器 msg}（**不循环重试**）。
     - 有验证码 → NeedCaptcha{captcha, warning}（密码仅留在 UI 内存预填，不落盘）。
4. 网络错误 → Failed（UI 显示重试按钮）。

**logout（FR-5 + D4）**：busy 检查 → `check_logout`（best-effort，失败忽略）→ jar.clear → secrets.delete(Cookies) + secrets.delete(Password) → account=None → 回登录表单。**checkLogout 失败仍清本地**。

**on_session_expired（任意 401）**：account=None、jar.clear、secrets.delete(Cookies)、UI 回登录态（密码条目保留，预填账号密码；不自动重登，避免循环）。

### 5.11 登录状态机（UI 层）

```mermaid
stateDiagram-v2
    [*] --> Boot: 启动
    Boot --> NoEnv: 无环境
    NoEnv --> LoginForm: 创建环境
    Boot --> Checking: 有 last_active（钥匙串 Cookie）
    Checking --> Main: getAccountList 有效
    Checking --> AutoLogin: 无效且有保存密码
    Checking --> LoginForm: 无效且无密码（显示原因）
    AutoLogin --> Main: 无验证码静默成功
    AutoLogin --> CaptchaWait: 有验证码（预填账号密码）
    AutoLogin --> LoginForm: 密码错误（显示服务器 msg）
    Checking --> TlsDialog: 证书不受信任
    AutoLogin --> TlsDialog: 同上
    TlsDialog --> Checking: 用户信任（存指纹重建 Client）
    TlsDialog --> LoginForm: 取消
    LoginForm --> Preparing: 点登录（prepare）
    Preparing --> CaptchaWait: 返回验证码
    Preparing --> Submitting: 无验证码
    Preparing --> RejectNotice: 能力边界拒绝
    Preparing --> PlainDialog: HTTP+openRSA=0
    PlainDialog --> Submitting: 用户确认继续
    CaptchaWait --> Submitting: 输入验证码提交
    Submitting --> Main: 成功（账号卡片）
    Submitting --> CaptchaWait: 失败（服务器 msg + 自动刷新验证码 + 计数）
    Submitting --> Locked: 失败≥5（冷却 10min 倒计时）
    Locked --> LoginForm: 冷却结束（重建引擎）
    Main --> LoginForm: 退出登录（checkLogout+清两条钥匙串）
    Main --> LoginForm: 任意请求 401
    RejectNotice --> LoginForm: 知晓（引导去 OA 原页面）
```

### 5.12 e9-app UI 设计

**main.rs**：
```rust
fn main() {
    init_logging();                                  // tracing-subscriber fmt → {config_dir}/e9-info/logs/app.log（滚动按启动）
    let app = gpui_platform::application();          // gpui-kit re-export 等价入口（spike 钉死用法）
    app.run(|cx| {
        gpui_component::init(cx);                    // 主题/组件注册（确切 init API 以 spike 为准）
        cx.open_window(window_options(), |window, cx| cx.new(|cx| RootView::new(cx, window)));
    });
}
fn window_options() -> gpui::WindowOptions;          // 1100×720 居中，标题「E9 信息采集」，最小 900×600
pub fn font_stack() -> &'static [&'static str];      // Win:["Segoe UI","Microsoft YaHei"] mac:["PingFang SC"] Linux:["Noto Sans CJK SC"]
```
日志初始化即设脱敏过滤：core/app 只记录事件名与状态，不记录值（§5.6-7）。

**app_state.rs（RootView Entity）**：
```rust
pub struct RootView {
    config: AppConfig, secrets: SecretStore,
    sessions: HashMap<String, EnvSession>,          // 每环境独立（隔离）
    active_env: Option<String>,
    mode: Mode,                                      // Login | Main
    login_form: LoginFormState,                      // 账号/密码/验证码输入 Entity、captcha 图像、错误文案、失败计数、冷却倒计时
    dialog: Option<DialogState>,                     // TlsTrust{fp} | FingerprintChanged{old,new} | Plaintext | Reject{msg}
    keyring_banner: bool,                            // 降级横幅
}
impl RootView {
    fn new(cx, window) -> Self;                      // load config + SecretStore::probe + 触发 startup_check(active_env)
    fn run_core<F,T>(...);                           // §4.3 统一桥接
    fn on_login_clicked(cx);                         // busy 检查 → prepare → 按 PrepareOutcome 分支
    fn on_submit(cx);                                // submit → 成功进 Main / 失败刷新验证码+计数
    fn on_refresh_captcha(cx);                       // 换 seriesnum_ 重取
    fn on_logout(cx);                                // session::logout
    fn on_env_switch(id, cx);                        // 切 active → 该环境 startup_check（已有会话则直接展示）
    fn on_env_save/delete(env, cx);                  // config 增删改 + delete 时清两条钥匙串
    fn on_trust_confirm(fp, cx);                     // 存指纹 → 重建 Client → 重试原操作
    fn apply_error(e: E9Error, cx);                  // SessionExpired → on_session_expired；TlsUntrusted → 捕获+对话框；其余 → 错误文案
}
```

**login_view.rs**：环境 Select（gpui-component select）+ 服务器地址只读展示 + 账号 TextInput + 密码 TextInput（mask）+ 验证码区（RenderImage 图片 + TextInput + 「看不清？点击刷新」）+ 登录 Button（busy 时 spinner 禁用）+ 错误 Alert（服务器 msg + 「已错误 N 次」）+ 明文警告横幅 + 钥匙串降级横幅 + 「管理环境」入口。全部文案简体中文。

**env_view.rs**：环境列表（名称/地址/账号）+ 新增/编辑对话框（name/base_url/login_id 校验 validate_base_url）+ 删除确认（明示「将同时清除保存的密码与会话」）+ 切换当前环境。

**main_view.rs**：左侧 sidebar（「信息采集」占位项，禁用态 + 「后续版本」标注）+ 内容区账号卡片（用户名/部门/环境名/服务器地址/会话状态「已登录」）+ 退出登录 Button。布局用 gpui-component resizable/sidebar，为后续模块预留内容区路由枚举。

**dialogs.rs**：TLS 信任（指纹冒号分组展示 + 「信任并继续」/「取消」）；指纹变更（旧/新指纹对比 + 红色警告）；明文警告（「该服务器为 HTTP 且未启用 RSA，密码将明文传输，可能被窃听。建议改用 HTTPS。」+「仍要继续」/「取消」）；拒绝提示（中文原因 + 「请使用 OA 原登录页面」+ 可复制服务器地址）。

---

## 六、影响面与兼容性

| 模块 | 变更 | 说明 |
|---|---|---|
| 全部文件 | 新增 | 全新代码库，无存量代码修改 |
| 参考项目 e9-workflow-helper | 只读 | 不修改 |
| analysis/、01-requirement/ | 只读 | 不修改 |

兼容性：config.json 带 version 字段供后续迁移；钥匙串条目命名 `{env_id}:{kind}` 稳定；后续采集模块复用 e9-core 的 OaClient/EnvSession，无需改登录层。

---

## 七、安全设计要点（汇总）

1. 密码/Cookie 唯一持久化通道 = OS 钥匙串（每环境两条）；config.json 只存非敏感项；降级仅内存 + 横幅。
2. 日志脱敏：只记录事件/路径（去 query）/状态码/错误变体；不记录表单值、Cookie 头、响应 body。
3. TLS 默认严格（OS 信任库）；指纹固定在握手期校验；TOFU 捕获零数据外发；指纹变更必须显式重新确认。
4. HTTP+openRSA=0 醒目警告 + 显式确认才提交；RSA 失败禁止静默降级明文。
5. 护栏：3s 间隔、5 次失败冷却 10min、失败消费 challenge、userid 交叉核对、跨源重定向拒绝。
6. 真实凭证只在运行时输入；E2E 凭证不进代码/日志/fixture（fixture 全部来自 HAR 脱敏数据与构造数据）。

---

## 八、风险与应对

| 风险 | 概率 | 影响 | 应对 |
|---|---|---|---|
| GPUI executor × reqwest::blocking 互操作失败 | 中 | 高 | PT-01 spike 先行实测；失败降级「专用 tokio 线程 + channel」（D1-B）并回报修订方案 |
| GPUI 中文 IME 边缘 bug（候选窗定位 #989 等） | 中 | 高 | spike 在 Windows 实测登录表单中文输入；若阻塞：记录复现、评估 gpui-kit 版本内 workaround、回报主线程决策（不擅自换框架） |
| aws-lc-rs 在 Windows 构建失败（cmake/nasm） | 中 | 中 | spike 含 TLS 栈编译验证；备选：reqwest `rustls-no-provider` + rustls ring provider（接口不变，仅 provider 换） |
| gpui/gpui-kit pre-1.0 API 变动 | 中 | 中 | 精确钉版本（=0.3.0 / =1.1.0）+ Cargo.lock 提交；升级走独立任务 |
| checkLogout 参数规格缺口（HAR 未覆盖） | 中 | 低 | best-effort 设计（失败仍清本地）；E2E 人工核实真实参数后修正 |
| E9 同账号重复登录踢出浏览器会话 | 中 | 低 | 用户已知悉接受（参考项目长期如此）；E2E 时留意 |
| RSA 240 分段语义歧义（仅 >240 凭证触发） | 低 | 低 | 单段路径与参考实现逐字节一致；分段按规格字面实现 + 2048-bit 密钥单测；真实 >240 凭证不在 v1 场景 |
| 钥匙串运行中失效（Linux 锁屏等） | 低 | 中 | 操作级降级内存 + 一次性提示，不崩溃 |
| mac/Linux 无实机 | 高 | 中 | cargo check --target 本地验证 + CI 三端构建；实机验证明示为除外项 |

---

## 九、测试策略（TASK-04 落地，此处定规格）

| 层级 | 内容 | 数据来源 |
|---|---|---|
| 协议单测（e9-core，无 GUI） | RSA 变换（单段/分段/坏公钥）、checkLogin 13 字段与判定顺序、remindLogin 三条件、getAccountList 有效性、能力边界 9 类拒绝、3s/5 次护栏、失败消费 challenge、跨源重定向拒绝、401 清会话、Cookie 导入导出往返、明文警告判定（HTTP+openRSA=0 构造场景） | HAR fixture（analysis/probe/form.json 等脱敏数据）+ 构造响应；mock 传输层（OaClient 注入 trait 或本地 mock server，由 TASK-04 按现有体系定） |
| 集成编译 | cargo check/clamp 三端 target | CI |
| 真实 E2E（**人工门禁**） | 两台样本服务器真实登录、重启会话/自动登录、退出清条目、环境隔离、自签信任/指纹变更、中文 IME | 用户凭证运行时输入，不进代码/日志；清单见 03-code/e2e-checklist-draft.md（PT-06 产出素材） |

验收映射：需求 §7 全部 11 项 → execution-plan 各 PT acceptance + E2E 人工门禁清单（逐项对应）。

---

## 十、构建、包体积与发布

### 10.1 release profile（workspace 根 Cargo.toml）

```toml
[profile.release]
lto = "fat"
opt-level = "z"
codegen-units = 1
strip = "symbols"
# 不设 panic="abort"：GPUI 依赖 unwind 语义的崩溃恢复，稳定性优先（体积收益让位）
```

依赖体积裁剪：reqwest 关默认后只开 `blocking,cookies,json,rustls,charset,system-proxy`（去 http2/h2）；cookie_store 关 public_suffix；image 只开五种验证码格式；gpui-kit 默认 features 起步（assets  bundled 字体图标），spike 后评估裁剪。
体积目标：stripped 单文件 ≤ 30MB（估算：GPUI 渲染栈 + rustls + 组件库；**spike 实测后修正**，无官方基准）。

### 10.2 三端策略

| 平台 | 本地（Windows 开发机） | CI/实机 |
|---|---|---|
| Windows x86_64-pc-windows-msvc | cargo build --release + 实测 E2E（优先） | GitHub Actions windows-latest |
| macOS aarch64-apple-darwin | rustup target add + cargo check --target（不链接） | CI macos-latest 完整构建；实机验证需用户机器（明示除外） |
| Linux x86_64-unknown-linux-gnu | cargo check --target；完整构建用 cargo-zigbuild（可选） | CI ubuntu-latest；x11 默认，wayland 走 feature；实机除外同上 |

CI（.github/workflows/build.yml）：三端矩阵 cargo build --release + cargo clippy + 产物上传。Linux 需 gpui 系统依赖（libxcb/wayland/vulkan 等，按 gpui 文档装）。

---

## 十一、遗留问题

| # | 问题 | 状态 | 处理 |
|---|---|---|---|
| 1 | checkLogout 真实参数未在 HAR 中覆盖 | 待 E2E 核实 | best-effort 设计已容错；E2E 时抓包核对修正 |
| 2 | RSA >240 分段时 rsa_code 拼接位置（整体后分段 vs 每段追加） | 规格字面实现（整体拼接后分段） | 单段路径与参考一致；分段仅理论场景，单测锁定行为 |
| 3 | 需求报告「12 个表单字段」实为 13 | 已决策 | 以规格/参考实现 13 字段为准 |
| 4 | gpui-kit 确切 init/TextInput API 用法 | spike 钉死 | PT-01 结论写入 spike/README.md + 03-code/spike-findings-draft.md |
| 5 | mac/Linux 实机验证 | 除外项 | CI 构建通过 + 用户机器实测（验收明示） |
| 6 | isEnableEncryptedTrans 开关 | v1 不主动探测 | 服务器若强制加密会以错误文案暴露，原样展示；后续版本支持 |