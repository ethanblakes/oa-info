//! Windows 系统托盘与窗口隐藏/恢复/图标工具。
//!
//! - 点击主窗口关闭按钮时调用 [`hide_window`] 隐藏到托盘而非退出；
//! - 左键单击/双击托盘图标恢复并置前主窗口；
//! - 右键托盘图标弹出原生菜单：「显示主窗口」「复制 MCP 地址」「退出应用」；
//! - 非 Windows 平台提供轻量空实现，保证跨平台 CI 正常编译。

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::thread;

    use windows_sys::Win32::Foundation::{
        GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM,
    };
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD,
        NIM_DELETE, NIM_MODIFY, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
        DestroyMenu, DispatchMessageW, FindWindowExW, GetCursorPos, GetMessageW, PostMessageW,
        PostQuitMessage, RegisterClassW, SendMessageW, SetForegroundWindow, ShowWindow,
        TrackPopupMenu, TranslateMessage, HICON, HWND_MESSAGE, ICON_BIG, ICON_SMALL, MF_SEPARATOR,
        MF_STRING, MSG, SW_HIDE, SW_RESTORE, SW_SHOW, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
        TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_DESTROY, WM_LBUTTONDBLCLK,
        WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_SETICON, WNDCLASSW,
    };

    const WM_TRAYICON: u32 = WM_APP + 42;
    const WM_SHOW_MAIN: u32 = WM_APP + 43;
    const CMD_SHOW: usize = 1001;
    const CMD_COPY_MCP: usize = 1002;
    const CMD_QUIT: usize = 1003;
    const TRAY_UID: u32 = 1;
    const CF_UNICODETEXT: u32 = 13;

    static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
    static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
    static SINGLE_INSTANCE_MUTEX: AtomicIsize = AtomicIsize::new(0);
    static QUITTING: AtomicBool = AtomicBool::new(false);
    static MCP_URL: OnceLock<Mutex<String>> = OnceLock::new();
    static ICON_BYTES: &[u8] = include_bytes!("../assets/icon.png");

    /// 单实例保护：若本机已有 oa-info 实例在运行，则向其托盘消息窗口发唤醒信号并返回 `false`。
    pub fn try_acquire_single_instance() -> bool {
        let name = to_wide("Local\\oa-info-single-instance-mutex");
        unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            if handle.is_null() {
                return true;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let class_name = to_wide("E9InfoTrayClass");
                let existing = FindWindowExW(
                    HWND_MESSAGE,
                    std::ptr::null_mut(),
                    class_name.as_ptr(),
                    std::ptr::null(),
                );
                if !existing.is_null() {
                    PostMessageW(existing, WM_SHOW_MAIN, 0, 0);
                }
                return false;
            }
            SINGLE_INSTANCE_MUTEX.store(handle as isize, Ordering::SeqCst);
            true
        }
    }

    /// 是否正由托盘菜单触发优雅退出（供 `on_window_should_close` 放行关闭事件）。
    pub fn is_quitting() -> bool {
        QUITTING.load(Ordering::SeqCst)
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn copy_wide_truncated(dst: &mut [u16], s: &str) {
        if dst.is_empty() {
            return;
        }
        let max_units = dst.len() - 1;
        for (i, unit) in s.encode_utf16().take(max_units).enumerate() {
            dst[i] = unit;
        }
    }

    fn create_hicon_from_png(size: u32) -> HICON {
        let Ok(decoded) = image::load_from_memory(ICON_BYTES) else {
            return std::ptr::null_mut();
        };
        let resized = decoded.resize_exact(size, size, image::imageops::FilterType::Lanczos3);
        let rgba = resized.to_rgba8();
        let w = rgba.width() as i32;
        let h = rgba.height() as i32;
        // Win32 CreateIcon 需要 BGRA/ARGB 顺序的像素字节
        let mut bgra = rgba.into_raw();
        for pixel in bgra.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        // AND mask（全 0 表示由 alpha/color 通道控制）
        let row_bytes = ((w + 31) / 32 * 4) as usize;
        let and_mask = vec![0u8; row_bytes * h as usize];
        unsafe { CreateIcon(std::ptr::null_mut(), w, h, 1, 32, and_mask.as_ptr(), bgra.as_ptr()) }
    }

    fn copy_text_to_clipboard(text: &str) {
        let wide = to_wide(text);
        let byte_len = wide.len() * std::mem::size_of::<u16>();
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return;
            }
            EmptyClipboard();
            let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
            if !hmem.is_null() {
                let ptr = GlobalLock(hmem) as *mut u16;
                if !ptr.is_null() {
                    std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                    GlobalUnlock(hmem);
                    SetClipboardData(CF_UNICODETEXT, hmem);
                }
            }
            CloseClipboard();
        }
    }

    pub fn set_window_icon(hwnd_raw: isize) {
        if hwnd_raw == 0 {
            return;
        }
        let hwnd = hwnd_raw as HWND;
        let small = create_hicon_from_png(16);
        let big = create_hicon_from_png(32);
        unsafe {
            if !small.is_null() {
                SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, small as LPARAM);
            }
            if !big.is_null() {
                SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, big as LPARAM);
            }
        }
    }

    pub fn hide_window(hwnd_raw: isize) {
        if hwnd_raw == 0 {
            return;
        }
        unsafe {
            ShowWindow(hwnd_raw as HWND, SW_HIDE);
        }
    }

    pub fn show_window(hwnd_raw: isize) {
        if hwnd_raw == 0 {
            return;
        }
        let hwnd = hwnd_raw as HWND;
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
    }

    /// 将主窗口从托盘/后台恢复并置前（用于 MCP 业务数据审批弹窗提醒）。
    pub fn bring_main_window_to_front() {
        let main = MAIN_HWND.load(Ordering::SeqCst);
        if main != 0 {
            show_window(main);
        }
    }

    /// 弹出 Windows 系统托盘通知（右下角 Toast / 通知中心）。
    pub fn notify(title: &str, message: &str) {
        let tray_hwnd = TRAY_HWND.load(Ordering::SeqCst);
        if tray_hwnd == 0 {
            tracing::warn!("系统托盘尚未就绪，跳过系统通知");
            return;
        }
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = tray_hwnd as HWND;
            nid.uID = TRAY_UID;
            nid.uFlags = NIF_INFO;
            nid.dwInfoFlags = NIIF_WARNING;
            copy_wide_truncated(&mut nid.szInfoTitle, title);
            copy_wide_truncated(&mut nid.szInfo, message);
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn start_tray(main_hwnd: isize, mcp_url: String) {
        MAIN_HWND.store(main_hwnd, Ordering::SeqCst);
        let lock = MCP_URL.get_or_init(|| Mutex::new(String::new()));
        if let Ok(mut g) = lock.lock() {
            *g = mcp_url.clone();
        }

        // 只启动一次托盘线程
        if TRAY_HWND.load(Ordering::SeqCst) != 0 {
            return;
        }

        let _ = thread::Builder::new()
            .name("e9-tray".to_string())
            .spawn(move || unsafe {
                let hinstance = GetModuleHandleW(std::ptr::null());
                let class_name = to_wide("E9InfoTrayClass");
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(tray_wnd_proc),
                    hInstance: hinstance,
                    lpszClassName: class_name.as_ptr(),
                    ..std::mem::zeroed()
                };
                RegisterClassW(&wc);

                let hwnd = CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    to_wide("E9InfoTray").as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    std::ptr::null_mut(),
                    hinstance,
                    std::ptr::null::<c_void>(),
                );
                if hwnd.is_null() {
                    tracing::warn!("无法创建系统托盘消息窗口");
                    return;
                }
                TRAY_HWND.store(hwnd as isize, Ordering::SeqCst);

                let hicon = create_hicon_from_png(32);
                let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = hwnd;
                nid.uID = TRAY_UID;
                nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
                nid.uCallbackMessage = WM_TRAYICON;
                nid.hIcon = hicon;

                let tip = if mcp_url.is_empty() {
                    "oa-info".to_string()
                } else {
                    format!("oa-info · MCP: {mcp_url}")
                };
                let tip_wide: Vec<u16> = tip.encode_utf16().take(127).collect();
                for (i, ch) in tip_wide.iter().enumerate() {
                    nid.szTip[i] = *ch;
                }

                Shell_NotifyIconW(NIM_ADD, &nid);

                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                Shell_NotifyIconW(NIM_DELETE, &nid);
                if !hicon.is_null() {
                    DestroyIcon(hicon);
                }
            });
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_TRAYICON => {
                let event = lparam as u32;
                if event == WM_LBUTTONUP
                    || event == WM_LBUTTONDBLCLK
                    || event == NIN_BALLOONUSERCLICK
                {
                    let main = MAIN_HWND.load(Ordering::SeqCst);
                    show_window(main);
                } else if event == WM_RBUTTONUP {
                    let menu = CreatePopupMenu();
                    if !menu.is_null() {
                        let show_txt = to_wide("显示主窗口");
                        let copy_txt = to_wide("复制 MCP 地址");
                        let quit_txt = to_wide("退出应用");
                        AppendMenuW(menu, MF_STRING, CMD_SHOW, show_txt.as_ptr());
                        AppendMenuW(menu, MF_STRING, CMD_COPY_MCP, copy_txt.as_ptr());
                        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                        AppendMenuW(menu, MF_STRING, CMD_QUIT, quit_txt.as_ptr());

                        let mut pt: POINT = std::mem::zeroed();
                        GetCursorPos(&mut pt);
                        SetForegroundWindow(hwnd);
                        let cmd = TrackPopupMenu(
                            menu,
                            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_LEFTALIGN | TPM_RETURNCMD,
                            pt.x,
                            pt.y,
                            0,
                            hwnd,
                            std::ptr::null(),
                        );
                        PostMessageW(hwnd, WM_NULL, 0, 0);
                        DestroyMenu(menu);

                        if cmd == CMD_SHOW as i32 {
                            show_window(MAIN_HWND.load(Ordering::SeqCst));
                        } else if cmd == CMD_COPY_MCP as i32 {
                            let url = MCP_URL
                                .get()
                                .and_then(|m| m.lock().ok())
                                .map(|g| g.clone())
                                .unwrap_or_default();
                            if !url.is_empty() {
                                copy_text_to_clipboard(&url);
                            }
                        } else if cmd == CMD_QUIT as i32 {
                            // 标记退出、清理托盘图标，向主窗口发送 WM_CLOSE 走正常析构退出链路
                            QUITTING.store(true, Ordering::SeqCst);
                            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                            nid.hWnd = hwnd;
                            nid.uID = TRAY_UID;
                            Shell_NotifyIconW(NIM_DELETE, &nid);
                            let main = MAIN_HWND.load(Ordering::SeqCst);
                            if main != 0 {
                                PostMessageW(main as HWND, WM_CLOSE, 0, 0);
                            }
                            PostQuitMessage(0);
                        }
                    }
                }
                0
            }
            WM_SHOW_MAIN => {
                show_window(MAIN_HWND.load(Ordering::SeqCst));
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

#[cfg(not(windows))]
#[allow(dead_code)]
mod imp {
    pub fn try_acquire_single_instance() -> bool {
        true
    }
    pub fn is_quitting() -> bool {
        false
    }
    pub fn set_window_icon(_hwnd_raw: isize) {}
    pub fn hide_window(_hwnd_raw: isize) {}
    pub fn show_window(_hwnd_raw: isize) {}
    pub fn bring_main_window_to_front() {}
    pub fn start_tray(_main_hwnd: isize, _mcp_url: String) {}
    pub fn notify(_title: &str, _message: &str) {}
}

#[cfg(windows)]
pub use imp::{hide_window, is_quitting, set_window_icon, start_tray};
pub use imp::{bring_main_window_to_front, notify, try_acquire_single_instance};
