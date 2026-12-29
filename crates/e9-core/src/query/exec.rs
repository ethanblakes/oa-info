//! 通用查询执行器（tech-design §5.6）：参数合并、请求、WeaTable 两段式、钻取参数解析。
//!
//! 只读约束：本模块只会向目录条目的 `path` 与两个固定的只读端点
//! [`TABLE_DATAS_PATH`] / [`TABLE_COUNTS_PATH`] 发起请求；不构造写操作。
//!
//! 日志约束：仅 `tracing::debug!(item, page, ok[, error], "查询完成")` 级别事件，
//! 不记录响应 body、表单值、query 参数值、Cookie 或 URL query。

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::error::{E9Error, Result};
use crate::http::{OaClient, QUERY_REFERER};
use crate::query::catalog;
use crate::query::mask::mask_value;
use crate::query::parse::{
    failure_message, parse_conditions, parse_detail, parse_entry_key, parse_wea_table, to_table,
};
use crate::query::types::*;

/// WeaTable 第二段默认每页条数。
pub const DEFAULT_PAGE_SIZE: u32 = 20;
/// WeaTable 数据端点（只读 POST）。
pub const TABLE_DATAS_PATH: &str = "/api/ec/dev/table/datas";
/// WeaTable 总数端点（只读 POST）。
pub const TABLE_COUNTS_PATH: &str = "/api/ec/dev/table/counts";

/// 一次查询执行请求。
#[derive(Debug, Clone, Copy)]
pub struct ExecuteRequest<'a> {
    /// 目标查询条目（静态目录）。
    pub item: &'a QueryItem,
    /// 工作台用户输入（静态 param 输入 + 条件字段输入，含空串）。
    pub filters: &'a [(String, String)],
    /// 页码（1 起；小于 1 按 1 处理）。
    pub page: u32,
    /// 每页条数（`None` 用 [`DEFAULT_PAGE_SIZE`]）。
    pub page_size: Option<u32>,
    /// `Some` → 跳过入口直接第二段（仅 WeaTable 翻页）。
    pub data_key: Option<&'a str>,
}

/// 合并请求参数：`fixed` 优先且不可被覆盖 → `params`（用户值 > `default`；空值且
/// `default_from` 时取同条目父参数已解析值；必填为空 → `MissingParam(label)`）→
/// 其余用户筛选（跳过已存在键，空值跳过，非空值原样透传）。保持插入顺序。
pub fn build_filters(
    item: &QueryItem,
    filters: &[(String, String)],
) -> Result<Vec<(String, String)>> {
    let mut out: Vec<(String, String)> = Vec::new();

    // 1) fixed：常量参数，优先级最高且不可被用户筛选覆盖。
    for (key, value) in item.fixed {
        push_if_absent(&mut out, key, (*value).to_string());
    }

    // 2) params：用户值（trim 非空）> default > default_from（同条目父参数已解析值）。
    for spec in item.params {
        if out.iter().any(|(k, _)| k == spec.key) {
            // fixed 已含同键（目录规则禁止；防御性跳过，保证 fixed 不被覆盖）。
            continue;
        }
        let mut value = user_value(filters, spec.key);
        if value.is_none() {
            let default = spec.default.trim();
            if !default.is_empty() {
                value = Some(default.to_string());
            }
        }
        if value.is_none() {
            value = spec.default_from.and_then(|parent| {
                out.iter()
                    .find(|(k, _)| k == parent)
                    .map(|(_, parent_value)| parent_value.clone())
                    .filter(|parent_value| !parent_value.trim().is_empty())
            });
        }
        match value {
            Some(v) => out.push((spec.key.to_string(), v)),
            None if spec.required => {
                return Err(E9Error::MissingParam(spec.label.to_string()));
            }
            None => {}
        }
    }

    // 3) 其余用户筛选：跳过已存在键；空值跳过；非空值原样透传。
    for (key, value) in filters {
        if out.iter().any(|(k, _)| k == key) {
            continue;
        }
        if value.trim().is_empty() {
            continue;
        }
        out.push((key.clone(), value.clone()));
    }

    Ok(out)
}

/// GET：`path` + `?` + url 编码参数（若 `path` 已含 query 则用 `&` 追加）+
/// `&__random__=` + millis；无参数时为 `path?__random__=<millis>`。POST：原样返回 `path`。
///
/// 说明：参数编码由调用方（`request_json`）用 `url::form_urlencoded` 完成并把
/// 编码后的 query 并入 `path`；本函数负责追加 `__random__` 防缓存参数。
pub fn query_path_with_random(path: &str, method: Method, millis: u128) -> String {
    match method {
        Method::Post => path.to_string(),
        Method::Get => {
            if path.contains('?') {
                let separator = if path.ends_with('?') || path.ends_with('&') {
                    ""
                } else {
                    "&"
                };
                format!("{path}{separator}__random__={millis}")
            } else {
                format!("{path}?__random__={millis}")
            }
        }
    }
}

/// 执行条件条目：请求 `item`（其 `params` 缺必填 → `Ok(vec![])`），
/// [`failure_message`] → `QueryFailed`，否则 [`parse_conditions`]。
pub fn execute_conditions(
    client: &OaClient,
    item: &QueryItem,
    filters: &[(String, String)],
) -> Result<Vec<ConditionGroup>> {
    let params = match build_filters(item, filters) {
        Ok(params) => params,
        Err(E9Error::MissingParam(_)) => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let v = request_json(client, item, &params)?;
    if let Some(msg) = failure_message(&v) {
        return Err(E9Error::query_failed(msg));
    }
    Ok(parse_conditions(&v))
}

/// 解析钻取参数：对 `drill.params` 逐项：
/// - `"row:a|b"` → `row` 对象顶层键 `a`、`b` 依次取值（字符串/数字/布尔 → 字符串），
///   首个非空命中；
/// - `"param:k"` → 在 `filters` 中找 `k` 的值（未找到或为空则不添加）；
/// - `"const:v"` → 字面量 `v`（`"const:"` → 空串，仍算命中输出）。
///
/// 仅输出命中的 `(目标参数, 值)`；未知来源前缀跳过；绝不 panic。
pub fn resolve_drill_params(
    drill: &Drill,
    row: &Value,
    filters: &[(String, String)],
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (target, source) in drill.params {
        if let Some(candidates) = source.strip_prefix("row:") {
            for candidate in candidates.split('|') {
                let candidate = candidate.trim();
                if candidate.is_empty() {
                    continue;
                }
                if let Some(value) = row
                    .get(candidate)
                    .and_then(scalar_string)
                    .filter(|value| !value.trim().is_empty())
                {
                    out.push(((*target).to_string(), value));
                    break;
                }
            }
        } else if let Some(key) = source.strip_prefix("param:") {
            let hit = filters
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, value)| value)
                .filter(|value| !value.trim().is_empty());
            if let Some(value) = hit {
                out.push(((*target).to_string(), value.clone()));
            }
        } else if let Some(literal) = source.strip_prefix("const:") {
            out.push(((*target).to_string(), literal.to_string()));
        }
    }
    out
}

/// 主执行入口：按 `req.item.pipeline` 解析并返回已掩码的 [`QueryOutcome`]。
///
/// 流程（tech-design §5.6 伪代码）：
/// 1. `page = max(req.page, 1)`；
/// 2. `page == 1` 且未复用 `data_key` 且条目声明 `condition_item` 时预取条件
///    （`MissingParam` 忽略为 `[]`；会话/TLS/网络/HTTP/JSON 错误透传；其余忽略）；
/// 3. [`build_filters`] 合并参数（必填缺失 → `MissingParam`）；
/// 4. `WeaTable`：入口（或复用 `data_key`）→ `table/datas` → `table/counts` → [`parse_wea_table`]；
///    其他管线：单请求 → [`to_table`]（空表回退 [`parse_detail`]）；
/// 5. `raw` 一律经 [`mask_value`]；日志仅 item id / page / ok / 错误变体名。
///
/// 永不 panic；不记录 body / 表单值 / Cookie。
pub fn execute(client: &OaClient, req: &ExecuteRequest<'_>) -> Result<QueryOutcome> {
    let page = req.page.max(1);
    match execute_inner(client, req, page) {
        Ok(outcome) => {
            tracing::debug!(item = req.item.id, page, ok = true, "查询完成");
            Ok(outcome)
        }
        Err(err) => {
            tracing::debug!(
                item = req.item.id,
                page,
                ok = false,
                error = error_variant(&err),
                "查询完成"
            );
            Err(err)
        }
    }
}

/// 执行主体：按页码与管线分派（日志由 [`execute`] 统一记录）。
fn execute_inner(client: &OaClient, req: &ExecuteRequest<'_>, page: u32) -> Result<QueryOutcome> {
    let item = req.item;

    // 首查预取条件元数据（非致命：缺必填或不可得时为空）。
    let mut pre_conditions: Vec<ConditionGroup> = Vec::new();
    if page == 1 && req.data_key.is_none() {
        if let Some(condition_item) = item.condition_item.and_then(catalog::find) {
            match execute_conditions(client, condition_item, req.filters) {
                Ok(groups) => pre_conditions = groups,
                Err(err) if is_fatal_condition_error(&err) => return Err(err),
                Err(_) => pre_conditions = Vec::new(),
            }
        }
    }

    let params = build_filters(item, req.filters)?;
    match item.pipeline {
        Pipeline::WeaTable(kind) => {
            execute_wea_table(client, item, req, page, kind, &params, pre_conditions)
        }
        Pipeline::InlineTable
        | Pipeline::Rows(_)
        | Pipeline::AppTree
        | Pipeline::Tabs
        | Pipeline::Conditions
        | Pipeline::Detail => execute_single(client, item, &params, pre_conditions),
    }
}

/// WeaTable 两段式执行：入口取 key（或复用 `data_key`）→ `table/datas` → `table/counts`。
fn execute_wea_table(
    client: &OaClient,
    item: &QueryItem,
    req: &ExecuteRequest<'_>,
    page: u32,
    kind: EntryKey,
    params: &[(String, String)],
    pre_conditions: Vec<ConditionGroup>,
) -> Result<QueryOutcome> {
    let mut embedded_conditions: Vec<ConditionGroup> = Vec::new();
    let data_key = match req.data_key {
        Some(key) if !key.trim().is_empty() => key.to_string(),
        _ => {
            let entry = request_json(client, item, params)?;
            if let Some(msg) = failure_message(&entry) {
                return Err(E9Error::query_failed(msg));
            }
            let key = parse_entry_key(&entry, kind)?;
            // 条目内嵌条件元数据（如公共选择项列表入口）。
            embedded_conditions = parse_conditions(&entry);
            key
        }
    };

    let request_page_size = req.page_size.unwrap_or(DEFAULT_PAGE_SIZE);
    let current = page.to_string();
    let page_size_text = request_page_size.to_string();
    let datas_form: [(&str, &str); 4] = [
        ("dataKey", data_key.as_str()),
        ("current", current.as_str()),
        ("sortParams", "[]"),
        ("pageSize", page_size_text.as_str()),
    ];
    let datas = client.post_json_with_referer(TABLE_DATAS_PATH, &datas_form, QUERY_REFERER)?;
    if let Some(msg) = failure_message(&datas) {
        return Err(E9Error::query_failed(msg));
    }

    let counts = match client.post_json_with_referer(
        TABLE_COUNTS_PATH,
        &[("dataKey", data_key.as_str())],
        QUERY_REFERER,
    ) {
        Ok(value) => Some(value),
        Err(E9Error::SessionExpired) => return Err(E9Error::SessionExpired),
        Err(_) => None,
    };

    let table = parse_wea_table(&datas, counts.as_ref(), item.columns_hint);
    let conditions = if embedded_conditions.is_empty() {
        pre_conditions
    } else {
        embedded_conditions
    };
    let page_size = table.page_size.unwrap_or(request_page_size);
    Ok(QueryOutcome {
        columns: table.columns,
        rows: table.rows,
        total: table.total,
        page,
        page_size,
        data_key: Some(data_key),
        conditions,
        raw: mask_value(&datas),
    })
}

/// 非 WeaTable 单请求执行：请求 → 失败判定 → [`to_table`]（空表回退 [`parse_detail`]）。
fn execute_single(
    client: &OaClient,
    item: &QueryItem,
    params: &[(String, String)],
    pre_conditions: Vec<ConditionGroup>,
) -> Result<QueryOutcome> {
    let v = request_json(client, item, params)?;
    if let Some(msg) = failure_message(&v) {
        return Err(E9Error::query_failed(msg));
    }
    let mut table = to_table(&v, item, None);
    if table.columns.is_empty() && table.rows.is_empty() {
        table = parse_detail(&v);
    }
    let embedded_conditions = parse_conditions(&v);
    let conditions = if embedded_conditions.is_empty() {
        pre_conditions
    } else {
        embedded_conditions
    };
    let total = table.total.or(Some(table.rows.len() as u64));
    let page_size = (table.rows.len().max(1)) as u32;
    Ok(QueryOutcome {
        columns: table.columns,
        rows: table.rows,
        total,
        page: 1,
        page_size,
        data_key: None,
        conditions,
        raw: mask_value(&v),
    })
}

/// 按条目方法发起请求：GET 拼接编码参数 + `__random__` 并用查询 Referer；
/// POST 以表单提交（参数走表单）。
fn request_json(client: &OaClient, item: &QueryItem, params: &[(String, String)]) -> Result<Value> {
    match item.method {
        Method::Get => {
            let path = build_get_path(item.path, params, now_millis());
            client.get_json_with_referer(&path, QUERY_REFERER)
        }
        Method::Post => {
            let pairs: Vec<(&str, &str)> = params
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            client.post_json_with_referer(item.path, &pairs, QUERY_REFERER)
        }
    }
}

/// 构造 GET 完整路径：`path` + url 编码参数（`form_urlencoded`）+ `__random__`。
fn build_get_path(path: &str, params: &[(String, String)], millis: u128) -> String {
    let encoded = if params.is_empty() {
        String::new()
    } else {
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        serializer.extend_pairs(params.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        serializer.finish()
    };
    let with_query = if encoded.is_empty() {
        path.to_string()
    } else if path.contains('?') {
        format!("{path}&{encoded}")
    } else {
        format!("{path}?{encoded}")
    };
    query_path_with_random(&with_query, Method::Get, millis)
}

/// 当前 Unix 毫秒时间戳；系统时钟异常时取 0。
fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// 条件预取阶段需要向上透传的错误（会话/TLS/网络/HTTP/JSON 类）。
fn is_fatal_condition_error(err: &E9Error) -> bool {
    matches!(
        err,
        E9Error::SessionExpired
            | E9Error::NoPermission
            | E9Error::TlsUntrusted
            | E9Error::FingerprintChanged
            | E9Error::SsoRedirect
            | E9Error::Timeout
            | E9Error::Network
            | E9Error::HttpStatus(_)
            | E9Error::InvalidJson
    )
}

/// 错误变体名（日志脱敏：只记录变体名，不记录 Display 文案与字段值）。
fn error_variant(err: &E9Error) -> &'static str {
    match err {
        E9Error::Network => "Network",
        E9Error::Timeout => "Timeout",
        E9Error::TlsUntrusted => "TlsUntrusted",
        E9Error::FingerprintChanged => "FingerprintChanged",
        E9Error::SessionExpired => "SessionExpired",
        E9Error::NoPermission => "NoPermission",
        E9Error::HttpStatus(_) => "HttpStatus",
        E9Error::TooManyRedirects => "TooManyRedirects",
        E9Error::RedirectMissingLocation => "RedirectMissingLocation",
        E9Error::SsoRedirect => "SsoRedirect",
        E9Error::InvalidJson => "InvalidJson",
        E9Error::QueryFailed { .. } => "QueryFailed",
        E9Error::MissingParam(_) => "MissingParam",
        E9Error::UnexpectedResponse => "UnexpectedResponse",
        _ => "Other",
    }
}

/// `filters` 中 `key` 的首个非空（trim 后）值（已 trim）。
fn user_value(filters: &[(String, String)], key: &str) -> Option<String> {
    filters
        .iter()
        .find(|(k, _)| k == key)
        .and_then(|(_, value)| {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        })
}

/// 键不存在时追加参数（保持插入顺序，不覆盖已存在键）。
fn push_if_absent(out: &mut Vec<(String, String)>, key: &str, value: String) {
    if !out.iter().any(|(k, _)| k == key) {
        out.push((key.to_string(), value));
    }
}

/// 标量 → 字符串（字符串/数字/布尔）；其他类型返回 `None`。
fn scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}
