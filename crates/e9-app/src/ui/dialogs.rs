//! 四类对话框（自绘遮罩层）：TLS 信任（TOFU）/ 指纹变更（新旧对比红色警告）
//! / HTTP 明文警告（确认才提交）/ 拒绝提示（中文原因 + 引导 OA 原页面 + 可复制地址）。
//! 另含删除环境确认。

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, Context, Div, SharedString};

use crate::app_state::{DialogState, RootView};
use crate::ui::{dialog_body, dialog_title, overlay};

/// 渲染当前对话框（无对话框时返回 None）。
pub fn render(root: &mut RootView, cx: &mut Context<RootView>) -> Option<Div> {
    let panel = match root.dialog.as_ref()? {
        DialogState::TlsTrust {
            env_id,
            hex,
            display,
            retry,
        } => {
            let env_id = env_id.clone();
            let hex = hex.clone();
            let retry = *retry;
            div()
                .child(dialog_title("服务器证书不受信任"))
                .child(dialog_body(
                    "该服务器的 TLS 证书无法通过系统信任库校验（可能为自建证书）。\
                     请核对下方证书指纹（SHA-256）与服务器管理员提供的值一致后再信任。",
                    cx,
                ))
                .child(fingerprint_block("证书指纹", display, cx))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            Button::new("tls-cancel")
                                .outline()
                                .label("取消")
                                .on_click(cx.listener(|root, _, _, cx| root.on_trust_cancel(cx))),
                        )
                        .child(
                            Button::new("tls-trust")
                                .primary()
                                .label("信任并继续")
                                .on_click(cx.listener(move |root, _, _, cx| {
                                    root.on_trust_confirm(env_id.clone(), hex.clone(), retry, cx);
                                })),
                        ),
                )
        }
        DialogState::FingerprintChanged {
            env_id,
            old_display,
            new_hex,
            new_display,
            retry,
        } => {
            let env_id = env_id.clone();
            let new_hex = new_hex.clone();
            let retry = *retry;
            div()
                .child(
                    div()
                        .text_lg()
                        .text_color(cx.theme().danger)
                        .child("警告：服务器证书指纹已变更"),
                )
                .child(div().text_sm().text_color(cx.theme().danger).child(
                    "当前服务器证书与之前信任的指纹不一致，可能存在中间人攻击。\
                             仅在确认服务器确实更换了证书时才继续。",
                ))
                .child(fingerprint_block("原信任指纹", old_display, cx))
                .child(fingerprint_block("新证书指纹", new_display, cx))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            Button::new("fp-cancel")
                                .outline()
                                .label("取消")
                                .on_click(cx.listener(|root, _, _, cx| root.on_trust_cancel(cx))),
                        )
                        .child(
                            Button::new("fp-trust")
                                .danger()
                                .label("仍要信任新指纹")
                                .on_click(cx.listener(move |root, _, _, cx| {
                                    root.on_trust_confirm(
                                        env_id.clone(),
                                        new_hex.clone(),
                                        retry,
                                        cx,
                                    );
                                })),
                        ),
                )
        }
        DialogState::Plaintext => div()
            .child(
                div()
                    .text_lg()
                    .text_color(cx.theme().danger)
                    .child("HTTP 明文传输警告"),
            )
            .child(dialog_body(
                "该服务器为 HTTP 且未启用 RSA，密码将明文传输，可能被窃听。\
                 建议改用 HTTPS。",
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        Button::new("plaintext-cancel")
                            .outline()
                            .label("取消")
                            .on_click(cx.listener(|root, _, _, cx| root.on_plaintext_cancel(cx))),
                    )
                    .child(
                        Button::new("plaintext-continue")
                            .danger()
                            .label("仍要继续")
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.on_plaintext_confirm(cx);
                            })),
                    ),
            ),
        DialogState::Reject { message } => {
            let address = root
                .active_env_clone()
                .map(|env| env.base_url)
                .unwrap_or_default();
            let address_for_copy = address.clone();
            div()
                .child(dialog_title("该环境暂不支持"))
                .child(dialog_body(message.clone(), cx))
                .child(dialog_body(
                    "请使用 OA 原登录页面完成登录（可在浏览器打开下方地址）。",
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(SharedString::from(address)),
                        )
                        .child(
                            Button::new("copy-address")
                                .ghost()
                                .compact()
                                .label("复制地址")
                                .on_click(cx.listener(move |root, _, _, cx| {
                                    root.on_copy_address(address_for_copy.clone(), cx);
                                })),
                        ),
                )
                .child(
                    div().flex().flex_row().justify_end().child(
                        Button::new("reject-ok")
                            .primary()
                            .label("知道了")
                            .on_click(cx.listener(|root, _, _, cx| root.on_dialog_close(cx))),
                    ),
                )
        }
        DialogState::DeleteEnv { env_id, name } => {
            let env_id = env_id.clone();
            div()
                .child(dialog_title("删除环境"))
                .child(dialog_body(
                    format!(
                        "确定删除环境「{name}」？将同时清除该环境保存的密码与会话（钥匙串条目），\
                         此操作不可撤销。"
                    ),
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            Button::new("delete-cancel")
                                .outline()
                                .label("取消")
                                .on_click(cx.listener(|root, _, _, cx| root.on_dialog_close(cx))),
                        )
                        .child(
                            Button::new("delete-confirm")
                                .danger()
                                .label("删除")
                                .on_click(cx.listener(move |root, _, _, cx| {
                                    root.on_delete_confirm(env_id.clone(), cx);
                                })),
                        ),
                )
        }
    };
    Some(overlay(panel, cx))
}

/// 指纹展示块：标签 + 等宽字体分行显示（每行 16 组，避免溢出）。
fn fingerprint_block(label: &'static str, display: &str, cx: &mut Context<RootView>) -> Div {
    let wrapped = display
        .as_bytes()
        .chunks(48)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect::<Vec<_>>()
        .join("\n");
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
        .child(
            div()
                .p(px(10.))
                .rounded(px(6.))
                .bg(cx.theme().muted)
                .text_xs()
                .font_family("Consolas")
                .child(SharedString::from(wrapped)),
        )
}
