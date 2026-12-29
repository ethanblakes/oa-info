---
task_id: e9-login-v1
stage: TASK-04
author: 测试工程师
date: 2026-12-25
run_mode: manual
---

# 新增/修改测试清单（added-cases）

体系：全新 Rust workspace，无存量测试 → 沿用 Rust 标准 `#[cfg(test)]` / `tests/` 集成测试 + `cargo test`，
未引入新测试框架。mock 传输用既有 `OaClient::with_client` 注入点指向本地 `std::net::TcpListener`
一次性 HTTP/HTTPS server（测试支持代码内实现，零新增运行时依赖）。

## 一、文件清单

### 新增（测试与测试支持）

| 文件 | 内容 | 用例数 |
|---|---|---|
| `crates/e9-core/tests/common/mod.rs` | mock HTTP/HTTPS server、OaClient 注入、脱敏 fixture、测试 RSA 密钥运行时生成、自签 TLS 证书运行时生成、钥匙串串行化守卫 | 支持代码 |
| `crates/e9-core/tests/fixtures/captcha.jpg` | 真实验证码 JPEG 副本（analysis/probe/captcha.jpg，2424B，无凭证） | fixture |
| `crates/e9-core/tests/rsa_transform.rs` | RSA 解密等价/结构等价/分段/坏公钥/双值/SM2 | 11 |
| `crates/e9-core/tests/protocol.rs` | 六端点判定 + 能力边界 + 验证码 | 18 |
| `crates/e9-core/tests/http_redirect.rs` | 重定向语义/跨源/状态码/请求头/错误分类 | 16 |
| `crates/e9-core/tests/cookies.rs` | Cookie 运行时往返/损坏导入/过期跳过 | 5 |
| `crates/e9-core/tests/login_guards.rs` | 守卫链/3s/5 次冷却/明文警告/一次性消费 | 12 |
| `crates/e9-core/tests/session_startup.rs` | B+C 启动全分支/登出/401/交叉核对/会话隔离 | 15 |
| `crates/e9-core/tests/tls.rs` | pin 判定/真实握手拒绝与放行/TOFU 零外发 | 10 |
| `crates/e9-core/tests/config_validate.rs` | base_url 校验 | 2 |
| `crates/e9-core/tests/secrets_roundtrip.rs` | 钥匙串运行时往返/脱敏/降级可用 | 4 |
| `crates/e9-core/tests/keyring_stress_probe.rs` | 并发凭据管理器诊断探针（`#[ignore]`，默认不跑；见 test-report 观察项 O-1） | 1 ignored |
| `crates/e9-app/src/app_state_tests.rs` | decode_captcha/ceil_secs/hex_display/parse_fingerprint/build_session 纯逻辑 | 6 |

### 修改（仅测试支持性质，生产逻辑零改动）

| 文件 | 改动 | 性质 |
|---|---|---|
| `crates/e9-core/Cargo.toml` | 追加 `[dev-dependencies] getrandom = { version = "0.4", features = ["sys_rng"] }` | dev-dep 仅测试可见；getrandom 0.4.4 已在依赖树（rsa→crypto-common），**无新增编译产物** |
| `crates/e9-app/src/app_state.rs` | 文件末尾追加 4 行 `#[cfg(test)] #[path = "app_state_tests.rs"] mod app_state_tests;` | cfg(test) 门控，release 构建零影响；bin crate 私有函数无法从 tests/ 集成测试访问，inline 模块为唯一途径 |
| `Cargo.lock` | cargo 自动更新 e9-core 的 dev-dep 边（getrandom 0.4.4 已存在） | 工具生成 |

**生产代码（src 逻辑、release 行为）未修改**（tester R3）。

## 二、场景覆盖矩阵

### RSA（fixtures-source §5；复审要求：解密等价 + 结构等价，非逐字节）

| 用例 | 场景 | 结果 |
|---|---|---|
| single_segment_decrypt_equivalence | 单段：私钥解密 == 值+rsa_code（ASCII/中文账号） | passed |
| transform_is_randomized_but_decrypts_equal | PKCS1v15 随机填充：两次密文不同、解密一致 | passed |
| segment_240_order_and_single_flag | 300 字符+8 码=308→240+68 两段；base64 顺序拼接；flag 仅末尾一次；2048-bit | passed |
| segment_with_1024_key_rejects_not_panics | 1024-bit 单段上限 117<240 → RsaEncrypt；短值仍可用 | passed |
| multibyte_240_chars_exceeds_block_rejects | 240 中文=720B>245 → RsaEncrypt（chars 分段行为锁定） | passed |
| bad_public_key_rejects_no_plaintext | 非法 base64/非法 DER → RsaEncrypt | passed |
| empty_value_encrypts_code_only | 空值仍加密一段（解密==rsa_code） | passed |
| submit_open_rsa_transforms_both_values | openRSA=1：loginid 与 password 双变换（submit 集成，解密核对） | passed |
| submit_rsa_failure_never_submits_plaintext | RSA 失败 → checkLogin 请求数=0（禁明文降级） | passed |
| fetch_rsa_info_valid_and_invalid_variants | 正常解析 + 空 pub/空 flag/数字 code/缺字段 → RsaInfo | passed |
| fetch_rsa_info_404_maps_sm2_reject | 404 → Reject(Sm2) + 中文引导 | passed |

### 协议端点（fixtures-source §1-§4/§9/§11）

| 用例 | 场景 | 结果 |
|---|---|---|
| login_form_parses_camel_case_base | camelCase 映射 + openRSA 特例 + langid=7 | passed |
| login_form_missing_setting_or_404_or_html_is_legacy | 老版下限三态 → LegacyOrInvalid | passed |
| login_setting_missing_fields_default_empty_and_lenient_scalars | 缺字段=""、数字/布尔转字符串 | passed |
| capabilities_usb_key_reject_and_empty_pass | USB "1"/"2" 拒；""/"0" 放行（参考语义） | passed |
| capabilities_dynamic_password_reject | showDynamicPwd=1 → Reject | passed |
| capabilities_non_image_captcha_only_when_captcha_on | 滑块拒；验证码关时 validateType 不判 | passed |
| reject_messages_are_actionable_chinese | 9 类 RejectReason 中文可操作 + OA 原页面引导 | passed |
| check_login_sends_exactly_13_fields | 13 字段逐一核对 + Content-Type charset | passed |
| check_login_success_userid_numeric_to_string | userid 数字→字符串 | passed |
| check_login_failed_msg_variants | 失败文案/非字符串兜底/300→200 截断/loginstatus 缺失 | passed |
| check_login_extra_auth_variants | authUrl/qysflag 数字与字符串 -100/其他值不触发 | passed |
| check_login_status_judged_before_auth_url_and_qysflag | **判定顺序回归**：false+authUrl+qysflag → Failed | passed |
| remind_login_three_conditions_matrix | 三条件 7 变体 + 请求体 3 字段 | passed |
| account_list_valid_and_string_coercion | 有效/数字 status/名称缺失="" | passed |
| account_list_invalid_variants_session_expired | status 非 1/userid 缺失/0/空串/null → SessionExpired；"0" 真值放行 | passed |
| check_logout_posts_fields_and_propagates_error | 3 字段 + 500 传播 | passed |
| captcha_fetch_real_jpeg_and_mime_whitelist | 真实 JPEG + 5 种 MIME（含 charset/大小写）+ 非图片/缺 CT 拒 | passed |
| captcha_too_large_and_refresh_seriesnum | >1MiB 拒 + 两次取图 seriesnum_ 不同 | passed |

### HTTP 传输（fixtures-source §10）

| 用例 | 场景 | 结果 |
|---|---|---|
| post_303_becomes_get_without_body | 303 → GET 弃 body | passed |
| post_301_and_302_become_get | 301/302 POST → GET | passed |
| post_307_and_308_preserve_method_and_body | 307/308 保持 POST+body+CT | passed |
| get_302_stays_get | GET 302 保持 GET | passed |
| relative_location_joins_base | 相对 Location join | passed |
| missing_location_rejected | 缺 Location → RedirectMissingLocation | passed |
| cross_origin_redirect_rejected_without_cookie_leak | 跨源 → SsoRedirect，外部源 0 请求（Cookie 不外发） | passed |
| same_origin_redirect_carries_session_cookie | 同源跳携带 Set-Cookie 入库的会话 Cookie | passed |
| seven_redirects_exceeds_six_hop_limit | 7 连 302 → TooManyRedirects，恰 6 次请求 | passed |
| six_hops_within_limit_succeeds | 恰 6 次请求限内成功 | passed |
| status_semantics_401_403_500 | SessionExpired/NoPermission/HttpStatus | passed |
| non_json_body_invalid_json | HTML → InvalidJson | passed |
| request_headers_mirror_reference | X-Requested-With/Referer/Origin/CT/Accept；GET 无 CT | passed |
| base_path_prefix_preserved | 子路径部署字符串拼接 | passed |
| timeout_error_classified | 慢响应 → Timeout | passed |
| connection_failure_classified_network | 传输失败 → Network（确定性 accept-close） | passed |

### Cookie / 配置 / 钥匙串

| 用例 | 场景 | 结果 |
|---|---|---|
| export_import_roundtrip_preserves_all_four_cookies | 4 条构造 Cookie 往返（HttpOnly/会话级/path/domain） | passed |
| corrupt_import_yields_empty_jar_without_panic | 损坏 JSON 5 变体 → 空 jar 不 panic | passed |
| clear_empties_jar_and_url_matching | clear + 域匹配/不匹配 | passed |
| expired_cookie_skipped_on_import | Max-Age=0 导入跳过 | passed |
| runtime_set_cookie_flows_through_reqwest_and_roundtrips | Set-Cookie→jar→export→import→新客户端带 Cookie（B+C 链路） | passed |
| valid_urls_accepted / invalid_urls_rejected_with_chinese_message | base_url 校验（子路径放行；userinfo/query/hash/非 http(s) 拒） | passed |
| set_get_delete_roundtrip_two_entries_per_env | 两条独立条目往返/覆盖/单删不影响另一条 | passed |
| delete_missing_entry_is_ok_and_get_missing_is_none | 无条目语义 | passed |
| debug_output_contains_no_values | SecretStore/SessionJar Debug 脱敏 | passed |
| probe_reports_persistence_flag | probe 降级不阻断读写 | passed |

### 登录引擎护栏（fixtures-source §6/§7）

| 用例 | 场景 | 结果 |
|---|---|---|
| fresh_engine_submit_needs_prepare | 未 prepare → NeedPrepare | passed |
| user_changed_rejected | 账号变更 → UserChanged | passed |
| empty_fields_rejected | 空账号/密码/需验证码时空 code | passed |
| second_submit_within_3s_too_frequent | 3s 节流 | passed |
| setting_consumed_after_failure_and_success | 成败均一次性消费 → NeedPrepare | passed |
| failure_msg_and_count_from_server | 服务器文案+次数展示、failures 计数 | passed |
| guard_order_too_frequent_before_empty_fields | ④ 先于 ⑤ | passed |
| plaintext_warning_matrix_and_ack_flow | HTTP+0 警告/未 ack 拒/ack 放行；HTTP+1 不警告；叠加验证码 | passed |
| https_open_rsa0_no_warning | HTTPS+0 不警告（本地真实 TLS） | passed |
| five_failures_lock_10min_and_guard_order_and_rebuild_reset | 5 次→约 600s 冷却；①先③、②先③、③先④；rebuild 归零后可登录 | passed（约 12.5s） |
| success_resets_failure_count | 失败 3 次后成功 → 归零 | passed（约 9.3s） |
| prepare_clears_jar_and_old_setting | prepare 清旧会话 Cookie | passed |

### 会话编排（fixtures-source §12）

| 用例 | 场景 | 结果 |
|---|---|---|
| startup_session_valid_direct_entry | B：Cookie 有效直接进入 + 刷新持久化 + 不重登 | passed |
| startup_silent_auto_login_and_persist | C：RSA1 无验证码静默自动登录 + Cookie 持久化 + 密码保留 | passed |
| startup_need_captcha_then_submit_completes | NeedCaptcha 等待 + 交回会话 submit 闭环 | passed |
| startup_no_password_returns_manual_login | 无密码 → 表单 + 原因 | passed |
| startup_wrong_password_no_retry_loop | 密码错误只提交 1 次 + 服务器文案 | passed |
| startup_capability_reject_and_legacy | USB 拒绝 / 404 老版拒绝 | passed |
| startup_network_error_failed | 网络错误 → Failed(Network) | passed |
| startup_http_plaintext_no_captcha_needs_manual_confirm | 偏差 #12：不替用户确认明文 | passed |
| logout_clears_both_entries_and_jar | 登出清两条钥匙串 + jar + account + checkLogout | passed |
| logout_checklogout_failure_still_clears_local | checkLogout 500 仍清本地 | passed |
| logout_busy_rejected | busy 拒重入 | passed |
| session_expired_keeps_password_clears_cookies | 401 清 Cookie 保留密码 | passed |
| submit_userid_mismatch_clears_jar | 交叉核对不一致 → AccountMismatch + 清 jar | passed |
| userid_numeric_vs_string_crosscheck_matches | 数字 vs 字符串 userid 一致 | passed |
| environments_have_isolated_sessions | A/B 独立 jar，B 请求不携带 A Cookie | passed |

### TLS（fixtures-source §7；本地自签证书运行时生成，真实握手）

| 用例 | 场景 | 结果 |
|---|---|---|
| pinned_match_accepts_mismatch_rejects_even_if_ca_valid | pin 匹配放行；**CA 有效但指纹变仍拒**（inner 恒通过模拟） | passed |
| no_pin_delegates_to_inner_strict | 无 pin 委托严格校验 | passed |
| capturing_verifier_records_and_always_aborts | TOFU 记录叶子 DER 一律中止 | passed |
| fingerprint_hash_and_display_format | SHA-256 已知向量 + 冒号分组 | passed |
| strict_mode_rejects_self_signed_at_handshake | Strict 拒自签 → TlsUntrusted，服务器 0 应用字节 | passed |
| pinned_match_handshake_succeeds | Pinned 匹配真实握手 200 | passed |
| pinned_mismatch_handshake_rejected_as_fingerprint_changed | Pinned 不匹配握手期拒 → FingerprintChanged（可区分），0 应用字节 | passed |
| tofu_capture_returns_leaf_der_with_zero_app_data | 捕获==服务器证书 DER；0 应用字节；指纹→Pinned 放行闭环 | passed |
| tofu_probe_http_base_returns_network | http base 无证书 → Network | passed |
| startup_tls_untrusted_routes_to_tls_prompt | startup → TlsPrompt 分流 | passed |

### e9-app 纯逻辑

| 用例 | 场景 | 结果 |
|---|---|---|
| decode_captcha_swaps_rgba_to_bgra | PNG 红/蓝像素 RGBA→BGRA 逐字节核对 | passed |
| decode_captcha_jpeg_ok_and_invalid_bytes_err | JPEG 解码 + 非法字节中文错误 | passed |
| ceil_secs_rounds_up | 向上取整秒 | passed |
| parse_fingerprint_valid_invalid_and_case | 64 hex 解析/大小写/无效 None | passed |
| hex_display_formats_valid_and_passes_invalid | 冒号展示/无效原样 | passed |
| build_session_constructs_without_network | 构建无网络；无效指纹回退 Strict；非法地址报错 | passed |

## 三、运行前提

1. Windows 本机无 NASM 时需 `AWS_LC_SYS_PREBUILT_NASM=1`（aws-lc-sys 预编译 NASM，spike 已钉定）。
2. 命令：`cargo test -p e9-core`（最窄）→ `cargo test -p e9-app` → `cargo test --workspace --no-fail-fast`。
3. 涉钥匙串用例用真实 Windows 凭据管理器（唯一测试 env id 隔离 + 结束删除清理；无桌面会话环境
   自动降级 MemoryOnly，断言对两种后端均成立）；**同进程内涉钥匙串用例经 keyring_guard 串行化**
   （原因见 test-report 观察项 O-1）。
4. 护栏时间用例真实等待：five_failures 约 12.5s、success_resets 约 9.3s（生产常量 3s/10min，
   不注入时钟、不改生产代码）。
5. 测试 RSA 密钥与自签 TLS 证书均运行时生成、私钥仅内存；fixture 不存私钥、不含真实凭证。
6. `keyring_stress_probe` 为 `#[ignore]` 诊断探针，复现 O-1 用：
   `cargo test -p e9-core --test keyring_stress_probe -- --ignored --nocapture`。
7. 真实服务器 E2E（#1-#12）为人工门禁，凭证运行时输入，见 e2e-checklist.md。