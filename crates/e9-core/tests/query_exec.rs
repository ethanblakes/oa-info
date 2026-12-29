//! 执行单测（tech-design §九 / fixtures-source.md §11）：
//! `query::exec` 的参数合并、GET/POST 构造、钻取参数解析与
//! `execute` 的 WeaTable 两段式请求序列、条件预取/内嵌、counts 降级、
//! 错误透传（401/403/非 JSON/网络/超时）与 Referer 头。
//!
//! 网络层使用 `tests/common` 的本地一次性 mock HTTP server（127.0.0.1 随机端口，
//! Drop 即停），不访问真实外网；请求/响应均为脱敏/构造数据（fixtures-source §11）。

mod common;

use std::time::Duration;

use common::*;
use e9_core::error::E9Error;
use e9_core::http::QUERY_REFERER;
use e9_core::query::exec::{
    build_filters, execute_conditions, query_path_with_random, DEFAULT_PAGE_SIZE,
};
use e9_core::query::parse::parse_app_tree;
use e9_core::query::{
    execute, find, mask_value, resolve_drill_params, ConditionKind, Drill, ExecuteRequest, Method,
    QueryItem,
};
use e9_core::SessionJar;
use serde_json::{json, Value};

/// 把 `&[(&str, &str)]` 转成 `Vec<(String, String)>`。
fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// 断言查询请求头：Referer 为 `<base>/wui/engine.html`，X-Requested-With 为 XMLHttpRequest。
fn assert_referer(req: &RecordedRequest, base: &str) {
    let expected = format!("{base}{QUERY_REFERER}");
    assert_eq!(
        req.header("referer"),
        Some(expected.as_str()),
        "Referer 应为 /wui/engine.html"
    );
    assert_eq!(req.header("x-requested-with"), Some("XMLHttpRequest"));
}

/// 空的用户筛选。
fn no_filters() -> Vec<(String, String)> {
    Vec::new()
}

/// 最小 WeaTable datas 响应（单列单行）。
fn minimal_datas() -> Value {
    json!({
        "columns": [{"dataIndex": "id", "title": "ID", "display": "true"}],
        "datas": [{"id": "1"}],
        "status": true
    })
}

/// 首页、无页面大小覆写、无游标的首查请求。
fn first_page<'a>(item: &'a QueryItem, filters: &'a [(String, String)]) -> ExecuteRequest<'a> {
    ExecuteRequest {
        item,
        filters,
        page: 1,
        page_size: None,
        data_key: None,
    }
}

// ---------------------------------------------------------------------------
// build_filters
// ---------------------------------------------------------------------------

#[test]
fn build_filters_fixed_is_not_overridable_and_defaults_apply() {
    let item = find("wf.path.list").expect("wf.path.list 应存在");

    // fixed 不可被用户筛选覆盖；default 被用户值覆盖。
    let out = build_filters(item, &pairs(&[("menuIds", "999"), ("workflowStatus", "2")])).unwrap();
    assert_eq!(
        out,
        pairs(&[
            ("menuIds", "10001,10023,120"),
            ("menuPathIds", "10001,10023,120"),
            ("workflowStatus", "2"),
        ])
    );

    // 无筛选 → fixed + default。
    let out = build_filters(item, &[]).unwrap();
    assert_eq!(
        out,
        pairs(&[
            ("menuIds", "10001,10023,120"),
            ("menuPathIds", "10001,10023,120"),
            ("workflowStatus", "0"),
        ])
    );

    // 额外筛选透传（保持顺序）；空值跳过；已有键不重复；fixed 不被覆盖。
    let out = build_filters(
        item,
        &pairs(&[
            ("menuIds", "999"),
            ("workflowName", "示例"),
            ("blank", "  "),
        ]),
    )
    .unwrap();
    assert_eq!(
        out,
        pairs(&[
            ("menuIds", "10001,10023,120"),
            ("menuPathIds", "10001,10023,120"),
            ("workflowStatus", "0"),
            ("workflowName", "示例"),
        ])
    );
}

#[test]
fn build_filters_default_from_appid_and_extra_passthrough() {
    let item = find("cube.mode.list").expect("cube.mode.list 应存在");

    // §11.1 样本：appidForAppname 空 → default_from 取 appid；非必填空省略；额外筛选透传。
    let out = build_filters(
        item,
        &pairs(&[
            ("appid", "48"),
            ("appidForAppname", ""),
            ("aLLorCurrentKey", ""),
            ("extraKey", "x"),
            ("emptyKey", "   "),
        ]),
    )
    .unwrap();
    assert_eq!(
        out,
        pairs(&[
            ("appid", "48"),
            ("appidForAppname", "48"),
            ("extraKey", "x"),
        ])
    );

    // 用户值 trim 后使用。
    let out = build_filters(item, &pairs(&[("appid", "  48  ")])).unwrap();
    assert_eq!(out, pairs(&[("appid", "48"), ("appidForAppname", "48")]));

    // 显式提供 appidForAppname 时优先于 default_from。
    let out = build_filters(item, &pairs(&[("appid", "48"), ("appidForAppname", "77")])).unwrap();
    assert_eq!(out, pairs(&[("appid", "48"), ("appidForAppname", "77")]));

    // 重复用户筛选键以首个为准；额外筛选与已有键同名时跳过。
    let out = build_filters(item, &pairs(&[("appid", "48"), ("appid", "99")])).unwrap();
    assert_eq!(out, pairs(&[("appid", "48"), ("appidForAppname", "48")]));
    // 用户显式提供的 appidForAppname 优先于 default_from，重复键以首个为准。
    let out = build_filters(
        item,
        &pairs(&[
            ("appid", "48"),
            ("appidForAppname", "x"),
            ("appidForAppname", "y"),
        ]),
    )
    .unwrap();
    assert_eq!(out, pairs(&[("appid", "48"), ("appidForAppname", "x")]));
}

#[test]
fn build_filters_missing_required_returns_missing_param_with_label() {
    let item = find("cube.mode.list").expect("cube.mode.list 应存在");
    let err = build_filters(item, &[]).unwrap_err();
    assert!(
        matches!(&err, E9Error::MissingParam(label) if label == "应用 ID"),
        "实际：{err:?}"
    );
    assert_eq!(err.to_string(), "请填写必填参数：应用 ID。");

    // 必填参数为纯空白同样视为缺失。
    let err = build_filters(item, &pairs(&[("appid", "   ")])).unwrap_err();
    assert!(matches!(&err, E9Error::MissingParam(label) if label == "应用 ID"));

    // fixed 与必填组合：wf.path.xml。
    let xml = find("wf.path.xml").expect("wf.path.xml 应存在");
    let err = build_filters(xml, &[]).unwrap_err();
    assert!(matches!(&err, E9Error::MissingParam(label) if label == "工作流 ID"));
    let out = build_filters(xml, &pairs(&[("workflowId", "7")])).unwrap();
    assert_eq!(
        out,
        pairs(&[("backstageReadOnly", "true"), ("workflowId", "7")])
    );

    // default 生效：wf.form.tabs 的 isBill 默认 1。
    let tabs = find("wf.form.tabs").expect("wf.form.tabs 应存在");
    let out = build_filters(tabs, &pairs(&[("formId", "1")])).unwrap();
    assert_eq!(out, pairs(&[("formId", "1"), ("isBill", "1")]));

    // fixed 常量参数排在 params 之前：wf.form.select.items。
    let items = find("wf.form.select.items").expect("wf.form.select.items 应存在");
    let out = build_filters(items, &pairs(&[("id", "104")])).unwrap();
    assert_eq!(
        out,
        pairs(&[
            ("pid", "0"),
            ("statelev", "1"),
            ("is_multilang_set", "1"),
            ("id", "104"),
        ])
    );
}

// ---------------------------------------------------------------------------
// query_path_with_random / resolve_drill_params
// ---------------------------------------------------------------------------

#[test]
fn query_path_with_random_appends_millis_only_for_get() {
    assert_eq!(
        query_path_with_random(
            "/api/cube/mode/app/getAppList",
            Method::Get,
            1_700_000_000_000
        ),
        "/api/cube/mode/app/getAppList?__random__=1700000000000"
    );
    assert_eq!(
        query_path_with_random(
            "/api/cube/mode/mode/getModeList?appid=48&appidForAppname=48&aLLorCurrentKey=",
            Method::Get,
            1_700_000_000_000
        ),
        "/api/cube/mode/mode/getModeList?appid=48&appidForAppname=48&aLLorCurrentKey=&__random__=1700000000000"
    );
    assert_eq!(
        query_path_with_random(
            "/api/workflow/layout/getXml",
            Method::Post,
            1_700_000_000_000
        ),
        "/api/workflow/layout/getXml",
        "POST 原样返回（不追加 __random__）"
    );
    // 已以 ? 或 & 结尾时不再补分隔符。
    assert_eq!(
        query_path_with_random("/api/x?", Method::Get, 5),
        "/api/x?__random__=5"
    );
    assert_eq!(
        query_path_with_random("/api/x?a=1&", Method::Get, 5),
        "/api/x?a=1&__random__=5"
    );
}

#[test]
fn resolve_drill_params_supports_row_candidates_param_and_const_in_order() {
    let drill = Drill {
        label: "测试钻取",
        target: "target.item",
        params: &[
            ("workflowId", "row:randomFieldId"),
            ("formId", "row:formId"),
            ("isBill", "const:1"),
            ("targetName", "const:"),
            ("appid", "param:appid"),
            ("nodeid", "row:randomFieldId|id"),
        ],
    };
    let row = json!({"randomFieldId": "9001", "formId": "-1001"});

    // §11.3 样本：全部命中，按 drill.params 顺序输出；const: 空串仍输出。
    assert_eq!(
        resolve_drill_params(&drill, &row, &pairs(&[("appid", "48")])),
        pairs(&[
            ("workflowId", "9001"),
            ("formId", "-1001"),
            ("isBill", "1"),
            ("targetName", ""),
            ("appid", "48"),
            ("nodeid", "9001"),
        ])
    );

    // 数字 / 布尔标量转字符串。
    let numeric = Drill {
        label: "x",
        target: "t",
        params: &[("roleId", "row:id")],
    };
    assert_eq!(
        resolve_drill_params(&numeric, &json!({"id": 1512}), &[]),
        pairs(&[("roleId", "1512")])
    );
    let boolean = Drill {
        label: "x",
        target: "t",
        params: &[("flag", "row:flag")],
    };
    assert_eq!(
        resolve_drill_params(&boolean, &json!({"flag": true}), &[]),
        pairs(&[("flag", "true")])
    );

    // 候选顺序：首个非空命中。
    let candidates = Drill {
        label: "x",
        target: "t",
        params: &[("k", "row:address|id")],
    };
    assert_eq!(
        resolve_drill_params(&candidates, &json!({"address": "", "id": "7"}), &[]),
        pairs(&[("k", "7")])
    );
    assert_eq!(
        resolve_drill_params(&candidates, &json!({"address": 12, "id": "7"}), &[]),
        pairs(&[("k", "12")])
    );
    assert_eq!(
        resolve_drill_params(&candidates, &json!({"address": "  ", "id": "7"}), &[]),
        pairs(&[("k", "7")]),
        "空白候选跳过"
    );

    // 无命中：仅 const 输出。
    assert_eq!(
        resolve_drill_params(&drill, &json!({}), &[]),
        pairs(&[("isBill", "1"), ("targetName", "")])
    );

    // param 来源为空 / 缺失 → 不输出。
    let param_only = Drill {
        label: "x",
        target: "t",
        params: &[("a", "param:appid"), ("b", "param:missing")],
    };
    assert!(resolve_drill_params(&param_only, &json!({}), &pairs(&[("appid", "  ")])).is_empty());

    // 未知前缀跳过，不 panic。
    let unknown = Drill {
        label: "x",
        target: "t",
        params: &[("a", "foo:bar"), ("b", "const:ok")],
    };
    assert_eq!(
        resolve_drill_params(&unknown, &json!({}), &[]),
        pairs(&[("b", "ok")])
    );

    // 目录实际钻取：wf.path.list → wf.node.list（workflowId = row:randomFieldId）。
    let path_list = find("wf.path.list").expect("wf.path.list 应存在");
    let node_drill = path_list
        .drills
        .iter()
        .find(|d| d.target == "wf.node.list")
        .expect("wf.node.list 钻取应存在");
    assert_eq!(
        resolve_drill_params(node_drill, &json!({"randomFieldId": "9001"}), &[]),
        pairs(&[("workflowId", "9001")])
    );

    // wf.path.list 行 → 表单字段（表结构）：formId / workflowId / isBill=1。
    let fields_drill = path_list
        .drills
        .iter()
        .find(|d| d.target == "wf.form.fields")
        .expect("wf.form.fields 钻取应存在");
    assert_eq!(
        resolve_drill_params(
            fields_drill,
            &json!({"formId": "-1001", "randomFieldId": "9001"}),
            &[]
        ),
        pairs(&[("formId", "-1001"), ("workflowId", "9001"), ("isBill", "1"),])
    );

    // cube.app.list 行 → 模块列表：appid = row:appid|key|id（AppTree raw 已合并 appid）。
    let app_list = parse_app_tree(&json!({
        "appList": [{
            "haschild": true, "name": "根", "domid": "1", "id": "1", "key": "1",
            "childs": [{"haschild": false, "name": "子", "domid": "2", "id": "2", "key": "2"}]
        }]
    }));
    let app_raw = &app_list.rows[0].raw;
    let app_item = find("cube.app.list").expect("cube.app.list 应存在");
    let mode_drill = app_item
        .drills
        .iter()
        .find(|d| d.target == "cube.mode.list")
        .expect("cube.mode.list 钻取应存在");
    assert_eq!(
        resolve_drill_params(mode_drill, app_raw, &[]),
        pairs(&[("appid", "2")])
    );

    // cube.mode.list 行 → 模块详情：appid=param:appid、modeid=row:key|domid。
    let mode_item = find("cube.mode.list").expect("cube.mode.list 应存在");
    let info_drill = mode_item
        .drills
        .iter()
        .find(|d| d.target == "cube.mode.info")
        .expect("cube.mode.info 钻取应存在");
    assert_eq!(
        resolve_drill_params(
            info_drill,
            &json!({"domid": "105", "key": "105"}),
            &pairs(&[("appid", "48")])
        ),
        pairs(&[("appid", "48"), ("modeid", "105")])
    );

    // wf.node.list 行 → 前附加操作：workflowId=param、nodeid=row、ispreoperator=1。
    let node_item = find("wf.node.list").expect("wf.node.list 应存在");
    let pre_drill = node_item
        .drills
        .iter()
        .find(|d| d.target == "wf.node.pre.addin")
        .expect("wf.node.pre.addin 钻取应存在");
    assert_eq!(
        resolve_drill_params(
            pre_drill,
            &json!({"randomFieldId": "77"}),
            &pairs(&[("workflowId", "9001")])
        ),
        pairs(&[
            ("workflowId", "9001"),
            ("nodeid", "77"),
            ("ispreoperator", "1"),
        ])
    );
}

// ---------------------------------------------------------------------------
// execute：WeaTable 两段式
// ---------------------------------------------------------------------------

#[test]
fn execute_wea_table_first_query_runs_condition_entry_datas_counts_in_order() {
    let datas = json!({
        "columns": [
            {"dataIndex": "id", "title": "ID", "display": "true"},
            {"dataIndex": "rolesmark", "title": "角色名称", "display": "true"}
        ],
        "datas": [{
            "id": "1001",
            "idspan": "<a href='javascript:openDialog(1001);'>1001</a>",
            "rolesmark": "示例角色"
        }],
        "pageSize": "100",
        "status": true
    });
    let datas_for_handler = datas.clone();
    let server = spawn(move |req| match req.path_only() {
        "/api/hrm/role/getRoleSetCondition" => MockResponse::json_value(&json!({
            "formField": [{"title": "查询条件", "items": [
                {"label": "角色名称", "domkey": ["roleName"], "conditionType": "INPUT"}
            ]}],
            "status": "1"
        })),
        "/api/hrm/role/getRoleSetList" => MockResponse::json_value(&json!({
            "sessionkey": "DEMO-SESSION-KEY-0001",
            "status": "1"
        })),
        "/api/ec/dev/table/datas" => MockResponse::json_value(&datas_for_handler),
        "/api/ec/dev/table/counts" => {
            MockResponse::json_value(&json!({"count": 1463, "status": true}))
        }
        _ => MockResponse::status(404),
    });

    let client = oa_client(&server.base, &SessionJar::new());
    let item = find("sys.role.list").expect("sys.role.list 应存在");
    let filters = pairs(&[("roleName", "示例角色")]);
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let outcome = execute(&client, &req).expect("execute 应成功");

    let recorded = server.recorded();
    let paths: Vec<&str> = recorded.iter().map(|r| r.path_only()).collect();
    assert_eq!(
        paths,
        vec![
            "/api/hrm/role/getRoleSetCondition",
            "/api/hrm/role/getRoleSetList",
            "/api/ec/dev/table/datas",
            "/api/ec/dev/table/counts",
        ],
        "首查顺序：条件预取 → 入口 → datas → counts"
    );

    // 1) 条件预取（GET + __random__ + Referer）。
    let cond_req = &recorded[0];
    assert_eq!(cond_req.method, "GET");
    assert!(
        cond_req.path.contains("__random__="),
        "条件预取 GET 应带 __random__：{}",
        cond_req.path
    );
    assert_referer(cond_req, &server.base);

    // 2) 入口（POST 表单，条件字段同值键透传）。
    let entry_req = &recorded[1];
    assert_eq!(entry_req.method, "POST");
    assert!(!entry_req.path.contains('?'), "POST 路径不带 query");
    assert_eq!(
        entry_req.form_value("roleName").as_deref(),
        Some("示例角色")
    );
    assert_referer(entry_req, &server.base);

    // 3) datas（dataKey/current/sortParams/pageSize）。
    let datas_req = &recorded[2];
    assert_eq!(datas_req.method, "POST");
    assert!(
        !datas_req.path.contains('?'),
        "datas 路径不带 query/__random__"
    );
    assert_eq!(
        datas_req.form_pairs(),
        pairs(&[
            ("dataKey", "DEMO-SESSION-KEY-0001"),
            ("current", "1"),
            ("sortParams", "[]"),
            ("pageSize", "20"),
        ]),
        "datas 表单字段与默认 pageSize"
    );
    assert!(
        datas_req
            .header("content-type")
            .unwrap_or_default()
            .starts_with("application/x-www-form-urlencoded"),
        "POST 表单 Content-Type：{:?}",
        datas_req.header("content-type")
    );
    assert_referer(datas_req, &server.base);

    // 4) counts（仅 dataKey）。
    let counts_req = &recorded[3];
    assert_eq!(
        counts_req.form_pairs(),
        pairs(&[("dataKey", "DEMO-SESSION-KEY-0001")])
    );
    assert_referer(counts_req, &server.base);

    // 结果。
    assert_eq!(outcome.page, 1);
    assert_eq!(outcome.page_size, 100, "响应 pageSize 字符串 → u32");
    assert_eq!(outcome.total, Some(1463));
    assert_eq!(outcome.data_key.as_deref(), Some("DEMO-SESSION-KEY-0001"));
    assert_eq!(
        outcome
            .columns
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>(),
        vec!["id", "rolesmark"]
    );
    assert_eq!(outcome.rows.len(), 1);
    assert_eq!(outcome.rows[0].cells, vec!["1001", "示例角色"]);
    assert_eq!(outcome.raw, mask_value(&datas));

    // 条件元数据来自预取条目。
    assert_eq!(outcome.conditions.len(), 1);
    assert_eq!(outcome.conditions[0].title.as_deref(), Some("查询条件"));
    assert_eq!(outcome.conditions[0].fields[0].key, "roleName");
}

#[test]
fn execute_wea_table_page_with_data_key_skips_entry_and_condition_prefetch() {
    let datas = json!({
        "columns": [{"dataIndex": "id", "title": "ID", "display": "true"}],
        "datas": [{"id": "2001"}],
        "pageSize": "50",
        "status": true
    });
    let datas_for_handler = datas.clone();
    let server = spawn(move |req| match req.path_only() {
        "/api/ec/dev/table/datas" => MockResponse::json_value(&datas_for_handler),
        "/api/ec/dev/table/counts" => {
            MockResponse::json_value(&json!({"count": 1463, "status": true}))
        }
        _ => MockResponse::status(404),
    });

    let client = oa_client(&server.base, &SessionJar::new());
    let item = find("sys.role.list").expect("sys.role.list 应存在");
    let filters = pairs(&[("roleName", "示例角色")]);
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 2,
        page_size: Some(50),
        data_key: Some("DEMO-KEY"),
    };
    let outcome = execute(&client, &req).expect("翻页应成功");

    let recorded = server.recorded();
    let paths: Vec<&str> = recorded.iter().map(|r| r.path_only()).collect();
    assert_eq!(
        paths,
        vec!["/api/ec/dev/table/datas", "/api/ec/dev/table/counts"],
        "data_key 复用：跳过条件预取与入口"
    );
    assert_eq!(
        recorded[0].form_pairs(),
        pairs(&[
            ("dataKey", "DEMO-KEY"),
            ("current", "2"),
            ("sortParams", "[]"),
            ("pageSize", "50"),
        ])
    );
    assert_referer(&recorded[0], &server.base);

    assert_eq!(outcome.page, 2);
    assert_eq!(outcome.page_size, 50);
    assert_eq!(outcome.total, Some(1463));
    assert_eq!(outcome.data_key.as_deref(), Some("DEMO-KEY"));
    assert!(outcome.conditions.is_empty(), "翻页不重取条件");
    assert_eq!(outcome.rows[0].cells, vec!["2001"]);
}

#[test]
fn execute_wea_table_page_size_falls_back_to_request_or_default_and_page_zero_is_one() {
    let handler = || {
        spawn(|req| match req.path_only() {
            "/api/workflow/nodeSet/getNodeSessionkey" => MockResponse::json_value(&json!({
                "sessionkey": "KEY-NODE",
                "status": "1"
            })),
            "/api/ec/dev/table/datas" => MockResponse::json_value(&json!({
                "columns": [{"dataIndex": "name", "title": "节点名称", "display": "true"}],
                "datas": [{"name": "示例节点"}]
            })),
            "/api/ec/dev/table/counts" => {
                MockResponse::json_value(&json!({"count": 1, "status": true}))
            }
            _ => MockResponse::status(404),
        })
    };
    let item = find("wf.node.list").expect("wf.node.list 应存在");
    let filters = pairs(&[("workflowId", "9001")]);

    // page = 0 按 1 处理；响应无 pageSize → 请求值（None → DEFAULT_PAGE_SIZE）。
    let server = handler();
    let client = oa_client(&server.base, &SessionJar::new());
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 0,
        page_size: None,
        data_key: None,
    };
    let outcome = execute(&client, &req).expect("execute 应成功");
    assert_eq!(outcome.page, 1, "page < 1 按 1 处理");
    assert_eq!(outcome.page_size, DEFAULT_PAGE_SIZE);
    assert_eq!(outcome.page_size, 20);
    let datas_req = server.find("/api/ec/dev/table/datas").expect("datas 请求");
    assert_eq!(datas_req.form_value("current").as_deref(), Some("1"));
    assert_eq!(datas_req.form_value("pageSize").as_deref(), Some("20"));
    let entry = server
        .find("/api/workflow/nodeSet/getNodeSessionkey")
        .expect("入口请求");
    assert_eq!(entry.method, "POST");
    assert_eq!(entry.form_value("workflowId").as_deref(), Some("9001"));
    assert_eq!(outcome.data_key.as_deref(), Some("KEY-NODE"));

    // 空白 data_key 视为缺失 → 重新走入口；请求 page_size=10 生效。
    let server = handler();
    let client = oa_client(&server.base, &SessionJar::new());
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: Some(10),
        data_key: Some("   "),
    };
    let outcome = execute(&client, &req).expect("execute 应成功");
    assert_eq!(server.count("/api/workflow/nodeSet/getNodeSessionkey"), 1);
    assert_eq!(
        server
            .find("/api/ec/dev/table/datas")
            .expect("datas 请求")
            .form_value("pageSize")
            .as_deref(),
        Some("10")
    );
    assert_eq!(outcome.page_size, 10, "响应无 pageSize → 请求值");
    assert_eq!(outcome.data_key.as_deref(), Some("KEY-NODE"));
}

#[test]
fn execute_wea_table_counts_failure_degrades_to_datas_count_or_none() {
    let item = find("wf.node.list").expect("wf.node.list 应存在");
    let filters = pairs(&[("workflowId", "1")]);

    // counts 500 → total 回退 datas["count"]，不报错。
    let server = spawn(|req| match req.path_only() {
        "/api/workflow/nodeSet/getNodeSessionkey" => MockResponse::json_value(&json!({
            "sessionkey": "K",
            "status": "1"
        })),
        "/api/ec/dev/table/datas" => MockResponse::json_value(&json!({
            "columns": [{"dataIndex": "id", "title": "ID", "display": "true"}],
            "datas": [{"id": "1"}],
            "count": 7,
            "status": true
        })),
        "/api/ec/dev/table/counts" => MockResponse::status(500),
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let outcome = execute(&client, &req).expect("counts HTTP 失败应降级而非报错");
    assert_eq!(outcome.total, Some(7), "回退 datas.count");
    assert_eq!(server.count("/api/ec/dev/table/counts"), 1);

    // counts 返回非 JSON → 同样降级；datas 无 count/total → total None。
    let server = spawn(|req| match req.path_only() {
        "/api/workflow/nodeSet/getNodeSessionkey" => MockResponse::json_value(&json!({
            "sessionkey": "K",
            "status": "1"
        })),
        "/api/ec/dev/table/datas" => MockResponse::json_value(&minimal_datas()),
        "/api/ec/dev/table/counts" => MockResponse::json("<html>login</html>"),
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());
    let outcome = execute(&client, &req).expect("counts 非 JSON 应降级");
    assert_eq!(outcome.total, None);
}

#[test]
fn execute_wea_table_counts_401_propagates_session_expired() {
    let server = spawn(|req| match req.path_only() {
        "/api/workflow/nodeSet/getNodeSessionkey" => MockResponse::json_value(&json!({
            "sessionkey": "K",
            "status": "1"
        })),
        "/api/ec/dev/table/datas" => MockResponse::json_value(&minimal_datas()),
        "/api/ec/dev/table/counts" => MockResponse::status(401),
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());
    let item = find("wf.node.list").expect("wf.node.list 应存在");
    let filters = pairs(&[("workflowId", "1")]);
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let err = execute(&client, &req).unwrap_err();
    assert!(matches!(err, E9Error::SessionExpired), "实际：{err:?}");
}

#[test]
fn execute_wea_table_embedded_conditions_are_used_without_prefetch() {
    // wf.form.select.list：condition_item = None，入口响应内嵌 conditioninfo。
    let server = spawn(|req| match req.path_only() {
        "/api/workflow/formManage/publicselect/getSelectList" => MockResponse::json_value(&json!({
            "sessionkey": "KEY-SELECT",
            "conditioninfo": [{"title": "基本信息", "items": [
                {"label": "名称", "domkey": ["name"], "conditionType": "INPUT"},
                {"label": "状态", "domkey": ["state"], "conditionType": "SELECT",
                 "options": [{"key": "1", "showname": "启用", "selected": true}]}
            ]}],
            "status": "1"
        })),
        "/api/ec/dev/table/datas" => MockResponse::json_value(&json!({
            "columns": [{"dataIndex": "id", "title": "ID", "display": "true"}],
            "datas": [{"id": "104"}],
            "pageSize": "20",
            "status": true
        })),
        "/api/ec/dev/table/counts" => {
            MockResponse::json_value(&json!({"count": 1, "status": true}))
        }
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());
    let item = find("wf.form.select.list").expect("wf.form.select.list 应存在");
    let filters = no_filters();
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let outcome = execute(&client, &req).expect("execute 应成功");

    let paths: Vec<String> = server
        .recorded()
        .iter()
        .map(|r| r.path_only().to_string())
        .collect();
    assert_eq!(
        paths,
        vec![
            "/api/workflow/formManage/publicselect/getSelectList",
            "/api/ec/dev/table/datas",
            "/api/ec/dev/table/counts",
        ],
        "condition_item 为 None 时不做条件预取"
    );
    assert_eq!(outcome.conditions.len(), 1);
    assert_eq!(outcome.conditions[0].title.as_deref(), Some("基本信息"));
    assert_eq!(outcome.conditions[0].fields.len(), 2);
    assert_eq!(outcome.conditions[0].fields[1].kind, ConditionKind::Select);
    assert_eq!(outcome.rows.len(), 1);
    assert_eq!(outcome.total, Some(1));
}

#[test]
fn execute_wea_table_embedded_conditions_override_prefetched_conditions() {
    let server = spawn(|req| match req.path_only() {
        "/api/hrm/role/getRoleSetCondition" => MockResponse::json_value(&json!({
            "formField": [{"title": "预取条件", "items": [
                {"label": "角色名称", "domkey": ["roleName"], "conditionType": "INPUT"}
            ]}],
            "status": "1"
        })),
        "/api/hrm/role/getRoleSetList" => MockResponse::json_value(&json!({
            "sessionkey": "KEY-ROLE",
            "conditioninfo": [{"title": "入口条件", "items": [
                {"label": "说明", "domkey": ["roleMemo"], "conditionType": "INPUT"}
            ]}],
            "status": "1"
        })),
        "/api/ec/dev/table/datas" => MockResponse::json_value(&json!({
            "columns": [{"dataIndex": "id", "title": "ID", "display": "true"}],
            "datas": [],
            "status": true
        })),
        "/api/ec/dev/table/counts" => {
            MockResponse::json_value(&json!({"count": 0, "status": true}))
        }
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());
    let item = find("sys.role.list").expect("sys.role.list 应存在");
    let filters = no_filters();
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let outcome = execute(&client, &req).expect("execute 应成功");
    assert_eq!(server.count("/api/hrm/role/getRoleSetCondition"), 1);
    assert_eq!(outcome.conditions.len(), 1);
    assert_eq!(
        outcome.conditions[0].title.as_deref(),
        Some("入口条件"),
        "入口响应内嵌条件优先于预取结果"
    );
    assert_eq!(outcome.conditions[0].fields[0].key, "roleMemo");
    assert_eq!(outcome.total, Some(0));
}

#[test]
fn execute_condition_prefetch_query_failed_is_ignored() {
    let server = spawn(|req| match req.path_only() {
        "/api/hrm/role/getRoleSetCondition" => MockResponse::json_value(&json!({
            "status": "0",
            "msg": "查询条件有误"
        })),
        "/api/hrm/role/getRoleSetList" => MockResponse::json_value(&json!({
            "sessionkey": "KEY-ROLE",
            "status": "1"
        })),
        "/api/ec/dev/table/datas" => MockResponse::json_value(&minimal_datas()),
        "/api/ec/dev/table/counts" => {
            MockResponse::json_value(&json!({"count": 1, "status": true}))
        }
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());
    let item = find("sys.role.list").expect("sys.role.list 应存在");
    let filters = no_filters();
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let outcome = execute(&client, &req).expect("条件预取失败不应导致首查失败");
    assert!(outcome.conditions.is_empty());
    assert_eq!(outcome.rows.len(), 1);
    assert_eq!(server.count("/api/hrm/role/getRoleSetCondition"), 1);
}

#[test]
fn execute_condition_prefetch_http_or_session_errors_propagate() {
    let item = find("sys.role.list").expect("sys.role.list 应存在");
    let filters = no_filters();

    // 401 → SessionExpired 透传，不再请求入口。
    let server = spawn(|req| match req.path_only() {
        "/api/hrm/role/getRoleSetCondition" => MockResponse::status(401),
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let err = execute(&client, &req).unwrap_err();
    assert!(matches!(err, E9Error::SessionExpired), "实际：{err:?}");
    assert_eq!(server.count("/api/hrm/role/getRoleSetList"), 0);

    // 500 → HttpStatus 透传。
    let server = spawn(|req| match req.path_only() {
        "/api/hrm/role/getRoleSetCondition" => MockResponse::status(500),
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());
    let err = execute(&client, &req).unwrap_err();
    assert!(matches!(err, E9Error::HttpStatus(500)), "实际：{err:?}");

    // 条件预取非 JSON → InvalidJson 透传。
    let server = spawn(|req| match req.path_only() {
        "/api/hrm/role/getRoleSetCondition" => MockResponse::json("not-json"),
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());
    let err = execute(&client, &req).unwrap_err();
    assert!(matches!(err, E9Error::InvalidJson), "实际：{err:?}");
}

#[test]
fn execute_wea_table_entry_failure_and_missing_key_errors() {
    let item = find("wf.node.list").expect("wf.node.list 应存在");
    let filters = pairs(&[("workflowId", "1")]);

    // 入口 status 失败 → QueryFailed（datas/counts 不再请求）。
    let server = spawn(|req| match req.path_only() {
        "/api/workflow/nodeSet/getNodeSessionkey" => MockResponse::json_value(&json!({
            "status": "0",
            "msg": "查询条件有误"
        })),
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());
    let err = execute(&client, &first_page(item, &filters)).unwrap_err();
    assert!(
        matches!(&err, E9Error::QueryFailed { msg } if msg == "查询条件有误"),
        "实际：{err:?}"
    );
    assert_eq!(err.to_string(), "查询失败：查询条件有误");
    assert_eq!(server.count("/api/ec/dev/table/datas"), 0);
    assert_eq!(server.count("/api/ec/dev/table/counts"), 0);

    // 入口缺 key 且无失败文案 → UnexpectedResponse。
    let server = spawn(|req| match req.path_only() {
        "/api/workflow/nodeSet/getNodeSessionkey" => {
            MockResponse::json_value(&json!({"status": "1"}))
        }
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());
    let err = execute(&client, &first_page(item, &filters)).unwrap_err();
    assert!(matches!(err, E9Error::UnexpectedResponse), "实际：{err:?}");

    // datas status 失败 → QueryFailed，且不请求 counts。
    let server = spawn(|req| match req.path_only() {
        "/api/workflow/nodeSet/getNodeSessionkey" => MockResponse::json_value(&json!({
            "sessionkey": "K",
            "status": "1"
        })),
        "/api/ec/dev/table/datas" => MockResponse::json_value(&json!({
            "status": false,
            "message": "会话已失效"
        })),
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());
    let err = execute(&client, &first_page(item, &filters)).unwrap_err();
    assert!(
        matches!(&err, E9Error::QueryFailed { msg } if msg == "会话已失效"),
        "实际：{err:?}"
    );
    assert_eq!(server.count("/api/ec/dev/table/counts"), 0);

    // 入口 401 → SessionExpired。
    let server = spawn(|_| MockResponse::status(401));
    let client = oa_client(&server.base, &SessionJar::new());
    let err = execute(&client, &first_page(item, &filters)).unwrap_err();
    assert!(matches!(err, E9Error::SessionExpired), "实际：{err:?}");
}

#[test]
fn execute_wea_table_datas_errors_propagate() {
    let item = find("wf.node.list").expect("wf.node.list 应存在");
    let filters = pairs(&[("workflowId", "1")]);

    let run = |datas_response: MockResponse| {
        let server = spawn(move |req| match req.path_only() {
            "/api/workflow/nodeSet/getNodeSessionkey" => MockResponse::json_value(&json!({
                "sessionkey": "K",
                "status": "1"
            })),
            "/api/ec/dev/table/datas" => datas_response.clone(),
            _ => MockResponse::status(404),
        });
        let client = oa_client(&server.base, &SessionJar::new());
        let req = ExecuteRequest {
            item,
            filters: &filters,
            page: 1,
            page_size: None,
            data_key: None,
        };
        (
            execute(&client, &req),
            server.count("/api/ec/dev/table/counts"),
        )
    };

    let (r, counts) = run(MockResponse::status(401));
    assert!(matches!(r, Err(E9Error::SessionExpired)), "实际：{r:?}");
    assert_eq!(counts, 0);

    let (r, _) = run(MockResponse::status(403));
    assert!(matches!(r, Err(E9Error::NoPermission)), "实际：{r:?}");

    let (r, _) = run(MockResponse::json("not-json"));
    assert!(matches!(r, Err(E9Error::InvalidJson)), "实际：{r:?}");

    let (r, _) = run(MockResponse::status(500));
    assert!(matches!(r, Err(E9Error::HttpStatus(500))), "实际：{r:?}");
}

// ---------------------------------------------------------------------------
// execute：非 WeaTable 单请求
// ---------------------------------------------------------------------------

#[test]
fn execute_single_get_rows_pipeline_encodes_query_and_outcome() {
    let resp = json!({
        "appName": "示例应用",
        "appid": "48",
        "status": "1",
        "modeList": [{
            "vformtype": "",
            "isvirtualform": "0",
            "subname": "uf_demo_a",
            "domid": "105",
            "name": "示例模块A",
            "virtualformtype": "",
            "key": "105"
        }]
    });
    let for_handler = resp.clone();
    let server = spawn(move |req| match req.path_only() {
        "/api/cube/mode/mode/getModeList" => MockResponse::json_value(&for_handler),
        _ => MockResponse::status(404),
    });

    let client = oa_client(&server.base, &SessionJar::new());
    let item = find("cube.mode.list").expect("cube.mode.list 应存在");
    let filters = pairs(&[("appid", "48"), ("extra", "示例 值")]);
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let outcome = execute(&client, &req).expect("execute 应成功");

    let recorded = server.recorded();
    assert_eq!(recorded.len(), 1, "Rows 管线单请求（无 condition_item）");
    let get = &recorded[0];
    assert_eq!(get.method, "GET");
    assert_eq!(get.path_only(), "/api/cube/mode/mode/getModeList");
    assert!(get.path.contains("appid=48"), "路径：{}", get.path);
    assert!(
        get.path.contains("appidForAppname=48"),
        "default_from 生效：{}",
        get.path
    );
    assert!(
        get.path.contains("extra=%E7%A4%BA%E4%BE%8B+%E5%80%BC"),
        "空格→+、中文 URL 编码：{}",
        get.path
    );
    assert!(
        !get.path.contains("aLLorCurrentKey"),
        "非必填空参数省略：{}",
        get.path
    );
    let (_, query) = get.path.split_once('?').expect("GET 应带 query");
    let mut query_pairs: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let random = query_pairs
        .iter()
        .find(|(k, _)| k == "__random__")
        .map(|(_, v)| v.clone());
    assert!(
        random
            .as_deref()
            .is_some_and(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit())),
        "__random__ 应为毫秒数字：{query}"
    );
    query_pairs.retain(|(k, _)| k != "__random__");
    assert_eq!(
        query_pairs,
        pairs(&[
            ("appid", "48"),
            ("appidForAppname", "48"),
            ("extra", "示例 值"),
        ])
    );
    assert_referer(get, &server.base);

    assert_eq!(outcome.page, 1);
    assert_eq!(
        outcome.page_size, 1,
        "非 WeaTable：page_size = rows.len().max(1)"
    );
    assert_eq!(outcome.total, Some(1));
    assert_eq!(outcome.data_key, None);
    assert!(outcome.conditions.is_empty());
    assert_eq!(outcome.columns.len(), 7);
    assert_eq!(outcome.rows.len(), 1);
    let name_index = outcome
        .columns
        .iter()
        .position(|c| c.key == "name")
        .expect("应推断出 name 列");
    assert_eq!(outcome.rows[0].cells[name_index], "示例模块A");
    assert_eq!(outcome.rows[0].raw, mask_value(&resp["modeList"][0]));
    assert_eq!(outcome.raw, mask_value(&resp));
}

#[test]
fn execute_single_missing_required_param_makes_no_request() {
    let server = spawn(|_| MockResponse::status(500));
    let client = oa_client(&server.base, &SessionJar::new());
    let item = find("cube.mode.list").expect("cube.mode.list 应存在");
    let filters = no_filters();
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let err = execute(&client, &req).unwrap_err();
    assert!(
        matches!(&err, E9Error::MissingParam(label) if label == "应用 ID"),
        "实际：{err:?}"
    );
    assert!(server.recorded().is_empty(), "必填缺失不应发出任何请求");
}

#[test]
fn execute_single_inline_table_post_and_embedded_conditions() {
    let server = spawn(|req| match req.path_only() {
        "/api/workflow/pathSet/codeSet/getCodeRegulateInfo" => MockResponse::json_value(&json!({
            "columns": [
                {"dataIndex": "fieldType", "title": ""},
                {"dataIndex": "fieldInfo", "title": ""},
                {"dataIndex": "showInfo", "title": ""}
            ],
            "datas": [{"fieldInfo": "CH_EXAMPLE_", "fieldType": "字符串1"}]
        })),
        "/api/workflow/formManage/publicselect/editselectItem" => {
            MockResponse::json_value(&json!({
                "conditioninfo": [{"title": "基本信息", "items": [
                    {"label": "名称", "domkey": ["name"], "conditionType": "INPUT"},
                    {"label": "描述", "domkey": ["desc"], "conditionType": "TEXTAREA"}
                ]}],
                "columns": [
                    {"dataIndex": "id", "title": "ID"},
                    {"dataIndex": "optiontext", "title": "可选项文字"}
                ],
                "datas": [{"id": "104", "optiontext": "示例选项"}]
            }))
        }
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());

    // #285 InlineTable POST（workflowId 必填）。
    let item = find("wf.path.codeset").expect("wf.path.codeset 应存在");
    let filters = pairs(&[("workflowId", "9001")]);
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let outcome = execute(&client, &req).expect("codeset 应成功");
    let post = server
        .find("/api/workflow/pathSet/codeSet/getCodeRegulateInfo")
        .expect("codeset 请求");
    assert_eq!(post.method, "POST");
    assert!(!post.path.contains('?'), "POST 不拼接 query/__random__");
    assert_eq!(post.form_pairs(), pairs(&[("workflowId", "9001")]));
    assert_referer(&post, &server.base);
    assert_eq!(
        outcome
            .columns
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>(),
        vec!["fieldType", "fieldInfo", "showInfo"]
    );
    assert_eq!(outcome.rows[0].cells, vec!["字符串1", "CH_EXAMPLE_", ""]);
    assert_eq!(outcome.page, 1);
    assert_eq!(outcome.page_size, 1);
    assert_eq!(outcome.total, Some(1));
    assert_eq!(outcome.data_key, None);
    assert!(outcome.conditions.is_empty());
    assert_eq!(outcome.raw["datas"][0]["fieldInfo"], "CH_EXAMPLE_");

    // #109 InlineTable GET（fixed 参数 + 必填 id）+ 内嵌条件。
    let item = find("wf.form.select.items").expect("wf.form.select.items 应存在");
    let filters = pairs(&[("id", "104")]);
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let outcome = execute(&client, &req).expect("select items 应成功");
    let get = server
        .find("/api/workflow/formManage/publicselect/editselectItem")
        .expect("select items 请求");
    assert_eq!(get.method, "GET");
    let (_, query) = get.path.split_once('?').expect("GET 带 query");
    let mut query_pairs: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    query_pairs.retain(|(k, _)| k != "__random__");
    assert_eq!(
        query_pairs,
        pairs(&[
            ("pid", "0"),
            ("statelev", "1"),
            ("is_multilang_set", "1"),
            ("id", "104"),
        ]),
        "fixed 参数在前，GET 参数 URL 编码"
    );
    assert_eq!(outcome.columns.len(), 2);
    assert_eq!(outcome.rows[0].cells, vec!["104", "示例选项"]);
    assert_eq!(outcome.conditions.len(), 1);
    assert_eq!(outcome.conditions[0].title.as_deref(), Some("基本信息"));
    assert_eq!(outcome.conditions[0].fields.len(), 2);
    assert_eq!(outcome.conditions[0].fields[1].kind, ConditionKind::Other);
}

#[test]
fn execute_single_app_tree_tabs_detail_and_conditions_pipelines() {
    let server = spawn(|req| match req.path_only() {
        "/api/cube/mode/app/getAppList" => MockResponse::json_value(&json!({
            "appList": [{
                "haschild": true, "name": "示例根应用", "domid": "1", "id": "1", "key": "1",
                "childs": [
                    {"haschild": false, "name": "示例子应用A", "domid": "2", "id": "2", "key": "2"},
                    {"haschild": false, "name": "示例子应用B", "domid": "9", "key": "9"}
                ]
            }],
            "status": "1"
        })),
        "/api/workflow/formSetting/list/getEditTabInfo" => MockResponse::json_value(&json!({
            "userRight": true,
            "datas": [
                {"color": "#000000", "groupid": "baseInfo", "showcount": true, "title": "基本信息", "viewcondition": 0},
                {"color": "#000000", "groupid": "eidtField", "showcount": true, "title": "编辑字段", "viewcondition": 1}
            ],
            "formName": ""
        })),
        "/api/workflow/layout/getXml" => MockResponse::json_value(&json!({
            "userRight": true,
            "xml": "<mxGraphModel><root/></mxGraphModel>",
            "isE9Save": true
        })),
        "/api/hrm/role/getRoleSetCondition" => MockResponse::json_value(&json!({
            "formField": [{"title": "查询条件", "items": [
                {"label": "角色名称", "domkey": ["roleName"], "conditionType": "INPUT"}
            ]}],
            "status": "1"
        })),
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());

    // AppTree：cube.app.list（from 空值省略；GET 带 __random__）。
    let item = find("cube.app.list").expect("cube.app.list 应存在");
    let filters = no_filters();
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let outcome = execute(&client, &req).expect("app list 应成功");
    assert_eq!(outcome.columns.len(), 5);
    assert_eq!(outcome.rows.len(), 2);
    assert_eq!(outcome.total, Some(2));
    assert_eq!(outcome.page_size, 2);
    assert_eq!(outcome.rows[0].raw["appid"], "2");
    let app_req = server
        .find("/api/cube/mode/app/getAppList")
        .expect("app list 请求");
    assert!(
        app_req.path.contains("__random__="),
        "GET 追加 __random__：{}",
        app_req.path
    );
    assert!(
        !app_req.path.contains("from="),
        "空 from 参数省略：{}",
        app_req.path
    );

    // Tabs：wf.form.tabs（formId 必填，isBill 默认 1）。
    let item = find("wf.form.tabs").expect("wf.form.tabs 应存在");
    let filters = pairs(&[("formId", "1")]);
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let outcome = execute(&client, &req).expect("tabs 应成功");
    assert_eq!(outcome.columns.len(), 5);
    assert_eq!(outcome.rows.len(), 2);
    assert_eq!(outcome.total, Some(2));
    assert_eq!(outcome.page_size, 2);
    assert_eq!(outcome.data_key, None);
    let tabs_req = server
        .find("/api/workflow/formSetting/list/getEditTabInfo")
        .expect("tabs 请求");
    assert_eq!(
        tabs_req.form_pairs(),
        pairs(&[("formId", "1"), ("isBill", "1")])
    );

    // Detail：wf.path.xml（fixed backstageReadOnly + 必填 workflowId）。
    let item = find("wf.path.xml").expect("wf.path.xml 应存在");
    let filters = pairs(&[("workflowId", "7")]);
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let outcome = execute(&client, &req).expect("xml 应成功");
    assert_eq!(
        outcome
            .columns
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>(),
        vec!["field", "value"]
    );
    assert_eq!(outcome.rows.len(), 3);
    assert_eq!(outcome.total, Some(3));
    assert_eq!(outcome.page_size, 3);
    assert_eq!(outcome.raw["xml"], "<mxGraphModel><root/></mxGraphModel>");
    let xml_req = server
        .find("/api/workflow/layout/getXml")
        .expect("xml 请求");
    assert_eq!(xml_req.method, "POST");
    assert_eq!(
        xml_req.form_pairs(),
        pairs(&[("backstageReadOnly", "true"), ("workflowId", "7")])
    );

    // Conditions 管线：sys.role.cond GET → 条件字段表 + outcome.conditions。
    let item = find("sys.role.cond").expect("sys.role.cond 应存在");
    let filters = no_filters();
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let outcome = execute(&client, &req).expect("cond 应成功");
    assert_eq!(
        outcome
            .columns
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>(),
        vec!["group", "label", "key", "kind", "options"]
    );
    assert_eq!(outcome.rows.len(), 1);
    assert_eq!(
        outcome.rows[0].cells,
        vec!["查询条件", "角色名称", "roleName", "文本输入", ""]
    );
    assert_eq!(outcome.total, Some(1));
    assert_eq!(outcome.page_size, 1);
    assert_eq!(outcome.conditions.len(), 1);
    assert_eq!(outcome.conditions[0].fields[0].key, "roleName");
}

#[test]
fn execute_single_unknown_structure_falls_back_to_detail() {
    // AppTree 响应无 appList → to_table 空表 → 回退 parse_detail。
    let server = spawn(|req| match req.path_only() {
        "/api/cube/mode/app/getAppList" => MockResponse::json_value(&json!({
            "status": "1",
            "note": "无 appList"
        })),
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());
    let item = find("cube.app.list").expect("cube.app.list 应存在");
    let filters = no_filters();
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };
    let outcome = execute(&client, &req).expect("未知结构应回退详情");
    assert_eq!(
        outcome
            .columns
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>(),
        vec!["field", "value"]
    );
    assert_eq!(outcome.rows.len(), 2);
    assert!(outcome
        .rows
        .iter()
        .any(|r| r.cells[0] == "note" && r.cells[1] == "无 appList"));
    assert_eq!(outcome.total, Some(2));
    assert_eq!(outcome.page_size, 2);
}

// ---------------------------------------------------------------------------
// execute 错误映射 + Referer + execute_conditions
// ---------------------------------------------------------------------------

#[test]
fn execute_maps_http_401_403_500_invalid_json_network_and_timeout() {
    let item = find("cube.app.list").expect("cube.app.list 应存在");
    let filters = no_filters();
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: None,
        data_key: None,
    };

    // 401 → SessionExpired。
    let server = spawn(|_| MockResponse::status(401));
    let client = oa_client(&server.base, &SessionJar::new());
    assert!(
        matches!(execute(&client, &req), Err(E9Error::SessionExpired)),
        "401 应映射 SessionExpired"
    );

    // 403 → NoPermission。
    let server = spawn(|_| MockResponse::status(403));
    let client = oa_client(&server.base, &SessionJar::new());
    assert!(
        matches!(execute(&client, &req), Err(E9Error::NoPermission)),
        "403 应映射 NoPermission"
    );

    // 其他非 2xx → HttpStatus。
    let server = spawn(|_| MockResponse::status(500));
    let client = oa_client(&server.base, &SessionJar::new());
    assert!(
        matches!(execute(&client, &req), Err(E9Error::HttpStatus(500))),
        "500 应映射 HttpStatus(500)"
    );

    // 非 JSON（登录页 HTML）→ InvalidJson。
    let server = spawn(|_| {
        MockResponse::json("<html><script>location.href='/wui/index.html'</script></html>")
    });
    let client = oa_client(&server.base, &SessionJar::new());
    assert!(
        matches!(execute(&client, &req), Err(E9Error::InvalidJson)),
        "非 JSON 应映射 InvalidJson"
    );

    // 网络断开（连接立即失败，非超时）→ Network。
    // 说明：Windows 回环上连接"已关闭端口"会重传 SYN 约 2s 才拒绝，恰好触发测试 client 的
    // 2s connect_timeout 而映射为 Timeout；端口 0 在本机立即返回 WSAEADDRNOTAVAIL，
    // 可稳定覆盖 Network 分支。
    let client = oa_client("http://127.0.0.1:0", &SessionJar::new());
    let network_result = execute(&client, &req);
    assert!(
        matches!(&network_result, Err(E9Error::Network)),
        "连接失败应映射 Network，实际：{network_result:?}"
    );

    // 超时 → Timeout。
    let server = spawn(|_| {
        std::thread::sleep(Duration::from_millis(400));
        MockResponse::json("{}")
    });
    let client = oa_client_timeout(&server.base, &SessionJar::new(), Duration::from_millis(80));
    assert!(
        matches!(execute(&client, &req), Err(E9Error::Timeout)),
        "读取超时应映射 Timeout"
    );
}

#[test]
fn execute_conditions_parses_metadata_and_tolerates_missing_required() {
    let server = spawn(|req| match req.path_only() {
        "/api/hrm/role/getRoleSetCondition" => MockResponse::json_value(&json!({
            "formField": [{"title": "查询条件", "items": [
                {"label": "角色名称", "domkey": ["roleName"], "conditionType": "INPUT"}
            ]}],
            "status": "1"
        })),
        _ => MockResponse::status(404),
    });
    let client = oa_client(&server.base, &SessionJar::new());
    let cond_item = find("sys.role.cond").expect("sys.role.cond 应存在");
    let groups = execute_conditions(&client, cond_item, &[]).expect("条件应解析成功");
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].title.as_deref(), Some("查询条件"));
    assert_eq!(groups[0].fields[0].key, "roleName");
    assert_referer(&server.recorded()[0], &server.base);

    // 必填缺失 → Ok(vec![])，不发请求。
    let xml_item = find("wf.path.xml").expect("wf.path.xml 应存在");
    let before = server.recorded().len();
    let groups = execute_conditions(&client, xml_item, &[]).expect("必填缺失按空处理");
    assert!(groups.is_empty());
    assert_eq!(server.recorded().len(), before, "缺必填不应发请求");

    // 失败 status → QueryFailed。
    let server = spawn(|_| MockResponse::json_value(&json!({"status": "0", "msg": "条件失败"})));
    let client = oa_client(&server.base, &SessionJar::new());
    let err = execute_conditions(&client, cond_item, &[]).unwrap_err();
    assert!(
        matches!(&err, E9Error::QueryFailed { msg } if msg == "条件失败"),
        "实际：{err:?}"
    );
}

#[test]
fn referer_header_override_and_invalid_fallback() {
    let server = spawn(|_| MockResponse::json("{}"));
    let client = oa_client(&server.base, &SessionJar::new());

    client
        .get_json_with_referer("/api/a", QUERY_REFERER)
        .expect("GET 应成功");
    let recorded = server.recorded();
    assert_eq!(
        recorded[0].header("referer"),
        Some(format!("{}{}", server.base, "/wui/engine.html").as_str())
    );

    client
        .post_json_with_referer("/api/b", &[("k", "v")], "/custom/page.html")
        .expect("POST 应成功");
    let recorded = server.recorded();
    assert_eq!(
        recorded[1].header("referer"),
        Some(format!("{}{}", server.base, "/custom/page.html").as_str()),
        "合法同源路径 Referer 透传"
    );
    assert_eq!(recorded[1].form_pairs(), pairs(&[("k", "v")]));

    // 非法 Referer（绝对 URL / 协议相对 / 无前导 / / 含 ://）回退登录 Referer。
    for bad in [
        "https://evil.example/x",
        "//evil.example/x",
        "wui/engine.html",
        "/ok://evil",
    ] {
        client
            .get_json_with_referer("/api/c", bad)
            .expect("GET 应成功");
        let recorded = server.recorded();
        let last = recorded.last().expect("应有请求记录");
        assert_eq!(
            last.header("referer"),
            Some(format!("{}{}", server.base, "/wui/index.html").as_str()),
            "非法 Referer {bad} 应回退登录 Referer"
        );
    }
}
