//! 统一「设置中心」一级视图：左侧分类导航 + 右侧卡片化配置区。
//!
//! 将原先散落在右上角与工作台卡片中的各类开关和配置收拢为三大分类：
//! 1. AI 与 MCP 权限（MCP 服务地址、写入权限、业务数据免询问权限）
//! 2. 连接与登录辅助（全局会话保活、验证码 AI 识图）
//! 3. 系统与更新（版本检测/升级、本地安全与配置存储说明）

use e9_core::config::config_path;
use e9_core::query::BusinessDataScope;
use e9_core::updater::CURRENT_VERSION;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::prelude::*;
use gpui_kit::{div, px, rgb, Context, Div, SharedString};

use crate::app_state::{RootView, SettingsTab};
use crate::ui::theme::{
    ACTIVE_SURFACE, BORDER_SUBTLE, CANVAS_BG, CRIMSON_BORDER as DANGER_BORDER,
    CRIMSON_DARK as DANGER_TEXT, CRIMSON_DOT as DANGER_DOT, CRIMSON_SOFT as DANGER_BG,
    OCHRE_BORDER as AMBER_BORDER, OCHRE_DARK as AMBER_DARK, OCHRE_SOFT as AMBER_SOFT,
    SAGE_BORDER as EMERALD_BORDER, SAGE_DARK as EMERALD_DARK, SAGE_DOT as EMERALD,
    SAGE_SOFT as EMERALD_SOFT, SHELL_BG, SUB_SURFACE, SURFACE_WHITE, TEXT_MUTED, TEXT_PRIMARY,
};

/// 渲染设置中心主视图。
pub fn render(root: &mut RootView, cx: &mut Context<RootView>) -> Div {
    let active_tab = root.settings_tab;
    let bd_count = root.config.business_data.enabled_count();
    let has_new_ver = root
        .available_update
        .as_ref()
        .is_some_and(|u| u.has_update);

    let sidebar = div()
        .w(px(220.))
        .flex_shrink_0()
        .h_full()
        .bg(rgb(SHELL_BG))
        .border_r_1()
        .border_color(rgb(BORDER_SUBTLE))
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .px(px(10.))
                .pb(px(6.))
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .child("设置分类"),
        )
        .child(
            sidebar_item(
                "settings-nav-mcp",
                "AI 与 MCP 权限",
                "接口接入、写入与业务数据",
                active_tab == SettingsTab::McpAndSecurity,
                if bd_count > 0 {
                    Some((format!("{bd_count}/3 开"), DANGER_BG, DANGER_TEXT))
                } else {
                    None
                },
            )
            .on_click(cx.listener(|root, _, _, cx| {
                root.on_select_settings_tab(SettingsTab::McpAndSecurity, cx);
            })),
        )
        .child(
            sidebar_item(
                "settings-nav-conn",
                "连接与登录辅助",
                "会话保活与验证码识图",
                active_tab == SettingsTab::ConnectionAndLogin,
                None,
            )
            .on_click(cx.listener(|root, _, _, cx| {
                root.on_select_settings_tab(SettingsTab::ConnectionAndLogin, cx);
            })),
        )
        .child(
            sidebar_item(
                "settings-nav-about",
                "系统与更新",
                "版本升级与本地安全",
                active_tab == SettingsTab::AboutAndUpdate,
                if has_new_ver {
                    Some(("有更新".to_string(), AMBER_SOFT, AMBER_DARK))
                } else {
                    None
                },
            )
            .on_click(cx.listener(|root, _, _, cx| {
                root.on_select_settings_tab(SettingsTab::AboutAndUpdate, cx);
            })),
        );

    let content = match active_tab {
        SettingsTab::McpAndSecurity => render_mcp_and_security(root, cx),
        SettingsTab::ConnectionAndLogin => render_connection_and_login(root, cx),
        SettingsTab::AboutAndUpdate => render_about_and_update(root, cx),
    };

    div()
        .size_full()
        .flex()
        .flex_row()
        .bg(rgb(CANVAS_BG))
        .child(sidebar)
        .child(
            div()
                .id("settings-scroll-body")
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .overflow_y_scroll()
                .p(px(24.))
                .child(div().max_w(px(780.)).flex().flex_col().gap(px(16.)).child(content)),
        )
}

/// 分类一：AI 与 MCP 权限。
fn render_mcp_and_security(root: &mut RootView, cx: &mut Context<RootView>) -> Div {
    let mcp_running = root.mcp_info.running;
    let connected_count = root.connected_env_count();
    let copied = root.mcp_toast.is_some();
    let write_enabled = root.config.mcp_write_enabled;
    let log_read_enabled = root.config.mcp_log_read_enabled;
    let perms = root.config.business_data;
    let any_bd = perms.any_enabled();

    // 1) MCP 服务状态卡片
    let mcp_card = section_card(
        "本地 MCP 服务",
        "仅监听本机回环地址 127.0.0.1，供 Cursor / Claude / Antigravity 等 AI 智能体通过 Streamable HTTP 接入。",
    )
    .child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .p(px(12.))
            .rounded(px(8.))
            .bg(rgb(SUB_SURFACE))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .min_w(px(0.))
                    .flex_1()
                    .child(
                        div()
                            .size(px(8.))
                            .rounded(px(4.))
                            .bg(if mcp_running {
                                rgb(EMERALD)
                            } else {
                                rgb(DANGER_DOT)
                            }),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_family("Consolas")
                            .text_color(rgb(TEXT_PRIMARY))
                            .truncate()
                            .child(SharedString::from(if mcp_running {
                                format!("{}  （当前 {connected_count} 个在线环境）", root.mcp_info.url)
                            } else {
                                root.mcp_info
                                    .error
                                    .clone()
                                    .unwrap_or_else(|| "MCP 服务未运行".to_string())
                            })),
                    ),
            )
            .child(
                Button::new("settings-copy-mcp")
                    .outline()
                    .compact()
                    .label(if copied { "已复制 ✓" } else { "复制地址" })
                    .on_click(cx.listener(|root, _, _, cx| root.on_copy_mcp_url(cx))),
            ),
    );

    // 2) MCP 写入权限卡片
    let write_card = section_card(
        "MCP 写入权限",
        "控制 AI 智能体是否可以修改 E9 配置（注册自定义 Action、挂载/启停节点附加操作、保存流程表单布局 JS）。",
    )
    .child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .p(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(if write_enabled {
                rgb(AMBER_BORDER)
            } else {
                rgb(BORDER_SUBTLE)
            })
            .bg(if write_enabled {
                rgb(AMBER_SOFT)
            } else {
                rgb(SUB_SURFACE)
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_sm()
                            .text_color(if write_enabled {
                                rgb(AMBER_DARK)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .child(if write_enabled {
                                "已开启写入权限"
                            } else {
                                "已锁定为只读模式"
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(if write_enabled {
                                "AI 可执行 Action 注册/挂载/启停与流程表单 JS 保存；如需严格只读请随时关闭。"
                            } else {
                                "当前禁止所有 MCP 写入类工具调用，仅允许只读查询。"
                            }),
                    ),
            )
            .child(
                div().flex_shrink_0().child(
                    Button::new("settings-toggle-mcp-write")
                        .outline()
                        .compact()
                        .label(if write_enabled { "切回只读" } else { "开启写入" })
                        .on_click(cx.listener(|root, _, _, cx| root.on_toggle_mcp_write(cx))),
                ),
            ),
    );

    // 3) 业务数据 AI 访问权限卡片
    let mut bd_rows = div().flex().flex_col().gap(px(10.));
    for scope in BusinessDataScope::ALL {
        let enabled = perms.is_enabled(scope);
        bd_rows = bd_rows.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .p(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(if enabled {
                    rgb(DANGER_BORDER)
                } else {
                    rgb(BORDER_SUBTLE)
                })
                .bg(if enabled {
                    rgb(DANGER_BG)
                } else {
                    rgb(SUB_SURFACE)
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(scope.title()),
                                )
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .text_xs()
                                        .bg(if enabled {
                                            rgb(0xfee2e2)
                                        } else {
                                            rgb(0xe4e4e7)
                                        })
                                        .text_color(if enabled {
                                            rgb(DANGER_TEXT)
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .child(if enabled {
                                            "已开启 · 免询问"
                                        } else {
                                            "默认关闭 · 按次询问"
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(scope.description()),
                        ),
                )
                .child(
                    div().flex_shrink_0().child(if enabled {
                        Button::new(SharedString::from(format!("settings-bd-off-{}", scope.id())))
                            .outline()
                            .compact()
                            .label("关闭")
                            .on_click(cx.listener(move |root, _, _, cx| {
                                root.on_disable_business_data_scope(scope, cx);
                            }))
                    } else {
                        Button::new(SharedString::from(format!("settings-bd-on-{}", scope.id())))
                            .danger()
                            .compact()
                            .label("开启免询问")
                            .on_click(cx.listener(move |root, _, _, cx| {
                                root.open_business_data_consent(scope, None, None, cx);
                            }))
                    }),
                ),
        );
    }

    let mut bd_card = section_card(
        "业务数据 AI 访问权限",
        "涉及客户真实业务数据的接口默认关闭免询问：关闭状态下，AI 每次调用均会弹出审批提示，同意后仅放行当次；开启某项免询问须经 5 秒倒计时与免责声明确认。",
    )
    .child(bd_rows);

    if any_bd {
        bd_card = bd_card.child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .pt(px(2.))
                .child(
                    Button::new("settings-bd-disable-all")
                        .outline()
                        .compact()
                        .label("一键全部关闭")
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.on_disable_all_business_data(cx);
                        })),
                ),
        );
    }

    // 2.5) E9 二开/系统日志读取权限卡片
    let log_read_card = section_card(
        "E9 二开与系统日志读取权限",
        "单独控制 AI 智能体是否允许通过 MCP 探测、查看和检索 E9 服务器上的 /log/ 与 /weaver/ 日志文件（仅支持 E9，需系统管理员登录态）。",
    )
    .child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .p(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(if log_read_enabled {
                rgb(AMBER_BORDER)
            } else {
                rgb(BORDER_SUBTLE)
            })
            .bg(if log_read_enabled {
                rgb(AMBER_SOFT)
            } else {
                rgb(SUB_SURFACE)
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_sm()
                            .text_color(if log_read_enabled {
                                rgb(AMBER_DARK)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .child(if log_read_enabled {
                                "已允许读取 E9 二开日志"
                            } else {
                                "已关闭（默认禁止读取日志）"
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(if log_read_enabled {
                                "AI 可调用 e9_log 读取与检索 /log/ 和 /weaver/ 日志（支持历史日期自动归档探测）；日志可能含接口报文等敏感信息，请按需开启。"
                            } else {
                                "当前禁止 AI 读取任何 E9 服务器日志文件；排查线上二开报错时可在此随时开启。"
                            }),
                    ),
            )
            .child(
                div().flex_shrink_0().child(
                    Button::new("settings-toggle-mcp-log-read")
                        .outline()
                        .compact()
                        .label(if log_read_enabled { "关闭日志读取" } else { "允许读取日志" })
                        .on_click(cx.listener(|root, _, _, cx| root.on_toggle_mcp_log_read(cx))),
                ),
            ),
    );

    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(mcp_card)
        .child(bd_card)
        .child(log_read_card)
        .child(write_card)
}

/// 分类二：连接与登录辅助。
fn render_connection_and_login(root: &mut RootView, cx: &mut Context<RootView>) -> Div {
    let keepalive = &root.config.keepalive;
    let ka_enabled = keepalive.enabled;
    let ka_badge = root.keepalive_badge_label();

    let ka_card = section_card(
        "全局会话保活",
        "定时向所有已登录 OA 环境发起轻量只读校验以续期 Cookie；检测到登录失效时发送系统通知提醒。",
    )
    .child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .p(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(if ka_enabled {
                rgb(EMERALD_BORDER)
            } else {
                rgb(BORDER_SUBTLE)
            })
            .bg(if ka_enabled {
                rgb(EMERALD_SOFT)
            } else {
                rgb(SUB_SURFACE)
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .size(px(8.))
                                    .rounded(px(4.))
                                    .bg(if ka_enabled {
                                        rgb(EMERALD)
                                    } else {
                                        rgb(0xa1a1aa)
                                    }),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(if ka_enabled {
                                        rgb(EMERALD_DARK)
                                    } else {
                                        rgb(TEXT_PRIMARY)
                                    })
                                    .child(SharedString::from(format!("当前状态：{ka_badge}"))),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child("支持 0.5 ~ 60 分钟自定义间隔，偶发网络抖动不会误清登录态。"),
                    ),
            )
            .child(
                Button::new("settings-edit-keepalive")
                    .outline()
                    .compact()
                    .label("配置保活")
                    .on_click(cx.listener(|root, _, window, cx| {
                        root.open_keepalive_editor(window, cx);
                    })),
            ),
    );

    let ai = &root.config.captcha_ai;
    let ai_enabled = ai.enabled;
    let ai_summary = if ai.model.trim().is_empty() {
        "尚未配置视觉模型与接口地址".to_string()
    } else {
        format!("模型：{}  ·  接口：{}", ai.model, ai.base_url)
    };

    let captcha_card = section_card(
        "验证码 AI 自动识图",
        "登录遇到图形验证码时调用 OpenAI 兼容多模态模型自动填充验证码框（仅填充，绝不自动提交登录以防误识别锁号）。",
    )
    .child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .p(px(12.))
            .rounded(px(8.))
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
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .size(px(8.))
                                    .rounded(px(4.))
                                    .bg(if ai_enabled {
                                        rgb(EMERALD)
                                    } else {
                                        rgb(0xa1a1aa)
                                    }),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(if ai_enabled {
                                        rgb(EMERALD_DARK)
                                    } else {
                                        rgb(TEXT_PRIMARY)
                                    })
                                    .child(if ai_enabled {
                                        "已开启验证码 AI 识图"
                                    } else {
                                        "未开启验证码 AI 识图"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_family("Consolas")
                            .text_color(rgb(TEXT_MUTED))
                            .truncate()
                            .child(SharedString::from(ai_summary)),
                    ),
            )
            .child(
                Button::new("settings-edit-captcha-ai")
                    .outline()
                    .compact()
                    .label("配置识图")
                    .on_click(cx.listener(|root, _, window, cx| {
                        root.open_captcha_ai_editor(window, cx);
                    })),
            ),
    );

    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(ka_card)
        .child(captcha_card)
}

/// 分类三：系统与更新。
fn render_about_and_update(root: &mut RootView, cx: &mut Context<RootView>) -> Div {
    let upd = root.available_update.as_ref().filter(|u| u.has_update);
    let has_new = upd.is_some();
    let ver_desc = match upd {
        Some(u) => format!("当前 v{CURRENT_VERSION} · 发现新版本 v{}", u.latest_version),
        None => format!("当前版本 v{CURRENT_VERSION}（已是最新或尚未检测）"),
    };

    let update_card = section_card(
        "版本与更新",
        "检查官方发布的新版本并一键下载更新。",
    )
    .child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .p(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(if has_new {
                rgb(AMBER_BORDER)
            } else {
                rgb(BORDER_SUBTLE)
            })
            .bg(if has_new {
                rgb(AMBER_SOFT)
            } else {
                rgb(SUB_SURFACE)
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_sm()
                            .text_color(if has_new {
                                rgb(AMBER_DARK)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .child(SharedString::from(ver_desc)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .truncate()
                            .child("更新渠道：官方在线更新服务（自动校验 SHA-256）"),
                    ),
            )
            .child(
                Button::new("settings-open-update")
                    .outline()
                    .compact()
                    .label(if has_new { "查看更新" } else { "检查更新" })
                    .on_click(cx.listener(|root, _, window, cx| {
                        root.open_update_dialog(window, cx);
                    })),
            ),
    );

    let cfg_path_str = config_path().to_string_lossy().into_owned();
    let cache_dir_str = e9_core::config::cache_root_dir()
        .to_string_lossy()
        .into_owned();
    let cache_size_str = e9_core::config::format_bytes(root.cache_usage_bytes);
    let keyring_ok = !root.keyring_banner;
    let security_card = section_card(
        "本地存储与安全机制",
        "所有密码、Cookie 与 API Key 均由操作系统钥匙串加密保存，不写入明文配置文件。",
    )
    .child(
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(8.))
            .bg(rgb(SUB_SURFACE))
            .child(meta_line("配置文件路径", cfg_path_str))
            .child(meta_line("本地缓存目录", format!("{cache_dir_str}（当前 {cache_size_str}）")))
            .child(meta_line(
                "系统钥匙串状态",
                if keyring_ok {
                    "正常（持久化加密存储）".to_string()
                } else {
                    "降级为仅内存存储（退出后不保留凭证）".to_string()
                },
            ))
            .child(meta_line(
                "后台保活方式",
                "点击关闭按钮自动缩入系统托盘持续保活，右键托盘图标可退出应用。".to_string(),
            )),
    )
    .child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(root.cache_toast.clone().unwrap_or_else(|| {
                        SharedString::from(
                            "可清理 Git 裸仓缓存与 E9 日志缓存（不影响已保存配置与凭证）。",
                        )
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        Button::new("settings-refresh-cache")
                            .outline()
                            .compact()
                            .label("刷新占用")
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.refresh_cache_usage(cx);
                            })),
                    )
                    .child(
                        Button::new("settings-clear-cache")
                            .outline()
                            .compact()
                            .label("清理缓存")
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.clear_local_cache(cx);
                            })),
                    ),
            ),
    );

    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(update_card)
        .child(security_card)
}

fn section_card(title: &'static str, subtitle: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .p(px(18.))
        .rounded(px(10.))
        .bg(rgb(SURFACE_WHITE))
        .border_1()
        .border_color(rgb(BORDER_SUBTLE))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(div().text_sm().text_color(rgb(TEXT_PRIMARY)).child(title))
                .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(subtitle)),
        )
}

fn meta_line(label: &'static str, value: String) -> Div {
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(10.))
        .text_xs()
        .child(
            div()
                .w(px(100.))
                .flex_shrink_0()
                .text_color(rgb(TEXT_MUTED))
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .font_family("Consolas")
                .text_color(rgb(TEXT_PRIMARY))
                .child(SharedString::from(value)),
        )
}

fn sidebar_item(
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    active: bool,
    badge: Option<(String, u32, u32)>,
) -> gpui_kit::Stateful<Div> {
    let mut item = div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(2.))
        .px(px(10.))
        .py(px(9.))
        .rounded(px(7.))
        .cursor_pointer()
        .bg(if active {
            rgb(ACTIVE_SURFACE)
        } else {
            rgb(SHELL_BG)
        })
        .hover(|s| s.bg(rgb(SUB_SURFACE)));

    let mut header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(6.))
        .child(
            div()
                .text_sm()
                .text_color(rgb(TEXT_PRIMARY))
                .child(title),
        );

    if let Some((text, bg_col, fg_col)) = badge {
        header = header.child(
            div()
                .px(px(6.))
                .py(px(1.))
                .rounded(px(8.))
                .bg(rgb(bg_col))
                .text_xs()
                .text_color(rgb(fg_col))
                .child(SharedString::from(text)),
        );
    }

    item = item.child(header).child(
        div()
            .text_xs()
            .text_color(rgb(TEXT_MUTED))
            .child(subtitle),
    );
    item
}
