---
task_id: e9-login-v1
stage: TASK-01
author: 主线程（需求分析）
date: 2026-12-25
run_mode: manual
---

# 需求报告：E9 信息采集工具 v1 —— 登录模块

## 1. 背景与目标

用 Rust + GPUI 打造跨平台桌面应用「e9-info」，最终目标是泛微 E9 二次开发信息采集（采集范围用户后续提供）。
**v1 只交付登录能力 + 主窗口骨架**，为后续采集模块铺路。

需求澄清方式：用户显式调用 `mattpocock-skills:grilling` 进行两轮拷问式澄清（2026-12-25），
全部设计分支已走完，用户已确认完整定案（回复"开始"）。澄清记录见 §8。

## 2. 范围

### v1 范围内
- 多环境（E9 服务器）管理：增删改、快速切换
- 完整登录流程：会话验证 → 自动登录 → 验证码交互 → 登录成功
- 会话管理：Cookie 持久化、启动验证、退出登录、401 失效处理
- 凭证安全：OS 钥匙串存密码与会话 Cookie
- TLS：严格校验为默认 + 按环境信任自签证书（指纹固定）
- 主窗口骨架：侧边栏 + 内容区，登录成功后显示账号卡片
- 不支持登录方式的明确拒绝与中文提示

### v1 范围外（明确排除）
- 信息采集功能本体（需求未提供，后续版本）
- USB key、动态密码、滑块/非图片验证码、SM2 国密、SSO/CAS 外部跳转、强制改密流程、请求体传输加密（isEnableEncryptedTrans=true）
- 移动端、Web 端
- 多语言 UI（仅简体中文）
- 老版 E9（VerifyLogin.jsp 时代接口）

## 3. 用户与场景

E9 二开开发者/运维，需要在多个 E9 环境（开发/测试/生产）之间切换操作。
典型场景：启动应用 → 上次环境会话仍有效则直接进入；失效则自动登录；需验证码时输入验证码 → 进入主界面。

## 4. 功能需求

### FR-1 环境管理
- 环境列表：每项含 名称、服务器地址（http/https + 端口）、账号；支持增删改、选择当前环境
- 每环境独立会话（独立 Cookie jar）
- 非敏感配置持久化到系统配置目录 `e9-info/config.json`（环境列表、上次活跃环境、按环境证书信任指纹）
- 密码与会话 Cookie 只进 OS 钥匙串，每环境两条独立条目；**禁止明文落盘、禁止进日志**
- 钥匙串不可用时（如无桌面会话的 Linux）：降级为仅内存 + 明确提示

### FR-2 登录协议（规格以 analysis/har-findings.md 为准，已经三方交叉验证）
1. `POST /api/hrm/login/getLoginForm` `{loginid, langid:"7"}` → loginSetting（validateCodeKey/validateType/openRSA/hasValidateCode/userUsbType/showDynamicPwd/numValidateWrong）
2. hasValidateCode=="1" → `GET /weaver/weaver.file.MakeValidateCode?seriesnum_=<ts>&validateCodeKey=<key>` 取 JPEG 验证码（带会话 Cookie；刷新换 seriesnum_）
3. openRSA=="1" → `GET /rsa/weaver.rsa.GetRsaInfo` → 账号与密码均 `base64(RSA_PKCS1v15(值+rsa_code)) + rsa_flag`；>240 字符分段（每段 240，各段加密后拼接）
4. openRSA=="0" → 明文提交
5. `POST /api/hrm/login/checkLogin`（13 个表单字段，见规格）→ loginstatus=="true" 为成功；失败显示服务器 msg + sumpasswordwrong
6. `POST /api/hrm/login/remindLogin` → status!="1" / isUpPswd=="true" / (passwdReminder=="1" 且 canpass!="1") → 拒绝并提示去 OA 原页面
7. `GET /api/hrm/login/getAccountList` → status=="1" 且 data.userid 存在才算会话有效；取 userid/username/deptname；与 checkLogin 的 userid 交叉核对
- 请求头：X-Requested-With: XMLHttpRequest、Referer: <base>/wui/index.html、Origin: <base origin>、Content-Type: application/x-www-form-urlencoded; charset=UTF-8
- 重定向手动跟随 ≤6 次、仅同源；跳外部 = SSO → 拒绝
- 客户端护栏：登录间隔 ≥3s；单会话失败 ≥5 次暂停（防账号锁定）

### FR-3 启动与自动登录（用户定案 B+C）
- 会话 Cookie 落盘（钥匙串），启动时先用 getAccountList 验证有效性
- 有效 → 直接进入账号卡片
- 无效 → 用钥匙串密码自动登录：服务器无验证码则静默完成；有验证码则预填账号密码、展示验证码等待用户输入
- 钥匙串无密码/密码错误 → 回退到手动登录表单并显示原因

### FR-4 能力边界拒绝（中文提示，引导去 OA 原网页）
- userUsbType!="0"、showDynamicPwd=="1"、validateType!="0"、SM2-only、SSO 外部跳转、强制改密、authUrl/qysflag==-100、isEnableEncryptedTrans=true、老版接口（getLoginForm 404/非预期响应）
- HTTP + openRSA=="0"：醒目警告"密码将明文传输"，允许用户继续

### FR-5 会话管理
- 退出登录：调 OA checkLogout 注销服务端会话 + 清本地 Cookie（含钥匙串中的 Cookie 条目）；checkLogout 失败仍清本地
- 任意请求 401 → 标记会话失效，回到登录态
- 会话 Cookie 只存钥匙串，不写明文文件

### FR-6 TLS 信任
- 默认严格校验
- 每环境可勾选"信任此证书"：记录证书指纹（SHA-256），后续连接校验指纹；指纹变更 → 重新警告要求确认

### FR-7 登录后界面
- 账号卡片：用户名、部门、服务器地址/环境名、会话状态
- 退出登录按钮
- 主窗口骨架：侧边栏（后续采集模块占位）+ 内容区

## 5. 非功能需求

- **技术栈（用户定案）**：Rust + GPUI + gpui-kit；用户看重包体积、流畅度、稳定性
  - release profile：LTO + opt-level="z" + strip（压包体积）
  - HTTP：reqwest + cookie store；RSA：rsa crate（PKCS1v15）；钥匙串：keyring crate
- **平台**：Windows / macOS / Linux 桌面三端；Windows 优先（开发机为 Windows 11，本机只能实测 Windows；mac/Linux 保证编译目标正确，实机验证需用户机器或 CI）
- **中文输入**：GPUI IME 有已知边缘 bug（候选窗定位等），登录表单中文输入必须实测
- **安全**：敏感项（密码/Cookie）不落明文、不进日志；日志脱敏
- **错误提示**：全部简体中文，可操作（告诉用户下一步做什么）
- **UI 语言**：简体中文；登录 langid 固定 "7"

## 6. 技术风险与先行验证（架构方案必须包含）

1. **GPUI executor 与 reqwest/tokio 互操作**：官方文档未覆盖 → 方案须含原型/spike 任务先行验证
2. **GPUI 中文 IME**：Windows 实测登录表单输入
3. **crate 版本时效**：gpui 0.3.0 / gpui-kit 1.1.0 为 2026-12-25 调研结论，设计时须在线复核最新版本与 API
4. **E9 同账号重复登录踢出**：部分 E9 配置会踢掉浏览器会话，E2E 时留意（用户参考项目长期如此使用，预计可接受）
5. **真实 E2E 需用户凭证**：运行时输入，不进代码/日志；自动化测试用 HAR fixture

## 7. v1 验收标准

- [ ] 对 https://oai.zmc.link（openRSA=0 + 验证码）完成真实登录，账号卡片显示正确用户名/部门
- [ ] 对 http://47.102.252.167:8080（openRSA=1 + 验证码）完成真实登录，且出现明文警告（该服务器 openRSA=1 不触发警告，警告逻辑用构造场景单测覆盖）
- [ ] 验证码错误/密码错误：显示服务器错误文案，验证码自动刷新，失败计数与护栏生效
- [ ] 重启应用：会话有效则直接进入；失效则自动登录（无验证码环境静默；有验证码环境等待输入）
- [ ] 退出登录后 Cookie 清除（含钥匙串条目），再启动回到登录态
- [ ] 环境增删改 + 切换，各环境会话隔离
- [ ] 自签证书环境：默认拒连；勾选信任后按指纹放行；指纹变更重新警告
- [ ] 能力边界各拒绝项有对应中文提示（单测覆盖判定逻辑）
- [ ] 密码/Cookie 不出现在任何明文文件与日志中
- [ ] Windows 实测通过；macOS/Linux 交叉编译通过（实机验证除外项须明示）
- [ ] 中文输入法在登录表单实测可用

## 8. 澄清记录（grilling 两轮，2026-12-25）

第一轮：①桌面三端 ②GPUI 优先（包体积/流畅度/稳定性），最终"就用 GPUI" ③采集需求后续提供，v1 只做登录 ④任意 E9 标准账密登录 ⑤允许只读探测 + 补抓 HAR ⑥OS 钥匙串
第二轮：①能力边界照推荐 ②要多环境列表 ③B+C（Cookie 落盘 + 启动验证 + 自动登录 + 验证码等待）④账号卡片 + 骨架 ⑤按环境信任自签证书 ⑥接受现代接口下限 ⑦简体中文
补充实现默认项（用户确认）：Cookie 存钥匙串而非明文文件；退出登录调 checkLogout；config.json 存非敏感配置。
用户于 2026-12-25 回复"开始"确认定案。

## 9. 关键参考材料

| 材料 | 路径 | 说明 |
|---|---|---|
| 登录协议规格（权威） | `E:\WorkSpace\Rust\e9-info\analysis\har-findings.md` | 两份 HAR + 只读探测 + 参考实现三方验证 |
| GPUI 调研 | `E:\WorkSpace\Rust\e9-info\analysis\gpui-research.md` | 平台/ crate / 组件库 / 风险，2026-12-25 |
| 参考实现（协议事实来源） | `E:\WorkSpace\next\e9-workflow-helper\lib\oa\connection.ts` | 已验证可用的 Node 登录实现，含护栏/拒绝逻辑 |
| 参考协议测试 | `E:\WorkSpace\next\e9-workflow-helper\tests\oa-auth.test.mjs` | fixture 测试思路可借鉴 |
| HAR 分析脚本/探测证据 | `E:\WorkSpace\Rust\e9-info\analysis\` | har_summary.py、probe/（Cookie 名、验证码 JPEG 等） |