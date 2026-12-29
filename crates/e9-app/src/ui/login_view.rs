//! 环境与登录中心（统一应用顶栏下方的双栏分屏）：
//! - 左侧栏：按归属客户分组的环境列表 + 唯一主操作「+ 新增环境」；
//! - 右侧画布：选中环境的已连接摘要（含归属客户与二开 SVN/Git 快捷信息）或登录表单，
//!   卡片头部自带「编辑」「删除」操作，无需跳转割裂的管理页。

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::*;
use gpui_kit::{div, img, px, rgb, Context, Div, SharedString};

use crate::app_state::RootView;
use crate::ui::{field, info_row};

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

/// 渲染环境与登录双栏视图。
pub fn render(root: &mut RootView, cx: &mut Context<RootView>) -> Div {
    let left = render_env_sidebar(root, cx);
    let right = render_detail_panel(root, cx);
    div()
        .size_full()
        .flex()
        .flex_row()
        .bg(rgb(CANVAS_BG))
        .text_color(rgb(TEXT_PRIMARY))
        .child(left)
        .child(right)
}

/// 左侧栏：精简标题 + 新增环境 + 按客户分组的环境列表。
fn render_env_sidebar(root: &mut RootView, cx: &mut Context<RootView>) -> Div {
    let header = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .pb(px(10.))
        .border_b_1()
        .border_color(rgb(BORDER_SUBTLE))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(div().text_sm().child("环境列表"))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .flex_shrink_0()
                        .child(
                            Button::new("login-import-snapshot")
                                .outline()
                                .compact()
                                .label("导入离线")
                                .on_click(cx.listener(|root, _, _, cx| {
                                    root.on_import_offline_snapshot(cx);
                                })),
                        )
                        .child(
                            Button::new("login-add-env")
                                .primary()
                                .compact()
                                .label("+ 新增")
                                .on_click(cx.listener(|root, _, window, cx| {
                                    root.open_env_editor(None, window, cx);
                                })),
                        ),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .child("按归属客户分组 · 启动自动恢复会话"),
        );

    let mut list = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .flex_1()
        .min_h(px(0.))
        .id("login-env-list")
        .overflow_y_scrollbar();

    if root.config.environments.is_empty() {
        list = list.child(
            div()
                .p(px(14.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .bg(rgb(CANVAS_BG))
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .child("尚未配置环境，点击右上角「+ 新增」开始。"),
        );
    } else if root.config.customers.is_empty() {
        let envs = root.config.environments.clone();
        for env in envs {
            list = list.child(render_env_card(root, &env, cx));
        }
    } else {
        // 按客户卡片分组渲染；未绑定或引用失效的环境归入「未归属客户」。
        let customers = root.config.customers.clone();
        let all_envs = root.config.environments.clone();
        let mut grouped_ids = std::collections::HashSet::new();

        for card in &customers {
            let group_envs: Vec<_> = all_envs
                .iter()
                .filter(|e| e.customer_id.as_deref() == Some(card.id.as_str()))
                .collect();
            if group_envs.is_empty() {
                continue;
            }
            list = list.child(group_header(&card.name, group_envs.len()));
            for env in group_envs {
                grouped_ids.insert(env.id.clone());
                list = list.child(render_env_card(root, env, cx));
            }
        }

        let ungrouped: Vec<_> = all_envs
            .iter()
            .filter(|e| !grouped_ids.contains(&e.id))
            .collect();
        if !ungrouped.is_empty() {
            list = list.child(group_header("未归属客户", ungrouped.len()));
            for env in ungrouped {
                list = list.child(render_env_card(root, env, cx));
            }
        }
    }

    if !root.offline_snapshots.is_empty() {
        let mut snaps: Vec<_> = root.offline_snapshots.values().cloned().collect();
        snaps.sort_by(|a, b| a.manifest.env_name.cmp(&b.manifest.env_name));
        list = list.child(group_header("离线快照（只读）", snaps.len()));
        for snap in snaps {
            list = list.child(render_offline_card(root, &snap, cx));
        }
    }

    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .w(px(308.))
        .h_full()
        .p(px(16.))
        .bg(rgb(SURFACE_WHITE))
        .border_r_1()
        .border_color(rgb(BORDER_SUBTLE))
        .child(header)
        .child(list)
}

fn group_header(title: &str, count: usize) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .pt(px(6.))
        .pb(px(2.))
        .px(px(2.))
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .truncate()
                .child(SharedString::from(title.to_string())),
        )
        .child(
            div()
                .px(px(5.))
                .py(px(1.))
                .rounded(px(4.))
                .bg(rgb(SUB_SURFACE))
                .text_xs()
                .font_family("Consolas")
                .text_color(rgb(TEXT_MUTED))
                .child(SharedString::from(count.to_string())),
        )
}

fn render_env_card(
    root: &RootView,
    env: &e9_core::config::Environment,
    cx: &mut Context<RootView>,
) -> gpui_kit::Stateful<Div> {
    let id = env.id.clone();
    let is_selected = root.active_env.as_deref() == Some(env.id.as_str());
    let is_connected = root.is_env_connected(&env.id);
    let is_degraded = root.is_env_degraded(&env.id);
    let is_busy = root.is_busy(&env.id);
    let account_name = root.account_for_env(&env.id).map(|a| a.username);

    let (dot_color, status_text, status_color) = if is_connected && is_degraded {
        (rgb(AMBER), "连接异常", rgb(AMBER_DARK))
    } else if is_connected {
        (rgb(EMERALD), "已连接", rgb(EMERALD_DARK))
    } else if is_busy {
        (rgb(0x3b82f6), "检测中", rgb(0x1d4ed8))
    } else {
        (rgb(0xa1a1aa), "未登录", rgb(TEXT_MUTED))
    };

    let sub_text = if let Some(user) = account_name {
        format!("{user} · {}", env.base_url)
    } else if !env.login_id.is_empty() {
        format!("{} · {}", env.login_id, env.base_url)
    } else {
        env.base_url.clone()
    };

    let mut card = div()
        .id(SharedString::from(format!("login-env-card-{id}")))
        .flex()
        .flex_col()
        .gap(px(5.))
        .px(px(12.))
        .py(px(10.))
        .rounded(px(8.))
        .border_1()
        .cursor_pointer()
        .hover(|s| s.border_color(rgb(BORDER_STRONG)))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.))
                        .min_w(px(0.))
                        .child(
                            div()
                                .size(px(7.))
                                .rounded(px(4.))
                                .bg(dot_color)
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .text_sm()
                                .truncate()
                                .child(SharedString::from(env.name.clone())),
                        )
                        .child(
                            div()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(rgb(SUB_SURFACE))
                                .text_xs()
                                .font_family("Consolas")
                                .text_color(rgb(TEXT_MUTED))
                                .flex_shrink_0()
                                .child(env.system_kind.as_str()),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .flex_shrink_0()
                        .text_color(status_color)
                        .child(status_text),
                ),
        )
        .child(
            div()
                .text_xs()
                .font_family("Consolas")
                .text_color(rgb(TEXT_MUTED))
                .truncate()
                .child(SharedString::from(sub_text)),
        )
        .on_click(cx.listener(move |root, _, _, cx| {
            root.on_select_login_env(id.clone(), cx);
        }));

    if is_selected {
        card = card
            .bg(rgb(CANVAS_BG))
            .border_color(if is_connected && is_degraded {
                rgb(AMBER)
            } else if is_connected {
                rgb(EMERALD)
            } else {
                rgb(TEXT_PRIMARY)
            });
    } else {
        card = card.bg(rgb(SURFACE_WHITE)).border_color(rgb(BORDER_SUBTLE));
    }
    card
}

fn render_offline_card(
    root: &RootView,
    snap: &e9_core::snapshot::OfflineSnapshot,
    cx: &mut Context<RootView>,
) -> gpui_kit::Stateful<Div> {
    let id = snap.env_id.clone();
    let is_selected = root.active_env.as_deref() == Some(snap.env_id.as_str());
    let sub_text = format!(
        "{} · 目录 {} · e-code {}",
        snap.manifest.exported_at_display,
        snap.manifest.cached_queries.len(),
        snap.manifest.ecode_files_count
    );

    let mut card = div()
        .id(SharedString::from(format!("login-offline-card-{id}")))
        .flex()
        .flex_col()
        .gap(px(5.))
        .px(px(12.))
        .py(px(10.))
        .rounded(px(8.))
        .border_1()
        .cursor_pointer()
        .hover(|s| s.border_color(rgb(BORDER_STRONG)))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.))
                        .min_w(px(0.))
                        .child(
                            div()
                                .size(px(7.))
                                .rounded(px(4.))
                                .bg(rgb(INDIGO))
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .text_sm()
                                .truncate()
                                .child(SharedString::from(snap.manifest.env_name.clone())),
                        )
                        .child(
                            div()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(rgb(SUB_SURFACE))
                                .text_xs()
                                .font_family("Consolas")
                                .text_color(rgb(TEXT_MUTED))
                                .flex_shrink_0()
                                .child(snap.manifest.system_kind.as_str()),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .flex_shrink_0()
                        .text_color(rgb(INDIGO_DARK))
                        .child("离线快照"),
                ),
        )
        .child(
            div()
                .text_xs()
                .font_family("Consolas")
                .text_color(rgb(TEXT_MUTED))
                .truncate()
                .child(SharedString::from(sub_text)),
        )
        .on_click(cx.listener(move |root, _, _, cx| {
            root.on_select_login_env(id.clone(), cx);
        }));

    if is_selected {
        card = card.bg(rgb(CANVAS_BG)).border_color(rgb(INDIGO));
    } else {
        card = card.bg(rgb(SURFACE_WHITE)).border_color(rgb(BORDER_SUBTLE));
    }
    card
}

/// 右侧画布：已登录摘要卡 或 登录表单卡（含编辑/删除与归属客户代码仓信息）。
fn render_detail_panel(root: &mut RootView, cx: &mut Context<RootView>) -> Div {
    // 右侧选中离线快照：展示离线快照摘要卡
    if let Some(snap) = root
        .active_env
        .as_deref()
        .and_then(|id| root.offline_snapshots.get(id))
        .cloned()
    {
        let snap_id_enter = snap.env_id.clone();
        let snap_id_remove = snap.env_id.clone();
        let mut info_body = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(24.))
            .py(px(20.))
            .child(info_row(
                "系统类型",
                snap.manifest.system_kind.as_str(),
                cx,
            ))
            .child(info_row(
                "导出时间",
                snap.manifest.exported_at_display.clone(),
                cx,
            ))
            .child(info_row(
                "采集内容",
                format!(
                    "基础目录 {} 项 · e-code {} 个 · 深度流程 {} 条",
                    snap.manifest.cached_queries.len(),
                    snap.manifest.ecode_files_count,
                    snap.manifest.cached_workflows.len()
                ),
                cx,
            ))
            .child(info_row(
                "MCP 状态",
                "已挂载（Agent 可离线直接查询）",
                cx,
            ))
            .child(info_row(
                "快照文件",
                snap.file_path.display().to_string(),
                cx,
            ));
        if let Some(tn) = snap.manifest.tenant_name.as_deref() {
            info_body = info_body.child(info_row("所属租户", tn.to_string(), cx));
        }

        let card = div()
            .flex()
            .flex_col()
            .w(px(520.))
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
                    .gap(px(10.))
                    .px(px(24.))
                    .py(px(18.))
                    .border_b_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .min_w(px(0.))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(div().text_lg().child(SharedString::from(
                                        snap.manifest.env_name.clone(),
                                    )))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(5.))
                                            .px(px(8.))
                                            .py(px(2.))
                                            .rounded(px(10.))
                                            .bg(rgb(INDIGO_SOFT))
                                            .border_1()
                                            .border_color(rgb(INDIGO_BORDER))
                                            .child(div().size(px(6.)).rounded(px(3.)).bg(rgb(INDIGO)))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(INDIGO_DARK))
                                                    .child("离线快照"),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_family("Consolas")
                                    .text_color(rgb(TEXT_MUTED))
                                    .truncate()
                                    .child(SharedString::from(snap.manifest.base_url.clone())),
                            ),
                    ),
            )
            .child(info_body)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(24.))
                    .py(px(14.))
                    .bg(rgb(CANVAS_BG))
                    .border_t_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        Button::new("remove-offline-snap")
                            .danger()
                            .compact()
                            .label("移除快照")
                            .on_click(cx.listener(move |root, _, _, cx| {
                                root.on_remove_offline_snapshot(snap_id_remove.clone(), cx);
                            })),
                    )
                    .child(
                        Button::new("enter-offline-workbench")
                            .primary()
                            .label("进入只读工作台 →")
                            .on_click(cx.listener(move |root, _, _, cx| {
                                root.on_enter_workbench(snap_id_enter.clone(), cx);
                            })),
                    ),
            );
        return centered(card, cx);
    }

    let active_env = root.active_env_clone();
    let Some(env) = active_env else {
        return centered(
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .w(px(460.))
                .p(px(32.))
                .rounded(px(12.))
                .bg(rgb(SURFACE_WHITE))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(div().text_xl().child("欢迎使用 OA 信息采集"))
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(TEXT_MUTED))
                                .child(
                                    "支持多环境同时在线、自动定时保活、按客户归类与关联二开 SVN/Git 代码仓，\
                                     并通过内置 MCP 服务向 AI Agent 提供只读系统查询能力。",
                                ),
                        ),
                )
                .child(
                    Button::new("create-env")
                        .primary()
                        .label("+ 新增第一个环境")
                        .on_click(cx.listener(|root, _, window, cx| {
                            root.open_env_editor(None, window, cx);
                        })),
                ),
            cx,
        );
    };

    let customer = root.customer_for_env(&env).cloned();
    let env_for_edit = env.clone();
    let env_id_delete = env.id.clone();

    let header_actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .child(
            Button::new("detail-edit-env")
                .ghost()
                .compact()
                .label("编辑")
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.open_env_editor(Some(env_for_edit.clone()), window, cx);
                })),
        )
        .child(
            Button::new("detail-delete-env")
                .ghost()
                .compact()
                .label("删除")
                .on_click(cx.listener(move |root, _, _, cx| {
                    root.on_delete_request(env_id_delete.clone(), cx);
                })),
        );

    // 已登录：已连接摘要卡片
    let connected_account = root.account_for_env(&env.id);
    if let Some(account) = connected_account {
        let env_id_enter = env.id.clone();
        let env_id_logout = env.id.clone();
        let env_id_export = env.id.clone();
        let busy = root.is_busy(&env.id);
        let degraded_reason = root.env_degraded_reason(&env.id);

        let mut info_body = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(24.))
            .py(px(20.))
            .children(degraded_reason.as_ref().map(|reason| {
                Alert::warning(
                    "detail-degraded-alert",
                    format!("连接异常（{reason}），服务器重启恢复后将自动重连。"),
                )
                .banner()
            }))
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
                            .id(SharedString::from(format!("detail-tenant-{t_key}")))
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
            }))
            .child(info_row(
                "MCP 状态",
                if degraded_reason.is_some() {
                    "连接异常（恢复后自动同步）"
                } else {
                    "已同步（Agent 可直接查询）"
                },
                cx,
            ));

        if let Some(card) = customer {
            info_body = info_body.child(
                div()
                    .mt(px(4.))
                    .pt(px(12.))
                    .border_t_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(info_row("归属客户", card.name.clone(), cx))
                    .children((!card.svn_url.is_empty()).then(|| {
                        let svn = card.svn_url.clone();
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .min_w(px(0.))
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(info_row("二开 SVN", card.svn_url.clone(), cx)),
                            )
                            .child(
                                div().flex_shrink_0().child(
                                    Button::new("detail-copy-svn")
                                        .outline()
                                        .compact()
                                        .label("复制")
                                        .on_click(cx.listener(move |root, _, _, cx| {
                                            root.on_copy_customer_text(svn.clone(), "SVN 地址", cx);
                                        })),
                                ),
                            )
                    }))
                    .children((!card.git_url.is_empty()).then(|| {
                        let git = card.git_url.clone();
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .min_w(px(0.))
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(info_row("Git 地址", card.git_url.clone(), cx)),
                            )
                            .child(
                                div().flex_shrink_0().child(
                                    Button::new("detail-copy-git")
                                        .outline()
                                        .compact()
                                        .label("复制")
                                        .on_click(cx.listener(move |root, _, _, cx| {
                                            root.on_copy_customer_text(git.clone(), "Git 地址", cx);
                                        })),
                                ),
                            )
                    })),
            );
        }

        let card = div()
            .flex()
            .flex_col()
            .w(px(500.))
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
                    .gap(px(10.))
                    .px(px(24.))
                    .py(px(18.))
                    .border_b_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .min_w(px(0.))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(div().text_lg().child(SharedString::from(env.name.clone())))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(5.))
                                            .px(px(8.))
                                            .py(px(2.))
                                            .rounded(px(10.))
                                            .bg(if degraded_reason.is_some() {
                                                rgb(AMBER_SOFT)
                                            } else {
                                                rgb(EMERALD_SOFT)
                                            })
                                            .border_1()
                                            .border_color(if degraded_reason.is_some() {
                                                rgb(AMBER_BORDER)
                                            } else {
                                                rgb(EMERALD_BORDER)
                                            })
                                            .child(div().size(px(6.)).rounded(px(3.)).bg(
                                                if degraded_reason.is_some() {
                                                    rgb(AMBER)
                                                } else {
                                                    rgb(EMERALD)
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(if degraded_reason.is_some() {
                                                        rgb(AMBER_DARK)
                                                    } else {
                                                        rgb(EMERALD_DARK)
                                                    })
                                                    .child(if degraded_reason.is_some() {
                                                        "连接异常"
                                                    } else {
                                                        "已连接"
                                                    }),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_family("Consolas")
                                    .text_color(rgb(TEXT_MUTED))
                                    .truncate()
                                    .child(SharedString::from(env.base_url.clone())),
                            ),
                    )
                    .child(header_actions),
            )
            .child(info_body)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(24.))
                    .py(px(14.))
                    .bg(rgb(CANVAS_BG))
                    .border_t_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        Button::new("logout-this-env")
                            .danger()
                            .compact()
                            .label("退出该环境")
                            .loading(busy)
                            .on_click(cx.listener(move |root, _, _, cx| {
                                root.on_logout_env(env_id_logout.clone(), cx);
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                Button::new("export-offline-snap-detail")
                                    .outline()
                                    .compact()
                                    .label("导出离线包")
                                    .on_click(cx.listener(move |root, _, window, cx| {
                                        root.open_snapshot_export(
                                            env_id_export.clone(),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("enter-workbench")
                                    .primary()
                                    .label("进入工作台 →")
                                    .on_click(cx.listener(move |root, _, _, cx| {
                                        root.on_enter_workbench(env_id_enter.clone(), cx);
                                    })),
                            ),
                    ),
            );
        return centered(card, cx);
    }

    // 未登录：登录表单卡片
    let busy = root.active_busy();
    let form = &root.login_form;
    let has_captcha = form.has_captcha;
    let captcha = form.captcha.clone();
    let error = form.error.clone();
    let notice = form.notice.clone();
    let status = form.status.clone();
    let failures = form.failures;
    let cooldown = form.cooldown_secs;
    let plaintext_warning = form.plaintext_warning;
    let keyring_banner = root.keyring_banner;
    let config_notice = root.config_notice.clone();

    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .px(px(24.))
        .py(px(20.));

    if let Some(config_notice) = config_notice {
        body = body.child(Alert::warning("config-notice", config_notice).banner());
    }
    if keyring_banner {
        body = body.child(
            Alert::warning(
                "keyring-banner",
                "系统钥匙串不可用，凭证仅保存在内存，重启后需重新登录。",
            )
            .banner(),
        );
    }
    if plaintext_warning {
        body = body.child(
            Alert::warning(
                "plaintext-banner",
                "该服务器为 HTTP 且未启用登录加密，密码将明文传输，可能被窃听。建议改用 HTTPS。",
            )
            .banner(),
        );
    }
    if let Some(notice) = notice {
        body = body.child(Alert::info("login-notice", notice).banner());
    }
    if let Some(error) = error {
        body = body.child(Alert::error("login-error", error).banner());
        if failures > 0 {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(SharedString::from(format!(
                        "本地已连续失败 {failures} 次（累计 5 次将暂停 10 分钟，防止账号锁定）"
                    ))),
            );
        }
    }
    if let Some(secs) = cooldown {
        body = body.child(
            Alert::warning(
                "cooldown",
                format!(
                    "登录已暂停，请 {} 分 {:02} 秒后再试。",
                    secs / 60,
                    secs % 60
                ),
            )
            .banner(),
        );
    }

    body = body
        .child(field("账号", Input::new(&form.account), cx))
        .child(field("密码", Input::new(&form.password), cx));

    if has_captcha {
        let image_area = match captcha {
            Some(render) => div()
                .id("captcha-image")
                .cursor_pointer()
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .overflow_hidden()
                .on_click(cx.listener(|root, _, _, cx| root.on_refresh_captcha(cx)))
                .child(img(render)),
            None => div()
                .id("captcha-placeholder")
                .cursor_pointer()
                .h(px(40.))
                .flex()
                .items_center()
                .text_sm()
                .text_color(rgb(TEXT_MUTED))
                .on_click(cx.listener(|root, _, _, cx| root.on_refresh_captcha(cx)))
                .child("验证码加载中…点击刷新"),
        };
        body = body
            .child(field("验证码", Input::new(&form.code), cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .child(image_area)
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child("看不清？点击图片刷新"),
                    ),
            );
    }

    if let Some(status) = status {
        body = body.child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(status));
    }

    let mut title_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(div().text_lg().child(SharedString::from(env.name.clone())));
    if let Some(card) = customer {
        title_row = title_row.child(
            div()
                .px(px(7.))
                .py(px(2.))
                .rounded(px(6.))
                .bg(rgb(SUB_SURFACE))
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .child(SharedString::from(card.name)),
        );
    }

    let card = div()
        .flex()
        .flex_col()
        .w(px(480.))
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
                .gap(px(10.))
                .px(px(24.))
                .py(px(18.))
                .border_b_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .min_w(px(0.))
                        .child(title_row)
                        .child(
                            div()
                                .text_xs()
                                .font_family("Consolas")
                                .text_color(rgb(TEXT_MUTED))
                                .truncate()
                                .child(SharedString::from(env.base_url.clone())),
                        ),
                )
                .child(header_actions),
        )
        .child(body)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(24.))
                .py(px(14.))
                .bg(rgb(CANVAS_BG))
                .border_t_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("凭证仅保存于系统钥匙串"),
                )
                .child(
                    Button::new("login")
                        .primary()
                        .label("登 录")
                        .loading(busy)
                        .on_click(cx.listener(|root, _, _, cx| root.on_login_clicked(cx))),
                ),
        );

    centered(card, cx)
}

/// 居中容器。
fn centered(column: Div, _cx: &mut Context<RootView>) -> Div {
    div()
        .flex_1()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .p(px(32.))
        .child(column)
}
