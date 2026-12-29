---
task_id: e9-info-query-v1
stage: TASK-02
author: 架构师
date: 2026-12-25
run_mode: manual
---

# 技术方案：e9-info v2 —— 流程-建模只读查询工作台

> 需求权威：`artifacts/e9-info-query-v1/01-requirement/requirement-report.md`（用户已确认：四类只读接口全纳入 + 通用表格/钻取/原始 JSON 详情）。
> 接口权威：`analysis/har-modeling-api-catalog.md`（195 组接口的请求/响应/排除项）+ `analysis/endpoints-compact.txt`（195 条响应顶层键）。
> 现有架构：`artifacts/e9-login-v1/02-design/tech-design.md`（e9-core 同步协议层 + e9-app GPUI RootView 桥接）。
> 本方案不新增本机对外 HTTP API；"API 文档"子任务（PT-06）沉淀的是**被接入的远程 E9 接口契约**（按 architect Rule 5 / Step 5.2.1）。

## 一、背景与目标

### 1.1 背景

v1 已交付多环境登录与 `OaClient`/`EnvSession`（带会话 Cookie、401/403/TLS/错误中文提示），主界面侧边栏仅有「信息采集 后续版本」占位。
用户提供 `E:\Download\流程-建模.har`（981 请求 / 195 个非静态接口分组），要求把其中可用于**只读查询**的接口分门别类接入应用，
让用户登录后复用当前会话直接查询：系统角色、流程类型/路径/节点-Action/表单表结构、建模表单表结构/查询列表/浏览按钮/模块、以及集成中心只读数据。

### 1.2 目标

- **FR-1 主界面升级**：登录后左侧边栏 = 账号信息 + 四大分类（系统与角色 / 流程管理 / 建模引擎 / 集成中心）可展开条目导航；保留账号卡片与退出登录。
- **FR-2 静态查询目录**：e9-core 内置全部只读查询条目（155 条，见 §六），每条声明请求方法/路径、固定参数、可填参数、列表管线、条件来源、钻取动作。
- **FR-3 通用执行器**：复用 `EnvSession.engine.client`（同一会话 Cookie）；GET/POST 表单、GET 追加 `__random__`、`Referer: /wui/engine.html`；
  WeaTable 两段式（入口取 sessionkey/dataKey → `table/datas` + `table/counts`）；分页/每页条数；条件元数据解析。
- **FR-4 结果展示**：动态表格（列来自响应 `columns`，过滤隐藏列与 `randomField*`；单元格取纯值不渲染 HTML）；
  总数/分页/每页条数；加载中/空态/错误中文提示；行选中 → 选中行详情 JSON + 钻取按钮；「原始 JSON」面板查看整包响应（敏感键已掩码）。
- **FR-5 错误与会话**：401 → 清会话并回登录态（复用 `on_session_expired`）；403/超时/网络/InvalidJson/未知结构 → 中文可操作提示；查询 busy 防重入。
- **FR-6 只读与安全**：目录不含任何写接口；排除 `getAuthList`（明文密码）；原始 JSON 与单元格敏感键掩码；日志不记录 body/Cookie/表单值；Cookie 不落新文件。
- **FR-7 兼容性**：不改变登录、环境管理、会话持久化、TLS 信任流程与现有 `busy_envs`/陈旧性守卫语义。

**非目标（Out of Scope）**：
- 任何 save/delete/insert/update/启用禁用/配置修改操作；流程设计器图形化编辑/渲染（XML 以文本+JSON 展示）；
- 真实数据库 DDL 导出（「表结构」= 表单字段列表/索引信息）；登录协议改造；多语言/移动端/Web；
- 集成中心 `*RightMenu` 等纯前端菜单/按钮权限接口（见 §6.5 排除清单）。

### 1.3 名词解释

| 术语 | 含义 |
|------|------|
| 查询条目（QueryItem） | 目录中的一条只读查询声明：id/标题/分类/请求/参数/管线/条件来源/钻取 |
| 管线（Pipeline） | 响应解析策略：WeaTable / InlineTable / Rows / AppTree / Tabs / Conditions / Detail |
| WeaTable 两段式 | 入口接口返回 `sessionkey`（或 `datas`=<dataKey> 字符串），再 POST `table/datas` + `table/counts` 取 `columns+datas+count` |
| 条件元数据 | `conditioninfo` / `formField` / `condition` / `conditions` 中的 `{title, items:[{label, domkey, conditionType, options}]}` |
| 钻取（Drill） | 从结果行取值填充目标条目的参数并打开目标查询（如路径行 → 节点列表） |
| dataKey 游标 | WeaTable 第二段使用的 key；分页时复用，筛选变化/首查时重新走入口获取 |

---

## 二、现状与输入结论

### 2.1 现有代码（已核实，只读复用，不改登录语义）

| 文件 | 关键事实 |
|------|---------|
| `crates/e9-core/src/http.rs` | `OaClient::{new,with_client,base,get,post_form,get_json,post_json}`；`request` 硬编码 `Referer: {base}/wui/index.html`；401→`SessionExpired`、403→`NoPermission`、非 2xx→`HttpStatus`、JSON 失败→`InvalidJson`；日志仅 method+path+status+错误变体 |
| `crates/e9-core/src/session.rs` | `EnvSession { env_id, engine: LoginEngine { client: OaClient, .. }, account: Option<Account>, busy }`；`logout`；`on_session_expired(secrets,&mut session)` 清 account/jar/Cookie 条目 |
| `crates/e9-core/src/error.rs` | `E9Error` 中文提示；`SessionExpired/NoPermission/Timeout/Network/InvalidJson` 可直接复用；新增 3 个查询变体 |
| `crates/e9-app/src/app_state.rs` | `Mode { Login, Environments, Main }`；`RootView { config, secrets, sessions, active_env, mode, login_form, dialog, busy_envs, .. }`；`run_env_core(env_id, cx, work: FnOnce(Option<EnvSession>)->(Option<EnvSession>,T), on_done)`：busy 防重入 → 从 map 取出会话 → 后台执行 → 放回 → 陈旧性守卫（active_env 变了跳过 on_done）；`start_session_expired` 在 on_done 内部调用 `run_env_core` 是允许的（`busy_envs` 在 on_done 前已移除，已有 `start_submit` 先例） |
| `crates/e9-app/src/ui/main_view.rs` | 侧边栏 220px + 内容区账号卡片 + 退出登录；`login_form.error` 横幅在此展示 |
| `crates/e9-app/src/ui/login_view.rs` | InputState 用法：`cx.new(\|cx\| InputState::new(window, cx).placeholder(..))`，`Input::new(&entity)` 渲染；`Button::{new,primary,outline,ghost,danger,label,loading,compact,on_click}` |
| gpui-kit 1.1.0 | 可用：`Alert`、`Button`、`InputState/Input`、`div` 样式（`overflow_hidden/text_color/flex_wrap`）；`gpui_kit::component::scroll::ScrollableElement`（`.id(..).overflow_y_scrollbar()/overflow_x_scrollbar()`）；`Pagination`（不采用，自绘按钮更简单）；`Disableable` trait 提供 `.disabled(bool)` |

### 2.2 HAR 结论（抽样核对汇总）

- 请求头：`X-Requested-With: XMLHttpRequest`、`Referer: <base>/wui/engine.html`、`Origin`、POST `application/x-www-form-urlencoded; charset=UTF-8`；GET 带 `__random__=<毫秒时间戳>`。
- WeaTable 入口 key 形态（已抽样确认）：
  - `{sessionkey}`（角色/权限组/路径/节点/字段列表/公共选择项/接口注册/数据展示/待办…）；
  - `{type:1, datas:"<dataKey>"}`（`getFormFieldsByPage`、`getFieldSetInfoByPage`、`getBrowserListByPage`、`getBrowserFieldsByPage`、`datasource/getList`）；
  - `{datas:"<dataKey>"}`（`schedule/getList`）；`{data:{sessionkey}}`（LDAP 三个列表）。
- 第二段：`POST /api/ec/dev/table/datas` 表单 `dataKey,current(1起),sortParams=[]`（可加 `pageSize`）；`POST /api/ec/dev/table/counts` 表单 `dataKey` → `{count}`。
  datas 响应 `{columns, datas, pageSize, status}`；行内 `<col>span` 为 HTML，业务值在 `<col>`；列含 `randomField0..N`、`randomFieldId`（辅助列，必须隐藏）。
- ByPage 类接口（表单字段分页/列表字段分页/浏览按钮字段分页/浏览按钮列表项分页）响应 `columns` 仅 `[randomFieldId]`，真实字段在 `datas` 行内（`fieldlabelname/fieldname/fieldtype/htmltype/ordernum/...`），**需按 columns_hint 回退建列**（已抽样 #528/#594/#639）。
- 条件元数据：`conditioninfo`（流程）/`formField`（角色）/`condition`（集成）/`conditions`（角色成员 form）以及 LDAP 的 `data.condition`；项结构 `{label, domkey:[..], conditionType: INPUT|SELECT|SELECT_LINKAGE|BROWSER|..., options:[{key,showname,selected,visible}]}`（已抽样 16/113/120/198/260/864/909/921/929/953/974）。
- 关键行标识（钻取依据，已抽样）：角色行 `id`；流程路径行 `randomFieldId`=workflowId、`formId`=表单 id（`randomField0`=workflowId）；节点行 `randomFieldId`=nodeId；表单字段行 `id`=fieldId、`randomField0`=fieldname；查询列表/浏览按钮/模块行 `key|domid`；建模表单行 `id`；应用树 `appList[].childs[].id/key`；数据源行 `id`；数据展示行 `id`。

### 2.3 待真实环境确认（风险清单见 §十）

1. `Referer: /wui/engine.html` 是否必须（现有固定 `/wui/index.html`）——方案给出按查询覆盖 Referer 的增量方法，默认带 `/wui/engine.html`。
2. `menuIds=10001,10023,120` / `menuPathIds` 是否服务器相关——放在目录 `fixed` 常量，单点可改。
3. HAR 中 `pageSize` 仅部分 `datas` 请求携带——方案统一传 `pageSize`，以响应 `pageSize` 为准。

---

## 三、架构决策

| # | 决策 | 采用 | 放弃 | 理由 |
|---|------|------|------|------|
| D1 | 接口组织方式 | **静态数据目录（155 条 `QueryItem`）+ 通用执行器** | 每接口手写一个函数 | 195 组接口 90% 共享「入口→WeaTable」「columns+datas」「条件元数据」「对象详情」四种模式；数据驱动可单测目录完整性、易增删条目、UI 完全通用 |
| D2 | 目录存放 | e9-core `query/catalog*.rs` 四个分类文件 + `catalog.rs` 聚合（`OnceLock<Vec<QueryItem>>`） | 运行时读 JSON/TOML 文件 | 编译期检查字段、无文件分发负担、离线可用；`&'static [QueryItem]` 可直接跨后台线程 |
| D3 | WeaTable 分页 | 首查走入口取 `dataKey` 并随结果返回；翻页复用 `dataKey`；筛选变化/提交时重走入口 | 每次翻页都重跑入口 | 少一次请求且与 HAR 行为一致；`QueryOutcome.data_key` 由 app 保存并回传，core 无状态 |
| D4 | Referer 覆盖 | `OaClient` 新增 `get_json_with_referer/post_json_with_referer`（内部 `request_with_referer`），登录路径保持 `/wui/index.html` 不变；查询统一传常量 `QUERY_REFERER=/wui/engine.html`，非法值回退 index | 修改现有 `get/post_form` 头的默认值 | 最小增量、不破坏已验收登录行为；Referer 仅允许以 `/` 开头的相对路径，杜绝跨源值注入 |
| D5 | 条件驱动筛选 | 优先用条件元数据（`condition_item` 或入口响应内嵌）生成筛选项；静态 `ParamSpec` 只声明条件外参数与必填作用域参数；`fixed` 参数不被筛选覆盖；`default_from` 支持 `appidForAppname←appid` | 为每个接口硬编码筛选表单 | 一套条件解析覆盖 4 类；新增条目零 UI 改动 |
| D6 | 列策略 | 响应 `columns` 过滤 `display=false`/`hide=true`/`randomField*`；过滤后为空或仅辅助列 → `columns_hint`（存在键优先）→ 剩余非辅助键；行值取纯字段值，缺失时剥 `span` HTML 兜底；敏感列值掩码 | 直接渲染 `*span` HTML / 依赖列顺序 | 安全（不解释 HTML）与可读性（ByPage 接口友好列名）兼顾 |
| D7 | 敏感处理 | 统一 `mask::mask_value` 递归掩码 + 单元格按列 key 掩码；`raw`/`TableRow.raw` 在 core 解析时即掩码；排除 `getAuthList` | UI 层临时处理 | 掩码在数据边界一次完成，UI 不可能泄漏原始敏感值；测试可直测 |
| D8 | 工作台状态与并发 | `RootView.query: QueryWorkbenchState`；查询经现有 `run_env_core` 后台执行（busy 防重入 + 陈旧性守卫）；401 结果 → 调用现有 `start_session_expired`（清会话回登录）；登出/切换环境/会话失效/登录成功时 `query.reset_all()`；结果应用前校验 `active_item` | 新建独立执行线程 / 绕过 busy | 完全复用已验收桥接语义；不存在跨环境 Cookie 混用；不会出现旧响应覆盖新条目（busy 保证同环境串行） |
| D9 | 钻取模型 | 目录内声明式 `Drill { label, target, params:[(目标参数, "row:a\|b"\|"param:k"\|"const:v")] }`；app 保存 `back_stack` + `breadcrumb`；返回上级=用保存的 filters 重新执行上一级 | 复制结果快照 / 动态推断参数 | 目录自描述、可测试（`resolve_drill_params` 纯函数）；返回上级多一次请求换取零快照内存 |
| D10 | UI 组件 | gpui-kit 现有组件 + 自绘表格/分页/JSON 面板；SELECT 用紧凑选项按钮组；不新增 crate 依赖 | 引入 `DataTable`/`Select`(SearchableListDelegate) | `DataTable` 需要实现委托且状态较重；SELECT 选项个数少，按钮组更直接且与现有环境选择一致 |

---

## 四、整体架构

### 4.1 文件级目录树（★ = 新增，✎ = 修改）

```text
E:/WorkSpace/Rust/e9-info/
├── README.md                                     ✎ PT-06（查询工作台说明）
├── crates/e9-core/src/
│   ├── lib.rs                                    ✎ PT-01（pub mod query + 文档）
│   ├── error.rs                                  ✎ PT-01（+QueryFailed/MissingParam/UnexpectedResponse + query_failed）
│   ├── http.rs                                   ✎ PT-01（QUERY_REFERER + *_with_referer + normalize_referer）
│   └── query/
│       ├── mod.rs                                ★ PT-01（子模块声明 + re-export）
│       ├── types.rs                              ★ PT-01（Category/Method/ParamKind/Choice/ParamSpec/EntryKey/Pipeline/Drill/QueryItem/Column/TableRow/TableData/Condition*/QueryOutcome）
│       ├── mask.rs                               ★ PT-01（MASK/is_sensitive_key/mask_value/mask_text）
│       ├── parse.rs                              ★ PT-03（响应解析，纯函数）
│       ├── exec.rs                               ★ PT-03（build_filters/请求/WeaTable 两段式/execute/钻取参数解析）
│       ├── catalog.rs                            ★ PT-02（all_items/find/items_in/category 聚合）
│       ├── catalog_system.rs                     ★ PT-02（20 条）
│       ├── catalog_workflow.rs                   ★ PT-02（44 条）
│       ├── catalog_cube.rs                       ★ PT-02（60 条）
│       └── catalog_integration.rs                ★ PT-02（31 条）
├── crates/e9-app/src/
│   ├── main.rs                                   ✎ PT-04（mod query_state）
│   ├── app_state.rs                              ✎ PT-04（RootView.query + 查询事件处理器 + 状态重置挂钩）
│   ├── query_state.rs                            ★ PT-04（QueryWorkbenchState/ParamInput/QueryView/InputState 同步/筛选收集）
│   └── ui/
│       ├── mod.rs                                ✎ PT-05（pub mod query_view）
│       ├── main_view.rs                          ✎ PT-05（侧边栏分类导航 + 内容分发）
│       └── query_view.rs                         ★ PT-05（筛选/表格/分页/钻取/JSON 面板）
└── artifacts/e9-info-query-v1/03-code/
    ├── api-docs.md                               ★ PT-06（接入的远程 E9 接口文档）
    ├── e2e-checklist-draft.md                    ★ PT-06（真实环境人工 E2E 清单草稿）
    └── fixtures-source.md                        ★ PT-03（脱敏响应 fixture 素材 + 预期解析结果）
```

### 4.2 数据流

```mermaid
flowchart TD
    U[用户点击条目/查询/翻页/钻取] --> H[RootView::on_query_* handler]
    H --> QS[QueryWorkbenchState: 收集 filters / 标记 loading / 分配 page+data_key]
    QS --> BR[run_env_core: busy_envs + 取出 EnvSession]
    BR --> EX[e9_core::query::execute(client=&session.engine.client, item, filters, page, page_size, data_key)]
    EX --> C1{item.condition_item?}
    C1 -->|是, 首查| COND[请求条件条目 → parse_conditions]
    C1 -->|否| ST
    COND --> ST{item.pipeline}
    ST -->|WeaTable| ENTRY[入口请求 → parse_entry_key] --> TD[POST table/datas] --> TC[POST table/counts] --> PT[parse_wea_table → TableData + 掩码 raw]
    ST -->|InlineTable/Rows/AppTree/Tabs/Conditions/Detail| ONE[单请求 → parse_* → TableData]
    ENTRY -. 内嵌 conditioninfo .-> PC[parse_conditions]
    PT --> OUT[QueryOutcome{columns,rows,total,page,page_size,data_key,conditions,raw(masked)}]
    ONE --> OUT
    OUT --> DONE[run_env_core on_done → apply_query_outcome]
    DONE --> UI[Render: 表格/分页/行详情/原始 JSON; pending Conditions → render 期生成筛选输入]
    DONE -->|Err SessionExpired| EXP[start_session_expired → 清会话回登录 + query.reset_all]
    DONE -->|其他 Err| ERR[query.error 中文提示]
```

### 4.3 与现有状态机的集成

```mermaid
stateDiagram-v2
    [*] --> Main
    Main --> Main_Account: 点击「账号信息」
    Main --> Query_Loading: 点击查询条目 / 查询 / 翻页 / 钻取
    Query_Loading --> Query_Ready: Ok(QueryOutcome)
    Query_Loading --> Query_Error: Err(非401)
    Query_Error --> Query_Loading: 再次查询
    Query_Ready --> Query_Ready: 行选中 / 原始JSON / 钻取 / 返回上级 / 翻页
    Query_Loading --> Login: Err(SessionExpired) → start_session_expired
    Query_Ready --> Login: 退出登录 on_logout
    Query_Ready --> Query_Loading: 切换环境后重新选择条目
```

约束（实现必须遵守）：
1. 所有查询**只经** `run_env_core(env_id, cx, work, on_done)`；handler 进入前若 `is_busy(env_id)` → 设置 `query.error = E9Error::Busy.to_string()` 并返回（不排队）。
2. `work` 闭包内：`session` 为 `None` 或 `session.account.is_none()` → 返回 `(session, Err(E9Error::SessionExpired))`；否则 `query::execute(&session.engine.client, &req)`，会话原样返回、不修改。
3. `on_done` 内若 `Err(E9Error::SessionExpired)` → 清除 loading，调用现有 `self.start_session_expired(env_id, cx)`（其 on_done 会设 `Mode::Login`、清表单并 `reset_all` 查询状态）；其他错误写 `query.error`。
4. 陈旧性守卫由 `run_env_core` 负责（active_env 变更跳过 on_done）；`on_query_*` 额外校验 `view.query.active_item == Some(item_id)` 再写结果（双保险）。
5. 以下位置调用 `query.reset_all()`：`start_startup`、`start_submit` 成功分支、`on_env_switch`、`on_logout` 成功分支、`start_session_expired` 的 on_done、`on_delete_confirm`（活动环境被删）。
6. `RootView::render` 开头调用 `self.query.sync_pending_inputs(window, cx)`（后台返回的条件字段在 render 期创建 `InputState`，与现有 `apply_pending_input` 同思路）。

---

## 五、详细设计（函数级）

### 5.1 `query/types.rs`（PT-01）

```rust
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category { System, Workflow, Cube, Integration }
impl Category {
    pub const ALL: [Category; 4] = [Category::System, Category::Workflow, Category::Cube, Category::Integration];
    pub fn id(self) -> &'static str;      // "system" | "workflow" | "cube" | "integration"
    pub fn title(self) -> &'static str;   // "系统与角色" | "流程管理" | "建模引擎" | "集成中心"
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method { Get, Post }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind { Text, Number, Select }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice { pub key: &'static str, pub label: &'static str }

#[derive(Debug, Clone, Copy)]
pub struct ParamSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: ParamKind,
    pub required: bool,
    pub default: &'static str,
    pub default_from: Option<&'static str>, // 空值时取同条目另一参数的值（如 appidForAppname ← appid）
    pub choices: &'static [Choice],         // 静态可选项（Select 用；空 = 仅文本/由条件元数据补选项）
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKey { TopSessionkey, TopDataKeyString, TypedDatasString, NestedDataSessionkey }

#[derive(Debug, Clone, Copy)]
pub enum Pipeline {
    WeaTable(EntryKey),
    InlineTable,              // 响应含 columns + datas 数组
    Rows(&'static str),       // 响应[key] 为对象数组；key == "" 表示 datas
    AppTree,                  // appList[].childs[] 展平（raw 合并 appid）
    Tabs,                     // tabs[] / datas[{groupid,title}] / mainListTabNames[]
    Conditions,               // 响应本身是条件元数据
    Detail,                   // 对象键值视图
}

#[derive(Debug, Clone, Copy)]
pub struct Drill {
    pub label: &'static str,
    pub target: &'static str, // 目标 QueryItem id
    pub params: &'static [(&'static str, &'static str)], // (目标参数key, "row:a|b" | "param:k" | "const:v")
}

#[derive(Debug, Clone, Copy)]
pub struct QueryItem {
    pub id: &'static str,
    pub title: &'static str,
    pub category: Category,
    pub method: Method,
    pub path: &'static str,
    pub fixed: &'static [(&'static str, &'static str)], // 常量参数（不可被用户筛选覆盖）
    pub params: &'static [ParamSpec],                   // 静态参数（条件外参数 + 必填作用域参数）
    pub pipeline: Pipeline,
    pub condition_item: Option<&'static str>,           // 条件元数据来源条目 id
    pub columns_hint: &'static [(&'static str, &'static str)], // (列key, 中文标题)
    pub drills: &'static [Drill],
    pub note: &'static str,                             // 界面提示（必填参数/数据范围说明，简体中文）
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column { pub key: String, pub title: String }

#[derive(Debug, Clone)]
pub struct TableRow { pub cells: Vec<String>, pub raw: Value } // raw 已掩码

#[derive(Debug, Clone, Default)]
pub struct TableData {
    pub columns: Vec<Column>,
    pub rows: Vec<TableRow>,
    pub total: Option<u64>,
    pub page_size: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConditionKind { Input, Select, Browser, Other }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConditionOption { pub key: String, pub label: String, pub selected: bool }

#[derive(Debug, Clone)]
pub struct ConditionField {
    pub label: String,   // label 缺失时回退 domkey[0]
    pub key: String,     // domkey[0]
    pub kind: ConditionKind,
    pub options: Vec<ConditionOption>,
}

#[derive(Debug, Clone)]
pub struct ConditionGroup { pub title: Option<String>, pub fields: Vec<ConditionField> }

#[derive(Debug, Clone)]
pub struct QueryOutcome {
    pub columns: Vec<Column>,
    pub rows: Vec<TableRow>,
    pub total: Option<u64>,
    pub page: u32,
    pub page_size: u32,
    pub data_key: Option<String>,   // Some 仅 WeaTable（分页游标）
    pub conditions: Vec<ConditionGroup>,
    pub raw: Value,                 // 已掩码的完整响应 JSON
}
```

### 5.2 `error.rs` 与 `http.rs` 增量（PT-01）

`error.rs` 新增（保持 `Display` 中文可操作；`truncate_200` 已有）：

```rust
/// 查询接口返回失败状态（服务器 msg 截断 200 字符）。
#[error("查询失败：{}", truncate_200(msg))]
QueryFailed { msg: String },
/// 查询缺少必填参数。
#[error("请填写必填参数：{0}。")]
MissingParam(String),
/// 查询响应结构无法识别。
#[error("OA 返回的数据结构无法识别，可能接口已变更或会话已失效，请重新登录后重试。")]
UnexpectedResponse,
```

构造辅助：`pub fn query_failed(msg: impl Into<String>) -> Self`（内部 `truncate_200`）。`http.rs::variant_name` 已有 `_ => "Other"`，无需改；`e9-app` 所有 `match E9Error` 均有兜底分支，无需改。

`http.rs` 增量（现有 `get/post_form/get_json/post_json/request` 行为不变）：

```rust
/// 流程/建模后台查询页面 Referer。
pub const QUERY_REFERER: &str = "/wui/engine.html";
/// 登录阶段 Referer（原硬编码）。
const LOGIN_REFERER: &str = "/wui/index.html";

impl OaClient {
    pub fn get_json_with_referer(&self, path: &str, referer_path: &str) -> Result<serde_json::Value>;
    pub fn post_json_with_referer(&self, path: &str, form: &[(&str, &str)], referer_path: &str)
        -> Result<serde_json::Value>;
    // 以上 → request_with_referer(...) + 现有 parse_json(path, &resp.body)
    fn request(&self, method: Method, path: &str, form: Option<&[(&str, &str)]>) -> Result<OaResponse> {
        self.request_with_referer(method, path, form, LOGIN_REFERER)   // 原逻辑整体移入，行为逐字节等价
    }
    fn request_with_referer(&self, method: Method, path: &str, form: Option<&[(&str, &str)]>,
        referer_path: &str) -> Result<OaResponse>;
}

/// 仅接受以 '/' 开头的同源相对路径；否则回退 LOGIN_REFERER（防绝对 URL/协议相对 //evil 注入）。
fn normalize_referer(referer_path: &str) -> &str;
```

`referer` 拼接：`format!("{base_str}{}", normalize_referer(referer_path))`；其余 headers/重定向/状态码/错误分类/日志脱敏保持原样。

`lib.rs` 增量：`pub mod query;`；文档注释补 `query` 一行；`pub use query::{Category, QueryItem, QueryOutcome, TableRow, Column, ParamSpec, ParamKind, Pipeline, ExecuteRequest};`（保持 `e9_core::query::*` 亦可访问）。

### 5.3 `query/mask.rs`（PT-01）

```rust
pub const MASK: &str = "******";
/// 键名小写后：含 password/passwd/secret/token/authorization/cookie/privatekey 或以 pwd 结尾。
pub fn is_sensitive_key(key: &str) -> bool;
/// 递归掩码：对象中敏感键的非 null 值 → MASK；数组逐项；其余原样。返回新 Value。
pub fn mask_value(v: &serde_json::Value) -> serde_json::Value;
/// 单元格用：敏感键 → MASK，否则原文本。
pub fn mask_text(key: &str, text: &str) -> String;
```

日志约束：本模块不打印任何值；`exec.rs` 仅 `tracing::debug!(item = item.id, page, status = "ok"/错误变体, "查询完成")`，禁止 path query 值、表单值、body。

### 5.4 `query/parse.rs`（PT-03，纯函数、无 I/O、可单测）

```rust
use crate::error::Result;
use crate::query::types::*;
use serde_json::Value;

/// 取 WeaTable 入口 key；缺失时若 failure_message 存在 → QueryFailed，否则 UnexpectedResponse。
pub fn parse_entry_key(v: &Value, kind: EntryKey) -> Result<String>;
/// 响应失败判定：status ∈ {"0", 0, false, "false"} 且存在 msg/message/errorMsg（截断 200）→ Some。
pub fn failure_message(v: &Value) -> Option<String>;

/// columns+datas 数组（InlineTable / datas 响应共用）。
/// 列：dataIndex 非空；排除 display=="false"/hide==true/"true"；排除以 randomField 开头；title 为空回退 dataIndex。
/// 过滤后为空/仅辅助列 → infer_columns(first_row, hint)。
/// 行：按列取纯值（scalar→字符串；缺失回退去标签的 <key>span；敏感列 → MASK）；raw = mask_value(row)。
pub fn parse_table_data(v: &Value, hint: &[(&str, &str)]) -> TableData;
/// WeaTable：parse_table_data(v, hint) + counts.count（数或字符串）→ total；pageSize（字符串→u32）。
/// counts 缺失/null → 尝试 v["count"]/v["total"]。
pub fn parse_wea_table(v: &Value, counts: Option<&Value>, hint: &[(&str, &str)]) -> TableData;
/// Rows(key)：响应[key]（""=datas）为对象数组；非数组 → 回退 parse_detail(v)。
/// 列：hint（键存在于任一行）+ 其余非辅助标量键（首行顺序）；辅助键=ends_with("span")/starts_with("randomField")/cnt\d+/result\d+ 前缀。
pub fn parse_rows(v: &Value, key: &str, hint: &[(&str, &str)]) -> TableData;
/// AppTree：遍历 appList[]；有 childs → 每个 child 一行（列：应用ID=appid、应用名称、子项ID、子项名称、表名 subname）；
/// raw = child 对象合并 {"appid": child.id/key}；无 childs → 自身一行（row:appid=id、row:key=key）。
pub fn parse_app_tree(v: &Value) -> TableData;
/// Tabs：依次找 tabs / datas / mainListTabNames 数组；列 = ["title"→"名称"] + 首个对象其余标量键（跳过 title 与辅助键）。
pub fn parse_tabs(v: &Value) -> TableData;
/// Detail：顶层 (key, value)：标量→行(key,值)；对象→展开一层(key.subkey, 值/紧凑JSON)；数组→单行紧凑 JSON。
/// 列固定 [("field","字段"),("value","值")]；值截断 200 字符（raw 保留完整掩码 JSON）。
pub fn parse_detail(v: &Value) -> TableData;
/// 条件元数据：依次在顶层/`data` 下找 conditioninfo | formField | condition | conditions 数组。
/// 元素含 items → 分组(title, fields)；元素含 domkey → 单字段组(title=None)。
/// 字段：label→domkey[0]→"未命名"；domkey 数组/字符串取首项；hide==true 或 belong=="MOBILE" 跳过；
/// kind: INPUT→Input；含 "SELECT"→Select；含 "BROWSER"→Browser；其余→Other；
/// options: [{key, showname→label, selected}]（visible==false 跳过）。
pub fn parse_conditions(v: &Value) -> Vec<ConditionGroup>;
/// 条件字段表：列 [分组/标签/字段键/类型/可选值]；可选值 = "key=showname; ..." 截断 120 字符。
pub fn conditions_to_table(groups: &[ConditionGroup]) -> TableData;
/// 管线分派：按 item.pipeline 调上面函数（WeaTable 由 exec 传入 counts）。
pub fn to_table(v: &Value, item: &QueryItem, counts: Option<&Value>) -> TableData;
/// 去 HTML 标签（<...> → ""，实体 &amp;/&lt;/&gt;/&quot;/&#39;/&nbsp; 还原；不发网络、不解释标签）。
pub fn strip_html(s: &str) -> String;
```

不变量：所有返回的 `TableRow.raw`、`QueryOutcome.raw` 与单元格均经掩码；不 panic（越界/类型不符走默认值）；未知结构返回空 `TableData`（`exec` 在 `columns.is_empty() && rows.is_empty()` 且无 failed 状态时按需回退 `Detail`）。

`to_table` 兜底：`Rows` 取不到数组 → `parse_detail`；`InlineTable` 无 columns/datas → `parse_detail`；`Tabs` 无数组 → `parse_detail`；`Conditions` 无元数据 → `parse_detail`。

### 5.5 `query/catalog.rs` 与四个分类文件（PT-02）

```rust
// catalog.rs
use std::sync::OnceLock;
use crate::query::types::{Category, QueryItem};

pub fn all_items() -> &'static [QueryItem];            // OnceLock<Vec<QueryItem>>：顺序 System→Workflow→Cube→Integration
pub fn find(id: &str) -> Option<&'static QueryItem>;   // all_items().iter().find(|i| i.id == id)
pub fn items_in(category: Category) -> Vec<&'static QueryItem>;
pub fn count() -> usize;
```

分类文件各自 `pub static ITEMS: &[QueryItem] = &[ ... ];`（`catalog.rs` 用 `extend_from_slice` 聚合）。

**条目编写规则（必须遵守，TASK-04 会以测试守护）**：
1. `id` 全局唯一、`"<域>.<对象>[.子项]"` 全小写点分；`category` 与所在文件一致。
2. `path` 以 `/api/` 开头且无 query；参数一律走 `fixed`/`params`/筛选，不写进 path。
3. `fixed` 只放常量（`menuIds`、`operation`、`is_multilang_set`、`isFromPath`、`searchType` 等），**不得**放用户可筛选的键。
4. `params`：必填作用域参数 `required: true`（如 `workflowId`/`formid`/`modeid`/`customid`/`browserid`/`appid`/`formId`/`id` 等）；
   有固定默认值的默认值取自 HAR；`appidForAppname` 使用 `default_from: Some("appid")`（`appid` 必须排在它前面）。
5. 有独立条件端点的列表条目设置 `condition_item: Some("<cond item id>")`，条件条目本身 `pipeline: Pipeline::Conditions`，
   且必须存在于同一目录中。条件元数据已覆盖的筛选键不再写成 `params`。
6. `WeaTable` 的 `EntryKey` 按 §2.2 选型；`WeaTable` 条目的第二段请求参数由 `exec` 固定生成，目录不声明。
7. `drills[].target` 必须存在于目录且其 `params` 覆盖钻取传入的键（键名大小写与目标 params 完全一致，如 `workflowid` vs `workflowId` 以各接口 HAR 参数为准）；
   同一 `target` 在一个条目内不重复。
8. 所有 `title`/`note`/`label` 为简体中文；`note` 写明必填参数来源（如「请先输入工作流 ID（可自流程路径列表钻取）」）。
9. 禁止出现写接口路径或 `getAuthList`；禁止出现 `/api/ec/dev/table/*`（由执行器统一调用）。
10. 静态目录只描述只读查询；新增条目不得改变既有 id（钻取与文档以其为引用）。

> 全部 155 条条目的 id / 标题 / 方法路径 / 管线 / 参数 / 条件来源 / 钻取目标见 **§六**（PT-02 的权威输入；HAR 细节以 `analysis/har-modeling-api-catalog.md` 为准）。

### 5.6 `query/exec.rs`（PT-03）

```rust
use crate::error::Result;
use crate::http::{OaClient, QUERY_REFERER};
use crate::query::types::*;
use serde_json::Value;

pub const DEFAULT_PAGE_SIZE: u32 = 20;
pub const TABLE_DATAS_PATH: &str = "/api/ec/dev/table/datas";
pub const TABLE_COUNTS_PATH: &str = "/api/ec/dev/table/counts";

pub struct ExecuteRequest<'a> {
    pub item: &'a QueryItem,
    pub filters: &'a [(String, String)], // 工作台用户输入（静态 param 输入 + 条件字段输入，含空串）
    pub page: u32,                       // 1 起
    pub page_size: Option<u32>,
    pub data_key: Option<&'a str>,       // Some → 跳过入口，直接第二段（仅 WeaTable 翻页）
}

/// 合并请求参数：fixed 优先且不可被覆盖 → params（用户值 > default；空值且 default_from 时取父参数已解析值；必填为空→MissingParam(label)）
/// → 其余用户筛选（跳过已存在键）。保持插入顺序（Vec）。
pub fn build_filters(item: &QueryItem, filters: &[(String, String)]) -> Result<Vec<(String, String)>>;

/// GET：path + "?" + url 编码参数 + "&__random__=" + millis（无参数为 "?__random__=..."）；POST：原 path（参数走表单）。
pub fn query_path_with_random(path: &str, method: Method, millis: u128) -> String;

/// 执行条件条目：请求 item（其 params 缺必填 → Ok(vec![])），failure_message → QueryFailed，parse_conditions。
pub fn execute_conditions(client: &OaClient, item: &QueryItem, filters: &[(String, String)])
    -> Result<Vec<ConditionGroup>>;

/// 解析钻取参数：对 drill.params 逐项：
///   "row:a|b"   → row 对象顶层键 a、b 依次取值（字符串/数字/布尔→字符串），首个非空命中；
///   "param:k"   → 在 filters 中找 k 的值（未找到则空，不添加）；
///   "const:v"   → 字面量 v；
/// 仅输出命中的 (目标参数, 值)。任一候选缺失不影响其他项；目标必填缺失由 execute 的 MissingParam 报错。
pub fn resolve_drill_params(drill: &Drill, row: &Value, filters: &[(String, String)])
    -> Vec<(String, String)>;

/// 主执行入口（伪代码见下）。永不 panic；不记录 body/表单值/Cookie。
pub fn execute(client: &OaClient, req: &ExecuteRequest<'_>) -> Result<QueryOutcome>;
```

`execute` 伪代码：

```text
page = max(req.page, 1)
pre_conditions = []
if page == 1 && req.data_key.is_none():
    if let Some(cid) = item.condition_item:
        match execute_conditions(client, catalog::find(cid)?, req.filters):
            Ok(g) => pre_conditions = g
            Err(e) if e is MissingParam => pre_conditions = []       // 作用域参数未填：条件不可得，非致命
            Err(e) if e is SessionExpired/NoPermission/Tls*/SsoRedirect/Timeout/Network/HttpStatus => return Err(e)
            Err(_) => pre_conditions = []
params = build_filters(item, req.filters)?
match item.pipeline:
  WeaTable(kind):
    data_key = match req.data_key { Some(k) => k.to_owned(), None => {
        entry = request_json(client, item, &params)?          // GET/POST + QUERY_REFERER + __random__(GET)
        if let Some(msg) = failure_message(&entry) { return Err(E9Error::query_failed(msg)) }
        let k = parse_entry_key(&entry, kind)?
        // 条目内嵌条件元数据（如 getSelectList）：
        resp_cond = parse_conditions(&entry)
        k
    }}
    let ps = req.page_size.unwrap_or(DEFAULT_PAGE_SIZE)
    datas_form = [("dataKey", data_key), ("current", page.to_string()), ("sortParams", "[]"), ("pageSize", ps.to_string())]
    datas = post_json_with_referer(TABLE_DATAS_PATH, &datas_form, QUERY_REFERER)?
    if let Some(msg) = failure_message(&datas) { return Err(E9Error::query_failed(msg)) }
    counts = match post_json_with_referer(TABLE_COUNTS_PATH, &[("dataKey", data_key)], QUERY_REFERER) {
        Ok(c) => Some(c), Err(SessionExpired) => return Err(SessionExpired), Err(_) => None }
    table = parse_wea_table(&datas, counts.as_ref(), item.columns_hint)
    conditions = first_non_empty(resp_cond, pre_conditions)
    page_size = table.page_size.unwrap_or(ps)
    Ok(QueryOutcome { columns: table.columns, rows: table.rows, total: table.total,
                      page, page_size, data_key: Some(data_key), conditions,
                      raw: mask_value(&datas) })
  other:
    v = request_json(client, item, &params)?
    if let Some(msg) = failure_message(&v) { return Err(E9Error::query_failed(msg)) }
    table = parse::to_table(&v, item, None)
    if table.columns.is_empty() && table.rows.is_empty() { table = parse::parse_detail(&v) }
    resp_cond = parse_conditions(&v)
    conditions = if !resp_cond.is_empty() { resp_cond } else { pre_conditions }
    let total = table.total.or(Some(table.rows.len() as u64))
    let page_size = (table.rows.len().max(1)) as u32
    Ok(QueryOutcome { columns: table.columns, rows: table.rows, total,
                      page: 1, page_size, data_key: None, conditions,
                      raw: mask_value(&v) })
```

`request_json(client, item, params)`：`Method::Get` → `path = query_path_with_random(item.path, Get, now_millis()); client.get_json_with_referer(&path, QUERY_REFERER)`；
`Method::Post` → `client.post_json_with_referer(item.path, &params_as_str_pairs, QUERY_REFERER)`。
`now_millis()` 使用 `SystemTime::now().duration_since(UNIX_EPOCH).as_millis()`（失败取 0）。

### 5.7 `crates/e9-app/src/query_state.rs`（PT-04）

```rust
use e9_core::query::{Category, Column, ConditionField, ConditionOption, ParamKind, ParamSpec, TableRow};
use gpui_kit::component::input::InputState;
use gpui_kit::{App, Context, Entity, SharedString, Window};
use crate::app_state::RootView;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryView { Account, Query }

pub struct ParamInput {
    pub key: String,
    pub label: String,
    pub kind: ParamKind,
    pub required: bool,
    pub value: String,                 // Select 当前值；Text/Number/Browser 以 input 为准
    pub default: String,               // 重置用
    pub options: Vec<ConditionOption>, // Select 选项
    pub input: Option<Entity<InputState>>, // Text/Number/Browser 的输入框
}

pub struct QueryBackEntry { pub item_id: String, pub title: String, pub filters: Vec<(String, String)> }

pub struct QueryWorkbenchState {
    pub active_view: QueryView,           // 默认 Account
    pub expanded: Vec<Category>,          // 侧边栏已展开分类（默认空或全展开由 UI 决定）
    pub active_item: Option<String>,
    pub breadcrumb: Vec<String>,          // ["流程管理","流程路径列表","节点列表"]
    pub back_stack: Vec<QueryBackEntry>,
    pub params: Vec<ParamInput>,          // 筛选表单
    pub pending_conditions: Vec<ConditionField>, // 后台返回待 render 期合并
    pub loading: bool,
    pub status_text: Option<SharedString>, // "正在查询…" / "正在加载查询条件…"
    pub error: Option<SharedString>,
    pub columns: Vec<Column>,
    pub rows: Vec<TableRow>,
    pub total: Option<u64>,
    pub page: u32,                        // 当前页（1 起）
    pub page_size: u32,                   // 当前每页条数（默认 20；结果返回后取 response pageSize）
    pub data_key: Option<String>,         // WeaTable 游标
    pub raw_json: Option<serde_json::Value>,
    pub selected_row: Option<usize>,
    pub show_json: bool,
    pub json_is_row: bool,                // true=选中行 raw；false=整包 raw_json
    pub last_filters: Vec<(String, String)>, // 最近一次执行的用户筛选（翻页/钻取/返回复用）
}

impl QueryWorkbenchState {
    pub fn new() -> Self;
    pub fn reset_all(&mut self);          // 全部字段回默认，active_view=Account, active_item=None, breadcrumb/back_stack 清空
    pub fn reset_result(&mut self);       // 结果区清空：columns/rows/total/page=1/raw_json/selected_row/show_json/error/data_key/loading
    pub fn toggle_category(&mut self, cat: Category);
    /// 新建静态筛选输入：specs（item.params）+ 预填 filters（钻取/返回）；Select 初始值=预填值或选中项/默认项 key；
    /// Text/Number/Browser 创建 InputState：cx.new(|cx| InputState::new(window, cx).placeholder(label).default_value(value))
    pub fn set_param_inputs(&mut self, specs: &[ParamSpec], filters: &[(String, String)],
        window: &mut Window, cx: &mut Context<RootView>);
    pub fn apply_conditions(&mut self, fields: Vec<ConditionField>); // pending_conditions = fields
    /// render 期调用：合并 pending_conditions → params：
    /// 同 key 已存在 → 更新 label/kind/options（Select↔Text 切换时丢弃/创建 input；保留 value 或默认值）；
    /// 不存在 → 追加（Select: value=选中项 key 或 ""；其他: 创建空 InputState）；处理完清空 pending。
    pub fn sync_pending_inputs(&mut self, window: &mut Window, cx: &mut Context<RootView>);
    /// 顺序收集 (key, value)：input Some → input.read(cx).value().trim().to_string()；否则 value.clone()。
    pub fn collect_filters(&self, cx: &App) -> Vec<(String, String)>;
    pub fn selected_row_value(&self) -> Option<&serde_json::Value>;
    pub fn total_pages(&self) -> u32;     // total 已知: ceil(total/page_size).max(1)；否则 page.max(1)
    pub fn has_next_page(&self) -> bool;  // total 已知: page*page_size < total；否则 rows.len() as u32 >= page_size
}
```

### 5.8 `crates/e9-app/src/app_state.rs` 增量（PT-04）

`RootView` 新字段：`pub query: QueryWorkbenchState`（`new()` 中初始化，默认 `QueryView::Account`）。`main.rs` 增加 `mod query_state;`。

新增/修改方法（全部 `&mut self, ..., cx: &mut Context<Self>`）：

```rust
pub fn on_query_open_account(&mut self, cx: &mut Context<Self>);            // active_view=Account; notify
pub fn on_query_select_category(&mut self, cat: Category, cx: &mut Context<Self>); // toggle expanded
pub fn on_query_item_select(&mut self, item_id: String, window: &mut Window, cx: &mut Context<Self>);
pub fn on_query_select_value(&mut self, param_index: usize, value: String, cx: &mut Context<Self>);
pub fn on_query_submit(&mut self, cx: &mut Context<Self>);
pub fn on_query_reset(&mut self, window: &mut Window, cx: &mut Context<Self>);
pub fn on_query_page(&mut self, page: u32, cx: &mut Context<Self>);
pub fn on_query_page_size(&mut self, size: u32, cx: &mut Context<Self>);
pub fn on_query_select_row(&mut self, row_index: usize, cx: &mut Context<Self>);
pub fn on_query_toggle_raw_json(&mut self, cx: &mut Context<Self>);
pub fn on_query_close_json(&mut self, cx: &mut Context<Self>);
pub fn on_query_drill(&mut self, target_id: String, window: &mut Window, cx: &mut Context<Self>);
pub fn on_query_back(&mut self, window: &mut Window, cx: &mut Context<Self>);
```

内部方法：

```rust
/// 统一执行：设置 loading/status_text/error=None、last_filters=filters.clone()（仅当 reset_last=true）；
/// 解析 active_env（None → error）；busy → error=Busy 文案；session 无账号 → 走 SessionExpired 分支；
/// run_env_core 闭包内调用 e9_core::query::execute(client, &ExecuteRequest{ item, filters, page, page_size, data_key })。
/// on_done → apply_query_outcome(item_id, page, result, cx)。
fn run_query(&mut self, item_id: &'static str, filters: Vec<(String, String)>, page: u32,
    page_size: u32, data_key: Option<String>, reset_last: bool, cx: &mut Context<Self>);

/// Ok(outcome)：若 active_item != Some(item_id) 丢弃；否则写入 columns/rows/total/page/page_size/data_key/
/// raw_json/selected_row=None/show_json=false/loading=false/error=None；
/// 非空 conditions → query.apply_conditions(conditions)。
/// Err(SessionExpired)：loading=false → self.start_session_expired(env_id, cx)。
/// Err(other)：loading=false；query.error = Some(e.to_string())。
fn apply_query_outcome(&mut self, item_id: &'static str, page: u32, result: e9_core::Result<QueryOutcome>,
    cx: &mut Context<Self>);

/// 打开条目（公共路径）：catalog::find(item_id) → busy 检查 → reset_result → set_param_inputs(specs, filters, window, cx)
/// → active_item/breadcrumb 设置 → run_query(..., page=1, page_size=20, data_key=None, reset_last=true)。
fn open_query_item(&mut self, item: &'static QueryItem, filters: Vec<(String, String)>,
    push_back: Option<QueryBackEntry>, window: &mut Window, cx: &mut Context<Self>);
```

各处理器语义：
- `on_query_item_select`：`open_query_item(item, vec![], None, window, cx)`，`breadcrumb = [分类标题, 条目标题]`，`back_stack.clear()`。
- `on_query_submit`：`filters = query.collect_filters(cx)`；`run_query(active_item, filters, 1, query.page_size, None, true, cx)`；必填校验由 core 返回 `MissingParam` 展示。
- `on_query_reset`：对每个 `ParamInput`：`input Some` → `input.update(cx, |s, cx| s.set_value(default, window, cx))`；Select → `value = default 选项 key（存在）或 ""`；随后调用 `on_query_submit(cx)`。
- `on_query_page(page)`：仅 `query.data_key.is_some()` 时执行：`run_query(active_item, last_filters.clone(), page.max(1), query.page_size, query.data_key.clone(), false, cx)`。
- `on_query_page_size(size)`：`query.page_size = size`（10/20/50/100 夹取）→ 重新查询 page=1、data_key=None、`reset_last=false`。
- `on_query_select_row(i)`：越界忽略；`selected_row=Some(i); show_json=true; json_is_row=true; notify`。
- `on_query_toggle_raw_json`：`show_json = !(show_json && !json_is_row)`; 若切换为显示整包 → `json_is_row=false`；再点关闭 → `show_json=false`。
- `on_query_drill(target_id)`：取 active item + selected_row；在该条目的 `drills` 中查找 `target == target_id`（找不到忽略）→
  `filters = e9_core::query::resolve_drill_params(drill, &row.raw, &query.last_filters)` → 查找 target item →
  推送 `QueryBackEntry{ current id/title, filters: query.last_filters.clone() }` → `open_query_item(target, filters, ..)`，`breadcrumb.push(target.title)`。
- `on_query_back`：弹出 `back_stack.pop()` → 查找条目 → `open_query_item(item, entry.filters, ..)`，`breadcrumb.pop()`。
- 重置挂钩：`start_startup` 开头、`on_env_switch` 开头、`on_logout` Ok 分支、`start_submit` Ok 分支、`start_session_expired` on_done、`on_delete_confirm` 活动环境分支各加 `self.query.reset_all()`（或 `view.query.reset_all()`）。
- `Render::render` 开头：`self.apply_pending_input(window, cx); self.query.sync_pending_inputs(window, cx);`

### 5.9 `ui/main_view.rs` 与 `ui/query_view.rs`（PT-05）

**main_view.rs**（`pub fn render(root: &mut RootView, cx: &mut Context<RootView>) -> Div`）：
- 外层 `div().size_full().flex().flex_row()`：左 `sidebar`（`w(px(220.))`，`h_full`，`border_r_1`，`flex_col`）+ 右内容 `div().flex().flex_col().flex_1().min_w(px(0.)).h_full()`。
- 侧边栏：
  - 标题 `"E9 信息查询"`（`text_lg`）+ 环境名/账号一行（`text_xs muted`）；
  - 导航区：`div().flex().flex_col().gap(px(4.)).flex_1().min_h(px(0.)).id("main-sidebar-scroll").overflow_y_scrollbar()`
    - 「账号信息」可点击行：选中态（`active_view == Account`）`bg(muted)`；`on_click → root.on_query_open_account(cx)`；
    - 每个 `Category::ALL`：分类头行（可点击，`on_click → root.on_query_select_category(cat, cx)`，显示 `title()` 与 `"▾"/"▸"`）；
      若 `root.query.expanded.contains(&cat)` → 遍历 `e9_core::query::items_in(cat)`：条目行（`text_sm`，当前 `active_item == Some(id)` 高亮；
      `on_click → root.on_query_item_select(id.clone(), window, cx)`，闭包 `move` 捕获 `String`）；
  - 底部：退出登录按钮（复用现有 `Button::new("logout").danger().label("退出登录").loading(root.active_busy()).on_click(|root,_,_,cx| root.on_logout(cx))`）+ 提示文字。
- 内容区：顶部保留 `keyring_banner`（`Alert::warning`）与 `root.login_form.error`（`Alert::error`）横幅；
  然后按 `root.query.active_view`：
  - `QueryView::Account` → 现有账号卡片（用户名/部门/环境/服务器地址/会话状态「已登录」）与「退出登录」按钮（沿用 main_view 现有逻辑）；
  - `QueryView::Query` → `ui::query_view::render(root, cx)`；
  - 若账号/环境缺失（理论不可达）保留「会话不可用，请返回登录」兜底。

**query_view.rs**（新增，`pub fn render(root: &mut RootView, cx: &mut Context<RootView>) -> Div`；内部子函数 `render_header/ render_filters/ render_body/ render_table/ render_pagination/ render_json_panel/ cell_text/ cell_width`）：
- 头部：面包屑 `query.breadcrumb.join(" › ")`（`text_lg`）+ 当 `!back_stack.is_empty()` 时「返回上级」按钮（`on_query_back(window, cx)`）+ 当前条目 `note`（`text_xs muted`）。
- 筛选区（`!query.params.is_empty()`）：`flex_row flex_wrap gap(px(10.)) items_end`；每项 `param_index` / `p`：
  - label：`text_xs`，必填时 `label + " *"`；
  - `p.kind == ParamKind::Select`：选项按钮组（`flex_row flex_wrap gap(px(4.))`），每个 option `Button::new(format!("qp-{param_index}-{opt_idx}")).compact().label(opt.label.clone())`，`p.value == opt.key` → `.primary()` else `.outline()`，`on_click → root.on_query_select_value(param_index, opt.key.clone(), cx)`；无选项 → 文本输入兜底（`p.input`）；
  - 其他：`div().w(px(180.)).child(Input::new(input))`（`input` 取自 `p.input`，`None` 时跳过并显示只读文本）；
  - 操作按钮：「查询」`Button::new("query-submit").primary().label("查询").loading(root.query.loading || root.active_busy()).on_click(|root,_,_,cx| root.on_query_submit(cx))`；
    「重置」`Button::new("query-reset").outline().label("重置").on_click(|root,_,window,cx| root.on_query_reset(window, cx))`；
  - 无参数条目：仅显示「查询」按钮（首次进入已自动查询）。
- 状态区：`query.error` → `Alert::error("query-error", err).banner()`；`query.loading` → `"正在查询…"`（`text_sm muted`）+ 可选 spinner；`query.status_text` 同理。
- 主体：`div().flex().flex_row().flex_1().min_h(px(0.)).gap(px(12.))`：
  - 左侧结果区 `div().flex().flex_col().flex_1().min_w(px(0.))`：
    - 表格（`!columns.is_empty()`）：
      - 容器 `div().id("query-table-scroll").overflow_x_scrollbar()`（横向滚动，`flex_col` 内容按列定宽）；
      - 列宽 `cell_width(n) = 240px (n<=4) / 180px (n<=8) / 140px (n>8)`；单元格 `w(px(w)).flex_none().px(px(8.)).py(px(6.)).text_sm()`，`cell_text(s)` 按字符截断 80 + "…"（避免巨串布局）；
      - 表头行：`bg(muted).text_color(muted_foreground)`，列为 `col.title`；
      - 数据行：`row_idx`，`hover(|s| s.bg(cx.theme().muted))`，选中行 `bg(cx.theme().muted)`，`on_click → root.on_query_select_row(row_idx, cx)`；渲染 `row.cells`（与 columns 等长；缺省空串）；
      - 行区纵向滚动：`div().id("query-table-body").overflow_y_scrollbar()` 包数据行（表头固定在上方）；
    - 空态：非 loading 且无 error 且 `rows.is_empty()` → `"未查询到数据。"`（`text_sm muted`，居中留白）；`columns.is_empty() && rows.is_empty()` 同理。
    - 分页条（`!columns.is_empty()`）：`共 {total 或 rows.len()} 条 · 第 {page} / {total_pages} 页`；
      「上一页」`Button::new("query-prev").outline().compact().disabled(page<=1 || !can_page).label("上一页")`；
      「下一页」`Button::new("query-next").outline().compact().disabled(!has_next_page() || !can_page).label("下一页")`；
      每页按钮 10/20/50/100（`Button::new(format!("query-ps-{n}")).compact()`，当前值 `.primary()` else `.outline()`，`on_click → on_query_page_size(n, cx)`）；
      「原始 JSON」`Button::new("query-raw-json").outline().compact().label("原始 JSON").on_click(|root,_,_,cx| root.on_query_toggle_raw_json(cx))`。
  - 右侧 JSON 面板（`query.show_json` 时显示，`w(px(380.))`，`h_full`，`border_l_1`，`flex_col`）：
    - 标题：`json_is_row` → `"选中行详情"` else `"原始 JSON"`；「关闭」按钮 → `on_query_close_json`；
    - 钻取区（`json_is_row && selected_row.is_some()`）：当前条目的 `item.drills` 依次渲染 `Button::new(format!("drill-{}", d.target)).outline().compact().label(d.label)`，
      `on_click → root.on_query_drill(d.target.to_string(), window, cx)`；无 drills 显示「该条目无可钻取项」；
    - 内容：取 `json_is_row` → `selected_row_value()`，否则 `raw_json`；`serde_json::to_string_pretty(v)` 按行渲染（每行 `div().text_xs()`；
      最多渲染 2000 行，超出追加 `"… 已截断显示（共 N 行），完整内容可继续通过查询缩小范围"`）；容器 `div().id("query-json-scroll").flex_1().min_h(px(0.)).overflow_y_scrollbar()`；空 JSON → `"无 JSON 数据"`。

**GPUI 约束注意**：`ScrollableElement` 需 `use gpui_kit::component::scroll::ScrollableElement as _;`；`Button` 的 `.disabled(..)` 需 `use gpui_kit::component::Disableable as _;`；监听闭包仅使用 `'static` 捕获（`String`/`usize`/`&'static str`）；`cx.listener(|root, _, window, cx| ...)` 才能拿到 `window`。表格行数 ≤ 每页 100，无需虚拟化。

**不新增 crate 依赖**（Cargo.toml 不改）。

### 5.10 文档产物（PT-06）

- `03-code/api-docs.md`：标题「泛微 E9 流程-建模只读查询接口文档（e9-info v2 接入清单）」。必含：
  1. 通用约定：base URL 来自环境；会话 Cookie（登录后自动携带）；请求头（`X-Requested-With`、`Referer: /wui/engine.html`、`Origin`、POST 表单 Content-Type）；
  2. GET `__random__` 规则；WeaTable 两段式（入口 key 形态、`table/datas`/`table/counts` 表单与响应字段、分页语义）；
  3. 条件元数据结构与字段映射（`conditioninfo/formField/condition/conditions`、domkey、SELECT/BROWSER/INPUT）；
  4. 分类接口清单：**每个目录条目**列出：ID、名称、方法+路由、固定参数、可填参数（必填*/默认/选项）、管线、条件来源条目、请求示例、响应要点、钻取关系；
  5. 鉴权与权限：会话 Cookie；401/403 语义；
  6. 错误码/错误映射表（`SessionExpired`/`NoPermission`/`HttpStatus(n)`/`Timeout`/`Network`/`InvalidJson`/`QueryFailed{msg}`/`MissingParam(label)`/`UnexpectedResponse`/`TlsUntrusted`/`FingerprintChanged`/`SsoRedirect`/`TooManyRedirects`）与中文提示；
  7. 只读保证与排除清单（§6.5）、敏感键掩码规则与掩码键名表；
  8. 与目录一致性：条目 id 清单须与 `catalog*.rs` 一一对应（155 条）。
- `03-code/e2e-checklist-draft.md`：按需求 §6 验收 1–7 展开为可执行步骤+预期结果；标注「人工门禁（真实 E9 环境、凭证运行时输入）」与「单测可覆盖」；含只读检查（代码检索无写接口路径）、日志无 body/Cookie 检查、敏感字段掩码检查、401 回登录检查、钻取链路检查。
- `README.md`：新增「查询工作台（v2）」章节：四类查询、只读边界、运行方式、已知限制（Referer/menuIds 服务器相关性）、测试命令。

---

## 六、接口覆盖清单（155 条，PT-02 权威输入）

格式：`参数` 中带 `*` 为必填；`k=v` 为默认值；`←` 为 `default_from`；`固定:` 为 `fixed`；`条件:` 为 `condition_item`。

### 6.1 系统与角色（20 条，`catalog_system.rs`）

| id | 标题 | 方法 路径 | 管线 | 参数 / 条件 | 钻取（→目标: 参数映射） |
|----|------|-----------|------|-------------|--------------------------|
| sys.role.list | 角色列表 | POST /api/hrm/role/getRoleSetList | WeaTable(TopSessionkey) | 条件: sys.role.cond | 功能权限→sys.role.func.list [roleId=row:id,targetName=const:]; 机构权限→sys.role.org.list [roleId=row:id]; 成员→sys.role.member.list [roleId=row:id]; 角色详情→sys.role.form [id=row:id] |
| sys.role.cond | 角色查询条件 | GET /api/hrm/role/getRoleSetCondition | Conditions | — | — |
| sys.role.form | 角色详情表单 | GET /api/hrm/role/getRoleSetForm | Conditions | id（可选） | — |
| sys.role.tabs | 角色页签 | GET /api/hrm/role/getRoleSetTabInfo | Tabs | — | — |
| sys.role.func.list | 角色功能权限列表 | POST /api/hrm/rolefucrightset/getRolesFucRightSetList | WeaTable(TopSessionkey) | roleId*, targetName=""；条件: sys.role.func.cond | — |
| sys.role.func.cond | 角色功能权限条件 | GET /api/hrm/rolefucrightset/getRolesFucRightSetCondition | Conditions | — | — |
| sys.role.func.form | 角色功能权限表单 | GET /api/hrm/rolefucrightset/getRolesFucRightSetForm | Conditions | roleId, targetName | — |
| sys.role.org.list | 角色机构权限列表 | POST /api/hrm/rolesstrrightset/getRolesStrRightSetList | WeaTable(TopSessionkey) | roleId*, targetName=""；条件: sys.role.org.cond | — |
| sys.role.org.cond | 角色机构权限条件 | GET /api/hrm/rolesstrrightset/getRolesStrRightSetCondition | Conditions | — | — |
| sys.role.org.form | 角色机构权限表单 | GET /api/hrm/rolesstrrightset/getRolesStrRightSetForm | Conditions | roleId, targetName | — |
| sys.role.member.list | 角色成员列表 | POST /api/hrm/rolesmembers/getRolesMembersList | WeaTable(TopSessionkey) | roleId*, targetName=""；条件: sys.role.member.cond | — |
| sys.role.member.cond | 角色成员条件 | GET /api/hrm/rolesmembers/getRolesMembersCondition | Conditions | — | — |
| sys.role.member.form | 角色成员表单 | GET /api/hrm/rolesmembers/getRolesMembersForm | Conditions | roleId, targetName | — |
| sys.rightgroup.list | 权限组列表 | POST /api/hrm/systemrightgroup/getSystemRightGroupList | WeaTable(TopSessionkey) | 条件: sys.rightgroup.cond | — |
| sys.rightgroup.cond | 权限组查询条件 | GET /api/hrm/systemrightgroup/getSystemRightGroupCondition | Conditions | — | — |
| sys.rightgroup.tabs | 权限组页签 | GET /api/hrm/systemrightgroup/getSystemRightGroupTabInfo | Tabs | — | — |
| sys.org.tree | 组织树查询 | GET /api/hrm/base/getHrmSearchTree | Rows("datas") | rightStr="WorkflowManage:All", keyword="" | — |
| sys.role.check | 角色权限检查 | POST /api/hrm/role/getHasRight | Detail | subCompanyId="" | — |
| sys.rightgroup.check | 权限组权限检查 | POST /api/hrm/systemrightgroup/getHasRight | Detail | subCompanyId="" | — |
| sys.wf.index | 流程首页统计 | GET /api/workflow/index/getIndexInfo | Detail | — | — |

### 6.2 流程管理（44 条，`catalog_workflow.rs`）

| id | 标题 | 方法 路径 | 管线 | 参数 / 条件 | 钻取（→目标: 参数映射） |
|----|------|-----------|------|-------------|--------------------------|
| wf.wftype.cond | 流程类型查询条件 | POST /api/workflow/workflowType/getConditionInfo | Conditions | 固定: method=search, is_multilang_set=1 | — |
| wf.wftype.list | 流程类型列表 | POST /api/workflow/workflowType/getSessionKey | WeaTable(TopSessionkey) | typename, typedesc；条件: wf.wftype.cond | — |
| wf.path.cond | 流程路径查询条件 | GET /api/workflow/workflowPathSetting/list/getWfListConditionInfo | Conditions | 固定: method=search, menuIds=10001,10023,120, menuPathIds=10001,10023,120 | — |
| wf.path.list | 流程路径列表 | GET /api/workflow/workflowPathSetting/list/getWfListSessionkey | WeaTable(TopSessionkey) | 固定: menuIds, menuPathIds；workflowStatus="0", subCompanyId=""；条件: wf.path.cond | 见下方钻取列表 |
| wf.path.tree | 流程路径树 | GET /api/workflow/workflowTree/loadWorkflowTree | Rows("treedata") | 固定: menuIds, menuPathIds；subCompanyId="" | — |
| wf.path.tree.async | 路径树按类型加载 | GET /api/workflow/workflowTree/loadWorkflowTreeAsync | Rows("treedata") | 固定: menuIds, menuPathIds；subCompanyId="", wfTypeId*, wfRight="0" | — |
| wf.path.tabs | 路径页签与基础信息 | GET /api/workflow/workflowPathSetting/list/getWfTabName | Detail | workflowId* | — |
| wf.path.init | 路径基础设置初始数据 | POST /api/workflow/baseInfoSetting/getInitDatas | Detail | workflowId* | — |
| wf.path.baseinfo.cond | 路径基础信息条件 | POST /api/workflow/baseInfoSetting/getBaseInfoCondition | Conditions | 固定: is_multilang_set=1；workflowId*, baseInfoConditionToken="" | — |
| wf.path.layout | 路径布局图数据 | POST /api/workflow/layout/getWfInfo | Detail | 固定: backstageReadOnly=true；workflowId* | — |
| wf.path.xml | 路径流程图 XML | POST /api/workflow/layout/getXml | Detail | 固定: backstageReadOnly=true；workflowId* | — |
| wf.path.checkout | 路径编辑占用 | POST /api/workflow/layout/getCheckOut | Detail | workflowId* | — |
| wf.path.function | 路径功能管理 | GET /api/workflow/path/function/getFunction | Detail | workflowid* | — |
| wf.path.codeset.cond | 编号规则条件 | POST /api/workflow/pathSet/codeSet/getBaseSetCondition | Conditions | workflowId* | — |
| wf.path.codeset | 路径编号规则 | POST /api/workflow/pathSet/codeSet/getCodeRegulateInfo | InlineTable | workflowId* | — |
| wf.path.viewattr | 路径显示属性 | GET /api/workflow/pathset/advanced/linkAgeViewAttr/getViewAttrList | InlineTable | workflowId* | — |
| wf.path.datainput | 路径数据输入 | GET /api/workflow/pathset/advanced/datainput/getDataEntry | InlineTable | workflowid* | — |
| wf.path.fieldtrigger | 数据输入字段触发 | GET /api/workflow/pathset/advanced/datainput/getFieldTrigger | Conditions | workflowid*, entryid* | — |
| wf.path.bdf.list | 浏览数据定义列表 | POST /api/workflow/pathSet/browserDataDefinition/getBdfSessionKey | WeaTable(TopSessionkey) | workflowid* | — |
| wf.path.bdf.config | 浏览数据定义配置 | GET /api/workflow/pathSet/browserDataDefinition/getConditionConfig | InlineTable | type="", fieldid="", workflowid*, viewtype="", groupid="" | — |
| wf.path.bdf.rangeconfig | 数据范围配置 | GET /api/workflow/pathSet/browserDataDefinition/getDataRanageConfig | Detail | type="", workflowid*, fieldid="", groupid="" | — |
| wf.path.bdf.rangelist | 数据范围列表 | GET /api/workflow/pathSet/browserDataDefinition/getDataRanageList | InlineTable | type="", workflowid*, fieldid="", groupid="" | — |
| wf.path.matrix | 矩阵浏览按钮配置 | POST /api/workflow/nodeSet/getMatrixbrowser | Detail | 固定: q=1,isCreate=0,tableNum=0,fromWhere=dataRange；workflowid*, labelid="", nodeid="" | — |
| wf.path.remind | 路径提醒设置条件 | POST /api/workflow/baseInfoSetting/getRemindCondition | Conditions | workflowId* | — |
| wf.path.funcset | 路径功能设置条件 | POST /api/workflow/baseInfoSetting/getFunctionSetCondition | Conditions | workflowId* | — |
| wf.path.titlecus | 路径标题自定义 | GET /api/workflow/nodeSet/titleCusSet/getTitleCusCondition | Detail | workflowid*, method="getData" | — |
| wf.path.watermark | 路径水印 | GET /api/workflow/baseInfoSetting/getWaterMarkCondition | Detail | workflowid* | — |
| wf.path.annex | 路径附件设置 | POST /api/workflow/baseInfoSetting/getAnnexSetCondition | Conditions | workflowId* | — |
| wf.path.reqlog | 路径请求日志设置 | POST /api/workflow/baseInfoSetting/getRequestLogCondition | Conditions | workflowId* | — |
| wf.path.custompage | 路径自定义页面 | POST /api/workflow/index/getCustomPageConfig | Rows("custompages") | workflowid* | — |
| wf.node.list | 流程节点列表 | POST /api/workflow/nodeSet/getNodeSessionkey | WeaTable(TopSessionkey) | workflowId* | 前附加操作→wf.node.pre.addin [workflowId=param:workflowId,nodeid=row:randomFieldId,ispreoperator=const:1]; 后附加操作→wf.node.post.addin [workflowId=param:workflowId,nodeid=row:randomFieldId,ispreoperator=const:0]; 节点编辑列表→wf.node.edit.list [workflowId=param:workflowId,wfid=row:randomFieldId]; Action 接口条件→wf.node.action.cond [workflowId=param:workflowId]; 节点附加操作页签→wf.node.addin.tabs [workflowId=param:workflowId] |
| wf.node.edit.list | 节点编辑列表 | POST /api/workflow/nodeSet/getEditNodeList | InlineTable | 固定: is_multilang_set=1；wfid*, workflowId* | — |
| wf.node.addin.tabs | 节点附加操作页签 | POST /api/workflow/nodeSetting/addInOperate/getTabInfo | Tabs | workflowId* | — |
| wf.node.pre.addin | 节点前附加操作 | POST /api/workflow/nodeSetting/addInOperate/getPreAddInOperateCondition | Conditions | workflowId*, nodeid*, ispreoperator="1" | — |
| wf.node.post.addin | 节点后附加操作 | POST /api/workflow/nodeSetting/addInOperate/getAddInOperateCondition | Conditions | workflowId*, nodeid*, ispreoperator="0" | — |
| wf.node.action.cond | 节点 Action 外部接口条件 | POST /api/workflow/nodeSetting/addInOperate/getActionSetCondition | Conditions | workflowId* | — |
| wf.node.action.form | 节点 Action 外部接口表单 | POST /api/integration/workflowflow/getInterfaceRegisterCustomAddForm | Detail | actionid*, from="wf" | — |
| wf.form.select.list | 公共选择项列表 | GET /api/workflow/formManage/publicselect/getSelectList | WeaTable(TopSessionkey) | 条件内嵌于入口响应 | 选项→wf.form.select.items [id=row:id] |
| wf.form.select.items | 公共选择项选项 | GET /api/workflow/formManage/publicselect/editselectItem | InlineTable | 固定: pid=0,statelev=1,is_multilang_set=1；id* | — |
| wf.form.tabs | 表单编辑页签 | POST /api/workflow/formSetting/list/getEditTabInfo | Tabs | formId*, isBill="1" | — |
| wf.form.baseinfo.cond | 表单基本信息条件 | POST /api/workflow/formSetting/baseInfo/getCondition | Conditions | 固定: isFromPath=true,is_multilang_set=1；formId*, isBill="1", workflowId="" | — |
| wf.form.fields | 流程表单字段列表（表结构） | POST /api/workflow/formSetting/fieldSet/getFieldList | WeaTable(TopSessionkey) | 固定: isFromPath=true；formId*, isBill="1", workflowId=""；条件: wf.form.fields.cond | 字段详情→wf.form.field.detail [fieldId=row:id,formId=param:formId,isBill=const:1] |
| wf.form.fields.cond | 流程表单字段查询条件 | POST /api/workflow/formSetting/fieldSet/getSearchCondition | Conditions | 固定: isFromPath=true；formId*, isBill="1", workflowId="" | — |
| wf.form.field.detail | 流程表单字段详情 | GET /api/workflow/formManage/fieldTemplateLib/editField | Detail | 固定: templateField=false,tableType=mainfield,isFromMode=1,is_multilang_set=1；fieldId*, formId*, isBill="1" | — |

`wf.path.list` 钻取（全部映射自行/当前筛选）：
- 节点列表→wf.node.list [workflowId=row:randomFieldId]
- 路径页签→wf.path.tabs [workflowId=row:randomFieldId]
- 路径基础设置→wf.path.init [workflowId=row:randomFieldId]
- 流程图 XML→wf.path.xml [workflowId=row:randomFieldId]
- 功能管理→wf.path.function [workflowid=row:randomFieldId]
- 编号规则→wf.path.codeset [workflowId=row:randomFieldId]
- 显示属性→wf.path.viewattr [workflowId=row:randomFieldId]
- 数据输入→wf.path.datainput [workflowid=row:randomFieldId]
- 浏览数据定义→wf.path.bdf.list [workflowid=row:randomFieldId]
- 提醒设置→wf.path.remind [workflowId=row:randomFieldId]
- 水印设置→wf.path.watermark [workflowid=row:randomFieldId]
- 附件设置→wf.path.annex [workflowId=row:randomFieldId]
- 请求日志→wf.path.reqlog [workflowId=row:randomFieldId]
- 自定义页面→wf.path.custompage [workflowid=row:randomFieldId]
- 表单字段（表结构）→wf.form.fields [formId=row:formId, workflowId=row:randomFieldId, isBill=const:1]
- 表单页签→wf.form.tabs [formId=row:formId, isBill=const:1]
- 表单字段查询条件→wf.form.fields.cond [formId=row:formId, workflowId=row:randomFieldId]
- 表单基本信息条件→wf.form.baseinfo.cond [formId=row:formId, workflowId=row:randomFieldId]
- 节点附加操作页签→wf.node.addin.tabs [workflowId=row:randomFieldId]

### 6.3 建模引擎（60 条，`catalog_cube.rs`）

| id | 标题 | 方法 路径 | 管线 | 参数 / 条件 | 钻取 |
|----|------|-----------|------|-------------|------|
| cube.app.list | 建模应用树 | GET /api/cube/mode/app/getAppList | AppTree | from="" | 模块列表→cube.mode.list [appid=row:appid\|key\|id]; 建模表单→cube.form.list [appid=row:appid\|key\|id]; 查询列表→cube.list.list [appid=row:appid\|key\|id]; 浏览按钮→cube.browser.list [appid=row:appid\|key\|id]; 模式树→cube.modetree.list [appid=…]; 看板→cube.board.list [appid=…]; 自定义页面→cube.custompage.list [appid=…]; 应用信息→cube.app.info [appid=…] |
| cube.app.info | 建模应用信息 | GET /api/cube/mode/app/getAppInfo | Detail | appid*, subCompanyId="-1" | — |
| cube.setting.engine | 建模引擎设置 | GET /api/cube/setting/getEngineSetting | Detail | — | — |
| cube.mode.list | 模块列表 | GET /api/cube/mode/mode/getModeList | Rows("modeList") | appid*, appidForAppname←appid, aLLorCurrentKey="" | 见下方 |
| cube.mode.info | 模块详情 | GET /api/cube/mode/mode/getModeInfo | Detail | appid*, modeid*, currentSubCompanyId="-1" | — |
| cube.mode.rights | 模块权限 | GET /api/cube/mode/mode/getModeRightList | Detail | 固定: operation=getModeRightList,loadAllData=1；modeid*, righttype="", currentSubCompanyId="-1" | — |
| cube.mode.rightfield | 模块权限字段 | GET /api/cube/mode/mode/getModeRightList | Detail | 固定: operation=getModeRightField；modeid*, righttype="", currentSubCompanyId="-1" | — |
| cube.mode.defaultval | 模块默认值字段 | GET /api/cube/mode/mode/getDefaultValFields | Detail | modeid*, operation="fieldList"（Select: fieldList/defualtValList）, currentSubCompanyId="-1" | — |
| cube.mode.linkage | 模块联动设置 | GET /api/cube/mode/mode/getModelLinkageSet | Detail | modeid*, currentSubCompanyId="-1" | — |
| cube.mode.fieldtrigger | 模块字段触发列表 | GET /api/cube/mode/mode/getFieldTriggerList | WeaTable(TopSessionkey) | modeid*, operation="getList" | — |
| cube.mode.pageexpend | 模块页面扩展列表 | GET /api/cube/mode/mode/getPageExpendList | WeaTable(TopSessionkey) | modeid*, operation="getList" | — |
| cube.mode.layout | 模块布局列表 | POST /api/cube/mode/mode/getLayoutList | WeaTable(TopSessionkey) | 固定: searchType=all；modeid* | — |
| cube.mode.fieldauth | 模块字段授权 | GET /api/cube/mode/mode/getFieldAuthorizeInfo | Detail | modeid*, currentSubCompanyId="-1" | — |
| cube.mode.triggerwf | 模块触发流程列表 | GET /api/cube/mode/mode/getModeTriggerWorkflowList | WeaTable(TopSessionkey) | 固定: searchType=all；modeid* | — |
| cube.mode.wftomode | 流程关联模块列表 | GET /api/cube/mode/mode/getWorkflowToModeList | WeaTable(TopSessionkey) | 固定: searchType=all,isFromWorkflow=false；modeid* | — |
| cube.mode.batchimport | 模块批量导入信息 | GET /api/cube/mode/mode/getBatchImportInfo | Detail | modeid*, isSinglePage="0", customid="", currentSubCompanyId="-1" | — |
| cube.mode.condition | 模块查询条件 | GET /api/cube/mode/mode/getCondition | Detail | modeid*, type="listCondition", objid="", customid="", operation="getConditionInfo"（Select: getConditionInfo/getConditionField） | — |
| cube.form.apps | 建模表单应用下拉 | GET /api/cube/form/getAllApp | Rows("appOptions") | appid="" | — |
| cube.form.list | 建模表单列表 | GET /api/cube/form/getFormList | Rows("formList") | appid*, appidForAppname←appid, aLLorCurrentKey="" | 子表→cube.form.detailtables [formid=row:id]; 字段元信息→cube.form.allfields [formid=row:id]; 字段分页（表结构）→cube.form.fields.page [formid=row:id]; 索引→cube.form.indexes [formid=row:id] |
| cube.form.detailtables | 建模表单子表列表 | GET /api/cube/form/getAllDetailTable | Rows("dataList") | formid* | — |
| cube.form.allfields | 建模表单字段元信息 | GET /api/cube/form/getAllFields | Detail | formid*, detailtable="" | — |
| cube.form.fields.page | 建模表单字段分页（表结构） | GET /api/cube/form/getFormFieldsByPage | WeaTable(TypedDatasString) | formid*, detailtable="", searchvalue=""；hint: fieldlabelname/fieldname/fieldtype/htmltype/ordernum/isselect/isencryption/needlog | — |
| cube.form.indexes | 建模表单索引 | GET /api/cube/form/getFormTableIndexes | Rows("dataList") | formid* | — |
| cube.form.datasource | 数据源列表（建模表单） | GET /api/cube/form/getDataSource | Rows("datalist") | — | — |
| cube.list.apps | 查询列表应用下拉 | GET /api/cube/list/getAllApp | Rows("appOptions") | appid="" | — |
| cube.list.list | 查询列表清单 | GET /api/cube/mode/list/getListList | Rows("listList") | appid*, appidForAppname←appid, aLLorCurrentKey="" | 列表详情→cube.list.info [customid=row:key\|domid]; 页签数量→cube.list.tabsnum [customid=…]; 脚本区→cube.list.jscode [customId=…]; 快捷搜索→cube.list.quicksearch [customid=…]; 自定义按钮→cube.list.buttons [customId=…]; 字段设置入口→cube.list.fieldset.info [customid=…]; 字段分页→cube.list.fieldset.page [customid=…]; 统计设置→cube.list.countset [customid=…]; 权限→cube.list.rights [id=…]; 批量设置→cube.list.batchset [id=…]; 合并行→cube.list.mergeline [customid=…] |
| cube.list.info | 查询列表详情 | GET /api/cube/mode/list/getListInfo | Detail | customid*, isdetach="1" | — |
| cube.list.tabsnum | 查询列表页签数量 | GET /api/cube/list/getTabsNum | Detail | customid*, buttonname="" | — |
| cube.list.jscode | 查询列表脚本区 | GET /api/cube/list/getJsCodeArea | Detail | customId* | — |
| cube.list.quicksearch | 查询列表快捷搜索 | GET /api/cube/list/getQuickSearchInfo | Detail | customid* | — |
| cube.list.buttons | 查询列表自定义按钮 | GET /api/cube/mode/list/getCustomButtonList | Rows("buttonList") | customId*, buttonname="" | — |
| cube.list.fieldset.info | 查询列表字段设置入口 | GET /api/cube/mode/list/getFieldSetInfo | Detail | customid* | — |
| cube.list.fieldset.page | 查询列表字段分页 | GET /api/cube/list/getFieldSetInfoByPage | WeaTable(TypedDatasString) | customid*, searchvalue=""；hint: fieldlabelname/fieldname/isshow/isquery/isorder/istitle/viewtype/editable/ordernum | — |
| cube.list.countset | 查询列表统计设置 | GET /api/cube/list/getCountSetList | Detail | customid* | — |
| cube.list.rights | 查询列表权限 | GET /api/cube/list/getRightInfo | Detail | id* | — |
| cube.list.batchset | 查询列表批量设置 | GET /api/cube/list/getBatchSetInfo | Detail | id* | — |
| cube.list.mergeline | 查询列表合并行 | POST /api/cube/list/getMergeLineInfo | Detail | customid*, operate="get" | — |
| cube.browser.list | 浏览按钮清单 | GET /api/cube/mode/browser/getBrowserList | Rows("browserList") | appid*, appidForAppname←appid, aLLorCurrentKey="" | 详情→cube.browser.info [browserid=row:key\|domid, appid=param:appid]; 字段入口→cube.browser.fields.info [id=row:key\|domid]; 字段分页→cube.browser.fields.page [id=row:key\|domid] |
| cube.browser.info | 浏览按钮详情 | GET /api/cube/mode/browser/getBrowserInfo | Detail | browserid*, appid*, isdetach="1" | — |
| cube.browser.items.page | 浏览按钮列表项分页 | GET /api/cube/browser/getBrowserListByPage | WeaTable(TypedDatasString) | showName="", name="", objid="", thisServiceId=""；hint: showname/name/refField/customid/datasourceid/sqltext | — |
| cube.browser.fields.info | 浏览按钮字段入口 | GET /api/cube/browser/getAllFields | Detail | id* | — |
| cube.browser.fields.page | 浏览按钮字段分页 | GET /api/cube/browser/getBrowserFieldsByPage | WeaTable(TypedDatasString) | id*, searchvalue=""；hint: fieldlabelname/fieldname/fielddbtype/fieldtype/isshow/isquery/isorder/ispk/isquicksearch/isencrypt | — |
| cube.browser.buttoninfo | 浏览按钮按钮信息 | GET /api/cube/browser/getBrowserButtonInfo | Detail | showname* | — |
| cube.modetree.list | 模式树列表 | GET /api/cube/modeTree/getTreeList | Rows("treeList") | appid*, appidForAppname←appid, aLLorCurrentKey="" | — |
| cube.remind.list | 提醒列表 | GET /api/cube/remind/getRemindList | Rows("remindList") | appid*, appidForAppname←appid, aLLorCurrentKey="" | 定时任务→cube.remind.timedtask [appid=param:appid,id=row:id]; 任务基础→cube.remind.jobbase [appid=param:appid,id=row:id]; 提醒规则→cube.remind.rule [id=row:id] |
| cube.remind.timedtask | 提醒定时任务 | GET /api/cube/remind/getTimedTask | Rows("taskList") | appid*, id* | — |
| cube.remind.jobbase | 提醒任务基础信息 | GET /api/cube/remind/getRemindJobBase | Detail | appid*, id* | — |
| cube.remind.rule | 提醒规则信息 | GET /api/cube/remind/getRemindRuleinfo | Rows("viewRemindRuleList") | id* | — |
| cube.resource.list | 资源列表 | GET /api/cube/resource/getResourceList | Rows("dataList") | appid*, appidForAppname←appid, aLLorCurrentKey="" | — |
| cube.board.list | 看板列表 | GET /api/cube/board/getBoardList | Rows("boardList") | appid*, appidForAppname←appid, aLLorCurrentKey="", currentSubCompanyId="-1" | — |
| cube.custompage.list | 自定义页面列表 | GET /api/cube/custompage/getCustomPageList | Rows("browserList") | appid*, appidForAppname←appid, aLLorCurrentKey="" | — |
| cube.custompage.info | 自定义页面信息 | GET /api/cube/custompage/getCustomPageInfo | Detail | pageid* | — |
| cube.interface.list | 接口引擎列表 | GET /api/cube/interface/engine/getInterfaceListCommon | Rows("datas") | 固定: action=getInterfaceList；pageSize="10", current="1", total="0", interfacetype="" | — |
| cube.interface.configs | 接口配置列表 | GET /api/cube/interface/engine/getSaveOrUpdateConfigList | Rows("datas") | pageSize="10", current="1", showName="", name="", restful_modeid="", interfacetype="" | — |
| cube.interface.configinfo | 接口配置详情 | GET /api/cube/interface/engine/getCubeInterfaceConfigInfo | Detail | id* | — |
| cube.setting.fonts | 服务器字体列表 | GET /api/cube/setting/getServerFonts | Detail | — | — |
| cube.setting.secondpwd | 二次密码列表 | GET /api/cube/setting/getSecondPwdList | Rows("datas") | name="", appname="" | — |
| cube.license | 建模许可检查 | GET /api/cube/lic/checkLic | Detail | — | — |
| cube.right.check | 建模权限检查 | GET /api/cube/mode/getHasRight | Detail | — | — |
| cube.mode.right.check | 建模模块权限检查 | GET /api/cube/mode/getHasModeRight | Detail | — | — |

`cube.mode.list` 钻取：模块详情→cube.mode.info [appid=param:appid, modeid=row:key|domid]；模块权限→cube.mode.rights [modeid=…]；默认值字段→cube.mode.defaultval [modeid=…]；联动设置→cube.mode.linkage [modeid=…]；字段触发→cube.mode.fieldtrigger [modeid=…]；页面扩展→cube.mode.pageexpend [modeid=…]；布局列表→cube.mode.layout [modeid=…]；字段授权→cube.mode.fieldauth [modeid=…]；触发流程→cube.mode.triggerwf [modeid=…]；关联流程→cube.mode.wftomode [modeid=…]；批量导入→cube.mode.batchimport [modeid=…]；查询条件→cube.mode.condition [modeid=…]。

### 6.4 集成中心（31 条，`catalog_integration.rs`）

| id | 标题 | 方法 路径 | 管线 | 参数 / 条件 | 钻取 |
|----|------|-----------|------|-------------|------|
| int.home.apps | 集成中心首页应用 | GET /api/integration/homepage/getApps | Detail | — | — |
| int.datasource.list | 数据源列表 | POST /api/integration/datasource/getList | WeaTable(TypedDatasString) | pointid="", type="", iscluster="", usepool="", subcompanyid=""；条件: int.datasource.cond | 数据源表单→int.datasource.form [id=row:id] |
| int.datasource.cond | 数据源查询条件 | POST /api/integration/datasource/getListConditions | Conditions | subcompanyid="" | — |
| int.datasource.form | 数据源表单 | POST /api/integration/datasource/getForm | Detail | id* | — |
| int.ldap.list | LDAP 列表 | GET /api/integration/ldap/list/getDatas | WeaTable(NestedDataSessionkey) | 条件: int.ldap.cond | — |
| int.ldap.cond | LDAP 列表条件 | GET /api/integration/ldap/list/getCondition | Conditions | — | — |
| int.ldap.custominterface.list | LDAP 自定义接口列表 | GET /api/integration/ldap/custominterface/getDatas | WeaTable(NestedDataSessionkey) | ldapname="", ldapid="", ldaptype=""；条件: int.ldap.custominterface.cond | — |
| int.ldap.custominterface.cond | LDAP 自定义接口条件 | GET /api/integration/ldap/custominterface/getCondition | Conditions | — | — |
| int.ldap.custominterface.fields | LDAP 自定义接口字段 | GET /api/integration/ldap/custominterfacebase/getFields | Detail | formartid* | — |
| int.ldap.useraccount.list | LDAP 用户账号列表 | GET /api/integration/ldap/useraccount/getDatas | WeaTable(NestedDataSessionkey) | ldapname="", ldapid="", ldaptype="", formartname="", formartid="", formarttype="", formartlevel=""；条件: int.ldap.useraccount.cond | — |
| int.ldap.useraccount.cond | LDAP 用户账号条件 | GET /api/integration/ldap/useraccount/getCondition | Conditions | — | — |
| int.schedule.list | 调度任务列表 | POST /api/integration/schedule/getList | WeaTable(TopDataKeyString) | pointid="", subcompanyid=""；条件: int.schedule.cond | 调度任务表单→int.schedule.form [id=row:id] |
| int.schedule.cond | 调度任务条件 | POST /api/integration/schedule/getListConditions | Conditions | subcompanyid="" | — |
| int.schedule.form | 调度任务表单 | POST /api/integration/schedule/getForm | Detail | id* | — |
| int.workflowflow.list | 流程接口注册列表 | POST /api/integration/workflowflow/getInterfaceRegisterList | WeaTable(TopSessionkey) | actionname="", formname="", fromtype="", subcompanyid=""；条件: int.workflowflow.cond | — |
| int.workflowflow.cond | 流程接口注册条件 | POST /api/integration/workflowflow/getInterfaceRegisterCondition | Conditions | subcompanyid="" | — |
| int.datashow.list | 数据展示列表 | POST /api/integration/datashow/getDataShowList | WeaTable(TopSessionkey) | showname="", name="", showclass="", showtype="", thisServiceId="", datafrom="", unconditionalQuery="", isPhyPage="", subcompanyid=""；条件: int.datashow.cond | 数据展示表单→int.datashow.form [id=row:id] |
| int.datashow.cond | 数据展示条件 | POST /api/integration/datashow/getDataShowCondition | Conditions | subcompanyid="" | — |
| int.datashow.form | 数据展示表单 | POST /api/integration/datashow/getDataShowEditForm | Detail | id* | — |
| int.todocenter.list | 待办中心系统列表 | POST /api/integration/todocenter/getOfsInfoList | WeaTable(TopSessionkey) | 条件: int.todocenter.cond | 系统表单→int.todocenter.form [sysid=row:id\|randomFieldId\|sysid]; 流程类型列表→int.todocenter.wftype.list [sysid=…]; 流程列表→int.todocenter.wf.list [sysid=…] |
| int.todocenter.cond | 待办中心系统条件 | POST /api/integration/todocenter/getOfsInfoCondition | Conditions | — | — |
| int.todocenter.form | 待办中心系统表单 | POST /api/integration/todocenter/getOfsInfoAddForm | Detail | sysid* | — |
| int.todocenter.wftype.list | 待办中心流程类型列表 | POST /api/integration/todocenter/getOfsInfoWorkflowTypeList | WeaTable(TopSessionkey) | sysid*；条件: int.todocenter.wftype.cond | — |
| int.todocenter.wftype.cond | 待办中心流程类型条件 | POST /api/integration/todocenter/getOfsInfoWorkflowTypeCondition | Conditions | — | — |
| int.todocenter.wf.list | 待办中心流程列表 | POST /api/integration/todocenter/getOfsInfoWorkflowList | WeaTable(TopSessionkey) | sysid*；条件: int.todocenter.wf.cond | — |
| int.todocenter.wf.cond | 待办中心流程条件 | POST /api/integration/todocenter/getOfsInfoWorkflowCondition | Conditions | sysid="" | — |
| int.todoclient.send | 待办推送发送列表 | POST /api/integration/todoclient/getOfsSendList | WeaTable(TopSessionkey) | 条件: int.todoclient.send.cond | — |
| int.todoclient.send.cond | 待办推送发送条件 | POST /api/integration/todoclient/getOfsSendCondition | Conditions | — | — |
| int.todoclient.cmd | 待办推送查询条件命令 | POST /api/integration/todoclient/getOfsPushDataConditionCmd | Conditions | — | — |
| int.hrsync.settings | HR 同步设置表单 | POST /api/integration/hrsync/getHrSyncSettingsForm | Detail | — | — |
| int.hrsync.datasync | HR 同步数据同步表单 | POST /api/integration/hrsync/getHrSyncDataSyncForm | Detail | — | — |

### 6.5 明确排除清单

| 接口 | 原因 |
|------|------|
| POST `/api/cube/mode/mode/saveCondition` | 写接口（保存查询条件） |
| POST `/api/integration/datashow/getDataShowOperation` | 可改配置（`operator=isOpenPyh` 等） |
| GET `/api/cube/interface/engine/getAuthList` | 返回明文 `password`/`systemid`，禁止接入 |
| `/api/ec/dev/table/{datas,counts,pageSize,checks}` | 执行器内部协议，不作为目录条目（实现中仅调用 datas/counts；不调用 checks） |
| `/workflow/workflowDesign/readOnly.html`、`resources/grapheditor.txt`、`styles/default.xml` | 静态页面/资源，非 JSON 接口 |
| `*RightMenu`（`getInterfaceRegisterRightMenu`、`getOfsInfoRightMenu`、`getWorkflowRightMenu`、`getOfsSendRightMenu`、`getDataShowRightMenu`、`getListRightMenus`、`getFormRightMenus`、`getHrSyncSettingsRightMenu`、`getHrSyncDataSyncRightMenu`） | 纯前端菜单/按钮权限，非业务数据查询 |
| `getDetachableAll`、`getManageDetachEnable`、`doCheckUserRight`、`getwmsetting`、`getOSinfo`、`isEnableRandomCode`、`checkJoin`、`getTimeOutSwitch`、`checkNonstandardStatus`、`isAll`、`board/dashboard/info` | 客户端能力/界面配置/非数据查询（`board/dashboard/info` 为看板渲染数据，无业务查询价值） |

> 注：`getHrSyncSettingsForm`/`getHrSyncDataSyncForm` 为只读表单（POST 但无写语义），纳入集成中心；`role/getHasRight`、`systemrightgroup/getHasRight`、`cube/mode/getHasRight`、`getHasModeRight`、`lic/checkLic` 仅检查状态，只读，纳入。

---

## 七、只读与安全边界

1. **目录无写接口**：`catalog*.rs` 不含 `save/delete/insert/update/add/remove/enable/disable` 语义路径；TASK-04 以测试守护（遍历 `all_items()` 路径/方法白名单断言）。执行器仅调用 `table/datas`、`table/counts` 两个只读 POST。
2. **排除敏感接口**：`getAuthList` 不入目录；`getSecondPwdList` 纳入但字段/raw 经 `is_sensitive_key` 掩码（`pwd` 结尾键）。
3. **掩码**：`mask_value` 在 `parse`/`exec` 阶段对 `raw` 与 `TableRow.raw` 递归掩码；单元格按列 key 掩码；`query_view` 只消费已掩码数据，不接触未掩码原值。
4. **日志**：`exec`/`parse` 不打印 body、表单值、query 参数值、Cookie；仅 `tracing::debug!(item = item.id, page, ok)` 级别事件（日志默认 INFO，不产生噪声）。
5. **Cookie**：查询复用 `EnvSession.engine.client.jar`；不导出、不写入任何新文件或配置；登出/401 仍由既有 `logout`/`on_session_expired` 清理并更新钥匙串。
6. **Referer 注入防护**：`normalize_referer` 只允许 `/` 开头的同源路径。
7. **HTML 安全**：不渲染 `*span` HTML；`strip_html` 仅剥离标签用于纯文本兜底，输出仍按纯文本渲染（GPUI 文本元素，无 HTML 解释）。
8. **凭证**：真实环境凭证只在运行时输入；fixture 仅脱敏 HAR 样本；E2E 清单明确凭证规则。

---

## 八、影响面与兼容性

| 模块 | 变更 | 说明 |
|------|------|------|
| e9-core `error.rs` | 修改 | 新增 3 变体 + `query_failed`；旧变体与文案不变 |
| e9-core `http.rs` | 修改 | 新增 `*_with_referer` 与 `QUERY_REFERER`；`get/post_form/get_json/post_json` 行为逐字节保持（内部委托 LOGIN_REFERER） |
| e9-core `lib.rs` | 修改 | `pub mod query` + re-export |
| e9-core `query/*`（9 文件） | 新增 | 无外部依赖（复用 `serde_json`/`url`/`tracing`） |
| e9-app `main.rs` | 修改 | 仅加 `mod query_state;` |
| e9-app `query_state.rs` | 新增 | 状态类型与输入同步 |
| e9-app `app_state.rs` | 修改 | 新增 `query` 字段 + 处理器 + 6 处 `reset_all`；既有登录/环境/桥接逻辑不改 |
| e9-app `ui/main_view.rs` | 修改 | 侧边栏升级 + 内容分发；账号卡片内容保留 |
| e9-app `ui/query_view.rs` | 新增 | 查询工作台视图 |
| e9-app `ui/mod.rs` | 修改 | 声明 `pub mod query_view;` |
| Cargo.toml / Cargo.lock | 不变 | 不新增 crate |
| 登录/环境/会话/TLS/钥匙串 | 不变 | 兼容 v1；既有 `cargo test -p e9-core`、`app_state_tests.rs` 不受影响 |

兼容性：`config.json`/钥匙串条目格式不变；v1 已有数据直接可用。向后兼容（仅新增能力）。

---

## 九、测试与验证策略

| 层级 | 内容 | 归属 |
|------|------|------|
| 目录单测（e9-core，可放 `crates/e9-core/tests/query_catalog.rs`） | 155 条 id 唯一；`find` 全部可命中；无写接口/`getAuthList`/`table/` 路径；每条 `drills[].target` 存在且目标 params 含映射键；`condition_item` 存在且为 Conditions 管线；`fixed` 与 params 键不冲突；`default_from` 父键在同条目 params 且顺序在前；WeaTable 条目路径非 GET 时不带 query；每条 title/note 非空 | TASK-04 |
| 解析单测（`crates/e9-core/tests/query_parse.rs`） | 脱敏 fixture（`03-code/fixtures-source.md` 素材）：WeaTable columns 过滤（display=false/hide/randomField*）；span 兜底剥标签；ByPage 最小 columns → hint 列；total 字符串/数字；entry key 四形态（含缺失 → UnexpectedResponse、status 失败 → QueryFailed）；Rows/AppTree/Tabs/Detail/Conditions（含 `data.condition` LDAP 嵌套）；掩码（password/secret/token/...pwd 递归、单元格）；strip_html | TASK-04 |
| 执行单测（`crates/e9-core/tests/query_exec.rs`，本地 mock HTTP server，复用 `OaClient::with_client` 或现有测试 mock 体系） | `build_filters`：fixed 不被覆盖、default/default_from、必填缺失 MissingParam、额外筛选透传；GET `__random__` 追加 + url 编码；POST 表单；WeaTable 两段式请求序列与 `dataKey/current/sortParams/pageSize` 表单、counts 失败降级；入口内嵌条件；`resolve_drill_params`（row/param/const/候选顺序）；`execute` 遇 401 → SessionExpired、403 → NoPermission、非 JSON → InvalidJson、网络断开 → Network；`Referer` 头为 `/wui/engine.html` | TASK-04 |
| 应用状态单测（`crates/e9-app`，如可行） | `QueryWorkbenchState` 纯方法：`reset_all/reset_result/total_pages/has_next_page/collect_filters`（不依赖窗口部分）；`query_state` 的 Select 值/重置逻辑 | TASK-04 |
| 构建/静态检查（tester 或 developer 集成门禁） | `cargo fmt --check`、`cargo clippy --workspace -- -D warnings`、`cargo test -p e9-core`、`cargo build --release` | TASK-03 集成门禁 + TASK-04 |
| 真实环境 E2E（**人工门禁**） | 登录后逐类查询：角色列表筛选/分页/钻取功能权限/机构权限/成员；流程类型；流程路径列表（名称筛选/分页/钻取节点列表→前后附加操作与 Action 表单、表单字段表结构、流程图 XML）；建模应用→模块/建模表单表结构/查询列表/浏览按钮；集成中心数据源/调度/流程接口注册/数据展示/待办；401（服务端删会话）回登录；只读/日志/掩码检查 | TASK-04 正式清单（草稿素材 `03-code/e2e-checklist-draft.md`） |

TASK-03 只在 `03-code/` 准备素材：`fixtures-source.md`（PT-03）、`api-docs.md` 与 `e2e-checklist-draft.md`（PT-06）。测试文件由 TASK-04 按其现有体系新增到 `crates/e9-core/tests/`（及必要时的 `crates/e9-app` 测试），**不进入 TASK-03 白名单**。

---

## 十、风险与应对

| 风险 | 概率 | 影响 | 应对 |
|------|------|------|------|
| `Referer: /wui/engine.html` 服务器并不强制或反而需要 `/wui/index.html` | 中 | 中 | 默认用 HAR 观测值；`QUERY_REFERER` 单点常量；E2E 核对；若需回退，仅改在执行器传参 |
| `menuIds/menuPathIds` 服务器相关导致路径列表/条件为空 | 中 | 中 | 作为目录 `fixed` 常量集中定义；E2E 用真实环境核对后调整目录；空结果有明确空态提示 |
| 条件 domkey 与入口筛选参数不完全一致（HAR 抽样有限） | 中 | 中 | 条件字段直接作为同值键透传（HAR 行为一致）；如果条目不匹配，可在该条目 `params` 显式声明映射（不改变执行器）；E2E 核对 |
| ByPage/行数组接口列名不友好或列缺失 | 中 | 低 | `columns_hint` + 自动回退键名；raw/行详情可见原始键 |
| 大响应（80–100KB 条件/表单）与长 JSON 渲染卡顿 | 中 | 中 | 单元格截断 80 字符、JSON 面板最多渲染 2000 行并提示截断；表体仅渲染当前页（≤100 行） |
| SELECT 选项过多导致按钮组拥挤 | 低 | 低 | 选项按钮 flex-wrap；筛选区可滚动；极端选项数可在后续版本换 Select 组件 |
| 未知结构/接口变更 | 低 | 中 | `UnexpectedResponse` 中文提示；`Detail` 兜底展示 raw；不 panic |
| 查询并发/陈旧结果覆盖新条目 | 低 | 中 | `busy_envs` 同环境串行 + `active_item` 校验 + `run_env_core` 陈旧性守卫 |
| 退出登录与查询在途竞态 | 低 | 中 | 在途时 `on_logout` 命中 busy → 提示「正在处理上一次操作」；查询完成后用户再退出；`reset_all` 清结果 |
| 真实 E2E 依赖管理员权限/凭证 | 高 | 低 | 自动化以脱敏 fixture + mock server 为主；人工门禁清单标注；凭证运行时输入不落盘/不进日志 |

---

## 十一、遗留问题与除外项

| # | 问题 | 状态 | 处理 |
|---|------|------|------|
| 1 | `Referer` 与 `menuIds` 服务器相关性 | 待真实 E2E 确认 | 常量集中，改目录/常量即可 |
| 2 | 部分接口 HAR 样本为空（如 `getOfsInfoList`、树列表数据） | 以通用解析兜底 | 空数组正常显示空态；未知结构 `Detail` 展示 |
| 3 | `strip_html` 对复杂 HTML 的还原 | 最小实现 | 仅作 `span` 缺失时兜底；正常路径取纯值 |
| 4 | 列表排序（`sortParams`）交互 | 本次只传 `[]` | 与 HAR 一致；表头排序列为后续版本 |
| 5 | 集成中心 `*RightMenu`、看板渲染接口 `board/dashboard/info` | 明确排除（§6.5） | 非数据查询/纯界面配置 |
| 6 | 流程图图形化渲染 | 除外 | 仅提供 XML 文本 + JSON 详情 |
| 7 | 真实环境 E2E 与 mac/Linux 实机 | 除外项 | 人工门禁 + CI 构建（沿用 v1 策略） |
