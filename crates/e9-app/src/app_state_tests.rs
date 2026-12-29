//! app_state 纯逻辑 helper 单测（TASK-04）。
//!
//! 覆盖 decode_captcha（RGBA→BGRA）、ceil_secs、hex_display、parse_fingerprint、
//! build_session。不创建 GPUI Window/App——这些 helper 均为纯数据变换。
//! CR-001 桥接守卫（run_env_core_inner）依赖 GPUI Context 运行时，无法纯单测，
//! 归 E2E 人工回归（见 04-e2e/test-report.md）。

use super::*;

fn png_bytes(rgba: [u8; 4]) -> Vec<u8> {
    let mut img = image::RgbaImage::new(1, 1);
    img.put_pixel(0, 0, image::Rgba(rgba));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

#[test]
fn decode_captcha_swaps_rgba_to_bgra() {
    // 纯红像素：RGBA [255,0,0,255] → BGRA [0,0,255,255]。
    let captcha = Captcha {
        bytes: png_bytes([255, 0, 0, 255]),
        mime: "image/png".into(),
    };
    let rendered = decode_captcha(&captcha).expect("PNG 解码应成功");
    assert_eq!(rendered.frame_count(), 1);
    assert_eq!(rendered.as_bytes(0).unwrap(), &[0, 0, 255, 255]);
    // 纯蓝像素：RGBA [0,0,255,255] → BGRA [255,0,0,255]。
    let blue = Captcha {
        bytes: png_bytes([0, 0, 255, 255]),
        mime: "image/png".into(),
    };
    assert_eq!(
        decode_captcha(&blue).unwrap().as_bytes(0).unwrap(),
        &[255, 0, 0, 255]
    );
}

#[test]
fn decode_captcha_jpeg_ok_and_invalid_bytes_err() {
    let mut img = image::RgbImage::new(4, 4);
    for p in img.pixels_mut() {
        *p = image::Rgb([10, 20, 30]);
    }
    let mut jpeg = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut jpeg),
        image::ImageFormat::Jpeg,
    )
    .unwrap();
    let captcha = Captcha {
        bytes: jpeg,
        mime: "image/jpeg".into(),
    };
    let rendered = decode_captcha(&captcha).expect("JPEG 解码应成功");
    assert_eq!(rendered.as_bytes(0).unwrap().len(), 4 * 4 * 4);

    let bad = Captcha {
        bytes: b"not an image".to_vec(),
        mime: "image/jpeg".into(),
    };
    let err = decode_captcha(&bad).unwrap_err();
    assert!(err.contains("验证码图片解码失败"), "实际：{err}");
}

#[test]
fn ceil_secs_rounds_up() {
    assert_eq!(ceil_secs(Duration::ZERO), 0);
    assert_eq!(ceil_secs(Duration::from_nanos(1)), 1);
    assert_eq!(ceil_secs(Duration::from_secs(1)), 1);
    assert_eq!(
        ceil_secs(Duration::from_secs(1) + Duration::from_nanos(1)),
        2
    );
    assert_eq!(ceil_secs(Duration::from_secs(600)), 600);
}

#[test]
fn parse_fingerprint_valid_invalid_and_case() {
    let lower = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let fp = parse_fingerprint(lower).expect("64 位 hex 应解析");
    assert_eq!(fp[0], 0xba);
    assert_eq!(fp[31], 0xad);
    // 宽容大小写。
    assert_eq!(parse_fingerprint(&lower.to_uppercase()), Some(fp));
    // 无效：长度不足 / 非 hex / 空。
    assert!(parse_fingerprint("ba78").is_none());
    assert!(parse_fingerprint(&"zz".repeat(32)).is_none());
    assert!(parse_fingerprint("").is_none());
}

#[test]
fn hex_display_formats_valid_and_passes_invalid() {
    let lower = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let display = hex_display(lower);
    assert!(display.starts_with("BA:78:16:BF"));
    assert_eq!(display.len(), 95);
    // 无效格式原样返回（不 panic）。
    assert_eq!(hex_display("invalid"), "invalid");
}

#[test]
fn build_session_constructs_without_network() {
    let env = e9_core::config::Environment {
        id: "test-build-session".into(),
        name: "测试".into(),
        system_kind: e9_core::config::SystemKind::E9,
        base_url: "http://127.0.0.1:1".into(),
        login_id: "testuser".into(),
        trusted_fingerprint: None,
        customer_id: None,
    };
    let session = build_session(&env).expect("构建不应发起网络请求");
    assert_eq!(session.env_id, "test-build-session");
    assert!(session.account.is_none());
    assert!(!session.busy);
    // 无效指纹 → 回退 Strict，仍构建成功（安全默认，不 panic）。
    let mut env2 = env.clone();
    env2.trusted_fingerprint = Some("not-a-fingerprint".into());
    assert!(build_session(&env2).is_ok());
    // 非法地址 → Config 错误。
    let mut env3 = env;
    env3.base_url = "ftp://x".into();
    assert!(build_session(&env3).is_err());
}

// ---------------------------------------------------------------------------
// QueryWorkbenchState 纯方法（TASK-04，tech-design §九 / §5.7）
//
// 仅覆盖不依赖 GPUI Window/App/Context 的状态逻辑：
// new / reset_all / reset_result / toggle_category / apply_conditions /
// selected_row_value / total_pages / has_next_page。
// 强依赖 GPUI 运行时的部分（collect_filters(&App)、set_param_inputs、
// sync_pending_inputs 及 on_query_* 处理器）无法纯单测，归手工 E2E（见 04-e2e/test-report.md）。
// ---------------------------------------------------------------------------

use crate::query_state::{QueryView, QueryWorkbenchState};
use e9_core::query::{Category, Column, ConditionField, ConditionKind, TableRow};
use e9_core::serde_json::json;

/// 构造一行（raw 已掩码形态，仅用于状态断言）。
fn sample_row(id: &str) -> TableRow {
    TableRow {
        cells: vec![id.to_string()],
        raw: json!({"id": id, "password": "******"}),
    }
}

/// 把状态填充为「有结果、在查询中、有错误、有钻取栈」的非默认形态。
fn populated_query_state() -> QueryWorkbenchState {
    let mut q = QueryWorkbenchState::new();
    q.active_view = QueryView::Query;
    q.expanded = vec![Category::System, Category::Cube];
    q.active_item = Some("sys.role.list".into());
    q.breadcrumb = vec!["系统与角色".into(), "角色列表".into()];
    q.back_stack.push(QueryBackEntry {
        item_id: "wf.path.list".into(),
        title: "流程路径列表".into(),
        filters: vec![("workflowStatus".into(), "2".into())],
    });
    q.loading = true;
    q.status_text = Some("正在查询…".into());
    q.error = Some("查询失败：示例".into());
    q.columns = vec![Column {
        key: "id".into(),
        title: "ID".into(),
    }];
    q.rows = vec![sample_row("1001")];
    q.total = Some(1463);
    q.page = 3;
    q.page_size = 50;
    q.data_key = Some("DEMO-KEY".into());
    q.raw_json = Some(json!({"status": "1"}));
    q.selected_row = Some(0);
    q.show_json = true;
    q.json_is_row = true;
    q.last_filters = vec![("roleName".into(), "示例角色".into())];
    q
}

#[test]
fn query_workbench_state_new_has_documented_defaults() {
    let q = QueryWorkbenchState::new();
    assert_eq!(q.active_view, QueryView::Account);
    assert!(q.expanded.is_empty());
    assert_eq!(q.active_item, None);
    assert!(q.breadcrumb.is_empty());
    assert!(q.back_stack.is_empty());
    assert!(q.params.is_empty());
    assert!(q.pending_conditions.is_empty());
    assert!(!q.loading);
    assert!(q.status_text.is_none());
    assert!(q.error.is_none());
    assert!(q.columns.is_empty());
    assert!(q.rows.is_empty());
    assert_eq!(q.total, None);
    assert_eq!(q.page, 1);
    assert_eq!(q.page_size, 20);
    assert_eq!(q.data_key, None);
    assert!(q.raw_json.is_none());
    assert_eq!(q.selected_row, None);
    assert!(!q.show_json);
    assert!(!q.json_is_row);
    assert!(q.last_filters.is_empty());
    assert_eq!(q.total_pages(), 1);
    assert!(!q.has_next_page());
}

#[test]
fn query_workbench_state_default_matches_new() {
    let q = QueryWorkbenchState::default();
    assert_eq!(q.active_view, QueryView::Account);
    assert_eq!(q.page, 1);
    assert_eq!(q.page_size, 20);
    assert!(q.rows.is_empty());
}

#[test]
fn query_workbench_state_reset_all_restores_defaults() {
    let mut q = populated_query_state();
    q.reset_all();
    let fresh = QueryWorkbenchState::new();

    assert_eq!(q.active_view, fresh.active_view);
    assert_eq!(q.expanded, fresh.expanded);
    assert_eq!(q.active_item, fresh.active_item);
    assert_eq!(q.breadcrumb, fresh.breadcrumb);
    assert_eq!(q.back_stack.len(), fresh.back_stack.len());
    assert!(q.params.is_empty());
    assert!(q.pending_conditions.is_empty());
    assert_eq!(q.loading, fresh.loading);
    assert!(q.status_text.is_none());
    assert!(q.error.is_none());
    assert!(q.columns.is_empty());
    assert!(q.rows.is_empty());
    assert_eq!(q.total, fresh.total);
    assert_eq!(q.page, fresh.page);
    assert_eq!(q.page_size, fresh.page_size);
    assert_eq!(q.data_key, fresh.data_key);
    assert!(q.raw_json.is_none());
    assert_eq!(q.selected_row, fresh.selected_row);
    assert_eq!(q.show_json, fresh.show_json);
    assert_eq!(q.json_is_row, fresh.json_is_row);
    assert!(q.last_filters.is_empty());
}

#[test]
fn query_workbench_state_reset_result_clears_only_result_area() {
    let mut q = populated_query_state();
    q.reset_result();

    // 结果区清空。
    assert!(q.columns.is_empty());
    assert!(q.rows.is_empty());
    assert_eq!(q.total, None);
    assert_eq!(q.page, 1);
    assert_eq!(q.data_key, None);
    assert!(q.raw_json.is_none());
    assert_eq!(q.selected_row, None);
    assert!(!q.show_json);
    assert!(!q.json_is_row);
    assert!(!q.loading);
    assert!(q.status_text.is_none());
    assert!(q.error.is_none());

    // 非结果区保持（条目上下文、筛选、分页大小、钻取栈）。
    assert_eq!(q.active_view, QueryView::Query);
    assert_eq!(q.active_item.as_deref(), Some("sys.role.list"));
    assert_eq!(q.breadcrumb.len(), 2);
    assert_eq!(q.back_stack.len(), 1);
    assert_eq!(q.page_size, 50);
    assert_eq!(q.last_filters.len(), 1);
    assert_eq!(q.expanded.len(), 2);
}

#[test]
fn query_workbench_state_toggle_category_expands_and_collapses() {
    let mut q = QueryWorkbenchState::new();
    q.toggle_category(Category::System);
    assert_eq!(q.expanded, vec![Category::System]);
    q.toggle_category(Category::Cube);
    assert_eq!(q.expanded, vec![Category::System, Category::Cube]);
    q.toggle_category(Category::System);
    assert_eq!(q.expanded, vec![Category::Cube], "再次触发展开分类应被收起");
    q.toggle_category(Category::System);
    assert_eq!(
        q.expanded,
        vec![Category::Cube, Category::System],
        "重新展开追加到末尾"
    );
    assert_eq!(q.expanded.len(), 2, "不重复加入同一分类");
}

#[test]
fn query_workbench_state_apply_conditions_registers_pending_fields() {
    let mut q = QueryWorkbenchState::new();
    let field = ConditionField {
        label: "角色名称".into(),
        key: "roleName".into(),
        kind: ConditionKind::Input,
        options: Vec::new(),
    };
    q.apply_conditions(vec![field.clone()]);
    assert_eq!(q.pending_conditions.len(), 1);
    assert_eq!(q.pending_conditions[0].key, "roleName");
    assert_eq!(q.pending_conditions[0].label, "角色名称");

    // 再次登记覆盖而非追加。
    q.apply_conditions(vec![field]);
    assert_eq!(q.pending_conditions.len(), 1);
}

#[test]
fn query_workbench_state_total_pages_rules() {
    let mut q = QueryWorkbenchState::new();

    // total 未知 → page.max(1)。
    q.total = None;
    q.page = 1;
    assert_eq!(q.total_pages(), 1);
    q.page = 4;
    assert_eq!(q.total_pages(), 4);
    q.page = 0;
    assert_eq!(q.total_pages(), 1);

    // total 已知 → ceil(total / page_size).max(1)。
    q.total = Some(0);
    q.page = 1;
    q.page_size = 20;
    assert_eq!(q.total_pages(), 1, "空结果至少 1 页");
    q.total = Some(1);
    assert_eq!(q.total_pages(), 1);
    q.total = Some(20);
    assert_eq!(q.total_pages(), 1);
    q.total = Some(21);
    assert_eq!(q.total_pages(), 2);
    q.total = Some(1463);
    q.page_size = 20;
    assert_eq!(q.total_pages(), 74, "1463 / 20 向上取整");
    q.total = Some(1018);
    q.page_size = 50;
    assert_eq!(q.total_pages(), 21);

    // page_size 为 0 时按 1 处理（不除零）。
    q.total = Some(5);
    q.page_size = 0;
    assert_eq!(q.total_pages(), 5);

    // 极大 total 不溢出 u32。
    q.total = Some(u64::MAX);
    q.page_size = 1;
    assert_eq!(q.total_pages(), u32::MAX);
}

#[test]
fn query_workbench_state_has_next_page_rules() {
    let mut q = QueryWorkbenchState::new();

    // total 已知 → page * page_size < total。
    q.page_size = 20;
    q.total = Some(40);
    q.page = 1;
    assert!(q.has_next_page());
    q.page = 2;
    assert!(!q.has_next_page(), "20*2 = 40 不小于 40");

    q.total = Some(41);
    q.page = 2;
    assert!(q.has_next_page());
    q.page = 3;
    assert!(!q.has_next_page());

    q.total = Some(0);
    q.page = 1;
    assert!(!q.has_next_page());

    q.total = Some(1);
    q.page_size = 10;
    q.page = 1;
    assert!(!q.has_next_page());

    // total 未知 → rows.len() >= page_size。
    q.total = None;
    q.page_size = 20;
    q.rows = Vec::new();
    assert!(!q.has_next_page());
    q.rows = vec![sample_row("1"); 19];
    assert!(!q.has_next_page());
    q.rows = vec![sample_row("1"); 20];
    assert!(q.has_next_page(), "行数达到 page_size 视为可能还有下一页");

    // page_size 为 0 时按 1 处理：有行即可有下一页，空行不可。
    q.page_size = 0;
    q.rows = vec![sample_row("1")];
    assert!(q.has_next_page());
    q.rows.clear();
    assert!(!q.has_next_page());
}

#[test]
fn query_workbench_state_selected_row_value_returns_masked_raw() {
    let mut q = QueryWorkbenchState::new();
    q.rows = vec![sample_row("1001"), sample_row("1002")];

    assert!(q.selected_row_value().is_none(), "未选中行 → None");

    q.selected_row = Some(1);
    let raw = q.selected_row_value().expect("选中行应有 raw");
    assert_eq!(raw["id"], "1002");
    assert_eq!(
        raw["password"], "******",
        "selected_row_value 只返回已掩码 raw"
    );

    q.selected_row = Some(2);
    assert!(q.selected_row_value().is_none(), "越界行号 → None");

    q.selected_row = Some(0);
    q.rows.clear();
    assert!(q.selected_row_value().is_none(), "行被清空后 → None");
}

#[test]
fn keepalive_helpers_parse_and_format() {
    assert_eq!(parse_keepalive_minutes("2").unwrap(), 120);
    assert_eq!(parse_keepalive_minutes("0.5").unwrap(), 30);
    assert_eq!(parse_keepalive_minutes(" 1.5 ").unwrap(), 90);
    assert_eq!(parse_keepalive_minutes("60").unwrap(), 3600);
    assert!(parse_keepalive_minutes("").is_err());
    assert!(parse_keepalive_minutes("0").is_err());
    assert!(parse_keepalive_minutes("0.2").is_err());
    assert!(parse_keepalive_minutes("61").is_err());
    assert!(parse_keepalive_minutes("abc").is_err());

    assert_eq!(format_keepalive_minutes_input(120), "2");
    assert_eq!(format_keepalive_minutes_input(90), "1.5");

    assert_eq!(
        format_keepalive_badge(&KeepaliveConfig {
            enabled: false,
            interval_secs: 120,
        }),
        "保活已关"
    );
    assert_eq!(
        format_keepalive_badge(&KeepaliveConfig {
            enabled: true,
            interval_secs: 120,
        }),
        "保活 2m"
    );
    assert_eq!(
        format_keepalive_badge(&KeepaliveConfig {
            enabled: true,
            interval_secs: 90,
        }),
        "保活 90s"
    );
}
