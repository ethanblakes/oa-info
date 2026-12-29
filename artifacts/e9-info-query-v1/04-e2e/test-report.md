---
task_id: e9-info-query-v1
stage: TASK-04
author: 测试工程师
date: 2026-12-25
run_mode: manual
---

# 测试报告：e9-info-query-v1（e9-info v2 只读查询工作台）

依据（上游输入）：
- `02-design/tech-design.md`（§5.4/§5.6/§5.7、§七 只读与安全边界、§九 测试与验证策略）
- `02-design/execution-plan.md`（PT-01~PT-06 acceptance / 需求 §6 验收覆盖映射）
- `03-code/change-report.md`（含 §九 CODE-REVIEW 修复轮）
- `03-code/review-report.md`（CR-001 闭合验证 + 遗留 P2 CR-003~006）
- `03-code/fixtures-source.md`（脱敏 HAR 素材）
- `03-code/e2e-checklist-draft.md`（真实环境人工 E2E 清单草稿）
- `01-requirement/requirement-report.md`（§6 验收 1–7）

---

## 1. 范围与结论摘要

| 项 | 结论 |
|----|------|
| 新增测试 | **91 个**（e9-core 集成测试 82 = 目录 15 + 解析 43 + 执行 24；e9-app 状态单测 9） |
| 自动化执行 | **passed 194 / failed 0 / ignored 1（既有 keyring_stress_probe 手工探针）**（`cargo test --workspace`） |
| 静态检查 | `cargo fmt --all -- --check` exit 0；`cargo clippy --workspace --all-targets -- -D warnings` exit 0；`cargo check --workspace` exit 0；`cargo build --release --workspace` exit 0 |
| 真实 E9 环境 E2E | **not-run（人工门禁）**：需真实 E9 会话凭证/管理员权限，自动化无法执行（见 §7） |
| GPUI 运行时相关应用逻辑 | **not-run（不适用单测）**：依赖 `Window`/`App`/`Context`，见 §8 |
| 生产代码修改 | **无**（仅新增 3 个测试文件 + 修改 1 个既有测试文件 `app_state_tests.rs`） |
| 生产缺陷 | **未发现**（无需打回 developer） |
| 阶段结论 | **TASK-04_completed** |

---

## 2. 现有测试体系（发现结果，沿用未引入新框架）

| 维度 | 现状 |
|------|------|
| 测试语言/runner | Rust 内置 `cargo test`（workspace resolver = 2） |
| e9-core 集成测试目录 | `crates/e9-core/tests/*.rs`（一文件一测试二进制），共享支持 `crates/e9-core/tests/common/mod.rs`：`MockServer`（`spawn(handler)`，127.0.0.1 随机端口，Drop 停止线程）、`RecordedRequest`（method/path/headers/body + `path_only()`/`header()`/`form_pairs()`/`form_value()`）、`MockResponse`（`json`/`json_value`/`status`/`redirect`/`with_header`/`with_body`）、`oa_client`/`oa_client_timeout`（`OaClient::with_client` 注入 + 手动重定向 + cookie jar）、`SessionJar`、`mod common;` 引用方式 |
| e9-core 单元测试 | `src/query/parse.rs` 内 `#[cfg(test)] mod tests`（4 个 CR-001 掩码回归，TASK-03 修复轮新增） |
| e9-app 测试 | 单二进制 crate：`app_state.rs` 末尾 `#[cfg(test)] #[path = "app_state_tests.rs"] mod app_state_tests;`（`use super::*`，纯数据变换，不创建 GPUI Window/App） |
| fixture 目录 | `crates/e9-core/tests/fixtures/`（现有 `captcha.jpg`）；本次样本直接内联于测试文件（脱敏 JSON，取自 `03-code/fixtures-source.md`），未新增二进制/大文件 fixture |
| 依赖 | 未改 `Cargo.toml`/`Cargo.lock`；未引入新 crate、新目录结构或新 runner |
| 既有测试 | e9-core 97 passed（含 4 个 parse 单测）+ 1 ignored（`keyring_stress_probe`，手工并发探针）；e9-app 6 passed |

---

## 3. 覆盖缺口识别（TASK-03 只准备素材、未写测试）

| 风险域 | 设计/TASK-03 状态 | TASK-04 处置 |
|--------|-------------------|--------------|
| 155 条目录闭合性、只读边界、钻取/条件引用、HAR 对照 | 仅 developer 一次性 Python 脚本核对，无持久化守护 | 新增 `query_catalog.rs` 15 项，永久守护（路径白名单 + 排除清单 + 计数/钻取/条件/default_from/fixed/Select/HAR 关键条目） |
| 解析纯函数（WeaTable/InlineTable/Rows/AppTree/Tabs/Detail/Conditions/entry key/failure_message/strip_html/mask） | 仅 4 个 parse 内嵌 CR-001 回归 | 新增 `query_parse.rs` 43 项，覆盖 fixtures-source §1–§10 全部样本与边界 |
| 通用执行器（build_filters、GET/POST 构造、__random__、WeaTable 两段式、counts 降级、条件预取/内嵌、drill 解析、错误映射、Referer） | 无测试 | 新增 `query_exec.rs` 24 项，基于 `tests/common` 本地 mock HTTP server（不访问外网） |
| 应用状态纯逻辑（reset/total_pages/has_next_page/selected_row/toggle/apply_conditions） | 无测试 | 在 `app_state_tests.rs` 追加 9 项（不触生产代码） |
| 真实 E9 环境端到端 | 人工门禁 | not-run（见 §7） |

---

## 4. 新增测试文件

| 文件（绝对路径） | 类型 | 测试数 | 说明 |
|------------------|------|--------|------|
| `E:/WorkSpace/Rust/e9-info/crates/e9-core/tests/query_catalog.rs` | 新增（集成测试，纯静态数据） | 15 | 目录闭合性 + 只读边界 + HAR 关键条目 |
| `E:/WorkSpace/Rust/e9-info/crates/e9-core/tests/query_parse.rs` | 新增（集成测试，纯函数） | 43 | fixtures-source 脱敏样本解析 + 掩码 + CR-001 回归 |
| `E:/WorkSpace/Rust/e9-info/crates/e9-core/tests/query_exec.rs` | 新增（集成测试，本地 mock HTTP） | 24 | 参数合并/钻取/两段式/错误透传/Referer |
| `E:/WorkSpace/Rust/e9-info/crates/e9-app/src/app_state_tests.rs` | 修改（既有测试文件，追加 9 个 `#[test]`） | 9（新增） | `QueryWorkbenchState` 纯方法 |

> 目录详单与场景覆盖矩阵见 `04-e2e/added-cases.md`。

---

## 5. 实际执行的命令与真实结果

执行环境：Windows 11，Git Bash，Rust workspace `E:/WorkSpace/Rust/e9-info`（无 git 仓库），日期 2026-12-25。
全部命令均在仓库根目录执行；未连接任何真实 E9 服务器，mock server 仅绑定 `127.0.0.1:0`（临时端口，进程内 Drop 关闭），无临时文件/临时目录残留。

### 5.1 新增/受影响范围（最窄先行）

| 顺序 | 命令 | 结果 |
|------|------|------|
| 1 | `cargo test -p e9-core --test query_catalog` | **PASS**：15 passed; 0 failed（0.00s） |
| 2 | `cargo test -p e9-core --test query_parse` | **PASS**：43 passed; 0 failed（0.00s） |
| 3 | `cargo test -p e9-core --test query_exec` | **PASS**：24 passed; 0 failed（0.43s） |
| 4 | `cargo test -p e9-app` | **PASS**：15 passed; 0 failed（既有 6 + 新增 9） |

### 5.2 全量与门禁

| 检查项 | 命令 | 结果 |
|--------|------|------|
| e9-core 独立构建（serde_json `BTreeMap` 键序） | `cargo test -p e9-core` | **PASS**：179 passed; 0 failed; 1 ignored（既有 keyring_stress_probe）；退出码 0 |
| 全 workspace（serde_json 启用 `preserve_order` 键序） | `cargo test --workspace` | **PASS**：194 passed; 0 failed; 1 ignored；退出码 0 |
| 格式 | `cargo fmt --all -- --check` | **PASS**（退出码 0） |
| Lint（含测试目标） | `cargo clippy --workspace --all-targets -- -D warnings` | **PASS**（退出码 0，0 warning） |
| 编译 | `cargo check --workspace` | **PASS**（退出码 0） |
| Release 构建 | `cargo build --release --workspace` | **PASS**（退出码 0，`Finished release profile`；`target/release/e9-info.exe` 存在） |

`cargo test --workspace` 分项（全部 `ok`，0 failed）：

| 测试目标 | passed | ignored |
|----------|--------|---------|
| e9-app `unittests src/main.rs` | 15（6 既有 + 9 新增） | 0 |
| e9-core `unittests src/lib.rs` | 4（含 TASK-03 parse 掩码回归 4） | 0 |
| `config_validate` | 2 | 0 |
| `cookies` | 5 | 0 |
| `http_redirect` | 16 | 0 |
| `keyring_stress_probe` | 0 | 1（既有手工探针） |
| `login_guards` | 12 | 0 |
| `protocol` | 18 | 0 |
| `query_catalog`（新增） | 15 | 0 |
| `query_exec`（新增） | 24 | 0 |
| `query_parse`（新增） | 43 | 0 |
| `rsa_transform` | 11 | 0 |
| `secrets_roundtrip` | 4 | 0 |
| `session_startup` | 15 | 0 |
| `tls` | 10 | 0 |
| Doc-tests | 0 | 0 |
| **合计** | **194** | **1** |

> 说明：`cargo test -p e9-core`（179 passed）与 `cargo test --workspace`（194 passed）均在真实执行中通过；测试对推断列/Detail 行顺序一律按列键集合/字段名查找断言，两种 `serde_json::Map` 构建（BTreeMap / preserve_order）下结果一致。
> 静态检查与编译只证明代码质量与可构建性，**不计为**集成/E2E 已通过。

---

## 6. 测试执行过程中的发现与处理

### 6.1 测试期望修正（非生产缺陷）

| 现象 | 定位 | 结论 |
|------|------|------|
| `build_filters` 用例断言首次失败：输入含显式 `appidForAppname="x"` 时输出 `"x"`（非回退 `"48"`） | 测试期望写错：用户显式参数优先于 `default_from` 是设计行为（tech-design §5.6：用户值 > default > default_from） | 修正测试用例（拆成「首键优先」「显式值优先于 default_from」两段） |
| 「连接已关闭的本地端口 → Network」在 Windows 上实际得到 `Timeout` | Windows 回环对已关闭端口重传 SYN 约 2.04s 才拒绝，恰好触发测试 client `connect_timeout=2s` → `classify_reqwest_error` 判为 `Timeout`（映射符合设计） | 改用 `http://127.0.0.1:0`（本机立即 `WSAEADDRNOTAVAIL`）稳定覆盖 `Network` 分支；另单独覆盖 `Timeout`（mock 延迟 400ms + 80ms 超时） |

### 6.2 观察项（不阻塞，供后续版本/人工 E2E 关注）

1. **`LDAP ID` 参数标签为 ASCII**：`int.ldap.custominterface.list`、`int.ldap.useraccount.list` 的 `ldapid` 标签为 `LDAP ID`（含技术缩写，不含中文），与 PT-02 acceptance 字面「所有 title/note/label 为简体中文」略有出入；`title`/`note`/`columns_hint` 标题/钻取标签均为中文。属文案细节，未作为缺陷打回。
2. **`wf.path.tabs`（#130）`tabs` 详情值样本 195 字符**：未达 200 字符截断阈值，fixtures-source §8.3「截断 200 字符」的表述对最小样本不触发；测试按「紧凑 JSON 截断 200 字符」公式断言（`char_count <= 200` 时原样），截断行为另由 >200 字符的长字符串用例覆盖。
3. **`int.datasource.list` 的 EntryKey = `TypedDatasString`**（取顶层 `datas` 字符串），与 `analysis/har-modeling-api-catalog.md` 第 205 行文字「`getList`(→sessionkey)」措辞不同；以 tech-design §6.4 为权威。真实服务器返回字段形态属残余风险，列入人工 E2E 核对项。
4. **CR-004 现状被测试固化**：非 WeaTable 结果 `page_size = rows.len().max(1)`（如 1 行 → `page_size=1`），测试按当前设计与实现断言；代码审查已记为遗留 P2（不影响功能/安全）。
5. **CR-003/CR-005/CR-006（P2 遗留）**：均涉及 `query_view` 渲染缓存、`QueryWorkbenchState` 条件字段合并删除、失败时保留旧行——强依赖 GPUI 运行时或结构契约变更，本阶段未新增自动化用例（不阻塞）。
6. **测试环境说明**：mock server 单线程串行处理请求，足够覆盖顺序断言（条件预取 → 入口 → datas → counts）；未做并发/压测。

---

## 7. 未运行项（真实 E9 环境 E2E —— 人工门禁，not-run）

| 项 | 状态 | 阻塞原因 |
|----|------|----------|
| 真实 E9 环境登录后四类查询端到端（需求 §6 验收 1–4、6） | **not-run** | 需真实 E9 地址 + 有效账号/密码/验证码（运行时输入）与流程/建模后台查询权限；自动化禁止使用真实凭证，也无法在无会话条件下验证 |
| 401 会话失效回登录（真实服务端删会话） | **not-run** | 需真实会话由服务端注销（或管理员操作）；自动化仅以 mock 401 覆盖 `execute → SessionExpired` 透传（已 passed） |
| 403 无权限（真实小号） | **not-run** | 需无权限测试账号；自动化仅以 mock 403 覆盖（已 passed） |
| 日志/配置无 body/Cookie/表单值（运行后检查 `%APPDATA%\e9-info\logs\app.log`） | **not-run** | 需人工完成真实查询后检查日志文件；静态审查 + 代码检索已在 CODE-REVIEW 覆盖 |
| 大响应（80–100KB 条件/表单）渲染与滚动性能 | **not-run** | 真实响应体积依赖服务器；自动化 fixture 为最小脱敏片段 |
| `Referer: /wui/engine.html` 与 `menuIds/menuPathIds` 服务器相关性 | **not-run** | 需真实服务器核对（常量集中，单点可改） |

### 7.1 人工运行步骤（依据 `03-code/e2e-checklist-draft.md` 正式化）

凭证规则：真实账号/密码/验证码仅在应用登录界面**运行时输入**；不写入代码、文档、fixture、日志、截图或记录；会话 Cookie 由应用自动携带，不导出。每项记录：平台/构建版本/日期/结果（通过/失败/阻塞）/现象（不含凭证）。

1. 构建并启动：`cargo run -p e9-app`（或 `target/release/e9-info.exe`），在登录界面输入测试环境地址与凭证登录。
2. **#1 导航与通用查询**：侧边栏显示「账号信息」+ 四分类（系统与角色 20 / 流程管理 44 / 建模引擎 60 / 集成中心 31）可展开收起；点击「角色页签」等无参条目自动查询并展示动态表格；验证行选中详情/原始 JSON/分页/空态/错误中文提示/退出登录清空状态。
3. **#2 系统角色**：角色列表（条件筛选 `sys.role.cond`、总数 `counts.count`、分页）；行钻取功能权限/机构权限/成员/角色详情；必填缺失（直接打开「角色功能权限列表」点查询）提示「请填写必填参数」。
4. **#3 流程管理**：流程类型列表（总数/筛选/分页）；流程路径列表（`menuIds/menuPathIds` 固定参数生效性、按条件筛选、分页）；行钻取节点列表 → 前/后附加操作、节点编辑列表、Action 条件/表单；表单字段（表结构）与字段详情；流程图 XML 以文本展示；公共选择项列表（入口内嵌 `conditioninfo`）→ 选项。
5. **#4 建模引擎**：应用树 → 模块列表/详情/权限/默认值/联动等；建模表单 → 子表/字段分页（表结构，`columns_hint` 列）/索引；查询列表 → 详情/脚本/快捷搜索/字段分页；浏览按钮 → 详情/列表项/字段分页；二次密码列表与接口配置详情敏感键显示 `******`。
6. **#5 只读/掩码/日志**：确认界面无写操作入口；随机 2–3 项检查原始 JSON 中 `password/token/secret/...pwd` 为 `******`；查询后检查 `%APPDATA%\e9-info\logs\app.log` 无账号/密码/Cookie/响应体/表单值（仅事件、item id、page、ok/错误变体）；`config.json` 无敏感信息。
7. **#6 会话与错误**：连续跨分类查询无需重复登录；在 OA 网页端退出同账号会话后再查询 → 回登录界面且查询状态清空；如具备无权限测试账号 → 403 显示「当前 OA 账号无权访问此接口。」并停留当前条目；断网/不可达 → 中文网络/超时提示；恢复后重试成功。
8. 记录结论并回报现象（不含凭证）；若 `menuIds/menuPathIds` 或 `Referer` 导致路径列表/条件为空或异常，记录服务器响应特征（脱敏）回报调整目录常量。

### 7.2 自动化已覆盖的替代检查（不计为 E2E 通过）

- `execute` 遇 401 → `SessionExpired`（入口 / 条件预取 / datas / counts 四路径）、403 → `NoPermission`、500 → `HttpStatus(500)`、非 JSON → `InvalidJson`、连接失败 → `Network`、超时 → `Timeout`（mock HTTP，`query_exec.rs`）。
- `Referer` 头为 `<base>/wui/engine.html`、非法 Referer 回退 `/wui/index.html`、`X-Requested-With: XMLHttpRequest`（mock HTTP 请求头断言）。
- WeaTable 首查顺序与 `dataKey/current/sortParams/pageSize` 表单、`data_key` 复用跳过入口、counts 非 401 失败降级 / 401 透传（mock HTTP）。
- `missing required → MissingParam` 且不发请求；`build_filters` 的 fixed/default/default_from/额外筛选；`resolve_drill_params` 目录实际钻取映射（`wf.path.list → wf.node.list / wf.form.fields`、`cube.app.list → cube.mode.list`、`cube.mode.list → cube.mode.info`、`wf.node.list → wf.node.pre.addin`）。

---

## 8. 无法单测（强依赖 GPUI 运行时）的 not-run 清单

| 逻辑 | 位置 | 原因 | 替代验证 |
|------|------|------|----------|
| `QueryWorkbenchState::collect_filters(&self, cx: &App)` | `crates/e9-app/src/query_state.rs` | 需要 GPUI `App` 实例（`InputState::value()` 读 `App`）；workspace 未启用 gpui test-support、禁止新增依赖 | 人工 E2E #1（筛选输入 → 查询） |
| `QueryWorkbenchState::set_param_inputs` / `sync_pending_inputs` | 同上 | 需要 `&mut Window` + `&mut Context<RootView>` 创建 `Entity<InputState>` | 人工 E2E #1/#2（筛选区渲染、条件字段合并、重置） |
| `RootView::on_query_*` 13 个处理器、`open_query_item`/`run_query`/`apply_query_outcome`、6 处 `reset_all` 挂钩、`Render::render` 的 `sync_pending_inputs` | `crates/e9-app/src/app_state.rs` | 需 GPUI `Context<RootView>` 运行时与事件循环；不构建 GPUI Window 无法调用 | 人工 E2E #1/#2/#6（自动查询、busy 防重入、401 回登录、重置、钻取/返回） |
| `query_view.rs` / `main_view.rs` 渲染（表格/分页条/JSON 面板/侧边栏） | `crates/e9-app/src/ui/*` | GPUI 视图渲染需完整 App/Window 与平台后端 | 人工 E2E #1–#4（界面与交互） |

> 已单测覆盖的 `QueryWorkbenchState` 纯方法：`new`/`default`、`reset_all`、`reset_result`、`toggle_category`、`apply_conditions`、`selected_row_value`、`total_pages`、`has_next_page`（`app_state_tests.rs` 9 项，passed）。

---

## 9. 剩余风险

| # | 风险 | 影响 | 缓解/后续 |
|---|------|------|-----------|
| 1 | `Referer: /wui/engine.html` 服务器相关性未在真实环境验证 | 中 | 常量 `http::QUERY_REFERER` 单点；人工 E2E #1/#3 核对；mock 测试已锁定请求头行为 |
| 2 | `menuIds/menuPathIds = 10001,10023,120` 为抓包环境常量 | 中 | 目录 `wf.path.list.fixed` 集中；人工 E2E #3 核对 |
| 3 | 入口 key 形态（尤其 `int.datasource.list` 用 `TypedDatasString` 读 `datas`，HAR 目录文字写 `sessionkey`）与真实服务器可能不一致 | 中 | 人工 E2E #4（集成中心数据源列表）；如失败按实际响应调整目录 `pipeline` |
| 4 | 条件 `domkey` 与入口筛选参数名一致性（真实全量条件字段） | 中 | 人工 E2E #2/#3/#4 逐类筛选；不匹配时在条目 `params` 显式映射 |
| 5 | ByPage 类响应实际列名与 `columns_hint` 差异 | 低 | hint 仅优先，缺失时回退行内键名；raw/JSON 详情可见原始键 |
| 6 | 80–100KB 大响应渲染性能（CR-003 遗留：JSON 面板每次 render `to_string_pretty`） | 中 | 自动化未覆盖大响应；人工 E2E 观察大条件/表单页；后续版本引入缓存 |
| 7 | CR-005（条件字段合并无删除）/ CR-006（失败保留旧结果行）遗留 P2 | 低 | 无数据泄漏（旧数据已掩码）；人工 E2E 观察；后续版本修复 |
| 8 | 自动化 mock 仅覆盖顺序请求；真实环境的 Cookie 过期、重定向、并发交互未覆盖 | 中 | 复用既有 `OaClient` 语义（既有 `http_redirect` 16 / `protocol` 18 / `session_startup` 15 / `tls` 10 等测试 passed）；人工 E2E #6 |
| 9 | 测试数据为最小脱敏片段，未覆盖真实响应的所有字段组合 | 低 | 通用解析兜底（未知结构回退 Detail）；人工 E2E 观察异常响应 |
| 10 | 未在 macOS/Linux 实机执行（沿用 v1 除外项） | 低 | CI 构建（沿用既有策略）；单测平台无关（仅 mock 本地回环） |

---

## 10. 自检

| 项 | 结果 |
|----|------|
| 只新增/修改测试与测试支持文件，未修改生产代码 | PASS：实际改动 = `crates/e9-core/tests/query_catalog.rs`（新增）、`query_parse.rs`（新增）、`query_exec.rs`（新增）、`crates/e9-app/src/app_state_tests.rs`（修改）；`Cargo.toml`/`Cargo.lock` 未改 |
| 沿用项目原生体系（目录/命名/fixture/runner） | PASS：`crates/e9-core/tests/<feature>.rs` + `mod common;` + `spawn`/`MockResponse`/`oa_client`；e9-app 沿用 `app_state_tests.rs` `#[cfg(test)]` 模块；无新框架/重依赖 |
| 按风险选择最窄测试层级 | PASS：纯函数/状态 → 单测/集成测试（e9-core tests + e9-app 单测）；模块边界/HTTP 合同 → mock HTTP 集成测试；真实用户旅程 → 人工 E2E 门禁 |
| 测试数据隔离与可重复 | PASS：mock server 绑定 `127.0.0.1:0` 临时端口并 Drop 关闭；无临时文件/目录写入；无环境变量/密钥/Cookie/真实凭证；样本均为脱敏占位值（`DEMO-*`/`示例*`） |
| 真实执行并如实记录 | PASS：命令均为实际运行（退出码与计数见 §5）；未运行项明确标注 not-run（§7/§8）；静态检查未计为 E2E |
| 阶段目录所有权 | PASS：TASK-04 产物仅写入 `04-e2e/`（test-report.md、added-cases.md）与测试文件；未改 `01-requirement/`、`02-design/`、`03-code/` 既有产物 |
| 失败项处理 | 无必需测试失败；无生产缺陷 |
| **结论** | **TASK-04_completed** → `next_target = knowledge-engineer` |
