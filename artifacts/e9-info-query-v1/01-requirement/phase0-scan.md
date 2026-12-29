---
task_id: e9-info-query-v1
stage: PHASE-0
author: 主线程
date: 2026-12-25
run_mode: manual
---

# Phase 0 扫描：流程-建模 HAR 接口接入只读查询

## 1. 原始需求（用户原话摘要）

> 分析 `E:\Download\流程-建模.har`，将里面能用到的接口接入到应用里，允许用户登录后根据对应接口查询对应信息，
> 例如系统角色查询、流程类型查询、流程路径查询、流程表单查询、流程表结构查询、流程节点-action 等查询，
> 然后建模表单-表结构、查询列表、浏览按钮等等；把里面几乎能用到的都整理出来，分门别类接入应用进行查询。

## 2. 代码库扫描结果

- 工程：Rust workspace（`crates/e9-core` 同步协议层 + `crates/e9-app` GPUI 桌面应用）。
- 现有能力：多环境管理、完整登录链路、会话 Cookie 钥匙串持久化、主界面（侧边栏「信息采集」占位 + 账号卡片 + 退出登录）。
- 关键文件：
  - `crates/e9-core/src/http.rs`：`OaClient`（`get/post_form/get_json/post_json`，手动重定向、状态码语义、Cookie jar）。
  - `crates/e9-core/src/session.rs`：`EnvSession { engine, account }`；`LoginEngine.client: OaClient`（`pub`，可复用同一会话 Cookie）。
  - `crates/e9-app/src/app_state.rs`：`RootView`（模式 `Login/Environments/Main`、`run_env_core` 统一 GPUI↔core 桥接、busy 防重入、陈旧性守卫）。
  - `crates/e9-app/src/ui/main_view.rs`：侧边栏 + 账号卡片（唯一主界面）。
  - `crates/e9-core/src/error.rs`：`E9Error` 中文提示（含 `SessionExpired/NoPermission/InvalidJson` 等可复用）。
- 影响面：新增 e9-core 查询 API 模块（接口目录/WeaTable 解析/条件解析）+ e9-app 查询界面（侧边栏分类导航、筛选、动态表格、分页、详情/JSON 查看、错误状态）；不改登录协议。
- 约束：同步 core API、后台 executor 执行；信息采集侧边栏已预留占位；安全约定（不记日志 body/Cookie、会话失效处理）；GPUI 组件有限，动态表格需自绘。

## 3. 大小判定

`size_class = medium`：
- 新增模块 2~3 个（core 查询层、app 状态与视图），端到端多文件改动；
- 接口数量大（非静态 195 组），但统一为「入口 → WeaTable」模式，可抽象成统一目录 + 通用执行器；
- 无数据库/后端变更，无新外部依赖，风险集中在接口契约与 UI 交互。

## 4. HAR 调研结论（详见 `analysis/har-modeling-api-catalog.md`）

- 981 请求 / 195 个非静态接口分组，host `https://oai.zmc.link`，抓包时为系统管理员已登录会话（HAR 无 Cookie，应用复用登录后 jar）。
- 核心数据流：列表入口接口返回 `sessionkey`/`dataKey` → `POST /api/ec/dev/table/datas`（`dataKey,current,pageSize,sortParams`）取 `columns+datas`，`POST /api/ec/dev/table/counts` 取总数。
- 可归类为：系统与角色、流程管理（流程类型/路径/节点 Action/表单与字段结构）、建模引擎（应用/模块/建模表单与表结构/查询列表/浏览按钮/其他）、集成中心（可选只读）。
- 发现写接口与敏感接口：`cube/mode/saveCondition`、`integration/datashow/getDataShowOperation`、`cube/interface/engine/getAuthList`（明文密码）→ 必须排除/脱敏。

## 5. 初步实现方向

1. e9-core 新增只读查询模块：静态查询目录（分类/查询定义/参数元数据）+ 通用执行器（GET/POST JSON、`__random__`、WeaTable 两段式、分页/计数、条件解析、错误映射）。
2. e9-app 主界面升级为「分类导航 + 查询工作台」：左侧分类/条目，右侧筛选表单 + 动态结果表格 + 分页 + 原始 JSON 详情，支持从结果钻取（如应用→模块、路径→节点/表单、角色→成员/权限）。
3. 只读安全边界：不暴露写接口；敏感键掩码；401 回登录态、403/网络/格式错误中文提示。

## 6. 主要风险与待验证项

- `Referer` 路径（HAR 为 `/wui/engine.html`，现有客户端为 `/wui/index.html`）及 `menuIds/menuPathIds` 服务器相关性。
- 部分列表入口筛选参数与 `conditioninfo` domkey 的精确对应需在实现/真实环境验证。
- 大响应（80–100KB 表单条件）解析性能与 GPUI 表格虚拟化/滚动表现。
- 动态表格列来自响应 `columns`，需兼容隐藏列、`randomField*` 辅助列与 HTML span。
- 真实服务器回归受凭证/权限限制：自动化测试以脱敏 HAR fixture 为主，真实环境 E2E 为人工门禁。
