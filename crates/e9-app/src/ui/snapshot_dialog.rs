//! 离线快照导出配置弹窗（支持勾选采集范围、指定流程 ID 与实时进度展示）。

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, rgb, rgba, Context, Div, SharedString};

use crate::app_state::RootView;

use crate::ui::theme::{
    BORDER_STRONG, BORDER_SUBTLE, SAGE_BORDER as EMERALD_BORDER, SAGE_DARK as EMERALD_DARK,
    SAGE_DOT as EMERALD, SAGE_SOFT as EMERALD_SOFT, SUB_SURFACE, SURFACE_WHITE, TEXT_MUTED,
    TEXT_PRIMARY,
};

/// 渲染离线快照导出遮罩弹窗（None 时不渲染）。
pub fn render(root: &mut RootView, cx: &mut Context<RootView>) -> Option<Div> {
    let state = root.snapshot_export.as_ref()?;
    let env_name = state.env_name.clone();
    let include_base = state.include_base_catalog;
    let include_ecode = state.include_ecode;
    let all_workflows = state.all_workflows;
    let include_form_js = state.include_form_js;
    let throttle_ms = state.throttle_ms;
    let workflow_ids_input = state.workflow_ids.clone();
    let exporting = state.exporting;
    let progress = state.progress_text.clone();
    let progress_done = state.progress_done;
    let progress_total = state.progress_total;
    let started_at = state.started_at;
    let done_notice = state.done_notice.clone();
    let error = state.error.clone();

    type ToggleHandler = Box<dyn Fn(&mut RootView, &mut Context<RootView>)>;
    let toggle_row = |id: &'static str,
                      label: &'static str,
                      hint: &'static str,
                      checked: bool,
                      disabled: bool,
                      on_toggle: ToggleHandler| {
        let mut row = div()
            .id(id)
            .flex()
            .flex_row()
            .items_start()
            .justify_between()
            .gap(px(10.))
            .px(px(12.))
            .py(px(9.))
            .rounded(px(8.))
            .border_1()
            .border_color(if checked {
                rgb(EMERALD_BORDER)
            } else {
                rgb(BORDER_SUBTLE)
            })
            .bg(if checked {
                rgb(EMERALD_SOFT)
            } else {
                rgb(SURFACE_WHITE)
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(div().text_sm().text_color(rgb(TEXT_PRIMARY)).child(label))
                    .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(hint)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(px(10.))
                    .bg(if checked {
                        rgb(EMERALD)
                    } else {
                        rgb(SUB_SURFACE)
                    })
                    .text_xs()
                    .text_color(if checked {
                        rgb(SURFACE_WHITE)
                    } else {
                        rgb(TEXT_MUTED)
                    })
                    .child(if checked { "已选" } else { "未选" }),
            );
        if !disabled {
            row = row
                .cursor_pointer()
                .hover(|s| s.border_color(rgb(BORDER_STRONG)))
                .on_click(cx.listener(move |root, _, _, cx| on_toggle(root, cx)));
        }
        row
    };

    let card = div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .w(px(520.))
        .p(px(22.))
        .rounded(px(12.))
        .bg(rgb(SURFACE_WHITE))
        .border_1()
        .border_color(rgb(BORDER_SUBTLE))
        .text_color(rgb(TEXT_PRIMARY))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(div().text_lg().child(SharedString::from(format!(
                    "导出离线快照 · {env_name}"
                ))))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(
                            "生成的 .zip 既可直接解压交给 Cursor / Claude 等 AI 检索，\
                             也可导入外网版 OA 信息采集挂载为只读 MCP 环境（全程自动脱敏、不含凭证）。",
                        ),
                ),
        )
        .child(toggle_row(
            "snap-opt-base",
            "基础目录与系统信息",
            "采集流程清单、建模目录、角色/应用、ESB 接口与系统版本（推荐）",
            include_base,
            exporting,
            Box::new(|root, cx| {
                if let Some(s) = root.snapshot_export.as_mut() {
                    s.include_base_catalog = !s.include_base_catalog;
                }
                cx.notify();
            }),
        ))
        .child(toggle_row(
            "snap-opt-ecode",
            "e-code 全量源码",
            "递归下载全部 e-code 项目文件，解压后按原目录树还原为可读源码",
            include_ecode,
            exporting,
            Box::new(|root, cx| {
                if let Some(s) = root.snapshot_export.as_mut() {
                    s.include_ecode = !s.include_ecode;
                }
                cx.notify();
            }),
        ))
        .child(toggle_row(
            "snap-opt-all-wf",
            "自动深度采集全部流程（全量，不设上限）",
            "批量抓全部流程的表结构、节点列表、节点前/后附加操作；支持随时取消并保留已采集部分",
            all_workflows,
            exporting,
            Box::new(|root, cx| {
                if let Some(s) = root.snapshot_export.as_mut() {
                    s.all_workflows = !s.all_workflows;
                }
                cx.notify();
            }),
        ))
        .child(toggle_row(
            "snap-opt-form-js",
            "深度采集包含表单前端 JS",
            "自动解码流程节点/布局模板中的前端 JS 并导出为独立 .js 文件",
            include_form_js,
            exporting,
            Box::new(|root, cx| {
                if let Some(s) = root.snapshot_export.as_mut() {
                    s.include_form_js = !s.include_form_js;
                }
                cx.notify();
            }),
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child("请求节流间隔（单线程串行执行，可按客户服务器承受能力选择）："),
                )
                .child({
                    const PACES: &[(u64, &str)] = &[
                        (120, "120ms 快速"),
                        (300, "300ms 稳妥"),
                        (600, "600ms 保守"),
                        (1000, "1000ms 极慢"),
                    ];
                    let mut row = div().flex().flex_row().flex_wrap().gap(px(6.));
                    for &(ms, label) in PACES {
                        let active = throttle_ms == ms;
                        let mut btn = Button::new(SharedString::from(format!("snap-pace-{ms}")))
                            .compact()
                            .label(label);
                        btn = if active { btn.primary() } else { btn.outline() };
                        if !exporting {
                            btn = btn.on_click(cx.listener(move |root, _, _, cx| {
                                if let Some(s) = root.snapshot_export.as_mut() {
                                    s.throttle_ms = ms;
                                }
                                cx.notify();
                            }));
                        }
                        row = row.child(btn);
                    }
                    row
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child("定向深度采集指定流程 ID（英文逗号分隔，填写后优先按指定 ID 采集）"),
                )
                .child(Input::new(&workflow_ids_input)),
        )
        .children(progress.map(|stage| {
            let pct: f32 = if progress_total > 0 {
                ((progress_done.min(progress_total) as f32) / (progress_total as f32)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let pct_int = (pct * 100.0).round() as u32;
            let bar_width_px = (452.0 * pct).max(if progress_total > 0 { 6.0 } else { 0.0 });
            let elapsed_secs = started_at.map(|t| t.elapsed().as_secs()).unwrap_or(0);
            let time_meta = if progress_done > 0 && progress_total > progress_done && elapsed_secs > 0 {
                let eta_secs = (elapsed_secs as f64 * (progress_total - progress_done) as f64
                    / progress_done as f64)
                    .round() as u64;
                format!(
                    "已用 {} · 预计剩余 ~{}",
                    fmt_duration(elapsed_secs),
                    fmt_duration(eta_secs)
                )
            } else {
                format!("已用 {}", fmt_duration(elapsed_secs))
            };
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(8.))
                .bg(rgb(SUB_SURFACE))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(stage),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .font_family("Consolas")
                                .text_color(rgb(EMERALD_DARK))
                                .child(SharedString::from(if progress_total > 0 {
                                    format!("{progress_done}/{progress_total} ({pct_int}%)")
                                } else {
                                    "准备中…".to_string()
                                })),
                        ),
                )
                .child(
                    div()
                        .w(px(452.))
                        .h(px(6.))
                        .rounded(px(3.))
                        .bg(rgb(BORDER_SUBTLE))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(px(bar_width_px))
                                .rounded(px(3.))
                                .bg(rgb(EMERALD)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .font_family("Consolas")
                        .text_color(rgb(TEXT_MUTED))
                        .child(SharedString::from(format!("节流间隔：{throttle_ms}ms/次")))
                        .child(SharedString::from(time_meta)),
                )
        }))
        .children(done_notice.map(|n| {
            div()
                .px(px(12.))
                .py(px(9.))
                .rounded(px(8.))
                .bg(rgb(EMERALD_SOFT))
                .border_1()
                .border_color(rgb(EMERALD_BORDER))
                .text_xs()
                .text_color(rgb(EMERALD_DARK))
                .child(n)
        }))
        .children(error.map(|e| Alert::error("snap-export-err", e)))
        .child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(8.))
                .pt(px(4.))
                .children(exporting.then(|| {
                    Button::new("snap-export-cancel")
                        .danger()
                        .label("取消采集")
                        .on_click(cx.listener(|root, _, _, cx| root.on_snapshot_export_cancel(cx)))
                }))
                .children((!exporting).then(|| {
                    Button::new("snap-export-close")
                        .ghost()
                        .label("关闭")
                        .on_click(cx.listener(|root, _, _, cx| root.on_snapshot_export_close(cx)))
                }))
                .children((!exporting).then(|| {
                    Button::new("snap-export-resume")
                        .outline()
                        .label("从已有快照续传")
                        .on_click(cx.listener(|root, _, _, cx| root.on_snapshot_export_resume(cx)))
                }))
                .children((!exporting).then(|| {
                    Button::new("snap-export-start")
                        .primary()
                        .label("选择保存位置并导出 (.zip)")
                        .on_click(cx.listener(|root, _, _, cx| root.on_snapshot_export_start(cx)))
                })),
        );

    Some(
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000066))
            .child(card),
    )
}

fn fmt_duration(secs: u64) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    if mins >= 60 {
        let hrs = mins / 60;
        let m = mins % 60;
        format!("{hrs:02}:{m:02}:{rem:02}")
    } else {
        format!("{mins:02}:{rem:02}")
    }
}
