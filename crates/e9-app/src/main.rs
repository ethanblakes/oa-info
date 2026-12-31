//! oa-info 桌面应用入口：日志初始化 → GPUI Application → 主窗口。
//!
//! 用法钉定自 spike（PT-01，已通过 cargo check 实测）：
//! `gpui_kit::application().with_assets(...).run(...)` + `gpui_kit::init` +
//! `gpui_kit::open_window`。组件文案通过 `set_locale("zh-CN")` 切为简体中文。
//!
//! 字体说明（偏差记录）：gpui 0.3.0 TextSystem 未暴露可写的系统字体回退栈 API，
//! 中文渲染依赖 OS 字体回退（Windows DirectWrite / macOS CoreText / Linux fontconfig），
//! 不显式设置字体栈；IME 实测归集成门禁（E2E #11）。
//!
//! 安全：日志只记录事件与状态（core 层已脱敏），不记录任何凭证值。

// release 构建不弹出控制台窗口（Windows）。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_state;
mod file_dialog;
mod mcp;
mod query_state;
mod tray;
mod ui;

use std::fs::{self, File};
use std::sync::Mutex;

use gpui_kit::{
    px, size, App, AppContext as _, Bounds, TaskExt as _, TitlebarOptions, WindowBounds,
    WindowOptions,
};
#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::app_state::RootView;
use crate::mcp::McpRegistry;

/// 启动前轮转历史日志文件，最多保留最近 `keep` 份（`app.log.1` .. `app.log.{keep}`），
/// 避免崩溃重启后丢失上次现场日志。
fn rotate_logs(dir: &std::path::Path, keep: usize) {
    let current = dir.join("app.log");
    if !current.exists() {
        return;
    }
    let oldest = dir.join(format!("app.log.{keep}"));
    let _ = fs::remove_file(&oldest);
    for idx in (1..keep).rev() {
        let src = dir.join(format!("app.log.{idx}"));
        let dst = dir.join(format!("app.log.{}", idx + 1));
        if src.exists() {
            let _ = fs::rename(&src, &dst);
        }
    }
    let _ = fs::rename(&current, dir.join("app.log.1"));
}

/// 初始化日志：`{config_dir}/oa-info/logs/app.log`，启动时自动轮转保留最近 4 份。
///
/// 任一环节失败（目录不可建/文件不可写）降级为 stderr 输出，不崩溃。
/// 脱敏由调用方保证：全链路只记录事件名/状态码/错误变体，不记录值。
fn init_logging() {
    let file = dirs::config_dir()
        .map(|dir| dir.join("oa-info").join("logs"))
        .and_then(|dir| {
            fs::create_dir_all(&dir).ok()?;
            rotate_logs(&dir, 4);
            File::create(dir.join("app.log")).ok()
        });
    let builder = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_target(false)
        .with_max_level(tracing::Level::INFO);
    match file {
        Some(file) => {
            // try_init 失败（重复初始化等）不影响应用运行。
            let _ = builder.with_writer(Mutex::new(file)).try_init();
        }
        None => {
            let _ = builder.try_init();
            tracing::warn!("日志文件不可用，已降级输出到 stderr");
        }
    }
}

fn main() {
    if !tray::try_acquire_single_instance() {
        return;
    }
    init_logging();
    tracing::info!("应用启动");
    let mcp_registry = McpRegistry::new();
    let mcp_info = mcp::start_server(mcp_registry.clone());
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            // 组件内置文案（按钮/提示等）切为简体中文。
            gpui_kit::component::set_locale("zh-CN");
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1220.), px(760.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("oa-info".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(960.), px(640.))),
                ..Default::default()
            };
            let mcp_registry_win = mcp_registry.clone();
            let mcp_info_win = mcp_info.clone();
            gpui_kit::open_window(options, cx, move |window, cx| {
                #[cfg(windows)]
                {
                    let hwnd_raw = match HasWindowHandle::window_handle(window) {
                        Ok(wh) => match wh.as_raw() {
                            RawWindowHandle::Win32(h) => h.hwnd.get(),
                            _ => 0,
                        },
                        Err(_) => 0,
                    };
                    if hwnd_raw != 0 {
                        tray::set_window_icon(hwnd_raw);
                        tray::start_tray(hwnd_raw, mcp_info_win.url.clone());
                        window.on_window_should_close(cx, move |_window, _cx| {
                            if tray::is_quitting() {
                                return true;
                            }
                            tray::hide_window(hwnd_raw);
                            false
                        });
                    }
                }
                #[cfg(not(windows))]
                {
                    let _ = &mcp_info_win;
                }
                cx.new(|cx| RootView::new(window, mcp_registry_win, mcp_info_win, cx))
            })
            .detach_and_log_err(cx);
        });
}
