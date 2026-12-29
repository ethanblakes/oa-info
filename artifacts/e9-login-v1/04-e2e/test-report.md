---
task_id: e9-login-v1
stage: TASK-04
author: 测试工程师
date: 2026-12-25
run_mode: manual
---

# 测试报告：e9-login-v1（TASK-04）

输入：requirement-report §7（11 项验收）、tech-design §九测试策略、change-report（43 acceptance，
5 not-run）、review-report 复审（CR-001 闭合，致 TASK-04 优先项）、fixtures-source（12 节素材）、
e2e-checklist-draft、analysis/har-findings.md（协议权威）。

**结论：必需自动化测试全部通过（99 passed / 0 failed / 1 ignored 诊断探针），未发现生产缺陷，
不打回 developer。真实服务器 E2E（#1-#12）为设计内人工门禁，not-run，清单与步骤已备
（e2e-checklist.md）。放行 TASK-05。**

## 一、测试体系发现与选择（tester R1/R2）

- 全新 workspace，`grep #[test]` 零命中 → 无存量测试体系；采用 Rust 标准 `cargo test`
  （e9-core 集成测试 `tests/`；e9-app bin crate 私有函数用 `#[cfg(test)]` inline 模块），
  **未引入新测试框架**。
- mock 传输：用既有 `OaClient::with_client` 注入点（developer 偏差 #3 预留）指向本地
  `std::net::TcpListener` 一次性 HTTP server；TLS 用本地 rustls server + **运行时生成的自签证书**
  （手写最小 X.509 DER + rsa crate 签名，零新增依赖），实现真实握手期行为验证。
- 唯一 dev-dep：`getrandom 0.4`（sys_rng）——已在依赖树（rsa→crypto-common），无新增编译产物；
  用于测试 RSA 密钥对运行时生成（fixtures-source 要求 fixture 不存私钥）。
- 测试数据：全部构造值/公开协议事实；真实验证码 JPEG 副本（无凭证）；测试密钥/证书私钥仅内存；
  钥匙串用例唯一 env id 隔离 + 结束删除清理。**未向任何真实服务器发起请求，未提交任何密码
  （含错误密码探测，防账号锁定）；样本地址仅作为 fixture 字符串出现。**

## 二、实际执行命令与真实结果（tester R4）

环境：Windows 11 本机，rustc/cargo 1.101.0 stable；`AWS_LC_SYS_PREBUILT_NASM=1`（本机无 NASM）。

| # | 命令 | 结果 | 说明 |
|---|---|---|---|
| 1 | `cargo test -p e9-core --no-fail-fast` | **passed** | 93 passed / 0 failed / 1 ignored；最窄受影响范围先行 |
| 2 | `cargo test -p e9-app` | **passed** | 6 passed / 0 failed（bin crate 纯逻辑 helper） |
| 3 | `cargo test --workspace --no-fail-fast` | **passed** | 99 passed / 0 failed / 1 ignored（rustfmt 后复跑确认） |
| 4 | `cargo check --workspace` | **passed** | exit 0 |
| 5 | `cargo clippy --workspace --all-targets -- -D warnings` | **passed** | 0 警告（含全部测试目标，严于项目门禁 `--workspace`） |
| 6 | `rustfmt --edition 2021 --check`（全部新增测试文件 + app_state.rs） | **passed** | 新文件已格式化；app_state.rs 仅追加 cfg(test) 声明，原格式不受影响 |
| 7 | `cargo build --release`（Windows） | **passed** | 确认 cfg(test) 追加与 dev-dep 对 release 零影响；exe 16,803,328 B（与修复轮门禁一致） |
| 8 | `cargo test -p e9-core --test keyring_stress_probe -- --ignored --nocapture` | **passed（诊断）** | O-1 观察项证据，非验收用例 |

开发过程中修复的**测试自身**问题（非生产缺陷）：JSON pretty-print 尾换行/HttpOnly 存于 raw_cookie
的断言口径、释放端口法在并行下的端口抢占（改确定性 accept-close）、钥匙串并发可见性（O-1，测试串行化）、
clippy 两处测试代码 lint。生产代码零改动。

### 分文件结果

| 测试文件 | passed | failed | blocked | not-run |
|---|---|---|---|---|
| e9-core/tests/rsa_transform.rs | 11 | 0 | 0 | 0 |
| e9-core/tests/protocol.rs | 18 | 0 | 0 | 0 |
| e9-core/tests/http_redirect.rs | 16 | 0 | 0 | 0 |
| e9-core/tests/cookies.rs | 5 | 0 | 0 | 0 |
| e9-core/tests/login_guards.rs | 12 | 0 | 0 | 0 |
| e9-core/tests/session_startup.rs | 15 | 0 | 0 | 0 |
| e9-core/tests/tls.rs | 10 | 0 | 0 | 0 |
| e9-core/tests/config_validate.rs | 2 | 0 | 0 | 0 |
| e9-core/tests/secrets_roundtrip.rs | 4 | 0 | 0 | 0 |
| e9-core/tests/keyring_stress_probe.rs | 0（1 ignored） | 0 | 0 | 0 |
| e9-app/src/app_state_tests.rs | 6 | 0 | 0 | 0 |
| **合计** | **99** | **0** | **0** | **0** |

not-run/blocked 的**场景级**项（非用例失败，见 §四/§五）：10min 自然到期重置（时间门控）、
config.json 原子写/损坏重建（无路径注入缝）、CR-001 UI 桥接运行时回归（GPUI 运行时）、
真实服务器 E2E #1-#12（人工门禁）、mac/Linux 交叉编译（工具链 blocked，CI 未 push 未触发）。

## 三、覆盖映射

### 需求 §7 验收（11 项）

| §7 项 | 单测覆盖（passed） | 人工门禁（not-run） |
|---|---|---|
| 1 oai 真实登录 | 协议/验证码/判定全链路 mock | #1 |
| 2 47 真实登录 + 明文警告构造 | 警告矩阵 6 场景 + RSA 双值解密等价 | #2 |
| 3 错误文案/刷新/护栏 | 3s/5 次冷却/守卫顺序/截断/刷新 | #3（含 10min 自然到期） |
| 4 重启 B+C | startup 全分支 + NeedCaptcha submit 闭环 | #4 |
| 5 退出清 Cookie | logout 两条条目/jar/checkLogout 失败仍清 | #5 |
| 6 环境增删改/隔离 | base_url 校验/独立 jar/跨环境 Cookie 不泄漏 | #6（config 持久化人工） |
| 7 自签拒连/信任/指纹变更 | 本地真实握手：Strict 拒/Pinned 放行/不匹配拒/TOFU 零外发 | #7（真实自签环境 UI） |
| 8 能力拒绝中文提示 | 9 类判定 + 中文文案断言 | #8 抽查 |
| 9 凭证不进明文/日志 | Debug 脱敏断言（+ CODE-REVIEW 已过） | #9 |
| 10 Windows 实测 + 交叉编译 | release 重建 passed（Windows） | #10（CI 未 push；mac/Linux 实机明示除外） |
| 11 中文 IME | 不适用（必须人输） | #11 |

### change-report 5 项 not-run 闭合

| not-run 项 | 本阶段处置 |
|---|---|
| 中文 IME ×2（PT-01/PT-05） | 仍人工门禁 #11（锁屏/无真人输入无法自动） |
| Cookie 运行时往返 | **passed**（cookies.rs 5 用例，含 HttpOnly/会话级/reqwest 集成） |
| RSA 逐字节等价 | **passed（按复审口径：解密等价 + 结构等价）**——PKCS1v15 加密填充随机，逐字节等价不可能；以测试私钥断言 decrypt==值+rsa_code、240 分段顺序、末尾 flag 一次、随机性 |
| 环境会话运行时交互 | core 层 **passed**（会话隔离/登出/401）；UI 交互归 #6/#12 人工 |

### CR-001 回归（复审优先项）

- **core 层不变量 passed**：每环境独立引擎/jar（environments_have_isolated_sessions）、
  登出/401/提交成功的会话状态均在 core 调用内完成（logout/401/mismatch 用例）——守卫「会话先归位、
  陈旧仅跳过 UI」所依赖的前提成立。
- **UI 桥接守卫（run_env_core_inner）运行时回归：blocked → E2E #12（人工）**。可测性评估：
  守卫位于 `Context<RootView>` 的 `this.update` 闭包内，构造需 GPUI App/Window 运行时；
  gpui 0.3 虽有 `test-support` feature（TestAppContext），但启用需改 gpui 全栈 feature 统一，
  且 `RootView::new` 触发真实用户 config 加载/钥匙串 probe/真实网络启动检查——无安全生产缝，
  按 tester R3 不改生产代码造缝。reviewer 复审已独立静态重放确认污染路径切断（PASSED）；
  运行时验收以 #12 三场景（在途切换零污染/同环境不回归/配置管理流不回归）人工执行。
  **此项与 #1-#11 同属设计内人工门禁，非阶段阻塞**（派发指令明示该处置路径）。

## 四、未运行/阻塞项与剩余风险（如实标注）

| 项 | 状态 | 原因 | 替代/后续 |
|---|---|---|---|
| 真实服务器 E2E #1-#12 | not-run（人工门禁） | 需用户凭证运行时输入 + 真人交互（IME 必须人输）；禁止错误密码探测 | e2e-checklist.md 正式清单 + 步骤 + 凭证规则 |
| 锁定满 10min 自然到期重置 | not-run（时间门控） | 生产常量 600s，不注入时钟不改生产代码 | rebuild_client 重建归零等价 passed；E2E #3 步骤 5 顺带验证 |
| config.json 原子写/损坏备份重建 | not-run（无测试缝） | config_path() 全局指向真实用户配置目录，单测触碰会污染/覆盖用户配置 | E2E #6 步骤 4 人工核查；validate_base_url 纯函数已测 |
| CR-001 UI 桥接运行时回归 | blocked（GPUI 运行时）→ 人工 | 见 §三 | E2E #12；reviewer 静态重放已闭合 |
| mac/Linux 交叉编译 | blocked（工具链，沿用 TASK-03 结论） | aws-lc-sys 需目标平台 C 工具链，本机无 | CI 三端矩阵（**未 push，CI not-run**）；实机明示除外 |
| 完整公网 TLS/真实自签环境 UI 对话框 | not-run | 需真实自签环境 | 本地真实握手已覆盖判定与分类；E2E #7 |

剩余风险：真实服务器协议漂移（checkLogout 参数 HAR 未覆盖，best-effort 已容错，E2E 抓包核实）；
GPUI IME 边缘 bug（#11 失败即阻塞回报）；CR-001 运行时回归待 #12 人工确认；CI 三端构建待 push 触发。

## 五、观察项（非缺陷，不阻断；供 TASK-05 沉淀）

- **O-1 Windows 凭据管理器并发可见性缺失**：并行测试直压探针（12 线程×20 轮 set/get/delete，
  唯一 target）结果 `set_err=0 get_err=0 get_miss=4 del_err=0 del_miss=15`——无 API 错误，
  但并发下刚写入的条目对后续读/删短暂不可见（NoEntry）。**非 e9-core 逻辑缺陷**
  （SecretStore 仅委托；单线程全绿）；生产 GUI 为顺序用户操作，最坏情形 fail-safe
  （读缺失→重新登录；删缺失→条目残留，属已记录 P2 CR-002 语义）。测试侧以 keyring_guard
  串行化涉钥匙串用例解决。复现：`cargo test -p e9-core --test keyring_stress_probe -- --ignored --nocapture`。
- **O-2** cookie_store 0.22 serde 导出为 pretty JSON（尾换行），HttpOnly 保留在 raw_cookie 串内；
  往返不丢属性（已断言）。空 jar 导出为 `"[]\n"`。
- **O-3** 判定顺序、JS 真值语义（userid "0" 为真、0 为假）、msg 非字符串兜底等参考语义镜像全部
  运行时锁定（protocol.rs），后续协议改动须保持。

## 六、生产缺陷

**未发现。** 全部失败均为测试自身口径/隔离问题（§二），修复后全绿；无 developer 打回项。

## 七、产物与状态

- 本报告 + `04-e2e/added-cases.md`（文件清单/覆盖矩阵/运行前提）+ `04-e2e/e2e-checklist.md`
  （正式人工门禁清单 #1-#12，含凭证规则）。
- 新增/修改仅测试与测试支持文件（added-cases §一）；生产逻辑零改动；release 重建确认零影响。
- 状态：TASK-04 completed（必需测试全过、无关键阻塞；人工门禁为设计内后续步骤）；
  next_target = knowledge-engineer。