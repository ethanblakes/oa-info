//! 客户与代码仓维护视图：管理客户名称、系统信息、二开 Java 代码 SVN/Git 地址、备注，
//! 并以 1:N 关系展示和直达该客户关联的全部 OA 环境。

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, rgb, Context, Div, SharedString};

use crate::app_state::RootView;
use crate::ui::{dialog_title, field, info_row, overlay};

const CANVAS_BG: u32 = 0xf8f9fa;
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
const AMBER: u32 = 0xf59e0b;
const AMBER_SOFT: u32 = 0xfffbeb;
const AMBER_BORDER: u32 = 0xfde68a;

/// 渲染客户与代码仓列表页。
pub fn render(root: &mut RootView, cx: &mut Context<RootView>) -> Div {
    let customer_count = root.config.customers.len();

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(div().text_xl().child("客户与代码仓"))
                        .child(
                            div()
                                .px(px(7.))
                                .py(px(2.))
                                .rounded(px(6.))
                                .bg(rgb(SUB_SURFACE))
                                .text_xs()
                                .font_family("Consolas")
                                .text_color(rgb(TEXT_MUTED))
                                .child(SharedString::from(format!("{customer_count} 个客户"))),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child("一个客户可关联多个 OA 环境；二开 Java 代码 SVN / Git 地址与环境归属实时同步至 MCP Agent"),
                ),
        )
        .child(
            Button::new("customers-add")
                .primary()
                .label("+ 新增客户卡片")
                .on_click(cx.listener(|root, _, window, cx| {
                    root.open_customer_editor(None, window, cx);
                })),
        );

    let mut list = div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .flex_1()
        .min_h(px(0.))
        .id("customers-scroll")
        .overflow_y_scrollbar();

    if root.config.customers.is_empty() {
        list = list.child(
            div()
                .p(px(36.))
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .bg(rgb(SURFACE_WHITE))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(TEXT_MUTED))
                        .child("还没有客户卡片，点击右上角「+ 新增客户卡片」记录客户信息与二开 SVN 地址。"),
                ),
        );
    } else {
        let customers = root.config.customers.clone();
        for card in customers {
            list = list.child(render_customer_card(root, &card, cx));
        }
    }

    let mut page = div()
        .size_full()
        .flex()
        .flex_col()
        .gap(px(16.))
        .p(px(24.))
        .bg(rgb(CANVAS_BG))
        .text_color(rgb(TEXT_PRIMARY))
        .child(header);

    if let Some(msg) = root.customer_toast.clone() {
        page = page.child(div().text_xs().text_color(rgb(EMERALD_DARK)).child(msg));
    }

    page.child(list)
}

fn render_customer_card(
    root: &RootView,
    card: &e9_core::config::CustomerCard,
    cx: &mut Context<RootView>,
) -> Div {
    let linked_envs: Vec<_> = root
        .envs_for_customer(&card.id)
        .into_iter()
        .cloned()
        .collect();
    let online_count = linked_envs
        .iter()
        .filter(|e| root.is_env_connected(&e.id))
        .count();

    let id_add_env = card.id.clone();
    let id_edit = card.id.clone();
    let id_del = card.id.clone();
    let card_for_edit = card.clone();

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.))
        .px(px(18.))
        .py(px(12.))
        .border_b_1()
        .border_color(rgb(BORDER_SUBTLE))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(div().text_sm().child(SharedString::from(card.name.clone())))
                .child(
                    div()
                        .px(px(7.))
                        .py(px(2.))
                        .rounded(px(10.))
                        .bg(if online_count > 0 {
                            rgb(EMERALD_SOFT)
                        } else {
                            rgb(SUB_SURFACE)
                        })
                        .border_1()
                        .border_color(if online_count > 0 {
                            rgb(EMERALD_BORDER)
                        } else {
                            rgb(BORDER_SUBTLE)
                        })
                        .text_xs()
                        .font_family("Consolas")
                        .text_color(if online_count > 0 {
                            rgb(EMERALD_DARK)
                        } else {
                            rgb(TEXT_MUTED)
                        })
                        .child(SharedString::from(format!(
                            "{}/{} 环境在线",
                            online_count,
                            linked_envs.len()
                        ))),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.))
                .child(
                    Button::new(SharedString::from(format!("cust-add-env-{id_add_env}")))
                        .outline()
                        .compact()
                        .label("+ 添加环境")
                        .on_click(cx.listener(move |root, _, window, cx| {
                            root.open_env_editor_for_customer(id_add_env.clone(), window, cx);
                        })),
                )
                .child(
                    Button::new(SharedString::from(format!("cust-edit-{id_edit}")))
                        .ghost()
                        .compact()
                        .label("编辑")
                        .on_click(cx.listener(move |root, _, window, cx| {
                            root.open_customer_editor(Some(card_for_edit.clone()), window, cx);
                        })),
                )
                .child(
                    Button::new(SharedString::from(format!("cust-del-{id_del}")))
                        .danger()
                        .compact()
                        .label("删除")
                        .on_click(cx.listener(move |root, _, _, cx| {
                            root.on_delete_customer(id_del.clone(), cx);
                        })),
                ),
        );

    let mut details = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .px(px(18.))
        .py(px(14.));

    if !card.system_info.is_empty() {
        details = details.child(info_row("系统信息", card.system_info.clone(), cx));
    }
    if !card.svn_url.is_empty() {
        let svn_id = card.id.clone();
        let svn_for_copy = card.svn_url.clone();
        details = details.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(code_info_row("二开 SVN", card.svn_url.clone()))
                .child(
                    Button::new(SharedString::from(format!("copy-svn-{svn_id}")))
                        .outline()
                        .compact()
                        .label("复制 SVN")
                        .on_click(cx.listener(move |root, _, _, cx| {
                            root.on_copy_customer_text(svn_for_copy.clone(), "SVN 地址", cx);
                        })),
                ),
        );
    }
    if !card.git_url.is_empty() {
        let git_id = card.id.clone();
        let git_for_copy = card.git_url.clone();
        details = details.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(code_info_row("Git 地址", card.git_url.clone()))
                .child(
                    Button::new(SharedString::from(format!("copy-git-{git_id}")))
                        .outline()
                        .compact()
                        .label("复制 Git")
                        .on_click(cx.listener(move |root, _, _, cx| {
                            root.on_copy_customer_text(git_for_copy.clone(), "Git 地址", cx);
                        })),
                ),
        );
    }
    if !card.notes.is_empty() {
        details = details.child(info_row("备注", card.notes.clone(), cx));
    }
    if card.system_info.is_empty()
        && card.svn_url.is_empty()
        && card.git_url.is_empty()
        && card.notes.is_empty()
    {
        details = details.child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .child("暂无系统信息与代码仓地址，点击右上角「编辑」补充。"),
        );
    }

    let mut env_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .px(px(18.))
        .py(px(10.))
        .bg(rgb(CANVAS_BG))
        .border_t_1()
        .border_color(rgb(BORDER_SUBTLE))
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .pr(px(4.))
                .child("关联环境:"),
        );

    if linked_envs.is_empty() {
        env_row = env_row.child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .child("暂无关联环境，可点右上角「+ 添加环境」或在编辑环境时选择归属客户"),
        );
    } else {
        for env in linked_envs {
            let env_id = env.id.clone();
            let connected = root.is_env_connected(&env.id);
            let degraded = root.is_env_degraded(&env.id);
            let pill = div()
                .id(SharedString::from(format!("cust-env-pill-{env_id}")))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .px(px(9.))
                .py(px(3.))
                .rounded(px(12.))
                .border_1()
                .border_color(if connected && degraded {
                    rgb(AMBER_BORDER)
                } else if connected {
                    rgb(EMERALD_BORDER)
                } else {
                    rgb(BORDER_SUBTLE)
                })
                .bg(if connected && degraded {
                    rgb(AMBER_SOFT)
                } else if connected {
                    rgb(EMERALD_SOFT)
                } else {
                    rgb(SURFACE_WHITE)
                })
                .cursor_pointer()
                .hover(|s| s.border_color(rgb(BORDER_STRONG)))
                .text_xs()
                .child(
                    div()
                        .size(px(6.))
                        .rounded(px(3.))
                        .bg(if connected && degraded {
                            rgb(AMBER)
                        } else if connected {
                            rgb(EMERALD)
                        } else {
                            rgb(0xa1a1aa)
                        }),
                )
                .child(SharedString::from(env.name.clone()))
                .child(
                    div()
                        .font_family("Consolas")
                        .text_color(rgb(TEXT_MUTED))
                        .child(env.system_kind.as_str()),
                )
                .on_click(cx.listener(move |root, _, _, cx| {
                    root.on_open_env_from_customer(env_id.clone(), cx);
                }));
            env_row = env_row.child(pill);
        }
    }

    div()
        .flex()
        .flex_col()
        .rounded(px(12.))
        .border_1()
        .border_color(rgb(BORDER_SUBTLE))
        .bg(rgb(SURFACE_WHITE))
        .overflow_hidden()
        .child(header)
        .child(details)
        .child(env_row)
}

fn code_info_row(label: &'static str, value: String) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .min_w(px(0.))
        .flex_1()
        .child(
            div()
                .w(px(96.))
                .flex_shrink_0()
                .text_sm()
                .text_color(rgb(TEXT_MUTED))
                .child(label),
        )
        .child(
            div()
                .text_xs()
                .font_family("Consolas")
                .text_color(rgb(TEXT_PRIMARY))
                .truncate()
                .child(SharedString::from(value)),
        )
}

/// 渲染新增/编辑客户卡片弹窗遮罩。
pub fn render_editor(root: &mut RootView, cx: &mut Context<RootView>) -> Option<Div> {
    let editor = root.customer_editor.as_ref()?;
    let is_edit = editor.editing_id.is_some();
    let error = editor.error.clone();
    let name = editor.name.clone();
    let system_info = editor.system_info.clone();
    let svn_url = editor.svn_url.clone();
    let git_url = editor.git_url.clone();
    let notes = editor.notes.clone();

    let mut panel = div()
        .child(dialog_title(if is_edit {
            "编辑客户卡片"
        } else {
            "新增客户卡片"
        }))
        .child(field("客户名称 *", Input::new(&name), cx))
        .child(field("系统信息描述（如 E9/E10 版本、补丁、JDK）", Input::new(&system_info), cx))
        .child(field("二开 Java 代码 SVN 地址", Input::new(&svn_url), cx))
        .child(field("Git 地址（可选）", Input::new(&git_url), cx))
        .child(field("备注（服务器/负责人等）", Input::new(&notes), cx));

    if let Some(error) = error {
        panel = panel.child(Alert::error("customer-editor-error", error).banner());
    }

    panel = panel.child(
        div()
            .flex()
            .flex_row()
            .justify_end()
            .gap(px(8.))
            .child(
                Button::new("customer-editor-cancel")
                    .outline()
                    .label("取消")
                    .on_click(cx.listener(|root, _, _, cx| root.on_customer_editor_cancel(cx))),
            )
            .child(
                Button::new("customer-editor-save")
                    .primary()
                    .label("保存")
                    .on_click(cx.listener(|root, _, _, cx| root.on_customer_editor_save(cx))),
            ),
    );
    Some(overlay(panel, cx))
}
