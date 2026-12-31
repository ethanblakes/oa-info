//! SVN 仓库账号密码验证弹窗（当 AI 远程读取客户 SVN 代码且本机未缓存凭证时自动弹出）。
//!
//! - 支持一键勾选「保存账号密码到系统钥匙串（下次免输入）」，默认开启；
//! - 密码采用系统钥匙串加密保存（`SecretKind::SvnAuth`），绝不写入 `config.json`。

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, rgb, rgba, Context, Div, SharedString};

use crate::app_state::RootView;
use crate::mcp::RepoAuthKind;
use crate::ui::theme::{
    BORDER_STRONG, BORDER_SUBTLE, SAGE_BORDER, SAGE_DOT, SAGE_SOFT, SUB_SURFACE, SURFACE_WHITE,
    TEXT_MUTED, TEXT_PRIMARY,
};

/// 渲染 SVN 账号密码验证遮罩弹窗（None 时不渲染）。
pub fn render(root: &mut RootView, cx: &mut Context<RootView>) -> Option<Div> {
    let prompt = root.svn_auth_prompt.as_ref()?;
    let is_git = prompt.kind == RepoAuthKind::Git;
    let customer_name = prompt.customer_name.clone();
    let svn_url = prompt.svn_url.clone();
    let username = prompt.username.clone();
    let password = prompt.password.clone();
    let save = prompt.save;
    let error = prompt.error.clone();
    let title_text = if is_git {
        "Git 仓库账号 / Token 验证"
    } else {
        "SVN 仓库账号密码验证"
    };
    let subtitle_text = if is_git {
        "智能体正在远程只读检索客户 Git 源码（HTTP/HTTPS 未检测到本机缓存凭证），请输入 Git 账号与密码或 Personal Access Token："
    } else {
        "智能体正在远程只读检索客户 SVN 源码（未检测到小乌龟本地缓存凭证），请输入 SVN 账号密码："
    };
    let user_label = if is_git { "Git 账号" } else { "SVN 账号" };
    let pass_label = if is_git {
        "Git 密码 / Personal Access Token"
    } else {
        "SVN 密码"
    };
    let save_hint = if is_git {
        "仅在验证成功后加密存入系统钥匙串，下次 AI 查询该客户 Git 无需重复输入"
    } else {
        "仅在验证成功后加密存入系统钥匙串，下次 AI 查询该客户 SVN 无需重复输入"
    };

    let save_row = div()
        .id("svn-auth-save-toggle")
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.))
        .px(px(12.))
        .py(px(9.))
        .rounded(px(8.))
        .border_1()
        .border_color(if save {
            rgb(SAGE_BORDER)
        } else {
            rgb(BORDER_SUBTLE)
        })
        .bg(if save {
            rgb(SAGE_SOFT)
        } else {
            rgb(SUB_SURFACE)
        })
        .cursor_pointer()
        .hover(|s| s.border_color(rgb(BORDER_STRONG)))
        .on_click(cx.listener(|root, _, _, cx| {
            if let Some(p) = root.svn_auth_prompt.as_mut() {
                p.save = !p.save;
            }
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_xs().text_color(rgb(TEXT_PRIMARY)).child("保存账号密码到系统钥匙串"))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(save_hint),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .px(px(8.))
                .py(px(2.))
                .rounded(px(8.))
                .bg(if save { rgb(SAGE_DOT) } else { rgb(0xd4d2cc) })
                .text_xs()
                .text_color(rgb(SURFACE_WHITE))
                .child(if save { "保存" } else { "仅本次" }),
        );

    let card = div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .w(px(480.))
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
                .gap(px(4.))
                .child(div().text_lg().child(title_text))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(subtitle_text),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .p(px(10.))
                .rounded(px(8.))
                .bg(rgb(SUB_SURFACE))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(SharedString::from(format!("客户：{customer_name}"))),
                )
                .child(
                    div()
                        .text_xs()
                        .font_family("Consolas")
                        .text_color(rgb(TEXT_MUTED))
                        .truncate()
                        .child(SharedString::from(svn_url)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(user_label))
                .child(Input::new(&username)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(pass_label))
                .child(Input::new(&password)),
        )
        .child(save_row)
        .children(error.map(|e| Alert::error("svn-auth-err", e)))
        .child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(8.))
                .pt(px(4.))
                .child(
                    Button::new("svn-auth-cancel")
                        .outline()
                        .label("取消")
                        .on_click(cx.listener(|root, _, _, cx| root.on_svn_auth_cancel(cx))),
                )
                .child(
                    Button::new("svn-auth-submit")
                        .primary()
                        .label("验证并继续")
                        .on_click(cx.listener(|root, _, _, cx| root.on_svn_auth_submit(cx))),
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
