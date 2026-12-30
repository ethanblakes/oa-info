//! 统一应用壳层（App Shell）：Orca 风格极简暖石顶栏 + 细长底部状态栏。
//!
//! - 顶栏（46px）：左侧极简几何 Logo + 一级平铺导航（环境与登录 / 查询工作台 / 客户与代码仓 / 设置），
//!   右侧保持留白克制，仅在需要关注的异常/安全/更新状态时显示轻量提示。
//! - 底栏（28px）：低饱和度实时遥测条，承载 MCP 地址一键复制、在线环境数、保活、写入/业务数据权限与版本号。

use gpui_kit::prelude::*;
use gpui_kit::{div, img, px, rgb, Context, Div, ImageSource, SharedString};

use crate::app_state::{Mode, RootView, SettingsTab};
use crate::ui::theme::{
    ACTIVE_SURFACE, BORDER_STRONG, BORDER_SUBTLE, CRIMSON_BORDER, CRIMSON_DARK, CRIMSON_DOT,
    CRIMSON_SOFT, OCHRE_BORDER, OCHRE_DARK, OCHRE_DOT, OCHRE_SOFT, SAGE_DOT, SHELL_BG,
    SUB_SURFACE, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};

/// 渲染 Orca 风格极简顶部导航栏。
pub fn render_header(root: &RootView, cx: &mut Context<RootView>) -> Div {
    let connected_count = root.connected_env_count();
    let total_envs = root.config.environments.len();
    let customer_count = root.config.customers.len();
    let bd_count = root.config.business_data.enabled_count();
    let bd_any = bd_count > 0;
    let new_ver = root
        .available_update
        .as_ref()
        .filter(|u| u.has_update)
        .map(|u| u.latest_version.clone());
    let has_new_ver = new_ver.is_some();

    let is_env_tab = root.mode == Mode::Login;
    let is_main_tab = root.mode == Mode::Main;
    let is_customer_tab = root.mode == Mode::Customers;
    let is_settings_tab = root.mode == Mode::Settings;

    // 品牌标识：极简几何 Logo + 克制字标
    let mut brand = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .pr(px(12.))
        .mr(px(4.))
        .border_r_1()
        .border_color(rgb(BORDER_SUBTLE));

    if let Some(logo) = root.app_logo.clone() {
        brand = brand.child(img(ImageSource::Render(logo)).size(px(20.)).rounded(px(5.)));
    }

    brand = brand.child(
        div()
            .text_xs()
            .font_family("Consolas")
            .text_color(rgb(TEXT_PRIMARY))
            .child("oa-info"),
    );

    let nav = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.))
        .child(
            nav_tab(
                "shell-tab-envs",
                "环境与登录",
                Some(format!("{connected_count}/{total_envs}")),
                is_env_tab,
                connected_count > 0,
                SAGE_DOT,
            )
            .on_click(cx.listener(|root, _, _, cx| root.on_open_login_hub(cx))),
        )
        .child(
            nav_tab(
                "shell-tab-workbench",
                "查询工作台",
                None,
                is_main_tab,
                false,
                SAGE_DOT,
            )
            .on_click(cx.listener(|root, _, _, cx| root.on_open_workbench_tab(cx))),
        )
        .child(
            nav_tab(
                "shell-tab-customers",
                "客户与代码仓",
                Some(customer_count.to_string()),
                is_customer_tab,
                false,
                SAGE_DOT,
            )
            .on_click(cx.listener(|root, _, _, cx| root.on_open_customers(cx))),
        )
        .child(
            nav_tab(
                "shell-tab-settings",
                "设置",
                None,
                is_settings_tab,
                has_new_ver || bd_any,
                if bd_any { CRIMSON_DOT } else { OCHRE_DOT },
            )
            .on_click(cx.listener(|root, _, _, cx| root.on_open_settings(None, cx))),
        );

    let mut right_actions = div().flex().flex_row().items_center().gap(px(8.));

    if let Some(v) = new_ver {
        right_actions = right_actions.child(
            div()
                .id("shell-update-alert-pill")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.))
                .px(px(9.))
                .py(px(3.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(OCHRE_BORDER))
                .bg(rgb(OCHRE_SOFT))
                .cursor_pointer()
                .hover(|s| s.border_color(rgb(BORDER_STRONG)))
                .text_xs()
                .font_family("Consolas")
                .text_color(rgb(OCHRE_DARK))
                .child(div().size(px(5.)).rounded(px(3.)).bg(rgb(OCHRE_DOT)))
                .child(SharedString::from(format!("新版本 v{v}")))
                .on_click(cx.listener(|root, _, window, cx| root.open_update_dialog(window, cx))),
        );
    }

    if bd_any {
        right_actions = right_actions.child(
            div()
                .id("shell-business-data-alert-pill")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.))
                .px(px(9.))
                .py(px(3.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(CRIMSON_BORDER))
                .bg(rgb(CRIMSON_SOFT))
                .cursor_pointer()
                .hover(|s| s.border_color(rgb(BORDER_STRONG)))
                .text_xs()
                .text_color(rgb(CRIMSON_DARK))
                .child(div().size(px(5.)).rounded(px(3.)).bg(rgb(CRIMSON_DOT)))
                .child(SharedString::from(format!("业务数据 {bd_count}/3 已开放")))
                .on_click(cx.listener(|root, _, _, cx| {
                    root.on_open_settings(Some(SettingsTab::McpAndSecurity), cx);
                })),
        );
    }

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .px(px(16.))
        .h(px(46.))
        .flex_shrink_0()
        .bg(rgb(SHELL_BG))
        .border_b_1()
        .border_color(rgb(BORDER_SUBTLE))
        .child(div().flex().flex_row().items_center().child(brand).child(nav))
        .child(right_actions)
}

/// 渲染 Orca 风格底部细长状态栏（28px）：低饱和度承载 MCP、保活、权限与版本信息。
pub fn render_footer(root: &RootView, cx: &mut Context<RootView>) -> Div {
    let connected_count = root.connected_env_count();
    let total_envs = root.config.environments.len();
    let mcp_running = root.mcp_info.running;
    let copied = root.mcp_toast.is_some();
    let keepalive_enabled = root.config.keepalive.enabled;
    let write_enabled = root.config.mcp_write_enabled;
    let bd_count = root.config.business_data.enabled_count();
    let has_new_ver = root
        .available_update
        .as_ref()
        .is_some_and(|u| u.has_update);

    let mcp_text = if mcp_running {
        if copied {
            format!("MCP :{}  已复制 ✓", root.mcp_info.port)
        } else {
            format!("MCP :{}  ({connected_count}/{total_envs} 在线)", root.mcp_info.port)
        }
    } else {
        "MCP 未运行".to_string()
    };

    let left = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(14.))
        .child(
            footer_item(
                "footer-mcp-copy",
                Some(if mcp_running { SAGE_DOT } else { CRIMSON_DOT }),
                mcp_text,
                TEXT_SECONDARY,
            )
            .on_click(cx.listener(|root, _, _, cx| root.on_copy_mcp_url(cx))),
        )
        .child(
            footer_item(
                "footer-keepalive",
                Some(if keepalive_enabled { SAGE_DOT } else { TEXT_MUTED }),
                root.keepalive_badge_label(),
                TEXT_MUTED,
            )
            .on_click(cx.listener(|root, _, _, cx| {
                root.on_open_settings(Some(SettingsTab::ConnectionAndLogin), cx);
            })),
        );

    let right = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(14.))
        .child(
            footer_item(
                "footer-mcp-write",
                None,
                if write_enabled {
                    "MCP 写入: 开".to_string()
                } else {
                    "MCP 写入: 只读".to_string()
                },
                TEXT_MUTED,
            )
            .on_click(cx.listener(|root, _, _, cx| {
                root.on_open_settings(Some(SettingsTab::McpAndSecurity), cx);
            })),
        )
        .child(
            footer_item(
                "footer-business-data",
                if bd_count > 0 { Some(CRIMSON_DOT) } else { None },
                if bd_count > 0 {
                    format!("业务数据: {bd_count}/3 免询问")
                } else {
                    "业务数据: 按次审批".to_string()
                },
                if bd_count > 0 { CRIMSON_DARK } else { TEXT_MUTED },
            )
            .on_click(cx.listener(|root, _, _, cx| {
                root.on_open_settings(Some(SettingsTab::McpAndSecurity), cx);
            })),
        )
        .child(
            footer_item(
                "footer-version",
                if has_new_ver { Some(OCHRE_DOT) } else { None },
                format!("v{}", e9_core::updater::CURRENT_VERSION),
                if has_new_ver { OCHRE_DARK } else { TEXT_MUTED },
            )
            .on_click(cx.listener(|root, _, window, cx| root.open_update_dialog(window, cx))),
        );

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(16.))
        .h(px(28.))
        .flex_shrink_0()
        .bg(rgb(SHELL_BG))
        .border_t_1()
        .border_color(rgb(BORDER_SUBTLE))
        .child(left)
        .child(right)
}

fn footer_item(
    id: &'static str,
    dot_color: Option<u32>,
    label: String,
    text_color: u32,
) -> gpui_kit::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.))
        .px(px(4.))
        .py(px(2.))
        .rounded(px(4.))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(SUB_SURFACE)).text_color(rgb(TEXT_PRIMARY)))
        .text_xs()
        .font_family("Consolas")
        .text_color(rgb(text_color))
        .children(dot_color.map(|c| div().size(px(5.)).rounded(px(3.)).bg(rgb(c))))
        .child(SharedString::from(label))
}

fn nav_tab(
    id: &'static str,
    label: &'static str,
    badge: Option<String>,
    active: bool,
    show_dot: bool,
    dot_color: u32,
) -> gpui_kit::Stateful<Div> {
    let mut tab = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .px(px(10.))
        .py(px(5.))
        .rounded(px(6.))
        .cursor_pointer()
        .text_xs()
        .text_color(if active {
            rgb(TEXT_PRIMARY)
        } else {
            rgb(TEXT_SECONDARY)
        });

    if active {
        tab = tab.bg(rgb(ACTIVE_SURFACE));
    } else {
        tab = tab.hover(|s| s.bg(rgb(SUB_SURFACE)).text_color(rgb(TEXT_PRIMARY)));
    }

    if show_dot {
        tab = tab.child(div().size(px(5.)).rounded(px(3.)).bg(rgb(dot_color)));
    }

    tab = tab.child(label);

    if let Some(badge) = badge {
        tab = tab.child(
            div()
                .px(px(5.))
                .py(px(1.))
                .rounded(px(5.))
                .bg(if active {
                    rgb(SHELL_BG)
                } else {
                    rgb(SUB_SURFACE)
                })
                .text_xs()
                .font_family("Consolas")
                .text_color(rgb(TEXT_MUTED))
                .child(SharedString::from(badge)),
        );
    }

    tab
}
