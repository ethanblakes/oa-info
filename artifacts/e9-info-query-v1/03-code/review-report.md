---
task_id: e9-info-query-v1
stage: CODE-REVIEW
author: 代码审查员
date: 2026-12-25
run_mode: manual
---

# 代码审查报告

依据：`02-design/tech-design.md`、`02-design/execution-plan.md`、`03-code/change-report.md`、`03-code/api-docs.md`，以及 23 个白名单变更文件的实际源码（未采信报告结论，逐文件复核）。

## 审查结论

- **结果**: **PASSED**（复审 retry 1 通过；首轮审查 FAILED，见下方「首次审查记录」与「复审（retry 1）」）
- **审查文件数**: 23（白名单变更文件；复审聚焦本轮修改的 `parse.rs`、`api-docs.md`、`change-report.md`、`workflow-state.json`）
- **问题总数**: 6（严重: 1 → **已闭合**；一般: 0；建议: 5 → 已闭合 1（CR-002）、**遗留 4（CR-003~CR-006）**）
- **复审后统计**: P0=0、P1=0、P2 遗留=4（不阻塞结论）

判定：首轮存在 1 个 P0（CR-001 敏感掩码覆盖不完整）判 FAILED 并打回 developer；修复轮后复审确认 CR-001 已真正闭合、CR-002 已闭合、无回归，P0/P1 清零 → 按 `code-review.mdc` R2 判 **PASSED**，流转 test-engineer。首次审查记录保留于下文（CR-001~CR-006 原文与 R6 说明），复审结论追加于「复审（retry 1）」章节。

## 前置硬校验（Step 0）

### 0.1 越界检查：PASS

`10-25` 秒级 mtime 复核（`find -newermt "2026-12-25 14:20:00"`，排除 target/）：实际变更 = execution-plan 6 个 PT 的 23 条 `files_whitelist` 并集 + `03-code/change-report.md` + `workflow-state.json`（流程产物），**无越界文件**；`Cargo.toml`/`Cargo.lock` 未修改。

### 0.2 acceptance 完成度：PASS（表项完整性）/ 实质复核见 CR-001

- execution-plan 各 PT acceptance 项数：PT-01=6 / PT-02=6 / PT-03=9 / PT-04=8 / PT-05=7 / PT-06=7，合计 **43**。
- change-report §四 Acceptance 验证结果表：43 行，逐 PT 计数与计划完全一致（6/6/9/8/7/7），**全部标记 PASS**，无缺失/FAIL/数量不一致。
- 独立复核：数量与表格完整性满足 R6；但 PT-03 第 7 项「raw 与 TableRow.raw、敏感单元格均经掩码」在嵌套 JSON 单元格场景下**实际未完全成立**（详见 CR-001），修复后需重新验证该项。

### 0.3 产物完整性：PASS

- `03-code/change-report.md` 存在且非空（26866 字节）。
- 本次接入远程 E9 HTTP 接口 → 需 api-docs.md：存在且非空（2431 行 / 139392 字节，YAML front matter 完整）。
- 脚本核对：api-docs.md 含全部 **155** 个目录 id（0 缺失 / 0 多余），每条 `#### 3.x.y` 块的「方法与路由 / 管线 / 条件来源」与 `catalog*.rs` 全量一致（0 偏差）；含通用约定（Cookie、请求头、`__random__`、WeaTable 两段式、条件元数据、`******` 掩码）与错误映射表、排除清单、id 清单。

## P0 严重问题（必须修复）

### [CR-001] 单元格内的嵌套 JSON（数组/二级以上对象）未经掩码，敏感键明文展示 —— 【状态：已闭合（retry 1 复审确认）】

- **文件**:
  - `crates/e9-core/src/query/parse.rs:664-666`（`cell_text`：`Value::Array | Value::Object` → `compact_json(v)`，未掩码）
  - `crates/e9-core/src/query/parse.rs:332-338`（`parse_detail`：顶层数组 → `compact_json(value)`，未掩码）
  - `crates/e9-core/src/query/parse.rs:320-330`（`parse_detail`：对象展开一层时 `detail_text(sub_value)`，`sub_value` 为对象/数组时走 `compact_json`，未掩码）
  - `crates/e9-core/src/query/parse.rs:679-687`（`detail_text`：`other => compact_json(other)`，未掩码）
  - 间接影响：`parse_rows` / `build_cell_rows` / `parse_tabs` 均经 `cell_text`（`parse.rs:649`、`parse.rs:266`）
- **类别**: 安全 / 数据安全（敏感掩码绕过）
- **描述**:
  - 设计不变量（tech-design §5.4 末尾、§7.3、api-docs §1.7）要求「`QueryOutcome.raw`、`TableRow.raw` 与**单元格**均经掩码，UI 不接触未掩码原值」。`raw` 与 `TableRow.raw` 已由 `mask_value` 递归掩码（确认无漏），但**单元格文本在嵌套 JSON 场景下绕过了掩码**：
  - `cell_text` 仅在列 key 本身命中 `is_sensitive_key` 时对文本做 `mask_text`；当列值为数组/对象时，文本取自 `compact_json(v)` 原文，若其中嵌套了敏感键（`password`/`token`/`secret` 等）则原样进入表格单元格。
  - `parse_detail` 同理：展开一层后 `sub_key` 命中敏感键可被 `mask_text` 掩码；但 `sub_key` 的值为二级对象/数组（如 `baseInfo.nested = {"password":"..."}`）或顶层为数组（如 `users=[{"password":"..."}]`）时，`detail_text` → `compact_json` 原样输出，`mask_text("baseInfo"/"nested")` 不命中 → 明文展示。
  - 可复现（与 `fixtures-source.md §9` 的「对象展开/数组/敏感键」样本同构）：响应 `{"baseInfo":{"nested":{"password":"DEMO-PLAINTEXT"}}}` 或 `{"list":[{"token":"abc"}]}`：
    - `QueryOutcome.raw` / `row.raw` 中为 `"******"`（正确）；
    - 表格单元格显示 `{"password":"DEMO-PLAINTEXT"}` / `[{"token":"abc"}]`（**未掩码**）。
  - 影响面：所有 `Detail` / `Rows` / `InlineTable` / `WeaTable` / `Tabs` 管线；只要响应中存在「对象中的嵌套对象/数组」或「数组/对象类型列」，且其内含敏感键即触发。`cube.interface.configinfo`、`cube.list.info`、`cube.mode.info` 等 Detail 类接口的嵌套结构属于典型触发形态。`fixtures-source.md` 仅用 `{"k":"v"}` 验证嵌套对象，未覆盖「嵌套对象内含敏感键」，因此开发自检与既有样本未暴露该缺陷。
- **建议修复**:
  1. `cell_text` 的数组/对象分支先掩码再序列化：`compact_json(&mask_value(v))`；
  2. `parse_detail` 顶层数组分支：`compact_json(&mask_value(value))`；
  3. `parse_detail` 对象展开分支：`detail_text(&mask_value(sub_value))`（或 `detail_text` 内部对 Object/Array 走 `mask_value` 后再 `compact_json`）；
  4. `strip_html` 兜底文本与 `conditions_to_table` 的 `options`/`group_title` 建议一并复核（当前按 key 判定不高风险，但嵌套/值内含敏感串仍无保护）；
  5. 补齐单测：`{"baseInfo":{"nested":{"password":"x"}}}`、`{"list":[{"token":"x"}]}`、列值为 `{"secret":"x"}` 的 `cell_text` 期望输出 `******`，且 `row.raw`/`raw` 同步掩码。

## P1 一般问题（必须修复）

无。

## P2 建议（可选修复，不影响审查结论）

### [CR-002] api-docs.md §1.7 掩码表行标题与内容矛盾，且「单元格均掩码」表述在 CR-001 修复前不成立 —— 【状态：已闭合（retry 1 复审确认）】

- **文件**: `artifacts/e9-info-query-v1/03-code/api-docs.md:148`、`153`
- **类别**: 文档质量
- **描述**: 第 148 行表头列为「不命中（示例）」，内容却列举 `passwordPolicyDesc`、`tokenType` 为命中示例并混入一个不命中示例 `pwdFlag`，与语义相反，易误读；第 152-153 行宣称「单元格（按列 key）均执行掩码、UI 不接触未掩码原值」，在 CR-001 修复前与实际不符。
- **建议修复**: 将该行改为「不命中（示例）」只列 `pwdFlag` 等；命中示例并入「包含子串 / 以 pwd 结尾」两行；CR-001 修复后确认该表述成立。

### [CR-003] JSON 详情面板在每次 render 时重复 `to_string_pretty` 整包大响应 —— 【状态：遗留（未修，不阻塞复审）】

- **文件**: `crates/e9-app/src/ui/query_view.rs:462-476`、`491-508`
- **类别**: 性能 / 大数据量
- **描述**: `render_json_panel` 每次渲染都对 `raw_json`（需求风险点提到响应 80–100KB）执行 `serde_json::to_string_pretty` 并 `lines().count()`，随后生成最多 2000 个 `div`；行选中/页签/任何 `cx.notify()` 都会重做。大响应下存在可感知的渲染开销，未做缓存或预计算。
- **建议修复**: 在 `QueryWorkbenchState` 落结果时预生成格式化行（或缓存 `pretty: SharedString` + 截断标志），render 仅消费缓存；或先对 `raw_json` 做大小阈值判断再格式化。

### [CR-004] 非 WeaTable 结果的 `page_size = 行数`，与分页条「每页 10/20/50/100」高亮不匹配 —— 【状态：遗留（未修，不阻塞复审）】

- **文件**: `crates/e9-core/src/query/exec.rs:340-341`；`crates/e9-app/src/ui/query_view.rs:357-370`
- **类别**: 功能缺陷（轻微 UX）
- **描述**: `execute_single` 把 `page_size` 设为 `rows.len().max(1)`（如 Detail 返回 37 行则 `page_size=37`），UI 分页条只有 10/20/50/100 四个按钮，出现「一个都不高亮」的状态；`total_pages` 恒为 1。翻页按钮因 `data_key=None` 已禁用，逻辑无害但展示不一致。
- **建议修复**: 非 WeaTable 结果保留请求/默认 `page_size`（如沿用 `DEFAULT_PAGE_SIZE`），或在 `data_key=None` 时隐藏「每页 N」按钮组。

### [CR-005] 条件字段合并不做删除，元数据变化时残留过期筛选参数 —— 【状态：遗留（未修，不阻塞复审）】

- **文件**: `crates/e9-app/src/query_state.rs:252-349`；`crates/e9-app/src/app_state.rs:1634-1642`
- **类别**: 可维护性 / 状态一致性
- **描述**: `sync_pending_inputs` 只对 `pending_conditions` 做「更新/追加」，从不移除此前由条件元数据派生的参数；`apply_query_outcome` 也仅在 `outcome.conditions` 非空时调用 `apply_conditions`。若同一会话内服务器返回的条件字段集合变少/改名（或条目条件内嵌→无条件的切换），旧条件字段仍留在筛选区并以「额外筛选」透传进入口请求。
- **建议修复**: 在 `QueryWorkbenchState` 记录条件派生 key 集合（与静态 `params` 区分），每次合并时先剔除不在新条件集合中的条件派生项；或为新条件结果提供全量替换方法。

### [CR-006] 查询失败时保留上一次成功结果行，错误横幅与旧数据同屏 —— 【状态：遗留（未修，不阻塞复审）】

- **文件**: `crates/e9-app/src/app_state.rs:1605-1654`（`apply_query_outcome` 的 `Err(other)` 分支不清空 `rows/columns`；`on_query_submit` 也不清空）
- **类别**: 可维护性 / UX
- **描述**: 在已有结果的前提下再次提交或翻页失败（`QueryFailed`/`MissingParam`/`NoPermission` 等），界面会同时显示错误横幅与上一次成功查询的数据行，用户可能误认为旧数据属于本次筛选；分页条也仍按旧 `data_key`/页码显示。
- **建议修复**: 在 `run_query` 发起首查（`reset_last=true`）时清空结果区（保留 loading 提示），或 Err 分支统一清空 `rows/columns/total/data_key` 并置 `selected_row=None`。

## 改进建议（可选）

1. `e9-core/src/lib.rs:43-44` 以 `pub use serde_json;` 暴露依赖是为绕开 TASK-03 的 `Cargo.toml` 白名单约束；后续可让 `e9-app` 直接声明 `serde_json` 依赖并移除该重导出，避免 e9-core 的公共 API 泄露实现依赖（change-report 已列为遗留事项）。
2. 建议 `exec.rs` 在 `execute_single` 对非数组/未知结构响应保留原始掩码 JSON（当前 `raw` 已保留，可满足排障），无需变更。
3. 建议把 `parse_detail` 的 `field` 列（字段路径）与 `conditions_to_table` 的 `group_title` 统一纳入掩码审查清单，并在 TASK-04 增加「敏感键出现在嵌套层级」的回归用例。

## 复审（retry 1）：CR-001 / CR-002 闭合验证

- 复审时间: 2026-12-25
- 复审依据: developer 修复报告（change-report §九）+ 实际代码 `parse.rs` / `api-docs.md` / `change-report.md` 复核（未采信自报结论）
- 允许变更集合: 原 23 条白名单并集 + `change-report.md` + `workflow-state.json`

### 1. 本轮变更边界（PASS）

mtime 复核（`find -newermt "2026-12-25 14:58:00"`，排除 target/）：本轮仅 `crates/e9-core/src/query/parse.rs`、`03-code/api-docs.md`、`03-code/change-report.md`、`workflow-state.json`（另含本审查报告自身），**全部在允许集合内，无越界**；其余 21 个白名单文件未变，`Cargo.toml`/`Cargo.lock` 未改。

### 2. CR-001 闭合复核（PASS / 已闭合）

逐条复核 `parse.rs` 中所有 `Value → 文本` 的序列化路径（grep `compact_json` / `mask_value` / `mask_text`）：

| 路径 | 位置 | 复核结论 |
|------|------|----------|
| `cell_text` Array/Object 分支 | parse.rs:664-668 | `compact_json(&mask_value(v))`；覆盖 `parse_table_data`（WeaTable/InlineTable）、`parse_rows`、`parse_tabs`（均经 `cell_text`） |
| `parse_detail` 顶层数组 | parse.rs:332-335 | `compact_json(&mask_value(value))` |
| `parse_detail` 对象展开一层 | parse.rs:320-325 → `detail_text` :681-689 | `detail_text` 的 Object/Array 分支 `compact_json(&mask_value(other))` |
| `detail_text` 标量路径 | parse.rs:342-343、681-686 | 仍经 `mask_text(key, mask_text(sub_key, ...))`（键敏感掩码，按设计） |
| `parse_app_tree` | parse.rs:184-221 | 仅标量字段 + `mask_value(raw)`，未变 |
| `conditions_to_table` | parse.rs:439-448 | `raw` 已 `mask_value`；`group_title` 走 `mask_text("group", ...)`（`group` 非敏感键，实为恒等，无副作用） |
| `strip_html` / `<key>span` | parse.rs:675-678 + `cell_text` | span 文本最终仍经 `mask_text(key, ...)`；为展示文本而非可解析嵌套 JSON，未变 |
| `raw` / `TableRow.raw` | parse.rs / exec.rs:315、350 | 仍 `mask_value`，未变 |

- 确认 `compact_json` 在 parse.rs 内的调用点均已以 `mask_value` 结果入参（3/3）。
- 复现样例复核：`{"baseInfo":{"nested":{"password":"..."}}}` → 单元格 `{"password":"******"}`；`{"list":[{"token":"..."}]}` → `[{"token":"******"}]`；列值 `{"nested":{"secret":...}}` → 含 `******` 且无明文；`raw` 与 `row.raw` 同步掩码。**嵌套敏感键不再明文进入单元格/详情值**。
- 新增单测（parse.rs:882-947，`#[cfg(test)] mod tests`，4 个 `#[test]`）：嵌套对象/数组敏感键（cell + raw）、Detail 二级对象、Detail 顶层数组、Rows hint 嵌套 + Tabs raw；断言 `DEMO-` 不出现且含 `******`。用例逻辑经复核可通过；生产路径无 `unwrap/expect/panic`（测试模块内 `.expect` 仅用于断言）。
- 无敏感键时输出等价：`mask_value` 保持原 Map 顺序与同值（`serde_json` 默认 BTreeMap 与 preserve_order 两种构建均不变），既有 fixtures 预期（`baseInfo.nested={"k":"v"}`、`tags=["a","b"]`）不受影响。
- 结论：**CR-001 闭合**。

### 3. CR-002 闭合复核（PASS / 已闭合）

- `api-docs.md:146-148`：「包含子串」行补入 `passwordPolicyDesc`、`tokenType`；「不命中（示例）」行改为 `pwdFlag`（以 `pwd` 开头而非结尾）/`description`/`username`，表头与内容一致。
- `api-docs.md:150-154`：掩码范围补充「详情值」与「嵌套 JSON 单元格先经 `mask_value` 再序列化」，与修复后实现一致。
- 一致性复跑：api-docs.md 仍覆盖 155/155 目录 id（0 缺失/0 多余），`getAuthList` 字面量 0 次，路由/管线/条件与目录一致。

### 4. 回归复核（PASS）

- 既有掩码：`raw`、`TableRow.raw` 仍 `mask_value`；标量敏感单元格仍 `mask_text`。
- 管线行为：Detail/Rows/Tabs/WeaTable/InlineTable/AppTree/Conditions 解析逻辑除掩码前移外未改。
- 只读边界/日志/Referer/401/并发/目录闭合：本轮未触及 `exec.rs`/`http.rs`/`catalog*.rs`/`e9-app`，首轮结论继续有效（155 条 path 无写接口、无 getAuthList、无 `table/*`；日志仅 item/page/ok/错误变体）。
- R6 复验：§四 Acceptance 表仍 43 行、逐 PT 6/6/9/8/7/7、全部 PASS；PT-03 第 7 项已更新为「修复轮复验 PASS」，与代码一致。
- 门禁自报（developer）：fmt / check / clippy / test（e9-core 97 passed、0 failed、1 ignored；e9-app 6 passed）/ release build 通过（审查员不执行测试，按报告记录）。

### 5. 复审结论

- **CR-001 闭合、CR-002 闭合；P0=0、P1=0；遗留 P2=4（CR-003~CR-006，不阻塞结论）**。
- 复审结论：**PASSED** → `CODE-REVIEW_passed` → next_target = `test-engineer`。

## 审查维度与结果汇总

| 维度 | 结论 | 说明 |
|------|------|------|
| 越界检查（白名单） | PASS | 23 条白名单并集 + change-report.md + workflow-state.json；无越界 |
| acceptance 完成度（R6） | PASS（首轮表项齐全；复审实质已闭合） | 43/43 项齐全、逐 PT 计数一致（6/6/9/8/7/7）、全部标 PASS；PT-03 第 7 项修复轮复验 PASS（与代码一致） |
| API 文档产物完整性 | PASS | api-docs.md 非空；155/155 id、方法路由、管线、条件来源与代码全量一致；含通用约定/错误码/排除清单 |
| 只读边界 / 写接口排除 | PASS | 155 条 path 均 `/api/` 开头、无 query；无 `getAuthList`、无 `/api/ec/dev/table/*`、无 §6.5 排除清单路径（`saveCondition`/`getDataShowOperation` 等）；执行器仅调用 `table/datas`、`table/counts`；7 条含 `add/save/edit` 字面的路径均为 `get*` 只读查询 |
| 敏感掩码（raw/row/cells） | **FAIL → 复审 PASS** | 首轮：单元格嵌套 JSON 未掩码（CR-001）；修复轮后 `cell_text`/`parse_detail`/`detail_text` 序列化前 `mask_value`，4 个回归单测覆盖；`raw`、`TableRow.raw`、标量敏感单元格掩码不变 |
| 日志安全 | PASS | 新代码仅 `tracing::debug!`：item id / page / ok / 错误变体；http 仅 path（去 query）/status；无 body/Cookie/表单值/URL query 日志；无 println/dbg |
| Referer 注入 / 登录路径 | PASS | `normalize_referer` 仅接受 `/` 开头、非 `//`、不含 `://`；`request()` 委托 `LOGIN_REFERER="/wui/index.html"`，与原行为等价 |
| 401 回登录 / 会话复用 | PASS | `SessionExpired` 在入口、datas、counts（counts 仅 401 透传）均透传；`apply_query_outcome` → `start_session_expired`；不新建会话、不写新凭证 |
| 并发 / 陈旧性 | PASS | `busy_envs` 防重入 + `run_env_core` 跨环境陈旧守卫 + `active_item` 校验；翻页复用 `data_key`/`last_filters` |
| 目录闭合性 | PASS | 155 条 = 20/44/60/31，id 唯一；与 tech-design §6.1–§6.4 方法/路径/EntryKey 全量一致；77 个钻取目标与目标参数键均存在；19 个 condition_item 指向 Conditions 条目；9 处 `default_from="appid"` 且父参数在前；43 个必填参数与 tech-design 表格一致 |
| 解析健壮性 | PASS | parse.rs 纯函数、无 I/O、无 `unwrap/expect/panic`；类型不符走默认值；`strip_html` 单遍处理；截断按字符不切 UTF-8 |
| UI 规范 | PASS | 仅使用 gpui-kit 既有组件与 RootView/QueryWorkbenchState 已定义字段；文本渲染无 HTML 解释；全部文案简体中文；侧边栏分类导航 + 筛选 + 动态表格 + 分页 + 钻取 + JSON 面板与 §5.9 一致 |
| 重置挂钩 | PASS | `start_startup`(:392) / `start_submit` Ok(:768) / `on_logout` Ok(:907) / `start_session_expired`(:964) / `on_env_switch`(:1018) / `on_delete_confirm` 活动环境分支(:1251) 共 6 处 `query.reset_all()`；`Render::render` 调 `sync_pending_inputs` |
| 依赖与规范 | PASS | 无新增 crate；Cargo.toml/Cargo.lock 未改；新代码无 `unwrap/expect/panic`；目录/文档阶段归属正确（未写 04-e2e/05-knowledge） |
| SQL 规范 | N/A | 本次为远程 HTTP JSON 查询客户端，无本地 SQL |
| 文档/样本脱敏 | PASS | api-docs、fixtures-source、e2e-checklist 无真实 Cookie/密码/长 token；fixtures 仅含已见于 TASK-01/analysis 的样本域名 |

## R6 Plan 完成度检查结论

- 已逐项核对 execution-plan 6 个 PT 的全部 acceptance（共 43 项）与 change-report §四 Acceptance 验证结果表：**项数一致、逐 PT 分布一致（6/6/9/8/7/7）、无缺失、全部标记 PASS**。
- 独立复核中，43 项里 PT-01/02/04/05/06 的结论与代码一致；**PT-03 第 7 项「raw 与 TableRow.raw、敏感单元格均经掩码」在嵌套 JSON 单元格场景下实质未通过**（CR-001），修复后该项需重新验证并更新验证说明（建议补充嵌套敏感键用例）。
- **复审（retry 1）补充**：PT-03 第 7 项已复验通过（`parse.rs` 修复 + 4 个嵌套敏感键回归单测），change-report §四对应行已同步为「PASS（修复轮复验）」；R6 结论为 PASS。
