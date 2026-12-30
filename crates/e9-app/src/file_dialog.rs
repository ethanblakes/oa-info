//! 原生文件选择对话框封装（Windows 使用 Win32 GetOpenFileNameW / GetSaveFileNameW）。

use std::path::PathBuf;

/// 弹出「保存离线快照 (.zip)」对话框，返回用户选择的目标路径；取消返回 None。
pub fn pick_save_zip_path(default_filename: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        win32_file_dialog(true, default_filename)
    }
    #[cfg(not(windows))]
    {
        let dir = dirs::download_dir().or_else(dirs::home_dir)?;
        Some(dir.join(default_filename))
    }
}

/// 弹出「导入离线快照 (.zip)」对话框，返回用户选择的 `.zip` 路径；取消返回 None。
pub fn pick_open_zip_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        win32_file_dialog(false, "")
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
fn win32_file_dialog(is_save: bool, default_filename: &str) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
        OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    // 在独立 STA 线程中调用原生文件对话框，避免在 GPUI 主 UI 线程触发嵌套 Win32 消息循环
    // 导致 WndProc 重入 RefCell::borrow_mut() 引发 panic/abort。
    let default_name = default_filename.to_string();
    std::thread::Builder::new()
        .name("oa-info-file-dialog".to_string())
        .spawn(move || {
            let hr = unsafe {
                CoInitializeEx(
                    std::ptr::null(),
                    (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
                )
            };
            let need_uninit = hr >= 0;

            fn to_wide_nul(s: &str) -> Vec<u16> {
                s.encode_utf16().chain(std::iter::once(0)).collect()
            }

            let filter: Vec<u16> = "OA 离线快照 (*.zip)\0*.zip\0所有文件 (*.*)\0*.*\0\0"
                .encode_utf16()
                .collect();
            let title = to_wide_nul(if is_save {
                "导出 OA 离线快照 (.zip)"
            } else {
                "选择 OA 离线快照 (.zip)"
            });
            let def_ext = to_wide_nul("zip");

            let mut file_buf = vec![0u16; 1024];
            if !default_name.is_empty() {
                for (i, ch) in default_name.encode_utf16().take(1020).enumerate() {
                    file_buf[i] = ch;
                }
            }

            let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
            ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
            ofn.lpstrFilter = filter.as_ptr();
            ofn.nFilterIndex = 1;
            ofn.lpstrFile = file_buf.as_mut_ptr();
            ofn.nMaxFile = file_buf.len() as u32;
            ofn.lpstrTitle = title.as_ptr();
            ofn.lpstrDefExt = def_ext.as_ptr();
            ofn.Flags = if is_save {
                OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR
            } else {
                OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR
            };

            let ok = unsafe {
                if is_save {
                    GetSaveFileNameW(&mut ofn)
                } else {
                    GetOpenFileNameW(&mut ofn)
                }
            };

            if need_uninit {
                unsafe { CoUninitialize() };
            }

            if ok == 0 {
                return None;
            }
            let len = file_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(file_buf.len());
            if len == 0 {
                return None;
            }
            Some(PathBuf::from(OsString::from_wide(&file_buf[..len])))
        })
        .ok()?
        .join()
        .ok()
        .flatten()
}
