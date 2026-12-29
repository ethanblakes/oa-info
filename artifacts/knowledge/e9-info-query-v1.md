---
task_id: e9-info-query-v1
stage: TASK-05
author: 知识沉淀师
date: 2026-12-25
run_mode: manual
---

# 知识沉淀：e9-info-query-v1（E9 流程-建模只读查询工作台，e9-info v2）

> 提炼来源：`01-requirement/requirement-report.md`、`02-design/{tech-design,execution-plan}.md`、
> `03-code/{change-report,review-report,api-docs,fixtures-source,e2e-checklist-draft}.md`、`04-e2e/{test-report,added-cases}.md`，
> 以及 `analysis/har-modeling-api-catalog.md`（均位于 artifacts/e9-info-query-v1/ 与项目根）。
> 本文件只追加不覆盖；本次为 e9-info-query-v1 首次沉淀（2026-12-25，CODE-REVIEW 复审 PASSED + TASK-04 194 passed/0 failed 后）。
> 与既有 `artifacts/knowledge/e9-login-v1.md` 做过去重：E9 登录六步/RSA/Cookie/重定向、GPUI 基础组件用法、keyring/cookie_store/TLS 细节、
> run_env_core 陈旧守卫、mock 注入等已在 e9-login-v1 沉淀，本文件仅记录**新增**知识，不重复。

## 2026-12-25 | e9-info-query-v1 | E9 流程-建模只读接口体系 × 静态查询目录 × WeaTable 两段式 × 掩码边界

### 需求澄清要点

- **HAR 归纳**：`流程-建模.har` 981 请求 / 195 个非静态接口分组（全部 HTTP 200，`text/plain` 包裹 JSON，抓包时已登录、HAR 无 Cookie）；约 90% 属四种模式——「WeaTable 入口→`table/datas`+`table/counts`」「`columns+datas` 内联表」「条件元数据」「对象详情」→ 方案选「静态目录 155 条 `QueryItem` + 通用执行器」，而非每接口手写函数。
- **用户澄清结论**：四类全纳入——系统与角色 20 / 流程管理 44 / 建模引擎 60 / 集成中心 31（含集成中心只读）；界面形态「侧边栏分类导航 + 筛选 + 动态表格（列取 `columns`）+ 分页 + 行钻取 + 原始 JSON 详情」。
- **只读边界清单**：排除 `POST /api/cube/mode/mode/saveCondition`（保存条件）、`POST /api/integration/datashow/getDataShowOperation`（`operator=` 可改配置）、`GET /api/cube/interface/engine/getAuthList`（返回明文 `password`/`systemid`，文档中以描述表述排除、不出现字面量）、`/api/ec/dev/table/{pageSize,checks}`、`*RightMenu` 纯前端菜单、`board/dashboard/info`；`getHrSyncSettingsForm`/`getHrSyncDataSyncForm` 虽为 POST 但属只读表单，纳入。

### 技术方案决策

- **目录静态化**：`crates/e9-core/src/query/catalog*.rs` 四个分类文件 + `catalog.rs`（`OnceLock<Vec<QueryItem>>`，顺序 System→Workflow→Cube→Integration），不运行时读 JSON/TOML——编译期字段检查、`&'static` 可跨后台线程、离线可用。
- **WeaTable 分页（D3）**：`QueryOutcome.data_key` 随结果返回，app 持有游标、core 无状态；翻页复用 `data_key` + `last_filters` **跳过入口**少一次请求；筛选变化/提交/切每页条数/重置才重走入口取新 key。
- **Referer 隔离（D4）**：新增 `http::QUERY_REFERER="/wui/engine.html"` 与 `OaClient::{get_json_with_referer,post_json_with_referer}`/`request_with_referer`；原 `request()` 委托 `LOGIN_REFERER="/wui/index.html"` 行为逐字节等价（不破坏已验收登录）。`normalize_referer` 只接受以 `/` 开头、非 `//`、不含 `://`，否则回退登录 Referer，防绝对 URL/协议相对注入。
- **条件驱动筛选（D5）**：条目 `condition_item` 指向 `Pipeline::Conditions` 专用条件条目，或入口响应内嵌 `conditioninfo`；条件字段 `domkey[0]` 直接同值键透传进入口请求；`fixed` 常量不可被用户筛选覆盖；条件已覆盖的键不再写进 `params`；`ParamSpec.default_from: Some("appid")` 实现 `appidForAppname ← appid`（`appid` 必须排在前面）。
- **列策略（D6）**：`columns` 过滤 `display=="false"`、`hide==true|"true"`、`dataIndex` 以 `randomField` 开头的辅助列，`title` 空回退 `dataIndex`；过滤后为空/仅辅助列 → 条目 `columns_hint`（键存在优先）→ 行对象非辅助标量键。单元格取纯值，缺失回退 `<col>span` 经 `strip_html` 去标签纯文本；GPUI 文本元素不解释 HTML。
- **掩码边界（D7）**：`query::mask::{is_sensitive_key,mask_value,mask_text}` 在 parse/exec 数据边界对 `QueryOutcome.raw`、`TableRow.raw`、单元格一次完成掩码，UI 只消费已掩码数据；敏感键 = 小写后包含 `password/passwd/secret/token/authorization/cookie/privatekey` 或**以 `pwd` 结尾**（`pwdFlag`、`description`、`username` 不命中），`mask_value` 递归对象/数组且 `null` 保持 `null`。
- **钻取模型（D9）**：目录声明 `Drill{label,target,params:[(目标参数, "row:a|b" | "param:k" | "const:v")]}`；`resolve_drill_params` 纯函数按候选顺序取首个非空；app 维护 `back_stack`+`breadcrumb`，返回上级用保存的 `filters` 重查上一级（零快照内存）。`drills[].target` 必须在目录存在且目标 `params` 覆盖映射键（`workflowId` vs `workflowid` 大小写以各接口 HAR 为准）。
- **状态机集成（D8）**：`RootView.query: QueryWorkbenchState`，查询只经既有 `run_env_core`（busy 防重入 + active_env 陈旧守卫），结果应用前再校验 `active_item == Some(item_id)` 双保险；`Err(SessionExpired)` → 既有 `start_session_expired` 回登录态；6 处挂钩（`start_startup` / `start_submit` Ok / `on_logout` Ok / `on_env_switch` / `start_session_expired` on_done / `on_delete_confirm` 活动环境分支）调 `query.reset_all()`。
- **延迟创建筛选输入**：后台返回的条件字段进 `QueryWorkbenchState.pending_conditions`，在 `Render::render` 开头 `sync_pending_inputs(window, cx)` 期创建 `InputState`（与既有 `apply_pending_input` 同思路，闭包里拿不到 `Window`）。
- **serde_json 重导出**：`e9-app` 需用 `serde_json` 但 `Cargo.toml` 不在 TASK-03 白名单 → `e9-core/src/lib.rs` 加 `pub use serde_json;`，app 侧 `use e9_core::serde_json;`（同一 crate 实例类型一致，依赖零新增）；后续放开 Cargo.toml 应改回直接依赖并移除重导出。

### 可复用模式

- **目录闭合性测试守护**（`crates/e9-core/tests/query_catalog.rs`，15 项）：155 条 id 唯一与 20/44/60/31 计数；77 项钻取 target/参数键存在；19 处 `condition_item` 指向 Conditions 条目；9 处 `default_from` 父键在前；`fixed`/`params` 不冲突；`Select` default 必在 choices；EntryKey 分布 TopSessionkey 22 / TopDataKeyString 1 / TypedDatasString 5 / NestedDataSessionkey 3；`fixed` 常量值（`menuIds` 等）与 HAR 关键条目对照。
- **只读边界精确判定**：目录中有 7 条含 `add`/`save` 字面的**只读**路径（`addInOperate/get*`、`get*AddForm`、`getSaveOrUpdateConfigList`），「无写接口」断言须用白名单集合相等判定，朴素子串匹配会误报。
- **解析纯函数分层**（`query/parse.rs`，无 I/O、无 panic）：`parse_entry_key`（四形态）→ `parse_table_data` / `parse_wea_table` / `parse_rows` / `parse_app_tree` / `parse_tabs` / `parse_detail` / `parse_conditions` / `conditions_to_table` / `strip_html` → `to_table` 管线分派；类型不符走默认值，未知结构回退 `parse_detail`（field/value 视图）。
- **执行器顺序**（`query/exec.rs::execute`）：首查（`page==1 && data_key.is_none()`）先条件预取（`condition_item`）→ `build_filters` → WeaTable「入口→`table/datas`→`table/counts`」或单请求 → parse → `QueryOutcome`。counts 非 401 失败降级 `total=None`（或取 `datas.count`），**401 必须透传 `SessionExpired`**；条件预取 `MissingParam`/`QueryFailed` 视为无条件（非致命），401/403/500/非 JSON 透传；入口内嵌条件优先于预取条件。
- **`build_filters` 优先级**：`fixed`（最前、不可覆盖）→ `params`（用户值 > `default` > `default_from`）→ 其余用户筛选透传（跳过已有键，空值省略）；必填为空 → `MissingParam(label)` 且**不发任何请求**。GET 一律追加 `__random__=<毫秒>`（参数经 `url::form_urlencoded` 编码后再拼，无参数为 `?__random__=`），POST 不追加。
- **失败判定先于解析**：`failure_message` 识别 `status ∈ {"0", 0, false, "false"}` 且存在 `msg`/`message`/`errorMsg`（按字符截断 200）→ `E9Error::QueryFailed`；入口取不到 key 且无失败信息 → `UnexpectedResponse`。`run_env_core` 闭包内 session/account 缺失时主动返回 `Err(SessionExpired)`，让「会话过期」与「真实 401」统一走 `start_session_expired`。
- **目录条目编写规则**（tech-design §5.5，新增条目必须满足）：id 唯一小写点分；`path` 以 `/api/` 开头且不带 query；`fixed` 只放常量；必填作用域参数 `required: true`；条件条目 `pipeline=Conditions` 且被 `condition_item` 引用；`drills[].target` 存在于目录；禁止写接口路径/`getAuthList`/`/api/ec/dev/table/*`；不改既有 id（钻取与文档以其为引用）。

### 代码踩坑

- **CR-001（P0，已闭合）嵌套 JSON 单元格未掩码**：`parse.rs` 的 `cell_text` 在列值为 Array/Object 时直接 `compact_json(v)`、`parse_detail` 顶层数组及 `detail_text` 的 Object/Array 分支直接 `compact_json` 原样序列化 → 内含 `password`/`token` 的嵌套键明文进入单元格/详情值（而 `raw` 已正确掩码）。修复：所有 `Value→文本` 出口先 `mask_value`（`compact_json(&mask_value(v))`），`conditions_to_table` 分组标题走 `mask_text`；新增 4 个 `parse::tests` 回归单测（嵌套对象/顶层数组/Rows hint/Tabs raw）。**结论**：按列 key 掩码对「列值是嵌套对象/数组」无效，凡序列化 JSON 文本的出口必须先递归掩码，`compact_json` 调用点应作为掩码审查清单。
- **CR-001 测试盲区**：fixtures 只用 `{"k":"v"}` 验证嵌套对象（不含敏感键），无法暴露该缺陷；嵌套敏感键用例必须写 `{"nested":{"password":"..."}}` / `[{"token":"..."}]` 并断言明文占位 `DEMO-` 不出现且含 `******`。`api-docs.md §1.7` 掩码表行（「不命中（示例）」误列命中项）也需与实现同步（CR-002）。
- **ByPage 接口 `columns` 仅 `[randomFieldId]`**：`getFormFieldsByPage`/`getFieldSetInfoByPage`/`getBrowserListByPage`/`getBrowserFieldsByPage` 的真实字段在 `datas` 行内（`fieldlabelname/fieldname/fieldtype/htmltype/ordernum`），必须靠条目 `columns_hint` 回退建列（样本 #528 得到 27 列）。
- **WeaTable 入口 key 四形态**：`{sessionkey}`（TopSessionkey）/ `{datas:"<dataKey>"}`（TopDataKeyString）/ `{type:1, datas:"<dataKey>"}`（TypedDatasString）/ `{data:{sessionkey}}`（NestedDataSessionkey，LDAP 3 条）；TypedDatasString 与 TopDataKeyString 对 `datas` 字符串可互换（不校验 `type`）。`int.datasource.list` 按 HAR 目录文字写 `sessionkey`，实为 `TypedDatasString` 读 `datas`——真实服务器形态列为人工 E2E 核对项。
- **抓包环境常量**：流程路径列表的 `menuIds=10001,10023,120` / `menuPathIds` 放目录 `wf.path.list.fixed`；`Referer: /wui/engine.html` 同理。两者服务器相关性未经真实环境验证，常量集中单点可改，列入人工 E2E #1/#3。
- **条件元数据四形态与载体**：`conditioninfo`（流程）/ `formField`（角色）/ `condition`（集成）/ `conditions`（角色成员 form），LDAP 为 `data.condition`；查找顺序顶层优先于 `data`、顶层空数组回退 `data`；`hide==true` 或 `belong=="MOBILE"` 跳过字段；`SELECT`/`SELECT_LINKAGE`→Select、含 `BROWSER`→Browser、`INPUT`→Input、`DATEPICKER` 等→Other；options `visible==false` 跳过、`selected==true` 为初值；`label` 缺失回退 `domkey[0]`→「未命名」。
- **管线归属易混**：`wf.path.tabs`（#130）是 `Detail` 管线（`tabs` 优先、`subTabs` 跳过），不是 `Tabs`；`Tabs` 端到端样本用 #121/#258。`wf.path.tabs` 样本 195 字符未触发 200 字符截断（按字符计），截断另用长串用例覆盖。
- **GPUI 细节（新增）**：`ScrollableElement`/`Disableable` trait 需显式 use 才能 `.overflow_y_scrollbar()`/`.disabled()`；侧边栏退出按钮 id 用 `"sidebar-logout"` 与账号卡片的 `"logout"` 区分，避免同帧重复 a11y ElementId；`cx.listener` 才能拿 `window`。JSON 面板每次 render 对整包做 `to_string_pretty` 并按行计数/最多渲染 2000 行，大响应（80–100KB）开销大（CR-003 遗留，应在状态层缓存格式化行）。
- **Windows 回环测试陷阱**：连已关闭的本地端口约 2.04s 才被拒（SYN 重传），超过测试 client `connect_timeout=2s` → 得 `Timeout` 而非 `Network`；覆盖 `Network` 分支用 `http://127.0.0.1:0`（立即 `WSAEADDRNOTAVAIL`），`Timeout` 另用 mock 延迟 + 短超时。另：用户显式 `appidForAppname` 优先于 `default_from` 是设计行为，测试期望应按此写。
- **serde_json 键序双模式**：`cargo test -p e9-core`（BTreeMap）与 `cargo test --workspace`（preserve_order）键序不同；测试对推断列/Detail 行顺序不要按索引断言，应按列键集合/字段名查找。

### E2E 经验

- **测试分层**（TASK-04 新增 91 项，`cargo test --workspace` 194 passed / 0 failed / 1 ignored）：`query_catalog.rs` 15（纯静态目录）、`query_parse.rs` 43（脱敏 fixture 解析/掩码/CR-001 回归）、`query_exec.rs` 24（沿用 `tests/common` 的 `MockServer::spawn` + `OaClient::with_client` 本地 mock HTTP，零外网）、`e9-app/src/app_state_tests.rs` +9（`QueryWorkbenchState` 纯方法）。全部测试数据为占位值（`示例*`/`DEMO-*`），mock 绑定 `127.0.0.1:0`、Drop 关闭、无临时文件。
- **GPUI 强依赖项不可单测**：`collect_filters(&App)`、`set_param_inputs`/`sync_pending_inputs`、13 个 `on_query_*` 处理器、`query_view`/`main_view` 渲染需 `Window`/`App`/`Context` 且 workspace 未启用 gpui test-support → 如实标 not-run，归人工 E2E #1–#4/#6；不要用骨架假测试冒充。
- **真实 E9 环境 E2E 为人工门禁（not-run）**：需真实凭证/管理员权限，凭证仅运行时输入；步骤见 `04-e2e/test-report.md §7`（按 `03-code/e2e-checklist-draft.md` 正式化）：四类查询与钻取、401 回登录、403、`%APPDATA%\e9-info\logs\app.log` 无 body/Cookie/表单值、`Referer`/`menuIds` 服务器相关性核对。静态检查（fmt/clippy/check/release build）**不计为** E2E 通过。
- **HAR 未覆盖样本须标注「构造样本」**：失败 `status`（HAR 仅 `"1"`/`true`）、`hide`/`belong:MOBILE`/`visible:false`、字符串 `count`、嵌套敏感键、缺失/失败入口 key 等在 HAR 无实例，`fixtures-source.md §12` 明确标注并作为构造边界用例。
- **已知遗留（P2，不阻塞）**：CR-003 JSON 面板重复格式化、CR-004 非 WeaTable `page_size=rows.len().max(1)` 与每页按钮不匹配、CR-005 条件字段合并无删除、CR-006 失败保留上次结果行；CR-004 当前行为已被测试固化，改动需同步更新 `query_exec.rs` 断言。

### 流程改进

- **契约先行 × 6 PT 并行**：tech-design §5.1–§5.9 给到类型/字段/函数签名级，6 个 sub-developer 白名单全局互斥（23 条唯一路径），首次集成无跨 PT 契约冲突，仅 5 处收口（serde_json 重导出、`AppContext` 导入、`ConditionGroup` 展平、dead_code、doc_lazy_continuation）。
- **一次性脚本核对必须固化为测试**：目录闭合性在 TASK-02/03 用 Python 脚本校验过一次，TASK-04 落成 `query_catalog.rs` 15 项永久守护——否则「155 条/钻取/条件引用」只在交付当天成立。
- **安全不变量验收要实质复核**：R6 的 acceptance 表 43/43 全 PASS，但 PT-03「单元格均掩码」在嵌套 JSON 场景实际不成立（CR-001）——评审应针对不变量做对抗性样本复现（`{"nested":{"password":...}}`）而非只看 `raw` 已掩码或表项齐全；修复轮最小化（仅 `parse.rs` + 文档一致性 + 4 回归单测 → 复审聚焦闭合与无回归），4 项 P2 记录遗留不阻断。
