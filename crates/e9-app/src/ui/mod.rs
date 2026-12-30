//! UI 视图：全部为对 [`crate::app_state::RootView`] 的纯渲染函数（无独立 Entity），
//! 事件经 `cx.listener` 回到 RootView 的处理器。全部文案简体中文。
//!
//! 组件选型（偏差记录，见 change 摘要）：
//! - 环境选择用按钮组替代 component::select（Select 需实现 SearchableListDelegate，
//!   环境数量少，按钮组更轻且交互直接）。
//! - 对话框用自绘遮罩层（absolute + occlude）替代 component::dialog（避免其
//!   window 级 modal 机制，遮罩层实现简单且行为可控）。
//! - 侧边栏用普通布局列替代 component::sidebar（v1 仅一个禁用占位项）。

pub mod app_shell;
pub mod business_data_dialog;
pub mod captcha_ai_dialog;
pub mod customer_view;
pub mod dialogs;
pub mod env_view;
pub mod keepalive_dialog;
pub mod login_view;
pub mod main_view;
pub mod query_view;
pub mod settings_view;
pub mod snapshot_dialog;
pub mod svn_auth_dialog;
pub mod theme;
pub mod update_dialog;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, Context, Div, SharedString};

use crate::app_state::RootView;

/// 表单字段：标签 + 内容。
pub fn field(label: &'static str, content: impl IntoElement, cx: &mut Context<RootView>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(content)
}

/// 信息行：标签 + 值（账号卡片/环境列表用；长值自动省略号截断，不撑破容器）。
pub fn info_row(
    label: &'static str,
    value: impl Into<SharedString>,
    cx: &mut Context<RootView>,
) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .min_w(px(0.))
        .gap(px(8.))
        .child(
            div()
                .w(px(96.))
                .flex_shrink_0()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_sm()
                .truncate()
                .child(value.into()),
        )
}

/// 模态遮罩层：半透明全屏 + 居中面板，occlude 阻断底层交互。
pub fn overlay(panel: Div, cx: &mut Context<RootView>) -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .occlude()
        .bg(gpui_kit::hsla(0., 0., 0., 0.45))
        .flex()
        .items_center()
        .justify_center()
        .child(
            panel
                .bg(cx.theme().background)
                .border_1()
                .border_color(cx.theme().border)
                .rounded(px(10.))
                .p(px(24.))
                .w(px(480.))
                .flex()
                .flex_col()
                .gap(px(14.)),
        )
}

/// 对话框标题。
pub fn dialog_title(text: impl Into<SharedString>) -> Div {
    div().text_lg().child(text.into())
}

/// 对话框正文段落。
pub fn dialog_body(text: impl Into<SharedString>, cx: &mut Context<RootView>) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}
