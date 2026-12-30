//! 解析单测（tech-design §九 / fixtures-source.md）：
//! 覆盖 `query::parse` 全部纯函数与 `query::mask`（含 CR-001 嵌套 JSON 掩码回归）。
//!
//! 所有样本取自 `03-code/fixtures-source.md`（脱敏 HAR 片段/构造边界），
//! 不含真实 Cookie、密码或人员信息；纯函数断言，无 I/O。
//! 注意：推断列/Detail 行顺序取决于 serde_json Map 构建（独立构建 BTreeMap 字典序 /
//! 全 workspace preserve_order 原序），因此对推断顺序一律按键集合或按列键/字段名查找断言。

use e9_core::error::{E9Error, Result};
use e9_core::query::mask::{is_sensitive_key, mask_text, mask_value, MASK};
use e9_core::query::parse::{
    conditions_to_table, failure_message, parse_app_tree, parse_conditions, parse_detail,
    parse_entry_key, parse_rows, parse_table_data, parse_tabs, parse_wea_table, strip_html,
    to_table,
};
use e9_core::query::{find, ConditionKind, ConditionOption, EntryKey, TableData, TableRow};
use serde_json::{json, Value};

// ---------------------------------------------------------------------------
// 断言辅助
// ---------------------------------------------------------------------------

/// 列键列表。
fn column_keys(table: &TableData) -> Vec<&str> {
    table.columns.iter().map(|c| c.key.as_str()).collect()
}

/// 列标题列表。
fn column_titles(table: &TableData) -> Vec<&str> {
    table.columns.iter().map(|c| c.title.as_str()).collect()
}

/// 按键集合断言列（不依赖推断顺序）。
fn assert_column_key_set(table: &TableData, expected: &[&str]) {
    let mut actual: Vec<&str> = column_keys(table);
    let mut want: Vec<&str> = expected.to_vec();
    actual.sort_unstable();
    want.sort_unstable();
    assert_eq!(actual, want, "列键集合不符");
}

/// 取某列标题。
fn title_of<'a>(table: &'a TableData, key: &str) -> &'a str {
    table
        .columns
        .iter()
        .find(|c| c.key == key)
        .map(|c| c.title.as_str())
        .unwrap_or_else(|| panic!("缺少列 {key}"))
}

/// 按列键取单元格（第 row 行）。
fn cell<'a>(table: &'a TableData, row: usize, key: &str) -> &'a str {
    let index = table
        .columns
        .iter()
        .position(|c| c.key == key)
        .unwrap_or_else(|| panic!("缺少列 {key}"));
    &table.rows[row].cells[index]
}

/// 行的单元格字符串列表。
fn cell_strs(row: &TableRow) -> Vec<&str> {
    row.cells.iter().map(String::as_str).collect()
}

/// Detail 视图按字段名找行（cells[0] = 字段路径）。
fn row_by_field<'a>(table: &'a TableData, field: &str) -> &'a TableRow {
    table
        .rows
        .iter()
        .find(|r| r.cells.first().map(String::as_str) == Some(field))
        .unwrap_or_else(|| {
            panic!(
                "缺少详情字段行 {field}，实际：{:?}",
                table
                    .rows
                    .iter()
                    .map(|r| r.cells.first().cloned().unwrap_or_default())
                    .collect::<Vec<_>>()
            )
        })
}

/// 断言 Detail 行字段名集合（不依赖顺序）。
fn assert_detail_fields(table: &TableData, expected: &[&str]) {
    let mut actual: Vec<&str> = table
        .rows
        .iter()
        .filter_map(|r| r.cells.first().map(String::as_str))
        .collect();
    let mut want: Vec<&str> = expected.to_vec();
    actual.sort_unstable();
    want.sort_unstable();
    assert_eq!(actual, want, "Detail 字段集合不符");
}

/// 确认一段文本里没有任何 `DEMO-` 占位明文（脱敏样本敏感值前缀）。
fn assert_no_plaintext(text: &str, context: &str) {
    assert!(!text.contains("DEMO-"), "{context} 泄漏明文：{text}");
}

// ---------------------------------------------------------------------------
// 脱敏 fixture（fixtures-source.md）
// ---------------------------------------------------------------------------

/// §1.1 #16 角色查询条件（formField）。
fn role_cond_16() -> Value {
    json!({
        "formField": [{
            "title": "查询条件",
            "defaultshow": true,
            "items": [
                {"label": "角色名称", "domkey": ["roleName"], "conditionType": "INPUT", "hide": false, "belong": "PC"},
                {"label": "成员", "domkey": ["roleMember"], "conditionType": "BROWSER", "hide": false, "belong": "PC"},
                {"label": "权限名称", "domkey": ["rightId"], "conditionType": "BROWSER", "hide": false, "belong": "PC"},
                {"label": "说明", "domkey": ["roleMemo"], "conditionType": "INPUT", "hide": false, "belong": "PC"},
                {
                    "label": "类型",
                    "domkey": ["roleType"],
                    "conditionType": "SELECT",
                    "hide": false,
                    "belong": "PC",
                    "options": [
                        {"key": "", "showname": "全部", "selected": false, "visible": true},
                        {"key": "0", "showname": "赋权角色", "selected": false, "visible": true},
                        {"key": "1", "showname": "分权角色", "selected": false, "visible": true}
                    ]
                },
                {"label": "所属机构", "domkey": ["subCompanyId"], "conditionType": "BROWSER", "hide": false, "belong": "PC"}
            ]
        }],
        "status": "1"
    })
}

/// §1.2 #120 流程路径查询条件（conditioninfo，无分组 title）。
fn path_cond_120() -> Value {
    json!({
        "conditioninfo": [{
            "defaultshow": true,
            "items": [
                {"label": "路径名称", "domkey": ["workflowName"], "conditionType": "INPUT", "hide": false, "belong": "PC"},
                {"label": "路径类型", "domkey": ["workflowType"], "conditionType": "BROWSER", "hide": false, "belong": "PC"},
                {"label": "对应表单", "domkey": ["workflowFormId"], "conditionType": "BROWSER", "hide": false, "belong": "PC"},
                {
                    "label": "流程状态",
                    "domkey": ["workflowStatus"],
                    "conditionType": "SELECT",
                    "hide": false,
                    "belong": "PC",
                    "options": [
                        {"key": "0", "showname": "全部", "selected": true, "visible": true},
                        {"key": "1", "showname": "有效/测试", "selected": false, "visible": true},
                        {"key": "2", "showname": "有效", "selected": false, "visible": true},
                        {"key": "3", "showname": "测试", "selected": false, "visible": true},
                        {"key": "4", "showname": "无效", "selected": false, "visible": true}
                    ]
                }
            ]
        }],
        "detachable": true
    })
}

/// §1.3 #864 数据源查询条件（condition 顶层）。
fn datasource_cond_864() -> Value {
    json!({
        "condition": [{
            "title": "搜索条件",
            "defaultshow": true,
            "items": [
                {"label": "数据源名称", "domkey": ["pointid"], "conditionType": "INPUT", "hide": false, "belong": "PC"},
                {
                    "label": "数据库类型",
                    "domkey": ["type"],
                    "conditionType": "SELECT",
                    "hide": false,
                    "belong": "PC",
                    "options": [
                        {"key": "sqlserver", "showname": "sqlserver", "selected": false, "visible": true},
                        {"key": "sqlserver2005", "showname": "sqlserver2005", "selected": false, "visible": true},
                        {"key": "sqlserver2008", "showname": "sqlserver2008", "selected": false, "visible": true}
                    ]
                },
                {
                    "label": "连接url",
                    "domkey": ["iscluster"],
                    "conditionType": "SELECT",
                    "hide": false,
                    "belong": "PC",
                    "options": [
                        {"key": "", "showname": "", "selected": false, "visible": true},
                        {"key": "2", "showname": "是", "selected": false, "visible": true},
                        {"key": "1", "showname": "否", "selected": false, "visible": true}
                    ]
                },
                {
                    "label": "连接池",
                    "domkey": ["usepool"],
                    "conditionType": "SELECT",
                    "hide": false,
                    "belong": "PC",
                    "options": [
                        {"key": "", "showname": "", "selected": false, "visible": true},
                        {"key": "1", "showname": "是", "selected": false, "visible": true},
                        {"key": "0", "showname": "否", "selected": false, "visible": true}
                    ]
                }
            ]
        }],
        "status": "1"
    })
}

/// §1.4 #878 LDAP 列表条件（data.condition 嵌套）。
fn ldap_cond_878() -> Value {
    json!({
        "data": {
            "condition": [{
                "defaultshow": true,
                "items": [
                    {"label": "名称", "domkey": ["ldapname"], "conditionType": "INPUT"},
                    {"label": "标识", "domkey": ["ldapid"], "conditionType": "INPUT"},
                    {
                        "label": "类型",
                        "domkey": ["ldaptype"],
                        "conditionType": "SELECT",
                        "options": [
                            {"key": "", "showname": "全部"},
                            {"key": "AD", "showname": "AD"},
                            {"key": "OpenLDAP", "showname": "OpenLDAP"},
                            {"key": "SunOne", "showname": "SunOne"}
                        ]
                    }
                ]
            }]
        },
        "errorCode": 100,
        "showType": "none",
        "status": true
    })
}

/// §1.5 条件边界构造样本（hide / MOBILE / label 回退 / SELECT_LINKAGE / 单字段）。
fn cond_boundary_constructed() -> Value {
    json!({
        "conditioninfo": [
            {
                "title": "构造样本",
                "items": [
                    {"label": "隐藏字段", "domkey": ["hiddenField"], "conditionType": "INPUT", "hide": true},
                    {"label": "移动字段", "domkey": ["mobileField"], "conditionType": "INPUT", "belong": "MOBILE"},
                    {"label": "", "domkey": ["noLabel"], "conditionType": "INPUT"},
                    {"label": "", "domkey": [], "conditionType": "INPUT"},
                    {
                        "label": "多键",
                        "domkey": ["firstKey", "secondKey"],
                        "conditionType": "SELECT_LINKAGE",
                        "options": [
                            {"key": "a", "showname": "甲", "selected": true, "visible": true},
                            {"key": "b", "showname": "乙", "selected": false, "visible": false},
                            {"key": "c", "showname": "", "selected": false, "visible": true}
                        ]
                    },
                    {"label": "日期", "domkey": "dateType", "conditionType": "DATEPICKER"}
                ]
            },
            {"label": "单字段", "domkey": ["solo"], "conditionType": "BROWSER"},
            {"title": "无字段分组", "defaultshow": true}
        ]
    })
}

/// §2.1 #22 WeaTable datas（角色列表，最小脱敏片段）。
fn role_datas_22() -> Value {
    json!({
        "columns": [
            {"dataIndex": "id", "title": "ID", "display": "true"},
            {"dataIndex": "rolesmark", "title": "角色名称", "display": "true"},
            {"dataIndex": "type", "title": "类型", "display": "true"},
            {"dataIndex": "subcompanyid", "title": "所属机构", "display": "true"},
            {"dataIndex": "result", "title": "功能权限数量", "display": "true"},
            {"dataIndex": "result1", "title": "成员", "display": "true"},
            {"dataIndex": "cnt", "title": "", "display": "false", "hide": "true"},
            {"dataIndex": "cnt2", "title": "", "display": "false", "hide": "true"},
            {"dataIndex": "isdefault", "title": "", "display": "false", "hide": "true"},
            {"dataIndex": "randomField0", "title": "cnt"},
            {"dataIndex": "randomFieldId", "title": "randomFieldId"}
        ],
        "datas": [{
            "id": "1001",
            "idspan": "<a href='javascript:openDialog(1001);'>1001</a>",
            "rolesmark": "示例角色",
            "rolesmarkspan": "<a href='javascript:openDialog(1001);'>示例角色</a>",
            "type": "0",
            "typespan": "赋权角色",
            "subcompanyid": "10",
            "subcompanyidspan": "示例机构",
            "result": "0",
            "resultspan": "<a href='javascript:toAuthList(1001);'>0</a>",
            "result1": "",
            "result1span": "<a href='javascript:toAuthList(1001);'>3</a>",
            "cnt": "0",
            "cntspan": "0",
            "isdefault": "0",
            "randomField0": "0",
            "randomFieldId": "1001"
        }],
        "pageSize": "100",
        "status": true
    })
}

/// §2.2 #125 WeaTable datas（流程路径列表）。
fn path_datas_125() -> Value {
    json!({
        "columns": [
            {"dataIndex": "workflowname", "title": "路径名称", "display": "true", "hide": "false"},
            {"dataIndex": "formId", "title": "对应表单", "display": "true", "hide": "false"},
            {"dataIndex": "workflowtype", "title": "路径类型", "display": "true", "hide": "false"},
            {"dataIndex": "dsporder", "title": "显示顺序", "display": "true", "hide": "false"},
            {"dataIndex": "workflowdesc", "title": "路径描述", "display": "false", "hide": "true"},
            {"dataIndex": "subcompanyid", "title": "所属机构", "display": "true", "hide": "false"},
            {"dataIndex": "randomField0", "title": "id"},
            {"dataIndex": "randomField1", "title": "subcompanyid"},
            {"dataIndex": "randomField2", "title": "workflowname"},
            {"dataIndex": "randomFieldId", "title": "randomFieldId"}
        ],
        "datas": [{
            "workflowname": "示例流程",
            "workflownamespan": "<a href=\"javascript:workflowPathImportUtils.onEdit(9001,'示例流程');\">示例流程</a>",
            "formId": "-1001",
            "formIdspan": "<a href='javascript:workflowPathImportUtils.openEditFormDialog(-1001, 1)'>示例表单</a>",
            "workflowtype": "152",
            "workflowtypespan": "示例流程类型",
            "dsporder": "-100",
            "dsporderspan": "-100",
            "subcompanyid": "6",
            "subcompanyidspan": "示例机构",
            "workflowdesc": "",
            "workflowdescspan": "",
            "randomField0": "9001",
            "randomField0span": "9001",
            "randomField1": "6",
            "randomField1span": "6",
            "randomField2": "示例流程",
            "randomField2span": "示例流程",
            "randomFieldId": "9001",
            "randomFieldIdspan": ""
        }],
        "pageSize": "50",
        "status": true
    })
}

/// #528 `cube.form.fields.page` 的 `columns_hint`（目录权威）。
const HINT_FORM_FIELDS_PAGE: &[(&str, &str)] = &[
    ("fieldlabelname", "字段显示名"),
    ("fieldname", "字段名"),
    ("fieldtype", "字段类型"),
    ("htmltype", "页面类型"),
    ("ordernum", "排序号"),
    ("isselect", "是否选择"),
    ("isencryption", "是否加密"),
    ("needlog", "是否记录日志"),
];

/// §2.3 #528 WeaTable datas（建模表单字段分页，仅 1 个随机辅助列）。
fn form_fields_datas_528() -> Value {
    json!({
        "columns": [{"dataIndex": "randomFieldId", "title": "randomFieldId"}],
        "datas": [{
            "childfieldid": "",
            "fieldattr": "",
            "expendattr": "",
            "ismoney": "",
            "fieldtype": "",
            "htmltype": "",
            "only": "",
            "fieldcheck": "",
            "id": "",
            "pubchilchoiceid": "",
            "placeholder": "",
            "isencryption": "",
            "isselect": "",
            "ordernum": "",
            "selurl": "",
            "label": "81287",
            "needlog": "",
            "labelname": "",
            "isprompt": "",
            "fieldname": "id",
            "fieldtype1": "",
            "docdirurl": "",
            "pubchoiceid": "",
            "fieldlabelname": "编号",
            "docdir": "",
            "refurl": "",
            "needExcel": "0"
        }],
        "count": 35,
        "pageSize": "50",
        "status": true
    })
}

/// §5.1 #285 路径编号规则（InlineTable，列 title 为空）。
fn codeset_inline_285() -> Value {
    json!({
        "columns": [
            {"dataIndex": "fieldType", "title": ""},
            {"dataIndex": "fieldInfo", "title": ""},
            {"dataIndex": "showInfo", "title": ""}
        ],
        "datas": [{
            "com": {
                "fieldInfo": [{"type": "INPUT", "key": "fieldInfo"}],
                "fieldType": [{"belong": "PC"}]
            },
            "concreteField": "7",
            "codeMemberType": "2",
            "fieldInfo": "CH_EXAMPLE_",
            "fieldType": "字符串1"
        }]
    })
}

/// §5.2 #109 公共选择项选项（InlineTable + 重复列键 + 内嵌 conditioninfo）。
fn select_items_inline_109() -> Value {
    json!({
        "conditioninfo": [{
            "title": "基本信息",
            "items": [
                {"label": "名称", "domkey": ["name"], "conditionType": "INPUT"},
                {"label": "描述", "domkey": ["desc"], "conditionType": "TEXTAREA"}
            ]
        }],
        "columns": [
            {"dataIndex": "id", "title": "ID"},
            {"dataIndex": "optiontext", "title": "可选项文字"},
            {"dataIndex": "defaultvalue", "title": "默认"},
            {"dataIndex": "maincategory", "title": "关联文档目录"},
            {"dataIndex": "isAccordToSubCom", "title": ""},
            {"dataIndex": "id", "title": "子字段选项"},
            {"dataIndex": "canel", "title": "封存"}
        ],
        "datas": [{
            "id": "104",
            "optiontext": "示例选项",
            "defaultvalue": "",
            "maincategory": "-1",
            "isAccordToSubCom": 0,
            "canel": "0",
            "maincategoryspan": "",
            "jump": 0,
            "subcount": 0
        }]
    })
}

/// §6.1 #374 建模模块列表（Rows("modeList")）。
fn mode_list_374() -> Value {
    json!({
        "appName": "示例应用",
        "appid": "48",
        "status": "1",
        "modeList": [
            {"vformtype": "", "isvirtualform": "0", "subname": "uf_demo_a", "domid": "105", "name": "示例模块A", "virtualformtype": "", "key": "105"},
            {"vformtype": "", "isvirtualform": "0", "subname": "uf_demo_b", "domid": "106", "name": "示例模块B", "virtualformtype": "", "key": "106"}
        ]
    })
}

/// §6.2 #524 建模表单列表（Rows("formList")）。
fn form_list_524() -> Value {
    json!({
        "appName": "基础数据",
        "status": "1",
        "formList": [{
            "detailtablecount": "1",
            "isvirtualform": "0",
            "indexid": "-95194",
            "id": "-924",
            "tablename": "uf_demo_form",
            "labelname": "示例表单",
            "dsporder": "0.0"
        }]
    })
}

/// §7 #329 建模应用树（AppTree）。
fn app_list_329() -> Value {
    json!({
        "appList": [
            {
                "haschild": true,
                "name": "示例根应用",
                "domid": "1",
                "id": "1",
                "key": "1",
                "showorder": "0",
                "childs": [
                    {"haschild": false, "name": "示例子应用A", "domid": "2", "id": "2", "key": "2", "showorder": "0.00"},
                    {"haschild": false, "name": "示例子应用B", "domid": "9", "key": "9", "showorder": "0.00"},
                    {"haschild": false, "name": "示例子应用C", "domid": "10", "showorder": "0.00"}
                ]
            },
            {"haschild": false, "name": "示例独立应用", "domid": "7", "id": "7"}
        ],
        "detach": 0,
        "status": "1"
    })
}

/// §8.1 #121 表单编辑页签（datas）。
fn tabs_121() -> Value {
    json!({
        "userRight": true,
        "datas": [
            {"color": "#000000", "groupid": "baseInfo", "showcount": true, "title": "基本信息", "viewcondition": 0},
            {"color": "#000000", "groupid": "eidtField", "showcount": true, "title": "编辑字段", "viewcondition": 1}
        ],
        "formName": ""
    })
}

/// §8.2 #258 节点附加操作页签（datas）。
fn tabs_258() -> Value {
    json!({
        "datas": [
            {"color": "#000000", "groupid": "fieldSet", "showcount": true, "title": "字段赋值", "viewcondition": 0},
            {"color": "#000000", "groupid": "actionSet", "showcount": true, "title": "外部接口", "viewcondition": 1}
        ],
        "hasEditUserRight": true
    })
}

/// §8.3 #130 路径页签与基础信息（tabs + subTabs）。
fn tabs_130() -> Value {
    json!({
        "formId": -1189,
        "isBill": "1",
        "isXmlExport": false,
        "isFree": "0",
        "detachable": true,
        "canEdit": true,
        "tabs": [
            {
                "groupid": "baseSet",
                "title": "基础设置",
                "viewcondition": 1,
                "subTabs": [{"groupid": "baseInfo", "title": "基本信息", "viewcondition": 0}]
            },
            {"groupid": "formManage", "title": "表单管理", "viewcondition": 2, "subTabs": []}
        ],
        "workflowName": "示例流程",
        "version": "V1"
    })
}

/// §9 #172 路径流程图 XML（Detail）。
fn path_xml_172() -> Value {
    json!({
        "userRight": true,
        "xml": "<?xml version=\"1.0\" encoding=\"UTF-8\"?><mxGraphModel grid=\"1\"><root><mxCell id=\"0\" vertex=\"1\"/></root></mxGraphModel>",
        "isE9Save": true
    })
}

// ---------------------------------------------------------------------------
// 掩码（mask.rs）
// ---------------------------------------------------------------------------

#[test]
fn is_sensitive_key_matches_fragments_and_pwd_suffix() {
    for key in [
        "password",
        "userPassword",
        "oldPasswd",
        "clientSecret",
        "accessToken",
        "Authorization",
        "cookie",
        "Cookie2",
        "privateKey",
        "pwd",
        "loginPwd",
        "xxxpwd",
        "PASSWORD",
        "tokenType",
        "passwordPolicyDesc",
    ] {
        assert!(is_sensitive_key(key), "{key} 应命中敏感键");
    }
    for key in [
        "pwdFlag",
        "description",
        "username",
        "roleName",
        "name",
        "id",
        "key",
        "label",
        "group",
    ] {
        assert!(!is_sensitive_key(key), "{key} 不应命中敏感键");
    }
}

#[test]
fn mask_value_recurses_objects_arrays_and_preserves_null() {
    let input = json!({
        "password": "DEMO-PLAINTEXT",
        "userName": "示例用户",
        "nested": {"accessToken": "DEMO-TOKEN", "note": "keep"},
        "list": [{"secret": "DEMO-SECRET"}, {"pwd": null}, {"label": "ok"}],
        "pwd": null,
        "emptyStr": ""
    });
    let masked = mask_value(&input);

    assert_eq!(masked["password"], MASK);
    assert_eq!(masked["userName"], "示例用户");
    assert_eq!(masked["nested"]["accessToken"], MASK);
    assert_eq!(masked["nested"]["note"], "keep");
    assert_eq!(masked["list"][0]["secret"], MASK);
    assert!(
        masked["list"][1]["pwd"].is_null(),
        "敏感键 null 值保持 null"
    );
    assert_eq!(masked["list"][2]["label"], "ok");
    assert!(masked["pwd"].is_null(), "顶层敏感键 null 值保持 null");
    assert_eq!(masked["emptyStr"], "");
    assert_no_plaintext(&masked.to_string(), "mask_value 结果");

    // 顶层数组同样递归。
    let arr = mask_value(&json!([{"token": "DEMO-T"}, {"x": 1}]));
    assert_eq!(arr[0]["token"], MASK);
    assert_eq!(arr[1]["x"], 1);

    // 返回新 Value，不修改入参。
    assert_eq!(input["password"], "DEMO-PLAINTEXT");
}

#[test]
fn mask_text_masks_sensitive_keys_only() {
    assert_eq!(MASK, "******");
    assert_eq!(mask_text("password", "DEMO-PLAINTEXT"), MASK);
    assert_eq!(mask_text("loginPwd", "DEMO-PWD"), MASK);
    assert_eq!(mask_text("roleName", "示例角色"), "示例角色");
    assert_eq!(mask_text("", "保留"), "保留");
}

// ---------------------------------------------------------------------------
// 入口 key（parse_entry_key）
// ---------------------------------------------------------------------------

fn expect_unexpected(result: Result<String>) {
    match result {
        Err(E9Error::UnexpectedResponse) => {}
        other => panic!("期望 UnexpectedResponse，实际：{other:?}"),
    }
}

fn expect_query_failed_msg(result: Result<String>) -> String {
    match result {
        Err(E9Error::QueryFailed { msg }) => msg,
        other => panic!("期望 QueryFailed，实际：{other:?}"),
    }
}

#[test]
fn parse_entry_key_supports_four_forms() {
    // §4 四形态（#17 / #527 / #910 / #877）。
    assert_eq!(
        parse_entry_key(
            &json!({"sessionkey": "DEMO-SESSION-KEY-0001", "status": "1"}),
            EntryKey::TopSessionkey
        )
        .unwrap(),
        "DEMO-SESSION-KEY-0001"
    );
    assert_eq!(
        parse_entry_key(
            &json!({"type": 1, "datas": "DEMO-DATA-KEY-0527", "status": "1"}),
            EntryKey::TypedDatasString
        )
        .unwrap(),
        "DEMO-DATA-KEY-0527"
    );
    assert_eq!(
        parse_entry_key(
            &json!({"datas": "DEMO-DATA-KEY-0910", "status": "1"}),
            EntryKey::TopDataKeyString
        )
        .unwrap(),
        "DEMO-DATA-KEY-0910"
    );
    assert_eq!(
        parse_entry_key(
            &json!({
                "data": {"logType": 15, "logSmallType": 1, "sessionkey": "DEMO-DATA-KEY-0877"},
                "errorCode": 100,
                "showType": "none",
                "status": true
            }),
            EntryKey::NestedDataSessionkey
        )
        .unwrap(),
        "DEMO-DATA-KEY-0877"
    );
}

#[test]
fn parse_entry_key_datas_string_forms_are_interchangeable() {
    // TypedDatasString 与 TopDataKeyString 都取顶层 datas 字符串（不校验 type）。
    let typed = json!({"type": 1, "datas": "DEMO-DATA-KEY-0527", "status": "1"});
    let top = json!({"datas": "DEMO-DATA-KEY-0910", "status": "1"});
    assert_eq!(
        parse_entry_key(&typed, EntryKey::TopDataKeyString).unwrap(),
        "DEMO-DATA-KEY-0527"
    );
    assert_eq!(
        parse_entry_key(&top, EntryKey::TypedDatasString).unwrap(),
        "DEMO-DATA-KEY-0910"
    );
}

#[test]
fn parse_entry_key_missing_or_blank_key_is_unexpected_response() {
    // §4 缺失样本（构造）。
    expect_unexpected(parse_entry_key(
        &json!({"status": "1", "type": 1, "datas": 123}),
        EntryKey::TypedDatasString,
    ));
    expect_unexpected(parse_entry_key(&json!({}), EntryKey::TopSessionkey));
    expect_unexpected(parse_entry_key(
        &json!({"data": {}}),
        EntryKey::NestedDataSessionkey,
    ));
    expect_unexpected(parse_entry_key(
        &json!({"sessionkey": "", "status": "1"}),
        EntryKey::TopSessionkey,
    ));
    expect_unexpected(parse_entry_key(
        &json!({"sessionkey": "   ", "status": "1"}),
        EntryKey::TopSessionkey,
    ));
    expect_unexpected(parse_entry_key(
        &json!({"sessionkey": 123}),
        EntryKey::TopSessionkey,
    ));
    expect_unexpected(parse_entry_key(
        &json!({"data": {"sessionkey": "  "}}),
        EntryKey::NestedDataSessionkey,
    ));
    expect_unexpected(parse_entry_key(
        &json!({"datas": ""}),
        EntryKey::TopDataKeyString,
    ));
}

#[test]
fn parse_entry_key_failure_status_maps_to_query_failed() {
    let err = parse_entry_key(
        &json!({"status": "0", "msg": "查询条件有误"}),
        EntryKey::TopSessionkey,
    )
    .unwrap_err();
    assert!(
        matches!(&err, E9Error::QueryFailed { msg } if msg == "查询条件有误"),
        "实际：{err:?}"
    );
    assert_eq!(err.to_string(), "查询失败：查询条件有误");

    assert_eq!(
        expect_query_failed_msg(parse_entry_key(
            &json!({"status": false, "message": "会话已失效"}),
            EntryKey::TopDataKeyString
        )),
        "会话已失效"
    );
    // 成功响应仍可正常取 key（regression）。
    assert_eq!(
        parse_entry_key(
            &json!({"status": "1", "sessionkey": "DEMO-SESSION-KEY-0001"}),
            EntryKey::TopSessionkey
        )
        .unwrap(),
        "DEMO-SESSION-KEY-0001"
    );
}

// ---------------------------------------------------------------------------
// failure_message（§10 构造样本）
// ---------------------------------------------------------------------------

#[test]
fn failure_message_covers_status_variants_and_msg_fields() {
    let cases: &[(Value, Option<&str>)] = &[
        (
            json!({"status": "0", "msg": "查询条件有误"}),
            Some("查询条件有误"),
        ),
        (json!({"status": 0, "msg": "参数错误"}), Some("参数错误")),
        (
            json!({"status": false, "message": "会话已失效"}),
            Some("会话已失效"),
        ),
        (
            json!({"status": "false", "errorMsg": "接口异常"}),
            Some("接口异常"),
        ),
        (
            json!({"status": false, "data": {"msg": "嵌套文案"}}),
            Some("嵌套文案"),
        ),
        (json!({"status": "1", "msg": ""}), None),
        (json!({"status": "1", "msg": "成功"}), None),
        (json!({"status": true, "message": "ok"}), None),
        (json!({"status": "1"}), None),
        (json!({"msg": "无 status"}), None),
        (json!({"status": false, "msg": "   "}), None),
    ];
    for (input, expected) in cases {
        assert_eq!(
            failure_message(input).as_deref(),
            *expected,
            "输入：{input}"
        );
    }

    // 文案截断到 200 字符（按字符，不切 UTF-8）。
    let long = "错".repeat(201);
    let msg = failure_message(&json!({"status": "0", "msg": long})).expect("应判失败");
    assert_eq!(msg.chars().count(), 200);
    assert_eq!(msg, "错".repeat(200));

    // status 缺失时兼容 data.status；文案同理兼容 data。
    assert_eq!(
        failure_message(&json!({"data": {"status": "0", "msg": "数据层失败"}})).as_deref(),
        Some("数据层失败")
    );
}

// ---------------------------------------------------------------------------
// WeaTable / InlineTable（parse_table_data / parse_wea_table）
// ---------------------------------------------------------------------------

#[test]
fn parse_table_data_filters_hidden_and_random_columns_and_falls_back_to_span() {
    let v = role_datas_22();
    let table = parse_table_data(&v, &[]);

    assert_eq!(
        column_keys(&table),
        vec![
            "id",
            "rolesmark",
            "type",
            "subcompanyid",
            "result",
            "result1"
        ]
    );
    assert_eq!(
        column_titles(&table),
        vec!["ID", "角色名称", "类型", "所属机构", "功能权限数量", "成员"]
    );
    assert_eq!(table.rows.len(), 1);
    assert_eq!(
        cell_strs(&table.rows[0]),
        vec!["1001", "示例角色", "赋权角色", "示例机构", "0", "3"],
        "优先采用非空去标签 span 展示值（如 typespan/subcompanyidspan），原始 ID 保留在 raw 中"
    );
    assert_eq!(table.rows[0].raw, mask_value(&v["datas"][0]));
    assert_eq!(table.rows[0].raw["idspan"], v["datas"][0]["idspan"]);
    assert_eq!(table.total, None);
    assert_eq!(table.page_size, None);

    let wea = parse_wea_table(&v, Some(&json!({"count": 1463, "status": true})), &[]);
    assert_eq!(wea.total, Some(1463));
    assert_eq!(wea.page_size, Some(100));
    assert_eq!(column_keys(&wea), column_keys(&table));
    assert_eq!(cell_strs(&wea.rows[0]), cell_strs(&table.rows[0]));
}

#[test]
fn parse_table_data_filters_display_false_and_hide_independently() {
    let v = json!({
        "columns": [
            {"dataIndex": "displayFalse", "title": "仅 display=false", "display": false},
            {"dataIndex": "hideTrue", "title": "仅 hide=true", "hide": true},
            {"dataIndex": "hiddenStr", "title": "hide 字符串", "hide": "true"},
            {"dataIndex": "randomFieldX", "title": "随机列"},
            {"dataIndex": "keep", "title": "保留"}
        ],
        "datas": [{"displayFalse": "a", "hideTrue": "b", "hiddenStr": "c", "keep": "d"}]
    });
    let table = parse_table_data(&v, &[]);
    assert_eq!(column_keys(&table), vec!["keep"]);
    assert_eq!(table.rows[0].cells, vec!["d"]);
}

#[test]
fn parse_table_data_empty_title_falls_back_to_data_index_and_keeps_duplicate_keys() {
    let v = select_items_inline_109();
    let table = parse_table_data(&v, &[]);

    assert_eq!(
        column_keys(&table),
        vec![
            "id",
            "optiontext",
            "defaultvalue",
            "maincategory",
            "isAccordToSubCom",
            "id",
            "canel"
        ],
        "重复 dataIndex 原样保留（不去重）"
    );
    assert_eq!(
        column_titles(&table),
        vec![
            "ID",
            "可选项文字",
            "默认",
            "关联文档目录",
            "isAccordToSubCom",
            "子字段选项",
            "封存"
        ]
    );
    assert_eq!(
        cell_strs(&table.rows[0]),
        vec!["104", "示例选项", "", "-1", "0", "104", "0"],
        "数字标量转字符串；重复 id 列重复取值"
    );
}

#[test]
fn parse_table_data_inline_285_uses_data_index_when_title_blank() {
    let v = codeset_inline_285();
    let table = parse_table_data(&v, &[]);

    assert_eq!(
        column_keys(&table),
        vec!["fieldType", "fieldInfo", "showInfo"]
    );
    assert_eq!(
        column_titles(&table),
        vec!["fieldType", "fieldInfo", "showInfo"]
    );
    assert_eq!(table.rows.len(), 1);
    assert_eq!(
        cell_strs(&table.rows[0]),
        vec!["字符串1", "CH_EXAMPLE_", ""],
        "showInfo 缺键且无 span → 空串；行内 com 对象不影响按列取值"
    );
    assert_eq!(table.rows[0].raw, mask_value(&v["datas"][0]));
    assert!(table.rows[0].raw["com"].is_object());
    assert_eq!(table.total, None);
    assert_eq!(table.page_size, None);
}

#[test]
fn parse_wea_table_125_excludes_hidden_and_random_field_columns() {
    let v = path_datas_125();
    let table = parse_wea_table(&v, Some(&json!({"count": 1018, "status": true})), &[]);

    assert_eq!(
        column_keys(&table),
        vec![
            "workflowname",
            "formId",
            "workflowtype",
            "dsporder",
            "subcompanyid"
        ]
    );
    assert_eq!(
        column_titles(&table),
        vec!["路径名称", "对应表单", "路径类型", "显示顺序", "所属机构"]
    );
    assert_eq!(
        cell_strs(&table.rows[0]),
        vec!["示例流程", "示例表单", "示例流程类型", "-100", "示例机构"]
    );
    // 钻取所需字段保留在 raw。
    assert_eq!(table.rows[0].raw["randomField0"], "9001");
    assert_eq!(table.rows[0].raw["randomFieldId"], "9001");
    assert_eq!(table.rows[0].raw["formId"], "-1001");
    assert_eq!(table.total, Some(1018));
    assert_eq!(table.page_size, Some(50));
}

#[test]
fn parse_wea_table_528_single_random_column_falls_back_to_columns_hint() {
    let v = form_fields_datas_528();
    let table = parse_wea_table(&v, None, HINT_FORM_FIELDS_PAGE);

    let hint_keys: Vec<&str> = HINT_FORM_FIELDS_PAGE.iter().map(|(k, _)| *k).collect();
    let hint_titles: Vec<&str> = HINT_FORM_FIELDS_PAGE.iter().map(|(_, t)| *t).collect();
    assert_eq!(
        column_keys(&table)[..8],
        hint_keys[..],
        "前 8 列按 hint 顺序"
    );
    assert_eq!(column_titles(&table)[..8], hint_titles[..]);

    let rest_keys: Vec<&str> = table.columns[8..].iter().map(|c| c.key.as_str()).collect();
    let mut actual = rest_keys.clone();
    actual.sort_unstable();
    let mut expected = vec![
        "childfieldid",
        "docdir",
        "docdirurl",
        "expendattr",
        "fieldattr",
        "fieldcheck",
        "fieldtype1",
        "id",
        "ismoney",
        "isprompt",
        "label",
        "labelname",
        "needExcel",
        "only",
        "placeholder",
        "pubchilchoiceid",
        "pubchoiceid",
        "refurl",
        "selurl",
    ];
    expected.sort_unstable();
    assert_eq!(actual, expected, "其余列为首行非辅助标量键");
    assert_eq!(table.columns.len(), 27);

    assert_eq!(table.rows.len(), 1);
    assert_eq!(
        cell_strs(&table.rows[0])[..8],
        ["编号", "id", "", "", "", "", "", ""]
    );
    assert_eq!(cell(&table, 0, "label"), "81287");
    assert_eq!(cell(&table, 0, "needExcel"), "0");
    assert_eq!(cell(&table, 0, "fieldname"), "id");
    assert_eq!(cell(&table, 0, "fieldlabelname"), "编号");
    assert_eq!(table.rows[0].raw, mask_value(&v["datas"][0]));

    // counts 缺失 → 回退响应内 count；pageSize 字符串 → u32。
    assert_eq!(table.total, Some(35));
    assert_eq!(table.page_size, Some(50));
    let with_counts = parse_wea_table(
        &v,
        Some(&json!({"count": 35, "status": true})),
        HINT_FORM_FIELDS_PAGE,
    );
    assert_eq!(with_counts.total, Some(35));
}

#[test]
fn parse_wea_table_total_supports_string_and_fallback_sources() {
    let base = json!({"columns": [], "datas": []});
    let with_counts = json!({"columns": [], "datas": [], "pageSize": "20"});

    // 数字 / 字符串 count。
    assert_eq!(
        parse_wea_table(
            &with_counts,
            Some(&json!({"count": 1463, "status": true})),
            &[]
        )
        .total,
        Some(1463)
    );
    assert_eq!(
        parse_wea_table(
            &with_counts,
            Some(&json!({"count": "1463", "status": true})),
            &[]
        )
        .total,
        Some(1463)
    );
    assert_eq!(
        parse_wea_table(
            &with_counts,
            Some(&json!({"count": 0, "status": true})),
            &[]
        )
        .total,
        Some(0)
    );

    // counts 为 None / null / 无 count / status:false 且无 count → 回退 datas 的 count / total。
    assert_eq!(
        parse_wea_table(&with_counts, None, &[]).total,
        None,
        "无 counts 且响应无 count/total → None"
    );
    assert_eq!(
        parse_wea_table(&json!({"columns": [], "datas": [], "count": 35}), None, &[]).total,
        Some(35)
    );
    assert_eq!(
        parse_wea_table(
            &json!({"columns": [], "datas": [], "total": "88"}),
            Some(&json!({"status": true})),
            &[]
        )
        .total,
        Some(88)
    );
    assert_eq!(
        parse_wea_table(
            &json!({"columns": [], "datas": [], "count": 7}),
            Some(&json!({"status": false})),
            &[]
        )
        .total,
        Some(7)
    );
    // 非法 count 字符串 → None，不 panic。
    assert_eq!(
        parse_wea_table(
            &with_counts,
            Some(&json!({"count": "abc", "status": true})),
            &[]
        )
        .total,
        None
    );
    // 空响应 → 空表。
    let empty = parse_wea_table(&base, None, &[]);
    assert!(empty.columns.is_empty());
    assert!(empty.rows.is_empty());
    assert_eq!(empty.total, None);
    assert_eq!(empty.page_size, None);
}

// ---------------------------------------------------------------------------
// Rows（parse_rows）
// ---------------------------------------------------------------------------

#[test]
fn parse_rows_mode_list_374_builds_columns_from_first_row() {
    let table = parse_rows(&mode_list_374(), "modeList", &[]);

    assert_column_key_set(
        &table,
        &[
            "vformtype",
            "isvirtualform",
            "subname",
            "domid",
            "name",
            "virtualformtype",
            "key",
        ],
    );
    assert_eq!(table.columns.len(), 7);
    for column in &table.columns {
        assert_eq!(column.title, column.key, "无 hint 时标题取键名");
    }
    assert_eq!(table.rows.len(), 2);
    assert_eq!(cell(&table, 0, "domid"), "105");
    assert_eq!(cell(&table, 0, "name"), "示例模块A");
    assert_eq!(cell(&table, 0, "subname"), "uf_demo_a");
    assert_eq!(cell(&table, 0, "vformtype"), "");
    assert_eq!(cell(&table, 0, "isvirtualform"), "0");
    assert_eq!(cell(&table, 0, "key"), "105");
    assert_eq!(cell(&table, 1, "domid"), "106");
    assert_eq!(cell(&table, 1, "name"), "示例模块B");
    assert_eq!(cell(&table, 1, "key"), "106");
    assert_eq!(
        table.rows[0].raw,
        mask_value(&mode_list_374()["modeList"][0])
    );
    assert_eq!(table.total, None);
    assert_eq!(table.page_size, None);
}

#[test]
fn parse_rows_form_list_524_and_empty_key_uses_datas() {
    let table = parse_rows(&form_list_524(), "formList", &[]);
    assert_column_key_set(
        &table,
        &[
            "detailtablecount",
            "isvirtualform",
            "indexid",
            "id",
            "tablename",
            "labelname",
            "dsporder",
        ],
    );
    assert_eq!(table.rows.len(), 1);
    assert_eq!(cell(&table, 0, "labelname"), "示例表单");
    assert_eq!(cell(&table, 0, "tablename"), "uf_demo_form");
    assert_eq!(cell(&table, 0, "id"), "-924");
    assert_eq!(cell(&table, 0, "indexid"), "-95194");
    assert_eq!(cell(&table, 0, "detailtablecount"), "1");
    assert_eq!(cell(&table, 0, "isvirtualform"), "0");
    assert_eq!(cell(&table, 0, "dsporder"), "0.0");

    // Rows("") → 取 datas。
    let table = parse_rows(&json!({"datas": [{"a": "1"}]}), "", &[]);
    assert_eq!(column_keys(&table), vec!["a"]);
    assert_eq!(table.rows.len(), 1);
    assert_eq!(cell_strs(&table.rows[0]), vec!["1"]);
}

#[test]
fn parse_rows_non_array_falls_back_to_detail() {
    // formList 不是数组 → parse_detail（列 field/value）。
    let table = parse_rows(&json!({"formList": {}}), "formList", &[]);
    assert_eq!(column_keys(&table), vec!["field", "value"]);
    assert_eq!(table.rows.len(), 1);
    assert_eq!(cell_strs(&table.rows[0]), vec!["formList", "{}"]);

    let missing = parse_rows(&json!({}), "formList", &[]);
    assert_eq!(column_keys(&missing), vec!["field", "value"]);
    assert!(missing.rows.is_empty());
}

// ---------------------------------------------------------------------------
// AppTree（parse_app_tree）
// ---------------------------------------------------------------------------

#[test]
fn parse_app_tree_flattens_childs_and_merges_appid_into_raw() {
    let table = parse_app_tree(&app_list_329());

    assert_eq!(table.columns.len(), 5);
    assert_eq!(
        column_keys(&table),
        vec!["appid", "appname", "childid", "childname", "subname"]
    );
    assert_eq!(
        column_titles(&table),
        vec!["应用ID", "应用名称", "子项ID", "子项名称", "表名"]
    );
    assert_eq!(table.rows.len(), 4, "3 个子项 + 1 个无 childs 的自身行");

    assert_eq!(
        cell_strs(&table.rows[0]),
        vec!["1", "示例根应用", "2", "示例子应用A", ""]
    );
    assert_eq!(table.rows[0].raw["appid"], "2");
    assert_eq!(table.rows[0].raw["id"], "2");

    assert_eq!(
        cell_strs(&table.rows[1]),
        vec!["1", "示例根应用", "9", "示例子应用B", ""]
    );
    assert_eq!(table.rows[1].raw["appid"], "9", "无 id 时回退 child.key");

    assert_eq!(
        cell_strs(&table.rows[2]),
        vec!["1", "示例根应用", "10", "示例子应用C", ""]
    );
    assert_eq!(table.rows[2].raw["appid"], "1", "无 id/key 时取父 appid");
    assert_eq!(cell(&table, 2, "childid"), "10", "子项ID 回退 domid");

    assert_eq!(
        cell_strs(&table.rows[3]),
        vec!["7", "示例独立应用", "", "", ""]
    );
    assert_eq!(table.rows[3].raw["appid"], "7");
    assert_eq!(table.rows[3].raw["key"], "7", "原无 key 时补 id");

    assert_eq!(table.total, None);
    assert_eq!(table.page_size, None);
}

#[test]
fn parse_app_tree_without_app_list_returns_empty_table() {
    let table = parse_app_tree(&json!({"status": "1"}));
    assert!(table.columns.is_empty());
    assert!(table.rows.is_empty());
    assert_eq!(table.total, None);
    assert_eq!(table.page_size, None);
}

// ---------------------------------------------------------------------------
// Tabs（parse_tabs）
// ---------------------------------------------------------------------------

#[test]
fn parse_tabs_121_reads_datas_array() {
    let table = parse_tabs(&tabs_121());
    assert_column_key_set(
        &table,
        &["title", "color", "groupid", "showcount", "viewcondition"],
    );
    assert_eq!(title_of(&table, "title"), "名称");
    assert_eq!(title_of(&table, "groupid"), "groupid");
    assert_eq!(table.rows.len(), 2);
    assert_eq!(cell(&table, 0, "title"), "基本信息");
    assert_eq!(cell(&table, 0, "color"), "#000000");
    assert_eq!(cell(&table, 0, "groupid"), "baseInfo");
    assert_eq!(cell(&table, 0, "showcount"), "true");
    assert_eq!(cell(&table, 0, "viewcondition"), "0");
    assert_eq!(cell(&table, 1, "title"), "编辑字段");
    assert_eq!(cell(&table, 1, "groupid"), "eidtField");
    assert_eq!(cell(&table, 1, "viewcondition"), "1");
    assert_eq!(table.rows[0].raw, mask_value(&tabs_121()["datas"][0]));
    assert_eq!(table.total, None);
    assert_eq!(table.page_size, None);
}

#[test]
fn parse_tabs_258_reads_node_addin_tabs() {
    let table = parse_tabs(&tabs_258());
    assert_column_key_set(
        &table,
        &["title", "color", "groupid", "showcount", "viewcondition"],
    );
    assert_eq!(table.rows.len(), 2);
    assert_eq!(
        cell_strs(&table.rows[0]),
        vec!["字段赋值", "#000000", "fieldSet", "true", "0"]
    );
    assert_eq!(
        cell_strs(&table.rows[1]),
        vec!["外部接口", "#000000", "actionSet", "true", "1"]
    );
    assert_eq!(table.rows[1].raw, mask_value(&tabs_258()["datas"][1]));
}

#[test]
fn parse_tabs_130_prefers_tabs_array_and_skips_nested_arrays() {
    let table = parse_tabs(&tabs_130());
    assert_column_key_set(&table, &["title", "groupid", "viewcondition"]);
    assert_eq!(
        table.columns.len(),
        3,
        "subTabs 为数组 → 不生成列（只取一层）"
    );
    assert_eq!(table.rows.len(), 2);
    assert_eq!(cell(&table, 0, "title"), "基础设置");
    assert_eq!(cell(&table, 0, "groupid"), "baseSet");
    assert_eq!(cell(&table, 0, "viewcondition"), "1");
    assert_eq!(cell(&table, 1, "title"), "表单管理");
    assert_eq!(cell(&table, 1, "groupid"), "formManage");
    assert_eq!(cell(&table, 1, "viewcondition"), "2");
    assert_eq!(table.rows[0].raw, mask_value(&tabs_130()["tabs"][0]));
    assert!(table.rows[0].raw["subTabs"].is_array());
}

#[test]
fn parse_tabs_main_list_tab_names_object_and_string_elements() {
    let objects = json!({
        "mainListTabNames": [
            {"showcount": true, "color": "#000000", "groupid": "baseInfo", "title": "基本信息", "viewcondition": 0}
        ]
    });
    let table = parse_tabs(&objects);
    assert_column_key_set(
        &table,
        &["title", "color", "groupid", "showcount", "viewcondition"],
    );
    assert_eq!(cell(&table, 0, "title"), "基本信息");
    assert_eq!(cell(&table, 0, "groupid"), "baseInfo");

    // 元素为字符串 → 只有「名称」列。
    let strings = json!({"mainListTabNames": ["页签A", "页签B"]});
    let table = parse_tabs(&strings);
    assert_eq!(column_keys(&table), vec!["title"]);
    assert_eq!(column_titles(&table), vec!["名称"]);
    assert_eq!(table.rows.len(), 2);
    assert_eq!(cell_strs(&table.rows[0]), vec!["页签A"]);
    assert_eq!(cell_strs(&table.rows[1]), vec!["页签B"]);
    assert_eq!(table.rows[0].raw, json!("页签A"));
}

#[test]
fn parse_tabs_without_array_returns_empty_and_to_table_falls_back_to_detail() {
    assert!(parse_tabs(&json!({"formName": "x"})).rows.is_empty());

    let item = find("wf.form.tabs").expect("wf.form.tabs 应存在");
    let table = to_table(&json!({"formName": "x"}), item, None);
    assert_eq!(column_keys(&table), vec!["field", "value"]);
    assert_eq!(table.rows.len(), 1);
    assert_eq!(cell_strs(&table.rows[0]), vec!["formName", "x"]);

    // 空数组：仍有 title 列，无行。
    let table = parse_tabs(&json!({"tabs": []}));
    assert_eq!(column_keys(&table), vec!["title"]);
    assert!(table.rows.is_empty());
}

// ---------------------------------------------------------------------------
// Detail（parse_detail）与 to_table 管线分派
// ---------------------------------------------------------------------------

#[test]
fn parse_detail_172_xml_truncates_cell_to_200_chars_and_keeps_full_raw() {
    let v = path_xml_172();
    let table = parse_detail(&v);

    assert_eq!(column_keys(&table), vec!["field", "value"]);
    assert_eq!(column_titles(&table), vec!["字段", "值"]);
    assert_eq!(table.rows.len(), 3);
    assert_detail_fields(&table, &["userRight", "xml", "isE9Save"]);

    assert_eq!(row_by_field(&table, "userRight").cells[1], "true");
    assert_eq!(
        row_by_field(&table, "userRight").raw,
        json!({"userRight": true})
    );
    assert_eq!(row_by_field(&table, "isE9Save").cells[1], "true");
    assert_eq!(
        row_by_field(&table, "isE9Save").raw,
        json!({"isE9Save": true})
    );

    let xml = v["xml"].as_str().unwrap();
    let xml_row = row_by_field(&table, "xml");
    assert_eq!(xml_row.cells[1], xml);
    assert_eq!(xml_row.raw, json!({"xml": xml}));
    assert_eq!(table.total, None);
    assert_eq!(table.page_size, None);
}

#[test]
fn parse_detail_truncates_long_values_but_raw_keeps_full_string() {
    let long_xml = format!("<mxGraphModel>{}</mxGraphModel>", "x".repeat(300));
    assert!(long_xml.chars().count() > 200);
    let v = json!({"userRight": true, "xml": long_xml, "isE9Save": true});
    let table = parse_detail(&v);

    let xml_row = row_by_field(&table, "xml");
    assert_eq!(xml_row.cells[1].chars().count(), 200);
    assert_eq!(
        xml_row.cells[1],
        long_xml.chars().take(200).collect::<String>()
    );
    assert_eq!(xml_row.raw["xml"].as_str(), Some(long_xml.as_str()));
}

#[test]
fn parse_detail_expands_object_arrays_and_masks_sensitive_keys() {
    let v = json!({
        "baseInfo": {"name": "示例名称", "password": "DEMO-PLAINTEXT", "nested": {"k": "v"}},
        "tags": ["a", "b"],
        "empty": {}
    });
    let table = parse_detail(&v);

    assert_eq!(column_keys(&table), vec!["field", "value"]);
    assert_eq!(table.rows.len(), 5);

    let name = row_by_field(&table, "baseInfo.name");
    assert_eq!(name.cells[1], "示例名称");
    assert_eq!(name.raw, json!({"baseInfo": {"name": "示例名称"}}));

    let password = row_by_field(&table, "baseInfo.password");
    assert_eq!(password.cells[1], "******");
    assert_eq!(password.raw, json!({"baseInfo": {"password": "******"}}));

    let nested = row_by_field(&table, "baseInfo.nested");
    assert_eq!(nested.cells[1], "{\"k\":\"v\"}");

    let tags = row_by_field(&table, "tags");
    assert_eq!(tags.cells[1], "[\"a\",\"b\"]");
    assert_eq!(tags.raw, json!({"tags": ["a", "b"]}));

    let empty = row_by_field(&table, "empty");
    assert_eq!(empty.cells[1], "{}");
    assert_eq!(empty.raw, json!({"empty": {}}));

    for row in &table.rows {
        assert_no_plaintext(&row.raw.to_string(), "parse_detail row.raw");
        assert_no_plaintext(&row.cells[1], "parse_detail cell");
    }
}

#[test]
fn parse_detail_null_and_scalar_cells() {
    let table = parse_detail(&json!({
        "label": "示例",
        "count": 12,
        "enabled": false,
        "nothing": null,
        "secretNote": "DEMO-NOTE"
    }));
    assert_eq!(row_by_field(&table, "label").cells[1], "示例");
    assert_eq!(row_by_field(&table, "count").cells[1], "12");
    assert_eq!(row_by_field(&table, "enabled").cells[1], "false");
    assert_eq!(row_by_field(&table, "nothing").cells[1], "");
    assert_eq!(row_by_field(&table, "secretNote").cells[1], "******");
}

#[test]
fn to_table_dispatches_by_pipeline_and_falls_back_to_detail() {
    // Detail 管线：wf.path.tabs 按 tech-design §6.2 为 Detail（非 Tabs）。
    let path_tabs = find("wf.path.tabs").expect("wf.path.tabs 应存在");
    let table = to_table(&tabs_130(), path_tabs, None);
    assert_eq!(column_keys(&table), vec!["field", "value"]);
    assert_detail_fields(
        &table,
        &[
            "canEdit",
            "detachable",
            "formId",
            "isBill",
            "isFree",
            "isXmlExport",
            "tabs",
            "version",
            "workflowName",
        ],
    );
    assert_eq!(row_by_field(&table, "formId").cells[1], "-1189");
    assert_eq!(row_by_field(&table, "isBill").cells[1], "1");
    assert_eq!(row_by_field(&table, "workflowName").cells[1], "示例流程");
    assert_eq!(row_by_field(&table, "canEdit").cells[1], "true");
    assert_eq!(row_by_field(&table, "isXmlExport").cells[1], "false");
    let tabs_row = row_by_field(&table, "tabs");
    let compact = serde_json::to_string(&tabs_130()["tabs"]).expect("序列化 tabs");
    let expected_cell: String = compact.chars().take(200).collect();
    assert_eq!(
        tabs_row.cells[1], expected_cell,
        "嵌套数组详情值 = 紧凑 JSON 截断 200 字符（本样本 195 字符，未触发截断）"
    );
    assert!(
        compact.chars().count() <= 200,
        "样本长度应不超 200（否则需改用截断断言）"
    );
    assert_eq!(
        tabs_row.raw["tabs"].as_array().map(Vec::len),
        Some(2),
        "raw 保留完整数组"
    );

    // Tabs 管线：#121 走 parse_tabs。
    let tabs_item = find("wf.form.tabs").expect("wf.form.tabs 应存在");
    let table = to_table(&tabs_121(), tabs_item, None);
    assert_column_key_set(
        &table,
        &["title", "color", "groupid", "showcount", "viewcondition"],
    );
    assert_eq!(table.rows.len(), 2);

    // AppTree 无 appList → 空表（由 exec 回退 parse_detail）。
    let app_item = find("cube.app.list").expect("cube.app.list 应存在");
    let table = to_table(&json!({"status": "1"}), app_item, None);
    assert!(table.columns.is_empty());
    assert!(table.rows.is_empty());

    // Rows 非数组 → parse_detail。
    let form_item = find("cube.form.list").expect("cube.form.list 应存在");
    let table = to_table(&json!({"formList": {}}), form_item, None);
    assert_eq!(column_keys(&table), vec!["field", "value"]);

    // InlineTable 无 columns/datas → parse_detail。
    let codeset = find("wf.path.codeset").expect("wf.path.codeset 应存在");
    let table = to_table(&json!({"status": "1"}), codeset, None);
    assert_eq!(column_keys(&table), vec!["field", "value"]);
    assert_eq!(cell_strs(&table.rows[0]), vec!["status", "1"]);

    // InlineTable 有 columns+datas → parse_table_data。
    let table = to_table(&codeset_inline_285(), codeset, None);
    assert_eq!(
        column_keys(&table),
        vec!["fieldType", "fieldInfo", "showInfo"]
    );

    // Rows 正常 → parse_rows。
    let mode_item = find("cube.mode.list").expect("cube.mode.list 应存在");
    let table = to_table(&mode_list_374(), mode_item, None);
    assert_eq!(table.columns.len(), 7);
    assert_eq!(table.rows.len(), 2);
}

// ---------------------------------------------------------------------------
// 条件元数据（parse_conditions / conditions_to_table）
// ---------------------------------------------------------------------------

#[test]
fn parse_conditions_form_field_16_maps_kinds_and_options() {
    let groups = parse_conditions(&role_cond_16());
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].title.as_deref(), Some("查询条件"));

    let fields = &groups[0].fields;
    assert_eq!(fields.len(), 6);
    assert_eq!(
        fields.iter().map(|f| f.label.as_str()).collect::<Vec<_>>(),
        vec!["角色名称", "成员", "权限名称", "说明", "类型", "所属机构"]
    );
    assert_eq!(
        fields.iter().map(|f| f.key.as_str()).collect::<Vec<_>>(),
        vec![
            "roleName",
            "roleMember",
            "rightId",
            "roleMemo",
            "roleType",
            "subCompanyId"
        ]
    );
    assert_eq!(
        fields.iter().map(|f| f.kind).collect::<Vec<_>>(),
        vec![
            ConditionKind::Input,
            ConditionKind::Browser,
            ConditionKind::Browser,
            ConditionKind::Input,
            ConditionKind::Select,
            ConditionKind::Browser,
        ]
    );
    assert_eq!(
        fields[4].options,
        vec![
            ConditionOption {
                key: "".into(),
                label: "全部".into(),
                selected: false
            },
            ConditionOption {
                key: "0".into(),
                label: "赋权角色".into(),
                selected: false
            },
            ConditionOption {
                key: "1".into(),
                label: "分权角色".into(),
                selected: false
            },
        ]
    );
    for (index, field) in fields.iter().enumerate() {
        if index != 4 {
            assert!(
                field.options.is_empty(),
                "非下拉字段不应有选项：{}",
                field.label
            );
        }
    }
}

#[test]
fn conditions_to_table_renders_kind_and_options_text() {
    let groups = parse_conditions(&role_cond_16());
    let table = conditions_to_table(&groups);

    assert_eq!(
        column_keys(&table),
        vec!["group", "label", "key", "kind", "options"]
    );
    assert_eq!(
        column_titles(&table),
        vec!["分组", "标签", "字段键", "类型", "可选值"]
    );
    assert_eq!(table.rows.len(), 6);

    assert_eq!(
        cell_strs(&table.rows[0]),
        vec!["查询条件", "角色名称", "roleName", "文本输入", ""]
    );
    assert_eq!(
        cell_strs(&table.rows[1]),
        vec!["查询条件", "成员", "roleMember", "浏览按钮", ""]
    );
    assert_eq!(
        cell_strs(&table.rows[4]),
        vec![
            "查询条件",
            "类型",
            "roleType",
            "下拉选择",
            "=全部; 0=赋权角色; 1=分权角色"
        ]
    );
    assert_eq!(
        cell_strs(&table.rows[5]),
        vec!["查询条件", "所属机构", "subCompanyId", "浏览按钮", ""]
    );

    let raw = &table.rows[4].raw;
    assert_eq!(raw["group"], "查询条件");
    assert_eq!(raw["label"], "类型");
    assert_eq!(raw["key"], "roleType");
    assert_eq!(raw["kind"], "下拉选择");
    assert_eq!(
        raw["options"],
        json!([
            {"key": "", "label": "全部", "selected": false},
            {"key": "0", "label": "赋权角色", "selected": false},
            {"key": "1", "label": "分权角色", "selected": false}
        ])
    );
}

#[test]
fn parse_conditions_conditioninfo_120_has_no_group_title_and_preset_selection() {
    let groups = parse_conditions(&path_cond_120());
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].title, None, "分组无 title → None");

    let fields = &groups[0].fields;
    assert_eq!(
        fields
            .iter()
            .map(|f| (f.label.as_str(), f.key.as_str(), f.kind))
            .collect::<Vec<_>>(),
        vec![
            ("路径名称", "workflowName", ConditionKind::Input),
            ("路径类型", "workflowType", ConditionKind::Browser),
            ("对应表单", "workflowFormId", ConditionKind::Browser),
            ("流程状态", "workflowStatus", ConditionKind::Select),
        ]
    );
    let status = &fields[3];
    assert_eq!(status.options.len(), 5);
    assert_eq!(
        status.options[0],
        ConditionOption {
            key: "0".into(),
            label: "全部".into(),
            selected: true
        }
    );
    assert!(status.options[1..].iter().all(|o| !o.selected));

    let table = conditions_to_table(&groups);
    assert_eq!(table.rows.len(), 4);
    assert_eq!(table.rows[0].cells[0], "", "无标题分组的分组列为空串");
    let status_row = table
        .rows
        .iter()
        .find(|r| r.cells[2] == "workflowStatus")
        .expect("应有 workflowStatus 行");
    assert_eq!(
        status_row.cells[4],
        "0=全部; 1=有效/测试; 2=有效; 3=测试; 4=无效"
    );
    assert_eq!(status_row.raw["group"], Value::Null);
    assert_eq!(status_row.raw["options"][0]["selected"], true);
}

#[test]
fn parse_conditions_top_level_condition_864() {
    let groups = parse_conditions(&datasource_cond_864());
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].title.as_deref(), Some("搜索条件"));
    let fields = &groups[0].fields;
    assert_eq!(fields.len(), 4);
    assert_eq!(
        fields
            .iter()
            .map(|f| (f.label.as_str(), f.key.as_str(), f.kind))
            .collect::<Vec<_>>(),
        vec![
            ("数据源名称", "pointid", ConditionKind::Input),
            ("数据库类型", "type", ConditionKind::Select),
            ("连接url", "iscluster", ConditionKind::Select),
            ("连接池", "usepool", ConditionKind::Select),
        ]
    );
    assert_eq!(fields[1].options.len(), 3);
    assert_eq!(
        fields[1]
            .options
            .iter()
            .map(|o| o.key.as_str())
            .collect::<Vec<_>>(),
        vec!["sqlserver", "sqlserver2005", "sqlserver2008"]
    );
    assert_eq!(fields[2].options.len(), 3);
    assert_eq!(fields[3].options.len(), 3);
}

#[test]
fn parse_conditions_nested_data_condition_878() {
    let groups = parse_conditions(&ldap_cond_878());
    assert_eq!(groups.len(), 1, "顶层无条件载体时应读取 data.condition");
    assert_eq!(groups[0].title, None);
    let fields = &groups[0].fields;
    assert_eq!(
        fields
            .iter()
            .map(|f| (f.label.as_str(), f.key.as_str(), f.kind))
            .collect::<Vec<_>>(),
        vec![
            ("名称", "ldapname", ConditionKind::Input),
            ("标识", "ldapid", ConditionKind::Input),
            ("类型", "ldaptype", ConditionKind::Select),
        ]
    );
    let ldap_type = &fields[2];
    assert_eq!(
        ldap_type
            .options
            .iter()
            .map(|o| (o.key.as_str(), o.label.as_str(), o.selected))
            .collect::<Vec<_>>(),
        vec![
            ("", "全部", false),
            ("AD", "AD", false),
            ("OpenLDAP", "OpenLDAP", false),
            ("SunOne", "SunOne", false)
        ]
    );
    assert_eq!(fields[0].label, "名称", "label 有值时不回退 domkey");
}

#[test]
fn parse_conditions_boundary_constructed_filters_and_fallbacks() {
    let groups = parse_conditions(&cond_boundary_constructed());
    assert_eq!(groups.len(), 2, "无字段分组被跳过");

    assert_eq!(groups[0].title.as_deref(), Some("构造样本"));
    let fields = &groups[0].fields;
    assert_eq!(fields.len(), 4, "hide:true 与 belong:MOBILE 被过滤");
    assert_eq!(
        fields
            .iter()
            .map(|f| (f.label.as_str(), f.key.as_str(), f.kind))
            .collect::<Vec<_>>(),
        vec![
            ("noLabel", "noLabel", ConditionKind::Input),
            ("未命名", "", ConditionKind::Input),
            ("多键", "firstKey", ConditionKind::Select),
            ("日期", "dateType", ConditionKind::Other),
        ]
    );
    let multi = &fields[2];
    assert_eq!(
        multi.options,
        vec![
            ConditionOption {
                key: "a".into(),
                label: "甲".into(),
                selected: true
            },
            ConditionOption {
                key: "c".into(),
                label: "c".into(),
                selected: false
            },
        ],
        "visible:false 跳过；showname 空回退 key"
    );

    assert_eq!(groups[1].title, None);
    assert_eq!(groups[1].fields.len(), 1);
    assert_eq!(groups[1].fields[0].label, "单字段");
    assert_eq!(groups[1].fields[0].key, "solo");
    assert_eq!(groups[1].fields[0].kind, ConditionKind::Browser);

    let table = conditions_to_table(&groups);
    assert_eq!(table.rows.len(), 5);
    assert_eq!(
        cell_strs(&table.rows[3]),
        vec!["构造样本", "日期", "dateType", "其他", ""]
    );
    assert_eq!(
        cell_strs(&table.rows[4]),
        vec!["", "单字段", "solo", "浏览按钮", ""]
    );
}

#[test]
fn parse_conditions_carrier_priority_and_conditions_key() {
    // 顶层载体优先于 data 嵌套。
    let both = json!({
        "conditioninfo": [{"title": "顶层", "items": [{"label": "顶层字段", "domkey": ["top"], "conditionType": "INPUT"}]}],
        "data": {"condition": [{"title": "嵌套", "items": [{"label": "嵌套字段", "domkey": ["nested"], "conditionType": "INPUT"}]}]}
    });
    let groups = parse_conditions(&both);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].title.as_deref(), Some("顶层"));
    assert_eq!(groups[0].fields[0].key, "top");

    // 顶层数组为空时回退 data 下（find_condition_array 只接受非空数组）。
    let empty_top = json!({
        "conditioninfo": [],
        "data": {"condition": [{"title": "嵌套", "items": [{"label": "嵌套字段", "domkey": ["nested"], "conditionType": "INPUT"}]}]}
    });
    let groups = parse_conditions(&empty_top);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].title.as_deref(), Some("嵌套"));
    assert_eq!(groups[0].fields[0].key, "nested");

    // conditions 载体键。
    let conds = json!({
        "conditions": [{"title": "条件组", "items": [{"label": "X", "domkey": ["x"], "conditionType": "SELECT"}]}]
    });
    let groups = parse_conditions(&conds);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].fields[0].kind, ConditionKind::Select);

    // 无元数据 → 空。
    assert!(parse_conditions(&json!({"status": "1"})).is_empty());
    assert!(parse_conditions(&json!({"conditioninfo": "bad"})).is_empty());
}

#[test]
fn to_table_conditions_pipeline_uses_conditions_table_and_falls_back_to_detail() {
    let item = find("sys.role.cond").expect("sys.role.cond 应存在");
    let table = to_table(&role_cond_16(), item, None);
    assert_eq!(
        column_keys(&table),
        vec!["group", "label", "key", "kind", "options"]
    );
    assert_eq!(table.rows.len(), 6);

    // 无元数据 → 回退 Detail。
    let table = to_table(&json!({"formName": "x"}), item, None);
    assert_eq!(column_keys(&table), vec!["field", "value"]);
    assert_eq!(cell_strs(&table.rows[0]), vec!["formName", "x"]);
}

#[test]
fn conditions_to_table_truncates_options_text_to_120_chars() {
    let options: Vec<Value> = (0..30)
        .map(|i| json!({"key": format!("key{i}"), "showname": format!("选项{i:02}"), "selected": false, "visible": true}))
        .collect();
    let v = json!({
        "conditioninfo": [{
            "title": "大选项集",
            "items": [{"label": "类型", "domkey": ["type"], "conditionType": "SELECT", "options": options}]
        }]
    });
    let groups = parse_conditions(&v);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].fields[0].options.len(), 30);
    let table = conditions_to_table(&groups);
    let text = &table.rows[0].cells[4];
    let full: String = groups[0].fields[0]
        .options
        .iter()
        .map(|o| format!("{}={}", o.key, o.label))
        .collect::<Vec<_>>()
        .join("; ");
    let expected: String = full.chars().take(120).collect();
    assert!(full.chars().count() > 120, "样本选项文本应超过 120 字符");
    assert_eq!(text, &expected, "可选值文本按字符截断到 120");
    assert_eq!(text.chars().count(), 120);
    assert_eq!(
        table.rows[0].raw["options"].as_array().map(Vec::len),
        Some(30)
    );
}

// ---------------------------------------------------------------------------
// strip_html
// ---------------------------------------------------------------------------

#[test]
fn strip_html_removes_tags_and_decodes_entities() {
    assert_eq!(
        strip_html("<a href='javascript:openDialog(1001);'>1001</a>"),
        "1001"
    );
    assert_eq!(
        strip_html(
            "<a href=\"javascript:workflowPathImportUtils.onEdit(9001,'示例流程');\">示例流程</a>"
        ),
        "示例流程"
    );
    assert_eq!(
        strip_html("a &amp; b &lt; c &gt; d &quot;e&quot; &#39;f&#39; g&nbsp;h"),
        "a & b < c > d \"e\" 'f' g h"
    );
    // 单遍处理：不二次解码 &amp;lt;。
    assert_eq!(strip_html("&amp;lt;"), "&lt;");
    // 非标签的 '<' 原样保留。
    assert_eq!(strip_html("a < b"), "a < b");
    assert_eq!(strip_html("x <3 y"), "x <3 y");
    // 未知实体原样保留。
    assert_eq!(strip_html("&unknown;"), "&unknown;");
    // 注释/声明/处理指令按标签剥离。
    assert_eq!(strip_html("<!DOCTYPE html><p>文本</p>"), "文本");
    assert_eq!(strip_html("<?xml version=\"1.0\"?><b>粗</b>"), "粗");
    // 纯文本无改动。
    assert_eq!(strip_html("纯文本"), "纯文本");
    assert_eq!(strip_html(""), "");
    // 未闭合标签：其后内容视为标签内部被剥离。
    assert_eq!(strip_html("前<b 后"), "前");
}

// ---------------------------------------------------------------------------
// CR-001 回归：嵌套 JSON 敏感键在单元格 / 详情值 / raw 中均被掩码
// ---------------------------------------------------------------------------

#[test]
fn cr001_nested_json_cells_are_masked_without_plaintext() {
    let v = json!({
        "columns": [{"dataIndex": "info", "title": "信息"}],
        "datas": [
            {"info": {"nested": {"password": "DEMO-PASSWORD", "token": "DEMO-TOKEN"}}},
            {"info": {"secret": "DEMO-SECRET", "items": [{"accessToken": "DEMO-ACCESS"}]}}
        ]
    });
    let table = parse_table_data(&v, &[]);
    let index = table
        .columns
        .iter()
        .position(|c| c.key == "info")
        .expect("info 列");
    for row in &table.rows {
        let text = &row.cells[index];
        assert!(text.contains(MASK), "单元格应含掩码：{text}");
        assert_no_plaintext(text, "嵌套 JSON 单元格");
        assert_no_plaintext(&row.raw.to_string(), "TableRow.raw");
    }
}

#[test]
fn cr001_detail_second_level_object_and_top_level_array_are_masked() {
    // 二级对象（baseInfo.nested）。
    let table = parse_detail(&json!({"baseInfo": {"nested": {"password": "DEMO-PASSWORD"}}}));
    let row = row_by_field(&table, "baseInfo.nested");
    assert_eq!(row.cells[0], "baseInfo.nested");
    assert!(
        row.cells[1].contains(MASK),
        "详情值应含掩码：{}",
        row.cells[1]
    );
    assert_no_plaintext(&row.cells[1], "二级对象详情值");
    assert_no_plaintext(&row.raw.to_string(), "二级对象详情 raw");

    // 顶层数组。
    let table =
        parse_detail(&json!({"list": [{"token": "DEMO-TOKEN"}, {"password": "DEMO-PASSWORD"}]}));
    let row = row_by_field(&table, "list");
    assert!(
        row.cells[1].contains(MASK),
        "数组详情值应含掩码：{}",
        row.cells[1]
    );
    assert_no_plaintext(&row.cells[1], "顶层数组详情值");
    assert_no_plaintext(&row.raw.to_string(), "顶层数组详情 raw");

    // 对象展开一级后子值为对象且含敏感键（baseInfo.detail = {"token": ...}）。
    let table = parse_detail(&json!({"baseInfo": {"detail": {"token": "DEMO-TOKEN"}}}));
    let row = row_by_field(&table, "baseInfo.detail");
    assert!(row.cells[1].contains(MASK));
    assert_no_plaintext(&row.cells[1], "嵌套对象详情值");
    assert_no_plaintext(&row.raw.to_string(), "嵌套对象详情 raw");
}

#[test]
fn cr001_rows_hint_and_tabs_nested_sensitive_values_are_masked() {
    let rows = parse_rows(
        &json!({"datas": [{"extra": {"pwd": "DEMO-PWD"}}]}),
        "",
        &[("extra", "扩展")],
    );
    assert_eq!(rows.rows[0].cells[0], "{\"pwd\":\"******\"}");
    assert_no_plaintext(&rows.rows[0].raw.to_string(), "parse_rows 嵌套 raw");

    let tabs = parse_tabs(&json!({"tabs": [{"title": "页签", "meta": {"secret": "DEMO-SECRET"}}]}));
    assert_no_plaintext(&tabs.rows[0].raw.to_string(), "parse_tabs 嵌套 raw");
    assert!(tabs.rows[0].raw.to_string().contains(MASK));

    // 响应整包 raw（exec 返回的 raw 形态）经 mask_value 后无明文。
    let resp = json!({
        "modeList": [{"name": "示例", "password": "DEMO-PASSWORD", "extra": {"token": "DEMO-TOKEN"}}]
    });
    let masked = mask_value(&resp);
    assert_no_plaintext(&masked.to_string(), "整包 raw");
    let table = parse_rows(&resp, "modeList", &[]);
    assert_no_plaintext(&table.rows[0].raw.to_string(), "parse_rows 行 raw");
}
