---
task_id: e9-info-query-v1
stage: TASK-04
author: 测试工程师
date: 2026-12-25
run_mode: manual
---

# 新增用例清单：e9-info-query-v1（TASK-04）

依据：`02-design/tech-design.md` §九、`02-design/execution-plan.md`（PT-01~PT-06 acceptance）、`03-code/fixtures-source.md`、`03-code/review-report.md`（CR-001 回归 / 遗留 P2）、`03-code/e2e-checklist-draft.md`。

## 1. 文件清单与统计

| 文件（绝对路径） | 操作 | 类型 | 新增测试数 |
|------------------|------|------|-----------|
| `E:/WorkSpace/Rust/e9-info/crates/e9-core/tests/query_catalog.rs` | 新增 | e9-core 集成测试（纯静态数据，无 I/O） | 15 |
| `E:/WorkSpace/Rust/e9-info/crates/e9-core/tests/query_parse.rs` | 新增 | e9-core 集成测试（纯函数，脱敏 fixture） | 43 |
| `E:/WorkSpace/Rust/e9-info/crates/e9-core/tests/query_exec.rs` | 新增 | e9-core 集成测试（本地 mock HTTP，`tests/common`） | 24 |
| `E:/WorkSpace/Rust/e9-info/crates/e9-app/src/app_state_tests.rs` | 修改（追加 9 个 `#[test]`，原 6 个保持不变） | e9-app 单元测试（纯状态，无 GPUI Window/App） | 9 |
| **合计** | — | — | **91** |

- 未新增/修改：任何生产源码（`src/**.rs` 非测试部分）、`Cargo.toml`、`Cargo.lock`、`tests/common/mod.rs`、`tests/fixtures/`、既有测试文件中的既有用例。
- 未新增依赖、未新增测试目录或 runner；沿用 `crates/e9-core/tests/<feature>.rs` + `mod common;` 与 e9-app `app_state_tests.rs` 约定。
- 测试数据：全部取自 `03-code/fixtures-source.md` 的脱敏/构造样本（占位值 `示例*`、`DEMO-*`），不含真实 Cookie/密码/人员/单位信息。

## 2. 场景覆盖矩阵

> 结果列为本次真实执行结果（`cargo test --workspace`，2026-12-25）：全部 `passed`。

### 2.1 目录单测 `query_catalog.rs`（15）

| # | 场景 / 断言 | 依据 | 测试函数 | 结果 |
|---|-------------|------|----------|------|
| C-01 | 155 条；分类计数 20 / 44 / 60 / 31 | tech-design §6 / §九 | `catalog_counts_match_design_155_and_breakdown` | passed |
| C-02 | 顺序固定 System → Workflow → Cube → Integration（分类连续） | §5.5 | `catalog_is_grouped_system_workflow_cube_integration` | passed |
| C-03 | id 全局唯一（155）、小写点分、分类前缀 `sys./wf./cube./int.` | §5.5 | `ids_are_unique_lowercase_dotted_and_prefixed_by_category` | passed |
| C-04 | `find(id)` 命中全部 155 条且字段一致；未知/空/大小写不符 → `None` | §5.5 | `find_resolves_every_catalog_item_and_misses_unknown` | passed |
| C-05 | `items_in(cat)` 仅本分类且保持 all_items 相对顺序；合计 = 155 | §5.5 | `items_in_filters_by_category_in_catalog_order` | passed |
| C-06 | 路径形状：`/api/` 开头、无 `?`、无空白、不以 `/` 结尾、无 `://` 或 `//`；方法仅 Get/Post | §5.5 | `paths_have_api_shape_without_query_or_whitespace` | passed |
| C-07 | 无写接口：§6.5 排除清单 3 条不在目录；无 `getAuthList` 字面；无 `/api/ec/dev/table/*` 路径；含 add/save/delete/insert/update/remove/enable/disable 字面的路径仅 7 条已知只读 `get*` 白名单（与白名单集合完全相等） | §七、change-report §六 | `catalog_excludes_write_endpoints_forbidden_and_table_paths` | passed |
| C-08 | 77 项钻取：target 存在、非自身、同条目不重复；目标参数键存在于目标 `params`/`fixed`；`row:` 候选非空、`param:` 来源在本条目 `params`/`fixed`、`const:` 允许空串、前缀非法即失败 | §5.5、§6 | `drills_reference_existing_targets_and_params` | passed |
| C-09 | 19 处 `condition_item` 指向存在且 pipeline=Conditions 的条目；所有者均为 WeaTable；非自身 | §5.5 | `condition_items_exist_and_use_conditions_pipeline` | passed |
| C-10 | 9 处 `default_from=Some("appid")` 父键在同条目 params 且位于子参数之前；不与 default 同用 | §5.5、PT-02 | `default_from_parents_exist_in_params_and_precede_child` | passed |
| C-11 | `fixed` 与 `params` 键不冲突、各不重复、fixed 值非空、param label 非空 | §5.5 | `fixed_and_params_keys_do_not_conflict_and_are_unique` | passed |
| C-12 | Select 参数 choices 非空、无重复、label 非空、default 必落在 choices；`cube.mode.defaultval.operation` 默认 `fieldList` 且保留 HAR 拼写 `defualtValList` | §5.5、§6.3 | `select_params_have_valid_choices_and_defaults` | passed |
| C-13 | title/note 非空且含中文；columns_hint 键非空、标题含中文；钻取 label 含中文、目标非空、映射非空 | PT-02 | `titles_notes_and_hint_labels_are_nonempty_chinese` | passed |
| C-14 | WeaTable 31 条；EntryKey 分布 TopSessionkey 22 / TopDataKeyString 1 / TypedDatasString 5 / NestedDataSessionkey 3；关键条目 EntryKey 与 4 处 ByPage `columns_hint` 键顺序 | §6、§2.3 | `weatable_entry_keys_and_columns_hints_match_design` | passed |
| C-15 | 30 个关键条目方法/路径对照 `analysis/har-modeling-api-catalog.md`；管线/Tabs/Detail/InlineTable/AppTree/Rows 抽查；`wf.path.list` 19 钻取、`cube.mode.list` 12 钻取、`wf.node.list` 5、`cube.app.list` 8、`cube.form.list` 4；fixed 常量值 | §6.1–§6.4、HAR 目录 | `key_entries_match_har_catalog` | passed |

### 2.2 解析单测 `query_parse.rs`（43）

| # | 场景 / 断言 | 依据 / 样本 | 测试函数 | 结果 |
|---|-------------|-------------|----------|------|
| P-01 | `is_sensitive_key` 命中 7 片段（password/passwd/secret/token/authorization/cookie/privatekey，含大小写/子串如 `tokenType`、`passwordPolicyDesc`）与 `pwd` 结尾；不命中 `pwdFlag`/`description`/`username` 等 | §5.3、api-docs §1.7（CR-002 修正后） | `is_sensitive_key_matches_fragments_and_pwd_suffix` | passed |
| P-02 | `mask_value` 递归对象/数组；敏感键 null 保持 null；返回新 Value 不改入参；顶层数组 | §5.3 | `mask_value_recurses_objects_arrays_and_preserves_null` | passed |
| P-03 | `mask_text` 敏感键 → `******`、其余原样；`MASK == "******"` | §5.3 | `mask_text_masks_sensitive_keys_only` | passed |
| P-04 | `parse_entry_key` 四形态（#17 TopSessionkey / #527 TypedDatasString / #910 TopDataKeyString / #877 NestedDataSessionkey） | §4 | `parse_entry_key_supports_four_forms` | passed |
| P-05 | TypedDatasString 与 TopDataKeyString 对 `datas` 字符串可互换（不校验 type） | §4 说明 | `parse_entry_key_datas_string_forms_are_interchangeable` | passed |
| P-06 | 缺失/非法 key（数值 datas、`{}`、空 data、空串/空白 sessionkey、非字符串）→ `UnexpectedResponse` | §4 构造样本 | `parse_entry_key_missing_or_blank_key_is_unexpected_response` | passed |
| P-07 | `status` 失败 → `QueryFailed{msg}`，Display `查询失败：…`；成功响应正常取 key | §4、§10 | `parse_entry_key_failure_status_maps_to_query_failed` | passed |
| P-08 | `failure_message` 12 组构造样本（`"0"`/0/false/`"false"`、msg/message/errorMsg/嵌套 data、空 msg/成功/无 status/纯空白 → None）；200 字符按字符截断；`data.status` 回退 | §10 | `failure_message_covers_status_variants_and_msg_fields` | passed |
| P-09 | #22 WeaTable 列过滤（display=false/hide/randomField*）、title、纯值优先、空串回退 `result1span` 剥 HTML、raw 掩码、pageSize 字符串 | §2.1 | `parse_table_data_filters_hidden_and_random_columns_and_falls_back_to_span` | passed |
| P-10 | `display:false`（布尔）、`hide:true`（布尔）、`hide:"true"`（字符串）、`randomField*` 独立过滤 | §5.4 | `parse_table_data_filters_display_false_and_hide_independently` | passed |
| P-11 | #109 空 title 回退 dataIndex、重复 `dataIndex:id` 不去重、数字标量转字符串 | §5.2 | `parse_table_data_empty_title_falls_back_to_data_index_and_keeps_duplicate_keys` | passed |
| P-12 | #285 InlineTable 空 title 回退、缺键空串、行内嵌套 `com` 不影响取列、raw 保留 | §5.1 | `parse_table_data_inline_285_uses_data_index_when_title_blank` | passed |
| P-13 | #125 隐藏列 + 4 个 randomField 排除；`randomField0/randomFieldId/formId` 保留在 raw；total/pageSize | §2.2 | `parse_wea_table_125_excludes_hidden_and_random_field_columns` | passed |
| P-14 | #528 仅随机列 → `columns_hint` 前 8 列 + 首行其余 19 非辅助标量键（共 27 列）；count 回退 35；pageSize 50 | §2.3 | `parse_wea_table_528_single_random_column_falls_back_to_columns_hint` | passed |
| P-15 | `total` 数字/字符串/0；counts None/null/无 count/status:false → 回退 `datas.count`/`datas.total`；非法 count → None；空响应空表 | §3 | `parse_wea_table_total_supports_string_and_fallback_sources` | passed |
| P-16 | #374 `Rows("modeList")` 首行建列（7 列、标题=键名）、2 行、raw | §6.1 | `parse_rows_mode_list_374_builds_columns_from_first_row` | passed |
| P-17 | #524 `Rows("formList")` 7 列 1 行；`Rows("")` 取 `datas` | §6.2 | `parse_rows_form_list_524_and_empty_key_uses_datas` | passed |
| P-18 | `Rows` 非数组/缺失 → `parse_detail`（field/value） | §6.2 回退 | `parse_rows_non_array_falls_back_to_detail` | passed |
| P-19 | #329 AppTree 展平：3 child + 1 自身行；childB 无 id 用 key、childC 无 id/key 用父 appid + domid；raw 合并 `appid`/补 `key` | §7 | `parse_app_tree_flattens_childs_and_merges_appid_into_raw` | passed |
| P-20 | 无 `appList` → 空 TableData | §7 | `parse_app_tree_without_app_list_returns_empty_table` | passed |
| P-21 | #121 Tabs 读 `datas`；列 title→名称 + 其余标量键；bool→"true" | §8.1 | `parse_tabs_121_reads_datas_array` | passed |
| P-22 | #258 Tabs（字段赋值 / 外部接口） | §8.2 | `parse_tabs_258_reads_node_addin_tabs` | passed |
| P-23 | #130 `tabs` 优先、`subTabs` 数组跳过（3 列 2 行）、raw 保留 subTabs | §8.3 | `parse_tabs_130_prefers_tabs_array_and_skips_nested_arrays` | passed |
| P-24 | `mainListTabNames` 对象数组；元素为字符串 → 仅「名称」列 | §8.3 | `parse_tabs_main_list_tab_names_object_and_string_elements` | passed |
| P-25 | 无数组 → 空表；`to_table(Tabs)` 回退 Detail；空数组仍保留 title 列 | §8.3 | `parse_tabs_without_array_returns_empty_and_to_table_falls_back_to_detail` | passed |
| P-26 | #172 Detail：field/value 列、3 行、bool→"true"、xml 单元格=原文、raw 保留、total/page_size None | §9 | `parse_detail_172_xml_truncates_cell_to_200_chars_and_keeps_full_raw` | passed |
| P-27 | 长字符串 >200 字符：单元格截断 200 字符（按字符），raw 保留完整 | §9 | `parse_detail_truncates_long_values_but_raw_keeps_full_string` | passed |
| P-28 | Detail 对象展开一层（name/password 掩码/nested 紧凑 JSON）、顶层数组、空对象；raw 与单元格无明文 | §9 | `parse_detail_expands_object_arrays_and_masks_sensitive_keys` | passed |
| P-29 | Detail 标量（数字/布尔/null 空串/敏感键值掩码） | §5.4 | `parse_detail_null_and_scalar_cells` | passed |
| P-30 | `to_table` 管线分派与兜底：`wf.path.tabs`=Detail；Tabs #121；AppTree 空→由 exec 回退；Rows 非数组→Detail；InlineTable 无 columns/datas→Detail；InlineTable 正常；Rows 正常 | §5.4 `to_table` | `to_table_dispatches_by_pipeline_and_falls_back_to_detail` | passed |
| P-31 | #16 formField：1 组 title=查询条件；6 字段 label/key/kind 顺序；SELECT 3 选项；其他无选项 | §1.1 | `parse_conditions_form_field_16_maps_kinds_and_options` | passed |
| P-32 | `conditions_to_table`：5 列标题、6 行文本（文本输入/浏览按钮/下拉选择）、options 文本 `=全部; 0=赋权角色; 1=分权角色`、raw 结构 | §1.1 | `conditions_to_table_renders_kind_and_options_text` | passed |
| P-33 | #120 conditioninfo：无 title → None；4 字段；SELECT 5 选项首个 selected=true；分组列为空串；raw.group=null | §1.2 | `parse_conditions_conditioninfo_120_has_no_group_title_and_preset_selection` | passed |
| P-34 | #864 顶层 `condition`：title=搜索条件、4 字段、3 个 SELECT 各 3 选项 | §1.3 | `parse_conditions_top_level_condition_864` | passed |
| P-35 | #878 `data.condition` 嵌套：3 字段；缺 selected → false；无 visible 不跳过；label 有值不回退 domkey | §1.4 | `parse_conditions_nested_data_condition_878` | passed |
| P-36 | 构造边界：hide:true / belong:MOBILE 跳过；label 空回退 domkey；domkey 空 → 未命名；SELECT_LINKAGE→Select + visible:false 跳过 + showname 空回退 key；DATEPICKER→Other；单字段组；无字段组跳过；共 5 行 | §1.5 | `parse_conditions_boundary_constructed_filters_and_fallbacks` | passed |
| P-37 | 载体优先级：顶层优于 `data`；顶层空数组回退 `data.condition`；`conditions` 键；无元数据/非法类型 → 空 | §5.4 | `parse_conditions_carrier_priority_and_conditions_key` | passed |
| P-38 | `to_table(Conditions)`：条件字段表；无元数据回退 Detail | §5.4 | `to_table_conditions_pipeline_uses_conditions_table_and_falls_back_to_detail` | passed |
| P-39 | options 文本按字符截断 120；raw options 保留全部 30 项 | §1.3 备注 | `conditions_to_table_truncates_options_text_to_120_chars` | passed |
| P-40 | `strip_html`：`<a>` 剥离、6 种实体还原、单遍不二次解码、`a < b` 保留、未知实体保留、`<!DOCTYPE>`/`<?xml?>`、纯文本、未闭合标签 | §5.4 | `strip_html_removes_tags_and_decodes_entities` | passed |
| P-41 | **CR-001 回归**：列值为嵌套对象（`{nested:{password,token}}`、`{secret,items:[{accessToken}]}`）→ 单元格含 `******` 无明文，`row.raw` 无明文 | CR-001、§7.3 | `cr001_nested_json_cells_are_masked_without_plaintext` | passed |
| P-42 | **CR-001 回归**：Detail 二级对象、顶层数组、对象展开一级后子值为对象 → 单元格与 raw 均无明文；含掩码 | CR-001 | `cr001_detail_second_level_object_and_top_level_array_are_masked` | passed |
| P-43 | **CR-001 回归**：`parse_rows` hint 嵌套 `pwd`、`parse_tabs` 嵌套 `secret`、整包 `mask_value` → 无明文 | CR-001 | `cr001_rows_hint_and_tabs_nested_sensitive_values_are_masked` | passed |

### 2.3 执行单测 `query_exec.rs`（24，本地 mock HTTP）

| # | 场景 / 断言 | 依据 | 测试函数 | 结果 |
|---|-------------|------|----------|------|
| E-01 | `build_filters`：fixed 不可覆盖（`menuIds=999` 无效、不重复）；default 被用户值覆盖；额外筛选透传/空值跳过 | §11.1 | `build_filters_fixed_is_not_overridable_and_defaults_apply` | passed |
| E-02 | `build_filters`：`appidForAppname` default_from ← appid；用户值 trim；显式用户值优先；重复用户键首键优先；非必填空省略 | §11.1 | `build_filters_default_from_appid_and_extra_passthrough` | passed |
| E-03 | `build_filters`：必填缺失/纯空白 → `MissingParam(label)`（应用 ID / 工作流 ID），Display 正确；`wf.path.xml` fixed+required；`wf.form.tabs` isBill 默认 1；`wf.form.select.items` fixed 3 项在前 | §11.1 | `build_filters_missing_required_returns_missing_param_with_label` | passed |
| E-04 | `query_path_with_random`：GET 无 query → `?__random__=ms`；已有 query → `&__random__=ms`；POST 原样；`?`/`&` 结尾不补分隔符 | §11.2 | `query_path_with_random_appends_millis_only_for_get` | passed |
| E-05 | `resolve_drill_params`：row/param/const 顺序输出；const 空串输出；数字/布尔转串；`row:a\|b` 首非空（空白跳过）；无命中仅 const；param 空/缺失不输出；未知前缀跳过；目录实际钻取 5 组（`wf.path.list→wf.node.list`、`wf.path.list→wf.form.fields`、AppTree raw→`cube.mode.list`、`cube.mode.list→cube.mode.info`、`wf.node.list→wf.node.pre.addin`） | §11.3 | `resolve_drill_params_supports_row_candidates_param_and_const_in_order` | passed |
| E-06 | WeaTable 首查请求顺序 = 条件预取 → 入口 → `table/datas` → `table/counts`；datas 表单 `dataKey/current=1/sortParams=[]/pageSize=20`；counts 表单仅 `dataKey`；入口表单条件字段透传；Referer + X-Requested-With；outcome（page/page_size=100/total=1463/data_key/columns/rows/raw 掩码/conditions 来自预取） | §11.4、§5.6 | `execute_wea_table_first_query_runs_condition_entry_datas_counts_in_order` | passed |
| E-07 | `data_key` 复用翻页：跳过条件预取与入口；`current=2`、`pageSize=50`；conditions 空；outcome page=2/page_size=50/total=1463 | §11.4 | `execute_wea_table_page_with_data_key_skips_entry_and_condition_prefetch` | passed |
| E-08 | `page=0` 按 1；响应无 pageSize → 请求值或默认 20；空白 `data_key` 视为缺失 → 重新入口；请求 page_size=10 生效 | §5.6 | `execute_wea_table_page_size_falls_back_to_request_or_default_and_page_zero_is_one` | passed |
| E-09 | counts 500 → 降级 `total=datas.count`；counts 非 JSON → 降级；无 count/total → `None`；不报错 | §11.4 | `execute_wea_table_counts_failure_degrades_to_datas_count_or_none` | passed |
| E-10 | counts 401 → `Err(SessionExpired)` 透传（不降级） | §11.4 | `execute_wea_table_counts_401_propagates_session_expired` | passed |
| E-11 | `condition_item=None` 的 WeaTable（公共选择项列表）：无预取请求；入口内嵌 `conditioninfo` 进入 `outcome.conditions`（Select 选项） | §11.4 | `execute_wea_table_embedded_conditions_are_used_without_prefetch` | passed |
| E-12 | 入口内嵌条件优先于预取条件（仍会预取一次） | §11.4 | `execute_wea_table_embedded_conditions_override_prefetched_conditions` | passed |
| E-13 | 条件预取返回 `status` 失败 → 忽略为空，首查继续成功 | §11.4 | `execute_condition_prefetch_query_failed_is_ignored` | passed |
| E-14 | 条件预取 401 → `SessionExpired` 透传（不请求入口）；500 → `HttpStatus(500)`；非 JSON → `InvalidJson` | §11.4、§5.6 | `execute_condition_prefetch_http_or_session_errors_propagate` | passed |
| E-15 | 入口 `status` 失败 → `QueryFailed`（Display `查询失败：…`，不请求 datas/counts）；入口缺 key → `UnexpectedResponse`；datas `status` 失败 → `QueryFailed`（不请求 counts）；入口 401 → `SessionExpired` | §10、§11.4 | `execute_wea_table_entry_failure_and_missing_key_errors` | passed |
| E-16 | datas 401/403/非 JSON/500 → `SessionExpired`/`NoPermission`/`InvalidJson`/`HttpStatus(500)`（401 不请求 counts） | §11.4 | `execute_wea_table_datas_errors_propagate` | passed |
| E-17 | 单请求 Rows（`cube.mode.list`）：GET 路径含 `appid=48&appidForAppname=48`、空格/中文编码（`示例 值`→`%E7%A4%BA%E4%BE%8B+%E5%80%BC`）、空参省略、`__random__` 为数字；Referer；outcome page=1/page_size=1/total=1/data_key=None/conditions 空/raw 掩码 | §11.2、§11.4 | `execute_single_get_rows_pipeline_encodes_query_and_outcome` | passed |
| E-18 | 必填缺失 → `MissingParam` 且**不发出任何请求** | §5.6 | `execute_single_missing_required_param_makes_no_request` | passed |
| E-19 | InlineTable POST（`wf.path.codeset`：表单 `workflowId`、无 query/`__random__`、Content-Type 表单）；InlineTable GET（`wf.form.select.items`：fixed 3 项 + `id` query、内嵌 conditioninfo → conditions、TEXTAREA→Other）；outcome total/page_size/data_key | §5.1、§5.2、§11.4 | `execute_single_inline_table_post_and_embedded_conditions` | passed |
| E-20 | AppTree（GET 带 `__random__`，空 `from` 省略；total=rows、page_size=rows、raw.appid）、Tabs（`wf.form.tabs`：POST 表单 `formId=1&isBill=1`）、Detail（`wf.path.xml`：POST 表单 fixed `backstageReadOnly=true` + `workflowId=7`，xml 保留完整 raw）、Conditions（`sys.role.cond`：条件字段表 + outcome.conditions） | §11.4、§6 | `execute_single_app_tree_tabs_detail_and_conditions_pipelines` | passed |
| E-21 | 未知结构（AppTree 无 appList）→ 回退 `parse_detail`（field/value，2 行，total=2，page_size=2） | §5.6 | `execute_single_unknown_structure_falls_back_to_detail` | passed |
| E-22 | 错误映射：401→`SessionExpired`、403→`NoPermission`、500→`HttpStatus(500)`、非 JSON→`InvalidJson`、连接失败→`Network`、超时→`Timeout` | §5.6、§九 | `execute_maps_http_401_403_500_invalid_json_network_and_timeout` | passed |
| E-23 | `execute_conditions`：正常解析（Referer 头）；必填缺失 → `Ok(vec![])` 且不发请求；`status` 失败 → `QueryFailed` | §5.6 | `execute_conditions_parses_metadata_and_tolerates_missing_required` | passed |
| E-24 | `get_json_with_referer` / `post_json_with_referer`：`/wui/engine.html` 与合法同源路径透传；绝对 URL / `//evil` / 无前导 `/` / 含 `://` 回退 `/wui/index.html` | §5.2、§七 | `referer_header_override_and_invalid_fallback` | passed |

### 2.4 应用状态单测 `app_state_tests.rs`（新增 9）

| # | 场景 / 断言 | 依据 | 测试函数 | 结果 |
|---|-------------|------|----------|------|
| A-01 | `QueryWorkbenchState::new()` 默认：Account 视图、page 1/page_size 20、其余空/关闭、`total_pages()==1`、`has_next_page()==false` | §5.7 | `query_workbench_state_new_has_documented_defaults` | passed |
| A-02 | `Default` 与 `new()` 一致 | §5.7（PT-04 偏差说明） | `query_workbench_state_default_matches_new` | passed |
| A-03 | `reset_all` 将全部字段恢复默认（登出/切换环境/会话失效/登录成功挂钩的纯逻辑载体） | §5.7/§5.8 | `query_workbench_state_reset_all_restores_defaults` | passed |
| A-04 | `reset_result` 仅清结果区（columns/rows/total/page=1/data_key/raw_json/selected_row/show_json/json_is_row/loading/status_text/error），保留 active_item/breadcrumb/back_stack/page_size/last_filters/expanded | §5.7 | `query_workbench_state_reset_result_clears_only_result_area` | passed |
| A-05 | `toggle_category` 展开/收起/重新展开追加末尾、不重复 | §5.7 | `query_workbench_state_toggle_category_expands_and_collapses` | passed |
| A-06 | `apply_conditions` 登记 `pending_conditions` 且重复登记为覆盖 | §5.7 | `query_workbench_state_apply_conditions_registers_pending_fields` | passed |
| A-07 | `total_pages`：total 未知 → `page.max(1)`；total 已知 → `ceil(total/page_size).max(1)`（0/1/20/21/1463/1018 边界）；page_size=0 不除零；极大 total 截断 `u32::MAX` | §5.7 | `query_workbench_state_total_pages_rules` | passed |
| A-08 | `has_next_page`：total 已知 → `page*page_size < total`（40/41/0/1 边界）；total 未知 → `rows.len() >= page_size`（0/19/20）；page_size=0 按 1 | §5.7 | `query_workbench_state_has_next_page_rules` | passed |
| A-09 | `selected_row_value`：未选中/越界/行清空 → None；命中返回已掩码 raw | §5.7、§7.3 | `query_workbench_state_selected_row_value_returns_masked_raw` | passed |

## 3. 运行前提

| 项 | 要求 |
|----|------|
| 工具链 | 仓库 `rust-toolchain.toml` 指定版本（workspace 已配置）；`cargo` 可用 |
| 网络 | 无需外网；`query_exec.rs` 仅在 `127.0.0.1:0` 绑定本地一次性 mock server（`tests/common::spawn`，Drop 即停） |
| 环境变量/凭证 | 无需任何环境变量、Token、Cookie、真实 E9 地址；样本为脱敏/构造数据 |
| 权限 | 需要允许本机绑定回环随机端口（mock HTTP） |
| 临时文件 | 无（不写临时目录；`query_catalog.rs`/`query_parse.rs` 纯内存） |
| 构建特性 | 同时支持 `cargo test -p e9-core`（serde_json `BTreeMap` 键序）与 `cargo test --workspace`（`preserve_order` 键序）；测试对推断列/Detail 行顺序按列键集合/字段名查找断言 |

执行命令：

```bash
cargo test -p e9-core --test query_catalog
cargo test -p e9-core --test query_parse
cargo test -p e9-core --test query_exec
cargo test -p e9-app
cargo test -p e9-core
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo check --workspace
cargo build --release --workspace
```

## 4. 未覆盖 / 手工范围

| 范围 | 状态 | 说明 / 见 |
|------|------|-----------|
| 真实 E9 环境端到端（登录后四类查询、401 回登录、403、日志/掩码人工核查、大响应性能、Referer/menuIds 服务器相关性） | not-run（人工门禁） | `04-e2e/test-report.md` §7（含运行步骤与剩余风险） |
| `collect_filters(&App)`、`set_param_inputs`、`sync_pending_inputs`、`on_query_*` 处理器、`query_view`/`main_view` 渲染 | not-run（不适用单测） | 需 GPUI `Window`/`App`/`Context` 运行时；`04-e2e/test-report.md` §8 |
| CR-003（JSON 面板渲染缓存）/ CR-005（条件字段合并无删除）/ CR-006（失败保留旧行） | 未新增自动化用例 | 遗留 P2；涉及 GPUI 渲染或 §5.7 结构契约变更 |
| `keyring_stress_probe`（`#[ignore]` 既有手工探针） | ignored（既有） | 非本次变更范围 |
| 安全扫描（日志不含 body/Cookie/表单值） | 代码检索（CODE-REVIEW 已完成）+ 人工日志核查（not-run） | `04-e2e/test-report.md` §7 |
