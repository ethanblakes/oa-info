---
task_id: e9-info-query-v1
stage: TASK-02
author: 架构师
date: 2026-12-25
run_mode: manual
---

# 执行计划：e9-info-query-v1（parallel_tasks）

设计依据：`02-design/tech-design.md`（类型、函数签名、目录条目清单、钻取映射、UI 契约均为权威）。
接口权威：`analysis/har-modeling-api-catalog.md`。

所有 PT **无依赖、files_whitelist 全局互斥、可全部并行**。PT 数量 6 ≤ `max_parallel_sub_developers`（默认 6）。

**编排说明（非依赖声明）**：
- 共享契约集中在 `tech-design.md` §5.1–§5.9：PT-01 定义 `query/types.rs`、`mask.rs`、错误与 HTTP 增量；PT-02 按 §六表写 155 条目录；PT-03 按 §5.4/§5.6 写解析与执行器；PT-04 按 §5.7/§5.8 写 `query_state.rs` + `app_state.rs`；PT-05 按 §5.9 写 UI。各 PT 独立验收为**文件级/设计一致性**；跨 PT 的 `cargo check`/`cargo clippy`/`cargo build --release` 是**集成门禁**，由 developer 在全部 PT 合并后统一执行并记入 change-report。
- 本应用不新增本机对外 HTTP API；按 architect Rule 5 / Step 5.2.1，PT-06 产出 `03-code/api-docs.md` 记录**接入的远程 E9 接口契约**（路由/方法/参数/响应/鉴权/错误码）。
- 测试文件归 TASK-04；PT-03/PT-06 只在 `03-code/` 准备素材（`fixtures-source.md`、`e2e-checklist-draft.md`），不写 `04-e2e/`、`05-knowledge/` 正式产物。
- 不新增 crate 依赖（`Cargo.toml`/`Cargo.lock` 不在任何 PT 白名单内）。

```yaml
task_slug: e9-info-query-v1
parallel_tasks:
  - id: PT-01
    title: e9-core 查询基础层：类型契约、敏感掩码、查询错误变体、OaClient Referer 增量与模块接线
    files_whitelist:
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/error.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/http.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/lib.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/query/mod.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/query/types.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/query/mask.rs"
    pseudocode: |
      1. query/types.rs：按 tech-design §5.1 逐字定义 Category(+ALL/id/title)、Method、ParamKind、Choice、ParamSpec
         (含 required/default_from/choices)、EntryKey、Pipeline(7 变体)、Drill、QueryItem、Column、TableRow、TableData、
         ConditionKind、ConditionOption、ConditionField、ConditionGroup、QueryOutcome；derive Debug/Clone/Copy(适用者)，不引入逻辑
      2. query/mask.rs：MASK="******"；is_sensitive_key 小写后含 password/passwd/secret/token/authorization/cookie/privatekey
         或以 pwd 结尾；mask_value 递归对象/数组（敏感键非 null 值→MASK）；mask_text(key,text)
      3. error.rs：新增 QueryFailed{msg:String}（Display "查询失败：{}" + truncate_200(msg)）、MissingParam(String)
         （"请填写必填参数：{0}。"）、UnexpectedResponse（结构无法识别中文文案）；新增 E9Error::query_failed(msg)
      4. http.rs：新增 pub const QUERY_REFERER="/wui/engine.html" 与 const LOGIN_REFERER="/wui/index.html"；
         新增 get_json_with_referer / post_json_with_referer；把现有 request 主体移入 request_with_referer(...,referer_path)，
         referer=format!("{base_str}{}", normalize_referer(referer_path))；normalize_referer 仅接受以 '/' 开头且非 "//"
         且不含 "://" 的路径，否则回退 LOGIN_REFERER；原 request() 委托 LOGIN_REFERER（登录行为逐字节等价）
      5. query/mod.rs：pub mod catalog/exec/mask/parse/types；re-export all_items/find/items_in/execute/execute_conditions/
         resolve_drill_params/ExecuteRequest/mask_value/is_sensitive_key/MASK 及 types::*；lib.rs 加 pub mod query + re-export
      6. 自检：http.rs 原有测试语义不变（401/403/重定向/日志脱敏）；新增代码仅使用已有依赖（serde_json/url/tracing）；
         不打印 body/Cookie/表单值；gofmt 等价物 rustfmt 与 clippy 规则自检
    acceptance:
      - "query/types.rs 与 tech-design §5.1 的类型、字段名、枚举变体完全一致（无遗漏/改名）"
      - "mask.rs：is_sensitive_key 命中 password/passwd/secret/token/authorization/cookie/xxxpwd/privatekey；mask_value 对嵌套对象与数组递归掩码且不修改 null"
      - "error.rs 新增 3 个变体中文 Display 正确；QueryFailed 消息截断到 200 字符；既有变体与文案未改"
      - "http.rs：原有 get/post_form/get_json/post_json 委托 LOGIN_REFERER，重定向/401/403/错误分类/日志脱敏逻辑未改；新增 *_with_referer 使用传入 Referer 且非法值回退 /wui/index.html"
      - "lib.rs 声明 pub mod query；query/mod.rs 声明 catalog/exec/mask/parse/types 并 re-export（全量 cargo check 属集成门禁，由 developer 合并后执行）"
      - "无新增 crate 依赖；无 body/Cookie/表单值日志；rustfmt 通过"

  - id: PT-02
    title: e9-core 静态查询目录：四类 155 条不可变 QueryItem（系统 20 / 流程 44 / 建模 60 / 集成 31）+ 聚合查找
    files_whitelist:
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/query/catalog.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/query/catalog_system.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/query/catalog_workflow.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/query/catalog_cube.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/query/catalog_integration.rs"
    pseudocode: |
      1. catalog.rs：static ALL: OnceLock<Vec<QueryItem>>；all_items() 顺序 extend System→Workflow→Cube→Integration 的 ITEMS；
         find(id) 线性查找；items_in(category)->Vec<&'static QueryItem>；count()
      2. catalog_system.rs：pub static ITEMS: &[QueryItem] = &[ ... ]，严格按 tech-design §6.1 表写 20 条
         （sys.role.list 钻取 4 项映射 row:id；sys.org.tree Rows("datas")；sys.wf.index Detail；条件条目 pipeline=Conditions）
      3. catalog_workflow.rs：按 §6.2 表写 44 条：wf.wftype.*、wf.path.*（含 list 的 19 项钻取映射，注意 workflowId vs workflowid
         与目标 params 大小写一致）、wf.node.*（5 项钻取）、wf.form.*（fields 钻取与 3 条条件）
      4. catalog_cube.rs：按 §6.3 表写 60 条：app/mode/form/list/browser 及 modeTree/remind/resource/board/custompage/
         interface/setting/lic/check；appidForAppname 用 default_from Some("appid") 且排在 appid 之后；
         ByPage 条目用 EntryKey::TypedDatasString + columns_hint；app.list 用 AppTree；mode.list 钻取 12 项
      5. catalog_integration.rs：按 §6.4 表写 31 条：datasource/ldap(3 组)/schedule/workflowflow/datashow/todocenter/todoclient/hrsync；
         LDAP 列表用 EntryKey::NestedDataSessionkey；datasource 用 TypedDatasString；schedule 用 TopDataKeyString；
         条件条目 pipeline=Conditions；不包含 §6.5 排除清单任何路径
      6. 逐条遵循 §5.5 编写规则 1-10：id 唯一小写点分；fixed 仅常量；必填参数 required=true；drills.target 与 params 键
         在目标条目中存在；条件字段覆盖的筛选不入 params；title/note 简体中文；不写 table/* 路径
    acceptance:
      - "四个分类文件条目数分别为 20/44/60/31（总计 155），id 全局唯一且与 tech-design §6.1–§6.4 表格逐一对应"
      - "目录不含任何写接口（save/delete/insert/update/add/remove/enable/disable 语义）、不含 getAuthList、不含 /api/ec/dev/table/*"
      - "每个 drills[].target 在目录中存在；每条映射的目标参数键存在于目标条目 params；同一 target 在同一条目内不重复"
      - "每个 condition_item 指向存在且 pipeline=Conditions 的条目；appidForAppname 使用 default_from=\"appid\" 且 appid 在前"
      - "WeaTable 条目 EntryKey 与 tech-design §6 标注一致；Parameters/headers 与 har-modeling-api-catalog.md 路径一致"
      - "所有 title/note/label 为简体中文；catalog.rs 提供 all_items/find/items_in/count（全量编译属集成门禁）"

  - id: PT-03
    title: e9-core 解析与通用执行器（parse.rs/exec.rs）+ 脱敏 HAR fixture 素材（fixtures-source.md）
    files_whitelist:
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/query/parse.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-core/src/query/exec.rs"
      - "E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/03-code/fixtures-source.md"
    pseudocode: |
      1. parse.rs：实现 §5.4 全部纯函数：parse_entry_key（四形态，缺 key 时 failure_message→QueryFailed 否则 UnexpectedResponse）、
         failure_message、parse_table_data（columns 过滤 display=false/hide/randomField*；空则 hint+行键；纯值+span 剥标签；
         敏感列 MASK；raw=mask_value(row)）、parse_wea_table（counts.count→total；pageSize 字符串→u32）、parse_rows（非数组回退
         Detail）、parse_app_tree（appList[].childs[] 展平并合并 appid 到 raw）、parse_tabs、parse_detail（顶层键值+对象展开一层）、
         parse_conditions（顶层或 data 下找 conditioninfo/formField/condition/conditions；kind 映射；options）、
         conditions_to_table、to_table 管线分派、strip_html（去标签+常见实体还原）
      2. exec.rs：build_filters（fixed 优先不可覆盖→params 用户值>default/default_from→额外筛选；必填为空→MissingParam(label)）；
         query_path_with_random（GET 追加 __random__ 并用 url::form_urlencoded 编码，返回带 '?' 的路径）；
         execute_conditions（请求条件条目；必填缺失→Ok(vec![])）；resolve_drill_params（row:a|b 依次取值 / param:k / const:v）；
         execute 按 §5.6 伪代码实现（首查条件→build_filters→WeaTable 两段式或单请求→parse→QueryOutcome；
         counts 非 401 失败降级 total=None；raw 一律 mask_value；日志仅 item id/page/错误变体）
      3. request_json：GET 用 client.get_json_with_referer(&path, QUERY_REFERER)；POST 用 client.post_json_with_referer(
         item.path, &params_refs, QUERY_REFERER)；now_millis 用 SystemTime
      4. 边界：page=max(page,1)；非 WeaTable 翻页请求仍只返回首页数据；空 columns/rows 回退 parse_detail；
         conditions 优先响应内嵌，其次预取；不 panic、不记录 body/Cookie/表单值
      5. fixtures-source.md：从脱敏 HAR 样本整理 TASK-04 所需素材（标注来源条目编号、用途、预期 columns/rows/total/mask）：
         条件元数据（formField #16、conditioninfo #120、condition #864、LDAP data.condition #878）、WeaTable datas(#22/#125/#528 最小列)、
         counts、入口 key 四形态（#17/#527/#910/#877）、InlineTable（#285 或 #109）、Rows（modeList #374 / formList #524）、
         AppTree(#329)、Tabs(#121/#258/#130)、Detail(#172 xml)、失败 status 构造样本；全部不含真实密码/Cookie/敏感值
    acceptance:
      - "parse.rs 公开函数与 tech-design §5.4 签名一致；无 I/O、无 panic 路径（类型不符走默认值/空 TableData）"
      - "columns 过滤 display=false/hide=true/randomField*；ByPage 最小 columns 用 hint 建列；span HTML 被剥离且不原样输出标签"
      - "parse_conditions 覆盖 conditioninfo/formField/condition/conditions 及 data 下嵌套；kind 映射 INPUT/SELECT*/BROWSER/Other"
      - "build_filters：fixed 不被用户筛选覆盖；default_from 生效；必填缺失→MissingParam(label)；额外筛选透传"
      - "execute：WeaTable 请求顺序为 入口→datas(dataKey,current,sortParams,pageSize)→counts(dataKey)；data_key 复用跳过入口；401/403/非 JSON/网络错误透传既有 E9Error；未知 key→UnexpectedResponse；status 失败→QueryFailed"
      - "resolve_drill_params 支持 row:a|b 候选顺序 / param:k / const:v；输出仅含命中项"
      - "raw 与 TableRow.raw、敏感单元格均经掩码；日志不含 body/Cookie/表单值"
      - "fixtures-source.md 非空，覆盖上述 8 类样本且每项标来源与预期结果，无真实凭证/Cookie/敏感明文"
      - "全量 cargo check/test 属集成门禁，由 developer 合并后统一执行"

  - id: PT-04
    title: e9-app 查询工作台状态机与桥接：QueryWorkbenchState + RootView 查询处理器 + 会话/登出/切换重置挂钩
    files_whitelist:
      - "E:/WorkSpace/Rust/e9-info/crates/e9-app/src/main.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-app/src/app_state.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-app/src/query_state.rs"
    pseudocode: |
      1. main.rs：加 `mod query_state;`；query_state.rs 按 tech-design §5.7 定义 QueryView、ParamInput、QueryBackEntry、
         QueryWorkbenchState（字段名/类型逐字一致）+ new/reset_all/reset_result/toggle_category/set_param_inputs/
         apply_conditions/sync_pending_inputs/collect_filters/selected_row_value/total_pages/has_next_page
      2. set_param_inputs：Select 型按 spec.choices 建 options，value=预填值或选中/默认项；Text/Number/Browser 用
         cx.new(|cx| InputState::new(window,cx).placeholder(label).default_value(value)) 建 input；保存 default 供重置
      3. sync_pending_inputs：合并 pending_conditions 到 params（同 key 更新 label/kind/options，Select↔Text 切换时丢弃/创建
         input；新 key 追加；Select 初值=选中项 key 或 ""）；清空 pending
      4. app_state.rs：RootView 加 pub query: QueryWorkbenchState（new() 初始化）；实现 §5.8 全部 pub 处理器：
         on_query_open_account/select_category/item_select/select_value/submit/reset/page/page_size/select_row/
         toggle_raw_json/close_json/drill/back；内部 open_query_item / run_query / apply_query_outcome 按 §5.8 语义
      5. run_query：busy 检查→mark loading；run_env_core 闭包内 session None 或 account None→Err(SessionExpired)，
         否则 query::execute(&session.engine.client, &ExecuteRequest{..})；on_done：Ok 校验 active_item 后写入结果、
         非空 conditions→apply_conditions；Err(SessionExpired)→start_session_expired(env_id,cx)；其他→query.error=文案
      6. 重置挂钩：start_startup、on_env_switch、on_logout Ok、start_submit Ok、start_session_expired on_done、
         on_delete_confirm 活动环境分支调用 query.reset_all()；Render::render 开头调用 query.sync_pending_inputs(window,cx)
      7. drill/back：on_query_drill 取 active item+selected_row.raw，drill 按 target 查找→resolve_drill_params(row,
         last_filters)→压 back_stack→open_query_item；on_query_back 弹栈恢复 item+filters 并 breadcrumb.pop()
    acceptance:
      - "query_state.rs 类型/字段/方法与 tech-design §5.7 一致；RootView 新增 pub query: QueryWorkbenchState 且默认 QueryView::Account"
      - "§5.8 列表中的 13 个 pub 处理器全部存在且签名一致，UI 可按契约调用"
      - "所有查询经 run_env_core 后台执行；busy 时设置 Busy 中文提示且不发请求；查询结果应用前校验 active_item（防旧响应覆盖）"
      - "work 闭包 session 缺失/account 为空返回 SessionExpired；结果 SessionExpired 调用现有 start_session_expired 回登录态"
      - "on_query_submit 收集输入→page=1、data_key=None；on_query_page 复用 last_filters+data_key；on_query_page_size 重新首查；on_query_reset 重置输入后重新提交"
      - "钻取映射经 e9_core::query::resolve_drill_params；back_stack/breadcrumb 维护正确；on_query_drill 找不到 target 时忽略"
      - "start_startup/on_env_switch/on_logout Ok/start_submit Ok/start_session_expired/on_delete_confirm 均调用 query.reset_all()"
      - "Render::render 调用 sync_pending_inputs；不触碰既有登录/环境/会话/TLS 逻辑；无新增 crate 依赖"

  - id: PT-05
    title: e9-app 查询界面：主界面侧边栏分类导航 + 查询工作台（筛选/动态表格/分页/钻取/JSON 详情面板）
    files_whitelist:
      - "E:/WorkSpace/Rust/e9-info/crates/e9-app/src/ui/mod.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-app/src/ui/main_view.rs"
      - "E:/WorkSpace/Rust/e9-info/crates/e9-app/src/ui/query_view.rs"
    pseudocode: |
      1. ui/mod.rs：pub mod query_view;（保留既有 pub mod dialogs/env_view/login_view/main_view 与 field/info_row/overlay 等辅助）
      2. main_view.rs render：外层 flex_row；侧边栏 220px（标题「E9 信息查询」+ 环境/账号行 + 可滚动导航区 id("main-sidebar-scroll")
         + 底部退出登录按钮）；导航区含「账号信息」+ Category::ALL 分类头（on_query_select_category）与展开后的
         e9_core::query::items_in(cat) 条目行（选中高亮 on_query_item_select(id, window, cx)）
      3. main_view.rs 内容区：顶部保留 keyring_banner 与 login_form.error 横幅；QueryView::Account → 现有账号卡片 + 退出登录
         （保留原逻辑）；QueryView::Query → ui::query_view::render(root, cx)；账号缺失兜底「返回登录」
      4. query_view.rs render：头部（breadcrumb.join(" › ") + 返回上级按钮 + item.note）；筛选区（Select 渲染紧凑选项按钮组
         on_query_select_value；其他渲染 Input::new(input)，宽 180；「查询」loading=root.query.loading||root.active_busy()，「重置」）；
         错误 Alert + 加载文本
      5. query_view.rs 表格：横向滚动容器 id("query-table-scroll")，列宽 cell_width(240/180/140px)，单元格文本按字符截断 80+「…」，
         表头固定 + 行区 id("query-table-body") 纵向滚动；行点击 on_query_select_row；选中行 bg(muted)；空态「未查询到数据。」；
         分页条：共 N 条 · 第 x/y 页、上一页/下一页（disabled 用 has_next_page/can_page）、每页 10/20/50/100（on_query_page_size）、
         「原始 JSON」（on_query_toggle_raw_json）
      6. query_view.rs JSON 面板（show_json）：宽 380px 右侧栏；标题按 json_is_row 区分「选中行详情」/「原始 JSON」+ 关闭按钮；
         选中行时渲染 item.drills 按钮（on_query_drill(target, window, cx)）；pretty JSON 逐行渲染最多 2000 行并提示截断；
         容器 id("query-json-scroll") 纵向滚动
      7. 仅使用 gpui-kit 既有组件（button/input/alert/div、ScrollableElement/Disableable trait）；全部文案简体中文；
         move 闭包捕获 String/usize/'static；不引入新 crate，不改 Cargo.toml
    acceptance:
      - "main_view 侧边栏含「账号信息」+ 四分类标题（系统与角色/流程管理/建模引擎/集成中心）+ 展开/收起条目列表 + 退出登录；点击条目触发 on_query_item_select"
      - "query_view 渲染筛选（INPUT 输入框、SELECT 选项按钮组、必填标注 *）、查询/重置按钮、加载与错误中文提示"
      - "动态表格：列头取 columns.title、单元格取 row.cells、横向滚动、长文本截断、行点击选中高亮、空态提示"
      - "分页条：总数/页码、上一页/下一页（按 page/page_size/has_next_page 禁用）、每页 10/20/50/100 切换、原始 JSON 按钮"
      - "行选中后 JSON 面板显示选中行 raw（已掩码）与钻取按钮；原始 JSON 按钮显示整包 raw_json；面板可关闭、可滚动、2000 行截断提示"
      - "全部界面文案为简体中文；仅通过 RootView/QueryWorkbenchState 已定义字段与方法交互（与 tech-design §5.7–§5.9 一致）"
      - "不新增 crate 依赖；账号卡片/退出登录/钥匙串横幅/登录错误横幅保留；全量编译属集成门禁"

  - id: PT-06
    title: 文档产物：接入接口 API 文档（api-docs.md）+ 真实环境人工 E2E 清单草稿 + README 查询工作台说明
    files_whitelist:
      - "E:/WorkSpace/Rust/e9-info/README.md"
      - "E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/03-code/api-docs.md"
      - "E:/WorkSpace/Rust/e9-info/artifacts/e9-info-query-v1/03-code/e2e-checklist-draft.md"
    pseudocode: |
      1. api-docs.md 通用约定：认证=登录会话 Cookie（自动携带）；请求头 X-Requested-With/Referer(/wui/engine.html)/Origin/
         POST 表单 Content-Type；GET __random__ 规则；WeaTable 两段式（入口 key 形态、table/datas 与 table/counts 表单/响应字段/
         分页）；条件元数据结构；错误码映射表（E9Error 全部相关变体与中文提示）；敏感键掩码规则；只读边界与排除清单
      2. api-docs.md 分类接口清单：按 tech-design §六 四表逐条写出 155 条（id/名称/方法/路由/固定参数/可填参数含必填与默认/管线/
         条件来源/请求与响应示例/钻取关系）；标注示例中的请求参数为占位值，不含真实凭证
      3. api-docs.md 末尾附「与目录一致性」：条目总数 155（20/44/60/31）及 id 列表
      4. e2e-checklist-draft.md：覆盖需求 §6 验收 1-7：登录后侧边栏导航与各分类查询（角色列表/筛选/分页/钻取权限与成员；流程类型；
         流程路径筛选/分页/节点列表/前后附加操作/Action 表单/表单字段表结构/流程图 XML；建模应用→模块/表单表结构/查询列表/
         浏览按钮；集成中心数据源/调度/接口注册/数据展示/待办）；空态/403/401 回登录/超时错误；只读与日志/掩码检查；
         每项标「人工门禁」或「单测覆盖」+ 凭证运行时输入规则
      5. README.md：新增「查询工作台（v2）」章节：四类查询能力、只读边界、目录结构与命令（cargo run -p e9-app / cargo test -p e9-core /
         cargo clippy --workspace -- -D warnings / cargo build --release）、已知限制（Referer 与 menuIds 服务器相关性、真实 E2E 为人工门禁）
      6. 文档只写 03-code/（*-draft.md 与 api-docs.md），不写 04-e2e/ 或 05-knowledge/
    acceptance:
      - "api-docs.md 存在且非空"
      - "api-docs.md 覆盖 tech-design §六 全部 155 条条目：方法与路由、固定/可填参数（必填与默认）、管线、响应要点、鉴权方式、错误码说明齐全"
      - "api-docs.md 含通用约定（会话 Cookie、请求头、__random__、WeaTable 两段式、条件元数据、掩码规则）与错误映射表及排除清单"
      - "api-docs.md 文档中接口路径与路由与 tech-design §六 / har-modeling-api-catalog.md 一致；不含任何写接口或 getAuthList"
      - "e2e-checklist-draft.md 覆盖需求 §6 验收 1-7，逐项标注人工门禁/单测归属与凭证处理规则"
      - "README.md 新增查询工作台章节，命令与已实现能力描述准确，无新增未声明的写操作"
      - "产物仅落 03-code/ 与 README.md，未写入 04-e2e/ 或 05-knowledge/"
```

## 需求 §6 验收覆盖映射

| §6 验收项 | 承接 PT（实现） | 验证方式 |
|-----------|----------------|----------|
| 1 登录后分类导航 + 任一查询条目动态表格/空态/错误 | PT-02/03/04/05 | TASK-04 解析/状态单测 + E2E 清单 #1 |
| 2 系统角色：列表筛选总数、详情/功能权限/机构权限/成员 | PT-02/03/04/05（+PT-06 文档） | E2E 清单 #2 + 目录/钻取单测 |
| 3 流程：类型、路径（筛选/分页）、路径树/节点、前后附加操作与 Action、表单字段（表结构）、公共选择项、XML/基础信息 | PT-02/03/04/05 | E2E 清单 #3 + 解析/目录单测 |
| 4 建模：应用→模块/详情、表单→子表/字段分页/索引、查询列表→详情/快捷搜索/字段分页、浏览按钮→详情/列表项/字段分页 | PT-02/03/04/05 | E2E 清单 #4 + 解析/目录单测 |
| 5 只读保证：无写接口路径；敏感键掩码；日志无 body/Cookie | PT-01/03/05 | 目录单测（白名单）+ 掩码单测 + CODE-REVIEW + E2E 清单 #5 |
| 6 会话复用；401 触发会话失效并回登录 | PT-01/03/04 | 执行器 mock 单测（401）+ E2E 清单 #6 |
| 7 测试与质量：cargo test -p e9-core / clippy -D warnings / build --release；新增解析/目录/表格单测；人工 E2E 清单 | 全部 PT + TASK-04 | 集成门禁 + TASK-04 报告 + E2E 清单 #7 |

## 自检结果（architect Step 5.3）

- **Step A**：6 个 PT 的 `files_whitelist` 共 23 条绝对路径，全局互斥（无重复）：PT-01=6、PT-02=5、PT-03=3、PT-04=3、PT-05=3、PT-06=3（README + api-docs.md + e2e-checklist-draft.md）。
- **Step B**：PT 数量 6 ≤ max_parallel_sub_developers（默认 6）。
- **Step C**：各 PT 的 `pseudocode` 均 ≥ 5 行（脚本实测行数：PT-01 15 / PT-02 14 / PT-03 19 / PT-04 17 / PT-05 18 / PT-06 13）；YAML 经 `yaml.safe_load` 解析通过。
- **Step D**：技术方案涉及接入远程 HTTP 接口 → `parallel_tasks` 末尾含 PT-06（API 文档），其 acceptance 含「api-docs.md 存在且非空」及路由/参数/响应/鉴权/错误码完整性要求。
- **Step E**：TASK-03 各 PT 的 artifact 白名单未指向 `04-e2e/` 或 `05-knowledge/`；素材仅 `03-code/fixtures-source.md`、`03-code/api-docs.md`、`03-code/e2e-checklist-draft.md`；测试文件未放入 TASK-03 白名单。
