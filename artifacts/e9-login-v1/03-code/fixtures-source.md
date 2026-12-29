---
task_id: e9-login-v1
stage: TASK-03
author: 开发工程师
date: 2026-12-25
run_mode: manual
---

# TASK-04 单测 fixture 素材（fixtures-source）

本文件是 **测试素材草稿**，供 TASK-04 整理为正式单测 fixture 与用例；不是测试代码。
协议权威：`analysis/har-findings.md`；判定语义权威：tech-design §5.8/§5.9 + 参考实现
`E:/WorkSpace/next/e9-workflow-helper/lib/oa/connection.ts`（只读）。

## 0. 来源标注与脱敏规则

每项素材标注来源：

| 标签 | 含义 |
|---|---|
| [P] | `analysis/probe/form.json` 真实响应样本，**脱敏后**做基底 |
| [H] | `analysis/har-findings.md` 规格（三方交叉验证结论） |
| [R] | 参考实现 connection.ts 的判定语义（行号见各节） |
| [C] | 构造数据（真实样本不覆盖的场景） |

脱敏规则（强制）：
- `validateCodeKey`、`qrcode.loginkey` 等 UUID 一律替换为构造值（如 `00000000-0000-0000-0000-000000000001`）。
- Cookie 值一律构造（如 `TESTSESSION0000000000000001`）；**禁止**复制 `analysis/probe/jar.txt` / `jar2.txt` / `h1.txt` 中的真实会话值。Cookie **名**（`ecology_JSessionid`、`__randcode__`、`__clusterSessionCookieName`、`__clusterSessionIDCookieName`）是协议事实，可出现。
- 服务器地址 `oai.zmc.link` / `47.102.252.167:8080` 为公开样本地址，可出现。
- 账号/用户名/部门用构造值（`testuser` / `测试用户` / `测试部门`）；`userid:1` 为 HAR 公开样本事实，可用。
- RSA 测试密钥由 TASK-04 **运行时生成**，fixture 不存私钥；`rsa_pub` 用占位符。
- `analysis/probe/captcha.jpg` 为真实验证码图片字节，不含凭证，可直接作图片 fixture。

## 1. getLoginForm / loginSetting 变体

### 1.1 基底（[P] form.json 脱敏）

```json
{
  "formItems": [
    {"atype":"account","name":"loginid","label":"登录名","id":"loginid","type":"text"},
    {"atype":"password","name":"userpassword","label":"登录密码","id":"userpassword","type":"password"},
    {"atype":"validatecode","name":"validatecode","label":"请输入验证码","id":"validatecode","type":"text"}
  ],
  "loginSetting": {
    "validateCodeKey": "00000000-0000-0000-0000-000000000001",
    "validateType": "0",
    "openRSA": "0",
    "hasMultiLang": false,
    "hasValidateCode": "1",
    "needforgotpassword": "0",
    "userUsbType": "0",
    "numValidateWrong": "0",
    "showDynamicPwd": "0"
  },
  "qrcode": {
    "loginkey": "00000000-0000-0000-0000-000000000002",
    "text": "ecologylogin:00000000-0000-0000-0000-000000000002,actionName:QR_LOGIN,randomNumber:1000000000,bizSN:-1,em_sys_id:null"
  }
}
```

用途：`get_login_form` 解析（camelCase → LoginSetting 映射）、prepare 正常路径。
对应真实样本：oai.zmc.link（openRSA=0 + 验证码开）。

### 1.2 四象限变体（[C]，基于 1.1 改两个字段）

| 变体 | openRSA | hasValidateCode | 用途 |
|---|---|---|---|
| V-RSA0-CAP0 | "0" | "0" | 明文 + 无验证码：prepare 返回 NoCaptcha，submit 静默路径 |
| V-RSA0-CAP1 | "0" | "1" | 基底原样（oai 样本形态） |
| V-RSA1-CAP0 | "1" | "0" | RSA + 无验证码：自动登录静默 + 双值变换 |
| V-RSA1-CAP1 | "1" | "1" | 47.102.252.167 样本形态（[H] 两台样本表） |

### 1.3 拒绝项变体（[C] + [R] connection.ts:98）

| 变体 | 改动 | 期望 |
|---|---|---|
| V-USB | `userUsbType:"1"`（另测 `"2"`） | `Reject(UsbKey)` |
| V-USB-EMPTY | `userUsbType:""` | **放行**（参考语义：非空且 !="0" 才拒绝） |
| V-DYNPWD | `showDynamicPwd:"1"` | `Reject(DynamicPassword)` |
| V-SLIDER | `hasValidateCode:"1"` + `validateType:"1"` | `Reject(NonImageCaptcha)` |
| V-SLIDER-OFF | `hasValidateCode:"0"` + `validateType:"1"` | **放行**（参考语义：仅验证码开时判 validateType） |
| V-MISSING-SETTING | 删除 `loginSetting` 整个字段 | `LegacyOrInvalid` |
| V-FIELD-MISSING | loginSetting 缺 `numValidateWrong` 等个别字段 | 缺失字段按 "" 处理，不 panic（tech-design §5.8） |

### 1.4 传输层变体（[C] + [H] 老版下限）

- HTTP 404 → `LegacyOrInvalid`；响应为 HTML（`<!DOCTYPE html>…`）→ `LegacyOrInvalid`（非 JSON）。
- 用途：`get_login_form` 老版接口下限判定。

## 2. checkLogin 响应变体

### 2.1 成功（[H] §最终登录协议 4）

```json
{"msgcode":"0","msg":"登录成功","loginstatus":"true","userid":1,"sumpasswordwrong":"0"}
```

期望：`Success{userid:"1"}`（userid 数字转字符串，[R] connection.ts:157 `String(result.userid)`）。

### 2.2 失败（[H] + [R] connection.ts:152）

```json
{"loginstatus":"false","msg":"验证码错误，请重新输入","sumpasswordwrong":"2"}
```

期望：`Failed{msg, sum_wrong:"2"}`；failures += 1。
补充用例（[C]）：
- `msg` 非字符串（如 `msg:123`）→ 回退文案「登录失败，请检查账号、密码和验证码。」（[R] typeof 检查）。
- `msg` 超 200 字符（构造 300 个「错」）→ 截断 200。
- `loginstatus` 缺失 → `String(undefined)!="true"` 语义 → Failed（不 panic）。

### 2.3 额外身份校验（[H] + [R] connection.ts:153）

| 用例 | 响应（loginstatus 均为 "true"） | 期望 |
|---|---|---|
| authUrl | 追加 `"authUrl":"https://oai.zmc.link/sso/auth"` | `ExtraAuthRequired` |
| qysflag 数字 | 追加 `"qysflag":-100` | `ExtraAuthRequired` |
| qysflag 字符串 | 追加 `"qysflag":"-100"` | `ExtraAuthRequired` |
| qysflag 其他值 | 追加 `"qysflag":"0"` | 不触发，继续 remindLogin |

### 2.4 判定顺序（[C]，关键回归用例）

```json
{"loginstatus":"false","msg":"密码错误","sumpasswordwrong":"1","authUrl":"https://oai.zmc.link/sso/auth","qysflag":-100}
```

期望：**Failed**（loginstatus 判定先于 authUrl/qysflag，tech-design §5.8 / [R] 152-153 顺序），
且 failures 计数 +1；不得判 ExtraAuthRequired。

### 2.5 表单字段核对（[H] 13 字段，tech-design §5.8 表）

单测断言 `check_login` 发出的 form 恰含 13 字段：
`islanguid="7", loginid, userpassword, dynamicPassword="", tokenAuthKey="", validatecode, validateCodeKey, logintype="1", messages="", isie="false", appid="", service="", isRememberPassword="false"`。
openRSA=1 时 loginid/userpassword 为变换后值；validateCodeKey 取 setting（无则 ""）。

## 3. remindLogin 变体（[H] §5 + [R] connection.ts:155）

请求体固定 `{logintype:"1", appid:"", service:""}`。

| 用例 | 响应 | 期望 |
|---|---|---|
| 正常放行 | `{"status":"1","isUpPswd":"false","passwdReminder":"0","canpass":"1"}` | Ok |
| status 异常 | `{"status":"0","isUpPswd":"false","passwdReminder":"0","canpass":"1"}` | `ForcePasswordChange` |
| 强制改密 | `{"status":"1","isUpPswd":"true","passwdReminder":"0","canpass":"1"}` | `ForcePasswordChange` |
| 提醒不可跳过 | `{"status":"1","isUpPswd":"false","passwdReminder":"1","canpass":"0"}` | `ForcePasswordChange` |
| 提醒可跳过 | `{"status":"1","isUpPswd":"false","passwdReminder":"1","canpass":"1"}` | Ok |
| 数字类型 | `{"status":1,"isUpPswd":false,"passwdReminder":0,"canpass":1}` | Ok（String() 转换语义） |
| 字段缺失 | `{}` | `ForcePasswordChange`（status 缺失 String!="1"） |

## 4. getAccountList 变体（[H] §6 + [R] connection.ts:116-122）

### 4.1 有效

```json
{"status":"1","data":{"userid":1,"username":"测试用户","deptname":"测试部门"}}
```

期望：`Account{userid:"1", username:"测试用户", deptname:"测试部门"}`（全转字符串）。

### 4.2 无效 / 边界（[C]）

| 用例 | 响应 | 期望 |
|---|---|---|
| status 非 1 | `{"status":"0","data":{"userid":1}}` | `SessionExpired` |
| userid 缺失 | `{"status":"1","data":{"username":"测试用户"}}` | `SessionExpired` |
| data 缺失 | `{"status":"1"}` | `SessionExpired` |
| 数字 status | `{"status":1,"data":{"userid":"1","username":"测试用户","deptname":"测试部门"}}` | Ok（String 转换） |
| 名称缺失 | `{"status":"1","data":{"userid":1}}` | Ok，username/deptname 为 ""（[R] `|| ""`） |

### 4.3 userid 交叉核对（[C]，[R] connection.ts:157-160）

- checkLogin 返回 `userid:1`，getAccountList 返回 `data.userid:"2"` → 清 jar + `AccountMismatch`。
- checkLogin `userid:1`（数字）vs getAccountList `data.userid:"1"`（字符串）→ **一致**（String 化后比较），登录成功。

## 5. GetRsaInfo 与 RSA 变换

### 5.1 响应样例（[H] §最终登录协议 3，rsa_code 为 HAR 公开样本值）

```json
{"rsa_flag":"``RSA``","rsa_pub":"<BASE64_SPKI_PLACEHOLDER>","rsa_code":"716b1486"}
```

`<BASE64_SPKI_PLACEHOLDER>` 由 TASK-04 运行时生成的测试公钥（SPKI DER → base64）填充；**fixture 不存私钥**。

无效变体（[C] + [R] connection.ts:146）：`rsa_pub:""` / `rsa_flag:""` / `rsa_code:123`（非字符串）/ 字段缺失 → `RsaInfo`。
GetRsaInfo 返回 404 且 openRSA=1 → `Reject(Sm2)`（[H] 能力边界：SM2-only 探测语义）。

### 5.2 变换单测建议（[H] + tech-design §5.7）

语义：`base64(PKCS1v15(value + rsa_code))` 顺序拼接各段，末尾追加**一次** `rsa_flag`。

| 用例 | 输入 | 断言 |
|---|---|---|
| 单段等价 | 常规账号/密码（ASCII，<240 字符），2048-bit 测试密钥 | 去掉末尾 rsa_flag 后 base64 解码 → 私钥解密 == `value+rsa_code`；与参考语义逐字节等价（同 padding/同拼接） |
| 双值变换 | openRSA=1 | loginid 与 password **都**变换 |
| 240 分段 | 构造 300 字符 value（+8 字符 rsa_code → 308 字符 → 240+68 两段），**2048-bit 密钥** | 两段分别解密得 full[0..240] / full[240..]；base64 顺序拼接；rsa_flag 仅末尾一次 |
| 分段密钥下限 | 同上输入，1024-bit 密钥（单段上限 117 字节 < 240） | `RsaEncrypt`（不 panic） |
| 坏公钥 | rsa_pub 为非法 base64 / 非法 DER | `RsaEncrypt`，**禁止明文降级**（断言不发出明文表单） |
| 多字节边界 | 240 个中文字符（720 字节 > 245） | `RsaEncrypt`（规格按 chars 分段；记录行为，真实场景不触发） |
| 随机性 | 同输入两次加密 | 密文不同（PKCS1v15 OS RNG），解密结果一致 |

注：分段语义按规格字面实现（整体拼接后分段，tech-design §十 遗留 2）；2048-bit PKCS1v15 单段上限 245 字节，240 字符 ASCII 段可容纳。

## 6. 护栏场景（tech-design §5.9，[R] connection.ts:133-165）

传输层用 mock（OaClient 注入），时钟可注入或用可等待的短间隔策略由 TASK-04 定。

| 场景 | 构造 | 期望 |
|---|---|---|
| 3s 间隔 | 第一次 submit 后立即第二次 | `TooFrequent` |
| 5 次失败冷却 | 连续 5 次 Failed 响应后再 submit | `TooManyFailures{cooldown_secs≈600}`；剩余秒数可查询 |
| 冷却结束 | 推进时钟 10min 后重建引擎 | failures 归零，可正常 prepare/submit |
| 成功归零 | 失败 3 次后成功登录 | failures=0、locked_until=None |
| 失败消费 challenge | prepare → submit（Failed）→ 不 prepare 直接再 submit | `NeedPrepare`（setting 已置 None） |
| 账号变更 | prepare("testuser") → submit("otheruser",…) | `UserChanged` |
| 空字段 | 空 loginid / 空 password / 需验证码时空 code | `EmptyFields` |
| 未 prepare | 新引擎直接 submit | `NeedPrepare` |
| 守卫顺序 | 同时满足多条件（如锁定中 + 空字段） | 按 §5.9 顺序：NeedPrepare → UserChanged → 锁定 → 3s → 空字段 → 明文未确认 |

## 7. 明文警告构造（[C]，两台真实样本均不触发，必须构造）

真实样本：oai = HTTPS+openRSA0（传输层保护，不警告）；47 = HTTP+openRSA1（RSA 保护，不警告）。

| base_url | openRSA | 期望 PrepareOutcome |
|---|---|---|
| `http://47.102.252.167:8080`（构造改 openRSA="0"） | "0" | `plaintext_warning=true` |
| `https://oai.zmc.link` | "0" | false |
| `http://47.102.252.167:8080` | "1" | false |
| `https://oai.zmc.link`（构造改 openRSA="1"） | "1" | false |

叠加用例：HTTP + openRSA0 + hasValidateCode1 → `captcha=Some(..)` 且 `plaintext_warning=true`。
确认链路：未 ack 时 submit → `PlaintextNotAcked`；`ack_plaintext()` 后 submit 放行。

## 8. Cookie 导入导出（tech-design §5.4，值全部 [C]）

构造 jar（模拟 Set-Cookie 写入，参考 probe 观察到的 Cookie 名与 HttpOnly 属性）：

| Cookie 名 | 构造值 | 属性 |
|---|---|---|
| ecology_JSessionid | `TESTSESSION0000000000000001` | HttpOnly、path=/、domain=oai.zmc.link |
| __randcode__ | `00000000-0000-0000-0000-000000000003` | HttpOnly、path=/ |
| __clusterSessionCookieName | `TESTCLUSTER0000000000000001` | path=/、domain=47.102.252.167 |
| __clusterSessionIDCookieName | `00000000-0000-0000-0000-000000000004` | path=/ |

用例：
- `export_json` → `import_json` 往返：四条 Cookie 全保留，HttpOnly/path/domain 不丢。
- 损坏 JSON（`"{not json"`、`"[]"`、空串）→ 空 jar，不 panic（视为会话失效）。
- `clear` 后 export 为空；`cookies(url)` 对匹配 URL 返回 Cookie 头、不匹配返回 None。
- 跨源重定向不携带 Cookie（与 §10 重定向用例联动）。

## 9. 九类能力拒绝逐项判定输入（tech-design §5.8 表，FR-4 全覆盖）

| # | RejectReason / 错误 | 判定输入 | 来源 |
|---|---|---|---|
| 1 | UsbKey | loginSetting `userUsbType:"1"` | [C] §1.3 V-USB |
| 2 | DynamicPassword | `showDynamicPwd:"1"` | [C] §1.3 V-DYNPWD |
| 3 | NonImageCaptcha | `hasValidateCode:"1"` + `validateType:"1"` | [C] §1.3 V-SLIDER |
| 4 | Sm2 | openRSA=1 且 GetRsaInfo 404 | [C] §5.1 |
| 5 | Sso（SsoRedirect） | 302 Location: `https://sso.example.com/login`（跨源） | [C] §10 |
| 6 | ForcePasswordChange | remindLogin 三条件任一（§3） | [C] |
| 7 | ExtraAuth（ExtraAuthRequired） | checkLogin authUrl / qysflag==-100（§2.3） | [C] |
| 8 | EncryptedTrans（预留） | v1 不主动探测；checkLogin 返回加密相关错误文案 → 按 Failed 原样展示服务器 msg | [C]（构造 msg「传输加密已启用」） |
| 9 | Legacy（LegacyOrInvalid） | getLoginForm 404 / HTML / loginSetting 缺失（§1.3/1.4） | [C] |

每项断言：错误变体正确 + Display 为简体中文可操作文案（含「OA 原页面」引导，按 §5.1 表）。

## 10. 重定向与状态码（tech-design §5.6，[R] connection.ts:58-79）

mock 传输层构造响应序列：

| 用例 | 构造 | 期望 |
|---|---|---|
| 303 转 GET | POST → 303 Location 同源 → 200 | 第二跳 GET、无 body |
| 301/302 POST 转 GET | POST → 302 同源 → 200 | 同上 |
| 307/308 保持 | POST → 307 同源 → 200 | 保持 POST + body |
| GET 301/302 保持 GET | GET → 302 同源 → 200 | 保持 GET |
| Location 缺失 | 302 无 Location 头 | `RedirectMissingLocation` |
| 跨源 | 302 Location `https://sso.example.com/` | `SsoRedirect`，且该跳**不携带 Cookie** |
| 超 6 跳 | 7 连 302 同源 | `TooManyRedirects` |
| 401 | 任意请求 401 | `SessionExpired`（联动 on_session_expired 清会话） |
| 403 | 任意请求 403 | `NoPermission` |
| 500 | 任意请求 500 | `HttpStatus(500)` |
| 非 JSON | 200 + HTML body 走 get_json | `InvalidJson` |
| 相对 Location | 302 Location `/wui/index.html`（同源相对路径） | Url::join 正确解析 |

## 11. 验证码素材（[P] + [C]）

- 图片字节：`analysis/probe/captcha.jpg`（真实 JPEG，2424 字节，无凭证）→ fetch_captcha 正常路径 + image 解码。
- mime 白名单（[R] connection.ts:102-103）：`image/jpeg/png/gif/bmp/webp` 放行；`text/html`、缺失 content-type → `CaptchaInvalid`。
- 大小上限：构造 1MiB+1 字节 body → `CaptchaTooLarge`。
- 刷新语义：两次 fetch 的 `seriesnum_` 不同（时间戳）；URL 含 `validateCodeKey`（tech-design §5.8）。

## 12. 启动编排（B+C）分支素材（tech-design §5.10，[C] 组合上述 fixture）

| 分支 | 组合 | 期望 StartupOutcome |
|---|---|---|
| 会话有效 | 钥匙串有 Cookie + getAccountList §4.1 | SessionValid（Cookie 刷新持久化） |
| 静默自动登录 | Cookie 无效 + 有密码 + V-RSA0-CAP0/RSA1-CAP0 + checkLogin 成功 | AutoLoginOk |
| 验证码等待 | Cookie 无效 + 有密码 + hasValidateCode1 | NeedCaptcha{captcha, warning}，密码仅内存预填 |
| 无密码 | Cookie 无效 + 钥匙串无密码条目 | NeedManualLogin{原因} |
| 密码错误不循环 | 自动登录 checkLogin Failed | NeedManualLogin{服务器 msg}，**断言只提交一次** |
| 能力拒绝 | prepare 命中 §9 任一 | Rejected |
| TLS | mock TlsUntrusted | TlsPrompt |
| 网络错误 | mock Network/Timeout | Failed |

登出/401 素材：checkLogout 成功/失败两态（失败仍清本地两条钥匙串条目 + jar）；401 后密码条目**保留**、Cookie 条目删除、不自动重登。