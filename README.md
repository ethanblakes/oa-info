# oa-info —— 泛微 OA（E9 / E10）信息采集与 MCP 桌面工作台

Rust + GPUI 打造的跨平台桌面应用，面向泛微 E9 / E10 二开开发者与运维人员，提供多环境会话管理、只读查询工作台、离线快照导出与挂载、客户代码仓（Git/SVN）与 E9 日志直查，以及面向 AI 编程助手的内置 **MCP (Model Context Protocol)** 服务。

## 核心能力

- **多环境与双版本管理（E9 / E10）**：
  - 增删改、快速切换，每环境独立 Cookie Jar 与后台保活；
  - 完整登录链路（启动会话验证 → 静默自动登录 → 验证码交互），支持 OpenAI 兼容视觉模型验证码自动识图填充；
  - E10 多租户列表与免密切换；
  - 能力边界防护：USB key / 动态密码 / 滑块验证码 / SM2 / SSO / 强制改密等给出简体中文提示。
- **内置 MCP Streamable HTTP 服务（默认 `http://127.0.0.1:18900/mcp`）**：
  - 供 Claude / Cursor / Antigravity / Cline 等 AI 助手直连已登录的 E9 / E10 或离线快照环境；
  - E9 与 E10 对称只读工具自动路由（`e9_list_queries` / `e9_query` / `e9_workflow_overview` / `e9_list_ecode` / `e9_get_ecode` 同时兼容 E9 与 E10，并保留 `e10_*` 兼容别名）；
  - 可控写入权限（默认可随时切换为只读）：支持 E9 自定义 Action 注册、节点附加操作挂载/启停与流程表单 JS 保存；
  - 业务数据分级审批闸门（默认全部关闭）：AI 访问人员信息/流程实例/建模数据时，事件驱动唤醒桌面端弹窗审批（支持 5 秒倒计时免责声明开启免询问）；
  - 远程只读代码仓工具（`e9_repo_*` 自动兼容 Git 裸仓与 SVN，复用本地 SSH / TortoiseSVN 缓存，认证失败弹窗并可选存钥匙串）；
  - E9 二开/系统日志只读工具（`e9_log`，默认关闭）：支持历史归档日期探测、HTTP Range 秒读尾部与断点续传本地缓存检索。
- **只读查询工作台**：内置 161+ 条 E9 查询目录（系统与角色 / 流程管理 / 建模引擎 / 集成中心）与 E10 查询目录，支持条件筛选、分页、钻取、面包屑与脱敏 JSON 查看。
- **离线快照导出与回放（`.zip`）**：支持断点续传与进度条，导出包「一包两用」——既可直接解压供 AI IDE 阅读，也可导回外网 `oa-info` 挂载为只读离线环境与 MCP 数据源。
- **桌面端体验与自更新**：
  - Windows 单实例保护 + 系统托盘常驻保活 + 优雅退出；
  - 应用内自动检测更新（支持 HTTP Range 断点续传与 SHA-256 完整性校验）；
  - 启动自动日志轮转（保留最近 4 份）与设置中心一键清理本地缓存（Git 裸仓 / 日志缓存）。

## 安全约定

- **凭证唯一持久化通道**：密码、Cookie、AI API Key、Git/SVN 凭证仅存 OS 钥匙串（Windows 凭据管理器 / macOS Keychain / Linux secret-service），超长 Cookie 自动 gzip + 分片存储；钥匙串不可用时降级为仅内存并常驻横幅提示。
- **本地 MCP 防护**：仅监听 `127.0.0.1` 回环地址；严格校验 `Host`（防 DNS Rebinding）与 `Origin`（禁止外部网页跨源 CSRF 调用，不返回通配 CORS）；限制并发连接数、请求头大小与 body 大小，支持 `Transfer-Encoding: chunked` 与 `Mcp-Session-Id`。
- **子进程与传输安全**：OA 链路默认严格 TLS 校验 + 按环境自签证书 SHA-256 握手期固定（TOFU 零数据外发）；Git/SVN 子进程凭证通过环境变量 / stdin 传递，不暴露在进程命令行参数中。
- **脱敏与掩码**：敏感键名（`password` / `secret` / `token` / `authorization` / `cookie` / `privatekey` / `*pwd` 等）统一掩码为 `******`；日志不记录表单值、Cookie 与响应体。

## 工程结构

```text
e9-info/
├── Cargo.toml                            # workspace：crates/e9-core + crates/e9-app
├── crates/
│   ├── e9-core/                          # 协议/安全/编排/查询/快照/代码仓/日志/更新核心库（无 GUI）
│   │   └── src/
│   │       ├── config.rs                 # 非敏感配置读写 + 本地缓存统计与清理
│   │       ├── secrets.rs                # OS 钥匙串封装（透明分片）+ 内存降级
│   │       ├── tls.rs / http.rs          # 严格 TLS / 指纹固定 / 同源重定向客户端
│   │       ├── login.rs / session.rs     # 登录状态机 / B+C 编排 / 静默重登协调器
│   │       ├── e10.rs                    # E10 登录、多租户、查询与表单/e-code 解析
│   │       ├── query/                    # 161+ 条 E9 查询目录、掩码、解析与通用执行器
│   │       ├── write_ops.rs              # E9 Action 与流程表单 JS 写入操作
│   │       ├── snapshot.rs               # 离线快照导出与回放引擎
│   │       ├── git.rs / svn.rs           # 远程只读 Git / SVN 仓库直查
│   │       ├── log.rs                    # E9 日志探测、Range 尾部读取与缓存检索
│   │       ├── captcha_ai.rs             # OpenAI 兼容多模态验证码识图
│   │       └── updater.rs                # 跨平台流式自更新与 SHA-256 校验
│   └── e9-app/                           # GPUI 桌面应用（bin 名：oa-info）
│       └── src/
│           ├── main.rs                   # 单实例入口、日志轮转与窗口初始化
│           ├── tray.rs                   # Windows 系统托盘、单实例唤醒与优雅退出
│           ├── app_state/                # RootView 按领域拆分（登录/查询/审批/快照更新）
│           ├── mcp/                      # MCP 服务（server / registry / tools / guide）
│           ├── query_state.rs            # 查询工作台状态
│           └── ui/                       # GPUI 界面视图与对话框
├── spike/                                # 一次性技术原型（不入 workspace）
└── analysis/ artifacts/                  # 协议调研与设计产物
```

## 构建、测试与验证

工具链：stable Rust ≥ 1.88（`rust-toolchain.toml` 已钉定）。

```bash
cargo run -p e9-app                       # 调试运行桌面应用
cargo test --workspace                    # 运行核心库与应用层自动化单测
cargo clippy --workspace -- -D warnings   # 静态检查（零警告门禁）
cargo build --release                     # 发布构建（产物：target/release/oa-info.exe）
```

### 平台构建说明

- **Windows（主力实测平台）**：`aws-lc-rs` 需 CMake + NASM，或设置 `AWS_LC_SYS_PREBUILT_NASM=1`。
- **macOS / Linux**：支持跨平台构建与 CI 三端矩阵发布（`.github/workflows/build.yml`）。Linux 本地链接需安装 `libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev libx11-xcb-dev libwayland-dev libvulkan-dev mesa-vulkan-drivers libfontconfig1-dev libfreetype-dev pkg-config cmake`。

## 配置、日志与缓存位置

- **配置与日志**：`{config_dir}/oa-info/`（Windows 为 `%APPDATA%\oa-info\`，macOS 为 `~/Library/Application Support/oa-info/`，Linux 为 `~/.config/oa-info/`）
  - `config.json`：非敏感配置（原子写，损坏自动备份 `.bak`）
  - `logs/app.log`（及轮转历史 `app.log.1`..`app.log.4`）：脱敏运行日志
- **本地缓存**：`{cache_dir}/oa-info/`（含 `git-cache/` 与 `log-cache/`，可在「设置 → 系统与更新」一键清理）
