---
task_id: e9-login-v1
stage: CODE-REVIEW
author: 代码审查员
date: 2026-12-25
run_mode: manual
---

# 代码审查报告：e9-login-v1（CODE-REVIEW）

审查对象：TASK-03 全部产出（e9-core 11 个 .rs、e9-app 7 个 .rs、spike/src/main.rs、
根/e9-core/e9-app/spike Cargo.toml、rust-toolchain.toml、.gitignore、README.md、
.github/workflows/build.yml、PT-06 素材）。
审查依据：tech-design.md（函数级权威）、execution-plan.md（6 PT acceptance）、
requirement-report.md §7、analysis/har-findings.md（协议规格）、
e9-workflow-helper/lib/oa/connection.ts（协议事实来源，只读对照）。
规则：global + code-review（R1-R6）；sql-standard / lang-golang 不适用（纯 HTTP 客户端、
Rust 仓库，无数据库），按 Google Rust 风格审查。SQL 维度全部 N/A。
独立判断，不采纳 developer 自检结论作为通过依据；未修改任何代码、未执行测试（R5）。

## 审查结论

- **结果**: **FAILED**（存在 1 个 P1，按 code-review R2 打回 developer）
- **审查文件数**: 30（22 个 Rust 源文件 + 4 Cargo.toml + toolchain/gitignore/README/CI yml + PT-06 素材抽查）
- **问题总数**: 6（严重 P0: **0**, 一般 P1: **1**, 建议 P2: **5**）

## 前置硬校验（gate-code-review 合并项）

| 校验 | 结果 | 证据 |
|---|---|---|
| 越界检查：实际变更 ⊆ whitelist 并集 | **PASS** | find 枚举全部落盘文件（排除 target/analysis/01/02 只读目录）逐一比对：31 条 whitelist 路径全覆盖；白名单外仅 Cargo.lock×2（工具钉版本产物）、03-code/ 阶段产物（change-report/证据截图/素材）、workflow-state.json（协议状态文件）——均为允许的阶段/工具输出，无代码越界 |
| acceptance 完成度（R6） | **PASS** | 见下「R6 完成度核对」 |
| API 文档产物校验 | **N/A** | 纯 HTTP 客户端，不新增/修改对外 HTTP API（state decisions 已记录，architect Rule 5 不适用）；api_docs_required=false |
| 04-e2e/05-knowledge 越界写入 | **PASS** | 两目录不存在写入；素材均为 03-code/ 下 *-draft.md/*-source.md |

## R6 Plan 完成度核对（P1 级检查项）

execution-plan 6 PT acceptance 项数 = 7+6+8+8+9+5 = **43**；change-report §五表格逐项核对：

- 项数一致（43），无缺失、无 FAIL、无 blocked（PT 级）。
- PASS 38（静态镜像 21 + 运行实测 17）；not-run 5：中文 IME×2（PT-01#4/PT-05#8，
  锁屏无法自动输入，归 E2E #11 人工门禁）、Cookie 运行时往返（PT-02#4 运行时部分，
  归 TASK-04 单测）、RSA 逐字节等价（PT-03#3 运行时部分，归 TASK-04 测试密钥单测）、
  环境/会话运行时交互（PT-05#4/#7 运行时部分，归 E2E #4/#5/#6）。
- 5 项 not-run 均为「静态无法执行的运行时行为」，归属合理（TASK-04 单测 / E2E 人工门禁），
  fixture 素材已备（fixtures-source.md），**非掩盖 FAIL**。本审查独立静态复核了对应代码路径
  确实存在且与规格一致（唯一例外见 CR-001，属审查新发现的功能缺陷，不影响验收表诚实性）。
- mac/Linux 交叉编译 blocked 为工具链限制（aws-lc-sys 需目标平台 C 工具链），CI 三端矩阵
  为验证路径，非代码缺陷，不计 FAIL。

**R6 结论：PASS。**

## P0 严重问题（必须修复）

无。

安全专项独立复核结论（全部通过）：
- **凭证唯一落盘通道 = OS 钥匙串**：config.rs 结构体无任何密码/Cookie 字段（逐字段核对）；
  密码链路 = 钥匙串 → 内存 masked InputState → submit 参数 → 成功后 secrets.set；
  Cookie 持久化仅 persist_cookies/start_submit 成功分支经 secrets.set。UI 无其他落盘路径。
- **日志零凭证**：grep 全部 tracing 语句（26 处）逐条核对——core 仅事件名/path(去 query)/
  status/错误变体名/失败计数；session.rs 的 `error=%e` 均为 E9Error Display（固定中文文案或
  服务器 msg，非凭证）；SecretStore/SessionJar/LoginEngine/EnvSession/PrepareOutcome/
  StartupOutcome 的 Debug 全部手写脱敏。无 body/Cookie/表单值/密码长度以外信息。
- **TLS**：默认 Strict（OS 信任库）；PinnedVerifier 在 verify_server_cert（握手期）比对叶子
  SHA-256，不匹配即 Err，应用数据未发出；签名校验仍委托 inner（保留持有证明）；
  CapturingVerifier 捕获即 Err，探针不带 Cookie jar、零应用数据外发；指纹变更走
  FingerprintChanged 红色警告对话框、显式确认才更新；存储指纹 hex 无效 → 回退 Strict（安全默认）；
  环境地址变更 → 清指纹回 Strict。
- **RSA 失败禁明文降级**：rsa_transform 任何失败 → RsaEncrypt 直接抛出，submit 无 fallback 分支。
- **HTTP+openRSA=0 警告不可绕过**：startup 无验证码场景 → NeedManualLogin（不替用户确认）；
  UI prepare/login 两条路径均强制 Plaintext 对话框；core submit 守卫⑥独立兜底
  （PlaintextNotAcked），即使 UI 逻辑被绕过 core 仍拒绝。
- **跨源重定向**：origin 比对发生在下一跳请求发起之前，Cookie 不外发；≤6 跳护栏。
- **无硬编码凭证/密钥**：production crates grep 零命中；spike 的样本地址
  https://oai.zmc.link 为公开只读探测地址（change-report 已注明除外），spike_probe 占位账号
  不提交密码。fixtures-source/e2e-checklist 抽查：仅公开样本地址 + TESTSESSION/TESTCLUSTER
  合成值，无真实凭证/Cookie。

## P1 一般问题（必须修复）

### [CR-001] 异步完成回调缺少「活动环境」陈旧性守卫：跨环境 UI 状态污染 + 跨环境密码预填
- **文件**: `crates/e9-app/src/app_state.rs`
  - 根因：`run_env_core`（299-330）的 `on_done` 在后台操作完成后无条件执行，不校验发起环境是否仍为活动环境；
  - 受影响回调：`apply_startup`（383-435，尤其 392-393 行 `pending_account`/`pending_password` 无条件写入）、
    `apply_prepare`（591-627）、`start_submit` on_done（719-785，尤其 743 行 `mode = Mode::Main`）、
    `start_session_expired` on_done（917-922，无条件 `mode = Mode::Login` + reset）、
    `on_logout` on_done（860-874）、`start_tls_capture` on_done（457-484，无条件弹对话框）。
  - 可达路径：`crates/e9-app/src/ui/login_view.rs:38-59` 环境切换按钮在 busy 期间**未禁用**；
    `app_state.rs:970-996` `on_env_switch` 仅检查**目标**环境 busy（`is_busy(&env_id)`），
    不检查当前环境是否有在途操作。
- **类别**: 功能缺陷（异步结果处理）/ 错误处理
- **描述**: 环境 A 的 startup_check/prepare/submit 在后台执行期间（网络操作最长 15s，
  服务器不可达时用户极可能切换环境），用户切换到环境 B（允许，B 不 busy）。A 的后台结果
  随后到达，其 on_done 无条件改写**共享**的 `login_form` 与 `mode`：
  1. **跨环境密码预填（最严重）**：`start_startup` work closure 从钥匙串读取 A 的保存密码
     （365-369 行）并回传前台；`apply_startup(A)` 把 A 的账号+密码写入共享输入框
     （392-393 行 → render 期 `apply_pending_input`）。此时活动环境为 B，B 的登录表单
     被静默预填 **A 的账号与 A 的真实密码**（掩码不可见）。用户若直接点「登录」，
     账号不匹配触发 `start_prepare(B, A账号)` → 无验证码环境随即 `start_submit`，
     **A 的密码被提交到 B 服务器**（非预期凭证传输）。
  2. A 的 NeedCaptcha 把 A 的验证码图/has_captcha/prepared_for 覆盖到 B 的表单。
  3. A 的 SessionValid/AutoLoginOk 强制 `mode=Main`、A 的 401 强制 `mode=Login`，
     与 B 的实际会话状态不符（main_view 有兜底卡片缓解，但状态机已被破坏）。
  对照：冷却 ticker（930-966 行）**有** active_env 守卫，证明该守卫模式在本文件内已知且必要，
  但其余 on_done 遗漏。tech-design §4.3 桥接伪代码本身未含此守卫，属设计疏漏被实现继承，
  不免除功能缺陷判级。
- **建议修复**（最小修改，二选一或组合）：
  1. 在 `run_env_core` 的 on_done 包装层统一加守卫：会话放回 map 后，
     若 `view.active_env.as_deref() != Some(env_id.as_str())` 则**跳过 on_done**
     （会话已正确归位，仅丢弃陈旧 UI 应用）；`"__config__"` 伪环境豁免。
     各 on_done 内部无需逐一改动。
  2. 或在 `on_env_switch` 增加「当前环境 busy 时拒绝切换/提示稍候」，并在 UI 层
     busy 期间禁用环境按钮（与参考实现 `forgetEnvironmentSession` 的 busy 拒绝语义一致）。
  修复后由 TASK-04/E2E 覆盖「在途操作期间切换环境」场景。

## P2 建议（可选修复，不影响审查结论）

### [CR-002] 钥匙串删除失败被静默视为成功，logout/删除环境后凭证可能仍残留
- **文件**: `crates/e9-core/src/secrets.rs:147-158`（delete）；`session.rs:243-246`（logout 合并结果）
- **类别**: 错误处理 / 安全加固
- **描述**: Keyring 后端 delete 遇非 NoEntry 错误时仅 `warn_degraded`（一次性通用告警）+
  清内存副本，返回 `Ok(())`。logout/删除环境据此报告成功，但 OS 钥匙串中的密码/Cookie
  条目实际未删除；钥匙串恢复后下次 startup 仍会读到「已删除」的密码并自动登录，
  与 D4/FR-5「退出后再启动回到登录态」的意图相悖。设计 §5.3 的运行中降级与 best-effort
  删除语义已覆盖此场景（故不判 P1），但「删除」的降级不同于 set/get——内存清除无法撤销
  已持久化条目，向调用方报 Ok 使用户误信凭证已抹除。
- **建议修复**: delete 失败时返回 `Err(E9Error::Keyring(固定文案))` 或附带失败标志，
  让 UI 提示「钥匙串条目删除失败，请在系统凭据管理器中手动删除」；logout 本地清理照常
  （best-effort 不变），仅增加用户可见告知。TASK-04 可构造 keyring 失败场景单测。

### [CR-003] 环境编辑器地址提示文案与实际校验语义不一致（path 允许）
- **文件**: `crates/e9-app/src/ui/env_view.rs:171`
- **类别**: 可维护性 / 文案一致性
- **描述**: 提示「地址仅支持 http(s)://主机[:端口]，不含路径/参数/账号信息」，但偏差 #6
  已按参考 config() 语义允许 path（`config.rs:122-141` 仅拒 userinfo/query/hash/非 http(s)，
  支持子路径部署 E9）。文案与行为矛盾，用户可能误以为子路径部署不被支持。
- **建议修复**: 文案改为「仅支持 http(s):// 地址，可含子路径；不能包含账号、查询参数或锚点」。

### [CR-004] CapturingVerifier 签名回调用 unreachable!()，安全路径存在理论 panic 面
- **文件**: `crates/e9-core/src/tls.rs:154,163`
- **类别**: 健壮性
- **描述**: 依据当前 rustls 握手顺序（verify_server_cert 先于签名校验，Err 即中止），
  两处 unreachable!() 不可达，判断成立。但若上游 rustls 版本调整回调顺序，
  将在 TLS 安全路径 panic。production crates 其余位置无 unwrap/expect/panic（已 grep 核实），
  仅此两处。
- **建议修复**: 改为返回 `Err(rustls::Error::InvalidCertificate(ApplicationVerificationFailure))`，
  语义不变且零 panic 面。

### [CR-005] 配置写入双通道并发，窄窗口内可能持久化陈旧快照
- **文件**: `crates/e9-app/src/app_state.rs:333-345`（persist_config 走 `"__config__"`）
  vs `1112-1150`（on_env_editor_save 走 env_id）、`508-545`（on_trust_confirm 走 env_id）
- **类别**: 并发 / 可维护性
- **描述**: `"__config__"` 伪环境与 env 级操作互不 busy 排斥，两个 config::save 可并发；
  原子 rename 保证不损坏，但完成顺序不保证 → 后落盘者可能是较早克隆的陈旧快照
  （如丢失一次 last_active 更新）。非敏感数据、下次保存自愈、概率低。
- **建议修复**: 所有 config::save 统一经 `"__config__"` 单通道串行化（env 操作只改内存
  config，保存委托 persist_config），或为配置写入加独立 busy 标志。

### [CR-006] JSON 响应体读取无显式大小上限
- **文件**: `crates/e9-core/src/http.rs:187-196`（response.bytes()）
- **类别**: 性能 / 防御性加固
- **描述**: 验证码有 1MiB 上限，但 JSON 端点 body 无上限；15s 超时约束传输时长，
  快速服务器仍可推送大 body 占用内存。参考实现同样无上限、服务器为用户自行配置的可信端，
  故仅建议。
- **建议修复**: 对 JSON 响应加防御性上限（如 2MiB，超限 → InvalidJson），
  与验证码上限同模式。

## 15 项偏差逐项审查（change-report §八）

| # | 偏差 | 审查结论 |
|---|---|---|
| 1 | startup_check 返回 (Option<EnvSession>, StartupOutcome) | **接受**。所有权/生命周期核实：run_env_core 先放回会话再 on_done；apply_startup 从 map 读护栏计数；NeedCaptcha 后 submit 经 sessions map + prepared_for 定位引擎；None 仅客户端构建失败分支。闭环成立 |
| 2 | EnvSession::rebuild_client | **接受**。仅 TLS 信任确认后调用（显式用户动作），护栏归零与冷却重建语义一致，非护栏绕过 |
| 3 | OaClient::with_client + base() | **接受**。mock 注入点 + scheme 查询，TASK-04 必需 |
| 4 | cookie_store serde::json 新 API | **接受**。save_incl_expired_and_nonpersistent 含会话级/HttpOnly 全量（JSESSIONID 往返必需），import 跳过期，0.22 正确用法 |
| 5 | import_json 失败折叠 Ok(空 jar) | **接受**。与 §5.4 失败语义一致，不 panic |
| 6 | validate_base_url 允许 path | **接受**（与参考 config() 一致，http.rs 字符串拼接保留子路径前缀、Origin 用 url.origin() 不含 path，正确）。残留 UI 文案矛盾 → CR-003 |
| 7 | e9-core 移除未用 image/uuid | **接受**。Cargo.toml 核实；解码/uuid 在 e9-app |
| 8 | UI 组件替代（按钮组/自绘遮罩/布局列/Mode 三态） | **接受**。ui/mod.rs 注释记录；功能要素齐全 |
| 9 | 字体栈 OS 回退 | **接受**。Windows 实测；mac/Linux 归 E2E |
| 10 | wayland/x11 非互斥 | **接受**。源码核实结论，README 已修正 |
| 11 | 手工 form_urlencoded（无 reqwest form feature） | **接受**。编码语义与 URLSearchParams 一致，Cargo.toml 核实 |
| 12 | HTTP+openRSA=0 无验证码 → NeedManualLogin | **接受**。明文警告不可静默绕过（UI 双路径强制对话框 + core 守卫⑥兜底），独立复核通过 |
| 13 | PrepareOutcome 为 struct | **接受**。§5.9 末注已明确，叠加语义正确 |
| 14 | busy 语义移到 UI busy_envs | **接受**。重入漏洞核实：在途操作期间会话被移出 map 随 closure 移动 + busy_envs 在 run_env_core 入口统一拦截（含 logout/删除/切换/信任确认），同环境无并发 core 调用，跨环境会话隔离。EnvSession.busy 恒 false 使 logout 内部 busy 检查为冗余代码但无害。**注意**：busy 守卫本身正确，CR-001 是「陈旧结果应用」问题，与重入无关 |
| 15 | rules_loaded 记 lang-rust/security | **接受**。Rust 仓库无 SQL，适配合理 |

## 协议保真独立复核（对照 connection.ts + har-findings）

- checkLogin **13 字段**逐字段核对一致（protocol.rs:160-177）；判定顺序 loginstatus → authUrl/qysflag==-100（数字/浮点/字符串三态）✓
- remindLogin 三条件 ✓；getAccountList status=="1" + userid JS 真值语义 ✓；userid 交叉核对不一致清 jar + AccountMismatch ✓
- 重定向 ≤6 跳、Location 缺失拒绝、跨源拒绝（请求前，Cookie 不外发）、303/301/302-POST→GET 弃 body、307/308 保持 ✓
- 请求头 Accept/X-Requested-With/Referer={base}/wui/index.html/Origin/表单 Content-Type ✓
- 401→SessionExpired、403→NoPermission、非 2xx→HttpStatus；错误链 walker 查 rustls InvalidCertificate（含 io::Error::get_ref，深度≤16）✓
- 3s 节流（Instant 单调钟）/5 次失败锁定 10min/成功归零/冷却到期重置/剩余秒可查询 ✓；失败消费 setting（take 在网络请求前）✓
- RSA：base64(PKCS1v15(值+rsa_code))+rsa_flag，openRSA=1 双值变换，240 chars 分段（规格字面），失败禁明文降级，GetRsaInfo 404→Sm2 ✓
- 能力边界 9 类：USB/动态密码/非图片验证码（本层）+ SM2（rsa 层）+ SSO（http 层）+ 强制改密/额外校验（protocol 层）+ 老版（get_login_form）+ EncryptedTrans 预留（v1 不探测，设计明确）✓
- B+C 启动全分支（会话有效/无验证码静默/有验证码等待/无密码回表单/密码错误不循环重试）✓；logout best-effort + 无条件清本地 + 删两条钥匙串 ✓；401 保留密码不自动重登 ✓

## 布局观察项判定（app-startup-evidence.png）

**判定：截图伪影（锁屏 PrintWindow/DWM/DPI 捕获 mismatch），非代码布局缺陷。**

依据：
1. 代码路径无任何可产生右下偏移的逻辑：RootView render 为 `div().relative().size_full()`
   （app_state.rs:1240-1248）→ login_view `centered()` = `size_full + flex + items_center +
   justify_center + p(24)`（login_view.rs:222-230），标准双向居中；窗口 1100×720 居中
   （main.rs:66-78）。无 absolute 定位/手动偏移。
2. 截图几何反推：表单列宽 420px，左缘 x≈525 → 布局视口宽 ≈ 525×2+420 ≈ 1470px，
   与捕获宽度 ~1124px 之比 ≈1.31，落在 125%/150% DPI 缩放区间；内容相对**更大虚拟视口**
   居中，在较小捕获画面中即呈现右下偏移 + 右缘裁切（新增环境按钮被切）+ 左/上黑边
   （未合成区域）。与 developer「锁屏首帧/DWM 合成」怀疑一致。
3. 若为真实布局缺陷，居中代码在正常视口下也会偏移，但代码中不存在该机制。

**处置**：不计问题；保留为 E2E 实机交互目视确认项（change-report 遗留 #6 已列，
e2e-checklist 实机步骤覆盖）。若实机复现偏移再按功能缺陷打回。

## 改进建议（可选，供 TASK-04/后续版本）

1. **RSA「逐字节等价」测试语义澄清（重要，致 TASK-04）**：PKCS#1 v1.5 **加密**填充含随机
   padding，密文不可能与参考实现逐字节相同。PT-03 acceptance 的「逐字节等价」应执行为
   **解密等价 + 结构等价**：用测试私钥解密各段 base64 密文，断言明文 == 值+rsa_code、
   分段拼接顺序、末尾 rsa_flag 恰好一次。代码本身正确，此为测试规格澄清，非代码缺陷。
2. logout 未重置 engine 的 plaintext_ack/failures/setting：同环境内保留用户已确认的明文
   同意与失败计数属保守语义，可接受；后续版本若支持「换账号登录」建议显式重置。
3. spike 为一次性原型（expect/Mutex.unwrap/println 诊断日志/样本地址硬编码），不入
   workspace、不参与 CI，可接受；后续若复用 spike 代码须按 production 标准整改。
4. 建议 TASK-04 优先覆盖：CR-001 的在途切换场景、Cookie 运行时往返、RSA 解密等价、
   护栏/重定向/判定顺序运行时行为、pin 不匹配握手拒绝（fixtures-source.md 素材已备）。

## 判定与流转

- 存在 1 个 P1（CR-001）→ 按 code-review R2 **FAILED**，打回 developer。
- `last_error = "[审核打回] CR-001(P1) 异步完成回调缺活动环境守卫：在途操作期间切换环境，旧环境结果污染共享登录表单（跨环境密码预填/验证码/mode），可致 A 环境密码提交到 B 服务器；修复 run_env_core on_done 统一 active_env 守卫或 busy 期间禁止切换。详见 03-code/review-report.md"`
- `next_target = developer`；P2 五项可选修复，不阻断；修复后重新提交时本审查将复核
  CR-001 修复点及其余代码无回归。

---

# 复审（CODE-REVIEW 第二轮，2026-12-25）

复审对象：developer 修复轮产出（change-report §十）。聚焦 CR-001 闭合 + always 偏差安全性 +
无回归，不重复全量审查。独立静态复核代码，不采纳 developer 自检作为通过依据；
未修改任何代码、未执行测试（R5）。依据：change-report §十、本报告第一轮 CR-001 详情、
tech-design §5.11/§5.12、execution-plan（PT-05 whitelist + 43 项 acceptance）。

## 复审结论

- **结果**: **PASSED**（P0=0 / P1=0；CR-001 已闭合，always 偏差安全，无回归）
- **复审文件数**: 2 个变更文件（app_state.rs / ui/env_view.rs）+ 4 个未动 P2 位置佐证
  （secrets.rs / tls.rs / http.rs / config.rs）+ execution-plan / tech-design 对照
- **问题统计（本轮）**: 新增 P0 **0** / 新增 P1 **0** / 新增 P2 **0**；
  遗留 P2 观察项 5（CR-002/004/005/006 未动 + CR-003 残留 config.rs:126 文案，均可选不阻断）
- **流转**: `CODE-REVIEW_passed` → test-engineer（TASK-04）

## 一、CR-001 闭合判定：**闭合** ✓

### 1.1 守卫位置与逻辑（app_state.rs:330-368，独立逐行核实）

`run_env_core_inner` 的 `this.update` 闭包内顺序为：
1. `view.busy_envs.remove(&env_id)`（353）
2. `if let Some(session) = session { view.sessions.insert(env_id.clone(), session) }`（354-356）
3. **守卫计算**（358-360）：
   ```rust
   let stale = guard_stale
       && env_id != "__config__"
       && view.active_env.as_deref() != Some(env_id.as_str());
   if !stale { on_done(view, result, cx); }
   ```
4. `cx.notify()`（364）

守卫严格位于「会话归位 map + busy_envs.remove **之后**、on_done **之前**」，与第一轮建议 1
及冷却 ticker（965-1005）的 active_env 守卫模式一致。陈旧时**仅跳过 UI 应用**，会话已先归位，
跳过安全。`"__config__"` 豁免条件正确。结构：公共 `run_env_core`（签名不变，312 → inner(true)）；
私有 `run_env_core_always`（326 → inner(false)）；inner 私有，无第三入口。

### 1.2 调用点全枚举（grep 核实，11 处，与 change-report §10.1 一致）

| 调用点 | 行 | 通道 | guard_stale | 判定 |
|---|---|---|---|---|
| persist_config | 372 | run_env_core("__config__") | true（豁免） | 配置保存失败告知不受影响 ✓ |
| start_startup | 395 | run_env_core | true | 密码预填/mode/验证码守卫 ✓ |
| start_tls_capture | 481 | run_env_core | true | 陈旧对话框跳过 ✓ |
| on_trust_confirm | 546 | run_env_core | true | 见窄窗口①（fail-safe）✓ |
| start_prepare | 600 | run_env_core | true | 验证码/auto-submit/明文对话框守卫 ✓ |
| start_submit | 738 | run_env_core | true | mode=Main/失败刷新/login_id 回写守卫 ✓ |
| on_plaintext_confirm | 843 | run_env_core | true | 陈旧不提交 ✓ |
| on_logout | 888 | run_env_core | true | 陈旧不重置 B 表单 ✓ |
| start_session_expired(401) | 945 | run_env_core | true | 陈旧不强制 B 回登录态 ✓ |
| on_env_editor_save | 1151 | **run_env_core_always** | false | 见第二节 ✓ |
| on_delete_confirm | 1223 | **run_env_core_always** | false | 见第二节 ✓ |

9 处统一守卫（1 config + 8 会话流），2 处配置管理流豁免。startup/prepare/submit/logout/401/tls
全部经 guard_stale=true 通道，确认无遗漏。

### 1.3 跨环境污染路径切断追踪（最严重场景独立重放）

A 活动、start_startup(A) 在途（busy A、会话 A 移出 map）→ 用户切 B（on_env_switch 仅查目标
busy，B 不 busy → 允许，active_env=B、表单重置为 B）→ A 后台完成：busy_envs.remove(A) +
sessions.insert(A)（A 的 account/密码状态已归位）→ stale=true（active B≠A）→ **on_done 跳过**。
A 的钥匙串密码（work 闭包 403-407 读取）**不写入** login_form.pending_password；A 的验证码/
has_captcha/prepared_for/mode 全部不应用。B 表单零污染。切回 A 时：account=Some → 直接 Main；
account=None → start_startup(A) 重建。NeedCaptcha 验证码覆盖、SessionValid/401 强制 mode 三条
污染路径 likewise 切断。**CR-001 描述的「A 密码提交到 B 服务器」链路已断。** ✓

## 二、always 偏差安全性判定：**安全，无 CR-001 类回归** ✓（重点核实）

偏差理由成立：编辑/删除**非活动**环境时 env_id≠active_env，统一守卫会跳过 config 应用 →
内存 config 与磁盘脱节 / 编辑器卡死 / 已删环境残留。两回调改 always 豁免正确。逐项核实其
共享 UI 写入是否各自守卫：

### 2.1 on_env_editor_save（1091-1190）

- 同步段：仅读编辑器输入 + 校验 + 构造 cfg 克隆，**无** login_form/mode 写入。✓
- work 闭包：config::save + base_changed 时丢弃旧会话（keep=None），无 UI。✓
- on_done Ok：
  - `view.config = cfg_for_done`（1162）+ `view.env_editor = None`（1163）——**无条件**，
    正是豁免目的（config 须反映磁盘、编辑器须关闭），正确。✓
  - `becomes_active = active_env.is_none() && is_new`（1164）——仅在**无活动环境**时置 active，
    不存在可污染的其他活动环境，守卫充分。✓
  - **`is_active`（1171）守卫**包裹全部共享态写入：sessions.remove / start_startup
    （含 active_env/mode/reset/pending_account）/ pending_account 预填。非活动环境编辑
    → is_active=false → 零表单写入。✓
- on_done Err：仅写 editor.error（编辑器遮罩，全局操作反馈），无 login_form 污染。✓
- **结论：无未守卫的共享 login_form/mode 写入。** ✓

### 2.2 on_delete_confirm（1211-1254）

- 同步段：dialog=None + cfg 克隆移除 + last_active 回退，无 login_form 写入。✓
- work 闭包：config::save + 两条钥匙串 delete + 会话丢弃（None），无 UI。✓
- on_done：
  - `view.config = cfg_for_done`（1234）+ `view.sessions.remove(&env_id)`（1235）——无条件，
    config 须反映删除、内存须清已删会话，正确（per-env 清理，非共享 UI）。✓
  - **`active_env == env_id`（1240）守卫**包裹：active_env 回退 / reset_session_state /
    start_startup / mode=Login + pending 清空。删除非活动环境 → 守卫 false → 零表单重置。✓
  - Err → `view.login_form.notice = "环境已删除，但清理时出现问题：{e}"`（1237）——
    **唯一未守卫的 login_form 写入**。判定：**可接受，非 CR-001 类**。理由：① 这是用户刚亲自
    发起的全局配置操作（删除）的失败告知，语义全局、上下文正确（任意视图下「环境已删除」均成立）；
    ② 内容为 E9Error Display 固定中文文案，**非敏感**（无凭证/Cookie），不改 mode/验证码/密码/
    会话态；③ 与已接受的 persist_config("__config__") 失败告知（378，无条件写 notice）**同模式**。
    CR-001 的本质是「陈旧**会话流**结果污染当前环境**会话态**（密码预填/验证码/mode）」，
    此 notice 不属该类。developer「按 active_env 守卫」表述对会话态写入准确，仅此全局告知例外，
    记录为已核实可接受观察项，不计问题。✓
- **结论：无 CR-001 类跨环境污染。** ✓

### 2.3 偏差与 design 一致性

tech-design §5.12 明确 on_env_save/delete 职责为「config 增删改 + delete 清两条钥匙串」，
config 应用本就该无条件；§4.3 桥接伪代码缺守卫属第一轮已认定的设计疏漏，本轮守卫补齐与
冷却 ticker 既有模式一致，always 豁免为最小必要精化，**无设计冲突**。接受该必要偏差。

## 三、无回归核对：**全部通过** ✓

| 场景 | 独立核实 | 结论 |
|---|---|---|
| __config__ 豁免 | 359 行 `env_id != "__config__"`；persist_config 失败告知照常 | ✓ |
| 同环境正常回调（8 会话流） | active_env==env_id → stale=false → on_done 照常 | ✓ |
| 冷却 ticker | 965-1005 未动（cooldown_gen + active_env + busy 跳过三重守卫） | ✓ |
| busy 入口拦截 / on_env_switch | 338-342 / 1008-1013 未动；偏差 #14「无重入漏洞」结论维持 | ✓ |
| 会话状态不丢失 | logout（893 session::logout）、submit 成功（748-751 secrets.set + account）、401（950 on_session_expired）、startup（401 重建）均在 work 闭包内完成，守卫前归位，陈旧跳过不丢状态 | ✓ |
| 嵌套调用无假 Busy | on_done 前 busy_envs.remove 已执行（353），submit 失败→apply_error→start_session_expired / 成功→persist_config 重入正常 | ✓ |
| 窄窗口①（trust_confirm 陈旧） | work 已落盘指纹（550），内存 config 更新跳过；最坏后续 persist 旧快照覆盖→指纹丢失→回 Strict 重新确认。**fail-safe，无安全弱化**，与 §10.2 备注一致 | ✓ 接受 |
| 窄窗口②（submit 成功 login_id 回写陈旧） | session.account 已归位（751）、钥匙串已持久化；回写延至下次成功登录。非敏感便利同步，不阻断 | ✓ 接受 |
| 切回在途旧环境 | busy 已 remove → 可切；account=Some 直接 Main / None 重建 startup，自愈 | ✓ |

两处窄窗口均 fail-safe 且 change-report §10.2 如实备注，非新增缺陷。pre-existing 的
「切换环境重建引擎致失败计数归零」属第一轮已接受的 startup_check 语义（偏差 #1），本轮未改动，
非回归，不计。

## 四、CR-003 文案核实 + 残留裁量

- **env_view.rs:171 已修** ✓：现为「仅支持 http(s):// 地址，可含子路径；不能包含账号、查询参数
  或锚点。」与第一轮建议原文逐字一致，与偏差 #6 / validate_base_url（config.rs:122-141，
  仅拒 userinfo/query/hash/非 http(s)，允许 path）语义一致。CR-003 **闭合**。
- **config.rs:126 残留（裁量：P2 观察项，可选不阻断）**：校验**错误**文案仍含
  「仅支持 http(s)://主机[:端口]」措辞，未提 path 允许。但其列举拒绝原因（账号/查询参数/锚点）
  与实现一致，且该文案**仅在校验失败时出现**——合法子路径 URL 不会触发它，误导面极小。
  developer 按最小修改未动（非 CR-003 指定文件），裁量接受为最低优先级 P2 建议，不阻断。
  后续若统一文案可顺带改为与 env_view 一致。

## 五、R6 完成度 + 修复轮门禁核实

- **Acceptance 43/43 一致** ✓：execution-plan 逐 PT 计数 7+6+8+8+9+5=43（awk 核实）；
  change-report §五表格完整，统计 38 PASS + 5 not-run + 0 FAIL + 0 blocked（PT 级），
  与第一轮一致。5 项 not-run（中文 IME×2 / Cookie 运行时往返 / RSA 逐字节等价 /
  环境会话运行时交互）归属合理（TASK-04 单测 / E2E 人工门禁），非掩盖 FAIL。§10.5 受影响项
  复核（PT-02/03/04 集成门禁 + PT-05 四项）如实，统计不变。**R6 PASS。**
- **修复轮门禁佐证** ✓：target/release/e9-info.exe 实测 **16,803,328 B**（与 §10.4 声称逐字节
  一致），mtime 12:48:11 **晚于**两源文件修改（app_state.rs 12:45:47 / env_view.rs 12:45:48），
  证明 release 构建为修复后产物。check/clippy -D warnings（0 警告）/rustfmt 为 developer 报告
  （本轮不重跑，R5），exe 尺寸/时序佐证构建声称如实。
- **修复轮文件边界** ✓：find 核实 12:43 后仅 2 个 .rs 变更（app_state.rs / env_view.rs），
  均在 PT-05 files_whitelist（execution-plan 163-190 含二者），无越界、无顺手扩大。
- **API 文档** N/A：纯 HTTP 客户端无对外 API，本轮亦无接口契约变化，api_docs_required=false。

## 六、其余 P2 未恶化确认（developer 未动，判非阻断）

| 编号 | 位置 | 本轮核实 | 状态 |
|---|---|---|---|
| CR-002 | secrets.rs:147-158 delete | 仍 warn_degraded + 清内存 + Ok(())，未动 | 未恶化，遗留 P2 |
| CR-004 | tls.rs:154,163 unreachable! | 两处仍在（当前握手顺序下不可达），未动 | 未恶化，遗留 P2 |
| CR-005 | config 双通道（persist_config vs env 级） | 未动；本轮 stale 跳过新增一处内存 config 滞后窗口，已分析为 fail-safe（窄窗口①），非恶化 | 未恶化，遗留 P2 |
| CR-006 | http.rs:187-196 response.bytes() 无上限 | 未动（15s 超时约束，可信端） | 未恶化，遗留 P2 |

四项均维持第一轮 P2 判级，不强制本轮修复，不阻断 PASSED。

## 七、复审判定与流转

- CR-001（唯一 P1）**闭合**；always 必要偏差**安全**（两回调共享会话态写入均按 is_active/
  active_env 守卫，唯一未守卫的 delete 失败 notice 为全局非敏感操作告知，同 __config__ 模式，
  非 CR-001 类）；**无回归**；CR-003 闭合；R6 43/43 无 FAIL；门禁如实；文件边界合规。
- 本轮新增 P0=0 / P1=0 / P2=0；遗留 5 项 P2 观察项（CR-002/004/005/006 + config.rs:126 残留文案）
  全部可选不阻断。按 code-review R2（无 P0 且无 P1）→ **PASSED**。
- `last_event = CODE-REVIEW_passed`；`next_target = test-engineer`；`last_error = null`。
- 致 TASK-04：优先覆盖 §九.8 在途切换环境回归场景（A startup/prepare/submit 在途切 B，A 回调
  到达后 B 的 login_form/mode 不得污染；同环境正常回调与编辑/删除非活动环境不回归）；
  RSA「逐字节等价」执行为解密等价+结构等价（第一轮建议 1 维持）；Cookie 往返/护栏/重定向/
  pin 不匹配运行时单测（fixtures-source.md 素材已备）。