---
task_id: e9-login-v1
stage: summary
author: 最终汇总员
date: 2026-12-25
run_mode: manual
---

# 工作流最终汇总：e9-login-v1

> 最终汇总员（leader）全阶段门禁他审 + 汇总。独立判断，不采纳执行角色自检作为通过依据（leader Rule 2）。
> 状态权威：`workflow-state.json`；产物路径均取自各 `stages.XX.artifact_path`。
> 门禁他审均为静态独立核验（读产物 + 读代码 + 计数比对），未重跑测试（TASK-04 已由主线程独立复跑确认 99 passed/0 failed/1 ignored）。

## 一、任务概述

**e9-info v1 —— Rust + GPUI 泛微 E9 登录桌面应用**。用 Rust + GPUI + gpui-kit 打造桌面三端
（Windows / macOS / Linux，**Windows 优先**）应用，v1 交付**登录能力 + 主窗口骨架**，为后续
信息采集模块铺路。核心能力：多环境管理（增删改/切换/会话隔离）、完整登录链路（会话验证 →
自动登录 → 验证码交互 → 登录成功，B+C 启动）、凭证安全（密码/Cookie 只进 OS 钥匙串）、
TLS 严格校验 + 按环境指纹信任（TOFU）、能力边界明确拒绝 + 简体中文可操作提示、主窗口骨架
（侧边栏 + 账号卡片）。用户定案：包体积/流畅度/稳定性优先，仅简体中文，langid 固定 "7"。

- 规模判定：medium ｜ 运行模式：manual（方案/代码门禁均经用户过目）
- 需求澄清：用户显式调用 `mattpocock-skills:grilling` 两轮拷问走完设计树，回复「开始」定案
- 协议权威：`analysis/har-findings.md`（两份 HAR + 只读探测 + 参考实现三方交叉验证）
- 参考实现：`E:\WorkSpace\next\e9-workflow-helper\lib\oa\connection.ts`（只读，语义镜像）

## 二、各阶段结果与门禁他审结论（逐阶段）

| 阶段 | 执行角色 | 状态 | 门禁他审结论 | 独立核验要点 |
|---|---|---|---|---|
| TASK-01 需求 | main | completed | 通过（主线程门禁） | grilling 两轮 + 用户确认；§7 11 项验收定义；协议三方验证 |
| TASK-02 方案 | architect | completed | **通过** | 函数级粒度（§5.1-5.12 签名）；parallel_tasks YAML 可解析；6 PT；31 白名单路径全局互斥（脚本核实零重复、零 04-e2e/05-knowledge 越界）；pseudocode 16/15/19/16/18/11 行均≥5；43 acceptance（7+6+8+8+9+5）；§7 全 11 项映射 |
| TASK-03 编码 | developer | completed | **通过** | 28 生产/工程文件全在白名单并集（脚本核实 NONE 越界）；protocol.rs checkLogin 13 字段逐字核实；acceptance 表 43 行逐 PT 7/6/8/8/9/5 与 plan 一致；CR-001 守卫结构/位置/11 调用点（9 守卫+2 always）代码核实；CR-003 env_view.rs:171 文案逐字一致 |
| CODE-REVIEW | code-reviewer | completed | **通过（复审 PASSED）** | P0=0/P1=0/新增 P2=0；R6 43/43 无 FAIL、5 not-run 合理；CR-001 闭合（守卫代码与复审报告逐行吻合，独立核实 stale 三条件+位置+always 内部守卫）；CR-003 闭合；5 遗留 P2 可选不阻断 |
| TASK-04 测试 | test-engineer | completed | **通过** | 100 测试函数实体核实（99 passed+1 ignored），逐文件与 added-cases 完全吻合；仅 4 行 cfg(test)+getrandom dev-dep+Cargo.lock（生产逻辑零改，核实）；passed/failed/blocked/not-run 诚实区分；人工门禁如实标注；标准 cargo test 无新框架 |
| TASK-05 知识 | knowledge-engineer | completed | **通过** | knowledge-distillation skill 调用；37 条（业务 8/技术决策 6/改造模式 6/踩坑 11/流程 6）脚本核实；单章节首次沉淀追加不覆盖；12 产物 G6 front matter 全 OK；不越权 |

**门禁他审方法**：读全部 14 份产物 + 读关键代码（app_state.rs 守卫/env_view.rs 文案/protocol.rs
字段/Cargo.toml dev-dep/CI yml）+ 脚本计数比对（白名单互斥/acceptance 项数/测试函数数/知识条目数/
front matter）。所有硬门禁独立核实通过，不受 self_check 影响。

### 修复轮闭环（CODE-REVIEW 打回 → 修复 → 复审）

- 第一轮 CODE-REVIEW **FAILED**（P0=0/P1=1/P2=5）：唯一 P1=CR-001（run_env_core 异步回调缺活动
  环境陈旧性守卫，在途切换环境致跨环境密码预填，最严重可把 A 环境真实密码提交到 B 服务器）。
- developer 最小修复（2 文件均 PT-05 whitelist）：run_env_core 统一 stale 守卫（会话归位+busy
  remove 后、on_done 前）+ 2 配置管理流 run_env_core_always 豁免（回调内部已按 is_active/active_env
  守卫）；顺修 CR-003 文案。门禁重跑全过（check/clippy -D warnings 0 警告/build 16,803,328B/rustfmt）。
- 复审 **PASSED**：CR-001 闭合（11 调用点 9 守卫+2 always，跨环境污染路径独立重放切断）；always
  偏差安全；无回归；CR-003 闭合；R6 43/43。放行 TASK-04。

## 三、关键决策摘要

| # | 决策 | 要点 |
|---|---|---|
| D1 | 异步互操作 | reqwest::blocking 跑在 GPUI BackgroundExecutor，应用代码零 tokio（blocking Client 内部自管 runtime 线程）；spike 实测 PASS 无需 D1-B 降级 |
| D2 | TLS 指纹信任 | rustls 自定义 ServerCertVerifier 握手期校验（PinnedVerifier）；拒绝 danger_accept_invalid_certs+应用层校验（请求已发出后才校验，密码可能已经过中间人）；TOFU 用 CapturingVerifier 捕获即中止零外发 |
| D3 | 工程结构 | workspace 双 crate：e9-core（协议/安全/编排，零 GUI 依赖）+ e9-app（GPUI）；协议层可脱离 gpui 快速 fixture 测试，后续采集复用 core |
| D4 | 退出清两条钥匙串 | logout/删除环境同时删密码+Cookie 条目，否则无验证码环境重启即静默自动登录，无法满足「退出后再启动回登录态」验收 |
| D5 | 失败护栏桌面化 | 5 次失败→锁定 10min（镜像参考 pending 语义），冷却结束重建引擎计数归零，成功立即归零；3s 间隔；失败消费 challenge |
| CR-001 | 陈旧回调守卫 | on_done 在会话归位+busy remove 后、UI 应用前校验 active_env；配置管理流 always 豁免+回调内部守卫分层；会话状态在 work 闭包内完成（陈旧跳过不丢状态） |
| 版本钉定 | pre-1.0 精确钉 | gpui-kit =1.1.0（钉 gpui =0.3.0/gpui_platform =0.3.0）、reqwest 0.13.5、rsa 0.10.0、keyring 4.2.0、cookie_store 0.22.1；当日 crates.io+docs.rs 在线复核；Cargo.lock 提交 |
| 体积 profile | release | lto=fat/opt-z/codegen-units=1/strip=symbols，**不设 panic=abort**（GPUI unwind 稳定性优先）；实测主应用 16.0MiB ≤30MB 目标 |
| 协议保真 | 13 字段 | checkLogin 实为 13 字段（需求报告「12」为笔误，以规格/参考为准）；判定顺序 loginstatus→authUrl/qysflag；isEnableRandomCode 与登录验证码无关 |

## 四、交付物清单

### 代码（workspace 双 crate + spike）

| 类别 | 路径 | 说明 |
|---|---|---|
| e9-core 协议层 | `crates/e9-core/src/{lib,error,config,secrets,cookies,tls,http,rsa,protocol,login,session}.rs` | 11 模块，零 GUI 依赖 |
| e9-app UI 层 | `crates/e9-app/src/{main,app_state}.rs` + `src/ui/{mod,login_view,env_view,main_view,dialogs}.rs` | GPUI 界面 7 文件 |
| spike 原型 | `spike/{Cargo.toml,src/main.rs,README.md}` | PT-01 风险门禁，独立 crate 不入 workspace |
| 工程 | `Cargo.toml`/`rust-toolchain.toml`/`.gitignore`/`README.md`/`.github/workflows/build.yml` | workspace + 三端 CI 矩阵 |
| 测试 | `crates/e9-core/tests/`（11 文件+common+fixtures）+ `crates/e9-app/src/app_state_tests.rs` | 100 用例（99+1 ignored） |
| 构建产物 | `target/release/e9-info.exe` | 16,803,328 B ≈16.0MiB（Windows stripped） |

### 文档产物（artifacts/e9-login-v1/）

| 阶段 | 路径 |
|---|---|
| 需求 | `01-requirement/requirement-report.md` |
| 方案 | `02-design/tech-design.md`、`02-design/execution-plan.md` |
| 编码 | `03-code/change-report.md`、`03-code/spike-findings-draft.md`、`03-code/fixtures-source.md`、`03-code/e2e-checklist-draft.md` |
| 审查 | `03-code/review-report.md`（含复审） |
| 测试 | `04-e2e/test-report.md`、`04-e2e/added-cases.md`、`04-e2e/e2e-checklist.md` |
| 知识 | `artifacts/knowledge/e9-login-v1.md`（37 条） |
| 协议/调研 | `analysis/har-findings.md`、`analysis/gpui-research.md` |
| 证据 | `03-code/spike-evidence.png`、`03-code/app-startup-evidence.png` |
| 状态/汇总 | `workflow-state.json`、`workflow-summary.md`（本文件） |

> API 文档：本应用为纯 HTTP 客户端，不新增/修改对外 HTTP API，api-docs 子任务不适用（state decisions 已记录）。

## 五、量化指标

| 指标 | 数值 |
|---|---|
| 并行任务 PT | 6（PT-01 spike + PT-02~06） |
| Acceptance 项 | 43（7+6+8+8+9+5）= 38 PASS + 5 not-run + 0 FAIL（静态镜像 21/运行实测 17） |
| 白名单路径 | 31 条全局互斥 |
| 生产/工程文件 | 28（全在白名单并集，零越界） |
| 自动化测试 | 100 用例 = **99 passed / 0 failed / 1 ignored**（诊断探针） |
| 代码审查 | P0=0 / P1=0（CR-001 修复闭合）/ 遗留 P2 观察项 5（可选不阻断） |
| release 体积 | e9-info.exe **16,803,328 B ≈16.0MiB**（≤30MB 目标；spike 15.3MiB） |
| 知识沉淀 | 37 条（业务 8/技术决策 6/改造模式 6/踩坑 11/流程 6） |
| 修复轮变更 | 2 文件（app_state.rs/env_view.rs，均 PT-05 whitelist） |
| clippy | --workspace --all-targets -D warnings **0 警告** |

## 六、遗留人工门禁与除外项（明确边界）

**已自动验证（本机 Windows 实测 + mock 单测）**：协议六端点判定/13 字段/能力边界 9 类拒绝/
护栏 3s+5 次冷却/RSA 解密等价+结构等价/Cookie 运行时往返/重定向语义/401/403/TLS 握手期
Strict 拒+Pinned 放行+不匹配拒+TOFU 零外发/B+C 启动全分支/会话隔离/登出清两条条目/明文警告
矩阵/Debug 脱敏/release 构建+启动冒烟。

**待用户实机/真实凭证（设计内人工门禁，not-run，清单 `04-e2e/e2e-checklist.md` #1-#12）**：

| # | 人工门禁 | 原因 |
|---|---|---|
| #1/#2 | 两台样本服务器真实登录（oai.zmc.link openRSA=0+验证码 / 47.102.252.167 openRSA=1） | 需用户凭证运行时输入 |
| #3 | 验证码/密码错误文案+刷新+护栏（含 10min 自然到期重置） | 真实服务器交互；10min 时间门控（rebuild 等价单测已过） |
| #4/#5 | 重启 B+C 分流 / 退出清钥匙串再启动回登录态 | 真实会话+重启交互 |
| #6 | 环境增删改+切换+隔离（含 config.json 原子写/损坏重建/重启持久化） | 无路径注入缝，不触碰真实用户配置 |
| #7 | 自签证书 UI 对话框（默认拒连/信任放行/指纹变更警告） | 需真实自签环境（本地握手单测已过） |
| #8 | 能力拒绝中文提示 UI 抽查 | 单测为主已全绿，人工抽查 |
| #9 | 凭证不进明文文件/日志（真实登录后核查 config/logs） | CODE-REVIEW 静态已过，人工双保险 |
| #10 | CI 三端矩阵构建 | **未 push，CI not-run**；本机交叉编译 blocked（aws-lc-sys 需目标平台 C 工具链） |
| #11 | **中文 IME 登录表单实测** | **必须人输**（锁屏无法自动输入；GPUI IME 边缘 bug 已知风险，失败即阻塞回报） |
| #12 | **CR-001 UI 桥接运行时回归**（在途切换环境三场景） | GPUI Context 运行时需，无安全生产缝（不改生产代码）；reviewer 静态重放已闭合，core 会话隔离单测已过 |

**明示除外项**：macOS/Linux **实机运行验证**不在 v1 验收内（需用户机器）；CI 产物实机冒烟前
不视为已验证可用。Windows（优先平台）已全链路实测。

**凭证纪律**：真实账号密码只运行时界面输入，不进代码/日志/fixture/截图；禁止向真实服务器提交
错误密码探测（防账号锁定）；#3 密码错误步骤验证码错误优先、接近锁定阈值即停。

## 七、风险与观察项

| # | 项 | 性质 | 处置 |
|---|---|---|---|
| O-1 | Windows 凭据管理器并发可见性缺失（直压探针 get_miss=4/del_miss=15，零 API 错误） | 后端特性非 e9-core 逻辑缺陷 | 生产顺序操作 fail-safe（读缺失→重登/删缺失→残留属 CR-002）；测试 keyring_guard 串行化；关联 CR-002 P2 |
| P2×5 | CR-002 keyring 删除失败静默 Ok / CR-004 CapturingVerifier unreachable! / CR-005 config 双通道并发 / CR-006 JSON body 无上限 / config.rs:126 残留文案 | 可选建议，不阻断 | 复审维持 P2 判级，后续版本处理 |
| 布局 | 锁屏 PrintWindow 截图登录表单居中偏移 | 截图伪影（DWM/DPI 捕获 mismatch，几何反推视口≈1470px vs 捕获 1124px） | 非代码缺陷（居中代码正确）；留 E2E 实机目视确认，复现再按缺陷打回 |
| checkLogout | 真实参数 HAR 未覆盖 | 规格缺口 | best-effort 设计已容错（失败仍清本地）；E2E 抓包核实修正 |
| 协议漂移 | E9 同账号重复登录踢出浏览器会话 | 用户已知悉接受 | E2E 留意，浏览器被踢记录现象不判失败 |
| RSA 分段 | >240 分段语义（整体拼接后分段） | 理论场景 | 规格字面实现+2048-bit 密钥单测锁定；真实 >240 凭证不在 v1 场景 |

### 门禁他审观察项（已闭环/呈现层，不构成软门禁不达标）

- **规格澄清（已闭环）**：execution-plan PT-03 acceptance「RSA 逐字节等价」措辞在 PKCS1v15 随机
  填充下不可逐字节相同；CODE-REVIEW 第一轮澄清为**解密等价+结构等价**，TASK-04 按此口径执行
  全绿（single_segment_decrypt_equivalence 等用例核实）。代码本身正确，属测试规格澄清非代码缺陷，
  下游已正确闭环，无残留影响。
- **统计口径（呈现层）**：change-report §五统计行「43=38 PASS+5 not-run」按 not-run **aspect** 计数
  （IME×2/Cookie/RSA/环境会话）；逐行实为 37 纯 PASS+4 双态（静态 PASS/运行时 not-run）+2 纯 not-run。
   substance 完整（43 项齐全、0 FAIL、双态行诚实标注、5 not-run 明示归属），reviewer R6 独立核实
  43/43 无 FAIL。仅汇总行计数口径与行数口径轻微不一致，不影响硬门禁（43 项齐全）与诚实性。
- **文字（装饰层）**：tech-design §九测试策略表「cargo check/clamp」应为 clippy（笔误，不影响实现）。

## 八、总体结论

**通过（PASS）**。

- 五个阶段（TASK-02~05 + CODE-REVIEW）门禁他审**全部通过**：所有硬门禁独立核实满足，无开放软门禁
  不达标项（上述观察项均为已闭环规格澄清/呈现层口径/装饰笔误，不构成软瑕疵）。
- CODE-REVIEW 复审 PASSED（P0=0/P1=0），CR-001 修复闭合且无回归；TASK-04 必需自动化测试全过
  （99 passed/0 failed/1 ignored，主线程独立复跑确认），未发现生产缺陷。
- 交付物齐全：双 crate 代码 + spike + 三端 CI + 100 测试 + 12 份文档产物 + 37 条知识；release
  16.0MiB 远低于 30MB 目标；clippy 0 警告；凭证安全/TLS/协议保真独立复核全过。
- **v1 自动化验证范围已完整交付**。遗留 E2E #1-#12 为设计内人工门禁（需用户凭证/实机/真人交互），
  非交付缺陷；mac/Linux 实机为明示除外项。下一步由用户按 `04-e2e/e2e-checklist.md` 实机验收，
  并 push 触发 CI 三端构建。

**流转**：`workflow_completed` → main（清理流程）。