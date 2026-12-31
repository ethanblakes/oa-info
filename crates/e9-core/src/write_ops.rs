//! 泛微 E9 写入操作模块（自定义 Action 注册 / 节点挂载 / 启用禁用 / 流程表单布局 JS 保存）。
//!
//! 全部端点与字段均按实测 HAR（`新增action.har`、`保存JS.har`）逐字段对齐：
//! 1. `create_custom_action`：`POST /api/integration/workflowflow/getInterfaceRegisterCustomOperation`
//! 2. `attach_node_action`：`POST /api/workflow/nodeSetting/addInOperate/doAddAction`
//! 3. `toggle_node_action`：先读节点附加操作清单再调用 `POST /api/workflow/nodeSetting/addInOperate/editOperate`
//! 4. `save_workflow_form_js`：`doLoadDesigner` + `doLoadFormInfo` + `AESencode` + `doSaveDesigner`
//!    （只替换 `scripts`，完整保留原布局单元格、样式、公式、字段属性与明细表属性）。

use aes::Aes128;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use cipher::{BlockCipherEncrypt as _, KeyInit as _};
use rsa::pkcs8::DecodePublicKey as _;
use rsa::{Pkcs1v15Encrypt, PublicKey};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::{E9Error, Result};
use crate::http::{OaClient, QUERY_REFERER};
use crate::query::get_workflow_node_mode_info;
use crate::rsa::fetch_rsa_info;

/// 自定义 Action 参数定义（对应 E9 注册表单的 `dtinfo_CustomParameterData`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomActionParam {
    pub fieldname: String,
    #[serde(default)]
    pub fieldvalue: String,
    #[serde(default)]
    pub isdatasource: bool,
}

/// 注册自定义 Action（`POST /api/integration/workflowflow/getInterfaceRegisterCustomOperation`）。
///
/// 对应 `新增action.har` `[108]`：先做唯一性校验（best-effort），再提交注册。
#[allow(clippy::too_many_arguments)]
pub fn create_custom_action(
    client: &OaClient,
    action_id: &str,
    action_name: &str,
    class_name: &str,
    params: &[CustomActionParam],
    workflow_id: Option<&str>,
    node_id: Option<&str>,
    is_pre: bool,
) -> Result<Value> {
    let action_id = action_id.trim();
    let action_name = if action_name.trim().is_empty() {
        action_id
    } else {
        action_name.trim()
    };
    let class_name = class_name.trim();
    if action_id.is_empty() {
        return Err(E9Error::MissingParam("action_id".to_string()));
    }
    if class_name.is_empty() {
        return Err(E9Error::MissingParam("class_name".to_string()));
    }

    // 1. 唯一性预检（防重复注册同名 Action）
    if let Ok(chk) = client.post_json_with_referer(
        "/api/integration/common1/checkTableFieldValueUnique",
        &[
            ("tableName", "actionsetting"),
            ("fieldName", "actionname"),
            ("fieldValue", action_id),
            ("idName", "id"),
            ("idValue", ""),
        ],
        QUERY_REFERER,
    ) {
        if chk.get("isNotUnique").and_then(Value::as_bool) == Some(true) {
            return Err(E9Error::query_failed(format!(
                "Action 标识「{action_id}」已存在，请更换 action_id 或直接将其挂载到节点。"
            )));
        }
    }

    // 2. 构造自定义参数明细 JSON
    let dt_rows: Vec<Value> = params
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.fieldname.trim().is_empty())
        .map(|(i, p)| {
            json!({
                "id": format!("wte_p{i}"),
                "isdatasource": if p.isdatasource { "1" } else { "0" },
                "fieldname": p.fieldname.trim(),
                "fieldvalue": p.fieldvalue,
            })
        })
        .collect();
    let dt_json = serde_json::to_string(&dt_rows).unwrap_or_else(|_| "[]".to_string());

    let wf_id = workflow_id.unwrap_or("").trim();
    let nd_id = node_id.unwrap_or("").trim();
    let is_pre_str = if is_pre { "1" } else { "0" };

    let resp = client.post_json_with_referer(
        "/api/integration/workflowflow/getInterfaceRegisterCustomOperation",
        &[
            ("oldactionid", ""),
            ("method", "add"),
            ("actionid", action_id),
            ("id", ""),
            ("operation", "action"),
            ("workflowid", wf_id),
            ("nodeid", nd_id),
            ("nodelinkid", ""),
            ("ispreoperator", is_pre_str),
            ("type", "custom"),
            ("actionname", action_name),
            ("classname", class_name),
            ("dtinfo_CustomParameterData", &dt_json),
        ],
        QUERY_REFERER,
    )?;

    let ok = resp.get("ret").and_then(Value::as_bool).unwrap_or(false)
        || resp.get("status").and_then(Value::as_str) == Some("1");
    if !ok {
        let msg = resp
            .get("msg")
            .or_else(|| resp.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("注册自定义 Action 失败");
        return Err(E9Error::query_failed(msg));
    }

    Ok(json!({
        "success": true,
        "action_id": action_id,
        "action_name": action_name,
        "class_name": class_name,
        "related_id": resp.get("relatedId").cloned().unwrap_or(Value::Null),
        "raw": resp,
    }))
}

/// 将已注册的 Action 挂载到指定流程节点的前/后附加操作（`POST /api/workflow/nodeSetting/addInOperate/doAddAction`）。
///
/// 对应 `新增action.har` `[130]`。
/// - `is_pre = true` → 节点前附加操作（`actionIsPreOperator=1`）；
/// - `is_pre = false` → 节点后附加操作（`actionIsPreOperator=0`）；
/// - `interface_type` 默认 `"3"`（自定义接口 Action）。
#[allow(clippy::too_many_arguments)]
pub fn attach_node_action(
    client: &OaClient,
    workflow_id: &str,
    node_id: &str,
    action_id: &str,
    action_name: Option<&str>,
    is_pre: bool,
    is_used: bool,
    interface_type: Option<&str>,
) -> Result<Value> {
    let workflow_id = workflow_id.trim();
    let node_id = node_id.trim();
    let action_id = action_id.trim();
    if workflow_id.is_empty() {
        return Err(E9Error::MissingParam("workflow_id".to_string()));
    }
    if node_id.is_empty() {
        return Err(E9Error::MissingParam("node_id".to_string()));
    }
    if action_id.is_empty() {
        return Err(E9Error::MissingParam("action_id".to_string()));
    }
    let display_name = action_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(action_id);
    let iface_type = interface_type
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("3");
    let custom_src = if iface_type == "3" { action_id } else { "" };
    let dml_src = if iface_type == "1" { action_id } else { "" };
    let ws_src = if iface_type == "2" { action_id } else { "" };
    let esb_src = if iface_type == "4" { action_id } else { "" };
    let is_used_str = if is_used { "1" } else { "0" };
    let is_pre_str = if is_pre { "1" } else { "0" };

    let resp = client.post_json_with_referer(
        "/api/workflow/nodeSetting/addInOperate/doAddAction",
        &[
            ("workflowId", workflow_id),
            ("interfaceType", iface_type),
            ("actionName", display_name),
            ("customActionSource", custom_src),
            ("DMLActionSource", dml_src),
            ("webServiceActionSource", ws_src),
            ("ESBActionSource", esb_src),
            ("nodeId", node_id),
            ("linkId", ""),
            ("isUsed", is_used_str),
            ("actionIsPreOperator", is_pre_str),
            ("interfaceId", action_id),
        ],
        QUERY_REFERER,
    )?;

    if resp.get("status").and_then(Value::as_bool) == Some(false)
        || resp.get("status").and_then(Value::as_str) == Some("0")
    {
        let msg = resp
            .get("msg")
            .or_else(|| resp.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("挂载 Action 到节点失败");
        return Err(E9Error::query_failed(msg));
    }

    Ok(json!({
        "success": true,
        "workflow_id": workflow_id,
        "node_id": node_id,
        "timing": if is_pre { "pre" } else { "post" },
        "action_id": action_id,
        "action_name": display_name,
        "is_used": is_used,
        "raw": resp,
    }))
}

/// 启用或禁用流程节点上已挂载的 Action（读取完整清单 → 精准改目标行 `isUsed` → `editOperate` 全量提交）。
///
/// 对应 `新增action.har` `[122]` / `[132]`，保证不破坏该节点上的其他附加操作与字段赋值。
/// `target` 支持匹配行 `id`（如 `"2_5422"`）、`actionId`（如 `"336"`）或 `operateName`（含子串匹配）。
pub fn toggle_node_action(
    client: &OaClient,
    workflow_id: &str,
    node_id: &str,
    is_pre: bool,
    target: &str,
    enable: bool,
) -> Result<Value> {
    let workflow_id = workflow_id.trim();
    let node_id = node_id.trim();
    let target = target.trim();
    if workflow_id.is_empty() {
        return Err(E9Error::MissingParam("workflow_id".to_string()));
    }
    if node_id.is_empty() {
        return Err(E9Error::MissingParam("node_id".to_string()));
    }
    if target.is_empty() {
        return Err(E9Error::MissingParam("target".to_string()));
    }

    let (list_path, is_pre_str) = if is_pre {
        (
            "/api/workflow/nodeSetting/addInOperate/getPreAddInOperateCondition",
            "1",
        )
    } else {
        (
            "/api/workflow/nodeSetting/addInOperate/getAddInOperateCondition",
            "0",
        )
    };

    let list_resp = client.post_json_with_referer(
        list_path,
        &[
            ("workflowId", workflow_id),
            ("nodeid", node_id),
            ("ispreoperator", is_pre_str),
        ],
        QUERY_REFERER,
    )?;

    let datas = list_resp
        .get("datas")
        .and_then(Value::as_array)
        .ok_or_else(|| E9Error::query_failed("该节点未返回附加操作清单（datas 为空）。"))?;
    if datas.is_empty() {
        return Err(E9Error::query_failed("该节点当前没有任何附加操作。"));
    }

    let target_lower = target.to_lowercase();
    let mut matched_idx: Option<usize> = None;
    let mut matched_desc = String::new();
    let mut form_owned: Vec<(String, String)> = vec![
        ("workflowId".to_string(), workflow_id.to_string()),
        ("nodeId".to_string(), node_id.to_string()),
        ("linkId".to_string(), String::new()),
        ("ispreoperator".to_string(), is_pre_str.to_string()),
    ];

    for (idx, row) in datas.iter().enumerate() {
        let row_id = scalar_str(row.get("id"));
        let action_id = scalar_str(row.get("actionId"));
        let op_name = scalar_str(row.get("operateName"));
        let mut is_use = scalar_str(row.get("isUse"));
        if is_use.is_empty() {
            is_use = "1".to_string();
        }
        let mut drawback = scalar_str(row.get("drawBackFlag"));
        if drawback.is_empty() {
            drawback = "0".to_string();
        }

        let is_match = matched_idx.is_none()
            && (row_id == target
                || (!action_id.is_empty() && action_id == target)
                || op_name.eq_ignore_ascii_case(target)
                || op_name.to_lowercase().contains(&target_lower));
        if is_match {
            matched_idx = Some(idx);
            matched_desc = format!("{op_name} (id={row_id}, actionId={action_id})");
            is_use = if enable { "1" } else { "0" }.to_string();
        }

        form_owned.push((format!("id_{idx}"), row_id));
        form_owned.push((format!("isUsed_{idx}"), is_use));
        form_owned.push((format!("drawBackFlag_{idx}"), drawback));
    }

    if matched_idx.is_none() {
        let available: Vec<String> = datas
            .iter()
            .map(|r| {
                format!(
                    "{} [id={}, actionId={}, isUse={}]",
                    scalar_str(r.get("operateName")),
                    scalar_str(r.get("id")),
                    scalar_str(r.get("actionId")),
                    scalar_str(r.get("isUse"))
                )
            })
            .collect();
        return Err(E9Error::query_failed(format!(
            "未在该节点找到匹配的 Action「{target}」。当前清单：{}",
            available.join("；")
        )));
    }

    form_owned.push(("rowSum".to_string(), datas.len().to_string()));
    let pairs: Vec<(&str, &str)> = form_owned
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();

    let resp = client.post_json_with_referer(
        "/api/workflow/nodeSetting/addInOperate/editOperate",
        &pairs,
        QUERY_REFERER,
    )?;

    if resp.get("success").and_then(Value::as_bool) != Some(true) {
        let msg = resp
            .get("msg")
            .or_else(|| resp.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("保存节点附加操作状态失败");
        return Err(E9Error::query_failed(msg));
    }

    Ok(json!({
        "success": true,
        "workflow_id": workflow_id,
        "node_id": node_id,
        "timing": if is_pre { "pre" } else { "post" },
        "matched": matched_desc,
        "enabled": enable,
        "total_rows": datas.len(),
        "raw": resp,
    }))
}

/// 修改并保存流程节点布局的前端 JS（`doLoadDesigner` + `doLoadFormInfo` + `AESencode` + `doSaveDesigner`）。
///
/// 对应 `保存JS.har` `[176]`/`[177]`/`[288]`/`[291]`：
/// - 若未传 `form_id` / `layout_id`，自动通过 `getModeInfo` 探测；
/// - 完整保留原布局的 `datajson`、`pluginjson`、`formulaInfo`、`initscripts`、全部字段权限与明细表属性；
/// - 仅更新 `scripts`（自动按 `weaver_encrypt.js` 算法加密并通过服务端 `AESencode` 编码）。
#[allow(clippy::too_many_arguments)]
pub fn save_workflow_form_js(
    client: &OaClient,
    workflow_id: &str,
    node_id: &str,
    new_scripts: &str,
    form_id: Option<&str>,
    layout_id: Option<&str>,
    layout_type: &str,
    is_bill: &str,
) -> Result<Value> {
    let workflow_id = workflow_id.trim();
    let node_id = node_id.trim();
    if workflow_id.is_empty() {
        return Err(E9Error::MissingParam("workflow_id".to_string()));
    }
    if node_id.is_empty() {
        return Err(E9Error::MissingParam("node_id".to_string()));
    }

    // 1. 自动探测 form_id / layout_id
    let mut resolved_form_id = form_id.unwrap_or("").trim().to_string();
    let mut resolved_layout_id = layout_id.unwrap_or("").trim().to_string();
    if resolved_form_id.is_empty() || resolved_layout_id.is_empty() {
        let info = get_workflow_node_mode_info(client, workflow_id, node_id)?;
        if resolved_form_id.is_empty() {
            resolved_form_id = scalar_str(info.get("formid"));
        }
        if resolved_layout_id.is_empty() {
            let lid = scalar_str(info.pointer("/mode/modeid").or_else(|| info.get("layoutid")));
            if lid != "-1" && lid != "0" {
                resolved_layout_id = lid;
            }
        }
    }
    if resolved_layout_id.is_empty() {
        return Err(E9Error::query_failed(
            "该节点未配置自定义模板（layoutid 为空或 -1），请先在流程设计器初始化模板或显式传入 layout_id。",
        ));
    }

    // 2. 加载完整设计器数据与表单字段属性
    let designer = client.post_json_with_referer(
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

    let form_info_resp = client.post_json_with_referer(
        "/api/workflow/wfexceldesign/doLoadFormInfo",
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

    let layout_info = designer
        .get("layoutInfo")
        .ok_or_else(|| E9Error::query_failed("doLoadDesigner 未返回 layoutInfo，无法安全保存。"))?;
    let common_param = designer.get("commonParam").unwrap_or(&Value::Null);

    // 3. 使用 Weaver 传输加密（RSA + AES-128-ECB）调用服务端 /api/workflow/wfexceldesign/AESencode
    let rsa_info = fetch_rsa_info(client)?;
    let aes_key = generate_aes_key_16()?;
    let encrypt_key = weaver_encrypt_key(&aes_key, &rsa_info.rsa_pub)?;
    let encrypted_content = weaver_aes_encrypt(new_scripts, &aes_key)?;

    let encode_resp = client.post_json_with_referer(
        "/api/workflow/wfexceldesign/AESencode",
        &[
            ("encryptKey", encrypt_key.as_str()),
            ("content", encrypted_content.as_str()),
        ],
        QUERY_REFERER,
    )?;
    if encode_resp.get("status").and_then(Value::as_str) != Some("success") {
        return Err(E9Error::query_failed(
            "服务端 /api/workflow/wfexceldesign/AESencode 编码失败。",
        ));
    }
    let encoded_scripts = encode_resp
        .get("result")
        .and_then(Value::as_str)
        .ok_or_else(|| E9Error::query_failed("AESencode 未返回 result 字段。"))?
        .to_string();

    // 4. 组装 doSaveDesigner 完整表单参数（完整保留原布局一切元素，仅替换 scripts）
    let layoutname = scalar_str(layout_info.get("layoutname"));
    let is_fixed = {
        let s = scalar_str(layout_info.get("isfixed"));
        if s.is_empty() { "1".to_string() } else { s }
    };
    let initscripts = scalar_str(layout_info.get("initscripts"));
    let datajson = scalar_str(layout_info.get("datajson"));
    let pluginjson = scalar_str(layout_info.get("pluginjson"));
    let nodetype = {
        let s = scalar_str(common_param.get("nodetype"));
        if s.is_empty() { "0".to_string() } else { s }
    };
    let isactive = {
        let s = scalar_str(common_param.get("isactive"));
        if s.is_empty() { "1".to_string() } else { s }
    };
    let formula_str = designer
        .get("formulaInfo")
        .and_then(|v| serde_json::to_string(v).ok())
        .unwrap_or_else(|| "{}".to_string());

    let mut form_owned: Vec<(String, String)> = vec![
        ("layoutname".to_string(), layoutname.clone()),
        ("isInitLayout".to_string(), "0".to_string()),
        ("isFixed".to_string(), is_fixed),
        ("formid".to_string(), resolved_form_id.clone()),
        ("nodetype".to_string(), nodetype),
        ("isactive".to_string(), isactive),
        ("layoutid".to_string(), resolved_layout_id.clone()),
        ("layouttype".to_string(), layout_type.to_string()),
        ("isCreate".to_string(), "false".to_string()),
        ("wfid".to_string(), workflow_id.to_string()),
        ("nodeid".to_string(), node_id.to_string()),
        ("isbill".to_string(), is_bill.to_string()),
        ("isFormLayout".to_string(), "false".to_string()),
        ("fromInitLayout".to_string(), "false".to_string()),
        ("scripts".to_string(), encoded_scripts),
        ("initscripts".to_string(), initscripts),
        ("newFormulaStr".to_string(), formula_str),
        ("datajson".to_string(), datajson),
        ("pluginjson".to_string(), pluginjson),
    ];

    let mut detail_count = 0usize;
    let mut node_field_attr_fields = String::new();
    let mut has_encrypted_field_attr = false;

    if let Some(form_info) = form_info_resp.get("formInfo").and_then(Value::as_object) {
        for (tbl_key, tbl_val) in form_info {
            if tbl_key.starts_with("detail_") {
                detail_count += 1;
                if let Some(dattr) = tbl_val.get("detailattr") {
                    if let Ok(s) = serde_json::to_string(dattr) {
                        form_owned.push((format!("dattr_{tbl_key}"), s));
                    }
                }
            }
            if let Some(fields) = tbl_val.get("fields").and_then(Value::as_array) {
                for f in fields {
                    let fid = scalar_str(f.get("fieldid"));
                    if fid.is_empty() {
                        continue;
                    }
                    let viewattr = f.get("viewattr").and_then(Value::as_i64).unwrap_or(0);
                    let isonlyshow = f.get("isonlyshow").and_then(Value::as_i64).unwrap_or(0);
                    form_owned.push((
                        format!("viewattr_{fid}"),
                        json!({"viewattr": viewattr, "isonlyshow": isonlyshow}).to_string(),
                    ));
                    let attrcontent = scalar_str(f.get("attrcontent"));
                    if !attrcontent.is_empty() {
                        if let Ok(enc_attr) = weaver_aes_encrypt(&attrcontent, &aes_key) {
                            form_owned.push((format!("fieldattr_{fid}"), enc_attr));
                            node_field_attr_fields.push_str(&fid);
                            node_field_attr_fields.push(',');
                            has_encrypted_field_attr = true;
                        }
                    }
                }
            }
        }
    }

    form_owned.push(("detailnum".to_string(), detail_count.to_string()));
    form_owned.push(("nodeFieldAttrFields".to_string(), node_field_attr_fields));
    form_owned.push(("fieldAttrChangeFields".to_string(), String::new()));
    form_owned.push(("fieldAttrDelFields".to_string(), String::new()));
    if has_encrypted_field_attr {
        form_owned.push(("WEAVEREncryptKey".to_string(), encrypt_key));
    }

    let pairs: Vec<(&str, &str)> = form_owned
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let save_resp = client.post_json_with_referer(
        "/api/workflow/wfexceldesign/doSaveDesigner",
        &pairs,
        QUERY_REFERER,
    )?;

    if save_resp.get("layoutid").is_none()
        && (save_resp.get("status").and_then(Value::as_bool) == Some(false)
            || save_resp.get("status").and_then(Value::as_str) == Some("0"))
    {
        let msg = save_resp
            .get("msg")
            .or_else(|| save_resp.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("保存流程表单布局 JS 失败");
        return Err(E9Error::query_failed(msg));
    }

    Ok(json!({
        "success": true,
        "workflow_id": workflow_id,
        "node_id": node_id,
        "form_id": resolved_form_id,
        "layout_id": resolved_layout_id,
        "layout_name": layoutname,
        "scripts_length": new_scripts.len(),
        "raw": save_resp,
    }))
}

// ---------------------------------------------------------------------------
// Weaver E9 前端传输加密（1:1 复刻 weaver_encrypt.js）
// ---------------------------------------------------------------------------

/// 生成 16 字节 ASCII AES 密钥（与 `weaver_encrypt.js` 的 16 位 UUID 前缀语义一致）。
fn generate_aes_key_16() -> Result<String> {
    let mut rnd = [0u8; 8];
    getrandom::fill(&mut rnd).map_err(|_| E9Error::RsaEncrypt)?;
    Ok(rnd.iter().map(|b| format!("{b:02x}")).collect())
}

/// 复刻 `weaver_encrypt.js` 的 `getKey()`：
/// RSA-PKCS1v15 加密 16 位 AES 密钥 → Base64 + `"``RSA``"` → WAF 字符替换 → ASCII hex + `"0a"`。
pub fn weaver_encrypt_key(aes_key_16: &str, rsa_pub_spki_b64: &str) -> Result<String> {
    let der = BASE64
        .decode(rsa_pub_spki_b64.trim().as_bytes())
        .map_err(|_| E9Error::RsaInfo)?;
    let pub_key = PublicKey::from_public_key_der(&der).map_err(|_| E9Error::RsaInfo)?;
    let mut rng = getrandom::SysRng;
    let encrypted = pub_key
        .encrypt(&mut rng, Pkcs1v15Encrypt, aes_key_16.as_bytes())
        .map_err(|_| E9Error::RsaEncrypt)?;
    let rsa_key = format!("{}``RSA``", BASE64.encode(encrypted));
    let escaped = weaver_waf_escape(&rsa_key, true);
    Ok(weaver_to_hex_string(&escaped))
}

/// 复刻 `weaver_encrypt.js` 的 `weaver_encrypt(value)`：
/// AES-128-ECB + PKCS7 加密 → Base64 → WAF 字符替换 → ASCII hex + `"0a"` + `"_ec_"`。
pub fn weaver_aes_encrypt(plaintext: &str, aes_key_16: &str) -> Result<String> {
    let key_bytes = aes_key_16.as_bytes();
    if key_bytes.len() != 16 {
        return Err(E9Error::RsaEncrypt);
    }
    let cipher = Aes128::new_from_slice(key_bytes).map_err(|_| E9Error::RsaEncrypt)?;
    let mut buf = plaintext.as_bytes().to_vec();
    let pad_len = 16 - (buf.len() % 16);
    buf.extend(std::iter::repeat_n(pad_len as u8, pad_len));
    for block in buf.as_chunks_mut::<16>().0 {
        cipher.encrypt_block(block.into());
    }
    let b64 = BASE64.encode(&buf);
    let escaped = weaver_waf_escape(&b64, false);
    Ok(format!("{}_ec_", weaver_to_hex_string(&escaped)))
}

/// 复刻 `weaver_encrypt.js` 防 WAF 特殊字符替换表（顺序与原 JS 严格一致）。
fn weaver_waf_escape(input: &str, escape_backtick: bool) -> String {
    let mut s = input
        .replace('+', "_s-s_")
        .replace("on", "_s-1_")
        .replace("oN", "_s-2_")
        .replace("On", "_s-3_")
        .replace("ON", "_s-4_")
        .replace('=', "_s-5_")
        .replace("0X", "_s-6_")
        .replace("0x", "_s-7_");
    if escape_backtick {
        s = s.replace('`', "_s-8_");
    }
    s.replace('/', "_s-9_")
}

/// 复刻 `weaver_encrypt.js` 的 `String.prototype.toHexString`（逐字符 charCodeAt hex + 尾部 `"0a"`）。
fn weaver_to_hex_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2 + 2);
    for b in s.as_bytes() {
        out.push_str(&format!("{b:x}"));
    }
    out.push_str("0a");
    out
}

fn scalar_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}
