//! 环境新增/编辑弹窗遮罩（支持选择系统版本 E9/E10、归属客户卡片与 base_url 校验）。

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, Context, Div, SharedString};

use crate::app_state::RootView;
use crate::ui::{dialog_title, field, overlay};

/// 渲染新增/编辑环境遮罩（env_editor 为 Some 时）。
pub fn render_editor(root: &mut RootView, cx: &mut Context<RootView>) -> Option<Div> {
    let editor = root.env_editor.as_ref()?;
    let is_edit = editor.editing_id.is_some();
    let system_kind = editor.system_kind;
    let selected_customer = editor.customer_id.clone();
    let error = editor.error.clone();
    let name_input = editor.name.clone();
    let url_input = editor.base_url.clone();
    let login_input = editor.login_id.clone();
    let customers: Vec<(String, String)> = root
        .config
        .customers
        .iter()
        .map(|c| (c.id.clone(), c.name.clone()))
        .collect();

    let kind_toggle = div()
        .flex()
        .flex_row()
        .gap(px(8.))
        .child({
            let mut b = Button::new("env-kind-e9").compact().label("E9");
            if system_kind == e9_core::config::SystemKind::E9 {
                b = b.primary();
            } else {
                b = b.outline();
            }
            b.on_click(cx.listener(|root, _, _, cx| {
                root.on_env_editor_set_kind(e9_core::config::SystemKind::E9, cx);
            }))
        })
        .child({
            let mut b = Button::new("env-kind-e10").compact().label("E10");
            if system_kind == e9_core::config::SystemKind::E10 {
                b = b.primary();
            } else {
                b = b.outline();
            }
            b.on_click(cx.listener(|root, _, _, cx| {
                root.on_env_editor_set_kind(e9_core::config::SystemKind::E10, cx);
            }))
        });

    let mut customer_picker = div().flex().flex_row().flex_wrap().gap(px(6.)).child({
        let mut none_btn = Button::new("env-cust-none").compact().label("不关联");
        none_btn = if selected_customer.is_none() {
            none_btn.primary()
        } else {
            none_btn.outline()
        };
        none_btn.on_click(cx.listener(|root, _, _, cx| {
            root.on_env_editor_set_customer(None, cx);
        }))
    });
    for (cid, cname) in customers {
        let is_selected = selected_customer.as_deref() == Some(cid.as_str());
        let cid_click = cid.clone();
        let mut btn = Button::new(SharedString::from(format!("env-cust-{cid}")))
            .compact()
            .label(SharedString::from(cname));
        btn = if is_selected {
            btn.primary()
        } else {
            btn.outline()
        };
        customer_picker = customer_picker.child(btn.on_click(cx.listener(
            move |root, _, _, cx| {
                root.on_env_editor_set_customer(Some(cid_click.clone()), cx);
            },
        )));
    }

    let mut panel = div()
        .child(dialog_title(if is_edit {
            "编辑环境"
        } else {
            "新增环境"
        }))
        .child(field("系统版本", kind_toggle, cx))
        .child(field("归属客户（可选，可关联二开 SVN/Git）", customer_picker, cx))
        .child(field("环境名称", Input::new(&name_input), cx))
        .child(field("服务器地址", Input::new(&url_input), cx))
        .child(field("登录账号", Input::new(&login_input), cx))
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child("仅支持 http(s):// 地址，可含子路径；不能包含账号、查询参数或锚点。"),
        );
    if let Some(error) = error {
        panel = panel.child(Alert::error("env-editor-error", error).banner());
    }
    panel = panel.child(
        div()
            .flex()
            .flex_row()
            .justify_end()
            .gap(px(8.))
            .child(
                Button::new("env-editor-cancel")
                    .outline()
                    .label("取消")
                    .on_click(cx.listener(|root, _, _, cx| root.on_env_editor_cancel(cx))),
            )
            .child(
                Button::new("env-editor-save")
                    .primary()
                    .label("保存")
                    .on_click(cx.listener(|root, _, _, cx| root.on_env_editor_save(cx))),
            ),
    );
    Some(overlay(panel, cx))
}
