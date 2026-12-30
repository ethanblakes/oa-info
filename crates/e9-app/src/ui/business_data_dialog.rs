//! 业务数据 AI 访问权限管理、5 秒倒计时免责声明确认框与 AI 单次调用审批弹窗。
//!
//! - 权限管理弹窗：展示三大业务数据分类（人员信息 / 流程监控与数据 / 建模列表与详情），默认全部关闭；
//! - 开启确认弹窗：手动开启或 AI 申请开启均须经醒目客户许可提醒、免责声明与 5 秒强制倒计时；
//! - 单次审批弹窗：未开启免询问时，AI 每次调用业务数据接口均弹出，仅同意后放行当次调用。

use e9_core::query::BusinessDataScope;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _};
use gpui_kit::prelude::*;
use gpui_kit::{div, px, rgb, Context, Div, SharedString};

use crate::app_state::RootView;
use crate::ui::overlay;

use crate::ui::theme::{
    BORDER_SUBTLE, CRIMSON_BORDER as DANGER_BORDER, CRIMSON_DARK as DANGER_TEXT,
    CRIMSON_DOT as DANGER_STRONG, CRIMSON_SOFT as DANGER_BG, OCHRE_BORDER as AMBER_BORDER,
    OCHRE_DARK as AMBER_TEXT, OCHRE_SOFT as AMBER_BG, SUB_SURFACE as SURFACE_SUB, TEXT_MUTED,
    TEXT_PRIMARY,
};

/// 渲染业务数据权限管理弹窗（`business_data_manager_open == true` 时）。
pub fn render_manager(root: &mut RootView, cx: &mut Context<RootView>) -> Option<Div> {
    if !root.business_data_manager_open {
        return None;
    }
    let perms = root.config.business_data;
    let any_enabled = perms.any_enabled();

    let mut scope_list = div().flex().flex_col().gap(px(10.));
    for scope in BusinessDataScope::ALL {
        let enabled = perms.is_enabled(scope);
        let row = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .p(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(if enabled {
                rgb(AMBER_BORDER)
            } else {
                rgb(BORDER_SUBTLE)
            })
            .bg(if enabled {
                rgb(AMBER_BG)
            } else {
                rgb(SURFACE_SUB)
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
                                        rgb(DANGER_BG)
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
                    Button::new(SharedString::from(format!("bd-disable-{}", scope.id())))
                        .outline()
                        .compact()
                        .label("关闭")
                        .on_click(cx.listener(move |root, _, _, cx| {
                            root.on_disable_business_data_scope(scope, cx);
                        }))
                } else {
                    Button::new(SharedString::from(format!("bd-enable-{}", scope.id())))
                        .danger()
                        .compact()
                        .label("开启免询问")
                        .on_click(cx.listener(move |root, _, _, cx| {
                            root.open_business_data_consent(scope, None, None, cx);
                        }))
                }),
            );
        scope_list = scope_list.child(row);
    }

    let panel = div()
        .w(px(560.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_lg()
                        .text_color(rgb(TEXT_PRIMARY))
                        .child("业务数据 AI 访问权限"),
                )
                .child(
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(10.))
                        .text_xs()
                        .bg(if any_enabled {
                            rgb(DANGER_BG)
                        } else {
                            rgb(SURFACE_SUB)
                        })
                        .text_color(if any_enabled {
                            rgb(DANGER_TEXT)
                        } else {
                            rgb(TEXT_MUTED)
                        })
                        .child(if any_enabled {
                            format!("已开放 {}/3 项", perms.enabled_count())
                        } else {
                            "全部受保护（按次询问）".to_string()
                        }),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(TEXT_MUTED))
                .child(
                    "涉及 OA 真实业务数据的接口默认关闭免询问：关闭状态下，AI 每次调用均会弹出审批提示，仅您点击同意后才返回当次数据；手动开启某项后（须经 5 秒免责声明确认），AI 可免询问直接访问该分类数据。",
                ),
        )
        .child(scope_list)
        .child(
            div()
                .flex()
                .flex_row()
                .justify_between()
                .items_center()
                .pt(px(4.))
                .child(if any_enabled {
                    div().child(
                        Button::new("bd-disable-all")
                            .outline()
                            .compact()
                            .label("一键全部关闭")
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.on_disable_all_business_data(cx);
                            })),
                    )
                } else {
                    div()
                })
                .child(
                    Button::new("bd-manager-close")
                        .primary()
                        .label("完成")
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.close_business_data_manager(cx);
                        })),
                ),
        );

    Some(overlay_wide(panel, cx))
}

/// 渲染「开启业务数据免询问权限」醒目警告 + 5 秒倒计时 + 免责声明弹窗。
pub fn render_consent(root: &mut RootView, cx: &mut Context<RootView>) -> Option<Div> {
    let state = root.business_data_consent.as_ref()?;
    let scope = state.scope;
    let countdown = state.countdown_secs;
    let ai_reason = state.ai_reason.clone();
    let can_confirm = countdown == 0;

    let mut panel = div()
        .w(px(560.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(rgb(DANGER_STRONG))
                        .text_xs()
                        .text_color(rgb(0xffffff))
                        .child("重要安全提示"),
                )
                .child(
                    div()
                        .text_lg()
                        .text_color(rgb(DANGER_TEXT))
                        .child(SharedString::from(format!(
                            "确认开启「{}」AI 免询问权限",
                            scope.title()
                        ))),
                ),
        );

    if let Some(reason) = ai_reason {
        panel = panel.child(
            div()
                .p(px(10.))
                .rounded(px(8.))
                .bg(rgb(AMBER_BG))
                .border_1()
                .border_color(rgb(AMBER_BORDER))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(AMBER_TEXT))
                        .child("来源：AI 智能体通过 MCP 发起权限开启申请（AI 无法自行开启，须由您本人确认）"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(SharedString::from(format!("申请说明：{reason}"))),
                ),
        );
    }

    panel = panel
        .child(
            div()
                .p(px(12.))
                .rounded(px(8.))
                .bg(rgb(AMBER_BG))
                .border_1()
                .border_color(rgb(AMBER_BORDER))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(AMBER_TEXT))
                        .child("客户授权合规提醒"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(SharedString::from(format!(
                            "开启「{}」后，AI 智能体将无需每次弹窗确认即可直接读取对应范围的 OA 真实业务数据（{}）。",
                            scope.title(),
                            scope.description()
                        ))),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(DANGER_TEXT))
                        .child("请务必确认：您已就客户业务数据用于 AI 处理事宜，提前征得客户的明确许可与授权。"),
                ),
        )
        .child(
            div()
                .p(px(12.))
                .rounded(px(8.))
                .bg(rgb(DANGER_BG))
                .border_1()
                .border_color(rgb(DANGER_BORDER))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(DANGER_TEXT))
                        .child("免责声明（请仔细阅读）"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(DANGER_TEXT))
                        .child(
                            "本软件（oa-info）仅作为本地辅助工具提供接口查询与协议桥接能力，不主动上传、存储或转发任何客户业务数据。若因未取得客户许可、接入第三方 AI 服务、操作不当或其他任何原因导致客户业务数据泄露、隐私合规风险或任何直接/间接损失，本软件及其开发者不承担任何法律及经济责任，全部后果与责任均由使用者自行承担。",
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(8.))
                .pt(px(4.))
                .child(
                    Button::new("bd-consent-cancel")
                        .outline()
                        .label("取消")
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.on_business_data_consent_cancel(cx);
                        })),
                )
                .child({
                    let mut btn = Button::new("bd-consent-confirm").label(if can_confirm {
                        "我已征得客户许可并同意免责声明，确认开启".to_string()
                    } else {
                        format!("请仔细阅读免责声明 ({countdown}s)")
                    });
                    if can_confirm {
                        btn = btn
                            .danger()
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.on_business_data_consent_confirm(cx);
                            }));
                    } else {
                        btn = btn.outline().disabled(true);
                    }
                    btn
                }),
        );

    Some(overlay_wide(panel, cx))
}

/// 渲染 AI 单次业务数据调用审批弹窗（未开启免询问时每次调用弹出）。
pub fn render_call_prompt(root: &mut RootView, cx: &mut Context<RootView>) -> Option<Div> {
    let prompt = root.business_data_call_prompt.as_ref()?;
    let scope = prompt.scope;
    let env_name = prompt.env_name.clone();
    let summary = prompt.summary.clone();
    let tool_name = prompt.tool_name.clone();
    let params_preview = prompt.params_preview.clone();

    let panel = div()
        .w(px(540.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(rgb(0xd97706))
                        .text_xs()
                        .text_color(rgb(0xffffff))
                        .child("AI 业务数据访问请求"),
                )
                .child(
                    div()
                        .text_lg()
                        .text_color(rgb(TEXT_PRIMARY))
                        .child("智能体想要访问 OA 业务数据，是否允许？"),
                ),
        )
        .child(
            div()
                .p(px(12.))
                .rounded(px(8.))
                .bg(rgb(SURFACE_SUB))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(kv_row("数据分类", scope.title()))
                .child(kv_row("目标环境", env_name))
                .child(kv_row("请求能力", format!("{summary}  [{tool_name}]")))
                .child(kv_row("请求参数", params_preview)),
        )
        .child(
            div()
                .p(px(10.))
                .rounded(px(8.))
                .bg(rgb(DANGER_BG))
                .border_1()
                .border_color(rgb(DANGER_BORDER))
                .text_xs()
                .text_color(rgb(DANGER_TEXT))
                .child(
                    "合规与免责提示：本次同意仅放行当次查询，不会开启常驻免询问权限。请确认已就客户业务数据用于 AI 处理征得客户许可；若发生业务数据泄露等后果，本软件及其开发者不承担任何责任，由使用者自行承担。",
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(8.))
                .pt(px(4.))
                .child(
                    Button::new("bd-call-deny")
                        .outline()
                        .label("拒绝")
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.on_business_data_call_decision(false, cx);
                        })),
                )
                .child(
                    Button::new("bd-call-allow")
                        .danger()
                        .label("仅允许本次调用")
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.on_business_data_call_decision(true, cx);
                        })),
                ),
        );

    Some(overlay_wide(panel, cx))
}

fn kv_row(label: &'static str, value: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(8.))
        .text_xs()
        .child(
            div()
                .w(px(70.))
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
                .child(value.into()),
        )
}

/// 宽面板遮罩层（复用 overlay 语义但允许 540-560px 宽度完整展示免责声明）。
fn overlay_wide(panel: Div, cx: &mut Context<RootView>) -> Div {
    let _ = overlay;
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .occlude()
        .bg(gpui_kit::hsla(0., 0., 0., 0.50))
        .flex()
        .items_center()
        .justify_center()
        .child(
            panel
                .bg(cx.theme().background)
                .border_1()
                .border_color(cx.theme().border)
                .rounded(px(12.))
                .p(px(24.))
                .flex()
                .flex_col()
                .gap(px(14.)),
        )
}
