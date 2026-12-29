//! 应用内自动检测更新与一键下载更新弹窗（固定指向官方 GitHub Releases）。

use e9_core::updater::{CURRENT_VERSION, DEFAULT_UPDATE_URL};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, rgb, rgba, Context, Div, SharedString};

use crate::app_state::RootView;

const SURFACE_WHITE: u32 = 0xffffff;
const BORDER_SUBTLE: u32 = 0xe5e7eb;
const TEXT_PRIMARY: u32 = 0x18181b;
const TEXT_MUTED: u32 = 0x71717a;
const SUB_SURFACE: u32 = 0xf4f4f5;
const EMERALD_DARK: u32 = 0x047857;
const EMERALD_SOFT: u32 = 0xecfdf5;
const EMERALD_BORDER: u32 = 0xa7f3d0;

/// 渲染检查更新/下载更新遮罩弹窗（None 时不渲染）。
pub fn render(root: &mut RootView, cx: &mut Context<RootView>) -> Option<Div> {
    let state = root.update_dialog.as_ref()?;
    let checking = state.checking;
    let downloading = state.downloading;
    let info = root.available_update.clone();
    let status = state.status.clone();
    let error = state.error.clone();

    let busy = checking || downloading;

    let mut card = div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .w(px(460.))
        .p(px(22.))
        .rounded(px(12.))
        .bg(rgb(SURFACE_WHITE))
        .border_1()
        .border_color(rgb(BORDER_SUBTLE))
        .text_color(rgb(TEXT_PRIMARY))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(div().text_lg().child("检查更新"))
                .child(
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(10.))
                        .bg(rgb(SUB_SURFACE))
                        .text_xs()
                        .font_family("Consolas")
                        .text_color(rgb(TEXT_MUTED))
                        .child(SharedString::from(format!("当前 v{CURRENT_VERSION}"))),
                ),
        )
        .child(
            div()
                .text_xs()
                .font_family("Consolas")
                .text_color(rgb(TEXT_MUTED))
                .truncate()
                .child(SharedString::from(format!("更新源：{DEFAULT_UPDATE_URL}"))),
        );

    if let Some(upd) = info.as_ref().filter(|u| u.has_update) {
        let notes = if upd.notes.trim().is_empty() {
            "包含功能优化与问题修复。".to_string()
        } else {
            upd.notes.clone()
        };
        card = card.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(12.))
                .rounded(px(8.))
                .bg(rgb(EMERALD_SOFT))
                .border_1()
                .border_color(rgb(EMERALD_BORDER))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(EMERALD_DARK))
                                .child(SharedString::from(format!(
                                    "发现新版本 v{}",
                                    upd.latest_version
                                ))),
                        )
                        .children((!upd.pub_date.is_empty()).then(|| {
                            div()
                                .text_xs()
                                .font_family("Consolas")
                                .text_color(rgb(TEXT_MUTED))
                                .child(SharedString::from(upd.pub_date.clone()))
                        })),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(SharedString::from(notes)),
                ),
        );
    }

    card = card
        .children(status.map(|s| {
            div()
                .px(px(12.))
                .py(px(8.))
                .rounded(px(8.))
                .bg(rgb(SUB_SURFACE))
                .text_xs()
                .text_color(rgb(TEXT_PRIMARY))
                .child(s)
        }))
        .children(error.map(|e| Alert::error("update-err", e)))
        .child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(8.))
                .pt(px(4.))
                .child(
                    Button::new("update-close")
                        .ghost()
                        .label("关闭")
                        .disabled(downloading)
                        .on_click(cx.listener(|root, _, _, cx| root.on_update_dialog_close(cx))),
                )
                .child(
                    Button::new("update-check-now")
                        .outline()
                        .label("重新检查")
                        .loading(checking)
                        .disabled(busy)
                        .on_click(cx.listener(|root, _, _, cx| root.on_check_update_manual(cx))),
                )
                .children(info.as_ref().is_some_and(|u| u.has_update).then(|| {
                    Button::new("update-download-apply")
                        .primary()
                        .label("立即下载并更新")
                        .loading(downloading)
                        .disabled(busy)
                        .on_click(cx.listener(|root, _, _, cx| root.on_download_and_apply_update(cx)))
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
