# oa-info —— 泛微 OA（E9 / E10）信息采集工具

Rust + GPUI 打造的跨平台桌面应用，面向 E9 二开开发者/运维，支持在多个 E9 环境（开发/测试/生产）之间管理与切换。
**v1 交付登录能力与主窗口骨架**（侧边栏 + 账号卡片），信息采集模块在后续版本提供。

- 多环境管理：增删改、快速切换，每环境独立会话（独立 Cookie jar）
- 完整登录链路：启动会话验证 → 自动登录 → 验证码交互 → 登录成功（B+C 策略）
- 凭证安全：密码与会话 Cookie 只进 OS 钥匙串；TLS 默认严格校验，支持按环境信任自签证书（SHA-256 指纹固定）
- 能力边界：USB key / 动态密码 / 滑块验证码 / SM2 / SSO / 强制改密等不支持的登录方式给出简体中文拒绝提示，引导去 OA 原页面
- UI 仅简体中文；登录 langid 固定 "7"

## 工程结构

```text
e9-info/
├── Cargo.toml                  # workspace：crates/e9-core + crates/e9-app
├── crates/
│   ├── e9-core/                # 协议/安全/编排层（同步 API，无 GUI 依赖，可独立单测）
│   └── e9-app/                 # GPUI 桌面应用（bin 名：oa-info）
├── spike/                      # 一次性技术原型（独立 crate，不入 workspace，CI 不构建）
└── analysis/ artifacts/        # 协议调研与流程产物（不参与编译）
```

技术栈：gpui-kit 1.1.0（钉住 gpui 0.3.0）、reqwest 0.13（blocking + rustls/aws-lc-rs）、
rsa 0.10（PKCS1v15）、keyring 4.2、cookie_store 0.22。release profile：LTO fat + opt-level "z" + strip（包体积优先）。

## 查询工作台（v2）

v2 在既有登录能力之上新增**只读查询工作台**：登录成功后复用当前环境会话（同一 Cookie jar），
在左侧边栏按四大分类导航查询流程/建模后台数据（共 155 条只读查询条目）。

### 四类查询能力

| 分类 | 条目数 | 覆盖内容 |
|---|---|---|
| 系统与角色 | 20 | 角色列表（条件筛选）、角色详情/功能权限/机构权限/成员、权限组、组织树、角色/权限组权限检查、流程首页统计 |
| 流程管理 | 44 | 流程类型；流程路径列表/树/页签/基础信息/流程图 XML/功能管理/编号规则/显示属性/数据输入/浏览数据定义/提醒/水印/附件/请求日志/自定义页面；节点列表/编辑列表/节点前-后附加操作/Action 外部接口条件与表单；公共选择项列表/选项；表单页签/基本信息/字段列表（表结构）/字段查询条件/字段详情 |
| 建模引擎 | 60 | 应用树/详情；模块列表/详情/权限/默认值/联动/字段触发/页面扩展/布局/字段授权/触发流程/关联流程/批量导入/查询条件；建模表单列表/子表/字段元信息/字段分页（表结构）/索引/数据源；查询列表清单/详情/页签/脚本/快捷搜索/自定义按钮/字段设置/字段分页/统计/权限/批量设置/合并行；浏览按钮清单/详情/列表项/字段入口/字段分页/按钮信息；模式树/提醒/资源/看板/自定义页面/接口引擎/字体/二次密码/许可与权限检查 |
| 集成中心 | 31 | 首页应用；数据源列表/条件/表单；LDAP 列表/自定义接口/用户账号及其条件与字段；调度任务列表/条件/表单；流程接口注册列表/条件；数据展示列表/条件/表单；待办中心系统/流程类型/流程列表及其条件与表单；待办推送发送列表/条件/查询条件命令；HR 同步设置/数据同步表单 |

### 交互与展示

- 左侧边栏：账号信息 + 四大分类可展开条目；右侧为查询工作台。
- 筛选：优先使用接口返回的条件元数据生成筛选项（INPUT 输入框 / SELECT 选项按钮组 / BROWSER 文本输入），支持必填标注、查询、重置。
- 结果：动态表格（列取自响应 `columns`，过滤隐藏列与 `randomField*` 辅助列；ByPage 类接口按 `columns_hint` 建列）；单元格取纯字段值、不渲染 HTML；分页（上一页/下一页、每页 10/20/50/100、总数）；空态与中文错误提示。
- 详情与钻取：点击行 → 右侧「选中行详情」JSON + 钻取按钮（如 角色→功能权限/机构权限/成员/详情；路径→节点/表单字段/流程图 XML；应用→模块/表单/查询列表/浏览按钮）；支持面包屑与「返回上级」；「原始 JSON」查看整包响应。
- 会话：401 → 清会话并回登录态；403/超时/网络/非 JSON/业务失败显示中文提示；busy 防重入；登出/切换环境/会话失效/登录成功清空查询状态。

### 只读边界

- 155 条目录全部为只读查询：不含任何新增/保存/删除/修改/启用禁用/配置变更接口，不含返回明文密码的接口（清单与排除项见 API 文档 §5）。
- 执行器仅调用 `POST /api/ec/dev/table/datas` 与 `POST /api/ec/dev/table/counts` 两个统一只读表格接口（WeaTable 两段式）；不调用 `table/checks`、`table/pageSize`。
- 敏感键掩码：键名小写含 `password`/`passwd`/`secret`/`token`/`authorization`/`cookie`/`privatekey` 或以 `pwd` 结尾的值，在单元格、选中行 raw、整包 raw 中统一显示 `******`。
- 日志约束沿用 v1：不记录 body、表单值、query 参数值、Cookie；会话 Cookie 不落新文件（仍只由既有钥匙串条目管理）。

### 目录结构（v2 新增/修改）

```text
crates/e9-core/src/query/          # 查询核心（无 GUI 依赖，可独立单测）
├── types.rs                        # QueryItem/Pipeline/EntryKey/Drill/QueryOutcome 等类型
├── mask.rs                         # 敏感键判定与递归掩码（MASK = "******"）
├── parse.rs                        # 响应解析纯函数（WeaTable/Rows/AppTree/Tabs/Detail/Conditions）
├── exec.rs                         # 通用执行器（参数合并、GET __random__、WeaTable 两段式、钻取参数）
├── catalog.rs                      # 聚合与查找：all_items/find/items_in/count
├── catalog_system.rs               # 系统与角色 20 条
├── catalog_workflow.rs             # 流程管理 44 条
├── catalog_cube.rs                 # 建模引擎 60 条
└── catalog_integration.rs          # 集成中心 31 条

crates/e9-app/src/
├── query_state.rs                  # QueryWorkbenchState（筛选/分页/钻取/JSON 面板状态）
└── ui/query_view.rs                # 查询工作台界面（筛选、动态表格、分页、钻取与 JSON 详情面板）
```

（另：`http.rs` 增加 `QUERY_REFERER` 与 `*_with_referer`；`error.rs` 增加 `QueryFailed`/`MissingParam`/`UnexpectedResponse`；`app_state.rs`/`ui/main_view.rs` 接入查询处理器与侧边栏导航。）

### 运行与验证

```bash
cargo run -p e9-app                      # 运行桌面应用
cargo test -p e9-core                    # 协议/查询目录/解析/执行器单测
cargo clippy --workspace -- -D warnings  # 静态检查
cargo build --release                    # 发布构建
```

### 已知限制

- `Referer: /wui/engine.html` 与 `menuIds/menuPathIds=10001,10023,120` 为 HAR 观测值，可能随服务器配置变化（集中定义在常量/目录固定参数中，真实环境需核对；若路径列表为空请记录现象）。
- 条件元数据 `domkey` 与入口筛选参数直接同名透传；个别接口若不一致需在真实环境核对后调整目录参数。
- 流程图仅提供 XML 文本 + JSON 详情，不做图形化渲染；表结构 = 表单字段列表 / 索引信息，不导出数据库 DDL。
- 部分接口 HAR 样本为空（如待办中心系统列表、树数据），空结果正常显示空态。
- 真实 E9 环境 E2E 为人工门禁（凭证运行时输入，不落盘、不进日志）：清单草稿见 `artifacts/e9-info-query-v1/03-code/e2e-checklist-draft.md`。

### 接口文档

接入的 155 条远程 E9 只读接口契约（通用约定、WeaTable 两段式、条件元数据、错误映射、掩码规则、排除清单、完整 id 清单）见 `artifacts/e9-info-query-v1/03-code/api-docs.md`。

## 构建与运行

工具链：stable Rust ≥ 1.88（`rust-toolchain.toml` 已钉 stable 通道，rustup 自动安装）。

### Windows（开发机，优先实测平台）

```bash
cargo build --release          # 产物：target/release/oa-info.exe
cargo run -p e9-app            # 调试运行
```

aws-lc-rs（rustls 的密码学后端）在 Windows x86_64 从源码构建需要 **CMake 与 NASM**
（已从 aws-lc-sys 0.48 README 核实）。两种满足方式任选：

1. 安装 NASM（<https://www.nasm.us/>，加入 PATH）+ CMake（VS 构建工具通常自带）；
2. 不装 NASM：设置环境变量 `AWS_LC_SYS_PREBUILT_NASM=1`，使用 crate 内置预编译 NASM 目标文件
   （仅 x86_64、非 FIPS 场景可用）。

若 aws-lc-rs 构建仍失败，备选降级为 rustls ring provider（接口不变，仅 provider 替换）——以 spike 结论为准。

### macOS

```bash
rustup target add aarch64-apple-darwin
cargo check --target aarch64-apple-darwin    # 本机（Windows）仅类型检查，不链接
```

完整构建与产物由 CI（macos-latest）完成。**实机运行验证为明示除外项**：需用户 macOS 机器实测
（窗口/Metal 渲染、钥匙串访问、中文输入），v1 验收只要求交叉编译/CI 构建通过。

### Linux

```bash
rustup target add x86_64-unknown-linux-gnu
cargo check --target x86_64-unknown-linux-gnu   # 本机仅类型检查
```

完整构建由 CI（ubuntu-latest）完成；实机运行验证同样为明示除外项。
本机完整链接构建需安装下列系统依赖（与 CI 一致，见 `.github/workflows/build.yml`）：

```bash
sudo apt-get install -y \
  libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev libx11-xcb-dev \
  libwayland-dev libvulkan-dev mesa-vulkan-drivers \
  libfontconfig1-dev libfreetype-dev pkg-config cmake
```

依据 gpui 0.3.0 / gpui_platform_linux 0.3.0 crate 源码核实：
- 构建期必需：`libxcb1-dev`（x11rb allow-unsafe-code 链接 libxcb）、`libxkbcommon-dev` /
  `libxkbcommon-x11-dev`（xkbcommon crate）、`libfontconfig1-dev`（cosmic-text 默认 fontconfig 后端）、
  `pkg-config`、`cmake`（aws-lc-sys）。
- 预防性/运行期：`libx11-xcb-dev`（Xlib/XCB 互操作，未直接核实到链接点，标注待验证）、
  `libwayland-dev`（wayland-backend 走 dlopen，运行期需 libwayland-client/cursor）、
  `libvulkan-dev` + `mesa-vulkan-drivers`（wgpu/ash 运行期 dlopen libvulkan，mesa 提供软件渲染兜底）、
  `libfreetype-dev`（fontconfig 依赖链）。

### Linux 显示后端：x11 与 wayland

按 gpui_platform_linux 0.3.0 源码核实（修正早期"互斥 feature"的假设）：

- `x11` 与 `wayland` 是**可共存的独立 feature，并非编译期互斥**；该 crate 默认两者全开。
- gpui-kit 1.1.0 默认 features 含 `x11`，且其对 gpui_platform 的依赖声明固定启用 `wayland`——
  即 **v1 默认构建同时带 X11 与 Wayland 两个后端**。
- 运行期自动选择：`WAYLAND_DISPLAY` 非空 → Wayland；否则 `DISPLAY` 非空 → X11；都无 → headless。
  无需用户手动指定；X11 会话下即走 X11。
- 如需仅 X11 的裁剪构建（省体积）：gpui-kit 1.1.0 无法经 feature 关掉 wayland（依赖声明固定启用），
  需绕过 gpui-kit 直接依赖 `gpui_platform`（default-features = false，features 只开 x11 等）。
  v1 不做此裁剪，记录为后续优化项。

## 钥匙串与降级

- 密码与会话 Cookie 的唯一持久化通道是 OS 钥匙串（Windows 凭据管理器 / macOS Keychain /
  Linux secret-service），每环境两条独立条目（`{env_id}:password` / `{env_id}:cookies`）。
- 启动时写/读/删探针探测钥匙串可用性。**不可用时（如无桌面会话的 Linux）自动降级为仅内存保存**，
  界面常驻横幅提示「系统钥匙串不可用，凭证仅保存在内存，重启后需重新登录」。
- 运行中钥匙串突然失败（如 Linux 锁屏后 secret-service 拒绝）：该次操作降级写内存并一次性提示，不崩溃。

## 安全约定

- 密码 / Cookie **只进 OS 钥匙串**；`config.json` 只存非敏感配置（环境列表、上次活跃环境、证书信任指纹）。
- 凭证不进日志：日志只记录事件名、请求 method + path（去 query）、状态码、错误变体；
  不记录表单值、Cookie 头、响应 body。
- TLS 默认严格校验（OS 信任库）；信任自签证书按叶子证书 SHA-256 指纹在**握手期**固定校验；
  首次信任（TOFU）捕获指纹时不发送任何应用数据；指纹变更必须重新显式确认。
- HTTP + openRSA=0 的环境提交前弹醒目明文警告，用户确认后才发送；RSA 加密失败禁止静默降级明文。
- 真实凭证只在运行时输入，不进代码、日志、测试 fixture（自动化测试全部用脱敏/构造数据）。
- 护栏：登录间隔 ≥3s；单会话失败 ≥5 次冷却 10 分钟（防账号锁定）。

## 配置与日志位置

`dirs::config_dir()/oa-info/`（自动兼容迁移旧版 `e9-info/`）：

| 平台 | 路径 |
|---|---|
| Windows | `%APPDATA%\oa-info\`（如 `C:\Users\<user>\AppData\Roaming\oa-info\`） |
| macOS | `~/Library/Application Support/oa-info/` |
| Linux | `~/.config/oa-info/` |

内含 `config.json`（非敏感配置，原子写；损坏自动备份为 `.bak` 并重建）与 `logs/`（脱敏日志）。

## CI

`.github/workflows/build.yml`：windows-latest / macos-latest / ubuntu-latest 三端矩阵，
`cargo build --release` + `cargo clippy --workspace -- -D warnings` + 产物上传（actions/upload-artifact）。
只构建主 workspace；`spike/` 为独立 crate 不参与 CI。

## 测试

- 协议层单测（e9-core，无 GUI）：fixture 素材见 `artifacts/e9-login-v1/03-code/fixtures-source.md`。
- 真实服务器 E2E 为人工门禁：清单见 `artifacts/e9-login-v1/03-code/e2e-checklist-draft.md`。
  样本服务器：`https://oai.zmc.link`（openRSA=0 + 图片验证码）、`http://47.102.252.167:8080`（openRSA=1 + 图片验证码）。