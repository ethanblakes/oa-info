---
task_id: e9-login-v1
stage: TASK-02
author: 架构师
date: 2026-12-25
run_mode: manual
---

# 执行计划：e9-login-v1（parallel_tasks）

设计依据：`02-design/tech-design.md`（函数级签名与判定表）。协议权威：`analysis/har-findings.md`。
所有 PT **无依赖、files_whitelist 全局互斥、可全部并行**。PT 数量 6 ≤ max_parallel_sub_developers（默认 6）。

**编排说明（非依赖声明）**：
- 建议 developer **最先派发 PT-01（spike，风险先行）**：GPUI×reqwest 互操作与中文 IME 是最大技术风险；PT-01 若失败须回报主线程修订方案（降级路径见 tech-design D1-B），其余 PT 产物不受文件级影响。
- PT-02 的 `lib.rs` 按设计声明全部 9 个模块；`cargo check` 级验收为**集成门禁**，由 developer 在全部 PT 合并后统一执行并记入 change-report。各 PT 的「独立验收」项不依赖其他 PT 产物。
- 本应用不新增对外 HTTP API → 无 api-docs.md 子任务（state decisions 已记录）。
- 测试文件归 TASK-04；PT-06 只在 `03-code/` 准备 fixture 素材与 E2E 清单草稿（`*-source.md` / `*-draft.md`）。

```yaml
task_slug: e9-login-v1
parallel_tasks:
  - id: PT-01
    title: 原型 spike：验证 GPUI×reqwest::blocking 互操作、中文 IME、验证码渲染、keyring 与 TLS 栈（Windows 实测）
    files_whitelist:
      - "E:/WorkSpace/Rust/e9-info/spike/Cargo.toml"
      - "E:/WorkSpace/Rust/e9-info/spike/src/main.rs"
      - "E:/WorkSpace/Rust/e9-info/spike/README.md"
      - "E:/WorkSpace/Rust/e9-info/artifacts/e9-login-v1/03-code/spike-findings-draft.md"
    pseudocode: |
      1. 建独立 spike crate：Cargo.toml 含空 [workspace] 脱离主 workspace；
         deps: gpui-kit =1.1.0（default features）、reqwest 0.13.5（blocking,cookies,json,rustls）、
         keyring 4.2、image 0.25（jpeg/png）、base64、sha2、rustls 0.23、rustls-platform-verifier 0.7
      2. gpui_platform::application().run → 开窗口，放 gpui-component TextInput（账号/密码各一）；
         手动清单：微软拼音输入中文，记录候选窗定位/组合串行为（通过/失败+现象）
      3. 按钮触发 cx.spawn → cx.background_executor().spawn(async move { reqwest::blocking Client
         POST https://oai.zmc.link/api/hrm/login/getLoginForm {loginid:"spike_probe",langid:"7"} })
         → 结果回前台 this.update 更新标签（验证 D1 互操作路径；只读探测，不用真实凭证）
      4. 同路径 GET MakeValidateCode（seriesnum_=时间戳）取 JPEG → image 解码 → gpui RenderImage 渲染；
         点击刷新换 seriesnum_ 重取（验证像素格式与刷新链路）
      5. keyring::Entry::new("e9-info","__probe__") set/get/delete 往返；记录 Windows 凭据管理器行为
      6. 构建 rustls PinnedVerifier 骨架（aws_lc_rs provider + platform-verifier inner），
         use_preconfigured_tls 注入 reqwest，严格 GET https://oai.zmc.link 验证证书校验与编译
      7. cargo build --release 实测 stripped 体积；全部结论（钉死的 API 用法/版本/体积/失败证据）
         写入 spike/README.md 与 03-code/spike-findings-draft.md
      8. 任一验证失败：记录可复现证据并回报阻塞，不擅自更换框架或静默绕过
    acceptance:
      - "spike 在 Windows cargo build --release 成功（含 aws-lc-rs/rustls 栈编译；失败则记录 ring 降级验证结果）"
      - "reqwest::blocking 在 background_executor 内完成请求并回前台更新 UI（有运行证据）"
      - "验证码 JPEG 成功渲染且点击刷新可换图"
      - "中文 IME 在 TextInput 实测有明确结论（通过/失败+现象记录）"
      - "keyring 写/读/删往返成功（Windows 凭据管理器可见条目）"
      - "spike/README.md 与 spike-findings-draft.md 非空，含钉死的 init/TextInput/RenderImage API 用法、版本与 stripped 体积实测"
      - "失败项均有可复现证据与阻塞回报（无静默换框架）"

  - id: PT-02
    title: workspace 骨架 + e9-core 基础层（错误/配置/钥匙串/Cookie jar）
    files_whitelist:
      - "E:/WorkSpace/Rust/e9-info/Cargo.toml"
      - "E:/WorkSpace/Rust/e9-info/rust-toolchain.toml"
      - "E:/WorkSpace/Rust/e9-info/.gitignore"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/Cargo.toml"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/lib.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/error.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/config.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/secrets.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/cookies.rs"
    pseudocode: |
      1. 根 Cargo.toml：workspace members=["crates/e9-core","crates/e9-app"]；
         [profile.release] lto="fat", opt-level="z", codegen-units=1, strip="symbols"（不设 panic=abort）
      2. rust-toolchain.toml 钉 stable（≥1.88）；.gitignore 排除 target/
      3. e9-core/Cargo.toml：reqwest 0.13.5（default-features=false, blocking/cookies/json/rustls/charset/system-proxy）、
         rsa 0.10（pkcs1v15,getrandom）、keyring 4.2、cookie_store 0.22（default-features=false, serde_json）、
         rustls 0.23（aws-lc-rs）、rustls-platform-verifier 0.7、image 0.25（jpeg,png,gif,bmp,webp）、
         base64 0.23、sha2 0.11、thiserror 2、serde+serde_json、dirs 7、url 2、uuid 1（v4）、tracing
      4. lib.rs：声明 error/config/secrets/cookies/tls/http/rsa/protocol/login/session 九模块 + re-export
      5. error.rs：E9Error 全变体 + RejectReason，Display 按 tech-design §5.1 中文表（可操作、告知下一步）
      6. config.rs：AppConfig{version,environments,last_active}/Environment{id,name,base_url,login_id,trusted_fingerprint}；
         load（缺失→默认；损坏→备份重建）/save（临时文件+rename 原子写）/validate_base_url（仅 http/https，禁 userinfo/query/hash）
      7. secrets.rs：SecretStore::probe()（写读删探针，失败→MemoryOnly）；get/set/delete(env_id,kind)；
         keyring service="e9-info" user="{env_id}:password|:cookies"；NoEntry→None；零凭证日志
      8. cookies.rs：SessionJar(Arc<RwLock<cookie_store::CookieStore>>) 实现 reqwest::cookie::CookieStore
         （cookies/set_cookies）；export_json/import_json（失败→空 jar）/clear
    acceptance:
      - "文件齐全，公共签名与 tech-design §5.1-5.4 一致；rustfmt 通过"
      - "config.rs 结构体无任何密码/Cookie 字段；save 为原子写；base_url 校验拒绝 userinfo/query/hash/非 http(s)"
      - "secrets.rs 每环境两条独立条目；probe 失败降级 MemoryOnly 且 is_persistent()=false；全模块无凭证日志"
      - "SessionJar export_json→import_json 往返保留 Cookie（含 HttpOnly）；import 失败得空 jar 不 panic"
      - "E9Error 全部 Display 为简体中文可操作文案；ServerLoginFailed msg 截断 200 字符"
      - "集成门禁：PT-03/04/05 合并后 cargo check --workspace 与 cargo clippy 通过（developer 统一执行记录）"

  - id: PT-03
    title: e9-core 传输与协议层（TLS 指纹/HTTP 客户端/RSA 变换/六端点与能力判定）
    files_whitelist:
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/tls.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/http.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/rsa.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/protocol.rs"
    pseudocode: |
      1. tls.rs：sha256_fingerprint/format_fingerprint；PinnedVerifier{inner=platform-verifier, pinned}
         verify_server_cert：有 pin→比对叶子 SHA-256（不等拒绝，含 CA 有效但指纹变）；无 pin→委托 inner 严格
      2. tls.rs：CapturingVerifier 记录叶子 DER 后一律 Err（握手期捕获，零应用数据外发）；
         build_client：builder_with_provider(aws_lc_rs) + dangerous verifier + cookie_provider + Policy::none()
         + timeout 15s/connect 10s；capture_peer_cert(base) 一次性探针
      3. http.rs：OaClient::request 手动重定向 ≤6 跳；headers X-Requested-With/Referer={base}/wui/index.html/
         Origin/Content-Type(form)；Location 缺失→RedirectMissingLocation；跨 origin→SsoRedirect；
         303 或 301/302+POST→GET 弃 body，307/308 保持；401→SessionExpired，403→NoPermission，非 2xx→HttpStatus
      4. http.rs：reqwest 错误分类 Timeout/Network/TlsUntrusted/FingerprintChanged；JSON 失败→InvalidJson；
         日志仅 method+path(去 query)+status+错误变体，禁 body/Cookie/表单值
      5. rsa.rs：fetch_rsa_info GET /rsa/weaver.rsa.GetRsaInfo?ts=（字段缺失→RsaInfo）；
         rsa_transform：base64_decode(rsa_pub)→PublicKey::from_public_key_der→full=value+rsa_code→
         chars 240 分段→各段 pkcs1v15_encrypt→base64 拼接→末尾追加一次 rsa_flag；失败→RsaEncrypt（禁明文降级）
      6. protocol.rs：get_login_form POST {loginid,langid:"7"}（loginSetting 缺失/404/非 JSON→LegacyOrInvalid）；
         check_capabilities 九类拒绝表（USB/动态密码/非图片验证码/SM2/SSO/强制改密/额外校验/传输加密/老版）
      7. protocol.rs：fetch_captcha（seriesnum_+validateCodeKey，mime 白名单，≤1MiB）；
         check_login 13 字段按规格表，loginstatus 判定先于 authUrl/qysflag==-100；
         remind_login 三条件→ForcePasswordChange；get_account_list status=="1"&&data.userid→Account 否则 SessionExpired；
         check_logout POST {logintype:"1",appid:"",service:""} best-effort
    acceptance:
      - "重定向语义逐条镜像参考实现：≤6 跳、跨源拒绝且不带 Cookie、303/301/302-POST→GET、307/308 保持方法体"
      - "401→SessionExpired、403→NoPermission、超时/连接/TLS 错误分类正确"
      - "RSA 单段输出与参考语义逐字节等价 base64(PKCS1v15(value+rsa_code))+rsa_flag；openRSA=1 时 loginid/password 双变换；加密失败不降级明文"
      - "check_login 表单 13 字段与 tech-design §5.8 表一致；判定顺序 loginstatus→authUrl/qysflag"
      - "check_capabilities 覆盖全部 9 类拒绝；HTTP+openRSA=0 产生警告而非拒绝"
      - "TLS 默认严格；已固定指纹不匹配在握手期拒绝；TOFU 捕获不发送应用数据；指纹变更错误可区分"
      - "日志无 body/Cookie/表单值；OaClient 传输层可注入 mock（供 TASK-04 fixture 单测）"
      - "集成门禁：cargo check -p e9-core 通过（PT-02/04 就位后）"

  - id: PT-04
    title: e9-core 登录编排（LoginEngine 护栏 + B+C 启动 + 登出/401）
    files_whitelist:
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/login.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/session.rs"
    pseudocode: |
      1. login.rs LoginEngine{client,setting,pending_user,last_login,failures,locked_until,plaintext_ack}；
         prepare：jar.clear→get_login_form→check_capabilities→hasValidateCode?fetch_captcha；
         返回 PrepareOutcome{captcha:Option<Captcha>, plaintext_warning:bool}（http+openRSA=0 置警告）
      2. submit 守卫顺序：NeedPrepare→UserChanged→locked_until 未到 TooManyFailures{剩余秒}→
         距 last_login<3s TooFrequent→空字段 EmptyFields→明文未确认 PlaintextNotAcked
      3. submit：记录 last_login→消费 setting（置 None）→openRSA=1 双值 rsa_transform→check_login；
         Failed→failures+=1（达 5→locked_until=now+10min）→ServerLoginFailed；ExtraAuthRequired 同名抛
      4. submit 续：remind_login→get_account_list→String(userid)!=account.userid→清 jar+AccountMismatch；
         成功 failures=0/locked_until=None/返回 Account
      5. session.rs startup_check（B+C）：钥匙串 Cookie→import→get_account_list 有效→SessionValid（刷新持久化）；
         无效→取密码：无→NeedManualLogin{原因}；有→prepare：Reject→Rejected/TLS→TlsPrompt；
         无验证码→submit 静默（AutoLoginOk）；有验证码→NeedCaptcha{captcha,warning}；密码错误→NeedManualLogin{服务器 msg}（不循环重试）
      6. session.rs logout：busy 检查→check_logout best-effort（失败忽略）→jar.clear→
         secrets.delete(Cookies)+delete(Password)→account=None；checkLogout 失败仍清本地
      7. session.rs on_session_expired：account=None+jar.clear+delete(Cookies)；保留密码预填，不自动重登
      8. 冷却结束重建引擎（failures 归零）；成功登录立即归零；每环境独立 EnvSession/busy
    acceptance:
      - "submit 守卫顺序与 tech-design §5.9 一致；失败后 setting 被消费（再提交→NeedPrepare）"
      - "3s 间隔与 5 次失败冷却 10min 生效；成功归零；冷却结束重建引擎；冷却剩余秒数可查询"
      - "startup_check 覆盖 B+C 全分支：会话有效/无验证码静默/有验证码等待/无密码回表单/密码错误不循环重试"
      - "logout 调 checkLogout 且失败仍清本地；删除钥匙串两条条目（密码+Cookie）"
      - "401 处理清 account/jar/Cookie 条目，保留密码预填且不自动重登"
      - "userid 交叉核对不一致→清 jar+AccountMismatch；PlaintextWarning 与 Captcha 可叠加"
      - "每环境独立引擎与 jar（会话隔离）；busy 防重入"
      - "集成门禁：cargo check -p e9-core 通过（PT-02/03 就位后）"

  - id: PT-05
    title: e9-app GPUI 界面（入口/RootView 桥接/登录表单/环境管理/主骨架/对话框）
    files_whitelist:
      - "E:/WorkSpace/Rust/e9-info/crates/e9-app/Cargo.toml"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-app/src/main.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-app/src/app_state.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-app/src/ui/mod.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-app/src/ui/login_view.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-app/src/ui/env_view.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-app/src/ui/main_view.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-app/src/ui/dialogs.rs"
    pseudocode: |
      1. Cargo.toml：bin e9-info；deps e9-core(path)、gpui-kit =1.1.0、image、tracing-subscriber；
         main.rs：init_logging（{config_dir}/e9-info/logs/，脱敏）→gpui_platform::application().run→
         gpui_component::init（用法按 PT-01 spike 结论）→open_window 1100×720 标题「E9 信息采集」
      2. 字体栈按 OS：Win Segoe UI+Microsoft YaHei / mac PingFang SC / Linux Noto Sans CJK SC
      3. app_state.rs RootView{config,secrets,sessions:HashMap<env_id,EnvSession>,active_env,mode,login_form,dialog,keyring_banner}；
         run_core 统一桥接：cx.spawn→background_executor().spawn(同步 core)→this.update→cx.notify；
         每环境 busy 防重入；启动触发 startup_check(last_active)
      4. login_view：环境 Select+地址展示+账号 TextInput+密码 mask+验证码 RenderImage（点击刷新换 seriesnum_）
         +验证码输入+登录 Button（busy spinner）+错误 Alert（服务器 msg+已错误 N 次+冷却倒计时）
         +明文警告横幅+钥匙串降级横幅+管理环境入口
      5. env_view：列表+新增/编辑对话框（validate_base_url 校验）+删除确认（明示清凭证）+切换；
         切换→该环境 startup_check 或展示已有会话；删除→config 移除+清两条钥匙串
      6. main_view：sidebar 采集占位（禁用+「后续版本」）+账号卡片（用户名/部门/环境名/地址/会话状态）+退出按钮；
         退出→session::logout→回登录表单
      7. dialogs：TLS 信任（指纹展示+确认/取消→存指纹重建 Client 重试）/指纹变更（新旧对比红色警告）/
         明文警告（确认才提交）/拒绝提示（中文原因+引导 OA 原页面+可复制地址）
      8. apply_error：SessionExpired→on_session_expired 回登录态；TlsUntrusted→capture+对话框；
         状态机按 tech-design §5.11；全部文案简体中文
    acceptance:
      - "UI 全部简体中文；登录 langid=7（经 core）；Windows cargo build --release 成功（集成门禁）"
      - "登录表单要素齐全：环境选择/账号/密码掩码/验证码图+刷新/错误文案含服务器 msg 与失败计数/明文警告/降级横幅"
      - "主骨架：侧边栏占位+账号卡片（用户名/部门/环境名/地址/状态）+退出登录"
      - "环境增删改+切换可用；删除有确认且清钥匙串；各环境会话隔离（独立 jar/引擎）"
      - "四类对话框齐全（TLS 信任/指纹变更/明文警告/拒绝提示），拒绝项均有中文提示并引导 OA 原页面"
      - "所有 core 调用经 run_core 后台执行，UI 不阻塞；busy 防重入；验证码错误/密码错误后自动刷新验证码"
      - "401→回登录态；退出登录→回登录态；重启按 B+C 分流（有效直接进入/自动登录/验证码等待）"
      - "中文 IME 在登录表单可用（采纳 PT-01 结论，Windows 实测；失败则记录阻塞）"
      - "UI 层无凭证落盘/日志路径；密码仅内存预填"

  - id: PT-06
    title: 工程化与测试素材（README/三端 CI/HAR fixture 素材/E2E 人工门禁清单草稿）
    files_whitelist:
      - "E:/WorkSpace/Rust/e9-info/README.md"
      - "E:/WorkSpace/Rust/e9-info/.github/workflows/build.yml"
      - "E:/WorkSpace/Rust/e9-info/artifacts/e9-login-v1/03-code/fixtures-source.md"
      - "E:/WorkSpace/Rust/e9-info/artifacts/e9-login-v1/03-code/e2e-checklist-draft.md"
    pseudocode: |
      1. README.md：项目简介/构建运行（Windows 优先实测）/三端命令（mac/linux cargo check --target + CI 完整构建）/
         Linux x11 默认与 wayland feature/钥匙串降级说明/安全约定（凭证不进日志）
      2. .github/workflows/build.yml：windows/macos/ubuntu 矩阵 cargo build --release + clippy + 产物上传；
         Linux 安装 gpui 系统依赖（libxcb/wayland/vulkan 等）；rustup target 与缓存
      3. fixtures-source.md：从 analysis/probe/form.json 与 har-findings 整理脱敏 fixture 素材——
         loginSetting 各变体（openRSA 0/1、验证码开/关、USB/动态密码/滑块拒绝项）、checkLogin 成功/失败/authUrl/qysflag、
         remindLogin 三条件变体、getAccountList 有效/无效、GetRsaInfo 样例；每项标注来源与用途；不含真实凭证/Cookie 值
      4. e2e-checklist-draft.md：需求 §7 全部 11 项逐条展开为操作步骤+预期结果；
         标注「人工门禁」（两台样本服务器真实登录/重启/退出/环境隔离/自签信任/IME）与「单测覆盖」归属；
         凭证规则：运行时输入、不进代码/日志/fixture；同账号踢出浏览器会话的观察提示
      5. 素材只写 03-code/（*-source.md/*-draft.md），不写 04-e2e/05-knowledge 正式目录
    acceptance:
      - "README 含三端构建命令、Windows 实测与 mac/Linux 实机除外项明示、wayland feature 说明"
      - "CI yml 三端矩阵 build+clippy+产物上传，Linux 系统依赖清单完整（语法可解析）"
      - "fixtures-source.md 覆盖 TASK-04 所需全部场景（RSA 变换/响应解析/9 类拒绝/护栏/明文警告构造），逐项标来源，无真实凭证"
      - "e2e-checklist-draft.md 覆盖需求 §7 全部 11 项，每项标注人工门禁/单测归属与凭证处理规则"
      - "产物仅落 03-code/，未写入 04-e2e/ 或 05-knowledge/"
```

## 需求 §7 验收覆盖映射

| §7 验收项 | 承接 PT（实现） | 验证方式 |
|---|---|---|
| oai.zmc.link 真实登录（openRSA=0+验证码） | PT-03/04/05 | E2E 人工门禁（PT-06 清单 #1） |
| 47.102.252.167 真实登录（openRSA=1）+明文警告构造场景 | PT-03（rsa）/04（警告）/05 | E2E #2 + TASK-04 单测（警告判定构造场景） |
| 验证码/密码错误显示+刷新+护栏 | PT-04/05 | TASK-04 单测 + E2E #3 |
| 重启会话验证/自动登录/验证码等待 | PT-04/05 | E2E #4 |
| 退出清 Cookie（含钥匙串）再启动回登录态 | PT-04/05 | E2E #5 |
| 环境增删改+切换+会话隔离 | PT-02/04/05 | TASK-04 单测 + E2E #6 |
| 自签拒连/信任放行/指纹变更警告 | PT-03/05 | TASK-04 单测 + E2E #7 |
| 能力边界拒绝中文提示 | PT-03/05 | TASK-04 单测（判定逻辑全覆盖）+ E2E #8 |
| 密码/Cookie 不进明文文件与日志 | PT-02/03/05 | CODE-REVIEW + E2E #9（文件/日志检查） |
| Windows 实测 + mac/Linux 交叉编译 | PT-06（CI）/全部 | Windows 实测 + CI 构建（实机除外项明示）E2E #10 |
| 中文 IME 登录表单实测 | PT-01（spike）/05 | Windows 实测 E2E #11 |

## 自检结果（architect Step 5.3）

- Step A：6 个 PT 的 files_whitelist 共 31 条路径，全局互斥（无重复，脚本校验通过）。
- Step B：PT 数量 6 ≤ max_parallel_sub_developers（默认 6）。
- Step C：各 PT pseudocode 均 ≥5 行（脚本实测行数：16/15/19/16/18/11）。
- Step D：本需求不新增/修改对外 HTTP API（纯客户端），api-docs PT 不适用（state decisions 已记录）。
- Step E：TASK-03 各 PT 产物未指向 04-e2e/ 或 05-knowledge/；测试素材均在 03-code/（*-draft.md/*-source.md）。