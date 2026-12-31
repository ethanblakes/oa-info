//! MCP 查询目录描述与调用指南构建。

use e9_core::query::{ParamKind, Pipeline, QueryItem};
use serde_json::{json, Value};

pub(super) fn normalize_e9_node_id(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("delete")
        || trimmed == "删除"
        || trimmed == "删除节点"
        || trimmed == "流程删除"
    {
        "-3"
    } else {
        trimmed
    }
}

fn pipeline_meta(pipeline: Pipeline) -> (&'static str, &'static str) {
    match pipeline {
        Pipeline::WeaTable(_) => ("table", "WeaTable 分页表格，返回 columns + rows（真实数据列表）"),
        Pipeline::InlineTable => ("inline_table", "内联表格，返回 columns + rows（真实数据列表）"),
        Pipeline::Rows(_) => ("rows", "对象数组列表，返回 rows（真实数据列表）"),
        Pipeline::AppTree => ("tree", "树结构节点，返回 rows/raw"),
        Pipeline::Tabs => ("tabs", "页签列表元数据"),
        Pipeline::Detail => ("detail", "单条详情对象，字段位于 raw/rows"),
        Pipeline::Conditions => (
            "conditions_metadata",
            "⚠️ 仅返回筛选/配置表单元数据（conditioninfo），不是业务数据列表！勿用于直接查挂载清单",
        ),
    }
}

pub(super) fn describe_query_item(item: &QueryItem) -> Value {
    let params: Vec<Value> = item
        .params
        .iter()
        .map(|p| {
            let kind = match p.kind {
                ParamKind::Text => "text",
                ParamKind::Number => "number",
                ParamKind::Select => "select",
            };
            let mut obj = json!({
                "key": p.key,
                "label": p.label,
                "type": kind,
                "required": p.required,
            });
            if !p.default.is_empty() {
                obj["default"] = Value::String(p.default.to_string());
            }
            if !p.choices.is_empty() {
                obj["choices"] = json!(p
                    .choices
                    .iter()
                    .map(|c| json!({"key": c.key, "label": c.label}))
                    .collect::<Vec<_>>());
            }
            obj
        })
        .collect();
    let drills: Vec<Value> = item
        .drills
        .iter()
        .map(|d| json!({"label": d.label, "target": d.target}))
        .collect();
    let (ptype, pdesc) = pipeline_meta(item.pipeline);
    json!({
        "id": item.id,
        "title": item.title,
        "category": item.category.id(),
        "category_title": item.category.title(),
        "is_business_data": item.is_business_data(),
        "business_data_scope": item.business_data_scope().map(|s| s.id()),
        "pipeline_type": ptype,
        "returns_hint": pdesc,
        "description": item.note,
        "params": params,
        "drills": drills,
    })
}

pub(super) fn describe_query_item_full(item: &QueryItem) -> Value {
    let mut base = describe_query_item(item);
    let method_str = match item.method {
        e9_core::query::Method::Get => "GET",
        e9_core::query::Method::Post => "POST",
    };
    base["method"] = Value::String(method_str.to_string());
    base["path"] = Value::String(item.path.to_string());
    if let Some(cond) = item.condition_item {
        base["condition_item"] = Value::String(cond.to_string());
    }
    let mut example_params = serde_json::Map::new();
    for p in item.params {
        if p.required {
            example_params.insert(
                p.key.to_string(),
                Value::String(if !p.default.is_empty() {
                    p.default.to_string()
                } else {
                    format!("<{}>", p.label)
                }),
            );
        }
    }
    base["usage_example"] = json!({
        "tool": "e9_query",
        "arguments": {
            "query_id": item.id,
            "params": Value::Object(example_params),
        }
    });
    if matches!(item.pipeline, Pipeline::Conditions) {
        base["warning"] = Value::String(
            "该接口返回的是表单/筛选条件元数据（conditions_metadata），不是实际记录列表。若要查看流程实际挂载的节点与附加操作 Action，请改用 e9_workflow_overview 或 wf.path.xml / wf.node.list / wf.node.action.form。".to_string()
        );
    }
    base
}

pub(super) fn build_api_guide(topic: &str) -> Value {
    let all_topics = vec![
        (
            "workflow",
            json!({
                "topic": "workflow",
                "title": "流程表结构 / 节点 / 附加操作 Action",
                "recommended_steps": [
                    "1. e9_query(query_id=\"wf.path.list\", params={\"workflowName\":\"关键词\"}) → 获取 workflowId、formId、isBill",
                    "2. e9_workflow_overview(workflow_id=\"<id>\", include_node_actions=true) → 一键获取基础信息、表单字段（表结构）、全部节点及每个节点区分前/后的附加操作（pre_actions / post_actions）",
                    "3. 只需查单个节点的前/后附加操作时，直接调用 e9_get_node_actions(workflow_id, node_id, timing=\"both\")（零噪声，准确区分节点前/节点后与启用状态）",
                    "4. 若要查看某个外部接口 Action（如 actionId=305）的 Java 类名与参数，调用 e9_query(query_id=\"wf.node.action.form\", params={\"actionid\":\"305\",\"from\":\"wf\"})"
                ],
                "pitfalls": [
                    "wf.node.pre.addin / wf.node.post.addin 目录条目走的是 conditions_metadata，请勿直接用 e9_query 调它们查挂载清单；改用 e9_get_node_actions 或 e9_workflow_overview 即可直接拿到真实的节点前/节点后 datas 清单！"
                ]
            }),
        ),
        (
            "form_js",
            json!({
                "topic": "form_js",
                "title": "流程表单 JS 与建模表单 JS",
                "recommended_steps": [
                    "流程表单 JS：e9_get_workflow_form_js(workflow_id, node_id, layout_type=\"0\")（自动通过 getModeInfo 探测 layoutid，并自动解密加密脚本）",
                    "仅查看模板信息：e9_get_workflow_node_mode_info(workflow_id, node_id)",
                    "建模表单 JS：e9_get_mode_form_js(layout_id)（自动 Base64 解码 scriptstr）"
                ],
                "pitfalls": [
                    "layout_type：0=显示模板，1=打印模板，2=移动模板。",
                    "若某节点未配置自定义 HTML/Excel 模板（modeid=-1），接口会返回说明文字与 mode_info。"
                ]
            }),
        ),
        (
            "cube",
            json!({
                "topic": "cube",
                "title": "建模引擎（应用 / 模块 / 表单表结构 / 查询列表 / 浏览按钮）",
                "recommended_steps": [
                    "1. e9_query(query_id=\"cube.app.tree\") 或 e9_list_queries(category=\"cube\", keyword=\"关键词\")",
                    "2. 按返回 drills 提示继续查模块、建模表单字段（表结构）、布局模板 ID（拿到 layoutid 后可调 e9_get_mode_form_js）"
                ]
            }),
        ),
        (
            "ecode",
            json!({
                "topic": "ecode",
                "title": "e-code 前端开发平台源码",
                "recommended_steps": [
                    "1. e9_list_ecode() → 从 root_tree.typeList 获取全部真实根目录分类（不要只看 default_folders！）",
                    "2. e9_list_ecode(type_id=\"<分类id>\") → 展开分类下的子分类（typeList）与项目文件夹（childFolder）",
                    "3. e9_list_ecode(folder_id=\"<文件夹id>\") → 展开文件夹下的子文件夹与源码文件（childFile，含文件 id）",
                    "4. e9_get_ecode(id=\"<file_id>\") → 读取文件完整源码 content"
                ]
            }),
        ),
        (
            "system",
            json!({
                "topic": "system",
                "title": "系统与角色权限 / 人员查询",
                "recommended_steps": [
                    "人员查询列表：e9_query(query_id=\"sys.hrm.list\", params={\"resourcename\":\"姓名或登录名\",\"status\":\"8\"}) → 拿到人员 id 后可继续查卡片/系统信息/角色",
                    "人员详情卡片：e9_query(query_id=\"sys.hrm.card\", params={\"id\":\"<人员ID>\"})",
                    "人员系统信息（登录名/安全级别）：e9_query(query_id=\"sys.hrm.sysinfo\", params={\"id\":\"<人员ID>\"})",
                    "人员所属角色：e9_query(query_id=\"sys.hrm.roles\", params={\"id\":\"<人员ID>\"})",
                    "角色列表：e9_query(query_id=\"sys.role.list\")",
                    "权限组/组织树/流程首页统计：e9_list_queries(category=\"system\")"
                ]
            }),
        ),
        (
            "integration",
            json!({
                "topic": "integration",
                "title": "集成中心（数据源 / LDAP / 调度任务 / 接口注册）",
                "recommended_steps": [
                    "先用 e9_list_queries(category=\"integration\", keyword=\"数据源|ldap|调度|接口\") 查看具体接口与参数",
                    "注意筛选条件类（*.cond）返回的是 conditions_metadata，不是数据列表"
                ]
            }),
        ),
    ];

    let guides: Vec<Value> = all_topics
        .into_iter()
        .filter(|(k, _)| topic.is_empty() || *k == topic || k.contains(topic))
        .map(|(_, v)| v)
        .collect();

    json!({
        "summary": "不确定调哪个接口时先看本指南；调用陌生 query_id 前可用 e9_describe_query(query_id=...) 查看返回类型与参数说明。",
        "guides": guides,
    })
}
