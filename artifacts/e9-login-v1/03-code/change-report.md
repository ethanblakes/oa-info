---
task_id: e9-login-v1
stage: TASK-03
author: 开发工程师
date: 2026-12-25
run_mode: manual
---

# 变更报告：e9-login-v1（TASK-03 代码实现）

实现依据：`02-design/tech-design.md`（函数级权威）+ `02-design/execution-plan.md`（6 PT）。
协议权威：`analysis/har-findings.md`；参考语义镜像 `e9-workflow-helper/lib/oa/connection.ts`（只读）。
全新代码库，无存量代码修改；未 git commit/push（用户未要求，工作树保留）。

## 一、并行任务摘要

| PT | 标题 | 执行方式 | 结果 |
|---|---|---|---|
| PT-01 | spike 风险门禁（GPUI x reqwest / IME / 验证码 / keyring / TLS / 体积） | 主 developer 亲自执行（风险门禁需第一手证据） | **通过**（IME 输入为人工项） |
| PT-02 | workspace 骨架 + e9-core 基础层 | sub-developer 并行 | 完成 |
| PT-03 | e9-core 传输与协议层 | sub-developer 并行 | 完成 |
| PT-04 | e9-core 登录编排 | sub-developer 并行 | 完成 |
| PT-05 | e9-app GPUI 界面 | sub-developer（spike API 钉死后派发） | 完成 |
| PT-06 | 工程化与测试素材 | sub-developer 并行 | 完成 |

派发顺序：PT-01 spike 先行（风险门禁）→ PT-02/PT-06 并行 → PT-03/PT-04 并行 → PT-05（采纳 spike 钉死 API）。
files_whitelist 互斥校验：31 条路径全局无重复、无 04-e2e/05-knowledge 越界（脚本校验通过）；PT 数 6 ≤ 6。

## 二、spike 门禁结论（PT-01，详见 spike/README.md + 03-code/spike-findings-draft.md）

**结论：通过，无需降级**（D1-B 专用 tokio 线程 / ring provider 均未触发）。

- D1 互操作 PASS：reqwest::blocking 在 GPUI BackgroundExecutor 完成请求并回前台更新 UI（运行证据 stdout + 截图）。
- 验证码 JPEG 渲染 + 刷新 PASS：112x38 JPEG 渲染可见，两次取图 id 0→1 / 字节 2427→2431。
- keyring 写/读/删往返 PASS（Windows 凭据管理器，锁屏下亦成功）。
- rustls/aws-lc-rs TLS 栈编译 + 严格校验 PASS：Windows 需 NASM，本机无 → `AWS_LC_SYS_PREBUILT_NASM=1` 成功，**无需 ring 降级**。
- TOFU 捕获探针 PASS：握手期捕获叶子证书即中止，零应用数据外发。
- 中文渲染 PASS（OS DirectWrite 回退，无需显式字体栈）。
- **中文 IME 输入：人工验证项（未测）**——验证时会话锁屏无法自动输入；需用户交互运行 spike/主应用，微软拼音输入中文观察候选窗/组合串（E2E #11）。
- release stripped 体积：spike **15.3 MiB** / 主应用 **16.0 MiB**（远低于 30MB 目标）。
- 探测只读无凭证（getLoginForm 占位账号 spike_probe，未提交任何密码）。
- 证据：`03-code/spike-evidence.png`（spike 窗口）、`03-code/app-startup-evidence.png`（主应用启动）。

## 三、变更文件清单（34 个代码/工程文件 + 阶段产物）

全部在各 PT files_whitelist 并集内；Cargo.lock（根 + spike）为工具生成的预期钉版本产物。

| 文件 | PT | 类型 |
|---|---|---|
| Cargo.toml / rust-toolchain.toml / .gitignore | PT-02 | CREATE |
| crates/e9-core/Cargo.toml | PT-02 | CREATE（集成时移除未用 image/uuid 依赖，见偏差 7） |
| crates/e9-core/src/{lib,error,config,secrets,cookies}.rs | PT-02 | CREATE |
| crates/e9-core/src/{tls,http,rsa,protocol}.rs | PT-03 | CREATE |
| crates/e9-core/src/{login,session}.rs | PT-04 | CREATE |
| crates/e9-app/Cargo.toml | PT-05 | CREATE（主 developer 脚手架 + PT-05 完善 dirs/uuid） |
| crates/e9-app/src/{main,app_state}.rs | PT-05 | CREATE |
| crates/e9-app/src/ui/{mod,login_view,env_view,main_view,dialogs}.rs | PT-05 | CREATE |
| spike/{Cargo.toml,src/main.rs,README.md} | PT-01 | CREATE |
| README.md / .github/workflows/build.yml | PT-06 | CREATE |
| Cargo.lock / spike/Cargo.lock | 工具 | 生成（钉版本） |
| artifacts/.../03-code/{spike-findings-draft,fixtures-source,e2e-checklist-draft}.md | PT-01/06 | CREATE（阶段素材） |
| artifacts/.../03-code/{spike-evidence,app-startup-evidence}.png | 主 developer | 阶段证据截图 |

越界检查：`find` 枚举全部落盘文件，与 whitelist 并集逐一比对——**无越界修改**；
未写入 04-e2e/ 或 05-knowledge/；analysis/、01-requirement/、02-design/、参考项目均未改动。

## 四、方案映射

| tech-design | 实现文件 | 关键保真点 |
|---|---|---|
| §5.1 错误中文表 | error.rs | 30 变体 + 9 RejectReason，Display 逐条中文可操作；msg 构造+Display 双重截断 200 字符 |
| §5.2 配置 | config.rs | 无凭证字段；原子写（tmp+sync_all+rename）；损坏备份重建；base_url 校验 |
| §5.3 钥匙串 | secrets.rs | probe 降级 MemoryOnly；每环境两条；NoEntry→None；运行中失败降级内存；零凭证日志 |
| §5.4 Cookie jar | cookies.rs | reqwest CookieStore 实现；export 含 HttpOnly/会话级全量；import 失败空 jar |
| §5.5 TLS | tls.rs | PinnedVerifier 握手期指纹校验；CapturingVerifier TOFU 零外发；aws-lc-rs 显式 provider |
| §5.6 HTTP | http.rs | ≤6 跳仅同源；303/301/302-POST→GET、307/308 保持；401/403 语义；错误分类；日志脱敏 |
| §5.7 RSA | rsa.rs | base64(PKCS1v15(值+rsa_code))+rsa_flag；240 chars 分段；失败禁明文降级；404→SM2 |
| §5.8 协议 | protocol.rs | checkLogin 13 字段；判定顺序 loginstatus→authUrl/qysflag；remindLogin 三条件；能力判定 |
| §5.9 登录引擎 | login.rs | 守卫链 6 步；setting 一次性消费；3s/5 次→10min；userid 交叉核对；PrepareOutcome struct |
| §5.10 会话 | session.rs | B+C 启动全分支；logout 清两条钥匙串（D4）；401 保留密码不自动重登 |
| §5.11/5.12 UI | app_state.rs + ui/* | run_env_core 桥接；busy 防重入；状态机；四类对话框；全简体中文 |
| §10 构建 | Cargo.toml + CI | lto=fat/opt-z/strip；三端矩阵 CI |

## 五、Acceptance 验证结果

验证方式标注：**运行**=本机实测；**静态**=逐行代码审查对照规格/参考；**not-run**=留待 TASK-04 单测或 E2E 人工门禁（静态检查不计为集成/E2E 通过）。
2026-12-25 CR-001 修复轮已复核受影响项（PT-02/03/04 集成门禁 + PT-05 四项），见 §十.5。

### PT-01（7 项）

| Acceptance 项 | 结果 | 说明 |
|---|---|---|
| Windows cargo build --release 成功（aws-lc-rs/rustls 栈） | PASS | 运行；spike release 15.3MiB；NASM 经 AWS_LC_SYS_PREBUILT_NASM=1；无需 ring 降级 |
| blocking 在 background_executor 完成请求并回前台更新 UI | PASS | 运行；getLoginForm HTTP 200 回前台标签更新 |
| 验证码 JPEG 渲染且点击刷新换图 | PASS | 运行；自动模式两次取图 id/字节变化 + 截图可见图片 |
| 中文 IME 在 TextInput 实测有明确结论 | **not-run（人工门禁）** | 会话锁屏无法自动输入；已做到可运行（交互模式），步骤见 spike/README；E2E #11 |
| keyring 写/读/删往返成功 | PASS | 运行；Windows 凭据管理器 |
| README + findings-draft 非空含钉死 API/版本/体积 | PASS | 两文件完整 |
| 失败项有可复现证据与阻塞回报（无静默换框架） | PASS | 无失败项；唯一未测项（IME）如实标注人工 |

### PT-02（6 项）

| Acceptance 项 | 结果 | 说明 |
|---|---|---|
| 文件齐全、签名与 §5.1-5.4 一致、rustfmt 通过 | PASS | 静态 + rustfmt --check 全过 |
| config 无密码/Cookie 字段；save 原子写；base_url 拒绝 userinfo/query/hash/非 http(s) | PASS | 静态逐条核对 |
| secrets 每环境两条；probe 失败降级 MemoryOnly 且 is_persistent()=false；无凭证日志 | PASS | 静态；keyring 运行时往返经 spike 验证 |
| SessionJar export→import 往返保留 Cookie（含 HttpOnly）；import 失败空 jar 不 panic | PASS（静态）/ not-run（运行时往返） | 静态：save_incl_expired_and_nonpersistent 含全量、load 跳过期、失败 Ok(空 jar)；运行时往返单测归 TASK-04 |
| E9Error 全 Display 简体中文可操作；ServerLoginFailed msg 截断 200 | PASS | 静态逐条 + 双重截断 |
| 集成门禁 cargo check --workspace + clippy | PASS | 运行（全部合并后统一执行，见 §六） |

### PT-03（8 项）

| Acceptance 项 | 结果 | 说明 |
|---|---|---|
| 重定向语义逐条镜像（≤6 跳/跨源拒绝不带 Cookie/303/301/302-POST→GET/307/308 保持） | PASS（静态镜像） | 逐行对照 connection.ts:52-84；运行时重定向单测归 TASK-04 |
| 401→SessionExpired、403→NoPermission、超时/连接/TLS 错误分类 | PASS（静态） | 错误链 walker 查 rustls InvalidCertificate（含 io::Error::get_ref）；运行时分类单测归 TASK-04 |
| RSA 单段输出与参考逐字节等价；openRSA=1 双变换；失败不降级明文 | PASS（静态镜像）/ not-run（逐字节等价） | 双变换在 login.rs submit；逐字节等价需测试密钥单测（TASK-04） |
| check_login 13 字段与 §5.8 表一致；判定顺序 loginstatus→authUrl/qysflag | PASS | 静态逐字段核对（13 字段全列） |
| check_capabilities 覆盖 9 类拒绝；HTTP+openRSA=0 警告而非拒绝 | PASS | 静态：7 类落位本层 + EncryptedTrans 预留（v1 不探测）+ 警告归 PT-04；判定逻辑全覆盖单测归 TASK-04 |
| TLS 默认严格；pin 不匹配握手期拒绝；TOFU 零应用数据；指纹变更可区分 | PASS | 静态 + spike 运行（严格 HTTPS 200 / TOFU 捕获中止）；pin 不匹配场景单测归 TASK-04 |
| 日志无 body/Cookie/表单值；传输层可注入 mock | PASS | 静态：日志仅 method/path 去 query/status/变体名；with_client 注入点就位 |
| 集成门禁 cargo check -p e9-core | PASS | 运行 |

### PT-04（8 项）

| Acceptance 项 | 结果 | 说明 |
|---|---|---|
| submit 守卫顺序与 §5.9 一致；失败后 setting 消费（再提交→NeedPrepare） | PASS | 静态：6 步守卫 + take() 消费在网络请求前 |
| 3s 间隔与 5 次失败冷却 10min；成功归零；冷却结束重建；剩余秒可查询 | PASS（静态） | 运行时护栏单测归 TASK-04 |
| startup_check 覆盖 B+C 全分支 | PASS（静态） | 会话有效/无验证码静默/有验证码等待/无密码回表单/密码错误不循环重试全落位 |
| logout 调 checkLogout 且失败仍清本地；删两条钥匙串 | PASS（静态） | best-effort + 无条件清本地 + 两条尽力删除 |
| 401 清 account/jar/Cookie 条目，保留密码预填不自动重登 | PASS（静态） | on_session_expired |
| userid 不一致→清 jar+AccountMismatch；PlaintextWarning 与 Captcha 可叠加 | PASS（静态） | PrepareOutcome struct 叠加 |
| 每环境独立引擎与 jar；busy 防重入 | PASS（静态） | 独立实例化；busy 由 UI busy_envs 门卫（语义等价，见偏差 15） |
| 集成门禁 cargo check -p e9-core | PASS | 运行 |

### PT-05（9 项）

| Acceptance 项 | 结果 | 说明 |
|---|---|---|
| UI 全简体中文；langid=7 经 core；Windows release 构建 | PASS | 静态 + 运行（release 16.0MiB 构建成功 + 启动冒烟截图中文正常） |
| 登录表单要素齐全 | PASS | 静态：环境选择/账号/密码掩码/验证码图+刷新/错误含服务器 msg+失败计数/明文警告/降级横幅 |
| 主骨架（侧边栏占位+账号卡片五要素+退出） | PASS | 静态 |
| 环境增删改+切换；删除确认清钥匙串；会话隔离 | PASS（静态）/ not-run（运行时） | 运行时交互归 E2E #6 |
| 四类对话框齐全；拒绝项中文+引导 OA 原页面 | PASS | 静态：TLS 信任/指纹变更/明文警告/拒绝提示 + 删除确认 |
| core 调用经 run_core 后台；busy 防重入；错误后自动刷新验证码 | PASS（静态） | run_env_core 统一桥接；失败刷新（冷却/对话框/401/TLS/拒绝类不叠加） |
| 401→回登录态；退出→回登录态；重启 B+C 分流 | PASS（静态）/ not-run（运行时） | 运行时归 E2E #4/#5 |
| 中文 IME 登录表单可用 | **not-run（人工门禁）** | 采纳 PT-01 结论；E2E #11 |
| UI 层无凭证落盘/日志；密码仅内存预填 | PASS | 静态：UI 仅 3 处事件日志；密码链路钥匙串→内存→submit；持久化仅 secrets.set |

### PT-06（5 项）

| Acceptance 项 | 结果 | 说明 |
|---|---|---|
| README 含三端命令、Windows 实测与 mac/Linux 除外明示、wayland 说明 | PASS | wayland 按源码核实修正（非互斥） |
| CI yml 三端矩阵 build+clippy+产物上传，Linux 依赖完整（语法可解析） | PASS | python yaml.safe_load 实测通过；三端矩阵 + NASM + Linux 依赖 |
| fixtures-source 覆盖 TASK-04 全场景，逐项标来源，无真实凭证 | PASS | 12 节；脱敏扫描 8 个真实敏感值零命中 |
| e2e-checklist 覆盖需求 §7 全 11 项，标人工/单测归属与凭证规则 | PASS | #1-#11 + 覆盖核对表 |
| 产物仅落 03-code/，未写 04-e2e/05-knowledge | PASS | 校验通过 |

**统计：43 项 = PASS 38（其中静态镜像/代码级验证 21，运行时实测 17）+ not-run 5（中文 IME ×2、Cookie 运行时往返、RSA 逐字节等价、环境/会话运行时交互——均归 TASK-04 单测或 E2E 人工门禁）+ FAIL 0 + blocked 0（PT 级）。**
集成门禁层面的 mac/Linux 交叉编译 blocked 见 §六（工具链限制，CI 覆盖）。

## 六、集成门禁结果（全部 PT 合并后统一执行，Windows 实测）

| 检查 | 结果 | 证据 |
|---|---|---|
| cargo check --workspace | PASS | exit 0 |
| cargo clippy --workspace | PASS | exit 0，**0 警告**（移除 e9-core 未用 image/uuid 后） |
| cargo build --release（Windows） | PASS | exit 0；e9-info.exe **16,800,256 B ≈ 16.0 MiB**（≤30MB 目标） |
| rustfmt --check（全部 rs） | PASS | 全过 |
| release 启动冒烟 | PASS | 窗口「E9 信息采集」创建（D3D11），日志脱敏，截图 app-startup-evidence.png |
| cargo check --target aarch64-apple-darwin | **blocked** | aws-lc-sys 需 C 交叉工具链：`failed to find tool "cc"`（本机 Windows 无 apple 交叉 cc） |
| cargo check --target x86_64-unknown-linux-gnu | **blocked** | `failed to find tool "x86_64-linux-gnu-gcc"`（本机无 linux 交叉 gcc） |

**mac/Linux 交叉编译说明**：tech-design §10.2 指定本机 `cargo check --target` + CI 完整构建。
实测发现 aws-lc-sys（native C）即使 check 也需目标平台 C 工具链，本机 Windows 无交叉 cc/gcc → blocked（可复现证据如上）。
**验证路径 = CI 三端矩阵**（.github/workflows/build.yml 已就位，push 后 GitHub Actions 实机构建）；实机运行为明示除外项（需用户 mac/Linux 机器）。
可选增强：cargo-zigbuild（tech-design 已列）可在本机补齐 Linux 交叉，未实施（超出最小修改，留待需要时）。
此 blocked 为环境工具链限制而非代码缺陷，Windows（优先平台）已全链路实测。

## 七、自检结果（主 developer Step 5）

- 整体编译：check/clippy/build --release 全绿（Windows）；rustfmt 全过。
- 安全自检：
  - 密码/Cookie 唯一落盘通道 = OS 钥匙串（每环境两条）；config.rs 无凭证字段；UI 无凭证落盘/日志路径。
  - 日志零凭证：core 仅事件/path 去 query/status/错误变体；UI 仅 3 处事件日志；SecretStore/SessionJar/LoginEngine/EnvSession Debug 全脱敏。
  - TLS 默认严格 + 握手期指纹固定 + TOFU 零外发 + 指纹变更显式确认；RSA 失败禁明文降级；HTTP+openRSA=0 警告+显式确认。
  - 无硬编码密钥/凭证/服务器地址（spike 只读探测样本地址除外，已注明）。
  - SQL 规范不适用（纯 HTTP 客户端，无数据库）；lang-golang 不适用（Rust 仓库），遵循 Google Rust 风格。
- 变更范围：34 文件全在 whitelist 并集；无越界；无 04-e2e/05-knowledge 写入；参考项目/上游产物未动。

## 八、偏差与决策（相对 tech-design 的实现调整，均为最小必要）

1. **startup_check 返回 `(Option<EnvSession>, StartupOutcome)`**（设计仅返回 outcome）：NeedCaptcha 后用户提交验证码必须找到持有 pending setting 的引擎，故交回会话；None 仅在客户端构建失败的 Failed 分支。UI 已保存返回会话。
2. **EnvSession::rebuild_client 补充**：TLS 信任确认后按新指纹重建 Client/引擎（护栏归零，与冷却结束重建一致）。
3. **OaClient::with_client + base() 补充**：with_client 供 TASK-04 指向本地 mock server 注入；base() 供 login 层查 scheme 判明文警告。
4. **cookie_store 序列化 API**：0.22 的 save_json/load_json 已弃用，改用推荐的 `serde::json::{save_incl_expired_and_nonpersistent, load}`（导出含会话级/HttpOnly 全量，否则 JSESSIONID 往返丢失致 B+C 失效）。
5. **import_json 失败折叠为 Ok(空 jar)**：签名保留 Result 兼容未来，当前按 §5.4 失败语义=会话失效。
6. **validate_base_url 允许 path**：参考 connection.ts config() 不拒绝 path（支持子路径部署 E9）；按参考语义实现（设计注释"无 path"与参考冲突，取参考）。
7. **e9-core 移除未用 image/uuid 依赖**：验证码解码与环境 id 生成实际在 e9-app；clippy unused_dependencies 警告清零。
8. **UI 组件替代**：环境选择用按钮组（非 component::select，环境数少更轻）；对话框用自绘遮罩（非 component::dialog）；侧边栏用布局列（v1 单占位）；Mode 增 Environments 第三态。均记录于 ui/mod.rs 注释。
9. **字体栈**：gpui 0.3.0 TextSystem 无可写回退栈 API，中文靠 OS 回退（Windows 实测正常）；不显式设置字体栈。
10. **wayland/x11 非互斥**：经 gpui_platform_linux 0.3.0 源码核实两 feature 可共存、运行时选择；修正调研说法，未定义 app 级互斥 feature。
11. **reqwest form feature**：e9-core 用 url::form_urlencoded 手工编码 body（不依赖 reqwest form feature）；spike 显式加 form feature。
12. **HTTP+openRSA=0 无验证码 → NeedManualLogin**：core 不替用户确认明文警告，回登录表单由 UI 确认后提交（submit 守卫⑥也禁止静默）。
13. **PrepareOutcome 为 struct**{captcha,plaintext_warning}（§5.9 末注已明确，PT-04 用对）。
14. **busy 语义**：UI busy_envs 集合承担防重入，EnvSession.busy 恒 false（logout 的 busy 检查由 UI 门卫替代，语义等价）。
15. **rules_loaded**：lang-golang/sql-standard 不适用（Rust 仓库、无 SQL），记 lang-rust-google-style/security-no-credentials。

## 九、遗留事项

1. **中文 IME 输入实测**（人工门禁，E2E #11）：需用户交互运行，微软拼音输入中文账号观察候选窗/组合串/读回值。上游已知边缘 bug（gpui #989 等），若复现记录回报。
2. **mac/Linux 交叉编译本机 blocked**（工具链）：CI 三端矩阵为验证路径（push 后执行）；实机运行明示除外。可选 cargo-zigbuild 补齐本机 Linux 交叉。
3. **TASK-04 单测**：Cookie 运行时往返、RSA 逐字节等价（测试密钥）、护栏/判定/重定向运行时行为、pin 不匹配场景——fixture 素材已备（fixtures-source.md）。
4. **E2E 人工门禁**：两台样本服务器真实登录/重启/退出/环境隔离/自签信任（e2e-checklist-draft.md #1-#11，凭证运行时输入）。
5. **checkLogout 真实参数**：HAR 未覆盖，best-effort 设计已容错，E2E 抓包核实修正。
6. **视觉观察项（待实机确认）**：锁屏会话 PrintWindow 截图中登录表单居中位置偏移（app-startup-evidence.png），疑似锁屏下首帧布局/DWM 合成问题，需实机交互确认；非功能缺陷，留 CODE-REVIEW/E2E 关注。
7. **RSA >240 分段语义**：规格字面实现（整体拼接后分段），单段与参考一致；分段仅理论场景，TASK-04 用 2048-bit 密钥锁定行为。
8. **CR-001 回归场景（修复轮新增）**：「在途操作期间切换环境」须由 TASK-04 单测/E2E 覆盖（review-report 建议 4）：A 环境 startup/prepare/submit 在途时切到 B，A 回调到达后 B 的 login_form/mode 不得被污染；同环境正常回调与配置管理流（编辑/删除非活动环境）不回归。

## 十、CR-001 修复（CODE-REVIEW 打回轮，2026-12-25）

CODE-REVIEW 结论 FAILED（P0=0 / P1=1 / P2=5），唯一 P1=CR-001。本轮最小修复：**CR-001（必需）+ CR-003（P2，琐碎文案，派发指令采纳）**；其余 P2（CR-002/004/005/006）不动。API 文档无需变更（纯 HTTP 客户端，无对外 API，本轮亦无接口契约变化）。

**本轮变更文件（2 个，均在 PT-05 files_whitelist 内，无越界）**：
- `crates/e9-app/src/app_state.rs`（MODIFY：run_env_core 守卫 + 2 处配置管理流调用点）
- `crates/e9-app/src/ui/env_view.rs`（MODIFY：171 行地址提示文案）

### 10.1 守卫逻辑（CR-001）

修复前：`run_env_core` 的 `this.update` 闭包在会话归位后**无条件**调用 `on_done`，在途操作期间切换环境时旧环境结果覆盖共享 `login_form`/`mode`（最严重：A 环境账号+钥匙串真实密码预填进 B 的表单，可致 A 密码提交到 B 服务器）。

修复后（统一守卫，reviewer 建议 1）：会话归位 map + `busy_envs.remove` **之后**、`on_done` 之前计算：

```rust
let stale = guard_stale
    && env_id != "__config__"
    && view.active_env.as_deref() != Some(env_id.as_str());
if !stale {
    on_done(view, result, cx);
}
```

陈旧则跳过 UI 应用（会话已先归位，跳过安全），与冷却 ticker 的 `active_env` 守卫模式一致。结构：`run_env_core`（公共签名不变）→ 私有 `run_env_core_inner(guard_stale=true)`；新增私有 `run_env_core_always` → `inner(false)`。

**与 reviewer 建议的必要偏差（逐调用点核实后）**：reviewer 建议「统一守卫全部 on_done、各回调无需逐一改动」，但 11 个调用点中有 2 个**配置管理流**的 on_done 必须始终执行，否则引入回归：
- `on_env_editor_save`：on_done 应用 `view.config` + 关闭编辑器。编辑/新建**非活动**环境时 `env_id != active_env`，统一守卫会跳过 → 磁盘已写但内存 config 不更新、编辑器卡死。其对 login_form 的改写已在回调内部按 `is_active` 守卫。
- `on_delete_confirm`：on_done 应用 config 移除 + `sessions.remove` + 清理失败告知。删除非活动环境时统一守卫会跳过 → 内存 config 残留已删环境。其对 login_form/reset 的改写已在回调内部按 `active_env` 守卫。

故这 2 处改调 `run_env_core_always`（豁免守卫，回调内部已有 active_env 守卫，无 CR-001 风险）；其余 9 处统一守卫（`persist_config` 走 `"__config__"` 豁免 + startup/tls_capture/trust_confirm/prepare/submit/plaintext_confirm/logout/session_expired 8 个会话流）。`busy_envs` 入口拦截**未改动**（偏差 #14「无重入漏洞」结论维持）。

### 10.2 回归核对

| 场景 | 结论 |
|---|---|
| persist_config `"__config__"` 豁免 | 生效（`env_id != "__config__"` 条件），配置保存失败告知不受影响 |
| 同环境正常回调（8 个会话流） | `active_env == env_id` → on_done 照常应用，行为不变 |
| 冷却 ticker | 未改动（自带 active_env + gen 守卫） |
| 会话归位 | 守卫**之前**无条件执行 `busy_envs.remove` + `sessions.insert`；logout（account=None）、submit 成功（account=Some + Cookie/密码入钥匙串）、401（account 清空）均在 work 闭包内完成，陈旧跳过不丢会话状态 |
| 环境编辑保存（非活动环境） | `run_env_core_always` → config 应用 + 编辑器关闭 + becomes_active/is_active 分支不变 |
| 环境删除（非活动环境） | `run_env_core_always` → config 移除 + 钥匙串清理 + 失败告知不变 |
| busy 入口拦截 / on_env_switch | 未改动 |
| 窄窗口备注（fail-safe） | ① `on_trust_confirm` 在途（磁盘写+client 重建，毫秒级）切换环境：内存 config 的指纹更新随 on_done 跳过；指纹已落盘，最坏后续 persist 用旧内存 config 覆盖致指纹丢失 → 回到严格校验重新确认信任（**fail-safe，无安全弱化**）。② `start_submit` 成功时 login_id 回写（非敏感便利同步）陈旧跳过：session.account 已归位，该环境下次成功登录再回写。两者均不阻断功能、不泄漏凭证 |

### 10.3 CR-003 文案修复（env_view.rs:171）

- 修复前：`地址仅支持 http(s)://主机[:端口]，不含路径/参数/账号信息。`
- 修复后：`仅支持 http(s):// 地址，可含子路径；不能包含账号、查询参数或锚点。`（reviewer 建议原文）

与偏差 #6 / `validate_base_url`（config.rs:122-141，仅拒 userinfo/query/hash/非 http(s)，允许 path）一致。注：config.rs 校验**错误文案**亦含「仅支持 http(s)://主机[:端口]」措辞，但其列举的拒绝原因与实现一致，且非 CR-003 指定文件，按最小修改原则本轮不动（留 reviewer 裁量）。

### 10.4 集成门禁结果（修复后重跑，Windows 实测）

| 检查 | 结果 | 证据 |
|---|---|---|
| cargo check --workspace | PASS | exit 0 |
| cargo clippy --workspace -- -D warnings | PASS | exit 0，**0 警告**（本轮加 -D warnings，较上轮更严） |
| cargo build --release（Windows） | PASS | exit 0；e9-info.exe **16,803,328 B ≈ 16.0 MiB**（≤30MB 目标） |
| rustfmt --check（全部 crates rs，edition 2021） | PASS | 全过 |
| mac/Linux 交叉编译 | blocked（同 §六，工具链限制） | 本轮未重跑（无相关变更），CI 三端矩阵覆盖 |

### 10.5 Acceptance 受影响项复核（§五）

| PT | Acceptance 项 | 复核结果 |
|---|---|---|
| PT-02 | 集成门禁 cargo check --workspace + clippy | PASS（重跑，见 10.4） |
| PT-03 / PT-04 | 集成门禁 cargo check -p e9-core | PASS（--workspace 重跑覆盖） |
| PT-05 | core 调用经 run_core 后台；busy 防重入；错误后自动刷新验证码 | PASS（静态复核：统一桥接结构保留、busy 入口未动；同环境活动时错误刷新路径不变） |
| PT-05 | 环境增删改+切换；删除确认清钥匙串；会话隔离 | PASS（静态复核：编辑/删除走 always 豁免，config 应用不变；会话隔离由守卫强化；运行时仍归 E2E #6） |
| PT-05 | 401→回登录态；退出→回登录态；重启 B+C 分流 | PASS（静态复核：同环境回调照常应用；运行时仍归 E2E #4/#5） |
| PT-05 | UI 全简体中文；Windows release 构建 | PASS（新文案为简体中文；release 重建成功） |

统计不变：**43 项 = PASS 38 + not-run 5 + FAIL 0**。新增回归场景归 TASK-04/E2E（§九.8）。