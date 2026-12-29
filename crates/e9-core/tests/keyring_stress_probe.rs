//! 临时诊断（TASK-04）：并发直压 Windows 凭据管理器，区分环境争用 vs 生产逻辑缺陷。
//! 确认后删除或标 ignore。
#[test]
#[ignore]
fn concurrent_keyring_ops_error_census() {
    use std::sync::atomic::{AtomicU32, Ordering};
    static SET_ERR: AtomicU32 = AtomicU32::new(0);
    static GET_ERR: AtomicU32 = AtomicU32::new(0);
    static GET_MISS: AtomicU32 = AtomicU32::new(0);
    static DEL_ERR: AtomicU32 = AtomicU32::new(0);
    static DEL_MISS: AtomicU32 = AtomicU32::new(0);
    let mut handles = Vec::new();
    for t in 0..12 {
        handles.push(std::thread::spawn(move || {
            for i in 0..20 {
                let user = format!("stress-{}-{t}-{i}", std::process::id());
                let entry = keyring::Entry::new("e9-info", &user).unwrap();
                if entry.set_password("v").is_err() {
                    SET_ERR.fetch_add(1, Ordering::SeqCst);
                }
                match entry.get_password() {
                    Ok(_) => {}
                    Err(keyring::Error::NoEntry) => {
                        GET_MISS.fetch_add(1, Ordering::SeqCst);
                    }
                    Err(_) => {
                        GET_ERR.fetch_add(1, Ordering::SeqCst);
                    }
                }
                match entry.delete_credential() {
                    Ok(()) => {}
                    Err(keyring::Error::NoEntry) => {
                        DEL_MISS.fetch_add(1, Ordering::SeqCst);
                    }
                    Err(_) => {
                        DEL_ERR.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    println!(
        "set_err={} get_err={} get_miss={} del_err={} del_miss={}",
        SET_ERR.load(Ordering::SeqCst),
        GET_ERR.load(Ordering::SeqCst),
        GET_MISS.load(Ordering::SeqCst),
        DEL_ERR.load(Ordering::SeqCst),
        DEL_MISS.load(Ordering::SeqCst)
    );
}
