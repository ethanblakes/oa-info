---
task_id: e9-info-query-v1
stage: TASK-03
author: 开发工程师
date: 2026-12-25
run_mode: manual
---

# 变更报告：e9-info-query-v1（e9-info v2 只读查询工作台）

依据：`02-design/tech-design.md`（函数级权威）+ `02-design/execution-plan.md`（6 个并行 PT）。
本次为纯增量实现：新增 e9-core 只读查询层（155 条静态目录 + 解析 + 通用执行器）与 e9-app 查询工作台（状态机 + 侧边栏分类导航 + 筛选/动态表格/分页/钻取/JSON 面板）；不改登录/环境/会话/TLS/钥匙串逻辑，不新增 crate 依赖。

## 一、并行任务摘要

| PT | 标题 | 执行 | files_changed | 结果 |
|----|------|------|---------------|------|
| PT-01 | e9-core 查询基础层：类型契约、敏感掩码、查询错误变体、OaClient Referer 增量与模块接线 | sub-developer-PT-01 | 6（3 CREATE / 3 MODIFY） | PASS（6/6 acceptance） |
| PT-02 | e9-core 静态查询目录：四类 155 条不可变 QueryItem（20/44/60/31）+ 聚合查找 | sub-developer-PT-02 | 5（全部 CREATE） | PASS（6/6） |
| PT-03 | e9-core 解析与通用执行器（parse.rs/exec.rs）+ 脱敏 HAR fixture 素材 | sub-developer-PT-03 | 3（全部 CREATE） | PASS（9/9） |
| PT-04 | e9-app 查询工作台状态机与桥接：QueryWorkbenchState + RootView 处理器 + 重置挂钩 | sub-developer-PT-04 | 3（1 CREATE / 2 MODIFY） | PASS（8/8） |
| PT-05 | e9-app 查询界面：侧边栏分类导航 + 查询工作台（筛选/动态表格/分页/钻取/JSON 面板） | sub-developer-PT-05 | 3（1 CREATE / 2 MODIFY） | PASS（7/7） |
| PT-06 | 文档产物：api-docs.md + e2e-checklist-draft.md + README 查询工作台章节 | sub-developer-PT-06 | 3（2 CREATE / 1 MODIFY） | PASS（7/7） |

- 派发方式：单条 message 内并行派发 6 个 sub-developer（general-purpose），无依赖、白名单全局互斥（23 条唯一绝对路径，无重复）。
- 阶段目录所有权：TASK-03 产物仅落 `03-code/`（`api-docs.md`、`e2e-checklist-draft.md`、`fixtures-source.md`）与 `README.md`；未写入 `04-e2e/` 或 `05-knowledge/`。
- 集成修复（主 developer 在白名单内完成，见 §五）。

## 二、变更文件清单（23 个白名单文件 + 1 个本阶段产物）

### e9-core（PT-01 / PT-02 / PT-03）

| 文件 | 操作 | 说明 |
|------|------|------|
| `crates/e9-core/src/query/types.rs` | CREATE（267 行） | §5.1 全部类型：Category/Method/ParamKind/Choice/ParamSpec/EntryKey/Pipeline/Drill/QueryItem/Column/TableRow/TableData/ConditionKind/ConditionOption/ConditionField/ConditionGroup/QueryOutcome |
| `crates/e9-core/src/query/mask.rs` | CREATE（54 行） | `MASK="******"`、`is_sensitive_key`、`mask_value`（递归、null 不改）、`mask_text` |
| `crates/e9-core/src/query/mod.rs` | CREATE（21 行） | 声明 `catalog/exec/mask/parse/types` 并 re-export（all_items/count/find/items_in、execute/execute_conditions/resolve_drill_params/ExecuteRequest、mask 三项+MASK、types::*） |
| `crates/e9-core/src/error.rs` | MODIFY | 新增 `QueryFailed{msg}`（"查询失败：{}"+truncate_200）、`MissingParam(String)`、`UnexpectedResponse`、`query_failed()`；既有变体与文案未改 |
| `crates/e9-core/src/http.rs` | MODIFY | 新增 `QUERY_REFERER="/wui/engine.html"`、`LOGIN_REFERER="/wui/index.html"`、`get_json_with_referer`/`post_json_with_referer`、`request_with_referer`、`normalize_referer`；原 `request()` 委托 LOGIN_REFERER，行为等价 |
| `crates/e9-core/src/lib.rs` | MODIFY | `pub mod query;` + re-export；`pub use serde_json;`（集成修复，见 §五） |
| `crates/e9-core/src/query/catalog.rs` | CREATE（60 行） | `all_items()`（OnceLock，System→Workflow→Cube→Integration）、`find`、`items_in`、`count`；以 `#[path]` 挂载四个分类文件 |
| `crates/e9-core/src/query/catalog_system.rs` | CREATE（471 行） | 系统与角色 20 条（sys.role.* / sys.rightgroup.* / sys.org.tree / sys.*.check / sys.wf.index） |
| `crates/e9-core/src/query/catalog_workflow.rs` | CREATE（1475 行） | 流程管理 44 条（wf.wftype.* / wf.path.* / wf.node.* / wf.form.*） |
| `crates/e9-core/src/query/catalog_cube.rs` | CREATE（2195 行） | 建模引擎 60 条（cube.app/mode/form/list/browser/modetree/remind/resource/board/custompage/interface/setting/lic/right.check） |
| `crates/e9-core/src/query/catalog_integration.rs` | CREATE（845 行） | 集成中心 31 条（int.home/datasource/ldap*/schedule/workflowflow/datashow/todocenter*/todoclient*/hrsync*） |
| `crates/e9-core/src/query/parse.rs` | CREATE（878 行） | §5.4 全部纯函数：parse_entry_key / failure_message / parse_table_data / parse_wea_table / parse_rows / parse_app_tree / parse_tabs / parse_detail / parse_conditions / conditions_to_table / to_table / strip_html |
| `crates/e9-core/src/query/exec.rs` | CREATE（466 行） | §5.6 常量与类型 + build_filters / query_path_with_random / execute_conditions / resolve_drill_params / execute（条件预取、WeaTable 两段式、counts 降级、request_json） |

### e9-app（PT-04 / PT-05）

| 文件 | 操作 | 说明 |
|------|------|------|
| `crates/e9-app/src/main.rs` | MODIFY | 仅新增 `mod query_state;` |
| `crates/e9-app/src/query_state.rs` | CREATE（415 行） | QueryView / ParamInput / QueryBackEntry / QueryWorkbenchState（§5.7 全字段）+ new/reset_all/reset_result/toggle_category/set_param_inputs/apply_conditions/sync_pending_inputs/collect_filters/selected_row_value/total_pages/has_next_page |
| `crates/e9-app/src/app_state.rs` | MODIFY | `RootView.query` 字段 + 13 个 `on_query_*` 处理器 + open_query_item/run_query/apply_query_outcome + 6 处 `query.reset_all()` 挂钩 + `Render::render` 调 `sync_pending_inputs` |
| `crates/e9-app/src/ui/mod.rs` | MODIFY | 新增 `pub mod query_view;` |
| `crates/e9-app/src/ui/main_view.rs` | MODIFY（264 行） | 侧边栏 220px 分类导航（「账号信息」+ 四分类展开/收起 + 条目行 + 退出登录）+ 内容区分发（账号卡片保留 / 查询工作台） |
| `crates/e9-app/src/ui/query_view.rs` | CREATE（527 行） | 头部（面包屑/返回上级/note）+ 筛选区（Select 按钮组/Input/必填 *）+ 查询/重置 + 错误与加载提示 + 动态表格（表头固定/横向滚动/行选中/空态）+ 分页条（10/20/50/100、上一页/下一页、原始 JSON）+ 右侧 JSON 面板（钻取按钮、2000 行截断、关闭） |

### 文档与素材（PT-03 / PT-06）

| 文件 | 操作 | 说明 |
|------|------|------|
| `artifacts/e9-info-query-v1/03-code/api-docs.md` | CREATE（2431 行 / 139 KB） | 接入的远程 E9 只读查询接口文档：通用约定、错误映射表、155 条接口清单、鉴权、只读保证与排除清单、与目录一致性（155 id） |
| `artifacts/e9-info-query-v1/03-code/e2e-checklist-draft.md` | CREATE（298 行） | 真实环境人工 E2E 清单草稿，覆盖需求 §6 验收 1–7，逐项标注人工门禁/单测归属与凭证规则 |
| `artifacts/e9-info-query-v1/03-code/fixtures-source.md` | CREATE（994 行） | 脱敏 HAR fixture 素材（条件 / WeaTable datas / counts / 入口 key 四形态 / InlineTable / Rows / AppTree / Tabs / Detail / 失败 status 构造）与预期解析结果 |
| `README.md` | MODIFY（+71 行） | 新增「查询工作台（v2）」章节（四类能力、只读边界、目录结构、命令、已知限制、API 文档位置） |

## 三、方案映射（tech-design → 实现）

| 方案章节 | 实现位置 | 状态 |
|----------|----------|------|
| §5.1 query/types.rs | `crates/e9-core/src/query/types.rs` | 逐字一致 |
| §5.2 error.rs / http.rs 增量 | `error.rs`（3 变体 + query_failed）、`http.rs`（QUERY_REFERER / *_with_referer / normalize_referer） | 一致 |
| §5.3 mask.rs | `crates/e9-core/src/query/mask.rs` | 一致 |
| §5.4 parse.rs | `crates/e9-core/src/query/parse.rs`（12 个 pub 函数） | 一致 |
| §5.5 catalog + 四个分类文件 | `catalog.rs` + `catalog_system/workflow/cube/integration.rs`（155 条） | 一致 |
| §5.6 exec.rs | `crates/e9-core/src/query/exec.rs` | 一致 |
| §5.7 query_state.rs | `crates/e9-app/src/query_state.rs` | 一致 |
| §5.8 app_state.rs 增量 | `crates/e9-app/src/app_state.rs`（13 处理器 + 3 内部方法 + 6 重置挂钩 + Render 同步） | 一致 |
| §5.9 ui/main_view.rs + ui/query_view.rs | `crates/e9-app/src/ui/main_view.rs`、`ui/query_view.rs` | 一致（细节偏差见 §六） |
| §5.10 文档产物 | `03-code/api-docs.md`、`03-code/e2e-checklist-draft.md`、`README.md` | 一致 |
| §六 155 条接口清单（20/44/60/31） | 四个 catalog 文件 + api-docs.md | 一致（脚本核对） |
| §七 只读与安全边界 | 目录无写接口/无 getAuthList/无 table/*；掩码在 core 边界；日志仅 item/page/ok/错误变体；Referer 同源校验 | 满足 |
| §八 兼容性（不新增依赖、不改登录/环境/会话/TLS） | Cargo.toml/Cargo.lock 未变；`cargo test -p e9-app` 6 passed、`cargo test -p e9-core` 不回归 | 满足 |
| §九 测试策略 | 测试文件归 TASK-04；本次仅准备 `fixtures-source.md`、`e2e-checklist-draft.md` | 符合 |

## 四、Acceptance 验证结果

> 逐项对应 `execution-plan.md` 各 PT 的 acceptance（共 43 项）。验证手段：逐文件代码核对、Python 静态脚本（目录闭合性/计数/钻取/条件/写接口扫描）、`cargo fmt/check/clippy/test/build` 集成门禁。

| PT | Acceptance 项 | 结果 | 说明 |
|----|---------------|------|------|
| PT-01 | types.rs 与 §5.1 类型/字段名/枚举变体完全一致 | PASS | types.rs 267 行；17 个类型逐字核对；Category::ALL 顺序与 id/title 正确；Pipeline 7 变体；QueryOutcome 8 字段 |
| PT-01 | mask.rs：is_sensitive_key 命中 7 片段 + xxxpwd/privatekey；mask_value 递归且不改 null | PASS | mask.rs:9-54；小写后 contains/ends_with("pwd")；对象/数组递归、敏感键仅非 null 替换为 MASK |
| PT-01 | error.rs 新增 3 变体中文 Display 正确、QueryFailed 截断 200、既有未改 | PASS | error.rs:118-150；`query_failed()` 构造处 + Display 双重 truncate_200；既有变体/文案/RejectReason 未动 |
| PT-01 | http.rs 原有请求委托 LOGIN_REFERER 行为未改；*_with_referer 用传入 Referer，非法值回退 /wui/index.html | PASS | http.rs:28-30,105-121,132,136-154,255-264；重定向/401/403/错误分类/日志脱敏逻辑原样；normalize_referer 要求以 `/` 开头、非 `//`、不含 `://` |
| PT-01 | lib.rs 声明 pub mod query；query/mod.rs 声明 5 子模块并 re-export（全量 check 属集成门禁） | PASS | lib.rs:25,37-47；mod.rs 21 行；集成门禁 cargo check 通过 |
| PT-01 | 无新增 crate 依赖；无 body/Cookie/表单值日志；rustfmt 通过 | PASS | Cargo.toml/Cargo.lock 未改；新代码无日志输出值；`cargo fmt --all -- --check` 退出 0 |
| PT-02 | 四分类 20/44/60/31 共 155 条，id 全局唯一且与 §6.1–§6.4 逐一对应 | PASS | 脚本实测：system=20 workflow=44 cube=60 integration=31，合计 155，唯一 id 155；与 tech-design 155 个 id 集合与顺序完全一致 |
| PT-02 | 不含写接口语义、不含 getAuthList、不含 /api/ec/dev/table/* | PASS | 155 条 path 均 `/api/` 开头、无 query、无 `table/`、无 getAuthList；含 add/save 字面子串的 7 条路径均为 §6 表格内只读查询（addInOperate/get*、get*AddForm、getSaveOrUpdateConfigList） |
| PT-02 | 每个 drills[].target 存在、目标参数键存在、同条目 target 不重复 | PASS | 脚本：77 项钻取 0 错误（target 均存在；映射键大小写与目标 params 一致；同条目无重复 target） |
| PT-02 | condition_item 指向存在且 pipeline=Conditions 条目；appidForAppname default_from="appid" 且 appid 在前 | PASS | 19 条 condition_item 校验 0 错误（含 wf.form.select.list 条件内嵌、condition_item=None）；9 处 appidForAppname 均 default_from=Some("appid") 且 appid 在前 |
| PT-02 | WeaTable EntryKey 与 §6 标注一致；Parameters/headers 与 HAR 目录路径一致 | PASS | WeaTable 31 条：TopSessionkey / TopDataKeyString（int.schedule.list）/ TypedDatasString（4 条 ByPage + int.datasource.list）/ NestedDataSessionkey（LDAP 3 条）；4 条 columns_hint 与 §6.3 hint 键一致；cube.mode.defaultval/condition 为 Select（含 HAR 原文 defualtValList） |
| PT-02 | title/note/label 简体中文；catalog.rs 提供 all_items/find/items_in/count（全量编译属集成门禁） | PASS | 脚本：155 条 title/note 与全部 drill label 非空且含中文；catalog.rs 60 行四函数齐全；集成门禁编译通过 |
| PT-03 | parse.rs 公开函数与 §5.4 签名一致；无 I/O、无 panic 路径 | PASS | 12 个 pub fn 签名一致；parse.rs 无文件/网络访问；grep 无 `unwrap()/expect(/panic!/unreachable!`（仅 unwrap_or*） |
| PT-03 | columns 过滤 display=false/hide=true/randomField*；ByPage 最小 columns 用 hint；span HTML 被剥离 | PASS | parse_table_data + infer_columns 实现；strip_html 去标签并还原 6 种实体；fixtures §2/§8 给出预期 |
| PT-03 | parse_conditions 覆盖 conditioninfo/formField/condition/conditions 及 data 嵌套；kind 映射 INPUT/SELECT*/BROWSER/Other | PASS | parse.rs:370；顶层四键按序 + data 下同四键；SELECT*→Select、BROWSER→Browser、INPUT→Input、其余→Other；fixtures §1 逐项预期 |
| PT-03 | build_filters：fixed 不被覆盖；default_from 生效；必填缺失→MissingParam(label)；额外筛选透传 | PASS | exec.rs:47-100；fixed 先入且不可覆盖；用户值 > default > default_from；required 空 → MissingParam(label)；额外筛选跳过已有键与原样透传 |
| PT-03 | execute：WeaTable 入口→datas→counts；data_key 复用跳过入口；401/403/非JSON/网络透传；未知 key→UnexpectedResponse；status 失败→QueryFailed | PASS | exec.rs:201-317；datas 表单 dataKey/current/sortParams=[]/pageSize；counts 仅 SessionExpired 透传、其余降级 None；失败 status→QueryFailed；缺 key 无 msg→UnexpectedResponse |
| PT-03 | resolve_drill_params 支持 row:a|b 候选顺序 / param:k / const:v；输出仅含命中项 | PASS | exec.rs:151-187；const: 空串仍输出；未知前缀跳过；无 panic |
| PT-03 | raw、TableRow.raw、敏感单元格均掩码；日志不含 body/Cookie/表单值 | PASS（修复轮复验） | 首轮 CR-001（嵌套 JSON 单元格/详情值未掩码）已修复并复验：`cell_text` 嵌套对象/数组、`parse_detail` 顶层数组、`detail_text` 对象/数组分支均先 `mask_value` 再序列化；`conditions_to_table` 分组标题统一经 `mask_text`；新增 4 个单测 `query::parse::tests::*` 覆盖嵌套敏感键（`{"nested":{"password":...}}`、`[{"token":...}]`、Rows hint、Tabs raw）全部通过；`raw`/`TableRow.raw`/标量敏感单元格掩码不变；exec.rs:205-215 仅 item.id/page/ok/错误变体名；无 URL/query/表单/body 日志 |
| PT-03 | fixtures-source.md 非空，覆盖 8 类样本且每项标来源与预期，无真实凭证/Cookie/敏感明文 | PASS | 994 行 12 节：#16/#120/#864/#878、#22/#125/#528、counts、#17/#527/#910/#877、#285/#109、#374/#524、#329、#121/#258/#130、#172 xml、失败 status 构造；全部占位值 |
| PT-03 | 全量 cargo check/test 属集成门禁，由 developer 合并后统一执行 | PASS | 本次集成门禁已执行：cargo check / clippy / test 全部通过（见 §七） |
| PT-04 | query_state.rs 类型/字段/方法与 §5.7 一致；RootView 新增 pub query 且默认 QueryView::Account | PASS | query_state.rs 415 行；字段逐项对齐；new() active_view=Account、page=1、page_size=20；app_state.rs RootView.query 初始化 |
| PT-04 | §5.8 的 13 个 pub 处理器全部存在且签名一致 | PASS | app_state.rs:1283-1506：13 个 `on_query_*` 全部 `&mut self, ..., cx: &mut Context<Self>`，与 §5.8 逐字一致 |
| PT-04 | 所有查询经 run_env_core 后台执行；busy 时 Busy 中文提示且不发请求；结果应用前校验 active_item | PASS | run_query 先 `is_busy` → Busy 提示并 return；execute 仅在 run_env_core 的 work 闭包；apply_query_outcome 首行校验 `active_item == Some(item_id)` |
| PT-04 | work 闭包 session 缺失/account 为空 → SessionExpired；结果 SessionExpired 调 start_session_expired | PASS | 闭包返回 `Err(E9Error::SessionExpired)`；apply_query_outcome 的 Err(SessionExpired) 分支清 loading 后调 `self.start_session_expired(env_id, cx)` |
| PT-04 | submit→page=1/data_key=None；page 复用 last_filters+data_key；page_size 重新首查；reset 重置输入后重新提交 | PASS | 对应处理器实现与 §5.8 语义一致；page_size 夹取 10/20/50/100 |
| PT-04 | 钻取经 resolve_drill_params；back_stack/breadcrumb 维护；drill 找不到 target 时忽略 | PASS | on_query_drill 查 drills→resolve_drill_params→压栈→open；未找到即 return；on_query_back 弹栈恢复并 breadcrumb.pop() |
| PT-04 | start_startup/on_env_switch/on_logout Ok/start_submit Ok/start_session_expired/on_delete_confirm 均调用 query.reset_all() | PASS | grep 实测 6 处：app_state.rs:392 / 1018 / 907 / 768 / 964 / 1251 |
| PT-04 | Render::render 调 sync_pending_inputs；不触碰既有逻辑；无新增 crate 依赖 | PASS | app_state.rs:1661；`cargo test -p e9-app` 6 passed（既有单测不回归）；Cargo.toml 未改 |
| PT-05 | main_view 侧边栏含「账号信息」+ 四分类标题 + 展开/收起条目 + 退出登录；点击条目触发 on_query_item_select | PASS | main_view.rs:47-149（Category::ALL、expanded、items_in、active_item 高亮、`main-sidebar-scroll`、`sidebar-logout`/`logout`、`keyring-banner-main`、`main-error`、`back-login-fallback`） |
| PT-05 | query_view 渲染筛选（INPUT、SELECT 按钮组、必填 *）、查询/重置、加载与错误中文提示 | PASS | query_view.rs:91-163；`query-error` Alert + 「正在查询…」/status_text；`query-submit`/`query-reset` |
| PT-05 | 动态表格：列头取 columns.title、单元格取 row.cells、横向滚动、长文本截断、行点击高亮、空态提示 | PASS | query_view.rs:216-299（`query-table-scroll`/`query-table-body`、cell_width 240/180/140、cell_text 截断 80、`query-row-{idx}`、空态「未查询到数据。」） |
| PT-05 | 分页条：总数/页码、上一页/下一页禁用、每页 10/20/50/100、原始 JSON | PASS | query_view.rs:302-377（`query-prev`/`query-next`/`query-ps-{n}`/`query-raw-json`） |
| PT-05 | 行选中 JSON 面板显示选中行 raw 与钻取按钮；原始 JSON 显示整包；面板可关闭可滚动，2000 行截断提示 | PASS | query_view.rs:377-503（`query-json-close`、`drill-{target}`、`query-json-scroll`、MAX_JSON_LINES=2000 截断提示、「无 JSON 数据」） |
| PT-05 | 全部界面文案简体中文；仅通过 RootView/QueryWorkbenchState 已定义字段与方法交互 | PASS | 13 个处理器与 §5.7 字段调用点逐一核对（grep 见 §八） |
| PT-05 | 不新增 crate 依赖；账号卡片/退出登录/钥匙串横幅/登录错误横幅保留；全量编译属集成门禁 | PASS | Cargo.toml 未改；既有横幅/卡片/按钮保留；集成门禁 cargo check/clippy 通过 |
| PT-06 | api-docs.md 存在且非空 | PASS | 2431 行 / 139392 字节，YAML front matter 完整 |
| PT-06 | api-docs.md 覆盖 §6 全部 155 条（方法路由、固定/可填参数、管线、响应要点、鉴权、错误码） | PASS | 脚本：tech-design 155 个 id 在文档中 0 缺失；含方法+路由+参数（* 必填、= 默认、← default_from）+管线+条件来源+请求示例+响应要点+钻取关系 |
| PT-06 | 含通用约定（Cookie、请求头、__random__、WeaTable 两段式、条件元数据、掩码规则）与错误映射表及排除清单 | PASS | §1 通用约定（`__random__` 103 处、`table/datas`、`table/counts`、Referer、X-Requested-With、`******`）；错误映射表覆盖 14 变体；§5.2 排除清单 |
| PT-06 | 路由与 §6 / HAR 目录一致；不含写接口或 getAuthList | PASS | 155 条方法与路由 0 偏差；`getAuthList` 字面量 0 次（以描述表述排除原因）；写接口仅出现于排除清单并标注禁止接入 |
| PT-06 | e2e-checklist-draft.md 覆盖需求 §6 验收 1–7，标注人工门禁/单测归属与凭证处理规则 | PASS | 298 行；#1–#7 分节 + 验收覆盖核对表；每节含归属与凭证处理条目 |
| PT-06 | README 新增查询工作台章节，命令与已实现能力描述准确，无新增未声明的写操作 | PASS | README.md:27「查询工作台（v2）」；命令与只读边界/已知限制与实现一致 |
| PT-06 | 产物仅落 03-code/ 与 README.md，未写入 04-e2e/ 或 05-knowledge/ | PASS | `find -newermt` 实测变更文件全部落在 23 条白名单 + workflow-state.json；04-e2e/05-knowledge 未出现 |

**统计：43 项 acceptance，PASS 43 / FAIL 0 / NOT_RUN 0。**

## 五、集成修复说明（主 developer，均限于白名单内文件）

| # | 现象（集成门禁） | 修复 | 文件 |
|---|------------------|------|------|
| 1 | `e9-app` 未直接依赖 `serde_json`，`query_state.rs`/`query_view.rs` 报 `E0433`；Cargo.toml 不在白名单 | 在 `e9-core/src/lib.rs` 增加 `pub use serde_json;`，e9-app 侧 `use e9_core::serde_json;`（同一 crate 实例，类型一致；Cargo.toml/Cargo.lock 保持不变） | `crates/e9-core/src/lib.rs`、`crates/e9-app/src/query_state.rs`、`crates/e9-app/src/ui/query_view.rs` |
| 2 | `cx.new(...)` 报 `E0599`（`AppContext` trait 未导入） | `query_state.rs` 增加 `use gpui_kit::AppContext as _;` | `crates/e9-app/src/query_state.rs` |
| 3 | `apply_conditions` 期望 `Vec<ConditionField>`，`QueryOutcome.conditions` 为 `Vec<ConditionGroup>`（`E0308`） | 按 §5.7/§5.8 契约保持 `apply_conditions(fields)` 签名不变，在 `apply_query_outcome` 中将 `ConditionGroup.fields` 展平后传入 | `crates/e9-app/src/app_state.rs` |
| 4 | `QueryBackEntry.title` 未读取（dead_code 警告，`-D warnings` 失败） | `on_query_back` 在面包屑为空时用 `entry.title` 兜底（防御性，不改变正常路径） | `crates/e9-app/src/app_state.rs` |
| 5 | `clippy::doc_lazy_continuation`（query_view.rs 模块文档以 `+` 开头续行） | 重排模块文档为完整段落 | `crates/e9-app/src/ui/query_view.rs` |

集成过程中无跨 PT 契约改名/签名冲突；PT-02/03/04/05 严格按 §5.1/§5.5/§5.6/§5.7/§5.8 书写，一次对齐。

## 六、偏差与实现说明（不影响验收）

- **PT-02**：`query/mod.rs` 不在 PT-02 白名单，故在 `catalog.rs` 内以 `#[path = "catalog_*.rs"] mod catalog_*;` 挂载四个分类文件；对外 API 仍为 `catalog::all_items/find/items_in/count`（tech-design §5.5 未要求 mod.rs 声明分类模块）。
- **PT-04**：`reset_result()` 额外清空 `json_is_row`/`status_text`；`set_param_inputs()` 额外清空 `pending_conditions`；`run_query(reset_last=true)` 同步 `page_size`；`ConditionKind::Browser/Other` 映射为 `ParamKind::Text`（`ParamKind` 无 Browser 变体）；`apply_query_outcome` 的 SessionExpired 分支取 `self.active_env`（由 `run_env_core` 陈旧性守卫保证一致）；为 `clippy -D warnings` 增加 `impl Default` 与 `run_query` 的 `#[allow(clippy::too_many_arguments)]`。
- **PT-05**：侧边栏退出登录按钮 id 为 `"sidebar-logout"`（账号卡片仍为 `"logout"`），避免同帧重复 a11y ElementId；`render_table` 多包一层 `div` 以保持 `-> Div` 契约；新增私有辅助 `render_json_lines`。
- **PT-03**：`query_path_with_random` 签名按 §5.6 不含 params，参数编码由 `request_json`/`build_get_path` 用 `url::form_urlencoded` 完成后再追加 `__random__`；条件预取时条件条目 id 在目录缺失视为「条件不可得」（非致命，不 panic）；`parse_detail` 的 `TableRow.raw` 为「该行字段路径的掩码 JSON」，整包掩码仍由 `QueryOutcome.raw` 提供。
- **PT-06**：`api-docs.md` 中不出现 `getAuthList` 字面量（以「接口引擎授权列表查询接口（返回明文 password/systemid，禁止接入）」表述排除原因）；写接口仅在排除清单中标注禁止接入。
- **供 TASK-04 注意**：目录中 7 条只读路径含 `add`/`save` 字面子串（`addInOperate/get*`、`get*AddForm`、`getSaveOrUpdateConfigList`），断言"无写接口"应以 §6.5 排除清单/白名单精确判定，避免朴素子串匹配误报；`wf.path.tabs`（#130）按 §6.2 为 `Detail` 管线，`Tabs` 端到端样本用 #121/#258。

## 七、集成门禁与自检结果

| 检查项 | 命令 | 结果 |
|--------|------|------|
| 格式 | `cargo fmt --all -- --check` | PASS（退出 0） |
| 编译 | `cargo check --workspace` | PASS（0 error / 0 warning） |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` | PASS（退出 0） |
| 核心单测 | `cargo test -p e9-core` | PASS（97 passed＝93 既有 + 4 新增 parse::tests 掩码回归；0 failed；1 ignored＝既有 keyring_stress_probe） |
| 应用既有单测 | `cargo test -p e9-app` | PASS（6 passed；0 failed） |
| Release 构建 | `cargo build --release --workspace` | PASS（Finished release profile in 2m 44s；产出 `target/release/e9-info.exe`，约 17 MB） |
| 白名单边界 | `find . -newermt "2026-12-25 14:20:00"`（排除 target/） | PASS：变更文件 = 23 条白名单并集 + workflow-state.json，无越界 |
| 阶段目录所有权 | 人工核对 | PASS：TASK-03 产物仅在 `03-code/`（api-docs.md / e2e-checklist-draft.md / fixtures-source.md）与 README.md；未写 04-e2e/、05-knowledge/ |
| 依赖 | `Cargo.toml` / `Cargo.lock` 未修改 | PASS：不新增 crate 依赖 |
| 安全 | 代码扫描 + 复核 | PASS：新代码无 `unwrap()/expect/panic!`；无 body/Cookie/表单值/URL query 日志；掩码在 core 数据边界完成；`normalize_referer` 仅允许同源 `/` 路径；目录无写接口/无 getAuthList/无 table/*；未新增网络写入 |

## 八、遗留事项

1. **真实环境 E2E（人工门禁）**：`Referer: /wui/engine.html` 与 `menuIds/menuPathIds` 的服务器相关性需真实 E9 核对（常量集中，单点可改）；按 `03-code/e2e-checklist-draft.md` 执行，凭证运行时输入。
2. **TASK-04 待补测试**：`query_catalog`（闭合性/无写接口/钻取/条件）、`query_parse`（fixtures-source.md 素材）、`query_exec`（build_filters/两段式/钻取/错误透传，mock HTTP）、`QueryWorkbenchState` 纯方法；注意 §六 的 7 条含 add/save 字面只读路径与 Tabs 样本选择。
3. **serde_json 依赖形态**：e9-app 经 `e9_core::serde_json` 重导出使用（因 Cargo.toml 不在 TASK-03 白名单）；如后续允许改 Cargo.toml，可改为 e9-app 直接依赖并移除重导出。
4. **`api-docs.md` 的 getAuthList 表述**：文档未出现该字面量（以描述表述排除原因）；若需要按字面检索排除项，见 §5.2 排除清单。
5. **HAR 未覆盖的边界样本**：失败 status、`hide`/`MOBILE`/`visible:false` 条件字段在 HAR 中无实例，`fixtures-source.md` 已标注为「构造样本」，TASK-04 需按构造样本测试。

## 九、CODE-REVIEW 修复轮（CR-001 / CR-002）

- 审查报告：`03-code/review-report.md`（结论 FAILED：P0=1 CR-001，P1=0，P2=5）。
- 本轮修改文件（均在白名单内）：`crates/e9-core/src/query/parse.rs`（PT-03）、`artifacts/e9-info-query-v1/03-code/api-docs.md`（PT-06）。

### 9.1 CR-001（P0，已修复）：嵌套 JSON 单元格/详情值未掩码

**修复前**（`parse.rs`）：
- `cell_text`：`Some(v @ (Value::Array(_) | Value::Object(_))) => span_fallback(row, key).unwrap_or_else(|| compact_json(v))` —— 列值为对象/数组时直接序列化原文，内含 `password`/`token` 等敏感键原样进入单元格。
- `parse_detail` 顶层数组分支：`let text = compact_json(value);` —— 数组元素内敏感键原样展示。
- `detail_text`：`other => compact_json(other)` —— 对象展开一层后的二级对象/数组、`_` 分支的对象/数组原样序列化。

**修复后**：
- `cell_text`：`span_fallback(row, key).unwrap_or_else(|| compact_json(&mask_value(v)))`（覆盖 `parse_table_data` / `parse_rows` / `parse_tabs` 全部经 `cell_text` 的路径）。
- `parse_detail` 顶层数组分支：`let text = compact_json(&mask_value(value));`。
- `detail_text`：`other => compact_json(&mask_value(other))`（对象展开一层分支 `detail_text(sub_value)` 与 `_` 分支自动覆盖）。
- `conditions_to_table`：分组标题统一走 `mask_text("group", &group_title)`（与 label/key/options 一致；options 文本原本已 `mask_text("options", ...)`，raw 已 `mask_value`）。
- `strip_html` 兜底文本：仅对 `<key>span` 的 HTML 文本去标签，仍按列 key 经 `mask_text` 处理；该路径产出的是展示文本而非嵌套 JSON，不含可解析的敏感键结构，复核结论：无需额外掩码（不在本次修改范围）。

**新增回归单测（`parse.rs` 内 `#[cfg(test)] mod tests`，不新增文件）**：
| 单测 | 样本 | 断言 |
|------|------|------|
| `nested_sensitive_values_are_masked_in_cells` | `columns:[info]`、`datas:[{info:{nested:{password,token}}}, {info:{secret, items:[{accessToken}]}}]` | 单元格含 `******` 且不含 `DEMO-`；`row.raw` 不含 `DEMO-` |
| `nested_sensitive_values_are_masked_in_detail_expansion` | `{"baseInfo":{"nested":{"password":"DEMO-PASSWORD"}}}` | 行 = `baseInfo.nested` / 掩码值；`raw` 无明文 |
| `top_level_array_detail_values_are_masked` | `{"list":[{"token":"DEMO-TOKEN"},{"password":"DEMO-PASSWORD"}]}` | 详情值含 `******` 且无 `DEMO-`；`raw` 无明文 |
| `nested_sensitive_values_are_masked_in_rows_hint_and_tabs` | `parse_rows` hint 列值为 `{"pwd":...}`；`parse_tabs` 嵌套 `{"secret":...}` | 单元格/`raw` 均无 `DEMO-`，单元格含 `******` |

**复验**：PT-03 第 7 项「raw 与 TableRow.raw、敏感单元格均掩码」→ PASS（见 §四对应行已同步更新）。

### 9.2 CR-002（P2，已修复）：api-docs.md §1.7 掩码说明一致性

- 修正「不命中（示例）」行：移除误列的命中示例，改为 `pwdFlag`（以 `pwd` 开头而非结尾）、`description`、`username`；`passwordPolicyDesc`、`tokenType` 并入「包含子串」行。
- 更新掩码范围表述：补充「详情值」与「嵌套 JSON 单元格先经 `mask_value` 再序列化（二级以上敏感键显示 `******`）」，与 CR-001 修复后行为一致。

### 9.3 其余 P2 处置（不阻塞复审）

| 编号 | 结论 | 理由 |
|------|------|------|
| CR-003 JSON 面板每次 render 重复 `to_string_pretty` | 记录为遗留（未改） | 只需在 `QueryWorkbenchState` 增加缓存字段，会改动 §5.7 固定结构契约；`raw_json` 已掩码，无安全问题。列入遗留事项，待后续版本在状态结构层引入缓存 |
| CR-004 非 WeaTable 的 `page_size=行数` | 记录为遗留（未改） | `exec.rs` 该赋值直接来自 tech-design §5.6 `execute` 伪代码；翻页按钮在 `data_key=None` 时已禁用，无功能影响 |
| CR-005 条件字段合并无删除 | 记录为遗留（未改） | 需在 `QueryWorkbenchState` 增加条件派生 key 集合字段（改 §5.7 结构契约）；当前仅在服务器条件元数据收缩时出现残留，不涉及安全 |
| CR-006 失败时保留上次结果行 | 记录为遗留（未改） | 属 UX 改进，需调整 `run_query`/`apply_query_outcome` 的清理时机；无数据泄漏（旧数据为已掩码数据） |

> 上述 4 项均为 P2 建议（不影响审查结论），已作为遗留事项记录，建议在 TASK-04 或后续版本处理。

### 9.4 修复轮门禁实测（真实结果）

| 检查项 | 命令 | 结果 |
|--------|------|------|
| 格式 | `cargo fmt --all -- --check` | PASS（退出 0） |
| 编译 | `cargo check --workspace` | PASS（0 error / 0 warning） |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` | PASS（退出 0） |
| 核心单测 | `cargo test -p e9-core` | PASS（97 passed＝93 既有 + 4 新增；0 failed；1 ignored） |
| 应用单测 | `cargo test -p e9-app` | PASS（6 passed；0 failed） |
| Release 构建 | `cargo build --release --workspace` | PASS（Finished release profile in 1m 32s；`target/release/e9-info.exe` 重新生成） |
| 白名单边界 | `find . -newermt ...`（排除 target/） | PASS：本轮仅修改 `parse.rs`、`api-docs.md`、`change-report.md`、`workflow-state.json`（均允许） |
