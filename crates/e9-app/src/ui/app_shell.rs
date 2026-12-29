//! 统一应用顶栏（App Shell Header）：贯穿所有一级视图。
//!
//! 左侧品牌标识，中间一级导航（环境与登录 / 查询工作台 / 客户与代码仓），
//! 右侧常驻全局保活状态胶囊与 MCP 服务状态胶囊。

use gpui_kit::prelude::*;
use gpui_kit::{div, img, px, rgb, Context, Div, SharedString};

use crate::app_state::{Mode, RootView};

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
const AMBER_DARK: u32 = 0xb45309;
const AMBER_SOFT: u32 = 0xfffbeb;
const AMBER_BORDER: u32 = 0xfde68a;

/// 渲染应用级统一顶部导航栏。
pub fn render_header(root: &RootView, cx: &mut Context<RootView>) -> Div {
    let connected_count = root.connected_env_count();
    let total_envs = root.config.environments.len();
    let customer_count = root.config.customers.len();

    let brand_icon = match root.brand_icon.clone() {
        Some(icon) => div().size(px(26.)).child(img(icon).size(px(26.))),
        None => div()
            .size(px(26.))
            .rounded(px(6.))
            .bg(rgb(TEXT_PRIMARY))
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(rgb(SURFACE_WHITE))
            .child("E"),
    };

    let brand = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(9.))
        .child(brand_icon)
        .child(div().text_sm().text_color(rgb(TEXT_PRIMARY)).child("OA 信息采集"));

    let is_env_tab = root.mode == Mode::Login;
    let is_main_tab = root.mode == Mode::Main;
    let is_customer_tab = root.mode == Mode::Customers;

    let nav = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .p(px(3.))
        .rounded(px(9.))
        .bg(rgb(SUB_SURFACE))
        .child(
            nav_tab(
                "shell-tab-envs",
                "环境与登录",
                Some(format!("{connected_count}/{total_envs}")),
                is_env_tab,
                connected_count > 0,
            )
            .on_click(cx.listener(|root, _, _, cx| root.on_open_login_hub(cx))),
        )
        .child(
            nav_tab(
                "shell-tab-workbench",
                "查询工作台",
                None,
                is_main_tab,
                connected_count > 0,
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
            )
            .on_click(cx.listener(|root, _, _, cx| root.on_open_customers(cx))),
        );

    let keepalive_enabled = root.config.keepalive.enabled;
    let keepalive_pill = div()
        .id("shell-keepalive-pill")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .px(px(10.))
        .py(px(5.))
        .rounded(px(14.))
        .border_1()
        .border_color(if keepalive_enabled {
            rgb(EMERALD_BORDER)
        } else {
            rgb(BORDER_SUBTLE)
        })
        .bg(if keepalive_enabled {
            rgb(EMERALD_SOFT)
        } else {
            rgb(SUB_SURFACE)
        })
        .cursor_pointer()
        .hover(|s| s.border_color(rgb(BORDER_STRONG)))
        .text_xs()
        .font_family("Consolas")
        .text_color(if keepalive_enabled {
            rgb(EMERALD_DARK)
        } else {
            rgb(TEXT_MUTED)
        })
        .child(
            div()
                .size(px(6.))
                .rounded(px(3.))
                .bg(if keepalive_enabled {
                    rgb(EMERALD)
                } else {
                    rgb(0xa1a1aa)
                }),
        )
        .child(SharedString::from(root.keepalive_badge_label()))
        .on_click(cx.listener(|root, _, window, cx| root.open_keepalive_editor(window, cx)));

    let mcp_running = root.mcp_info.running;
    let copied = root.mcp_toast.is_some();
    let mcp_label = if mcp_running {
        format!("MCP :{} · {} online", root.mcp_info.port, connected_count)
    } else {
        "MCP 未运行".to_string()
    };
    let mcp_pill = div()
        .id("shell-mcp-pill")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .px(px(10.))
        .py(px(5.))
        .rounded(px(14.))
        .border_1()
        .border_color(if mcp_running {
            rgb(EMERALD_BORDER)
        } else {
            rgb(BORDER_SUBTLE)
        })
        .bg(if mcp_running {
            rgb(EMERALD_SOFT)
        } else {
            rgb(SUB_SURFACE)
        })
        .cursor_pointer()
        .hover(|s| s.border_color(rgb(BORDER_STRONG)))
        .text_xs()
        .font_family("Consolas")
        .text_color(if mcp_running {
            rgb(EMERALD_DARK)
        } else {
            rgb(TEXT_MUTED)
        })
        .child(
            div()
                .size(px(6.))
                .rounded(px(3.))
                .bg(if mcp_running {
                    rgb(EMERALD)
                } else {
                    rgb(0xef4444)
                }),
        )
        .child(SharedString::from(mcp_label))
        .child(if copied { "✓" } else { "复制" })
        .on_click(cx.listener(|root, _, _, cx| root.on_copy_mcp_url(cx)));

    let new_ver = root
        .available_update
        .as_ref()
        .filter(|u| u.has_update)
        .map(|u| u.latest_version.clone());
    let has_new_ver = new_ver.is_some();
    let update_label = match new_ver {
        Some(v) => format!("新版本 v{v}"),
        None => format!("v{}", e9_core::updater::CURRENT_VERSION),
    };
    let update_pill = div()
        .id("shell-update-pill")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.))
        .px(px(10.))
        .py(px(5.))
        .rounded(px(14.))
        .border_1()
        .border_color(if has_new_ver {
            rgb(AMBER_BORDER)
        } else {
            rgb(BORDER_SUBTLE)
        })
        .bg(if has_new_ver {
            rgb(AMBER_SOFT)
        } else {
            rgb(SUB_SURFACE)
        })
        .cursor_pointer()
        .hover(|s| s.border_color(rgb(BORDER_STRONG)))
        .text_xs()
        .font_family("Consolas")
        .text_color(if has_new_ver {
            rgb(AMBER_DARK)
        } else {
            rgb(TEXT_MUTED)
        })
        .children(has_new_ver.then(|| div().size(px(6.)).rounded(px(3.)).bg(rgb(AMBER))))
        .child(SharedString::from(update_label))
        .on_click(cx.listener(|root, _, window, cx| root.open_update_dialog(window, cx)));

    let ai_enabled = root.config.captcha_ai.enabled;
    let ai_pill = div()
        .id("shell-captcha-ai-pill")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.))
        .px(px(10.))
        .py(px(5.))
        .rounded(px(14.))
        .border_1()
        .border_color(if ai_enabled {
            rgb(EMERALD_BORDER)
        } else {
            rgb(BORDER_SUBTLE)
        })
        .bg(if ai_enabled {
            rgb(EMERALD_SOFT)
        } else {
            rgb(SUB_SURFACE)
        })
        .cursor_pointer()
        .hover(|s| s.border_color(rgb(BORDER_STRONG)))
        .text_xs()
        .text_color(if ai_enabled {
            rgb(EMERALD_DARK)
        } else {
            rgb(TEXT_MUTED)
        })
        .child(
            div()
                .size(px(6.))
                .rounded(px(3.))
                .bg(if ai_enabled {
                    rgb(EMERALD)
                } else {
                    rgb(0xa1a1aa)
                }),
        )
        .child(if ai_enabled { "AI 识图开" } else { "AI 识图" })
        .on_click(cx.listener(|root, _, window, cx| root.open_captcha_ai_editor(window, cx)));

    let right_actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(update_pill)
        .child(ai_pill)
        .child(keepalive_pill)
        .child(mcp_pill);

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .px(px(20.))
        .h(px(52.))
        .flex_shrink_0()
        .bg(rgb(SURFACE_WHITE))
        .border_b_1()
        .border_color(rgb(BORDER_SUBTLE))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(20.))
                .child(brand)
                .child(nav),
        )
        .child(right_actions)
}

fn nav_tab(
    id: &'static str,
    label: &'static str,
    badge: Option<String>,
    active: bool,
    online_dot: bool,
) -> gpui_kit::Stateful<Div> {
    let mut tab = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .py(px(5.))
        .rounded(px(6.))
        .cursor_pointer()
        .text_xs()
        .text_color(if active {
            rgb(TEXT_PRIMARY)
        } else {
            rgb(TEXT_MUTED)
        });
    if active {
        tab = tab.bg(rgb(SURFACE_WHITE));
    } else {
        tab = tab.hover(|s| s.text_color(rgb(TEXT_PRIMARY)));
    }
    if online_dot {
        tab = tab.child(div().size(px(6.)).rounded(px(3.)).bg(rgb(EMERALD)));
    }
    tab = tab.child(label);
    if let Some(badge) = badge {
        tab = tab.child(
            div()
                .px(px(5.))
                .py(px(1.))
                .rounded(px(4.))
                .bg(if active {
                    rgb(SUB_SURFACE)
                } else {
                    rgb(SURFACE_WHITE)
                })
                .font_family("Consolas")
                .text_color(rgb(TEXT_MUTED))
                .child(SharedString::from(badge)),
        );
    }
    tab
}
