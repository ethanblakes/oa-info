//! 全局会话保活设置弹窗：开关、常用间隔快捷按钮与自定义分钟数输入。

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, Context, Div, SharedString};

use crate::app_state::RootView;
use crate::ui::{dialog_body, dialog_title, field, overlay};

const PRESET_MINUTES: &[(u64, &str)] = &[
    (1, "1 分钟"),
    (2, "2 分钟"),
    (3, "3 分钟"),
    (5, "5 分钟"),
    (10, "10 分钟"),
];

/// 渲染全局保活设置遮罩（keepalive_editor 为 Some 时）。
pub fn render(root: &mut RootView, cx: &mut Context<RootView>) -> Option<Div> {
    let editor = root.keepalive_editor.as_ref()?;
    let enabled = editor.enabled;
    let error = editor.error.clone();
    let minutes_input = editor.minutes.clone();

    let toggle_row = div()
        .flex()
        .flex_row()
        .gap(px(8.))
        .child({
            let mut b = Button::new("keepalive-enable-on").compact().label("已开启");
            b = if enabled { b.primary() } else { b.outline() };
            b.on_click(cx.listener(|root, _, _, cx| root.on_keepalive_toggle(true, cx)))
        })
        .child({
            let mut b = Button::new("keepalive-enable-off").compact().label("已关闭");
            b = if !enabled { b.primary() } else { b.outline() };
            b.on_click(cx.listener(|root, _, _, cx| root.on_keepalive_toggle(false, cx)))
        });

    let mut presets = div().flex().flex_row().flex_wrap().gap(px(6.));
    for &(mins, label) in PRESET_MINUTES {
        presets = presets.child(
            Button::new(SharedString::from(format!("keepalive-preset-{mins}")))
                .outline()
                .compact()
                .label(label)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.on_keepalive_preset(mins, window, cx);
                })),
        );
    }

    let mut panel = div()
        .child(dialog_title("全局会话保活设置"))
        .child(dialog_body(
            "开启后将按固定间隔向所有已登录环境发起轻量只读校验以续期 Cookie；若检测到登录已退出，将发送 Windows 系统通知提醒。",
            cx,
        ))
        .child(field("自动保活", toggle_row, cx))
        .child(field("快捷间隔", presets, cx))
        .child(field("保活间隔（分钟，范围 0.5 ~ 60）", Input::new(&minutes_input), cx))
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child("默认 2 分钟；偶发网络抖动不会清理登录态，仅服务端明确返回失效时触发退出提醒。"),
        );

    if let Some(error) = error {
        panel = panel.child(Alert::error("keepalive-editor-error", error).banner());
    }

    panel = panel.child(
        div()
            .flex()
            .flex_row()
            .justify_end()
            .gap(px(8.))
            .child(
                Button::new("keepalive-editor-cancel")
                    .outline()
                    .label("取消")
                    .on_click(cx.listener(|root, _, _, cx| root.on_keepalive_cancel(cx))),
            )
            .child(
                Button::new("keepalive-editor-save")
                    .primary()
                    .label("保存")
                    .on_click(cx.listener(|root, _, _, cx| root.on_keepalive_save(cx))),
            ),
    );

    Some(overlay(panel, cx))
}
