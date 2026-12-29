---
task_id: e9-info-query-v1
stage: summary
author: 最终汇总员
date: 2026-12-25
run_mode: manual
---

# 最终汇总：e9-info-query-v1 —— E9 流程-建模只读查询工作台（e9-info v2）

## 1. 任务信息

| 项 | 值 |
|----|----|
| task_id / task_slug | `e9-info-query-v1` |
| size_class | `medium`（multi-agent 流程，SOLO 跳过） |
| run_mode | `manual`（TASK-02 / CODE-REVIEW / TASK-04 三处人工门禁均由用户确认通过） |
| 任务目标 | 分析 `E:\Download\流程-建模.har`（981 请求 / 195 个非静态接口组），将其中只读查询接口分门别类接入 Rust + GPUI 桌面应用 `e9-info`，登录后复用当前会话直接查询 |
| 最终结论 | **passed**（自动化门禁与代码审查全部通过；真实 E9 环境 E2E 为人工门禁 not-run；遗留 P2 4 项非阻塞） |
| 汇总时间 | 2026-12-25T07:41:43+0000 |

### 1.1 时间线（按 `workflow-state.json` 记录）

| 阶段 | 执行者 | 开始 | 完成 | 结果 |
|------|--------|------|------|------|
| TASK-01 需求分析 + brainstorming 澄清 | main | 13:58:00 | 14:05:00 | completed（Q1 四类全纳入 / Q2 通用表格+钻取，用户确认） |
| TASK-02 技术方案 + 执行计划 | architect | 14:06:00 | 14:08:43 | completed（155 条目录、6 PT / 23 白名单路径、43 acceptance），用户批准 → TASK-03 |
| TASK-03 代码实现 | developer | 14:22 派发（state 记录 started_at 15:12:00） | 15:04:33（retry_count=1） | completed（首轮 43/43 PASS；修复轮闭合 CR-001/CR-002） |
| CODE-REVIEW 代码审查 | code-reviewer | 14:57 派发 | 15:36:00（retry 1） | 首轮 failed（P0 CR-001）→ 修复 → 复审 **PASSED**（P0=0 / P1=0 / P2 遗留 4） |
| TASK-04 测试 | test-engineer | 15:42 派发（state 记录 started_at 15:40:00） | 15:23:35 | completed（新增 91 测试；194 passed / 0 failed / 1 ignored；真实 E2E not-run 人工门禁） |
| TASK-05 知识沉淀 | knowledge-engineer | 16:00:00 | 15:41:14 | completed（新建全局知识文件，6 节 38 条） |
| summary 最终汇总 | leader | — | 2026-12-25T07:41:43+0000 | completed |

> 记录说明：state 中 TASK-03/TASK-04/TASK-05 的 `started_at` 与 `completed_at`（及 decisions 时间）存在跨 agent 时钟漂移导致的小时级不一致，本汇总按 state 原值列示，未修改任何阶段字段。

## 2. 产物链接

| 阶段 | 产物 | 路径 |
|------|------|------|
| TASK-01 | 需求报告 | `E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/01-requirement/requirement-report.md` |
| — | Phase 0 扫描 | `E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/01-requirement/phase0-scan.md` |
| TASK-02 | 技术方案 | `E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/02-design/tech-design.md` |
| TASK-02 | 执行计划 | `E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/02-design/execution-plan.md` |
| TASK-03 | 变更报告 | `E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/03-code/change-report.md` |
| TASK-03 | **API 文档（155 条接入接口）** | `E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/03-code/api-docs.md` |
| TASK-03 | 脱敏 HAR fixture 素材 | `E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/03-code/fixtures-source.md` |
| TASK-03 | 人工 E2E 清单草稿 | `E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/03-code/e2e-checklist-draft.md` |
| CODE-REVIEW | 审查报告 | `E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/03-code/review-report.md` |
| TASK-04 | 测试报告 | `E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/04-e2e/test-report.md` |
| TASK-04 | 新增用例清单 | `E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/04-e2e/added-cases.md` |
| TASK-05 | 知识沉淀摘要 | `E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/05-knowledge/knowledge-report.md` |
| TASK-05 | 全局知识文件 | `E:/WorkSpace/Rust/e9-info/artifacts/knowledge/e9-info-query-v1.md` |
| — | 流程状态 | `E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/workflow-state.json` |
| — | HAR 接口目录（TASK-01 输入） | `E:/WorkSpace/Rust/e9-info/analysis/har-modeling-api-catalog.md` |

## 3. 变更摘要

纯增量实现：新增 e9-core 只读查询层 + e9-app 查询工作台；未改登录/环境/会话/TLS/钥匙串逻辑，未新增 crate 依赖（`Cargo.toml`/`Cargo.lock` 未变）。

### 3.1 功能交付

- **155 条只读查询目录**（`crates/e9-core/src/query/catalog*.rs`），四类：
  | 分类 | 条数 | 覆盖内容 |
  |------|------|----------|
  | 系统与角色 | 20 | 角色列表/详情/功能权限/机构权限/成员、权限组、组织树、首页统计 |
  | 流程管理 | 44 | 流程类型、流程路径列表/树/页签/基础信息/流程图 XML/功能/编号规则/数据输入/浏览数据/提醒/水印/附件/请求日志/自定义页面、流程节点列表/编辑列表/前-后附加操作（字段赋值 & 外部接口 Action）/Action 表单、流程表单公共选择项/页签/字段（表结构）/字段详情 |
  | 建模引擎 | 60 | 应用/模块列表详情与权限/默认值/联动/字段触发/页面扩展/布局/字段授权/触发与关联流程/批量导入/查询条件、建模表单子表/字段分页（表结构）/索引/数据源、查询列表/详情/页签/脚本/快捷搜索/字段设置/统计/权限/合并行、浏览按钮列表项/字段分页、模式树/提醒/资源/看板/自定义页面/接口引擎 |
  | 集成中心 | 31 | 数据源、LDAP、调度任务、流程接口注册、数据展示、待办中心/待办推送、人事同步只读表单 |
- **通用执行器**（`query/exec.rs` + `query/parse.rs`）：条件预取/入口内嵌条件、`build_filters`（fixed → params 用户值 > default > default_from → 额外筛选透传；必填缺失 `MissingParam` 不发请求）、GET `__random__`、WeaTable 两段式（入口 → `table/datas` → `table/counts`，翻页复用 `data_key` 跳过入口，counts 非 401 降级）、管线解析（WeaTable / InlineTable / Rows / AppTree / Tabs / Detail / Conditions）、失败先于解析、401 透传 `SessionExpired` 回登录。
- **Referer 隔离**：新增 `QUERY_REFERER="/wui/engine.html"` 与 `*_with_referer`；登录链路仍 `/wui/index.html` 行为等价；`normalize_referer` 仅允许同源相对路径。
- **敏感掩码**（`query/mask.rs`）：`password/passwd/secret/token/authorization/cookie/privatekey` 及 `pwd` 结尾键 → `******`；在 core 数据边界对 `raw`、`TableRow.raw`、单元格/详情值（含嵌套 JSON）一次性掩码。
- **GPUI 查询工作台**（`crates/e9-app`）：侧边栏 220px 分类导航（账号信息 + 四分类展开/收起 + 退出登录）+ 查询工作台（面包屑/返回上级、条件驱动筛选区、动态表格（列取 `columns`，隐藏列与 `randomField*` 过滤）、分页 10/20/50/100、行钻取与返回栈、右侧 JSON 详情面板 2000 行截断）；经既有 `run_env_core` 后台执行（busy 防重入 + 陈旧守卫 + `active_item` 校验）；6 处场景 `query.reset_all()`。
- **只读边界**：目录不含任何写接口，排除 `saveCondition`、`getDataShowOperation`、返回明文密码的接口（文档以描述表述、不出现字面量）、`/api/ec/dev/table/*`、纯前端菜单与看板渲染接口。

### 3.2 变更文件（23 个白名单文件 + 本阶段产物，白名单零越界）

- **e9-core 新增**：`src/query/{types,mask,mod,catalog,catalog_system,catalog_workflow,catalog_cube,catalog_integration,parse,exec}.rs`；**修改**：`src/error.rs`（`QueryFailed`/`MissingParam`/`UnexpectedResponse`）、`src/http.rs`（Referer 增量）、`src/lib.rs`（`pub mod query` + `serde_json` 重导出）
- **e9-app 新增**：`src/query_state.rs`、`src/ui/query_view.rs`；**修改**：`src/main.rs`、`src/app_state.rs`（13 个 `on_query_*` 处理器 + 桥接）、`src/ui/mod.rs`、`src/ui/main_view.rs`
- **文档/素材**：`03-code/api-docs.md`、`03-code/e2e-checklist-draft.md`、`03-code/fixtures-source.md`、`README.md`
- **测试（TASK-04）**：新增 `crates/e9-core/tests/query_catalog.rs`、`query_parse.rs`、`query_exec.rs`；修改 `crates/e9-app/src/app_state_tests.rs`

### 3.3 关键偏差（不影响验收）

- `e9-app` 经 `e9_core::serde_json` 重导出使用（因 TASK-03 白名单不含 `Cargo.toml`）；后续可改回直接依赖。
- 目录中 7 条路径含 `add`/`save` 字面的只读 `get*` 查询（`addInOperate/get*`、`get*AddForm`、`getSaveOrUpdateConfigList`），只读断言以白名单集合相等判定。
- 目录中 `wf.path.tabs` 为 `Detail` 管线；`Tabs` 端到端样本用其他条目。

## 4. 代码审查结论

- **首轮（14:58:43）**：前置校验通过（白名单零越界、43/43 acceptance 表项齐全、api-docs 155/155 一致）；审查 **FAILED**：P0=1 —— **CR-001**：单元格/详情中的嵌套 JSON（数组、二级以上对象）未掩码，含 `password`/`token` 的嵌套键明文进入表格单元格与详情值（`parse.rs` 的 `cell_text` / `parse_detail` / `detail_text`）；P1=0；P2=5（CR-002~CR-006）。
- **修复轮**（developer，retry 1，仅改 `parse.rs` + `api-docs.md` + `change-report.md`）：所有 `Value→文本` 出口先 `mask_value` 再序列化；`conditions_to_table` 分组标题走 `mask_text`；新增 4 个 `parse::tests` 回归单测（嵌套对象/顶层数组/Rows hint/Tabs raw，断言 `DEMO-` 不出现且含 `******`）；CR-002（api-docs §1.7 掩码表行与范围表述）同步修正。
- **复审（15:36:00，retry 1）**：**PASSED**。CR-001 已闭合（逐路径复核 `compact_json` 3 处调用点均经 `mask_value`，复现样例不再明文，无回归）；CR-002 已闭合；**P0=0、P1=0、P2 遗留 4**（CR-003~CR-006，不阻塞）；本轮变更 ⊆ 白名单 + 流程产物。
- **遗留 P2（未修，建议后续版本处理）**：
  - CR-003：JSON 面板每次 render 对整包 `to_string_pretty` 并计数（大响应 80–100KB 有渲染开销）；
  - CR-004：非 WeaTable 结果 `page_size = 行数`，与分页条 10/20/50/100 高亮不一致（翻页已禁用，无功能影响；已被测试固化）；
  - CR-005：条件字段合并无删除，服务器条件元数据收缩时残留旧筛选参数；
  - CR-006：查询失败时保留上一次成功结果行，与错误横幅同屏（旧数据已掩码，无泄漏）。
- **门禁**：`fmt` / `check` / `clippy --all-targets -D warnings` / `test`（e9-core 97 + e9-app 6，修复轮）/ `build --release` 均通过。

## 5. 测试结论

| 项 | 结果 |
|----|------|
| 新增测试 | **91**（`query_catalog.rs` 15 + `query_parse.rs` 43 + `query_exec.rs` 24 + `app_state_tests.rs` +9） |
| `cargo test --workspace` | **194 passed / 0 failed / 1 ignored**（ignored = 既有 `keyring_stress_probe` 手工探针） |
| `cargo test -p e9-core` | 179 passed / 0 failed / 1 ignored |
| 静态检查与构建 | `fmt --check`、`clippy --all-targets -D warnings`、`check`、`build --release` 全部退出 0 |
| 生产代码修改 / 新增依赖 | 无 / 无 |
| 生产缺陷 | 未发现 |
| 真实 E9 环境 E2E | **not-run（人工门禁）** —— 需真实凭证/管理员权限，自动化禁止使用真实凭证 |
| GPUI 运行时相关逻辑 | **not-run** —— `collect_filters`/`set_param_inputs`/`sync_pending_inputs`、13 个 `on_query_*` 处理器、`query_view`/`main_view` 渲染需 `Window`/`App`/`Context`，workspace 未启用 gpui test-support；归人工 E2E #1–#4/#6 |

### 5.1 剩余风险

| # | 风险 | 影响 | 缓解 |
|---|------|------|------|
| 1 | `Referer: /wui/engine.html` 服务器相关性未在真实环境验证 | 中 | 常量 `http::QUERY_REFERER` 单点；mock 测试已锁定请求头 |
| 2 | `menuIds/menuPathIds = 10001,10023,120` 为抓包环境常量 | 中 | 目录 `wf.path.list.fixed` 集中，人工 E2E #3 核对 |
| 3 | `int.datasource.list` 入口 key 形态（`TypedDatasString` vs HAR 目录文字的 `sessionkey`）与真实服务器可能不一致 | 中 | 人工 E2E #4；失败时按实际响应调整目录 `pipeline` |
| 4 | 条件 `domkey` 与入口筛选参数名一致性（真实全量条件字段） | 中 | 人工 E2E #2/#3/#4；不匹配时在条目 `params` 显式映射 |
| 5 | 80–100KB 大响应渲染性能（CR-003） | 中 | 人工 E2E 观察；后续引入缓存 |
| 6 | CR-005 / CR-006 | 低 | 无数据泄漏；人工 E2E 观察；后续版本修复 |
| 7 | 真实环境 Cookie 过期、重定向、并发交互；mac/Linux 未实机执行 | 中/低 | 复用既有 `OaClient` 测试；CI 构建 |

## 6. 知识要点摘要

全局知识文件 `E:/WorkSpace/Rust/e9-info/artifacts/knowledge/e9-info-query-v1.md`（6 节 38 条，与 `e9-login-v1.md` 去重后仅记新增）：

- **需求澄清要点**：HAR 981 请求 / 195 接口组；四类 155 条（20/44/60/31）；只读边界排除清单；界面形态。
- **技术方案决策**：目录静态化（`OnceLock`，不运行时读配置）；WeaTable 分页由 app 持有 `data_key` 游标、core 无状态；`QUERY_REFERER` 与登录 Referer 隔离；条件驱动筛选与 `fixed`/`default_from` 优先级；列策略（过滤隐藏/辅助列 → `columns_hint` → 行键回退；`span` 剥标签）；掩码在 core 数据边界一次完成；钻取 `row:a|b` / `param:k` / `const:v`；`RootView.query` 状态机经 `run_env_core` 执行并 6 处 `reset_all()`；延迟创建筛选输入（`Render::render` 开头 `sync_pending_inputs`）。
- **可复用模式**：目录闭合性测试守护（15 项永久锁定 155 条/77 钻取/19 条件/9 `default_from`）；只读边界精确判定（7 条含 add/save 字面的只读路径）；解析纯函数分层；执行器顺序（条件预取 → `build_filters` → 入口 → datas → counts；401 必须透传）；失败判定先于解析；目录条目编写规则。
- **代码踩坑**：**CR-001** —— 按列 key 掩码对「列值为嵌套对象/数组」无效，凡序列化 JSON 文本的出口必须先递归掩码；fixtures 只用 `{"k":"v"}` 导致测试盲区；ByPage 接口 `columns` 仅 `[randomFieldId]` 须靠 `columns_hint`；WeaTable 入口 key 四形态；条件元数据四形态与载体；`wf.path.tabs` 属 Detail 管线；GPUI `ScrollableElement`/`Disableable` 显式 use、同帧 a11y ElementId 唯一、`cx.listener` 才拿 `window`；Windows 回环关闭端口 ~2s 才拒绝需用 `127.0.0.1:0` 测 `Network`；`serde_json` 键序双模式（BTreeMap / preserve_order）测试勿按索引断言。
- **E2E 经验**：测试分层（catalog/parse/exec mock HTTP/app 状态）；GPUI 强依赖项不可单测须如实 not-run；真实 E9 E2E 人工门禁；HAR 未覆盖样本标注「构造样本」；遗留 P2 现状及 CR-004 已被测试固化。
- **流程改进**：契约先行 × 6 PT 并行（23 条白名单零冲突，5 处收口）；一次性脚本核对必须固化为测试；安全不变量验收要实质做对抗性样本复现（R6 表 43/43 全 PASS 但 CR-001 实际破坏了掩码不变量）。

## 7. 人工门禁与后续建议

### 7.1 待执行的人工门禁：真实 E9 环境 E2E（not-run）

步骤详见 `04-e2e/test-report.md §7.1`（依据 `03-code/e2e-checklist-draft.md` 正式化）：

1. 构建并启动：`cargo run -p e9-app`（或 `target/release/e9-info.exe`），在登录界面**运行时输入**测试环境地址与凭证（凭证不写入代码/文档/日志/截图）。
2. **#1 导航与通用查询**：侧边栏四分类 20/44/60/31 可展开收起；无参条目自动查询并展示动态表格；行选中详情/原始 JSON/分页/空态/错误中文提示/退出登录清空状态。
3. **#2 系统角色**：角色列表条件筛选 `sys.role.cond`、总数、分页；行钻取功能权限/机构权限/成员/角色详情；必填缺失提示。
4. **#3 流程管理**：流程类型/流程路径（`menuIds/menuPathIds` 生效性、筛选、分页）；钻取节点列表 → 前后附加操作、Action 条件/表单；表单字段（表结构）与字段详情；流程图 XML 文本；公共选择项 → 选项。
5. **#4 建模引擎**：应用树 → 模块/详情/权限/默认值/联动等；建模表单 → 子表/字段分页/索引；查询列表 → 详情/脚本/快捷搜索/字段分页；浏览按钮 → 详情/列表项/字段分页；敏感键显示 `******`。
6. **#5 只读/掩码/日志**：界面无写操作入口；随机抽查原始 JSON 中 `password/token/secret/...pwd` 为 `******`；检查 `%APPDATA%\e9-info\logs\app.log` 无账号/密码/Cookie/响应体/表单值；`config.json` 无敏感信息。
7. **#6 会话与错误**：跨分类查询无需重复登录；OA 网页端退出会话后再查询 → 回登录界面且状态清空；403 → 「当前 OA 账号无权访问此接口。」；断网/超时中文提示，恢复后重试成功。
8. **#7 服务器相关性核对**：如 `menuIds/menuPathIds` 或 `Referer` 导致路径列表/条件为空或异常，记录脱敏响应特征，调整集中常量/目录后复测。

### 7.2 后续建议

- **CR-003~CR-006（P2）**：后续版本修复（JSON 面板预格式化缓存；非 WeaTable 结果保留默认 `page_size` 或隐藏每页按钮组；条件派生 key 集合剔除法；失败时清空结果区）；CR-004 修复需同步更新 `query_exec.rs` 断言。
- **依赖整理**：放开 `Cargo.toml` 后让 `e9-app` 直接依赖 `serde_json` 并移除 `e9-core` 重导出，避免公共 API 泄露实现依赖。
- **真实环境适配**：按 E2E #7 结果单点调整 `QUERY_REFERER` / `wf.path.list.fixed` / `int.datasource.list` 管线 / 条件 `domkey` 映射。
- **CI**：沿用 v1 策略，在 CI 执行 `cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`cargo build --release`，并把 `query_catalog.rs` 15 项作为目录闭合性的永久守护；mac/Linux 实机构建沿用除外。
- **下一版本可选**：表头排序（`sortParams`）、流程图图形化渲染、HAR 未覆盖的响应形态补充构造样本。
