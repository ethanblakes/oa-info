//! 查询工作台视图（统一应用顶栏下方）：
//! - 左侧边栏：在线环境快速切换 + 概览/只读查询分类树 + 底部退出当前环境；
//! - 右侧画布：概览（4 指标 + 双栏「会话/客户代码仓」与「MCP 接入」）或只读查询工作台。

use e9_core::query::{count as query_count, items_in, Category};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, rgb, Context, Div, SharedString};

use crate::app_state::RootView;
use crate::query_state::QueryView;
use crate::ui::info_row;

const CANVAS_BG: u32 = 0xf8f9fa;
const SURFACE_WHITE: u32 = 0xffffff;
const BORDER_SUBTLE: u32 = 0xe5e7eb;
const BORDER_STRONG: u32 = 0xd1d5db;
const TEXT_PRIMARY: u32 = 0x18181b;
const TEXT_MUTED: u32 = 0x71717a;
const EMERALD: u32 = 0x10b981;
const EMERALD_DARK: u32 = 0x047857;
const EMERALD_SOFT: u32 = 0xecfdf5;
const EMERALD_BORDER: u32 = 0xa7f3d0;
const AMBER: u32 = 0xf59e0b;
const AMBER_DARK: u32 = 0xb45309;
const AMBER_SOFT: u32 = 0xfffbeb;
const AMBER_BORDER: u32 = 0xfde68a;
const INDIGO: u32 = 0x6366f1;
const INDIGO_DARK: u32 = 0x4338ca;
const INDIGO_SOFT: u32 = 0xeef2ff;
const INDIGO_BORDER: u32 = 0xc7d2fe;
const SUB_SURFACE: u32 = 0xf4f4f5;

/// 渲染主工作台视图。
pub fn render(root: &mut RootView, cx: &mut Context<RootView>) -> Div {
    let busy = root.active_busy();
    let env = root.active_env_clone();
    let account = root
        .active_env
        .as_deref()
        .and_then(|id| root.account_for_env(id));

    let sidebar = render_sidebar(root, busy, env.as_ref(), account.as_ref(), cx);

    let mut content = div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .p(px(24.))
        .bg(rgb(CANVAS_BG));

    if root.keyring_banner {
        content = content.child(
            Alert::warning(
                "keyring-banner-main",
                "系统钥匙串不可用，凭证仅保存在内存，重启后需重新登录。",
            )
            .banner(),
        );
    }
    if let Some(error) = root.login_form.error.clone() {
        content = content.child(Alert::error("main-error", error).banner());
    }
    if let Some(reason) = env.as_ref().and_then(|e| root.env_degraded_reason(&e.id)) {
        content = content.child(
            Alert::warning(
                "main-degraded-banner",
                format!("当前环境连接异常（{reason}），服务器重启恢复后将自动重连。"),
            )
            .banner(),
        );
    }

    let active_view = root.query.active_view;
    match (account, env) {
        (Some(account), Some(env)) => match active_view {
            QueryView::Account => {
                content = content.child(render_overview(root, &account, &env, cx));
            }
            QueryView::Query => {
                content = content.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h(px(0.))
                        .min_w(px(0.))
                        .p(px(20.))
                        .rounded(px(12.))
                        .bg(rgb(SURFACE_WHITE))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .child(crate::ui::query_view::render(root, cx)),
                );
            }
        },
        _ => {
            content = content
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(TEXT_MUTED))
                        .child("当前环境尚未登录，请先在「环境与登录」中完成登录。"),
                )
                .child(
                    Button::new("back-login-fallback")
                        .primary()
                        .label("前往环境与登录")
                        .on_click(cx.listener(|root, _, _, cx| root.on_open_login_hub(cx))),
                );
        }
    }

    div()
        .size_full()
        .flex()
        .flex_row()
        .text_color(rgb(TEXT_PRIMARY))
        .child(sidebar)
        .child(content)
}

/// Overview 概览页（4 指标 + 双栏「会话与客户代码仓 / MCP 接入」）。
fn render_overview(
    root: &RootView,
    account: &e9_core::Account,
    env: &e9_core::config::Environment,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let connected_count = root.connected_env_count();
    let total_envs = root.config.environments.len();
    let total_queries = query_count();
    let customer_count = root.config.customers.len();
    let mcp_url = root.mcp_info.url.clone();
    let mcp_running = root.mcp_info.running;
    let copied = root.mcp_toast.is_some();
    let customer = root.customer_for_env(env).cloned();

    let stats_row = div()
        .flex()
        .flex_row()
        .gap(px(12.))
        .child(stat_card(
            "在线环境",
            format!("{connected_count} / {total_envs}"),
            "自动保活与多环境并发在线",
            connected_count > 0,
        ))
        .child(stat_card(
            "客户与代码仓",
            format!("{customer_count}"),
            "1:N 关联环境与二开 SVN/Git",
            false,
        ))
        .child(stat_card(
            "只读查询接口",
            format!("{total_queries}"),
            "系统 / 流程 / 建模 / 集成",
            false,
        ))
        .child(stat_card(
            "MCP 服务",
            if mcp_running {
                format!(":{}", root.mcp_info.port)
            } else {
                "离线".to_string()
            },
            if mcp_running {
                "Streamable HTTP 运行中"
            } else {
                "服务异常"
            },
            mcp_running,
        ));

    let env_for_bind = env.clone();
    let mut left_col = div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .flex_1()
        .min_w(px(0.));

    let is_degraded = root.is_env_degraded(&env.id);
    let is_offline = root.is_offline_snapshot(&env.id);
    let env_id_export = env.id.clone();
    let session_card = div()
        .flex()
        .flex_col()
        .rounded(px(12.))
        .bg(rgb(SURFACE_WHITE))
        .border_1()
        .border_color(rgb(BORDER_SUBTLE))
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(18.))
                .py(px(12.))
                .border_b_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(div().text_sm().child("当前环境会话"))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .children((!is_offline).then(|| {
                            Button::new("overview-export-snapshot")
                                .outline()
                                .compact()
                                .label("导出离线包")
                                .on_click(cx.listener(move |root, _, window, cx| {
                                    root.open_snapshot_export(env_id_export.clone(), window, cx);
                                }))
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.))
                                .px(px(8.))
                                .py(px(2.))
                                .rounded(px(10.))
                                .bg(if is_offline {
                                    rgb(INDIGO_SOFT)
                                } else if is_degraded {
                                    rgb(AMBER_SOFT)
                                } else {
                                    rgb(EMERALD_SOFT)
                                })
                                .border_1()
                                .border_color(if is_offline {
                                    rgb(INDIGO_BORDER)
                                } else if is_degraded {
                                    rgb(AMBER_BORDER)
                                } else {
                                    rgb(EMERALD_BORDER)
                                })
                                .child(div().size(px(6.)).rounded(px(3.)).bg(if is_offline {
                                    rgb(INDIGO)
                                } else if is_degraded {
                                    rgb(AMBER)
                                } else {
                                    rgb(EMERALD)
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if is_offline {
                                            rgb(INDIGO_DARK)
                                        } else if is_degraded {
                                            rgb(AMBER_DARK)
                                        } else {
                                            rgb(EMERALD_DARK)
                                        })
                                        .child(if is_offline {
                                            "离线快照"
                                        } else if is_degraded {
                                            "连接异常"
                                        } else {
                                            "在线"
                                        }),
                                ),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(9.))
                .p(px(18.))
                .child(info_row(
                    "环境名称",
                    format!("{} ({})", env.name, env.system_kind.as_str()),
                    cx,
                ))
                .child(info_row("服务器地址", env.base_url.clone(), cx))
                .child(info_row("登录账号", account.username.clone(), cx))
                .child(info_row("所属部门", account.deptname.clone(), cx))
                .children((env.system_kind == e9_core::config::SystemKind::E10).then(|| {
                    let tenants = root.e10_tenants_for_env(&env.id);
                    let cur_label = tenants
                        .iter()
                        .find(|t| t.current)
                        .map(|t| format!("{} ({})", t.tenant_name, t.tenant_key))
                        .unwrap_or_else(|| "默认租户".to_string());
                    let mut box_el = div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(info_row("当前租户", cur_label, cx));
                    if tenants.len() > 1 {
                        let mut pills = div().flex().flex_row().flex_wrap().gap(px(5.));
                        for t in tenants {
                            let env_id_t = env.id.clone();
                            let emp_id = t.employee_id.clone();
                            let t_key = t.tenant_key.clone();
                            let t_name = t.tenant_name.clone();
                            let is_cur = t.current;
                            let mut pill = div()
                                .id(SharedString::from(format!("overview-tenant-{t_key}")))
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(10.))
                                .border_1()
                                .cursor_pointer()
                                .text_xs()
                                .child(SharedString::from(t.tenant_name.clone()));
                            if is_cur {
                                pill = pill
                                    .bg(rgb(EMERALD_SOFT))
                                    .border_color(rgb(EMERALD_BORDER))
                                    .text_color(rgb(EMERALD_DARK));
                            } else {
                                pill = pill
                                    .bg(rgb(SURFACE_WHITE))
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .text_color(rgb(TEXT_MUTED))
                                    .hover(|s| {
                                        s.border_color(rgb(BORDER_STRONG))
                                            .text_color(rgb(TEXT_PRIMARY))
                                    })
                                    .on_click(cx.listener(move |root, _, _, cx| {
                                        root.on_switch_e10_tenant(
                                            env_id_t.clone(),
                                            emp_id.clone(),
                                            t_key.clone(),
                                            t_name.clone(),
                                            cx,
                                        );
                                    }));
                            }
                            pills = pills.child(pill);
                        }
                        box_el = box_el.child(pills);
                    }
                    box_el
                })),
        );

    left_col = left_col.child(session_card);

    let customer_card = if let Some(card) = customer {
        let mut body = div().flex().flex_col().gap(px(9.)).p(px(18.));
        body = body.child(info_row("归属客户", card.name.clone(), cx));
        if !card.system_info.is_empty() {
            body = body.child(info_row("系统信息", card.system_info.clone(), cx));
        }
        if !card.svn_url.is_empty() {
            let svn = card.svn_url.clone();
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(info_row("二开 SVN", card.svn_url.clone(), cx)),
                    )
                    .child(
                        div().flex_shrink_0().child(
                            Button::new("overview-copy-svn")
                                .outline()
                                .compact()
                                .label("复制")
                                .on_click(cx.listener(move |root, _, _, cx| {
                                    root.on_copy_customer_text(svn.clone(), "SVN 地址", cx);
                                })),
                        ),
                    ),
            );
        }
        if !card.git_url.is_empty() {
            let git = card.git_url.clone();
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(info_row("Git 地址", card.git_url.clone(), cx)),
                    )
                    .child(
                        div().flex_shrink_0().child(
                            Button::new("overview-copy-git")
                                .outline()
                                .compact()
                                .label("复制")
                                .on_click(cx.listener(move |root, _, _, cx| {
                                    root.on_copy_customer_text(git.clone(), "Git 地址", cx);
                                })),
                        ),
                    ),
            );
        }
        if !card.notes.is_empty() {
            body = body.child(info_row("备注", card.notes.clone(), cx));
        }

        div()
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(rgb(SURFACE_WHITE))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(18.))
                    .py(px(12.))
                    .border_b_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(div().text_sm().child("归属客户与二开代码仓"))
                    .child(
                        Button::new("overview-open-customers")
                            .ghost()
                            .compact()
                            .label("查看全部")
                            .on_click(cx.listener(|root, _, _, cx| root.on_open_customers(cx))),
                    ),
            )
            .child(body)
    } else {
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .px(px(18.))
            .py(px(14.))
            .rounded(px(12.))
            .bg(rgb(SURFACE_WHITE))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(div().text_sm().child("尚未关联客户卡片"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child("绑定客户后，AI Agent 可通过 MCP 自动获取该环境的二开 SVN/Git 地址"),
                    ),
            )
            .child(
                div().flex_shrink_0().child(
                    Button::new("overview-bind-customer")
                        .outline()
                        .compact()
                        .label("关联客户")
                        .on_click(cx.listener(move |root, _, window, cx| {
                            root.open_env_editor(Some(env_for_bind.clone()), window, cx);
                        })),
                ),
            )
    };
    left_col = left_col.child(customer_card);

    let mcp_card = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(0.))
        .rounded(px(12.))
        .bg(rgb(SURFACE_WHITE))
        .border_1()
        .border_color(rgb(BORDER_SUBTLE))
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(18.))
                .py(px(12.))
                .border_b_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(div().text_sm().child("MCP 接入地址（AI Agent）"))
                .child(
                    div()
                        .text_xs()
                        .text_color(if mcp_running {
                            rgb(EMERALD_DARK)
                        } else {
                            rgb(0xdc2626)
                        })
                        .child(if mcp_running { "运行中" } else { "未运行" }),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .p(px(18.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .px(px(12.))
                        .py(px(9.))
                        .rounded(px(8.))
                        .bg(rgb(CANVAS_BG))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .child(
                            div()
                                .text_xs()
                                .font_family("Consolas")
                                .truncate()
                                .child(SharedString::from(if mcp_running {
                                    mcp_url
                                } else {
                                    root.mcp_info
                                        .error
                                        .clone()
                                        .unwrap_or_else(|| "服务启动失败".to_string())
                                })),
                        )
                        .child(
                            Button::new("copy-mcp-url-card")
                                .outline()
                                .compact()
                                .label(if copied { "已复制 ✓" } else { "复制" })
                                .on_click(cx.listener(|root, _, _, cx| {
                                    root.on_copy_mcp_url(cx);
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(if root.config.mcp_write_enabled {
                            rgb(AMBER_SOFT)
                        } else {
                            rgb(CANVAS_BG)
                        })
                        .border_1()
                        .border_color(if root.config.mcp_write_enabled {
                            rgb(AMBER_BORDER)
                        } else {
                            rgb(BORDER_SUBTLE)
                        })
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w(px(0.))
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if root.config.mcp_write_enabled {
                                            rgb(AMBER_DARK)
                                        } else {
                                            rgb(TEXT_PRIMARY)
                                        })
                                        .child(if root.config.mcp_write_enabled {
                                            "MCP 写入权限：已开启（Action 注册/挂载/启停 + 表单 JS 保存）"
                                        } else {
                                            "MCP 写入权限：已锁定为只读模式"
                                        }),
                                ),
                        )
                        .child(
                            div().flex_shrink_0().child(
                                Button::new("toggle-mcp-write-card")
                                    .outline()
                                    .compact()
                                    .label(if root.config.mcp_write_enabled {
                                        "切回只读"
                                    } else {
                                        "开启写入"
                                    })
                                    .on_click(cx.listener(|root, _, _, cx| {
                                        root.on_toggle_mcp_write(cx);
                                    })),
                            ),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(
                            "支持工具：e9_list_connections · e9_workflow_overview · e9_get_node_actions · \
                             e9_get_workflow_form_js · e9_create_custom_action · e9_attach_node_action · \
                             e9_toggle_node_action · e9_save_workflow_form_js · e9_list_ecode · e9_get_ecode",
                        ),
                ),
        )
        .child(
            div()
                .px(px(18.))
                .py(px(11.))
                .bg(rgb(CANVAS_BG))
                .border_t_1()
                .border_color(rgb(BORDER_SUBTLE))
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .child("点击窗口关闭按钮自动缩入系统托盘持续保活，右键托盘图标可退出应用。"),
        );

    let main_grid = div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(14.))
        .child(left_col)
        .child(mcp_card);

    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .flex_1()
        .min_h(px(0.))
        .id("overview-scroll")
        .overflow_y_scrollbar()
        .child(stats_row)
        .child(main_grid)
}

fn stat_card(label: &'static str, value: String, hint: &'static str, highlight: bool) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .flex_1()
        .min_w(px(0.))
        .p(px(14.))
        .rounded(px(10.))
        .bg(rgb(SURFACE_WHITE))
        .border_1()
        .border_color(rgb(BORDER_SUBTLE))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(label))
                .children(highlight.then(|| div().size(px(7.)).rounded(px(4.)).bg(rgb(EMERALD)))),
        )
        .child(
            div()
                .text_xl()
                .font_family("Consolas")
                .child(SharedString::from(value)),
        )
        .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(hint))
}

/// 左侧边栏：在线环境切换 + 查询分类树 + 底部退出当前环境。
fn render_sidebar(
    root: &RootView,
    busy: bool,
    env: Option<&e9_core::config::Environment>,
    account: Option<&e9_core::Account>,
    cx: &mut Context<RootView>,
) -> Div {
    let mut online_pills = div().flex().flex_row().flex_wrap().gap(px(5.));
    for e in &root.config.environments {
        if !root.is_env_connected(&e.id) {
            continue;
        }
        let id = e.id.clone();
        let is_active = root.active_env.as_deref() == Some(e.id.as_str());
        let is_degraded = root.is_env_degraded(&e.id);
        let mut pill = div()
            .id(SharedString::from(format!("sidebar-env-{id}")))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(12.))
            .border_1()
            .cursor_pointer()
            .text_xs()
            .child(div().size(px(6.)).rounded(px(3.)).bg(if is_degraded {
                rgb(AMBER)
            } else {
                rgb(EMERALD)
            }))
            .child(SharedString::from(e.name.clone()))
            .on_click(cx.listener(move |root, _, _, cx| {
                root.on_enter_workbench(id.clone(), cx);
            }));
        if is_active {
            pill = pill
                .bg(rgb(TEXT_PRIMARY))
                .border_color(rgb(TEXT_PRIMARY))
                .text_color(rgb(SURFACE_WHITE));
        } else {
            pill = pill
                .bg(rgb(SURFACE_WHITE))
                .border_color(rgb(BORDER_SUBTLE))
                .hover(|s| s.border_color(rgb(BORDER_STRONG)));
        }
        online_pills = online_pills.child(pill);
    }

    let mut snaps: Vec<_> = root.offline_snapshots.values().cloned().collect();
    snaps.sort_by(|a, b| a.manifest.env_name.cmp(&b.manifest.env_name));
    for snap in snaps {
        let id = snap.env_id.clone();
        let is_active = root.active_env.as_deref() == Some(snap.env_id.as_str());
        let mut pill = div()
            .id(SharedString::from(format!("sidebar-offline-{id}")))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(12.))
            .border_1()
            .cursor_pointer()
            .text_xs()
            .child(div().size(px(6.)).rounded(px(3.)).bg(rgb(INDIGO)))
            .child(SharedString::from(snap.display_name()))
            .on_click(cx.listener(move |root, _, _, cx| {
                root.on_enter_workbench(id.clone(), cx);
            }));
        if is_active {
            pill = pill
                .bg(rgb(TEXT_PRIMARY))
                .border_color(rgb(TEXT_PRIMARY))
                .text_color(rgb(SURFACE_WHITE));
        } else {
            pill = pill
                .bg(rgb(SURFACE_WHITE))
                .border_color(rgb(BORDER_SUBTLE))
                .hover(|s| s.border_color(rgb(BORDER_STRONG)));
        }
        online_pills = online_pills.child(pill);
    }

    let meta = match (env, account) {
        (Some(env), Some(account)) => format!("{} · {}", env.system_kind.as_str(), account.username),
        (Some(env), None) => env.system_kind.as_str().to_string(),
        (None, Some(account)) => account.username.clone(),
        (None, None) => "未登录".to_string(),
    };

    let account_selected = root.query.active_view == QueryView::Account;
    let mut account_row = div()
        .id("nav-account")
        .flex()
        .flex_row()
        .items_center()
        .px(px(10.))
        .py(px(6.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(SUB_SURFACE)))
        .text_sm()
        .child("概览与 MCP")
        .on_click(cx.listener(|root, _, _, cx| root.on_query_open_account(cx)));
    if account_selected {
        account_row = account_row.bg(rgb(SUB_SURFACE));
    }

    let mut nav = div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .flex_1()
        .min_h(px(0.))
        .id("main-sidebar-scroll")
        .overflow_y_scrollbar()
        .child(account_row);

    let is_e10 = env.is_some_and(|e| e.system_kind == e9_core::config::SystemKind::E10);
    if is_e10 {
        let e10_groups: &[(&str, &str)] = &[
            ("system", "系统与租户"),
            ("hrm", "组织与人事"),
            ("auth", "权限与菜单"),
            ("workflow", "流程管理"),
            ("ebuilder", "建模与浏览按钮"),
            ("integration", "集成与调度"),
            ("ecode", "e-code 缓存"),
        ];
        for (cat_key, cat_title) in e10_groups {
            let items: Vec<_> = e9_core::e10::E10_CATALOG
                .iter()
                .filter(|ep| ep.category == *cat_key)
                .collect();
            if items.is_empty() {
                continue;
            }
            nav = nav.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.))
                    .pt(px(8.))
                    .pb(px(3.))
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(*cat_title)
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(rgb(SUB_SURFACE))
                            .font_family("Consolas")
                            .child(SharedString::from(format!("{}", items.len()))),
                    ),
            );
            for ep in items {
                let ep_id = ep.id.to_string();
                let selected = root.query.active_item.as_deref() == Some(ep.id);
                let mut row = div()
                    .id(SharedString::from(format!("nav-e10-{}", ep.id)))
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(px(14.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(SUB_SURFACE)))
                    .text_xs()
                    .text_color(if selected {
                        rgb(TEXT_PRIMARY)
                    } else {
                        rgb(TEXT_MUTED)
                    })
                    .truncate()
                    .child(SharedString::from(ep.title))
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.on_e10_item_select(ep_id.clone(), window, cx);
                    }));
                if selected {
                    row = row.bg(rgb(SUB_SURFACE));
                }
                nav = nav.child(row);
            }
        }
    } else {
        for cat in Category::ALL {
            let cat_items = items_in(cat);
            let expanded = root.query.expanded.contains(&cat);
            let arrow = if expanded { "▾" } else { "▸" };
            nav = nav.child(
                div()
                    .id(SharedString::from(format!("nav-cat-{}", cat.id())))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(SUB_SURFACE)))
                    .text_sm()
                    .child(SharedString::from(cat.title()))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .bg(rgb(SUB_SURFACE))
                                    .text_xs()
                                    .font_family("Consolas")
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(SharedString::from(format!("{}", cat_items.len()))),
                            )
                            .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(arrow)),
                    )
                    .on_click(cx.listener(move |root, _, _, cx| {
                        root.on_query_select_category(cat, cx);
                    })),
            );
            if expanded {
                for item in cat_items {
                    let item_id = item.id.to_string();
                    let selected = root.query.active_item.as_deref() == Some(item.id);
                    let mut row = div()
                        .id(SharedString::from(format!("nav-item-{}", item.id)))
                        .flex()
                        .flex_row()
                        .items_center()
                        .px(px(16.))
                        .py(px(5.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(SUB_SURFACE)))
                        .text_xs()
                        .text_color(if selected {
                            rgb(TEXT_PRIMARY)
                        } else {
                            rgb(TEXT_MUTED)
                        })
                        .truncate()
                        .child(SharedString::from(item.title))
                        .on_click(cx.listener(move |root, _, window, cx| {
                            root.on_query_item_select(item_id.clone(), window, cx);
                        }));
                    if selected {
                        row = row.bg(rgb(SUB_SURFACE));
                    }
                    nav = nav.child(row);
                }
            }
        }
    }

    let tenant_section = env
        .filter(|e| e.system_kind == e9_core::config::SystemKind::E10)
        .and_then(|e| {
            let tenants = root.e10_tenants_for_env(&e.id);
            if tenants.is_empty() {
                return None;
            }
            let mut pills = div().flex().flex_row().flex_wrap().gap(px(4.));
            for t in tenants {
                let env_id_t = e.id.clone();
                let emp_id = t.employee_id.clone();
                let t_key = t.tenant_key.clone();
                let t_name = t.tenant_name.clone();
                let is_cur = t.current;
                let mut pill = div()
                    .id(SharedString::from(format!("sidebar-tenant-{t_key}")))
                    .px(px(7.))
                    .py(px(2.))
                    .rounded(px(10.))
                    .border_1()
                    .cursor_pointer()
                    .text_xs()
                    .child(SharedString::from(t.tenant_name.clone()));
                if is_cur {
                    pill = pill
                        .bg(rgb(EMERALD_SOFT))
                        .border_color(rgb(EMERALD_BORDER))
                        .text_color(rgb(EMERALD_DARK));
                } else {
                    pill = pill
                        .bg(rgb(SURFACE_WHITE))
                        .border_color(rgb(BORDER_SUBTLE))
                        .text_color(rgb(TEXT_MUTED))
                        .hover(|s| {
                            s.border_color(rgb(BORDER_STRONG))
                                .text_color(rgb(TEXT_PRIMARY))
                        })
                        .on_click(cx.listener(move |root, _, _, cx| {
                            root.on_switch_e10_tenant(
                                env_id_t.clone(),
                                emp_id.clone(),
                                t_key.clone(),
                                t_name.clone(),
                                cx,
                            );
                        }));
                }
                pills = pills.child(pill);
            }
            Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child("E10 租户切换"),
                    )
                    .child(pills),
            )
        });

    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .w(px(252.))
        .h_full()
        .p(px(14.))
        .bg(rgb(SURFACE_WHITE))
        .border_r_1()
        .border_color(rgb(BORDER_SUBTLE))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(7.))
                .pb(px(10.))
                .border_b_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child("在线环境"))
                        .child(
                            div()
                                .text_xs()
                                .font_family("Consolas")
                                .text_color(rgb(TEXT_MUTED))
                                .truncate()
                                .child(SharedString::from(meta)),
                        ),
                )
                .child(online_pills)
                .children(tenant_section),
        )
        .child(nav)
        .child(
            div()
                .pt(px(10.))
                .border_t_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child({
                    let active_offline = env
                        .map(|e| e.id.clone())
                        .filter(|id| root.is_offline_snapshot(id));
                    if let Some(snap_id) = active_offline {
                        Button::new("sidebar-remove-offline")
                            .danger()
                            .w_full()
                            .compact()
                            .label("移除离线快照")
                            .on_click(cx.listener(move |root, _, _, cx| {
                                root.on_remove_offline_snapshot(snap_id.clone(), cx);
                            }))
                    } else {
                        Button::new("sidebar-logout")
                            .danger()
                            .w_full()
                            .compact()
                            .label("退出当前环境")
                            .loading(busy)
                            .on_click(cx.listener(|root, _, _, cx| root.on_logout(cx)))
                    }
                }),
        )
}
