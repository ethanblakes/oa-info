//! 离线快照导出配置弹窗（支持勾选采集范围、指定流程 ID 与实时进度展示）。

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, rgb, rgba, Context, Div, SharedString};

use crate::app_state::RootView;

const SURFACE_WHITE: u32 = 0xffffff;
const BORDER_SUBTLE: u32 = 0xe5e7eb;
const BORDER_STRONG: u32 = 0xd1d5db;
const TEXT_PRIMARY: u32 = 0x18181b;
const TEXT_MUTED: u32 = 0x71717a;
const SUB_SURFACE: u32 = 0xf4f4f5;
const EMERALD: u32 = 0x10b981;
const EMERALD_DARK: u32 = 0x047857;
const EMERALD_SOFT: u32 = 0xecfdf5;
const EMERALD_BORDER: u32 = 0xa7f3d0;

/// 渲染离线快照导出遮罩弹窗（None 时不渲染）。
pub fn render(root: &mut RootView, cx: &mut Context<RootView>) -> Option<Div> {
    let state = root.snapshot_export.as_ref()?;
    let env_name = state.env_name.clone();
    let include_base = state.include_base_catalog;
    let include_ecode = state.include_ecode;
    let all_workflows = state.all_workflows;
    let include_form_js = state.include_form_js;
    let workflow_ids_input = state.workflow_ids.clone();
    let exporting = state.exporting;
    let progress = state.progress_text.clone();
    let done_notice = state.done_notice.clone();
    let error = state.error.clone();

    let toggle_row = |id: &'static str,
                      label: &'static str,
                      hint: &'static str,
                      checked: bool,
                      disabled: bool,
                      on_toggle: Box<dyn Fn(&mut RootView, &mut Context<RootView>)>| {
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
            "自动深度采集前 30 条流程",
            "批量抓流程表结构、节点列表、节点前/后附加操作（耗时较长，内置节流保护）",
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
                        .child("定向深度采集指定流程 ID（英文逗号分隔，填写后优先按指定 ID 采集）"),
                )
                .child(Input::new(&workflow_ids_input)),
        )
        .children(progress.map(|p| {
            div()
                .px(px(12.))
                .py(px(8.))
                .rounded(px(8.))
                .bg(rgb(SUB_SURFACE))
                .text_xs()
                .font_family("Consolas")
                .text_color(rgb(TEXT_PRIMARY))
                .child(p)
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
