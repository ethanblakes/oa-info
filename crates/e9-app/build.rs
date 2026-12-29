//! Windows 下将 `assets/icon.ico` 编译为 exe 资源图标（零额外 build-dependency）。
//! 仅在 Windows MSVC 且能定位到 `rc.exe` 时执行；其他平台或工具链静默跳过。

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=icon.rc");

    #[cfg(target_os = "windows")]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
            return;
        }
        let Some(rc_path) = find_rc_exe() else {
            println!("cargo:warning=未找到 rc.exe，跳过 Windows exe 图标嵌入");
            return;
        };
        let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR missing");
        let res_file = std::path::Path::new(&out_dir).join("icon.res");
        let status = std::process::Command::new(rc_path)
            .args(["/nologo", "/fo"])
            .arg(&res_file)
            .arg("icon.rc")
            .status();
        if let Ok(st) = status {
            if st.success() {
                println!("cargo:rustc-link-arg-bin=oa-info={}", res_file.display());
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn find_rc_exe() -> Option<std::path::PathBuf> {
    if std::process::Command::new("rc.exe")
        .arg("/?")
        .output()
        .is_ok()
    {
        return Some(std::path::PathBuf::from("rc.exe"));
    }
    let kits = std::path::Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let entries = std::fs::read_dir(kits).ok()?;
    let mut candidates: Vec<std::path::PathBuf> = entries
        .flatten()
        .map(|e| e.path().join("x64").join("rc.exe"))
        .filter(|p| p.exists())
        .collect();
    candidates.sort();
    candidates.pop()
}
