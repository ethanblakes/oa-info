//! 验证码 AI 自动识别配置弹窗（OpenAI 兼容接口 + 识图模型；仅自动填充，不自动提交登录）。

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, rgb, rgba, Context, Div};

use crate::app_state::RootView;

const SURFACE_WHITE: u32 = 0xffffff;
const BORDER_SUBTLE: u32 = 0xe5e7eb;
const BORDER_STRONG: u32 = 0xd1d5db;
const TEXT_PRIMARY: u32 = 0x18181b;
const TEXT_MUTED: u32 = 0x71717a;
const SUB_SURFACE: u32 = 0xf4f4f5;
const EMERALD: u32 = 0x10b981;
const EMERALD_SOFT: u32 = 0xecfdf5;
const EMERALD_BORDER: u32 = 0xa7f3d0;

/// 渲染验证码 AI 识图配置遮罩弹窗（None 时不渲染）。
pub fn render(root: &mut RootView, cx: &mut Context<RootView>) -> Option<Div> {
    let editor = root.captcha_ai_editor.as_ref()?;
    let enabled = editor.enabled;
    let base_url = editor.base_url.clone();
    let api_key = editor.api_key.clone();
    let model = editor.model.clone();
    let error = editor.error.clone();

    let toggle = div()
        .id("captcha-ai-toggle")
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.))
        .px(px(12.))
        .py(px(10.))
        .rounded(px(8.))
        .border_1()
        .border_color(if enabled {
            rgb(EMERALD_BORDER)
        } else {
            rgb(BORDER_SUBTLE)
        })
        .bg(if enabled {
            rgb(EMERALD_SOFT)
        } else {
            rgb(SURFACE_WHITE)
        })
        .cursor_pointer()
        .hover(|s| s.border_color(rgb(BORDER_STRONG)))
        .on_click(cx.listener(|root, _, _, cx| {
            if let Some(ed) = root.captcha_ai_editor.as_mut() {
                ed.enabled = !ed.enabled;
                ed.error = None;
            }
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .gap(px(2.))
                .child(div().text_sm().child("启用验证码 AI 自动识别填充"))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child("安全模式：仅自动识别并填入验证码框，绝不自动点击登录（防止误识别锁号）"),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .px(px(8.))
                .py(px(2.))
                .rounded(px(10.))
                .bg(if enabled {
                    rgb(EMERALD)
                } else {
                    rgb(SUB_SURFACE)
                })
                .text_xs()
                .text_color(if enabled {
                    rgb(SURFACE_WHITE)
                } else {
                    rgb(TEXT_MUTED)
                })
                .child(if enabled { "已开启" } else { "已关闭" }),
        );

    let card = div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .w(px(500.))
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
                .child(div().text_lg().child("验证码 AI 识图设置"))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child("支持任意 OpenAI 兼容多模态接口（百炼 DashScope / OpenAI / DeepSeek / 本地 Ollama 等），API Key 加密保存在系统钥匙串。"),
                ),
        )
        .child(toggle)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child("OpenAI 兼容接口地址（Base URL）"),
                )
                .child(Input::new(&base_url)),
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
                        .child("API Key（存于系统钥匙串，不写入 config.json）"),
                )
                .child(Input::new(&api_key)),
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
                        .child("识图模型名称（Model）"),
                )
                .child(Input::new(&model)),
        )
        .children(error.map(|e| Alert::error("captcha-ai-err", e)))
        .child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(8.))
                .pt(px(4.))
                .child(
                    Button::new("captcha-ai-cancel")
                        .ghost()
                        .label("取消")
                        .on_click(cx.listener(|root, _, _, cx| root.on_captcha_ai_cancel(cx))),
                )
                .child(
                    Button::new("captcha-ai-save")
                        .primary()
                        .label("保存配置")
                        .on_click(cx.listener(|root, _, _, cx| root.on_captcha_ai_save(cx))),
                ),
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
