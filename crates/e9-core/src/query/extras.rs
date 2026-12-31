//! 补充 HAR（建模表单JS / 流程表单JS / 获取ecode）提取的只读查询函数与组合分析工具。
//!
//! 这些函数独立于 155 条静态目录，直接复用 [`OaClient`]（同源 Cookie jar + 脱敏日志）：
//! - 建模表单 JS：`GET /api/formmode/exceldesign/getE9Srcipts?layoutid=<id>`（自动 Base64 解码 `scriptstr`）
//! - 流程节点表单模式：`GET /api/workflow/nodeformedit/getModeInfo?workflowid=<wf>&nodeid=<node>&isMobile=false`
//! - 流程表单 JS：`POST /api/workflow/wfexceldesign/doLoadDesigner`（如返回编码脚本则自动调用 `decode`）
//! - ecode 文件夹/文件树/源码：`getFolders` / `tree` / `cloudstore/ecode/one` / `sysInfo`
//! - 流程全景概览：`workflow_overview`（流程基本信息 + 表结构字段 + 节点列表 + 节点前/后附加操作）

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde_json::{json, Value};

use crate::error::{E9Error, Result};
use crate::http::{OaClient, QUERY_REFERER};
use crate::query::exec::{execute, ExecuteRequest};
use crate::query::mask::mask_value;
use crate::query::types::QueryOutcome;
use crate::query::catalog::find;

/// 获取建模表单指定布局的 JS 脚本（自动 Base64 解码 `scriptstr`）。
///
/// 来源：`建模表单JS.har` → `GET /api/formmode/exceldesign/getE9Srcipts?layoutid=<id>`。
pub fn get_mode_form_js(client: &OaClient, layout_id: &str) -> Result<Value> {
    let layout_id = layout_id.trim();
    if layout_id.is_empty() {
        return Err(E9Error::MissingParam("layoutid".to_string()));
    }
    let path = format!(
        "/api/formmode/exceldesign/getE9Srcipts?layoutid={}&__random__={}",
        url_encode(layout_id),
        random_ts()
    );
    let mut raw = client.get_json_with_referer(&path, QUERY_REFERER)?;
    let scriptstr = raw
        .get("scriptstr")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let scripts_field = raw
        .get("scripts")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let decoded_scriptstr = decode_base64_utf8(&scriptstr);
    let decoded_scripts = if scripts_field.is_empty() {
        String::new()
    } else {
        decode_base64_utf8(&scripts_field)
    };
    raw = mask_value(&raw);
    Ok(json!({
        "layoutid": layout_id,
        "haveE8Script": raw.get("haveE8Script").cloned().unwrap_or(Value::Bool(false)),
        "decoded_script": if !decoded_scriptstr.is_empty() { decoded_scriptstr } else { decoded_scripts },
        "script_raw": scriptstr,
        "style_raw": raw.get("stylestr").cloned().unwrap_or(Value::String(String::new())),
        "raw": raw,
    }))
}

/// 获取流程节点的表单显示模板信息（含 `formid`、`mode.modeid` 即 `layoutid` 等）。
///
/// 来源：`流程表单JS.har` → `GET /api/workflow/nodeformedit/getModeInfo?workflowid=<wf>&nodeid=<node>&isMobile=false`。
pub fn get_workflow_node_mode_info(
    client: &OaClient,
    workflow_id: &str,
    node_id: &str,
) -> Result<Value> {
    let workflow_id = workflow_id.trim();
    let node_id = node_id.trim();
    if workflow_id.is_empty() {
        return Err(E9Error::MissingParam("workflowid".to_string()));
    }
    if node_id.is_empty() {
        return Err(E9Error::MissingParam("nodeid".to_string()));
    }
    let path = format!(
        "/api/workflow/nodeformedit/getModeInfo?workflowid={}&nodeid={}&isMobile=false&__random__={}",
        url_encode(workflow_id),
        url_encode(node_id),
        random_ts()
    );
    let raw = client.get_json_with_referer(&path, QUERY_REFERER)?;
    Ok(mask_value(&raw))
}

/// 解码流程表单设计器加密的 JS 字符串。
///
/// 来源：`流程表单JS.har` → `POST /api/workflow/wfexceldesign/decode`。
pub fn decode_workflow_script(client: &OaClient, content: &str) -> Result<String> {
    if content.trim().is_empty() {
        return Ok(String::new());
    }
    let resp = client.post_json_with_referer(
        "/api/workflow/wfexceldesign/decode",
        &[("content", content)],
        QUERY_REFERER,
    )?;
    Ok(resp
        .get("result")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string())
}

/// 获取流程指定节点表单模板的 JS 代码。
///
/// 若未传入 `layout_id` 或 `form_id`，会自动先调用 `getModeInfo` 解析。
/// 若设计器返回加密的 `scripts` / `initscripts`，自动调用 `wfexceldesign/decode` 解码。
pub fn get_workflow_form_js(
    client: &OaClient,
    workflow_id: &str,
    node_id: &str,
    form_id: Option<&str>,
    layout_id: Option<&str>,
    layout_type: &str,
    is_bill: &str,
) -> Result<Value> {
    let workflow_id = workflow_id.trim();
    let node_id = node_id.trim();
    if workflow_id.is_empty() {
        return Err(E9Error::MissingParam("workflowid".to_string()));
    }
    if node_id.is_empty() {
        return Err(E9Error::MissingParam("nodeid".to_string()));
    }

    let mut resolved_form_id = form_id.unwrap_or("").trim().to_string();
    let mut resolved_layout_id = layout_id.unwrap_or("").trim().to_string();
    let mut mode_info_snapshot: Option<Value> = None;

    if resolved_form_id.is_empty() || resolved_layout_id.is_empty() {
        let info = get_workflow_node_mode_info(client, workflow_id, node_id)?;
        if resolved_form_id.is_empty() {
            if let Some(fid) = info.get("formid").and_then(value_to_string_opt) {
                resolved_form_id = fid;
            }
        }
        if resolved_layout_id.is_empty() {
            // 常见位置：mode.modeid 或 layoutid
            if let Some(lid) = info
                .pointer("/mode/modeid")
                .or_else(|| info.get("layoutid"))
                .and_then(value_to_string_opt)
            {
                if lid != "-1" && lid != "0" {
                    resolved_layout_id = lid;
                }
            }
        }
        mode_info_snapshot = Some(info);
    }

    if resolved_layout_id.is_empty() {
        return Ok(json!({
            "workflowid": workflow_id,
            "nodeid": node_id,
            "formid": resolved_form_id,
            "layoutid": "",
            "message": "该节点未配置自定义 HTML/Excel 模板（或 modeid 为 -1），请指定 layoutid 或检查 mode_info。",
            "mode_info": mode_info_snapshot,
        }));
    }

    let resp = client.post_json_with_referer(
        "/api/workflow/wfexceldesign/doLoadDesigner",
        &[
            ("wfid", workflow_id),
            ("nodeid", node_id),
            ("formid", &resolved_form_id),
            ("isbill", is_bill),
            ("layouttype", layout_type),
            ("layoutid", &resolved_layout_id),
        ],
        QUERY_REFERER,
    )?;

    let layout_info = resp.get("layoutInfo").cloned().unwrap_or(Value::Null);
    let layout_name = layout_info
        .get("layoutname")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let scripts_raw = layout_info
        .get("scripts")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let initscripts_raw = layout_info
        .get("initscripts")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let scripts_decoded = if !scripts_raw.is_empty() && !scripts_raw.contains("<script") {
        decode_workflow_script(client, &scripts_raw).unwrap_or_else(|_| scripts_raw.clone())
    } else {
        scripts_raw.clone()
    };

    let initscripts_decoded = if !initscripts_raw.is_empty() && !initscripts_raw.contains("<script")
    {
        decode_workflow_script(client, &initscripts_raw)
            .unwrap_or_else(|_| initscripts_raw.clone())
    } else {
        initscripts_raw.clone()
    };

    Ok(json!({
        "workflowid": workflow_id,
        "nodeid": node_id,
        "formid": resolved_form_id,
        "layoutid": resolved_layout_id,
        "layoutname": layout_name,
        "layouttype": layout_type,
        "scripts": scripts_decoded,
        "initscripts": initscripts_decoded,
        "has_scripts": !scripts_decoded.trim().is_empty() || !initscripts_decoded.trim().is_empty(),
    }))
}

/// 获取 ecode 根文件夹列表。
///
/// 来源：`获取ecode.har` → `GET /api/ecode/type/getFolders`。
pub fn list_ecode_folders(client: &OaClient) -> Result<Value> {
    let path = format!("/api/ecode/type/getFolders?timestamp={}", random_ts());
    let raw = client.get_json_with_referer(&path, "/ecode/")?;
    Ok(mask_value(&raw))
}

/// 获取 ecode 指定文件夹（或根）的文件树。
///
/// 来源：`获取ecode.har` → `GET /api/ecode/type/tree?folderId=<>&typeId=<>`。
pub fn get_ecode_tree(client: &OaClient, folder_id: &str, type_id: &str) -> Result<Value> {
    let path = format!(
        "/api/ecode/type/tree?timestamp={}&folderId={}&typeId={}",
        random_ts(),
        url_encode(folder_id.trim()),
        url_encode(type_id.trim())
    );
    let raw = client.get_json_with_referer(&path, "/ecode/")?;
    Ok(mask_value(&raw))
}

/// 获取单个 ecode 文件的完整源码。
///
/// 来源：`获取ecode.har` → `GET /api/cloudstore/ecode/one?id=<file_id>`。
pub fn get_ecode_file(client: &OaClient, file_id: &str) -> Result<Value> {
    let file_id = file_id.trim();
    if file_id.is_empty() {
        return Err(E9Error::MissingParam("id".to_string()));
    }
    let path = format!(
        "/api/cloudstore/ecode/one?timestamp={}&id={}",
        random_ts(),
        url_encode(file_id)
    );
    let raw = client.get_json_with_referer(&path, "/ecode/")?;
    Ok(mask_value(&raw))
}

/// 获取 ecode 系统信息（版本号、调试状态、发行路径等）。
///
/// 来源：`获取ecode.har` → `GET /api/cloudstore/ecode/sysInfo`。
pub fn get_ecode_sys_info(client: &OaClient) -> Result<Value> {
    let path = format!("/api/cloudstore/ecode/sysInfo?timestamp={}", random_ts());
    let raw = client.get_json_with_referer(&path, "/ecode/")?;
    Ok(mask_value(&raw))
}

/// 直接获取节点前/后附加操作的真实挂载清单（从响应 `datas` 提取，过滤掉 80KB 的 `conditioninfo` 噪声）。
///
/// 来源：`流程-建模.har`：
/// - `is_pre = true` → `POST /api/workflow/nodeSetting/addInOperate/getPreAddInOperateCondition` (`ispreoperator=1`)
/// - `is_pre = false` → `POST /api/workflow/nodeSetting/addInOperate/getAddInOperateCondition` (`ispreoperator=0`)
pub fn get_node_addin_actions(
    client: &OaClient,
    workflow_id: &str,
    node_id: &str,
    is_pre: bool,
) -> Result<Value> {
    let workflow_id = workflow_id.trim();
    let node_id = node_id.trim();
    if workflow_id.is_empty() {
        return Err(E9Error::MissingParam("workflowId".to_string()));
    }
    if node_id.is_empty() {
        return Err(E9Error::MissingParam("nodeid".to_string()));
    }
    let (path, ispre_val, timing) = if is_pre {
        (
            "/api/workflow/nodeSetting/addInOperate/getPreAddInOperateCondition",
            "1",
            "pre",
        )
    } else {
        (
            "/api/workflow/nodeSetting/addInOperate/getAddInOperateCondition",
            "0",
            "post",
        )
    };
    let resp = client.post_json_with_referer(
        path,
        &[
            ("workflowId", workflow_id),
            ("nodeid", node_id),
            ("ispreoperator", ispre_val),
        ],
        QUERY_REFERER,
    )?;
    let items: Vec<Value> = resp
        .get("datas")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|row| {
                    let action_id = row
                        .get("actionId")
                        .and_then(value_to_string_opt)
                        .unwrap_or_default();
                    let operate_name = row
                        .get("operateName")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let is_use = row
                        .get("isUse")
                        .and_then(value_to_string_opt)
                        .unwrap_or_default();
                    let interface_type = row
                        .get("interfaceType")
                        .and_then(value_to_string_opt)
                        .unwrap_or_default();
                    let row_id = row
                        .get("id")
                        .and_then(value_to_string_opt)
                        .unwrap_or_default();
                    let is_action = !action_id.is_empty() || row_id.starts_with("2_");
                    let mut obj = json!({
                        "id": row_id,
                        "kind": if is_action { "action" } else { "field_assign" },
                        "operateName": operate_name,
                        "isUse": is_use,
                        "enabled": is_use == "1",
                    });
                    if !action_id.is_empty() {
                        obj["actionId"] = Value::String(action_id);
                    }
                    if !interface_type.is_empty() {
                        obj["interfaceType"] = Value::String(interface_type);
                    }
                    obj
                })
                .collect()
        })
        .unwrap_or_default();

    let action_count = items
        .iter()
        .filter(|v| v.get("kind").and_then(Value::as_str) == Some("action"))
        .count();
    let field_assign_count = items.len().saturating_sub(action_count);

    Ok(json!({
        "workflow_id": workflow_id,
        "node_id": node_id,
        "timing": timing,
        "total": items.len(),
        "action_count": action_count,
        "field_assign_count": field_assign_count,
        "items": items,
    }))
}

/// 流程全景概览：一次收集流程的基础信息、表结构（表单字段列表）、节点列表、
/// 以及各节点挂载的节点前/后附加操作（含外部接口 Action 名称/ID 等）。
///
/// `include_node_actions` 控制是否逐个节点拉取前/后附加操作（节点较多时可按需开关）。
pub fn workflow_overview(
    client: &OaClient,
    workflow_id: &str,
    include_node_actions: bool,
) -> Result<Value> {
    let workflow_id = workflow_id.trim();
    if workflow_id.is_empty() {
        return Err(E9Error::MissingParam("workflowId".to_string()));
    }

    // 1. 基础信息（wf.path.layout / wf.path.baseinfo.cond / wf.path.init）
    let base_info = run_catalog_safe(client, "wf.path.layout", &[("workflowId", workflow_id)]);
    let wf_base_cond =
        run_catalog_safe(client, "wf.path.baseinfo.cond", &[("workflowId", workflow_id)]);
    let wf_init = run_catalog_safe(client, "wf.path.init", &[("workflowId", workflow_id)]);

    // 尝试提取 formId 和 isBill
    let mut form_id = String::new();
    let mut is_bill = "1".to_string();
    for info in [base_info.as_ref(), wf_base_cond.as_ref(), wf_init.as_ref()]
        .into_iter()
        .flatten()
    {
        if form_id.is_empty() {
            if let Some(fid) = find_key_value(&info.raw, &["formid", "formId", "wfFormId"]) {
                form_id = fid;
            }
        }
        if let Some(ib) = find_key_value(&info.raw, &["isbill", "isBill"]) {
            is_bill = ib;
        }
    }

    // 2. 表单字段列表（表结构）
    let form_fields = if !form_id.is_empty() {
        run_catalog_safe(
            client,
            "wf.form.fields",
            &[
                ("formId", form_id.as_str()),
                ("isBill", is_bill.as_str()),
                ("workflowId", workflow_id),
            ],
        )
    } else {
        None
    };

    // 3. 节点列表
    let nodes_outcome = run_catalog_safe(client, "wf.node.list", &[("workflowId", workflow_id)]);
    let mut nodes_json = Vec::new();
    if let Some(outcome) = nodes_outcome.as_ref() {
        for row in &outcome.rows {
            let node_id =
                find_key_value(&row.raw, &["id", "nodeid", "nodeId"]).unwrap_or_default();
            let mut node_obj = json!({
                "node_id": node_id,
                "cells": row.cells,
                "raw": row.raw,
            });
            if include_node_actions && !node_id.is_empty() {
                let pre = get_node_addin_actions(client, workflow_id, &node_id, true).ok();
                let post = get_node_addin_actions(client, workflow_id, &node_id, false).ok();
                if let Some(obj) = node_obj.as_object_mut() {
                    obj.insert(
                        "pre_actions".to_string(),
                        pre.unwrap_or(Value::Null),
                    );
                    obj.insert(
                        "post_actions".to_string(),
                        post.unwrap_or(Value::Null),
                    );
                }
            }
            nodes_json.push(node_obj);
        }
    }

    // 4. 流程删除节点（node_id="-3"，ispreoperator=0）附加操作 + 流程级附加操作概览与流程图 XML
    let delete_actions = if include_node_actions {
        get_node_addin_actions(client, workflow_id, "-3", false).ok()
    } else {
        None
    };
    let action_set = run_catalog_safe(client, "wf.node.action.cond", &[("workflowId", workflow_id)]);
    let workflow_xml = run_catalog_safe(client, "wf.path.xml", &[("workflowId", workflow_id)]);
    let edit_nodes = run_catalog_safe(client, "wf.node.edit.list", &[("workflowId", workflow_id)]);

    Ok(json!({
        "workflow_id": workflow_id,
        "form_id": form_id,
        "is_bill": is_bill,
        "base_info": base_info.map(|o| o.raw),
        "form_fields": form_fields.map(|o| json!({
            "total": o.total,
            "columns": o.columns.into_iter().map(|c| json!({"key": c.key, "label": c.title})).collect::<Vec<_>>(),
            "fields": o.rows.into_iter().map(|r| r.raw).collect::<Vec<_>>(),
        })),
        "nodes_count": nodes_json.len(),
        "nodes": nodes_json,
        "delete_actions": delete_actions.unwrap_or(Value::Null),
        "edit_nodes": edit_nodes.map(|o| o.raw),
        "workflow_xml": workflow_xml.map(|o| o.raw),
        "action_set": action_set.map(|o| o.raw),
        "hint": "nodes[].pre_actions 与 nodes[].post_actions 已区分节点前/节点后附加操作；delete_actions 为流程「删除节点（node_id=-3）」附加操作（挂载/启停时传 node_id=\"-3\" 或 \"delete\"、timing=\"post\"）。若需查看某 Action 的 Java 类名与参数，可调用 e9_query(query_id=\"wf.node.action.form\", params={\"actionid\":\"<actionId>\",\"from\":\"wf\"})。",
    }))
}

fn run_catalog_safe(
    client: &OaClient,
    item_id: &str,
    filters: &[(&str, &str)],
) -> Option<QueryOutcome> {
    let item = find(item_id)?;
    let filter_vec: Vec<(String, String)> = filters
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    let req = ExecuteRequest {
        item,
        filters: &filter_vec,
        page: 1,
        page_size: Some(200),
        data_key: None,
    };
    execute(client, &req).ok()
}

fn decode_base64_utf8(input: &str) -> String {
    let cleaned = input.trim();
    if cleaned.is_empty() {
        return String::new();
    }
    match BASE64.decode(cleaned.as_bytes()) {
        Ok(bytes) => String::from_utf8(bytes).unwrap_or_else(|_| cleaned.to_string()),
        Err(_) => cleaned.to_string(),
    }
}

fn value_to_string_opt(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn find_key_value(value: &Value, keys: &[&str]) -> Option<String> {
    match value {
        Value::Object(map) => {
            for k in keys {
                if let Some(v) = map.get(*k).and_then(value_to_string_opt) {
                    return Some(v);
                }
            }
            for v in map.values() {
                if let Some(found) = find_key_value(v, keys) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(found) = find_key_value(v, keys) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn url_encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

fn random_ts() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// 提取表单字段的展示值（优先 `specialobj[].name`，其次 `value`）。
fn extract_field_display(field_val: &Value) -> (String, String) {
    let raw_val = field_val
        .get("value")
        .and_then(value_to_string_opt)
        .unwrap_or_default();
    let display = field_val
        .get("specialobj")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    item.get("name")
                        .and_then(Value::as_str)
                        .or_else(|| item.get("tips").and_then(Value::as_str))
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                })
                .collect::<Vec<_>>()
                .join("、")
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| raw_val.clone());
    (raw_val, display)
}

/// 【业务数据】获取 E9 流程实例详情（主表字段值 + 明细表行数据 + 审批流转意见）。
///
/// 来源：`流程详情.har`
/// 1. `POST /api/workflow/reqform/loadForm`（`ismonitor=1&requestid=<id>`）
/// 2. `POST /api/workflow/reqform/detailData`（按 `detailNum` 逐明细表拉取 `detail_1..=detail_N`）
/// 3. `POST /api/workflow/reqform/getRequestLogBaseInfo` + `getRequestLogList`（审批流转意见）
pub fn get_workflow_request_detail(
    client: &OaClient,
    request_id: &str,
    include_details: bool,
    include_logs: bool,
    include_raw: bool,
) -> Result<Value> {
    let request_id = request_id.trim();
    if request_id.is_empty() {
        return Err(E9Error::MissingParam("requestid".to_string()));
    }

    let load_resp = client.post_json_with_referer(
        "/api/workflow/reqform/loadForm",
        &[("ismonitor", "1"), ("requestid", request_id)],
        QUERY_REFERER,
    )?;

    if load_resp.get("maindata").is_none() && load_resp.get("params").is_none() {
        let msg = load_resp
            .get("msg")
            .or_else(|| load_resp.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("无法加载流程详情（可能无监控权限或请求 ID 不存在）");
        return Err(E9Error::query_failed(msg));
    }

    let params_obj = load_resp.get("params").cloned().unwrap_or(Value::Null);
    let submit_params = load_resp.get("submitParams").cloned().unwrap_or(Value::Null);
    let sys_info = load_resp
        .get("cellInfo")
        .and_then(|c| c.get("sysFieldInfo"))
        .cloned()
        .unwrap_or(Value::Null);

    let workflow_id = params_obj
        .get("workflowid")
        .or_else(|| submit_params.get("workflowid"))
        .and_then(value_to_string_opt)
        .unwrap_or_default();
    let node_id = params_obj
        .get("nodeid")
        .or_else(|| submit_params.get("nodeid"))
        .and_then(value_to_string_opt)
        .unwrap_or_default();
    let form_id = params_obj
        .get("formid")
        .or_else(|| submit_params.get("formid"))
        .and_then(value_to_string_opt)
        .unwrap_or_default();
    let is_bill = params_obj
        .get("isbill")
        .or_else(|| submit_params.get("isbill"))
        .and_then(value_to_string_opt)
        .unwrap_or_else(|| "1".to_string());
    let request_name = params_obj
        .get("requestname")
        .or_else(|| params_obj.get("requestnamenew"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let workflow_name = sys_info
        .get("workflowname")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let detail_num = load_resp
        .get("detailNum")
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
        })
        .unwrap_or(0) as usize;

    // 1) 主表字段：将 maindata["field<id>"] 与 tableInfo.main.fieldinfomap["<id>"] 关联
    let main_meta = load_resp
        .get("tableInfo")
        .and_then(|t| t.get("main"))
        .and_then(|m| m.get("fieldinfomap"))
        .and_then(Value::as_object);
    let mut main_fields: Vec<Value> = Vec::new();
    if let Some(maindata) = load_resp.get("maindata").and_then(Value::as_object) {
        let mut keys: Vec<&String> = maindata.keys().collect();
        keys.sort();
        for key in keys {
            let Some(val_obj) = maindata.get(key) else {
                continue;
            };
            let field_id = key.strip_prefix("field").unwrap_or(key);
            let meta = main_meta.and_then(|m| m.get(field_id));
            let fieldname = meta
                .and_then(|m| m.get("fieldname"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let fieldlabel = meta
                .and_then(|m| m.get("fieldlabel"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let (value, display_value) = extract_field_display(val_obj);
            if fieldname.is_empty() && fieldlabel.is_empty() && value.is_empty() {
                continue;
            }
            main_fields.push(json!({
                "field_id": field_id,
                "fieldname": fieldname,
                "fieldlabel": fieldlabel,
                "value": value,
                "display_value": display_value,
            }));
        }
    }

    // 2) 明细表数据
    let mut detail_tables: Vec<Value> = Vec::new();
    if include_details && detail_num > 0 {
        let req_params_str = serde_json::to_string(&params_obj).unwrap_or_else(|_| "{}".to_string());
        let belong_uid = params_obj
            .get("f_weaver_belongto_userid")
            .and_then(value_to_string_opt)
            .unwrap_or_else(|| "1".to_string());
        let belong_utype = params_obj
            .get("f_weaver_belongto_usertype")
            .and_then(value_to_string_opt)
            .unwrap_or_else(|| "0".to_string());

        for idx in 1..=detail_num.min(20) {
            let detail_mark = format!("detail_{idx}");
            let dt_meta = load_resp
                .get("tableInfo")
                .and_then(|t| t.get(&detail_mark))
                .and_then(|d| d.get("fieldinfomap"))
                .and_then(Value::as_object);
            let resp = client.post_json_with_referer(
                "/api/workflow/reqform/detailData",
                &[
                    ("ismonitor", "1"),
                    ("requestid", request_id),
                    ("detailmark", detail_mark.as_str()),
                    ("reqParams", req_params_str.as_str()),
                    ("wfTestStr", ""),
                    ("f_weaver_belongto_userid", belong_uid.as_str()),
                    ("f_weaver_belongto_usertype", belong_utype.as_str()),
                ],
                QUERY_REFERER,
            );
            let mut rows_out: Vec<Value> = Vec::new();
            if let Ok(dt_json) = resp {
                if let Some(row_datas) = dt_json
                    .get(&detail_mark)
                    .and_then(|d| d.get("rowDatas"))
                    .and_then(Value::as_object)
                {
                    let mut row_keys: Vec<&String> = row_datas.keys().collect();
                    row_keys.sort();
                    for rk in row_keys {
                        let Some(row_obj) = row_datas.get(rk).and_then(Value::as_object) else {
                            continue;
                        };
                        let mut cells: Vec<Value> = Vec::new();
                        let mut fkeys: Vec<&String> = row_obj.keys().collect();
                        fkeys.sort();
                        for fk in fkeys {
                            if fk == "keyid" {
                                continue;
                            }
                            let Some(fv) = row_obj.get(fk) else {
                                continue;
                            };
                            let fid = fk.strip_prefix("field").unwrap_or(fk);
                            let meta = dt_meta.and_then(|m| m.get(fid));
                            let fieldname = meta
                                .and_then(|m| m.get("fieldname"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let fieldlabel = meta
                                .and_then(|m| m.get("fieldlabel"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let (value, display_value) = extract_field_display(fv);
                            cells.push(json!({
                                "field_id": fid,
                                "fieldname": fieldname,
                                "fieldlabel": fieldlabel,
                                "value": value,
                                "display_value": display_value,
                            }));
                        }
                        rows_out.push(json!({
                            "row_key": rk,
                            "keyid": row_obj.get("keyid").cloned().unwrap_or(Value::Null),
                            "fields": cells,
                        }));
                    }
                }
            }
            detail_tables.push(json!({
                "detail_mark": detail_mark,
                "row_count": rows_out.len(),
                "rows": rows_out,
            }));
        }
    }

    // 3) 流转意见/审批日志
    let mut logs_out: Vec<Value> = Vec::new();
    let mut logs_total: Option<u64> = None;
    if include_logs {
        let sig_attr = params_obj
            .get("signatureAttributesStr")
            .and_then(Value::as_str)
            .unwrap_or("");
        let sig_key = params_obj
            .get("signatureSecretKey")
            .and_then(Value::as_str)
            .unwrap_or("");
        let auth_str = params_obj
            .get("authStr")
            .and_then(Value::as_str)
            .unwrap_or("");
        let auth_sig = params_obj
            .get("authSignatureStr")
            .and_then(Value::as_str)
            .unwrap_or("");
        let belong_uid = params_obj
            .get("f_weaver_belongto_userid")
            .and_then(value_to_string_opt)
            .unwrap_or_else(|| "1".to_string());
        let belong_utype = params_obj
            .get("f_weaver_belongto_usertype")
            .and_then(value_to_string_opt)
            .unwrap_or_else(|| "0".to_string());
        let req_type = params_obj
            .get("requestType")
            .and_then(value_to_string_opt)
            .unwrap_or_else(|| "0".to_string());

        let base_info = client
            .post_json_with_referer(
                "/api/workflow/reqform/getRequestLogBaseInfo",
                &[
                    ("requestid", request_id),
                    ("requestType", req_type.as_str()),
                    ("workflowid", workflow_id.as_str()),
                    ("nodeid", node_id.as_str()),
                    ("signatureAttributesStr", sig_attr),
                    ("signatureSecretKey", sig_key),
                    ("f_weaver_belongto_userid", belong_uid.as_str()),
                    ("f_weaver_belongto_usertype", belong_utype.as_str()),
                    ("authStr", auth_str),
                    ("authSignatureStr", auth_sig),
                    ("isprint", "0"),
                    ("wfTestStr", ""),
                    ("isurger", "false"),
                    ("submit", "0"),
                    ("pgnumber", "1"),
                    ("maxrequestlogid", "0"),
                    ("fromCommunication", ""),
                ],
                QUERY_REFERER,
            )
            .ok();

        let view_log_ids = base_info
            .as_ref()
            .and_then(|v| v.get("viewLogIds"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let creator_node_id = base_info
            .as_ref()
            .and_then(|v| v.get("creatorNodeId"))
            .and_then(value_to_string_opt)
            .unwrap_or_default();

        if let Ok(log_resp) = client.post_json_with_referer(
            "/api/workflow/reqform/getRequestLogList",
            &[
                ("isFromWfForm", "1"),
                ("requestid", request_id),
                ("requestType", req_type.as_str()),
                ("workflowid", workflow_id.as_str()),
                ("nodeid", node_id.as_str()),
                ("signatureAttributesStr", sig_attr),
                ("signatureSecretKey", sig_key),
                ("f_weaver_belongto_userid", belong_uid.as_str()),
                ("f_weaver_belongto_usertype", belong_utype.as_str()),
                ("authStr", auth_str),
                ("authSignatureStr", auth_sig),
                ("isprint", "0"),
                ("wfTestStr", ""),
                ("isurger", "false"),
                ("submit", "0"),
                ("pgnumber", "1"),
                ("maxrequestlogid", ""),
                ("fromCommunication", ""),
                ("viewLogIds", view_log_ids),
                ("creatorNodeId", creator_node_id.as_str()),
                ("isHideInput", "0"),
                ("orderbytype", "1"),
                ("loadmethod", "scroll"),
            ],
            QUERY_REFERER,
        ) {
            logs_total = log_resp.get("totalCount").and_then(Value::as_u64);
            if let Some(arr) = log_resp.get("loglist").and_then(Value::as_array) {
                for item in arr {
                    logs_out.push(json!({
                        "node_name": item.get("log_nodename").and_then(Value::as_str).unwrap_or(""),
                        "operator": item.get("displayname").and_then(Value::as_str).unwrap_or(""),
                        "operator_id": item.get("displayid").and_then(value_to_string_opt).unwrap_or_default(),
                        "dept": item.get("displaydepname").and_then(Value::as_str).unwrap_or(""),
                        "operate_type": item.get("log_logtype").and_then(Value::as_str).unwrap_or(""),
                        "operate_time": format!(
                            "{} {}",
                            item.get("log_operatedate").and_then(Value::as_str).unwrap_or(""),
                            item.get("log_operatetime").and_then(Value::as_str).unwrap_or("")
                        ).trim(),
                        "remark": item.get("log_remarkHtml").or_else(|| item.get("log_remark")).and_then(Value::as_str).unwrap_or(""),
                    }));
                }
            }
        }
    }

    let mut out = json!({
        "request_id": request_id,
        "request_name": request_name,
        "workflow_id": workflow_id,
        "workflow_name": workflow_name,
        "node_id": node_id,
        "form_id": form_id,
        "is_bill": is_bill,
        "detail_table_count": detail_num,
        "main_fields_count": main_fields.len(),
        "main_fields": main_fields,
        "detail_tables": detail_tables,
        "logs_total": logs_total.unwrap_or(logs_out.len() as u64),
        "logs": logs_out,
    });
    if include_raw {
        out["raw_maindata"] = load_resp.get("maindata").cloned().unwrap_or(Value::Null);
    }
    Ok(mask_value(&out))
}

/// 【业务数据】获取 E9 建模卡片记录详情（主表字段值 + 明细表行数据）。
///
/// 来源：`查询数据列表详情.har`
/// - 若未传 `mode_id` 或 `form_id` 但提供了 `custom_id`，自动调用 `/api/cube/search/init` 解析；
/// - 调用 `GET /api/cube/new/card/getModeBase` + `GET /api/cube/new/card/mainFields`；
/// - 若 `include_details=true`，再调用 `layoutBase` 获取 `layoutid`，然后调用 `initDetail` 拉取明细表。
pub fn get_cube_record_detail(
    client: &OaClient,
    mode_id: Option<&str>,
    form_id: Option<&str>,
    bill_id: &str,
    custom_id: Option<&str>,
    include_details: bool,
    include_raw: bool,
) -> Result<Value> {
    let bill_id = bill_id.trim();
    if bill_id.is_empty() {
        return Err(E9Error::MissingParam("billid".to_string()));
    }
    let custom_id = custom_id.map(str::trim).unwrap_or("");
    let mut resolved_mode = mode_id.map(str::trim).unwrap_or("").to_string();
    let mut resolved_form = form_id.map(str::trim).unwrap_or("").to_string();

    if (resolved_mode.is_empty() || resolved_form.is_empty()) && !custom_id.is_empty() {
        let init_path = format!(
            "/api/cube/search/init?customid={}&guid=search&__random__={}",
            url_encode(custom_id),
            random_ts()
        );
        if let Ok(init_resp) = client.get_json_with_referer(&init_path, QUERY_REFERER) {
            if resolved_mode.is_empty() {
                if let Some(m) = init_resp.get("modeId").and_then(value_to_string_opt) {
                    resolved_mode = m;
                }
            }
            if resolved_form.is_empty() {
                if let Some(f) = init_resp.get("formId").and_then(value_to_string_opt) {
                    resolved_form = f;
                }
            }
        }
    }

    if resolved_mode.is_empty() {
        return Err(E9Error::MissingParam(
            "mode_id（或提供 custom_id 以自动解析）".to_string(),
        ));
    }

    let common_query = format!(
        "type=0&modeId={}&formId={}&billid={}&opentype=0&customid={}&viewfrom=fromsearchlist&guid=card",
        url_encode(&resolved_mode),
        url_encode(&resolved_form),
        url_encode(bill_id),
        url_encode(custom_id),
    );

    let mode_base = client
        .get_json_with_referer(
            &format!("/api/cube/new/card/getModeBase?{common_query}&__random__={}", random_ts()),
            QUERY_REFERER,
        )
        .ok();
    if resolved_form.is_empty() {
        if let Some(f) = mode_base
            .as_ref()
            .and_then(|v| v.get("formId"))
            .and_then(value_to_string_opt)
        {
            resolved_form = f;
        }
    }

    let common_query = format!(
        "type=0&modeId={}&formId={}&billid={}&opentype=0&customid={}&viewfrom=fromsearchlist&guid=card",
        url_encode(&resolved_mode),
        url_encode(&resolved_form),
        url_encode(bill_id),
        url_encode(custom_id),
    );

    let main_resp = client.get_json_with_referer(
        &format!("/api/cube/new/card/mainFields?{common_query}&__random__={}", random_ts()),
        QUERY_REFERER,
    )?;

    let mut main_fields: Vec<Value> = Vec::new();
    if let Some(fields_map) = main_resp.get("fields").and_then(Value::as_object) {
        let mut keys: Vec<&String> = fields_map.keys().collect();
        keys.sort();
        for k in keys {
            let Some(fv) = fields_map.get(k) else {
                continue;
            };
            let (value, display_value) = extract_field_display(fv);
            main_fields.push(json!({
                "field_id": fv.get("fieldid").and_then(value_to_string_opt).unwrap_or_else(|| k.strip_prefix("field").unwrap_or(k).to_string()),
                "fieldname": fv.get("fieldname").and_then(Value::as_str).unwrap_or(""),
                "fieldlabel": fv.get("fieldlabel").and_then(Value::as_str).unwrap_or(""),
                "fielddbtype": fv.get("fielddbtype").and_then(Value::as_str).unwrap_or(""),
                "value": value,
                "display_value": display_value,
            }));
        }
    }

    let mut layout_id = String::new();
    let mut detail_table: Value = json!({});
    if include_details {
        if let Ok(layout_resp) = client.get_json_with_referer(
            &format!(
                "/api/cube/new/card/layoutBase?{common_query}&modedatastatus=0&__random__={}",
                random_ts()
            ),
            QUERY_REFERER,
        ) {
            if let Some(lid) = layout_resp.get("layoutid").and_then(value_to_string_opt) {
                layout_id = lid;
                if let Ok(dt_resp) = client.get_json_with_referer(
                    &format!(
                        "/api/cube/new/card/initDetail?{common_query}&layoutid={}&modedatastatus=&__random__={}",
                        url_encode(&layout_id),
                        random_ts()
                    ),
                    QUERY_REFERER,
                ) {
                    if let Some(dt) = dt_resp.get("detailTable") {
                        detail_table = dt.clone();
                    }
                }
            }
        }
    }

    let mode_name = mode_base
        .as_ref()
        .and_then(|v| v.get("modeName"))
        .and_then(Value::as_str)
        .or_else(|| main_resp.get("windowTitle").and_then(Value::as_str))
        .unwrap_or("");

    let mut out = json!({
        "mode_id": resolved_mode,
        "form_id": resolved_form,
        "bill_id": bill_id,
        "custom_id": custom_id,
        "layout_id": layout_id,
        "mode_name": mode_name,
        "main_fields_count": main_fields.len(),
        "main_fields": main_fields,
        "detail_table": detail_table,
    });
    if include_raw {
        out["raw_main_fields"] = main_resp;
    }
    Ok(mask_value(&out))
}

/// 按流程名称关键词解析唯一的 `workflow_id`（精确匹配优先；多条命中时返回候选列表错误）。
pub fn resolve_workflow_id_by_name(client: &OaClient, workflow_name: &str) -> Result<String> {
    let kw = workflow_name.trim();
    if kw.is_empty() {
        return Err(E9Error::MissingParam("workflow_name".to_string()));
    }
    let item = find("wf.path.list")
        .ok_or_else(|| E9Error::Config("未找到内置查询 wf.path.list".to_string()))?;
    let filters = vec![("workflowName".to_string(), kw.to_string())];
    let req = ExecuteRequest {
        item,
        filters: &filters,
        page: 1,
        page_size: Some(20),
        data_key: None,
    };
    let outcome = execute(client, &req)?;
    if outcome.rows.is_empty() {
        return Err(E9Error::Config(format!("未找到名称包含「{kw}」的流程")));
    }
    let mut candidates: Vec<(String, String)> = Vec::new();
    for r in &outcome.rows {
        let id = r
            .raw
            .get("id")
            .or_else(|| r.raw.get("workflowid"))
            .or_else(|| r.raw.get("randomFieldId"))
            .and_then(value_to_string_opt)
            .unwrap_or_default();
        let name = r
            .raw
            .get("workflowname")
            .or_else(|| r.raw.get("workflownamespan"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if !id.is_empty() {
            candidates.push((id, name));
        }
    }
    if candidates.len() == 1 {
        return Ok(candidates[0].0.clone());
    }
    let kw_lower = kw.to_lowercase();
    if let Some((id, _)) = candidates
        .iter()
        .find(|(_, n)| n.to_lowercase() == kw_lower)
    {
        return Ok(id.clone());
    }
    let preview: Vec<String> = candidates
        .iter()
        .take(10)
        .map(|(id, name)| format!("{name}(id={id})"))
        .collect();
    Err(E9Error::Config(format!(
        "名称「{kw}」命中多个流程，请传入具体的 workflow_id：{}",
        preview.join("、")
    )))
}

/// 将可选的 `QueryOutcome` 转为紧凑 JSON 摘要（供组合全景工具使用）。
fn outcome_summary_json(outcome: Option<QueryOutcome>) -> Value {
    match outcome {
        Some(o) => {
            if !o.rows.is_empty() {
                let rows: Vec<Value> = o
                    .rows
                    .iter()
                    .map(|r| json!({ "cells": r.cells, "raw": r.raw }))
                    .collect();
                json!({
                    "total": o.total.unwrap_or(rows.len() as u64),
                    "columns": o.columns.iter().map(|c| json!({"key": c.key, "title": c.title})).collect::<Vec<_>>(),
                    "rows": rows,
                })
            } else {
                o.raw
            }
        }
        None => Value::Null,
    }
}

/// 建模模块全景概览：一步聚合模块基本信息、关联表单字段（主表+明细表）、全部布局列表与页面扩展/自定义按钮。
pub fn cube_overview(
    client: &OaClient,
    mode_id: &str,
    app_id: Option<&str>,
) -> Result<Value> {
    let mode_id = mode_id.trim();
    if mode_id.is_empty() {
        return Err(E9Error::MissingParam("mode_id".to_string()));
    }
    let app_id_str = app_id.map(str::trim).unwrap_or("");

    let base_info = run_catalog_safe(
        client,
        "cube.mode.info",
        &[("appid", app_id_str), ("modeid", mode_id)],
    );
    let form_id = base_info
        .as_ref()
        .and_then(|o| find_key_value(&o.raw, &["formId", "formid", "billid"]));
    let mode_name = base_info
        .as_ref()
        .and_then(|o| find_key_value(&o.raw, &["modeName", "modename"]));

    let form_fields = form_id.as_deref().and_then(|fid| {
        run_catalog_safe(
            client,
            "wf.form.fields",
            &[("formId", fid), ("isBill", "1")],
        )
    });

    let layouts = run_catalog_safe(client, "cube.mode.layout", &[("modeid", mode_id)]);
    let page_expends = run_catalog_safe(
        client,
        "cube.mode.pageexpend",
        &[("modeid", mode_id), ("operation", "getList")],
    );

    Ok(mask_value(&json!({
        "mode_id": mode_id,
        "app_id": app_id_str,
        "mode_name": mode_name,
        "form_id": form_id,
        "base_info": outcome_summary_json(base_info),
        "form_fields": outcome_summary_json(form_fields),
        "layouts": outcome_summary_json(layouts),
        "page_expends": outcome_summary_json(page_expends),
    })))
}
