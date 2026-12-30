//! 响应解析（tech-design §5.4）：纯函数、无 I/O、不 panic。
//!
//! 约定：
//! - 所有返回的 `TableRow.raw` 与单元格均经 [`mask_value`] / [`mask_text`] 掩码；
//! - 类型不符、越界、缺键一律走默认值（空串 / 跳过 / 空 [`TableData`]），不 panic；
//! - 不解释 HTML（`strip_html` 仅剥离标签，供 `*span` 兜底纯文本展示）；
//! - 未知结构返回空 [`TableData`]，由 `exec` 在 `columns` 与 `rows` 均空时回退
//!   [`parse_detail`]。
//!
//! 顺序说明：推断列取“首行对象键迭代顺序”。`serde_json::Map` 在未启用
//! `preserve_order` 时为 `BTreeMap`（字典序），启用时为响应原顺序；两种构建
//! 下结果均为确定性顺序。

use serde_json::{json, Map, Value};

use crate::error::{E9Error, Result};
use crate::query::mask::{mask_text, mask_value};
use crate::query::types::*;

/// 条件可选值文本截断长度（字符）。
const OPTIONS_TEXT_MAX: usize = 120;
/// 详情值文本截断长度（字符）。
const DETAIL_VALUE_MAX: usize = 200;

/// 取 WeaTable 入口 key；缺失时若 [`failure_message`] 存在 → `QueryFailed`，否则 `UnexpectedResponse`。
///
/// 四形态：
/// - `TopSessionkey`：顶层 `sessionkey` 字符串；
/// - `TopDataKeyString`：顶层 `datas` 字符串（如 `{"datas":"<dataKey>"}`）；
/// - `TypedDatasString`：顶层 `datas` 字符串（如 `{"type":1,"datas":"<dataKey>"}`）；
/// - `NestedDataSessionkey`：`data.sessionkey` 字符串。
///
/// 取到的值非字符串或为空白串视为缺失。
pub fn parse_entry_key(v: &Value, kind: EntryKey) -> Result<String> {
    let found: Option<&str> = match kind {
        EntryKey::TopSessionkey => v.get("sessionkey").and_then(Value::as_str),
        EntryKey::TopDataKeyString | EntryKey::TypedDatasString => {
            v.get("datas").and_then(Value::as_str)
        }
        EntryKey::NestedDataSessionkey => v
            .get("data")
            .and_then(|d| d.get("sessionkey"))
            .and_then(Value::as_str),
    };
    match found {
        Some(key) if !key.trim().is_empty() => Ok(key.to_string()),
        _ => match failure_message(v) {
            Some(msg) => Err(E9Error::query_failed(msg)),
            None => Err(E9Error::UnexpectedResponse),
        },
    }
}

/// 响应失败判定：`status` ∈ `{"0", 0, false, "false"}` 且存在非空
/// `msg` / `message` / `errorMsg` 字符串 → `Some(截断 200 字符)`。
///
/// `status` 优先取顶层，缺失时兼容 `data.status`；文案同理兼容 `data` 下一层。
/// 成功响应的空 `msg` 不视为失败。`Some(msg)` 的文案已截断 200 字符。
pub fn failure_message(v: &Value) -> Option<String> {
    let status = v
        .get("status")
        .or_else(|| v.get("data").and_then(|d| d.get("status")));
    if !is_failure_status(status) {
        return None;
    }
    let msg = ["msg", "message", "errorMsg"].iter().find_map(|k| {
        let top = v.get(*k).and_then(Value::as_str);
        let nested = v
            .get("data")
            .and_then(|d| d.get(*k))
            .and_then(Value::as_str);
        top.or(nested).map(str::trim).filter(|s| !s.is_empty())
    })?;
    Some(truncate_chars(msg, DETAIL_VALUE_MAX))
}

/// `columns` + `datas` 数组（`InlineTable` 与 `table/datas` 响应共用）。
///
/// - 列：`dataIndex` 非空；排除 `display == "false"`、`hide == true/"true"`、以
///   `randomField` 开头的列；`title` 为空回退 `dataIndex`。
/// - 过滤后为空或仅辅助列 → [`infer_columns`]（`hint` 中存在键优先，再补其余非辅助标量键）。
/// - 行：按列取纯值（标量 → 字符串；缺失/空串回退去标签的 `<key>span`；数组/对象取
///   紧凑 JSON）；敏感列经 [`mask_text`] → `MASK`；`raw = mask_value(row)`。
pub fn parse_table_data(v: &Value, hint: &[(&str, &str)]) -> TableData {
    let mut columns: Vec<Column> = Vec::new();
    if let Some(cols) = v.get("columns").and_then(Value::as_array) {
        columns.extend(cols.iter().filter_map(column_from_value));
    }
    let row_refs = object_rows(v.get("datas"));
    if columns.is_empty() || columns.iter().all(|c| is_aux_key(&c.key)) {
        columns = infer_columns(&row_refs, hint);
    }
    let rows = build_cell_rows(&row_refs, &columns);
    TableData {
        columns,
        rows,
        total: None,
        page_size: None,
    }
}

/// WeaTable 解析：[`parse_table_data`] + `counts.count`（数或字符串）→ `total`；
/// `pageSize`（数或字符串）→ `page_size`。
///
/// `counts` 缺失、为 null 或缺少 `count` 时尝试 `v["count"]` / `v["total"]`。
pub fn parse_wea_table(v: &Value, counts: Option<&Value>, hint: &[(&str, &str)]) -> TableData {
    let mut table = parse_table_data(v, hint);
    table.total = counts
        .and_then(|c| c.get("count"))
        .and_then(parse_u64_value)
        .or_else(|| v.get("count").and_then(parse_u64_value))
        .or_else(|| v.get("total").and_then(parse_u64_value));
    table.page_size = v.get("pageSize").and_then(parse_u32_value);
    table
}

/// `Rows(key)` 解析：响应 `key`（`key == ""` 取 `datas`）为对象数组；否则回退 [`parse_detail`]。
///
/// - 列：`hint`（键存在于任一行）+ 其余非辅助标量键（首行顺序）。
/// - 辅助键：以 `span` 结尾 / 以 `randomField` 开头 / `cnt`+数字 / `result`+数字。
/// - 单元格敏感键经 [`mask_text`]；`raw = mask_value(row)`。
pub fn parse_rows(v: &Value, key: &str, hint: &[(&str, &str)]) -> TableData {
    let arr = if key.is_empty() {
        v.get("datas")
    } else {
        v.get(key)
    };
    let row_refs = match arr.and_then(Value::as_array) {
        Some(items) if items.iter().all(Value::is_object) => items
            .iter()
            .filter_map(Value::as_object)
            .collect::<Vec<_>>(),
        _ => return parse_detail(v),
    };
    let columns = infer_columns(&row_refs, hint);
    let rows = build_cell_rows(&row_refs, &columns);
    TableData {
        columns,
        rows,
        total: None,
        page_size: None,
    }
}

/// `AppTree` 解析：遍历 `appList[]`。
///
/// - 有 `childs` → 每个 child 一行：应用ID（父应用 `id`/`key`）、应用名称、子项ID
///   （child `id`/`key`）、子项名称（child `name`）、表名（child `subname`）；
///   `raw = child 对象合并 {"appid": child.id/key}`（child 无 id/key 时取父 appid）。
/// - 无 `childs`（或为空）→ 自身一行：应用ID=`id`/`key`、应用名称=`name`，子项列为空、
///   表名取 `subname`；`raw` 保留 `appid=id` 与 `key`。
///
/// 列标题为简体中文；无 `appList` 数组时返回空 [`TableData`]。
pub fn parse_app_tree(v: &Value) -> TableData {
    let Some(apps) = v.get("appList").and_then(Value::as_array) else {
        return TableData::default();
    };
    let columns = vec![
        column("appid", "应用ID"),
        column("appname", "应用名称"),
        column("childid", "子项ID"),
        column("childname", "子项名称"),
        column("subname", "表名"),
    ];
    let mut rows: Vec<TableRow> = Vec::new();
    for app in apps.iter().filter_map(Value::as_object) {
        let app_id = field_str(app, "id")
            .or_else(|| field_str(app, "key"))
            .unwrap_or_default();
        let app_name = field_str(app, "name").unwrap_or_default();
        let children: Vec<&Map<String, Value>> = app
            .get("childs")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_object).collect())
            .unwrap_or_default();
        if children.is_empty() {
            // 无子项：自身一行。
            let mut raw_obj = app.clone();
            raw_obj.insert("appid".to_string(), Value::String(app_id.clone()));
            if !raw_obj.contains_key("key") {
                raw_obj.insert("key".to_string(), Value::String(app_id.clone()));
            }
            let cells = vec![
                mask_text("appid", &app_id),
                mask_text("appname", &app_name),
                String::new(),
                String::new(),
                mask_text("subname", &field_str(app, "subname").unwrap_or_default()),
            ];
            rows.push(TableRow {
                cells,
                raw: mask_value(&Value::Object(raw_obj)),
            });
            continue;
        }
        for child in children {
            let child_id = field_str(child, "id")
                .or_else(|| field_str(child, "key"))
                .unwrap_or_default();
            let child_key = if child_id.is_empty() {
                field_str(child, "domid").unwrap_or_default()
            } else {
                child_id.clone()
            };
            let appid_for_raw = if child_id.is_empty() {
                app_id.clone()
            } else {
                child_id.clone()
            };
            let mut raw_obj = child.clone();
            raw_obj.insert("appid".to_string(), Value::String(appid_for_raw));
            let cells = vec![
                mask_text("appid", &app_id),
                mask_text("appname", &app_name),
                mask_text("childid", &child_key),
                mask_text("childname", &field_str(child, "name").unwrap_or_default()),
                mask_text("subname", &field_str(child, "subname").unwrap_or_default()),
            ];
            rows.push(TableRow {
                cells,
                raw: mask_value(&Value::Object(raw_obj)),
            });
        }
    }
    TableData {
        columns,
        rows,
        total: None,
        page_size: None,
    }
}

/// `Tabs` 解析：依次查找 `tabs` / `datas` / `mainListTabNames` 数组。
///
/// 列 = `title` → "名称" + 首个对象其余标量键（跳过 `title` 与辅助键，标题用键名）。
/// 元素为字符串时只填"名称"列。行 `raw = mask_value(元素)`；无数组返回空 [`TableData`]。
pub fn parse_tabs(v: &Value) -> TableData {
    let arr = ["tabs", "datas", "mainListTabNames"]
        .iter()
        .find_map(|k| v.get(*k).and_then(Value::as_array));
    let Some(arr) = arr else {
        return TableData::default();
    };
    let mut rest_keys: Vec<String> = Vec::new();
    if let Some(first) = arr.iter().find_map(Value::as_object) {
        for (k, val) in first {
            if k == "title" || is_aux_key(k) {
                continue;
            }
            if is_scalar(val) {
                rest_keys.push(k.clone());
            }
        }
    }
    let mut columns = vec![column("title", "名称")];
    columns.extend(rest_keys.iter().map(|k| column(k, k)));
    let mut rows: Vec<TableRow> = Vec::new();
    for item in arr {
        match item {
            Value::Object(map) => {
                let mut cells = Vec::with_capacity(columns.len());
                cells.push(mask_text(
                    "title",
                    &field_str(map, "title").unwrap_or_default(),
                ));
                cells.extend(rest_keys.iter().map(|k| cell_text(map, k)));
                rows.push(TableRow {
                    cells,
                    raw: mask_value(item),
                });
            }
            Value::String(s) => {
                let mut cells = vec![mask_text("title", s)];
                cells.extend(rest_keys.iter().map(|_| String::new()));
                rows.push(TableRow {
                    cells,
                    raw: mask_value(item),
                });
            }
            _ => {}
        }
    }
    TableData {
        columns,
        rows,
        total: None,
        page_size: None,
    }
}

/// `Detail` 解析：顶层 `(key, value)` 键值视图。
///
/// - 标量（含 null → `""`）→ 一行 `(key, 值字符串)`；
/// - 对象 → 展开一层 `(key.subkey, 值 / 紧凑 JSON)`（空对象输出一行 `"{}"`）；
/// - 数组 → 单行紧凑 JSON；
/// - 列固定 `[("field","字段"),("value","值")]`；单元格文本截断 200 字符；
///   `raw` 保留完整（未截断）且已掩码的字段 JSON（对象/数组嵌套原样保留）。
pub fn parse_detail(v: &Value) -> TableData {
    let columns = vec![column("field", "字段"), column("value", "值")];
    let mut rows: Vec<TableRow> = Vec::new();
    let Some(map) = v.as_object() else {
        return TableData {
            columns,
            rows,
            total: None,
            page_size: None,
        };
    };
    for (key, value) in map {
        match value {
            Value::Object(sub) => {
                if sub.is_empty() {
                    let raw = mask_value(&single_entry(key, value));
                    rows.push(TableRow {
                        cells: vec![key.clone(), mask_text(key, "{}")],
                        raw,
                    });
                    continue;
                }
                for (sub_key, sub_value) in sub {
                    let field = format!("{key}.{sub_key}");
                    let text = detail_text(sub_value);
                    let truncated = truncate_chars(&text, DETAIL_VALUE_MAX);
                    let cell = mask_text(key, &mask_text(sub_key, &truncated));
                    let raw = mask_value(&nested_entry(key, sub_key, sub_value));
                    rows.push(TableRow {
                        cells: vec![field, cell],
                        raw,
                    });
                }
            }
            Value::Array(_) => {
                // 顶层数组：先递归掩码再序列化（数组元素可能含敏感键）。
                let text = compact_json(&mask_value(value));
                let cell = mask_text(key, &truncate_chars(&text, DETAIL_VALUE_MAX));
                rows.push(TableRow {
                    cells: vec![key.clone(), cell],
                    raw: mask_value(&single_entry(key, value)),
                });
            }
            _ => {
                let text = detail_text(value);
                let cell = mask_text(key, &truncate_chars(&text, DETAIL_VALUE_MAX));
                rows.push(TableRow {
                    cells: vec![key.clone(), cell],
                    raw: mask_value(&single_entry(key, value)),
                });
            }
        }
    }
    TableData {
        columns,
        rows,
        total: None,
        page_size: None,
    }
}

/// 条件元数据解析。
///
/// 依次在顶层、`data` 下查找 `conditioninfo` | `formField` | `condition` | `conditions`
/// 数组（取首个非空数组）。
/// - 元素含 `items` → 分组（`title` / `name` 可选）与组内字段；
/// - 元素含 `domkey` → 单字段组（`title = None`）；
/// - 字段：`label` → `domkey[0]` → `"未命名"`；`domkey` 数组/字符串取首项；
///   `hide == true/"true"` 或 `belong == "MOBILE"` 跳过；
/// - `kind`：`INPUT` → `Input`；含 `SELECT` → `Select`；含 `BROWSER` → `Browser`；其余 `Other`；
/// - `options`：`{key, showname → label, selected}`；`visible == false` 跳过。
///
/// 空字段组不输出；无元数据返回空 `Vec`。
pub fn parse_conditions(v: &Value) -> Vec<ConditionGroup> {
    let found = find_condition_array(v).or_else(|| v.get("data").and_then(find_condition_array));
    let Some(elements) = found else {
        return Vec::new();
    };

    let mut groups: Vec<ConditionGroup> = Vec::new();
    for element in elements {
        let Some(obj) = element.as_object() else {
            continue;
        };
        if let Some(items) = obj.get("items").and_then(Value::as_array) {
            let title = field_str(obj, "title").or_else(|| field_str(obj, "name"));
            let fields: Vec<ConditionField> =
                items.iter().filter_map(parse_condition_field).collect();
            if !fields.is_empty() {
                groups.push(ConditionGroup { title, fields });
            }
        } else if obj.contains_key("domkey") {
            if let Some(field) = parse_condition_field(element) {
                groups.push(ConditionGroup {
                    title: None,
                    fields: vec![field],
                });
            }
        }
    }
    groups
}

/// 条件字段表：列 `[分组/标签/字段键/类型/可选值]`。
///
/// 可选值 = `key=label; ...` 截断 120 字符；每行 `raw` 为该字段的掩码 JSON 结构。
pub fn conditions_to_table(groups: &[ConditionGroup]) -> TableData {
    let columns = vec![
        column("group", "分组"),
        column("label", "标签"),
        column("key", "字段键"),
        column("kind", "类型"),
        column("options", "可选值"),
    ];
    let mut rows: Vec<TableRow> = Vec::new();
    for group in groups {
        let group_title = group.title.clone().unwrap_or_default();
        for field in &group.fields {
            let kind_text = condition_kind_text(field.kind);
            let options_text: Vec<String> = field
                .options
                .iter()
                .map(|o| {
                    let key = &o.key;
                    let label = &o.label;
                    format!("{key}={label}")
                })
                .collect();
            let options_text = truncate_chars(&options_text.join("; "), OPTIONS_TEXT_MAX);
            let options_json: Vec<Value> = field
                .options
                .iter()
                .map(|o| json!({ "key": o.key, "label": o.label, "selected": o.selected }))
                .collect();
            let raw = mask_value(&json!({
                "group": group.title,
                "label": field.label,
                "key": field.key,
                "kind": kind_text,
                "options": options_json,
            }));
            rows.push(TableRow {
                cells: vec![
                    mask_text("group", &group_title),
                    mask_text("label", &field.label),
                    mask_text("key", &field.key),
                    kind_text.to_string(),
                    mask_text("options", &options_text),
                ],
                raw,
            });
        }
    }
    TableData {
        columns,
        rows,
        total: None,
        page_size: None,
    }
}

/// 管线分派：按 `item.pipeline` 调用对应解析函数（`WeaTable` 使用传入的 `counts`）。
///
/// 兜底：`Rows` 取不到对象数组 → `parse_detail`；`InlineTable` 无 `columns` 且无 `datas`
/// → `parse_detail`；`Tabs` 无数组 → `parse_detail`；`Conditions` 无元数据 → `parse_detail`。
pub fn to_table(v: &Value, item: &QueryItem, counts: Option<&Value>) -> TableData {
    match item.pipeline {
        Pipeline::WeaTable(_) => parse_wea_table(v, counts, item.columns_hint),
        Pipeline::InlineTable => {
            let has_columns = v.get("columns").and_then(Value::as_array).is_some();
            let has_datas = v.get("datas").and_then(Value::as_array).is_some();
            if has_columns || has_datas {
                parse_table_data(v, item.columns_hint)
            } else {
                parse_detail(v)
            }
        }
        Pipeline::Rows(key) => {
            let arr = if key.is_empty() {
                v.get("datas")
            } else {
                v.get(key)
            };
            match arr.and_then(Value::as_array) {
                Some(items) if items.iter().all(Value::is_object) => {
                    parse_rows(v, key, item.columns_hint)
                }
                _ => parse_detail(v),
            }
        }
        Pipeline::AppTree => parse_app_tree(v),
        Pipeline::Tabs => {
            let has_array = ["tabs", "datas", "mainListTabNames"]
                .iter()
                .any(|k| v.get(*k).and_then(Value::as_array).is_some());
            if has_array {
                parse_tabs(v)
            } else {
                parse_detail(v)
            }
        }
        Pipeline::Conditions => {
            let groups = parse_conditions(v);
            if groups.is_empty() {
                parse_detail(v)
            } else {
                conditions_to_table(&groups)
            }
        }
        Pipeline::Detail => parse_detail(v),
    }
}

/// 去 HTML 标签：`<...>` → `""`，并还原实体
/// `&amp;` / `&lt;` / `&gt;` / `&quot;` / `&#39;` / `&nbsp;`（`&nbsp;` → 空格）。
///
/// 单遍处理（不二次解码 `&amp;lt;`）；`<` 后不是字母/`/`/`!`/`?` 时按普通字符保留
/// （如 `a < b`）；不解释标签语义、不发网络请求、不 panic。
pub fn strip_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    let mut in_tag = false;
    while let Some(c) = chars.next() {
        if in_tag {
            if c == '>' {
                in_tag = false;
            }
            continue;
        }
        if c == '<' {
            match chars.peek() {
                Some(next) if next.is_ascii_alphabetic() || matches!(*next, '/' | '!' | '?') => {
                    in_tag = true;
                }
                _ => out.push('<'),
            }
            continue;
        }
        if c == '&' {
            match take_entity(&mut chars) {
                Some(decoded) => out.push_str(decoded),
                None => out.push('&'),
            }
            continue;
        }
        out.push(c);
    }
    out
}

// ---------------------------------------------------------------------------
// 内部辅助（不导出）
// ---------------------------------------------------------------------------

/// 从字符流中尝试识别并消费一个已知实体（`&` 之后的部分）。
fn take_entity(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<&'static str> {
    let mut probe = chars.clone();
    let mut name = String::new();
    while name.len() < 8 {
        match probe.next() {
            Some(';') => {
                let decoded = match name.as_str() {
                    "amp" => "&",
                    "lt" => "<",
                    "gt" => ">",
                    "quot" => "\"",
                    "#39" => "'",
                    "nbsp" => " ",
                    _ => return None,
                };
                // 消费原始迭代器中的 name 字符与结尾 ';'。
                for _ in 0..=name.len() {
                    chars.next();
                }
                return Some(decoded);
            }
            Some(ch) if ch.is_ascii_alphanumeric() || ch == '#' => name.push(ch),
            _ => return None,
        }
    }
    None
}

/// 在单个容器对象中按固定顺序查找首个非空条件元数据数组
/// （`conditioninfo` | `conditionInfo` | `formField` | `condition` | `conditions`）。
fn find_condition_array(container: &Value) -> Option<&Vec<Value>> {
    const KEYS: [&str; 5] = [
        "conditioninfo",
        "conditionInfo",
        "formField",
        "condition",
        "conditions",
    ];
    KEYS.iter().find_map(|key| {
        container
            .get(*key)
            .and_then(Value::as_array)
            .filter(|arr| !arr.is_empty())
    })
}

/// 构造列定义（key 与 title 均为 `&str`）。
fn column(key: &str, title: &str) -> Column {
    Column {
        key: key.to_string(),
        title: title.to_string(),
    }
}

/// 从 `columns[]` 元素构造列；不满足条件返回 `None`。
fn column_from_value(c: &Value) -> Option<Column> {
    let obj = c.as_object()?;
    let key = field_str(obj, "dataIndex")?;
    if is_false_like(obj.get("display")) || is_true_like(obj.get("hide")) {
        return None;
    }
    if key.starts_with("randomField") {
        return None;
    }
    let title = field_str(obj, "title").unwrap_or_else(|| key.clone());
    Some(Column { key, title })
}

/// 推断列：`hint` 中存在键优先（`hint` 顺序），再补首行其余非辅助标量键（首行顺序）。
///
/// 无行数据时（空数组）输出 `hint` 全部列（若有），否则为空。
fn infer_columns(rows: &[&Map<String, Value>], hint: &[(&str, &str)]) -> Vec<Column> {
    let mut columns: Vec<Column> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (key, title) in hint {
        let exists = rows.is_empty() || rows.iter().any(|row| row.contains_key(*key));
        if exists && !seen.iter().any(|s| s.as_str() == *key) {
            seen.push((*key).to_string());
            columns.push(column(key, title));
        }
    }
    if let Some(first) = rows.first() {
        for (key, value) in *first {
            if is_scalar(value) && !is_aux_key(key) && !seen.iter().any(|s| s == key) {
                seen.push(key.clone());
                columns.push(column(key, key));
            }
        }
    }
    columns
}

/// 把 `datas`（或类似数组）转成对象引用列表（非对象元素跳过）。
fn object_rows(arr: Option<&Value>) -> Vec<&Map<String, Value>> {
    arr.and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_object).collect())
        .unwrap_or_default()
}

/// 按列定义生成行（单元格文本 + 掩码 raw）。
fn build_cell_rows(rows: &[&Map<String, Value>], columns: &[Column]) -> Vec<TableRow> {
    rows.iter()
        .map(|row| {
            let cells = columns.iter().map(|c| cell_text(row, &c.key)).collect();
            TableRow {
                cells,
                raw: mask_value(&Value::Object((*row).clone())),
            }
        })
        .collect()
}

/// 单元格取值：优先采用非空的去标签 `<key>span`（E9 WeaTable 的 transMethod 展示值，
/// 如状态中文、下次执行时间、机构/表单名）；缺失或为空时回退原始标量值；敏感键掩码。
/// 注意：行原始对象 `TableRow.raw` 仍完整保留原始 ID 与 `*span`，不影响钻取取 ID。
fn cell_text(row: &Map<String, Value>, key: &str) -> String {
    if let Some(span) = span_fallback(row, key) {
        if !span.trim().is_empty() {
            return mask_text(key, &span);
        }
    }
    let text = match row.get(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(v @ (Value::Array(_) | Value::Object(_))) => {
            // 嵌套 JSON 先经 `mask_value` 递归掩码再序列化（敏感键不得进入单元格文本）。
            compact_json(&mask_value(v))
        }
        _ => String::new(),
    };
    mask_text(key, &text)
}

/// `<key>span` HTML 兜底：取字符串并剥离标签。
fn span_fallback(row: &Map<String, Value>, key: &str) -> Option<String> {
    let span_key = format!("{key}span");
    row.get(&span_key).and_then(Value::as_str).map(strip_html)
}

/// 详情值文本：标量 → 字符串（null → `""`）；对象/数组 → 先递归掩码再紧凑 JSON。
fn detail_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
        other => compact_json(&mask_value(other)),
    }
}

/// 紧凑 JSON（失败时返回空串，不 panic）。
fn compact_json(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// 单键对象 `{key: value}`（用于详情行 raw）。
fn single_entry(key: &str, value: &Value) -> Value {
    let mut map = Map::new();
    map.insert(key.to_string(), value.clone());
    Value::Object(map)
}

/// 嵌套单键对象 `{key: {sub_key: sub_value}}`（用于详情对象展开行 raw）。
fn nested_entry(key: &str, sub_key: &str, sub_value: &Value) -> Value {
    let mut inner = Map::new();
    inner.insert(sub_key.to_string(), sub_value.clone());
    let mut outer = Map::new();
    outer.insert(key.to_string(), Value::Object(inner));
    Value::Object(outer)
}

/// 解析单个条件字段（供分组 `items` 与单字段元素共用）。
fn parse_condition_field(element: &Value) -> Option<ConditionField> {
    let obj = element.as_object()?;
    if is_true_like(obj.get("hide")) {
        return None;
    }
    if field_str(obj, "belong").as_deref() == Some("MOBILE") {
        return None;
    }
    // domkey 数组/字符串取首项；缺失时 key 为空串（label 回退链末项 "未命名" 仍可达）。
    let key = match obj.get("domkey") {
        Some(Value::Array(items)) => items.first().and_then(scalar_string),
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
    .map(|s| s.trim().to_string())
    .unwrap_or_default();
    let label = field_str(obj, "label").unwrap_or_else(|| {
        if key.is_empty() {
            "未命名".to_string()
        } else {
            key.clone()
        }
    });
    let condition_type = field_str(obj, "conditionType")
        .unwrap_or_default()
        .to_ascii_uppercase();
    let kind = if condition_type == "INPUT" {
        ConditionKind::Input
    } else if condition_type.contains("SELECT") {
        ConditionKind::Select
    } else if condition_type.contains("BROWSER") {
        ConditionKind::Browser
    } else {
        ConditionKind::Other
    };
    let mut options: Vec<ConditionOption> = Vec::new();
    if let Some(items) = obj.get("options").and_then(Value::as_array) {
        for option in items {
            let Some(opt) = option.as_object() else {
                continue;
            };
            if is_false_like(opt.get("visible")) {
                continue;
            }
            let Some(opt_key) = opt.get("key").and_then(scalar_string) else {
                continue;
            };
            let opt_label = field_str(opt, "showname").unwrap_or_else(|| opt_key.clone());
            options.push(ConditionOption {
                key: opt_key,
                label: opt_label,
                selected: is_true_like(opt.get("selected")),
            });
        }
    }
    Some(ConditionField {
        label,
        key,
        kind,
        options,
    })
}

/// 条件字段类型的中文展示文本。
fn condition_kind_text(kind: ConditionKind) -> &'static str {
    match kind {
        ConditionKind::Input => "文本输入",
        ConditionKind::Select => "下拉选择",
        ConditionKind::Browser => "浏览按钮",
        ConditionKind::Other => "其他",
    }
}

/// 键是否为辅助键：以 `span` 结尾 / 以 `randomField` 开头 / `cnt`+数字 / `result`+数字。
fn is_aux_key(key: &str) -> bool {
    key.ends_with("span")
        || key.starts_with("randomField")
        || is_numbered_prefix(key, "cnt")
        || is_numbered_prefix(key, "result")
}

/// 判断 `key` 是否为 `prefix` + 非空纯数字（如 `cnt2`、`result1`）。
fn is_numbered_prefix(key: &str, prefix: &str) -> bool {
    match key.strip_prefix(prefix) {
        Some(rest) => !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()),
        None => false,
    }
}

/// JSON 标量（字符串/数字/布尔）。
fn is_scalar(value: &Value) -> bool {
    matches!(value, Value::String(_) | Value::Number(_) | Value::Bool(_))
}

/// 标量 → 字符串（null/对象/数组 → `None`）；空串保留 `Some("")`。
fn scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// 取对象中的非空标量字段（字符串需 trim 后非空）；对象/数组/null 返回 `None`。
fn field_str(obj: &Map<String, Value>, key: &str) -> Option<String> {
    match obj.get(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::Bool(b)) => Some(b.to_string()),
        _ => None,
    }
}

/// 真值判定：`true` 或字符串 `"true"`（忽略大小写）。
fn is_true_like(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// 假值判定：`false` 或字符串 `"false"`（忽略大小写）；缺失视为非假。
fn is_false_like(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(b)) => !*b,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("false"),
        _ => false,
    }
}

/// 失败状态判定：`"0"` / `0` / `false` / `"false"`。
fn is_failure_status(value: Option<&Value>) -> bool {
    match value {
        Some(Value::String(s)) => s == "0" || s.eq_ignore_ascii_case("false"),
        Some(Value::Number(n)) => n.as_u64() == Some(0) || n.as_i64() == Some(0),
        Some(Value::Bool(b)) => !*b,
        _ => false,
    }
}

/// 数字或字符串 → `u64`（负数/小数/非法字符串 → `None`）。
fn parse_u64_value(value: &Value) -> Option<u64> {
    match value {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

/// 数字或字符串 → `u32`（越界/非法字符串 → `None`）。
fn parse_u32_value(value: &Value) -> Option<u32> {
    match value {
        Value::Number(n) => n.as_u64().and_then(|v| u32::try_from(v).ok()),
        Value::String(s) => s.trim().parse::<u32>().ok(),
        _ => None,
    }
}

/// 按字符截断（不切断 UTF-8）。
fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

// CR-001 回归：嵌套 JSON（对象/数组内二级以上敏感键）在单元格、详情值与 raw 中均须掩码。
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nested_sensitive_values_are_masked_in_cells() {
        let v = json!({
            "columns": [{"dataIndex": "info", "title": "信息"}],
            "datas": [
                {"info": {"nested": {"password": "DEMO-PLAINTEXT", "token": "DEMO-TOKEN"}}},
                {"info": {"secret": "DEMO-SECRET", "items": [{"accessToken": "DEMO-AT"}]}}
            ]
        });
        let table = parse_table_data(&v, &[]);
        let idx = table
            .columns
            .iter()
            .position(|c| c.key == "info")
            .expect("应推断出 info 列");
        for row in &table.rows {
            let cell = &row.cells[idx];
            assert!(!cell.contains("DEMO-"), "单元格泄漏明文：{cell}");
            assert!(cell.contains("******"), "单元格未掩码：{cell}");
            assert!(!row.raw.to_string().contains("DEMO-"), "raw 泄漏明文");
        }
    }

    #[test]
    fn nested_sensitive_values_are_masked_in_detail_expansion() {
        let v = json!({"baseInfo": {"nested": {"password": "DEMO-PASSWORD"}}});
        let table = parse_detail(&v);
        assert_eq!(table.rows.len(), 1);
        assert_eq!(table.rows[0].cells[0], "baseInfo.nested");
        assert!(!table.rows[0].cells[1].contains("DEMO-PASSWORD"));
        assert!(table.rows[0].cells[1].contains("******"));
        assert!(!table.rows[0].raw.to_string().contains("DEMO-PASSWORD"));
    }

    #[test]
    fn top_level_array_detail_values_are_masked() {
        let v = json!({"list": [{"token": "DEMO-TOKEN"}, {"password": "DEMO-PASSWORD"}]});
        let table = parse_detail(&v);
        assert_eq!(table.rows.len(), 1);
        let cell = &table.rows[0].cells[1];
        assert!(!cell.contains("DEMO-"), "数组详情泄漏明文：{cell}");
        assert!(cell.contains("******"), "数组详情未掩码：{cell}");
        assert!(!table.rows[0].raw.to_string().contains("DEMO-"));
    }

    #[test]
    fn nested_sensitive_values_are_masked_in_rows_hint_and_tabs() {
        let rows = parse_rows(
            &json!({"datas": [{"extra": {"pwd": "DEMO-PWD"}}]}),
            "",
            &[("extra", "扩展")],
        );
        assert!(!rows.rows[0].cells[0].contains("DEMO-PWD"));
        assert!(rows.rows[0].cells[0].contains("******"));
        assert!(!rows.rows[0].raw.to_string().contains("DEMO-PWD"));

        let tabs = parse_tabs(&json!({"tabs": [{"title": "页签", "meta": {"secret": "DEMO-S"}}]}));
        assert!(!tabs.rows[0].raw.to_string().contains("DEMO-S"));
    }
}
