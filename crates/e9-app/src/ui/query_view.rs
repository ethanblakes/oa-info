//! 查询工作台：头部（面包屑/返回上级/条目提示）、筛选区、状态区、动态表格
//! （固定表头/横向滚动/行选中）、分页条与右侧行详情/原始 JSON 面板（tech-design §5.9）。
//! 所有查询结果均来自 `QueryWorkbenchState`（已由 core 掩码）。

use e9_core::query::{find, Drill, ParamKind};
use e9_core::serde_json;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Disableable as _};
use gpui_kit::prelude::*;
use gpui_kit::{div, px, Context, Div, SharedString};

use crate::app_state::RootView;

/// 每页条数候选（与 `QueryWorkbenchState` 允许值一致）。
const PAGE_SIZES: [u32; 4] = [10, 20, 50, 100];
/// JSON 面板最多渲染行数（超出截断并提示）。
const MAX_JSON_LINES: usize = 2000;

/// 渲染查询工作台（占满右侧内容区剩余高度）。
pub fn render(root: &mut RootView, cx: &mut Context<RootView>) -> Div {
    let mut view = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .gap(px(12.))
        .child(render_header(root, cx))
        .child(render_filters(root, cx));

    if let Some(error) = root.query.error.clone() {
        view = view.child(Alert::error("query-error", error).banner());
    }
    let status = match (&root.query.status_text, root.query.loading) {
        (Some(text), _) if !text.is_empty() => Some(text.clone()),
        (_, true) => Some(SharedString::from("正在异步查询，请稍候…（可随时切换其他菜单或环境）")),
        _ => None,
    };
    if let Some(text) = status {
        if root.query.loading {
            view = view.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(gpui_kit::rgb(0xecfdf5))
                    .border_1()
                    .border_color(gpui_kit::rgb(0xa7f3d0))
                    .child(
                        div()
                            .size(px(8.))
                            .rounded(px(4.))
                            .bg(gpui_kit::rgb(0x10b981)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(gpui_kit::rgb(0x047857))
                            .child(text),
                    ),
            );
        } else {
            view = view.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(text),
            );
        }
    }

    view.child(render_body(root, cx))
}

/// 头部：面包屑 + 「返回上级」（钻取栈非空时）+ 当前条目提示。
fn render_header(root: &RootView, cx: &mut Context<RootView>) -> Div {
    let query = &root.query;
    let crumb = if query.breadcrumb.is_empty() {
        "查询工作台".to_string()
    } else {
        query.breadcrumb.join(" › ")
    };
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .child(div().text_lg().child(SharedString::from(crumb)));
    if !query.back_stack.is_empty() {
        row = row.child(
            Button::new("query-back")
                .outline()
                .compact()
                .label("返回上级")
                .on_click(cx.listener(|root, _, window, cx| root.on_query_back(window, cx))),
        );
    }
    let mut header = div().flex().flex_col().gap(px(4.)).child(row);
    if let Some(note) = query
        .active_item
        .as_deref()
        .and_then(|id| {
            find(id)
                .map(|item| item.note)
                .or_else(|| e9_core::e10::find_endpoint(id).map(|ep| ep.description))
        })
        .filter(|note| !note.is_empty())
    {
        header = header.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(note),
        );
    }
    header
}

/// 默认首屏展示的筛选字段数，超出部分自动折叠到「更多条件」抽屉，避免把查询按钮与表格挤出屏幕。
const DEFAULT_VISIBLE_FILTERS: usize = 6;

/// 渲染单个筛选字段控件（Select 选项按钮组 / Input 输入框 / 只读兜底）。
fn render_filter_field(
    param_index: usize,
    param: &crate::query_state::ParamInput,
    cx: &mut Context<RootView>,
) -> Div {
    let label = if param.required {
        format!("{} *", param.label)
    } else {
        param.label.clone()
    };
    let mut field_col = div().flex().flex_col().gap(px(4.)).child(
        div()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(SharedString::from(label)),
    );

    if param.kind == ParamKind::Select && !param.options.is_empty() {
        let mut group = div().flex().flex_row().flex_wrap().gap(px(4.));
        for (opt_idx, opt) in param.options.iter().enumerate() {
            let key = opt.key.clone();
            let opt_label = if opt.label.trim().is_empty() {
                "不限".to_string()
            } else {
                opt.label.clone()
            };
            let mut button =
                Button::new(SharedString::from(format!("qp-{param_index}-{opt_idx}")))
                    .compact()
                    .label(opt_label)
                    .on_click(cx.listener(move |root, _, _, cx| {
                        root.on_query_select_value(param_index, key.clone(), cx);
                    }));
            if param.value == opt.key {
                button = button.primary();
            } else {
                button = button.outline();
            }
            group = group.child(button);
        }
        field_col = field_col.child(group);
    } else if let Some(input) = param.input.as_ref() {
        field_col = field_col.child(div().w(px(180.)).child(Input::new(input)));
    } else {
        // 无输入框兜底（如条件元数据未提供选项的 Select）：只读展示当前值。
        let text = if param.value.is_empty() {
            "（无输入项）".to_string()
        } else {
            param.value.clone()
        };
        field_col = field_col.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(SharedString::from(text)),
        );
    }
    field_col
}

/// 筛选区：静态参数 + 条件字段（超出 6 项自动折叠到可滚动抽屉）+ 查询/重置。
fn render_filters(root: &RootView, cx: &mut Context<RootView>) -> Div {
    let query = &root.query;
    let total_params = query.params.len();
    let hidden_count = total_params.saturating_sub(DEFAULT_VISIBLE_FILTERS);
    let primary_end = total_params.min(DEFAULT_VISIBLE_FILTERS);

    let mut row = div().flex().flex_row().flex_wrap().items_end().gap(px(10.));
    for (param_index, param) in query.params[..primary_end].iter().enumerate() {
        row = row.child(render_filter_field(param_index, param, cx));
    }

    let mut actions = div().flex().flex_row().items_center().gap(px(8.)).child(
        Button::new("query-submit")
            .primary()
            .label("查询")
            .loading(query.loading || root.active_busy())
            .on_click(cx.listener(|root, _, _, cx| root.on_query_submit(cx))),
    );
    if !query.params.is_empty() {
        actions = actions.child(
            Button::new("query-reset")
                .outline()
                .label("重置")
                .on_click(cx.listener(|root, _, window, cx| root.on_query_reset(window, cx))),
        );
    }
    if hidden_count > 0 {
        let toggle_label = if query.show_all_filters {
            "收起更多条件".to_string()
        } else {
            format!("更多条件 (+{hidden_count})")
        };
        actions = actions.child(
            Button::new("query-toggle-extra-filters")
                .ghost()
                .compact()
                .label(toggle_label)
                .on_click(cx.listener(|root, _, _, cx| {
                    root.query.show_all_filters = !root.query.show_all_filters;
                    cx.notify();
                })),
        );
    }
    row = row.child(actions);

    let mut container = div().flex().flex_col().gap(px(8.)).child(row);
    if hidden_count > 0 && query.show_all_filters {
        let mut extra_grid = div().flex().flex_row().flex_wrap().items_end().gap(px(10.));
        for (offset, param) in query.params[primary_end..].iter().enumerate() {
            extra_grid = extra_grid.child(render_filter_field(primary_end + offset, param, cx));
        }
        container = container.child(
            div()
                .id("query-extra-filters-scroll")
                .max_h(px(220.))
                .overflow_y_scroll()
                .p(px(10.))
                .rounded(px(8.))
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().secondary)
                .child(extra_grid),
        );
    }
    container
}

/// 主体：左侧结果区（表格/空态/分页）+ 右侧 JSON 面板（show_json 时）。
fn render_body(root: &RootView, cx: &mut Context<RootView>) -> Div {
    let query = &root.query;
    let mut left = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .gap(px(8.));

    let code_preview = if query.columns.is_empty() {
        extract_code_preview(query.raw_json.as_ref())
    } else {
        None
    };

    if !query.columns.is_empty() {
        left = left.child(render_table(root, cx));
    } else if let Some((title, code)) = code_preview {
        left = left.child(render_code_viewer(title, code, cx));
    }

    if !query.loading
        && query.error.is_none()
        && query.rows.is_empty()
        && extract_code_preview(query.raw_json.as_ref()).is_none()
    {
        let mut empty_box = div()
            .flex()
            .items_center()
            .justify_center()
            .py(px(32.))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("未查询到数据。"),
            );
        if query.columns.is_empty() {
            empty_box = empty_box.flex_1();
        }
        left = left.child(empty_box);
    }

    if !query.columns.is_empty() {
        left = left.child(render_pagination(root, cx));
    }

    let mut body = div()
        .flex()
        .flex_row()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .gap(px(12.))
        .child(left);
    if query.show_json {
        body = body.child(render_json_panel(root, cx));
    }
    body
}

/// 从源码类接口响应中提取可读代码预览（支持 `e10.ecode.code` 的 `content` 与 `e10.form.js` 的 `scripts[].js/css`）。
fn extract_code_preview(raw: Option<&serde_json::Value>) -> Option<(String, String)> {
    let val = raw?;
    if let Some(code) = val.get("content").and_then(|v| v.as_str()) {
        if !code.trim().is_empty() {
            let name = val
                .get("name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("源码内容");
            return Some((name.to_string(), code.to_string()));
        }
    }
    if let Some(scripts) = val.get("scripts").and_then(|v| v.as_array()) {
        let mut combined = String::new();
        for (i, s) in scripts.iter().enumerate() {
            let js = s.get("js").and_then(|v| v.as_str()).unwrap_or("");
            let css = s.get("css").and_then(|v| v.as_str()).unwrap_or("");
            if !js.trim().is_empty() {
                if !combined.is_empty() {
                    combined.push_str("\n\n");
                }
                combined.push_str(&format!("// ===== Page {} JS =====\n{}", i + 1, js));
            }
            if !css.trim().is_empty() {
                if !combined.is_empty() {
                    combined.push_str("\n\n");
                }
                combined.push_str(&format!("/* ===== Page {} CSS ===== */\n{}", i + 1, css));
            }
        }
        if !combined.is_empty() {
            let title = val
                .get("layout_name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("表单布局 JS / CSS 源码");
            return Some((title.to_string(), combined));
        }
    }
    None
}

/// 全宽等宽源码查看器（带行号与一键复制源码，替代空白「未查询到数据」）。
fn render_code_viewer(title: String, code: String, cx: &mut Context<RootView>) -> Div {
    let code_for_copy = code.clone();
    let lines: Vec<String> = code
        .lines()
        .take(MAX_JSON_LINES)
        .map(ToString::to_string)
        .collect();
    let truncated = code.lines().count() > MAX_JSON_LINES;

    let mut body = div()
        .id("code-viewer-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scrollbar()
        .p(px(14.))
        .bg(gpui_kit::rgb(0xf8f9fa))
        .font_family("Consolas")
        .text_xs();

    for (idx, line) in lines.into_iter().enumerate() {
        body = body.child(
            div()
                .flex()
                .flex_row()
                .gap(px(12.))
                .child(
                    div()
                        .w(px(36.))
                        .flex_none()
                        .text_color(gpui_kit::rgb(0x9ca3af))
                        .child(SharedString::from(format!("{:>4}", idx + 1))),
                )
                .child(div().flex_1().child(SharedString::from(line))),
        );
    }
    if truncated {
        body = body.child(
            div()
                .pt(px(8.))
                .text_color(cx.theme().muted_foreground)
                .child("（源码较长，预览已截断至前 2000 行；点击右上角「复制完整源码」获取全部内容）"),
        );
    }

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .rounded(px(10.))
        .border_1()
        .border_color(cx.theme().border)
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.))
                .py(px(10.))
                .bg(gpui_kit::rgb(0xffffff))
                .border_b_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(div().text_sm().child(SharedString::from(title)))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(SharedString::from(format!("{} 字符", code.len()))),
                        ),
                )
                .child(
                    Button::new("copy-code-preview")
                        .outline()
                        .compact()
                        .label("复制完整源码")
                        .on_click(cx.listener(move |root, _, _, cx| {
                            root.on_copy_code_preview(code_for_copy.clone(), cx);
                        })),
                ),
        )
        .child(body)
}

/// 动态表格：固定表头（`query-table-scroll` 横向滚动）+ 数据行区（`query-table-body` 纵向滚动）。
fn render_table(root: &RootView, cx: &mut Context<RootView>) -> Div {
    let query = &root.query;
    let width = cell_width(query.columns.len());

    let mut header = div()
        .flex()
        .flex_row()
        .flex_none()
        .bg(cx.theme().muted)
        .text_color(cx.theme().muted_foreground);
    for column in &query.columns {
        header = header.child(
            div()
                .w(px(width))
                .flex_none()
                .px(px(8.))
                .py(px(6.))
                .text_sm()
                .child(SharedString::from(column.title.clone())),
        );
    }

    let mut row_list = div().flex().flex_col();
    for (row_idx, row) in query.rows.iter().enumerate() {
        let mut row_div = div()
            .id(SharedString::from(format!("query-row-{row_idx}")))
            .flex()
            .flex_row()
            .flex_none()
            .cursor_pointer()
            .hover(|s| s.bg(cx.theme().muted))
            .on_click(cx.listener(move |root, _, _, cx| {
                root.on_query_select_row(row_idx, cx);
            }));
        if query.selected_row == Some(row_idx) {
            row_div = row_div.bg(cx.theme().muted);
        }
        for column_idx in 0..query.columns.len() {
            let text = row
                .cells
                .get(column_idx)
                .map(|cell| cell_text(cell.as_str()))
                .unwrap_or_default();
            row_div = row_div.child(
                div()
                    .w(px(width))
                    .flex_none()
                    .px(px(8.))
                    .py(px(6.))
                    .text_sm()
                    .child(SharedString::from(text)),
            );
        }
        row_list = row_list.child(row_div);
    }

    let body = div()
        .id("query-table-body")
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scrollbar()
        .child(row_list);

    let scroll = div()
        .id("query-table-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .overflow_x_scrollbar()
        .child(header)
        .child(body);

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .child(scroll)
}

/// 分页条：总数/页码 + 上一页/下一页 + 每页条数切换 + 原始 JSON。
fn render_pagination(root: &RootView, cx: &mut Context<RootView>) -> Div {
    let query = &root.query;
    let total = query.total.unwrap_or(query.rows.len() as u64);
    let total_pages = query.total_pages();
    let page = query.page;
    let can_page = query.data_key.is_some();
    let page_size = query.page_size;

    let mut bar = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .flex_none()
        .gap(px(8.))
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(SharedString::from(format!(
                    "共 {total} 条 · 第 {page} / {total_pages} 页"
                ))),
        )
        .child(
            Button::new("query-prev")
                .outline()
                .compact()
                .disabled(page <= 1 || !can_page)
                .label("上一页")
                .on_click(cx.listener(move |root, _, _, cx| {
                    root.on_query_page(page.saturating_sub(1).max(1), cx);
                })),
        )
        .child(
            Button::new("query-next")
                .outline()
                .compact()
                .disabled(!query.has_next_page() || !can_page)
                .label("下一页")
                .on_click(cx.listener(move |root, _, _, cx| {
                    root.on_query_page(page.saturating_add(1), cx);
                })),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child("每页"),
        );

    for size in PAGE_SIZES {
        let mut button = Button::new(SharedString::from(format!("query-ps-{size}")))
            .compact()
            .label(SharedString::from(size.to_string()))
            .on_click(cx.listener(move |root, _, _, cx| {
                root.on_query_page_size(size, cx);
            }));
        if page_size == size {
            button = button.primary();
        } else {
            button = button.outline();
        }
        bar = bar.child(button);
    }

    bar.child(
        Button::new("query-raw-json")
            .outline()
            .compact()
            .label("原始 JSON")
            .on_click(cx.listener(|root, _, _, cx| root.on_query_toggle_raw_json(cx))),
    )
}

/// 右侧 JSON 面板：选中行详情/原始 JSON、钻取按钮、逐行 pretty JSON。
fn render_json_panel(root: &RootView, cx: &mut Context<RootView>) -> Div {
    let query = &root.query;
    let title = if query.json_is_row {
        "选中行详情"
    } else {
        "原始 JSON"
    };

    let mut panel = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .w(px(380.))
        .h_full()
        .flex_none()
        .pl(px(12.))
        .py(px(4.))
        .border_l_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(div().text_sm().child(title))
                .child(
                    Button::new("query-json-close")
                        .ghost()
                        .compact()
                        .label("关闭")
                        .on_click(cx.listener(|root, _, _, cx| root.on_query_close_json(cx))),
                ),
        );

    if query.json_is_row && query.selected_row.is_some() {
        let drills: &[Drill] = query
            .active_item
            .as_deref()
            .and_then(|id| {
                find(id)
                    .map(|item| item.drills)
                    .or_else(|| e9_core::e10::find_endpoint(id).map(|ep| ep.drills))
            })
            .unwrap_or(&[]);
        let mut drill_row = div().flex().flex_row().flex_wrap().gap(px(4.));
        if drills.is_empty() {
            drill_row = drill_row.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("该条目无可钻取项"),
            );
        } else {
            for drill in drills {
                let target = drill.target.to_string();
                drill_row = drill_row.child(
                    Button::new(SharedString::from(format!("drill-{}", drill.target)))
                        .outline()
                        .compact()
                        .label(drill.label)
                        .on_click(cx.listener(move |root, _, window, cx| {
                            root.on_query_drill(target.clone(), window, cx);
                        })),
                );
            }
        }
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("钻取"),
                )
                .child(drill_row),
        );
    }

    let value = if query.json_is_row {
        query.selected_row_value()
    } else {
        query.raw_json.as_ref()
    };
    let content = match value {
        Some(value) => {
            let pretty = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
            render_json_lines(&pretty, cx)
        }
        None => div()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child("无 JSON 数据"),
    };

    panel.child(
        div()
            .id("query-json-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .child(content),
    )
}

/// 逐行渲染格式化后的 JSON（最多 [`MAX_JSON_LINES`] 行，超出追加截断提示）。
fn render_json_lines(pretty: &str, cx: &mut Context<RootView>) -> Div {
    let total = pretty.lines().count();
    let mut lines = div().flex().flex_col().gap(px(2.)).font_family("Consolas");
    for line in pretty.lines().take(MAX_JSON_LINES) {
        lines = lines.child(div().text_xs().child(SharedString::from(line.to_string())));
    }
    if total > MAX_JSON_LINES {
        lines = lines.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(SharedString::from(format!(
                    "… 已截断显示（共 {total} 行），完整内容可继续通过查询缩小范围"
                ))),
        );
    }
    lines
}

/// 单元格文本：按字符截断到 80 个字符，超出追加「…」。
fn cell_text(text: &str) -> String {
    const MAX_CHARS: usize = 80;
    match text.char_indices().nth(MAX_CHARS) {
        Some((byte_idx, _)) => format!("{}…", &text[..byte_idx]),
        None => text.to_string(),
    }
}

/// 列宽：列数 ≤ 4 → 240px；≤ 8 → 180px；否则 140px。
fn cell_width(columns: usize) -> f32 {
    if columns <= 4 {
        240.
    } else if columns <= 8 {
        180.
    } else {
        140.
    }
}
