---
task_id: e9-info-query-v1
stage: TASK-03
author: 开发工程师
date: 2026-12-25
run_mode: manual
---

# 泛微 E9 流程-建模只读查询接口文档（e9-info v2 接入清单）

> 本文档记录 **e9-info v2 查询工作台**接入的远程泛微 E9 只读查询接口契约（共 **155** 条，系统与角色 20 / 流程管理 44 / 建模引擎 60 / 集成中心 31）。
> 权威来源：`02-design/tech-design.md` §五、§六、§七；请求/响应证据：`analysis/har-modeling-api-catalog.md`；实现目录：`crates/e9-core/src/query/catalog_system.rs`、`catalog_workflow.rs`、`catalog_cube.rs`、`catalog_integration.rs`。
> 本应用**不新增本机对外 HTTP API**；本文档描述的是被接入的远程 E9 接口，供开发者、测试与运维核对。
>
> **只读声明**：清单内全部条目均为只读查询；不含任何写接口（新增/保存/删除/修改/启用禁用/配置变更）；不含返回明文密码的接口。
> **示例说明**：文中所有请求示例的参数值均为占位值（`<...>`），**不含任何真实凭证、Cookie、账号或生产数据**。

---

## 1. 通用约定

### 1.1 基础地址与认证

| 项 | 约定 |
|---|---|
| Base URL | 取当前活跃环境的服务器地址（用户在环境管理中配置，如 `https://<oa-host>` / `http://<oa-host>:<port>`）；**不硬编码 IP/端口**，文档示例中的 `https://<oa-host>` 均为占位。 |
| 认证方式 | 登录后由 `OaClient` 的 Cookie jar 在每次请求中**自动携带登录会话 Cookie**（请求头 `Cookie`）。查询工作台直接复用当前 `EnvSession.engine.client`，**不读写、不导出、不落盘新的凭证文件**。 |
| 会话失效 | 任意请求返回 HTTP 401 → `E9Error::SessionExpired` → 应用清理会话并回到登录界面（复用既有 `on_session_expired`）；HTTP 403 → `E9Error::NoPermission`。 |
| 凭证规则 | 真实账号/密码/验证码只在登录界面运行时输入；不进入代码、日志、fixture、文档示例与测试数据。 |

### 1.2 请求头

| 请求头 | 值 | 适用 | 说明 |
|---|---|---|---|
| `X-Requested-With` | `XMLHttpRequest` | 全部 | 标识 AJAX 请求 |
| `Referer` | `<base>/wui/engine.html` | 全部查询 | 对应常量 `QUERY_REFERER = "/wui/engine.html"`；仅允许以 `/` 开头的同源相对路径（`normalize_referer`），非法值（绝对 URL、`//` 协议相对）回退登录 Referer `/wui/index.html`。登录链路仍使用 `/wui/index.html`，不受影响。 |
| `Origin` | `<base 的 scheme://host[:port]>` | 全部 | 与基地同源 |
| `Content-Type` | `application/x-www-form-urlencoded; charset=UTF-8` | 仅 POST | 表单编码，UTF-8 |
| `Accept` | `application/json, text/javascript, */*; q=0.01` | 全部 | 接受 JSON/文本响应（E9 多以 `text/plain` 包裹 JSON，统一按 JSON 解析） |
| `Cookie` | 会话 Cookie | 全部 | 由 Cookie jar 自动携带，不手工拼接，不记录到日志 |

### 1.3 GET `__random__` 规则

- 所有 **GET** 查询统一在查询串末尾追加 `__random__=<毫秒时间戳>`（Unix 纪元毫秒，`SystemTime::now().duration_since(UNIX_EPOCH).as_millis()`，失败取 0），用于防缓存。
- 有其他参数时：`<path>?k1=v1&k2=v2&__random__=<毫秒时间戳>`（参数经 URL 编码）。
- **无其他参数时**：`<path>?__random__=<毫秒时间戳>`。
- **POST** 请求不追加 `__random__`（参数全部走表单体；HAR 中 POST 表单以业务参数为准）。

### 1.4 POST 表单

- 请求体为 `application/x-www-form-urlencoded; charset=UTF-8` 编码的键值对（`k1=v1&k2=v2`）。
- 参数顺序：`fixed`（固定参数，不可被用户筛选覆盖）→ `params`（必填/可填参数，用户输入值 > 默认值 > `default_from`）→ 其余用户筛选（条件字段等，跳过已存在键）。
- 空值参数按空串发送（如 `targetName=`），表示「全部/不限定」。

### 1.5 WeaTable 两段式

绝大多数列表条目为「入口接口 + 统一表格接口」两段式：

**第一段：入口请求**（条目自身的方法与路由）

- 入口响应返回 `dataKey`/`sessionkey`，按 `EntryKey` 四种形态解析：

| EntryKey | 入口响应形态 | 取值 |
|---|---|---|
| `TopSessionkey` | `{"sessionkey":"<uuid>_<hash>", ...}` | 取顶层 `sessionkey` |
| `TopDataKeyString` | `{"datas":"<dataKey>", ...}` | 取顶层 `datas` 字符串作为 `dataKey` |
| `TypedDatasString` | `{"type":1, "datas":"<dataKey>", ...}` | 取 `datas` 字段作为 `dataKey` |
| `NestedDataSessionkey` | `{"data":{"sessionkey":"<uuid>_<hash>", ...}}` | 取 `data.sessionkey` |

- 若入口响应为失败状态（见 §3 `QueryFailed` 判定），直接报 `QueryFailed{msg}`；若取不到 key 且无失败信息 → `UnexpectedResponse`。
- 入口响应内可能内嵌条件元数据（如 `wf.form.select.list` 的 `conditioninfo`），会被解析为筛选字段。

**第二段：取数 + 计数**

| 步骤 | 请求 | 表单字段 | 响应 | 说明 |
|---|---|---|---|---|
| 取数 | `POST /api/ec/dev/table/datas` | `dataKey=<key>`、`current=<页码，1 起>`、`sortParams=[]`、`pageSize=<每页条数>` | `{columns:[{dataIndex,title,display,hide,...}], datas:[{...}], pageSize, status}` | `columns` 定义列；`datas` 为行数组；行内 `<col>span` 为 HTML 渲染值（不直接渲染），业务值在 `<col>` |
| 计数 | `POST /api/ec/dev/table/counts` | `dataKey=<key>` | `{count, status}` | `count` 可为数字或数字字符串；counts 非 401 失败时降级 `total = None`（不中断取数）；401 仍按 `SessionExpired` 上抛 |

两个第二段请求同样带 `Referer: /wui/engine.html` 与 `X-Requested-With` 等请求头；响应先做失败状态判定（`QueryFailed`），再解析表格。

**分页语义**

- `current` 从 **1** 起；每页条数可选 10/20/50/100，默认 20（`DEFAULT_PAGE_SIZE`），以响应 `pageSize` 为准回显。
- 首次查询（`page = 1` 且无 `data_key`）：先走入口取 `dataKey` → `table/datas` → `table/counts`，结果中带回 `data_key` 作为分页游标。
- 翻页（上一页/下一页/跳页）：**复用** 上一次的 `data_key` 与最近一次筛选 `last_filters`，**跳过入口**，直接请求 `table/datas` + `table/counts`。
- 筛选条件变化、点击「查询」、切换每页条数、重置：重新走入口获取新的 `data_key`（从第 1 页开始）。
- 执行器**不调用** `POST /api/ec/dev/table/pageSize`（分页大小通过 `datas` 的 `pageSize` 字段传递）；**不调用** `POST /api/ec/dev/table/checks`（勾选校验，查询场景无意义）。

**列与单元格解析规则**

- 列：`columns[]` 中 `dataIndex` 非空；排除 `display == "false"`、`hide == true/"true"` 的列；排除 `dataIndex` 以 `randomField` 开头的辅助列（`randomField0..N`、`randomFieldId`）；`title` 为空时回退 `dataIndex`。
- 若过滤后无有效列（或仅剩辅助列，典型于 ByPage 类接口 `columns` 仅含 `randomFieldId`）：优先用该条目的 `columns_hint`（提示列名）建列；仍不就绪则用行对象的非辅助标量键。
- 行：单元格按列 `dataIndex` 取纯值（标量转字符串）；纯值缺失时回退 `datas[i]["<col>span"]` 去 HTML 标签后的纯文本；敏感列（键名命中 §1.7）一律显示 `******`。
- `raw`（整包响应）与 `TableRow.raw`（选中行）在解析边界即完成递归掩码后交付 UI。

### 1.6 条件元数据（筛选字段）

- 来源：专用条件条目（多数 `*Condition*` / `getCondition*` 接口，`pipeline = Conditions`）或入口响应内嵌。
- 元数据数组查找顺序：在响应**顶层**或 **`data`** 下依次查找键 `conditioninfo` → `formField` → `condition` → `conditions`（LDAP 类为 `data.condition`）。
- 分组与项结构：

```json
[
  {
    "title": "<分组标题>",
    "defaultshow": true,
    "items": [
      {
        "label": "<字段显示名>",
        "domkey": ["<筛选参数键>"],
        "conditionType": "INPUT | SELECT | SELECT_LINKAGE | BROWSER | ...",
        "options": [
          { "key": "<选项值>", "showname": "<选项显示名>", "selected": false, "visible": true }
        ],
        "hide": false,
        "belong": ""
      }
    ]
  }
]
```

- 映射规则：

| 元数据字段 | 工作台字段 | 规则 |
|---|---|---|
| `title` | 分组标题 `ConditionGroup.title` | 缺省为 `None`（元素直接含 `domkey` 时为单字段组） |
| `label` | `ConditionField.label` | 缺失依次回退 `domkey[0]` → `"未命名"` |
| `domkey[0]` | `ConditionField.key` | `domkey` 为数组取首项，为字符串直接使用 |
| `conditionType` | `ConditionField.kind` | `INPUT` → `Input`；包含 `SELECT`（如 `SELECT` / `SELECT_LINKAGE`）→ `Select`；包含 `BROWSER` → `Browser`；其余 → `Other` |
| `options[].showname` / `options[].key` | 选项标签 / 值 | `visible == false` 的选项跳过；`selected == true` 作为初始选中值 |
| `hide == true` 或 `belong == "MOBILE"` | — | 跳过该字段（不展示） |

- 条件字段的 `key`（即 `domkey[0]`）**直接作为同值键**透传进入口请求的筛选参数（与 HAR 行为一致）；`fixed` 常量参数不可被覆盖；条件字段已覆盖的筛选键不在条目 `params` 中重复声明。
- `pipeline = Conditions` 条目（如「角色查询条件」）本身以表格展示条件元数据：列为「分组 / 标签 / 字段键 / 类型 / 可选值」（可选值形如 `key=showname; ...`，截断 120 字符）。
- 作用域参数（如 `roleId`、`workflowId`）未填写时：条件预取返回空条件（非致命），由主查询的 `MissingParam` 提示必填。

### 1.7 敏感键掩码规则

- 掩码占位常量 `MASK = "******"`。
- 敏感键判定（键名转小写后）：**包含** `password`、`passwd`、`secret`、`token`、`authorization`、`cookie`、`privatekey` 任一子串，或**以 `pwd` 结尾**。

| 命中方式 | 示例键名 |
|---|---|
| 包含子串 | `password`、`userPassword`、`passwordPolicyDesc`、`passwd`、`clientSecret`、`accessToken`、`tokenType`、`Authorization`、`cookie`、`privateKey` |
| 以 `pwd` 结尾 | `pwd`、`secondPwd`、`loginPwd`、`oldpwd` |
| 不命中（示例） | `pwdFlag`（以 `pwd` 开头而非结尾，且不含上述子串）、`description`、`username` |

- 掩码范围：
  - 递归遍历对象/数组：命中敏感键且值非 `null` → 替换为 `"******"`；`null` 值保持 `null` 不变；其余值原样递归。
  - **整包 `raw`**、**单元格**（按列 key）、**选中行 `TableRow.raw`**、**详情值**均执行掩码，在 `parse`/`exec` 数据边界一次完成，UI 不接触未掩码原值。
  - 嵌套 JSON 单元格（列值为对象/数组、`Detail` 展开值、顶层数组详情、`Rows`/`InlineTable`/`Tabs` 单元格）在序列化前先经 `mask_value` 递归掩码，二级以上敏感键（如 `{"nested":{"password":"..."}}`、`[{"token":"..."}]`）一律显示 `******`。
  - 例：二次密码列表（`cube.setting.secondpwd`）返回行中 `*pwd` 结尾字段一律显示 `******`。

### 1.8 管线（Pipeline）说明

| 管线 | 解析规则 | 兜底 |
|---|---|---|
| `WeaTable(EntryKey)` | 两段式见 §1.5；`total` 取 `counts.count`（缺失时尝试 `datas` 的 `count`/`total`），`page_size` 取 `pageSize` | 取不到入口 key → `UnexpectedResponse` / `QueryFailed` |
| `InlineTable` | 单请求响应含 `columns + datas` 数组，直接按 §1.5 列/行规则解析（不做第二段） | 无 columns/datas → 回退 `Detail` |
| `Rows("key")` | 响应 `[key]` 为对象数组（`key` 为 `datas` 时取 `datas`）；列 = `columns_hint`（键存在于任一行）+ 其余非辅助标量键（按首行顺序）；`total` = 行数；辅助键 = 以 `span` 结尾、以 `randomField` 开头、`cnt\d+`/`result\d+` 前缀 | 非数组 → 回退 `Detail` |
| `AppTree` | 遍历 `appList[]`；有 `childs` → 每个 child 一行（列：应用ID=`appid`、应用名称、子项ID、子项名称、表名 `subname`），`row.raw` 合并 `{"appid": child.id/key}`；无 `childs` → 自身一行（`row:appid=id`、`row:key=key`） | 空 → 空态 |
| `Tabs` | 依次找 `tabs` / `datas` / `mainListTabNames` 数组；列 = `title`→「名称」+ 首个对象其余标量键（跳过 title 与辅助键） | 无数组 → 回退 `Detail` |
| `Conditions` | 解析条件元数据（§1.6）并转成「分组/标签/字段键/类型/可选值」表格 | 无元数据 → 回退 `Detail` |
| `Detail` | 顶层 `(key, value)`：标量→行 `(key, 值)`；对象→展开一层 `(key.subkey, 值/紧凑 JSON)`；数组→单行紧凑 JSON；列固定 `field`(字段) / `value`(值)；值截断 200 字符（`raw` 保留完整掩码 JSON） | 空 → 空态 |

- 非 WeaTable 条目 `total = 行数`，`page = 1`，`data_key = None`（不支持翻页，仅展示首页/全量）。
- 任何解析函数不 panic；类型不符/未知结构走默认值或 `Detail` 兜底；失败状态优先返回 `QueryFailed`。

### 1.9 钻取参数映射语法

钻取（Drill）由结果行的 `raw`（已掩码 JSON）与当前筛选 `last_filters` 解析目标条目的参数：

| 映射写法 | 含义 |
|---|---|
| `row:a\|b` | 依次取当前行 `raw` 顶层键 `a`、`b`（字符串/数字/布尔转字符串），取首个非空值命中 |
| `param:k` | 取当前筛选（`last_filters`）中参数 `k` 的值；未找到则不添加 |
| `const:v` | 字面量 `v` |

- 仅输出命中的 `(目标参数, 值)`；任一候选缺失不影响其他映射；目标条目必填参数缺失时由执行器报 `MissingParam(label)`。
- 钻取后压入返回栈（保存当前条目与筛选），可「返回上级」；面包屑展示 `分类 › 条目 › 子条目`。

---

## 2. 错误映射表（E9Error）

统一错误类型 `e9_core::E9Error`；UI 直接展示 `Display` 中文文案。

| 变体 | 触发条件 | 中文提示（Display） | 应用处理 |
|---|---|---|---|
| `SessionExpired` | HTTP 401（或会话无账号） | 登录已失效，请重新登录。 | 清除 loading → 调用既有会话失效流程（清会话 Cookie/钥匙串条目）并回登录态；`query.reset_all()` |
| `NoPermission` | HTTP 403 | 当前 OA 账号无权访问此接口。 | 工作台错误横幅展示中文提示，停留在当前条目 |
| `HttpStatus(n)` | 其他非 2xx 状态码 | OA 接口返回 HTTP {n}，请稍后重试。 | 错误横幅展示 |
| `Timeout` | 连接/读取超时 | 连接 OA 超时，请检查网络或服务器状态后重试。 | 错误横幅展示 |
| `Network` | 网络连接失败 | 无法连接 OA，请确认当前网络可访问该服务器地址。 | 错误横幅展示 |
| `InvalidJson` | 响应不是有效 JSON（如被重定向到登录页 HTML） | OA 未返回有效数据，可能已跳转到登录页面，请重试。 | 错误横幅展示 |
| `QueryFailed{msg}` | 响应 `status` ∈ `{"0", 0, false, "false"}` 且存在 `msg`/`message`/`errorMsg` | 查询失败：{msg}（`msg` 按字符截断 200） | 错误横幅展示服务器文案 |
| `MissingParam(label)` | 必填参数为空 | 请填写必填参数：{label}。 | 错误横幅展示；用户补填后重新查询 |
| `UnexpectedResponse` | 响应结构无法识别（如 WeaTable 入口取不到 key 且无失败信息） | OA 返回的数据结构无法识别，可能接口已变更或会话已失效，请重新登录后重试。 | 错误横幅展示；可选「原始 JSON」查看已掩码响应 |
| `TlsUntrusted` | 服务器证书不受信任（TOFU 流程） | 服务器证书不受信任。如确认为自建证书，可在弹窗中选择信任。 | 走既有证书信任弹窗流程 |
| `FingerprintChanged` | 已固定证书指纹变化 | 服务器证书指纹已变更，可能存在中间人攻击。请核实后重新确认信任。 | 走既有指纹变更红色警告流程 |
| `SsoRedirect` | 跨源重定向（SSO 外部认证） | OA 要求跳转外部认证页面（SSO），本工具暂不支持，请使用 OA 原登录页面。 | 错误横幅展示 |
| `TooManyRedirects` | 手动重定向超过 6 跳 | OA 重定向次数过多，请联系管理员检查服务器配置。 | 错误横幅展示 |
| `Busy` | 同一环境上一次操作尚未完成（`busy_envs` 命中） | 正在处理上一次操作，请稍候。 | 不排队、不发请求；错误横幅提示 |
| `RedirectMissingLocation`（附） | 重定向响应缺少 `Location` | OA 重定向响应缺少地址，请联系管理员。 | 错误横幅展示 |

补充说明：

- **失败状态判定**：`status` 取值属于 `"0"` / `0` / `false` / `"false"`，且响应中存在 `msg`、`message` 或 `errorMsg` → `QueryFailed`（`msg` 截断 200 字符，按字符截断不切断 UTF-8）。
- **WeaTable counts 降级**：`table/counts` 非 401 失败时 `total = None`（仍展示明细）；401 仍返回 `SessionExpired`。
- **日志约束**：查询执行仅记录 `tracing::debug!` 级别事件（条目 id、页码、ok/错误变体）；**不记录**请求/响应 body、表单值、query 参数值、Cookie、敏感字段。
- **并发与陈旧性**：同环境经 `run_env_core` 串行（busy 防重入）+ `active_item` 校验 + 切换环境跳过旧响应，避免旧响应覆盖新条目；切换环境/登出/会话失效/登录成功/活动环境被删时 `query.reset_all()`。

---

## 3. 接口清单

编写约定（与 `05-crate` 目录一致）：

- 每条给出：**ID、名称、方法与路由、固定参数、可填参数、管线、条件来源、请求示例、响应要点、钻取关系**。
- 参数写法：`名称*` 表示必填（`required: true`）；`名称="值"` 表示默认值；`名称←父参数` 表示 `default_from`（父参数为空时取同条目另一参数值）；`Select: a / b` 为静态选项；`固定:` 为 `fixed` 常量（不可被用户筛选覆盖）。
- 管线写法：`WeaTable(EntryKey)`（`EntryKey` ∈ `TopSessionkey` / `TopDataKeyString` / `TypedDatasString` / `NestedDataSessionkey`）、`InlineTable`、`Rows("key")`、`AppTree`、`Tabs`、`Conditions`、`Detail`。
- 钻取写法：`显示标签 → 目标 id [目标参数=映射]`；映射语法见 §1.9。
- 请求示例中的 `<...>` 均为占位值；GET 示例统一以 `__random__=<毫秒时间戳>` 结尾；POST 示例写表单字段（不写 `__random__`）。
- 所有条目的 `path` 以 `/api/` 开头且不带 query；`/api/ec/dev/table/datas`、`/api/ec/dev/table/counts` 由执行器统一调用，不出现在条目路由中。

### 3.1 系统与角色（20 条 —— `catalog_system.rs`）

| # | ID | 名称 | 方法与路由 | 管线 |
|---|----|------|-----------|------|
| 1 | `sys.role.list` | 角色列表 | `POST /api/hrm/role/getRoleSetList` | `WeaTable(TopSessionkey)` |
| 2 | `sys.role.cond` | 角色查询条件 | `GET /api/hrm/role/getRoleSetCondition` | `Conditions` |
| 3 | `sys.role.form` | 角色详情表单 | `GET /api/hrm/role/getRoleSetForm` | `Conditions` |
| 4 | `sys.role.tabs` | 角色页签 | `GET /api/hrm/role/getRoleSetTabInfo` | `Tabs` |
| 5 | `sys.role.func.list` | 角色功能权限列表 | `POST /api/hrm/rolefucrightset/getRolesFucRightSetList` | `WeaTable(TopSessionkey)` |
| 6 | `sys.role.func.cond` | 角色功能权限条件 | `GET /api/hrm/rolefucrightset/getRolesFucRightSetCondition` | `Conditions` |
| 7 | `sys.role.func.form` | 角色功能权限表单 | `GET /api/hrm/rolefucrightset/getRolesFucRightSetForm` | `Conditions` |
| 8 | `sys.role.org.list` | 角色机构权限列表 | `POST /api/hrm/rolesstrrightset/getRolesStrRightSetList` | `WeaTable(TopSessionkey)` |
| 9 | `sys.role.org.cond` | 角色机构权限条件 | `GET /api/hrm/rolesstrrightset/getRolesStrRightSetCondition` | `Conditions` |
| 10 | `sys.role.org.form` | 角色机构权限表单 | `GET /api/hrm/rolesstrrightset/getRolesStrRightSetForm` | `Conditions` |
| 11 | `sys.role.member.list` | 角色成员列表 | `POST /api/hrm/rolesmembers/getRolesMembersList` | `WeaTable(TopSessionkey)` |
| 12 | `sys.role.member.cond` | 角色成员条件 | `GET /api/hrm/rolesmembers/getRolesMembersCondition` | `Conditions` |
| 13 | `sys.role.member.form` | 角色成员表单 | `GET /api/hrm/rolesmembers/getRolesMembersForm` | `Conditions` |
| 14 | `sys.rightgroup.list` | 权限组列表 | `POST /api/hrm/systemrightgroup/getSystemRightGroupList` | `WeaTable(TopSessionkey)` |
| 15 | `sys.rightgroup.cond` | 权限组查询条件 | `GET /api/hrm/systemrightgroup/getSystemRightGroupCondition` | `Conditions` |
| 16 | `sys.rightgroup.tabs` | 权限组页签 | `GET /api/hrm/systemrightgroup/getSystemRightGroupTabInfo` | `Tabs` |
| 17 | `sys.org.tree` | 组织树查询 | `GET /api/hrm/base/getHrmSearchTree` | `Rows("datas")` |
| 18 | `sys.role.check` | 角色权限检查 | `POST /api/hrm/role/getHasRight` | `Detail` |
| 19 | `sys.rightgroup.check` | 权限组权限检查 | `POST /api/hrm/systemrightgroup/getHasRight` | `Detail` |
| 20 | `sys.wf.index` | 流程首页统计 | `GET /api/workflow/index/getIndexInfo` | `Detail` |

#### 3.1.1 `sys.role.list` — 角色列表

- **方法与路由**：`POST /api/hrm/role/getRoleSetList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：无静态参数；筛选项由条件来源 `sys.role.cond` 提供（`roleName` 角色名称、`roleMember` 等条件 domkey，空=全部）
- **条件来源**：`sys.role.cond`
- **请求示例**：`POST /api/hrm/role/getRoleSetList`，表单 `roleName=<角色名称>&roleMember=`
- **响应要点**：入口返回 `{sessionkey}`（缺失 → `UnexpectedResponse`，失败状态 → `QueryFailed`）→ `table/datas` 列由 `columns` 动态决定、行关键键 `id`；`table/counts` 提供总数
- **钻取**：功能权限 → `sys.role.func.list` [roleId=row:id, targetName=const:（空串）]；机构权限 → `sys.role.org.list` [roleId=row:id]；成员 → `sys.role.member.list` [roleId=row:id]；角色详情 → `sys.role.form` [id=row:id]
- **备注**：HAR 观测角色行 `id` 为角色唯一标识；`randomField*` 辅助列隐藏

#### 3.1.2 `sys.role.cond` — 角色查询条件

- **方法与路由**：`GET /api/hrm/role/getRoleSetCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`GET /api/hrm/role/getRoleSetCondition?__random__=<毫秒时间戳>`
- **响应要点**：条件元数据 `formField`（domkey 例：`roleName`、`roleMember`）→ 解析为筛选字段表（分组/标签/字段键/类型/可选值）
- **钻取**：无

#### 3.1.3 `sys.role.form` — 角色详情表单

- **方法与路由**：`GET /api/hrm/role/getRoleSetForm`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`id`（可选；空=新建模板）
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`GET /api/hrm/role/getRoleSetForm?id=<角色ID>&__random__=<毫秒时间戳>`
- **响应要点**：`formField`（含角色当前值）→ 以条件元数据表格展示，额外字段可在「原始 JSON」查看
- **钻取**：无

#### 3.1.4 `sys.role.tabs` — 角色页签

- **方法与路由**：`GET /api/hrm/role/getRoleSetTabInfo`
- **管线**：`Tabs`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`GET /api/hrm/role/getRoleSetTabInfo?__random__=<毫秒时间戳>`
- **响应要点**：`tabs[{title,key}]`（角色信息 / 功能权限 / 机构权限 / 成员设置）
- **钻取**：无

#### 3.1.5 `sys.role.func.list` — 角色功能权限列表

- **方法与路由**：`POST /api/hrm/rolefucrightset/getRolesFucRightSetList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：`roleId*`（角色 ID，可自角色列表钻取）、`targetName=""`（目标名称）
- **条件来源**：`sys.role.func.cond`
- **请求示例**：`POST /api/hrm/rolefucrightset/getRolesFucRightSetList`，表单 `roleId=<角色ID>&targetName=`
- **响应要点**：入口 `{sessionkey}` → WeaTable 功能权限行；`table/counts` 总数
- **钻取**：无
- **备注**：必填 `roleId` 为空时报 `MissingParam("角色ID")`；请先自角色列表钻取

#### 3.1.6 `sys.role.func.cond` — 角色功能权限条件

- **方法与路由**：`GET /api/hrm/rolefucrightset/getRolesFucRightSetCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`GET /api/hrm/rolefucrightset/getRolesFucRightSetCondition?__random__=<毫秒时间戳>`
- **响应要点**：`formField` 条件元数据
- **钻取**：无

#### 3.1.7 `sys.role.func.form` — 角色功能权限表单

- **方法与路由**：`GET /api/hrm/rolefucrightset/getRolesFucRightSetForm`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`roleId`（角色 ID）、`targetName`（目标名称）
- **条件来源**：无
- **请求示例**：`GET /api/hrm/rolefucrightset/getRolesFucRightSetForm?roleId=<角色ID>&targetName=&__random__=<毫秒时间戳>`
- **响应要点**：`formField` 表单条件元数据
- **钻取**：无

#### 3.1.8 `sys.role.org.list` — 角色机构权限列表

- **方法与路由**：`POST /api/hrm/rolesstrrightset/getRolesStrRightSetList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：`roleId*`（角色 ID，可自角色列表钻取）、`targetName=""`
- **条件来源**：`sys.role.org.cond`
- **请求示例**：`POST /api/hrm/rolesstrrightset/getRolesStrRightSetList`，表单 `roleId=<角色ID>&targetName=`
- **响应要点**：入口 `{sessionkey}` → WeaTable 机构权限行；`table/counts` 总数
- **钻取**：无

#### 3.1.9 `sys.role.org.cond` — 角色机构权限条件

- **方法与路由**：`GET /api/hrm/rolesstrrightset/getRolesStrRightSetCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`GET /api/hrm/rolesstrrightset/getRolesStrRightSetCondition?__random__=<毫秒时间戳>`
- **响应要点**：`formField` 条件元数据
- **钻取**：无

#### 3.1.10 `sys.role.org.form` — 角色机构权限表单

- **方法与路由**：`GET /api/hrm/rolesstrrightset/getRolesStrRightSetForm`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`roleId`、`targetName`
- **条件来源**：无
- **请求示例**：`GET /api/hrm/rolesstrrightset/getRolesStrRightSetForm?roleId=<角色ID>&targetName=&__random__=<毫秒时间戳>`
- **响应要点**：`formField` 表单条件元数据
- **钻取**：无

#### 3.1.11 `sys.role.member.list` — 角色成员列表

- **方法与路由**：`POST /api/hrm/rolesmembers/getRolesMembersList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：`roleId*`（角色 ID，可自角色列表钻取）、`targetName=""`
- **条件来源**：`sys.role.member.cond`
- **请求示例**：`POST /api/hrm/rolesmembers/getRolesMembersList`，表单 `roleId=<角色ID>&targetName=`
- **响应要点**：入口 `{sessionkey}` → WeaTable 成员行（HAR 样本 1 行）；`table/counts` 总数
- **钻取**：无

#### 3.1.12 `sys.role.member.cond` — 角色成员条件

- **方法与路由**：`GET /api/hrm/rolesmembers/getRolesMembersCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`GET /api/hrm/rolesmembers/getRolesMembersCondition?__random__=<毫秒时间戳>`
- **响应要点**：`formField` 条件元数据
- **钻取**：无

#### 3.1.13 `sys.role.member.form` — 角色成员表单

- **方法与路由**：`GET /api/hrm/rolesmembers/getRolesMembersForm`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`roleId`、`targetName`
- **条件来源**：无
- **请求示例**：`GET /api/hrm/rolesmembers/getRolesMembersForm?roleId=<角色ID>&targetName=&__random__=<毫秒时间戳>`
- **响应要点**：`formField` / `conditions` 表单条件元数据
- **钻取**：无

#### 3.1.14 `sys.rightgroup.list` — 权限组列表

- **方法与路由**：`POST /api/hrm/systemrightgroup/getSystemRightGroupList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：无静态参数；筛选由条件来源 `sys.rightgroup.cond` 提供（domkey 例：`rightgroupname` 权限组名称）
- **条件来源**：`sys.rightgroup.cond`
- **请求示例**：`POST /api/hrm/systemrightgroup/getSystemRightGroupList`，表单 `rightgroupname=<权限组名称>`
- **响应要点**：入口 `{sessionkey}` → WeaTable（HAR 观测 30 行）；`table/counts` 总数
- **钻取**：无

#### 3.1.15 `sys.rightgroup.cond` — 权限组查询条件

- **方法与路由**：`GET /api/hrm/systemrightgroup/getSystemRightGroupCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`GET /api/hrm/systemrightgroup/getSystemRightGroupCondition?__random__=<毫秒时间戳>`
- **响应要点**：`formField` 条件元数据（domkey 例：`rightgroupname`）
- **钻取**：无

#### 3.1.16 `sys.rightgroup.tabs` — 权限组页签

- **方法与路由**：`GET /api/hrm/systemrightgroup/getSystemRightGroupTabInfo`
- **管线**：`Tabs`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`GET /api/hrm/systemrightgroup/getSystemRightGroupTabInfo?__random__=<毫秒时间戳>`
- **响应要点**：`tabs[{title,key}]` 页签列表
- **钻取**：无

#### 3.1.17 `sys.org.tree` — 组织树查询

- **方法与路由**：`GET /api/hrm/base/getHrmSearchTree`
- **管线**：`Rows("datas")`
- **固定参数**：无
- **可填参数**：`rightStr="WorkflowManage:All"`（权限串，可改如 `HrmRolesAdd:Add`）、`keyword=""`（关键字）
- **条件来源**：无
- **请求示例**：`GET /api/hrm/base/getHrmSearchTree?rightStr=WorkflowManage:All&keyword=&__random__=<毫秒时间戳>`
- **响应要点**：`companys` 与 `datas[]` 组织节点数组；`Rows("datas")` 展平为表格，其余标量键自动成列
- **钻取**：无

#### 3.1.18 `sys.role.check` — 角色权限检查

- **方法与路由**：`POST /api/hrm/role/getHasRight`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`subCompanyId=""`（分部 ID）
- **条件来源**：无
- **请求示例**：`POST /api/hrm/role/getHasRight`，表单 `subCompanyId=`
- **响应要点**：`{hasRight, canEdit}` → 键值详情表（只读状态检查，不修改数据）
- **钻取**：无

#### 3.1.19 `sys.rightgroup.check` — 权限组权限检查

- **方法与路由**：`POST /api/hrm/systemrightgroup/getHasRight`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`subCompanyId=""`
- **条件来源**：无
- **请求示例**：`POST /api/hrm/systemrightgroup/getHasRight`，表单 `subCompanyId=`
- **响应要点**：`{hasRight, canEdit}` → 键值详情表
- **钻取**：无

#### 3.1.20 `sys.wf.index` — 流程首页统计

- **方法与路由**：`GET /api/workflow/index/getIndexInfo`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`GET /api/workflow/index/getIndexInfo?__random__=<毫秒时间戳>`
- **响应要点**：`baseInfo{totalReport,totalForm,useForm,totalWorkflow,userWorkflow,totalInterface,useInterface}`、`leftInfo[]`、`rightInfo[]` → 键值详情表（对象/数组展开或紧凑 JSON）
- **钻取**：无

### 3.2 流程管理（44 条 —— `catalog_workflow.rs`）

| # | ID | 名称 | 方法与路由 | 管线 |
|---|----|------|-----------|------|
| 1 | `wf.wftype.cond` | 流程类型查询条件 | `POST /api/workflow/workflowType/getConditionInfo` | `Conditions` |
| 2 | `wf.wftype.list` | 流程类型列表 | `POST /api/workflow/workflowType/getSessionKey` | `WeaTable(TopSessionkey)` |
| 3 | `wf.path.cond` | 流程路径查询条件 | `GET /api/workflow/workflowPathSetting/list/getWfListConditionInfo` | `Conditions` |
| 4 | `wf.path.list` | 流程路径列表 | `GET /api/workflow/workflowPathSetting/list/getWfListSessionkey` | `WeaTable(TopSessionkey)` |
| 5 | `wf.path.tree` | 流程路径树 | `GET /api/workflow/workflowTree/loadWorkflowTree` | `Rows("treedata")` |
| 6 | `wf.path.tree.async` | 路径树按类型加载 | `GET /api/workflow/workflowTree/loadWorkflowTreeAsync` | `Rows("treedata")` |
| 7 | `wf.path.tabs` | 路径页签与基础信息 | `GET /api/workflow/workflowPathSetting/list/getWfTabName` | `Detail` |
| 8 | `wf.path.init` | 路径基础设置初始数据 | `POST /api/workflow/baseInfoSetting/getInitDatas` | `Detail` |
| 9 | `wf.path.baseinfo.cond` | 路径基础信息条件 | `POST /api/workflow/baseInfoSetting/getBaseInfoCondition` | `Conditions` |
| 10 | `wf.path.layout` | 路径布局图数据 | `POST /api/workflow/layout/getWfInfo` | `Detail` |
| 11 | `wf.path.xml` | 路径流程图 XML | `POST /api/workflow/layout/getXml` | `Detail` |
| 12 | `wf.path.checkout` | 路径编辑占用 | `POST /api/workflow/layout/getCheckOut` | `Detail` |
| 13 | `wf.path.function` | 路径功能管理 | `GET /api/workflow/path/function/getFunction` | `Detail` |
| 14 | `wf.path.codeset.cond` | 编号规则条件 | `POST /api/workflow/pathSet/codeSet/getBaseSetCondition` | `Conditions` |
| 15 | `wf.path.codeset` | 路径编号规则 | `POST /api/workflow/pathSet/codeSet/getCodeRegulateInfo` | `InlineTable` |
| 16 | `wf.path.viewattr` | 路径显示属性 | `GET /api/workflow/pathset/advanced/linkAgeViewAttr/getViewAttrList` | `InlineTable` |
| 17 | `wf.path.datainput` | 路径数据输入 | `GET /api/workflow/pathset/advanced/datainput/getDataEntry` | `InlineTable` |
| 18 | `wf.path.fieldtrigger` | 数据输入字段触发 | `GET /api/workflow/pathset/advanced/datainput/getFieldTrigger` | `Conditions` |
| 19 | `wf.path.bdf.list` | 浏览数据定义列表 | `POST /api/workflow/pathSet/browserDataDefinition/getBdfSessionKey` | `WeaTable(TopSessionkey)` |
| 20 | `wf.path.bdf.config` | 浏览数据定义配置 | `GET /api/workflow/pathSet/browserDataDefinition/getConditionConfig` | `InlineTable` |
| 21 | `wf.path.bdf.rangeconfig` | 数据范围配置 | `GET /api/workflow/pathSet/browserDataDefinition/getDataRanageConfig` | `Detail` |
| 22 | `wf.path.bdf.rangelist` | 数据范围列表 | `GET /api/workflow/pathSet/browserDataDefinition/getDataRanageList` | `InlineTable` |
| 23 | `wf.path.matrix` | 矩阵浏览按钮配置 | `POST /api/workflow/nodeSet/getMatrixbrowser` | `Detail` |
| 24 | `wf.path.remind` | 路径提醒设置条件 | `POST /api/workflow/baseInfoSetting/getRemindCondition` | `Conditions` |
| 25 | `wf.path.funcset` | 路径功能设置条件 | `POST /api/workflow/baseInfoSetting/getFunctionSetCondition` | `Conditions` |
| 26 | `wf.path.titlecus` | 路径标题自定义 | `GET /api/workflow/nodeSet/titleCusSet/getTitleCusCondition` | `Detail` |
| 27 | `wf.path.watermark` | 路径水印 | `GET /api/workflow/baseInfoSetting/getWaterMarkCondition` | `Detail` |
| 28 | `wf.path.annex` | 路径附件设置 | `POST /api/workflow/baseInfoSetting/getAnnexSetCondition` | `Conditions` |
| 29 | `wf.path.reqlog` | 路径请求日志设置 | `POST /api/workflow/baseInfoSetting/getRequestLogCondition` | `Conditions` |
| 30 | `wf.path.custompage` | 路径自定义页面 | `POST /api/workflow/index/getCustomPageConfig` | `Rows("custompages")` |
| 31 | `wf.node.list` | 流程节点列表 | `POST /api/workflow/nodeSet/getNodeSessionkey` | `WeaTable(TopSessionkey)` |
| 32 | `wf.node.edit.list` | 节点编辑列表 | `POST /api/workflow/nodeSet/getEditNodeList` | `InlineTable` |
| 33 | `wf.node.addin.tabs` | 节点附加操作页签 | `POST /api/workflow/nodeSetting/addInOperate/getTabInfo` | `Tabs` |
| 34 | `wf.node.pre.addin` | 节点前附加操作 | `POST /api/workflow/nodeSetting/addInOperate/getPreAddInOperateCondition` | `Conditions` |
| 35 | `wf.node.post.addin` | 节点后附加操作 | `POST /api/workflow/nodeSetting/addInOperate/getAddInOperateCondition` | `Conditions` |
| 36 | `wf.node.action.cond` | 节点 Action 外部接口条件 | `POST /api/workflow/nodeSetting/addInOperate/getActionSetCondition` | `Conditions` |
| 37 | `wf.node.action.form` | 节点 Action 外部接口表单 | `POST /api/integration/workflowflow/getInterfaceRegisterCustomAddForm` | `Detail` |
| 38 | `wf.form.select.list` | 公共选择项列表 | `GET /api/workflow/formManage/publicselect/getSelectList` | `WeaTable(TopSessionkey)` |
| 39 | `wf.form.select.items` | 公共选择项选项 | `GET /api/workflow/formManage/publicselect/editselectItem` | `InlineTable` |
| 40 | `wf.form.tabs` | 表单编辑页签 | `POST /api/workflow/formSetting/list/getEditTabInfo` | `Tabs` |
| 41 | `wf.form.baseinfo.cond` | 表单基本信息条件 | `POST /api/workflow/formSetting/baseInfo/getCondition` | `Conditions` |
| 42 | `wf.form.fields` | 流程表单字段列表（表结构） | `POST /api/workflow/formSetting/fieldSet/getFieldList` | `WeaTable(TopSessionkey)` |
| 43 | `wf.form.fields.cond` | 流程表单字段查询条件 | `POST /api/workflow/formSetting/fieldSet/getSearchCondition` | `Conditions` |
| 44 | `wf.form.field.detail` | 流程表单字段详情 | `GET /api/workflow/formManage/fieldTemplateLib/editField` | `Detail` |

#### 3.2.1 `wf.wftype.cond` — 流程类型查询条件

- **方法与路由**：`POST /api/workflow/workflowType/getConditionInfo`
- **管线**：`Conditions`
- **固定参数**：`method=search`、`is_multilang_set=1`
- **可填参数**：无
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/workflow/workflowType/getConditionInfo`，表单 `method=search&is_multilang_set=1`
- **响应要点**：`conditioninfo`（domkey：`typename` 流程类型名称、`typedesc` 描述）→ 条件字段表
- **钻取**：无

#### 3.2.2 `wf.wftype.list` — 流程类型列表

- **方法与路由**：`POST /api/workflow/workflowType/getSessionKey`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：`typename`（流程类型名称，条件键）、`typedesc`（描述，条件键）
- **条件来源**：`wf.wftype.cond`
- **请求示例**：`POST /api/workflow/workflowType/getSessionKey`，表单 `typename=<流程类型名称>&typedesc=<描述>`
- **响应要点**：入口 `{sessionkey}` → WeaTable 流程类型行；`table/counts` 总数（HAR 观测 50 行/页、共 131）
- **钻取**：无

#### 3.2.3 `wf.path.cond` — 流程路径查询条件

- **方法与路由**：`GET /api/workflow/workflowPathSetting/list/getWfListConditionInfo`
- **管线**：`Conditions`
- **固定参数**：`method=search`、`menuIds=10001,10023,120`、`menuPathIds=10001,10023,120`
- **可填参数**：无
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`GET /api/workflow/workflowPathSetting/list/getWfListConditionInfo?method=search&menuIds=10001,10023,120&menuPathIds=10001,10023,120&__random__=<毫秒时间戳>`
- **响应要点**：`conditioninfo`（domkey：`workflowName`、`workflowType`、`workflowFormId`、`workflowStatus`、`isBill` 等）→ 条件字段表
- **钻取**：无
- **备注**：`menuIds` / `menuPathIds` 为 HAR 观测常量，可能随服务器菜单配置变化（集中定义于目录 `fixed`，E2E 核对）

#### 3.2.4 `wf.path.list` — 流程路径列表

- **方法与路由**：`GET /api/workflow/workflowPathSetting/list/getWfListSessionkey`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：`menuIds=10001,10023,120`、`menuPathIds=10001,10023,120`
- **可填参数**：`workflowStatus="0"`（流程状态）、`subCompanyId=""`（分部 ID）；筛选由条件来源 `wf.path.cond` 提供（`workflowName`、`workflowType`、`workflowFormId`、`workflowStatus`、`isBill` 等）
- **条件来源**：`wf.path.cond`
- **请求示例**：`GET /api/workflow/workflowPathSetting/list/getWfListSessionkey?workflowStatus=0&subCompanyId=&workflowName=<路径名称>&menuIds=10001,10023,120&menuPathIds=10001,10023,120&__random__=<毫秒时间戳>`
- **响应要点**：入口返回 `{operateLevel,sessionkey,mainListTabNames}` → WeaTable（列：路径名称 / 对应表单 / 路径类型 / 显示顺序 / 所属机构）；关键行键 `randomFieldId` = `workflowId`、`formId` = 表单 ID（`randomField0` = workflowId）；`table/counts` 总数
- **钻取**（全部以当前行/当前筛选为映射）：
  - 节点列表 → `wf.node.list` [workflowId=row:randomFieldId]
  - 路径页签 → `wf.path.tabs` [workflowId=row:randomFieldId]
  - 路径基础设置 → `wf.path.init` [workflowId=row:randomFieldId]
  - 流程图 XML → `wf.path.xml` [workflowId=row:randomFieldId]
  - 功能管理 → `wf.path.function` [workflowid=row:randomFieldId]
  - 编号规则 → `wf.path.codeset` [workflowId=row:randomFieldId]
  - 显示属性 → `wf.path.viewattr` [workflowId=row:randomFieldId]
  - 数据输入 → `wf.path.datainput` [workflowid=row:randomFieldId]
  - 浏览数据定义 → `wf.path.bdf.list` [workflowid=row:randomFieldId]
  - 提醒设置 → `wf.path.remind` [workflowId=row:randomFieldId]
  - 水印设置 → `wf.path.watermark` [workflowid=row:randomFieldId]
  - 附件设置 → `wf.path.annex` [workflowId=row:randomFieldId]
  - 请求日志 → `wf.path.reqlog` [workflowId=row:randomFieldId]
  - 自定义页面 → `wf.path.custompage` [workflowid=row:randomFieldId]
  - 表单字段（表结构）→ `wf.form.fields` [formId=row:formId, workflowId=row:randomFieldId, isBill=const:1]
  - 表单页签 → `wf.form.tabs` [formId=row:formId, isBill=const:1]
  - 表单字段查询条件 → `wf.form.fields.cond` [formId=row:formId, workflowId=row:randomFieldId]
  - 表单基本信息条件 → `wf.form.baseinfo.cond` [formId=row:formId, workflowId=row:randomFieldId]
  - 节点附加操作页签 → `wf.node.addin.tabs` [workflowId=row:randomFieldId]

#### 3.2.5 `wf.path.tree` — 流程路径树

- **方法与路由**：`GET /api/workflow/workflowTree/loadWorkflowTree`
- **管线**：`Rows("treedata")`
- **固定参数**：`menuIds=10001,10023,120`、`menuPathIds=10001,10023,120`
- **可填参数**：`subCompanyId=""`
- **条件来源**：无
- **请求示例**：`GET /api/workflow/workflowTree/loadWorkflowTree?subCompanyId=&menuIds=10001,10023,120&menuPathIds=10001,10023,120&__random__=<毫秒时间戳>`
- **响应要点**：`treedata[]` 流程类型节点（HAR 观测 119 项）→ `Rows("treedata")` 表格
- **钻取**：无
- **备注**：HAR 样本树数据可能为空，空数组正常显示空态

#### 3.2.6 `wf.path.tree.async` — 路径树按类型加载

- **方法与路由**：`GET /api/workflow/workflowTree/loadWorkflowTreeAsync`
- **管线**：`Rows("treedata")`
- **固定参数**：`menuIds=10001,10023,120`、`menuPathIds=10001,10023,120`
- **可填参数**：`subCompanyId=""`、`wfTypeId*`（流程类型 ID，形如 `type_<id>`，可自路径树节点取）、`wfRight="0"`
- **条件来源**：无
- **请求示例**：`GET /api/workflow/workflowTree/loadWorkflowTreeAsync?subCompanyId=&menuIds=10001,10023,120&menuPathIds=10001,10023,120&wfTypeId=type_<类型ID>&wfRight=0&__random__=<毫秒时间戳>`
- **响应要点**：`treedata[]` 流程节点（`wf_<id>`）→ 表格
- **钻取**：无
- **备注**：必填 `wfTypeId` 为空时报 `MissingParam`

#### 3.2.7 `wf.path.tabs` — 路径页签与基础信息

- **方法与路由**：`GET /api/workflow/workflowPathSetting/list/getWfTabName`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`workflowId*`（流程路径 ID，可自流程路径列表钻取）
- **条件来源**：无
- **请求示例**：`GET /api/workflow/workflowPathSetting/list/getWfTabName?workflowId=<workflowId>&__random__=<毫秒时间戳>`
- **响应要点**：`formId, isBill, tabs[], workflowName, version`（含版本列表）→ 键值详情表（对象展开一层 / 数组紧凑 JSON）
- **钻取**：无

#### 3.2.8 `wf.path.init` — 路径基础设置初始数据

- **方法与路由**：`POST /api/workflow/baseInfoSetting/getInitDatas`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`workflowId*`
- **条件来源**：无
- **请求示例**：`POST /api/workflow/baseInfoSetting/getInitDatas`，表单 `workflowId=<workflowId>`
- **响应要点**：`oldFormId, oldIsBill, subCompanyId, ...` → 键值详情表
- **钻取**：无

#### 3.2.9 `wf.path.baseinfo.cond` — 路径基础信息条件

- **方法与路由**：`POST /api/workflow/baseInfoSetting/getBaseInfoCondition`
- **管线**：`Conditions`
- **固定参数**：`is_multilang_set=1`
- **可填参数**：`workflowId*`、`baseInfoConditionToken=""`
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/workflow/baseInfoSetting/getBaseInfoCondition`，表单 `workflowId=<workflowId>&baseInfoConditionToken=&is_multilang_set=1`
- **响应要点**：`conditioninfo`（路径名称 / 表单 / 描述等）→ 条件字段表
- **钻取**：无

#### 3.2.10 `wf.path.layout` — 路径布局图数据

- **方法与路由**：`POST /api/workflow/layout/getWfInfo`
- **管线**：`Detail`
- **固定参数**：`backstageReadOnly=true`
- **可填参数**：`workflowId*`
- **条件来源**：无
- **请求示例**：`POST /api/workflow/layout/getWfInfo`，表单 `workflowId=<workflowId>&backstageReadOnly=true`
- **响应要点**：`linkDatas, workflowDatas, nodeDatas, labelMap` → 键值详情表（HAR 样本为空对象，需节点布局后才有数据）
- **钻取**：无

#### 3.2.11 `wf.path.xml` — 路径流程图 XML

- **方法与路由**：`POST /api/workflow/layout/getXml`
- **管线**：`Detail`
- **固定参数**：`backstageReadOnly=true`
- **可填参数**：`workflowId*`
- **条件来源**：无
- **请求示例**：`POST /api/workflow/layout/getXml`，表单 `workflowId=<workflowId>&backstageReadOnly=true`
- **响应要点**：`{userRight, xml, isE9Save}`；`xml` 为 mxGraph XML 字符串，在详情/原始 JSON 中以文本展示（不做图形化渲染）
- **钻取**：无

#### 3.2.12 `wf.path.checkout` — 路径编辑占用

- **方法与路由**：`POST /api/workflow/layout/getCheckOut`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`workflowId*`
- **条件来源**：无
- **请求示例**：`POST /api/workflow/layout/getCheckOut`，表单 `workflowId=<workflowId>`
- **响应要点**：`{editorName, isEdit, editTime}` → 键值详情表（只读查看）
- **钻取**：无

#### 3.2.13 `wf.path.function` — 路径功能管理

- **方法与路由**：`GET /api/workflow/path/function/getFunction`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`workflowid*`（注意参数名为小写 `workflowid`）
- **条件来源**：无
- **请求示例**：`GET /api/workflow/path/function/getFunction?workflowid=<workflowId>&__random__=<毫秒时间戳>`
- **响应要点**：`canEdit, operationThemeEntityList[{nodeId,nodeName,nodeType,retract}], withDrawList, retractNames, ...` → 键值详情表
- **钻取**：无

#### 3.2.14 `wf.path.codeset.cond` — 编号规则条件

- **方法与路由**：`POST /api/workflow/pathSet/codeSet/getBaseSetCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`workflowId*`
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/workflow/pathSet/codeSet/getBaseSetCondition`，表单 `workflowId=<workflowId>`
- **响应要点**：`conditioninfo` 编号规则条件元数据 → 条件字段表
- **钻取**：无

#### 3.2.15 `wf.path.codeset` — 路径编号规则

- **方法与路由**：`POST /api/workflow/pathSet/codeSet/getCodeRegulateInfo`
- **管线**：`InlineTable`
- **固定参数**：无
- **可填参数**：`workflowId*`
- **条件来源**：无
- **请求示例**：`POST /api/workflow/pathSet/codeSet/getCodeRegulateInfo`，表单 `workflowId=<workflowId>`
- **响应要点**：`columns + datas`（编号规则表）→ 直接按 `InlineTable` 解析
- **钻取**：无

#### 3.2.16 `wf.path.viewattr` — 路径显示属性

- **方法与路由**：`GET /api/workflow/pathset/advanced/linkAgeViewAttr/getViewAttrList`
- **管线**：`InlineTable`
- **固定参数**：无
- **可填参数**：`workflowId*`
- **条件来源**：无
- **请求示例**：`GET /api/workflow/pathset/advanced/linkAgeViewAttr/getViewAttrList?workflowId=<workflowId>&__random__=<毫秒时间戳>`
- **响应要点**：`fieldMap, columns, datas, viewAttrOptions, ...` → 取 `columns + datas` 解析为表格
- **钻取**：无

#### 3.2.17 `wf.path.datainput` — 路径数据输入

- **方法与路由**：`GET /api/workflow/pathset/advanced/datainput/getDataEntry`
- **管线**：`InlineTable`
- **固定参数**：无
- **可填参数**：`workflowid*`（小写）
- **条件来源**：无
- **请求示例**：`GET /api/workflow/pathset/advanced/datainput/getDataEntry?workflowid=<workflowId>&__random__=<毫秒时间戳>`
- **响应要点**：`columns, datas`（触发项，HAR 观测 5 行）→ 表格
- **钻取**：无

#### 3.2.18 `wf.path.fieldtrigger` — 数据输入字段触发

- **方法与路由**：`GET /api/workflow/pathset/advanced/datainput/getFieldTrigger`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`workflowid*`（小写）、`entryid*`（触发项 ID）
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`GET /api/workflow/pathset/advanced/datainput/getFieldTrigger?workflowid=<workflowId>&entryid=<entryid>&__random__=<毫秒时间戳>`
- **响应要点**：`conditioninfo, tableColumns, ...` → 条件字段表
- **钻取**：无

#### 3.2.19 `wf.path.bdf.list` — 浏览数据定义列表

- **方法与路由**：`POST /api/workflow/pathSet/browserDataDefinition/getBdfSessionKey`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：`workflowid*`（小写）
- **条件来源**：无
- **请求示例**：`POST /api/workflow/pathSet/browserDataDefinition/getBdfSessionKey`，表单 `workflowid=<workflowId>`
- **响应要点**：入口 `{formid, sessionkey}` → WeaTable 浏览数据定义行；`table/counts` 总数
- **钻取**：无

#### 3.2.20 `wf.path.bdf.config` — 浏览数据定义配置

- **方法与路由**：`GET /api/workflow/pathSet/browserDataDefinition/getConditionConfig`
- **管线**：`InlineTable`
- **固定参数**：无
- **可填参数**：`type=""`、`fieldid=""`、`workflowid*`、`viewtype=""`、`groupid=""`
- **条件来源**：无
- **请求示例**：`GET /api/workflow/pathSet/browserDataDefinition/getConditionConfig?type=&fieldid=&workflowid=<workflowId>&viewtype=&groupid=&__random__=<毫秒时间戳>`
- **响应要点**：`columns, datas, selectedData` → 取 `columns + datas` 解析为表格
- **钻取**：无

#### 3.2.21 `wf.path.bdf.rangeconfig` — 数据范围配置

- **方法与路由**：`GET /api/workflow/pathSet/browserDataDefinition/getDataRanageConfig`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`type=""`、`workflowid*`、`fieldid=""`、`groupid=""`
- **条件来源**：无
- **请求示例**：`GET /api/workflow/pathSet/browserDataDefinition/getDataRanageConfig?type=&workflowid=<workflowId>&fieldid=&groupid=&__random__=<毫秒时间戳>`
- **响应要点**：`forminfo + tabs` → 键值详情表
- **钻取**：无

#### 3.2.22 `wf.path.bdf.rangelist` — 数据范围列表

- **方法与路由**：`GET /api/workflow/pathSet/browserDataDefinition/getDataRanageList`
- **管线**：`InlineTable`
- **固定参数**：无
- **可填参数**：`type=""`、`workflowid*`、`fieldid=""`、`groupid=""`
- **条件来源**：无
- **请求示例**：`GET /api/workflow/pathSet/browserDataDefinition/getDataRanageList?type=&workflowid=<workflowId>&fieldid=&groupid=&__random__=<毫秒时间戳>`
- **响应要点**：`columns + datas` 数据范围行 → 表格
- **钻取**：无

#### 3.2.23 `wf.path.matrix` — 矩阵浏览按钮配置

- **方法与路由**：`POST /api/workflow/nodeSet/getMatrixbrowser`
- **管线**：`Detail`
- **固定参数**：`q=1`、`isCreate=0`、`tableNum=0`、`fromWhere=dataRange`
- **可填参数**：`workflowid*`（小写）、`labelid=""`、`nodeid=""`
- **条件来源**：无
- **请求示例**：`POST /api/workflow/nodeSet/getMatrixbrowser`，表单 `workflowid=<workflowId>&labelid=&nodeid=&q=1&isCreate=0&tableNum=0&fromWhere=dataRange`
- **响应要点**：`baseItems, operatorItem, tableItems, matrix, ...` → 键值详情表
- **钻取**：无

#### 3.2.24 `wf.path.remind` — 路径提醒设置条件

- **方法与路由**：`POST /api/workflow/baseInfoSetting/getRemindCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`workflowId*`
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/workflow/baseInfoSetting/getRemindCondition`，表单 `workflowId=<workflowId>`
- **响应要点**：`conditioninfo` 提醒设置条件元数据 → 条件字段表
- **钻取**：无

#### 3.2.25 `wf.path.funcset` — 路径功能设置条件

- **方法与路由**：`POST /api/workflow/baseInfoSetting/getFunctionSetCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`workflowId*`
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/workflow/baseInfoSetting/getFunctionSetCondition`，表单 `workflowId=<workflowId>`
- **响应要点**：`conditioninfo` 功能设置条件元数据 → 条件字段表
- **钻取**：无

#### 3.2.26 `wf.path.titlecus` — 路径标题自定义

- **方法与路由**：`GET /api/workflow/nodeSet/titleCusSet/getTitleCusCondition`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`workflowid*`（小写）、`method="getData"`
- **条件来源**：无
- **请求示例**：`GET /api/workflow/nodeSet/titleCusSet/getTitleCusCondition?workflowid=<workflowId>&method=getData&__random__=<毫秒时间戳>`
- **响应要点**：`showDescMap` 等 → 键值详情表
- **钻取**：无

#### 3.2.27 `wf.path.watermark` — 路径水印

- **方法与路由**：`GET /api/workflow/baseInfoSetting/getWaterMarkCondition`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`workflowid*`（小写）
- **条件来源**：无
- **请求示例**：`GET /api/workflow/baseInfoSetting/getWaterMarkCondition?workflowid=<workflowId>&__random__=<毫秒时间戳>`
- **响应要点**：`waterMarkInfo, formConfig, ...` → 键值详情表
- **钻取**：无

#### 3.2.28 `wf.path.annex` — 路径附件设置

- **方法与路由**：`POST /api/workflow/baseInfoSetting/getAnnexSetCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`workflowId*`
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/workflow/baseInfoSetting/getAnnexSetCondition`，表单 `workflowId=<workflowId>`
- **响应要点**：`conditioninfo, fileUploadCheck, ...` → 条件字段表
- **钻取**：无

#### 3.2.29 `wf.path.reqlog` — 路径请求日志设置

- **方法与路由**：`POST /api/workflow/baseInfoSetting/getRequestLogCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`workflowId*`
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/workflow/baseInfoSetting/getRequestLogCondition`，表单 `workflowId=<workflowId>`
- **响应要点**：`conditioninfo` 请求日志设置条件元数据 → 条件字段表
- **钻取**：无

#### 3.2.30 `wf.path.custompage` — 路径自定义页面

- **方法与路由**：`POST /api/workflow/index/getCustomPageConfig`
- **管线**：`Rows("custompages")`
- **固定参数**：无
- **可填参数**：`workflowid*`（小写）
- **条件来源**：无
- **请求示例**：`POST /api/workflow/index/getCustomPageConfig`，表单 `workflowid=<workflowId>`
- **响应要点**：`custompages[]` → `Rows("custompages")` 表格
- **钻取**：无

#### 3.2.31 `wf.node.list` — 流程节点列表

- **方法与路由**：`POST /api/workflow/nodeSet/getNodeSessionkey`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：`workflowId*`（工作流 ID，可自流程路径列表钻取）
- **条件来源**：无
- **请求示例**：`POST /api/workflow/nodeSet/getNodeSessionkey`，表单 `workflowId=<workflowId>`
- **响应要点**：入口 `{formid, sessionkey, isFree, ...}` → WeaTable（列：节点名称 / 节点类型 / 操作者 / 表单内容 / 操作菜单 / 节点前附加操作 / 节点后附加操作）；关键行键 `randomFieldId` = nodeId；`table/counts` 总数
- **钻取**：
  - 前附加操作 → `wf.node.pre.addin` [workflowId=param:workflowId, nodeid=row:randomFieldId, ispreoperator=const:1]
  - 后附加操作 → `wf.node.post.addin` [workflowId=param:workflowId, nodeid=row:randomFieldId, ispreoperator=const:0]
  - 节点编辑列表 → `wf.node.edit.list` [workflowId=param:workflowId, wfid=row:randomFieldId]
  - Action 接口条件 → `wf.node.action.cond` [workflowId=param:workflowId]
  - 节点附加操作页签 → `wf.node.addin.tabs` [workflowId=param:workflowId]

#### 3.2.32 `wf.node.edit.list` — 节点编辑列表

- **方法与路由**：`POST /api/workflow/nodeSet/getEditNodeList`
- **管线**：`InlineTable`
- **固定参数**：`is_multilang_set=1`
- **可填参数**：`wfid*`（工作流 ID，可自节点行 `randomFieldId` 钻取）、`workflowId*`（工作流 ID）
- **条件来源**：无
- **请求示例**：`POST /api/workflow/nodeSet/getEditNodeList`，表单 `wfid=<wfid>&workflowId=<workflowId>&is_multilang_set=1`
- **响应要点**：`{isFree, columns, datas}` → 取 `columns + datas` 解析为表格
- **钻取**：无

#### 3.2.33 `wf.node.addin.tabs` — 节点附加操作页签

- **方法与路由**：`POST /api/workflow/nodeSetting/addInOperate/getTabInfo`
- **管线**：`Tabs`
- **固定参数**：无
- **可填参数**：`workflowId*`
- **条件来源**：无
- **请求示例**：`POST /api/workflow/nodeSetting/addInOperate/getTabInfo`，表单 `workflowId=<workflowId>`
- **响应要点**：`datas[{groupid:"fieldSet",title:"字段赋值"},{groupid:"actionSet",title:"外部接口"}]` → 页签表格
- **钻取**：无

#### 3.2.34 `wf.node.pre.addin` — 节点前附加操作

- **方法与路由**：`POST /api/workflow/nodeSetting/addInOperate/getPreAddInOperateCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`workflowId*`、`nodeid*`（节点 ID，可自节点列表钻取）、`ispreoperator="1"`（固定语义：前附加操作）
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/workflow/nodeSetting/addInOperate/getPreAddInOperateCondition`，表单 `workflowId=<workflowId>&nodeid=<nodeId>&ispreoperator=1`
- **响应要点**：`conditioninfo`（大响应约 80KB）、`selectedData`、`datas` 等 → 条件字段表；大响应在「原始 JSON」查看（截断显示）
- **钻取**：无

#### 3.2.35 `wf.node.post.addin` — 节点后附加操作

- **方法与路由**：`POST /api/workflow/nodeSetting/addInOperate/getAddInOperateCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`workflowId*`、`nodeid*`、`ispreoperator="0"`（固定语义：后附加操作）
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/workflow/nodeSetting/addInOperate/getAddInOperateCondition`，表单 `workflowId=<workflowId>&nodeid=<nodeId>&ispreoperator=0`
- **响应要点**：`conditioninfo`、`selectedData`、`datas` 等 → 条件字段表
- **钻取**：无

#### 3.2.36 `wf.node.action.cond` — 节点 Action 外部接口条件

- **方法与路由**：`POST /api/workflow/nodeSetting/addInOperate/getActionSetCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`workflowId*`
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/workflow/nodeSetting/addInOperate/getActionSetCondition`，表单 `workflowId=<workflowId>`
- **响应要点**：`conditioninfo`（domkey：`interfaceType` 等）→ 条件字段表
- **钻取**：无

#### 3.2.37 `wf.node.action.form` — 节点 Action 外部接口表单

- **方法与路由**：`POST /api/integration/workflowflow/getInterfaceRegisterCustomAddForm`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`actionid*`（Action 接口 ID，如 HAR 观测 305/329）、`from="wf"`（来源固定为流程）
- **条件来源**：无
- **请求示例**：`POST /api/integration/workflowflow/getInterfaceRegisterCustomAddForm`，表单 `actionid=<actionId>&from=wf`
- **响应要点**：`hiddenFields{actionid,method,...}, condition` → 键值详情表（只读表单数据）
- **钻取**：无

#### 3.2.38 `wf.form.select.list` — 公共选择项列表

- **方法与路由**：`GET /api/workflow/formManage/publicselect/getSelectList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：无静态参数；条件元数据内嵌于入口响应（`conditioninfo`）
- **条件来源**：内嵌于入口响应（无独立条件条目）
- **请求示例**：`GET /api/workflow/formManage/publicselect/getSelectList?__random__=<毫秒时间戳>`
- **响应要点**：入口 `{conditioninfo, sessionkey, info}` → 解析内嵌 `conditioninfo` 为筛选字段，`sessionkey` 走 WeaTable（列：名称 / 描述 / 是否有明细 / 操作时间；HAR 观测 10 行/页）；关键行键 `id`
- **钻取**：选项 → `wf.form.select.items` [id=row:id]

#### 3.2.39 `wf.form.select.items` — 公共选择项选项

- **方法与路由**：`GET /api/workflow/formManage/publicselect/editselectItem`
- **管线**：`InlineTable`
- **固定参数**：`pid=0`、`statelev=1`、`is_multilang_set=1`
- **可填参数**：`id*`（公共选择项 ID，可自公共选择项列表钻取）
- **条件来源**：无
- **请求示例**：`GET /api/workflow/formManage/publicselect/editselectItem?id=<选择项ID>&pid=0&statelev=1&is_multilang_set=1&__random__=<毫秒时间戳>`
- **响应要点**：`conditioninfo, columns, datas`（选项行：`id`、`optiontext` 等）→ 取 `columns + datas` 解析为表格
- **钻取**：无

#### 3.2.40 `wf.form.tabs` — 表单编辑页签

- **方法与路由**：`POST /api/workflow/formSetting/list/getEditTabInfo`
- **管线**：`Tabs`
- **固定参数**：无
- **可填参数**：`formId*`（表单 ID，可自流程路径列表钻取）、`isBill="1"`（是否单据，默认 1）
- **条件来源**：无
- **请求示例**：`POST /api/workflow/formSetting/list/getEditTabInfo`，表单 `formId=<formId>&isBill=1`
- **响应要点**：`{userRight, datas[{groupid,title}], formName}` → 页签表格
- **钻取**：无

#### 3.2.41 `wf.form.baseinfo.cond` — 表单基本信息条件

- **方法与路由**：`POST /api/workflow/formSetting/baseInfo/getCondition`
- **管线**：`Conditions`
- **固定参数**：`isFromPath=true`、`is_multilang_set=1`
- **可填参数**：`formId*`、`isBill="1"`、`workflowId=""`
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/workflow/formSetting/baseInfo/getCondition`，表单 `formId=<formId>&isBill=1&workflowId=&isFromPath=true&is_multilang_set=1`
- **响应要点**：`conditioninfo`（表单名称 / 描述等）→ 条件字段表
- **钻取**：无

#### 3.2.42 `wf.form.fields` — 流程表单字段列表（表结构）

- **方法与路由**：`POST /api/workflow/formSetting/fieldSet/getFieldList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：`isFromPath=true`
- **可填参数**：`formId*`（表单 ID）、`isBill="1"`、`workflowId=""`；筛选由条件来源 `wf.form.fields.cond` 提供
- **条件来源**：`wf.form.fields.cond`
- **请求示例**：`POST /api/workflow/formSetting/fieldSet/getFieldList`，表单 `formId=<formId>&isBill=1&workflowId=&isFromPath=true`
- **响应要点**：入口 `{detachable, sessionkey, operatelevel}` → WeaTable（列：字段显示名 / 数据库字段名称 / 字段位置 / 表现形式 / 字段类型 / 显示顺序 / 所属分组 / 加密设置；`randomField0..4` = `fieldname, viewtype, fieldhtmltype, detailtable, type` 辅助列隐藏；HAR 观测 73 行）；关键行键 `id` = fieldId；`table/counts` 总数
- **钻取**：字段详情 → `wf.form.field.detail` [fieldId=row:id, formId=param:formId, isBill=const:1]

#### 3.2.43 `wf.form.fields.cond` — 流程表单字段查询条件

- **方法与路由**：`POST /api/workflow/formSetting/fieldSet/getSearchCondition`
- **管线**：`Conditions`
- **固定参数**：`isFromPath=true`
- **可填参数**：`formId*`、`isBill="1"`、`workflowId=""`
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/workflow/formSetting/fieldSet/getSearchCondition`，表单 `formId=<formId>&isBill=1&workflowId=&isFromPath=true`
- **响应要点**：`conditioninfo` 字段查询条件元数据 → 条件字段表
- **钻取**：无

#### 3.2.44 `wf.form.field.detail` — 流程表单字段详情

- **方法与路由**：`GET /api/workflow/formManage/fieldTemplateLib/editField`
- **管线**：`Detail`
- **固定参数**：`templateField=false`、`tableType=mainfield`、`isFromMode=1`、`is_multilang_set=1`
- **可填参数**：`fieldId*`（字段 ID，可自表单字段列表钻取）、`formId*`、`isBill="1"`
- **条件来源**：无
- **请求示例**：`GET /api/workflow/formManage/fieldTemplateLib/editField?fieldId=<fieldId>&formId=<formId>&isBill=1&templateField=false&tableType=mainfield&isFromMode=1&is_multilang_set=1&__random__=<毫秒时间戳>`
- **响应要点**：`condition, fieldInfo{fieldName, description, ownerTable, fieldType, isUsed, ...}` → 键值详情表
- **钻取**：无

### 3.3 建模引擎（60 条 —— `catalog_cube.rs`）

| # | ID | 名称 | 方法与路由 | 管线 |
|---|----|------|-----------|------|
| 1 | `cube.app.list` | 建模应用树 | `GET /api/cube/mode/app/getAppList` | `AppTree` |
| 2 | `cube.app.info` | 建模应用信息 | `GET /api/cube/mode/app/getAppInfo` | `Detail` |
| 3 | `cube.setting.engine` | 建模引擎设置 | `GET /api/cube/setting/getEngineSetting` | `Detail` |
| 4 | `cube.mode.list` | 模块列表 | `GET /api/cube/mode/mode/getModeList` | `Rows("modeList")` |
| 5 | `cube.mode.info` | 模块详情 | `GET /api/cube/mode/mode/getModeInfo` | `Detail` |
| 6 | `cube.mode.rights` | 模块权限 | `GET /api/cube/mode/mode/getModeRightList` | `Detail` |
| 7 | `cube.mode.rightfield` | 模块权限字段 | `GET /api/cube/mode/mode/getModeRightList` | `Detail` |
| 8 | `cube.mode.defaultval` | 模块默认值字段 | `GET /api/cube/mode/mode/getDefaultValFields` | `Detail` |
| 9 | `cube.mode.linkage` | 模块联动设置 | `GET /api/cube/mode/mode/getModelLinkageSet` | `Detail` |
| 10 | `cube.mode.fieldtrigger` | 模块字段触发列表 | `GET /api/cube/mode/mode/getFieldTriggerList` | `WeaTable(TopSessionkey)` |
| 11 | `cube.mode.pageexpend` | 模块页面扩展列表 | `GET /api/cube/mode/mode/getPageExpendList` | `WeaTable(TopSessionkey)` |
| 12 | `cube.mode.layout` | 模块布局列表 | `POST /api/cube/mode/mode/getLayoutList` | `WeaTable(TopSessionkey)` |
| 13 | `cube.mode.fieldauth` | 模块字段授权 | `GET /api/cube/mode/mode/getFieldAuthorizeInfo` | `Detail` |
| 14 | `cube.mode.triggerwf` | 模块触发流程列表 | `GET /api/cube/mode/mode/getModeTriggerWorkflowList` | `WeaTable(TopSessionkey)` |
| 15 | `cube.mode.wftomode` | 流程关联模块列表 | `GET /api/cube/mode/mode/getWorkflowToModeList` | `WeaTable(TopSessionkey)` |
| 16 | `cube.mode.batchimport` | 模块批量导入信息 | `GET /api/cube/mode/mode/getBatchImportInfo` | `Detail` |
| 17 | `cube.mode.condition` | 模块查询条件 | `GET /api/cube/mode/mode/getCondition` | `Detail` |
| 18 | `cube.form.apps` | 建模表单应用下拉 | `GET /api/cube/form/getAllApp` | `Rows("appOptions")` |
| 19 | `cube.form.list` | 建模表单列表 | `GET /api/cube/form/getFormList` | `Rows("formList")` |
| 20 | `cube.form.detailtables` | 建模表单子表列表 | `GET /api/cube/form/getAllDetailTable` | `Rows("dataList")` |
| 21 | `cube.form.allfields` | 建模表单字段元信息 | `GET /api/cube/form/getAllFields` | `Detail` |
| 22 | `cube.form.fields.page` | 建模表单字段分页（表结构） | `GET /api/cube/form/getFormFieldsByPage` | `WeaTable(TypedDatasString)` |
| 23 | `cube.form.indexes` | 建模表单索引 | `GET /api/cube/form/getFormTableIndexes` | `Rows("dataList")` |
| 24 | `cube.form.datasource` | 数据源列表（建模表单） | `GET /api/cube/form/getDataSource` | `Rows("datalist")` |
| 25 | `cube.list.apps` | 查询列表应用下拉 | `GET /api/cube/list/getAllApp` | `Rows("appOptions")` |
| 26 | `cube.list.list` | 查询列表清单 | `GET /api/cube/mode/list/getListList` | `Rows("listList")` |
| 27 | `cube.list.info` | 查询列表详情 | `GET /api/cube/mode/list/getListInfo` | `Detail` |
| 28 | `cube.list.tabsnum` | 查询列表页签数量 | `GET /api/cube/list/getTabsNum` | `Detail` |
| 29 | `cube.list.jscode` | 查询列表脚本区 | `GET /api/cube/list/getJsCodeArea` | `Detail` |
| 30 | `cube.list.quicksearch` | 查询列表快捷搜索 | `GET /api/cube/list/getQuickSearchInfo` | `Detail` |
| 31 | `cube.list.buttons` | 查询列表自定义按钮 | `GET /api/cube/mode/list/getCustomButtonList` | `Rows("buttonList")` |
| 32 | `cube.list.fieldset.info` | 查询列表字段设置入口 | `GET /api/cube/mode/list/getFieldSetInfo` | `Detail` |
| 33 | `cube.list.fieldset.page` | 查询列表字段分页 | `GET /api/cube/list/getFieldSetInfoByPage` | `WeaTable(TypedDatasString)` |
| 34 | `cube.list.countset` | 查询列表统计设置 | `GET /api/cube/list/getCountSetList` | `Detail` |
| 35 | `cube.list.rights` | 查询列表权限 | `GET /api/cube/list/getRightInfo` | `Detail` |
| 36 | `cube.list.batchset` | 查询列表批量设置 | `GET /api/cube/list/getBatchSetInfo` | `Detail` |
| 37 | `cube.list.mergeline` | 查询列表合并行 | `POST /api/cube/list/getMergeLineInfo` | `Detail` |
| 38 | `cube.browser.list` | 浏览按钮清单 | `GET /api/cube/mode/browser/getBrowserList` | `Rows("browserList")` |
| 39 | `cube.browser.info` | 浏览按钮详情 | `GET /api/cube/mode/browser/getBrowserInfo` | `Detail` |
| 40 | `cube.browser.items.page` | 浏览按钮列表项分页 | `GET /api/cube/browser/getBrowserListByPage` | `WeaTable(TypedDatasString)` |
| 41 | `cube.browser.fields.info` | 浏览按钮字段入口 | `GET /api/cube/browser/getAllFields` | `Detail` |
| 42 | `cube.browser.fields.page` | 浏览按钮字段分页 | `GET /api/cube/browser/getBrowserFieldsByPage` | `WeaTable(TypedDatasString)` |
| 43 | `cube.browser.buttoninfo` | 浏览按钮按钮信息 | `GET /api/cube/browser/getBrowserButtonInfo` | `Detail` |
| 44 | `cube.modetree.list` | 模式树列表 | `GET /api/cube/modeTree/getTreeList` | `Rows("treeList")` |
| 45 | `cube.remind.list` | 提醒列表 | `GET /api/cube/remind/getRemindList` | `Rows("remindList")` |
| 46 | `cube.remind.timedtask` | 提醒定时任务 | `GET /api/cube/remind/getTimedTask` | `Rows("taskList")` |
| 47 | `cube.remind.jobbase` | 提醒任务基础信息 | `GET /api/cube/remind/getRemindJobBase` | `Detail` |
| 48 | `cube.remind.rule` | 提醒规则信息 | `GET /api/cube/remind/getRemindRuleinfo` | `Rows("viewRemindRuleList")` |
| 49 | `cube.resource.list` | 资源列表 | `GET /api/cube/resource/getResourceList` | `Rows("dataList")` |
| 50 | `cube.board.list` | 看板列表 | `GET /api/cube/board/getBoardList` | `Rows("boardList")` |
| 51 | `cube.custompage.list` | 自定义页面列表 | `GET /api/cube/custompage/getCustomPageList` | `Rows("browserList")` |
| 52 | `cube.custompage.info` | 自定义页面信息 | `GET /api/cube/custompage/getCustomPageInfo` | `Detail` |
| 53 | `cube.interface.list` | 接口引擎列表 | `GET /api/cube/interface/engine/getInterfaceListCommon` | `Rows("datas")` |
| 54 | `cube.interface.configs` | 接口配置列表 | `GET /api/cube/interface/engine/getSaveOrUpdateConfigList` | `Rows("datas")` |
| 55 | `cube.interface.configinfo` | 接口配置详情 | `GET /api/cube/interface/engine/getCubeInterfaceConfigInfo` | `Detail` |
| 56 | `cube.setting.fonts` | 服务器字体列表 | `GET /api/cube/setting/getServerFonts` | `Detail` |
| 57 | `cube.setting.secondpwd` | 二次密码列表 | `GET /api/cube/setting/getSecondPwdList` | `Rows("datas")` |
| 58 | `cube.license` | 建模许可检查 | `GET /api/cube/lic/checkLic` | `Detail` |
| 59 | `cube.right.check` | 建模权限检查 | `GET /api/cube/mode/getHasRight` | `Detail` |
| 60 | `cube.mode.right.check` | 建模模块权限检查 | `GET /api/cube/mode/getHasModeRight` | `Detail` |

#### 3.3.1 `cube.app.list` — 建模应用树

- **方法与路由**：`GET /api/cube/mode/app/getAppList`
- **管线**：`AppTree`
- **固定参数**：无
- **可填参数**：`from=""`（来源，空=全部）
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/app/getAppList?from=&__random__=<毫秒时间戳>`
- **响应要点**：`appList[{id,name,childs[{id,name,key}]}]`、`detach`；`AppTree` 展平子项为行（列：应用ID / 应用名称 / 子项ID / 子项名称 / 表名 `subname`，`row.raw` 合并 `appid`）
- **钻取**（均 appid=row:appid\|key\|id，依次取行 `appid`、`key`、`id` 候选）：
  - 模块列表 → `cube.mode.list` [appid=row:appid|key|id]
  - 建模表单 → `cube.form.list` [appid=row:appid|key|id]
  - 查询列表 → `cube.list.list` [appid=row:appid|key|id]
  - 浏览按钮 → `cube.browser.list` [appid=row:appid|key|id]
  - 模式树 → `cube.modetree.list` [appid=row:appid|key|id]
  - 看板 → `cube.board.list` [appid=row:appid|key|id]
  - 自定义页面 → `cube.custompage.list` [appid=row:appid|key|id]
  - 应用信息 → `cube.app.info` [appid=row:appid|key|id]

#### 3.3.2 `cube.app.info` — 建模应用信息

- **方法与路由**：`GET /api/cube/mode/app/getAppInfo`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`appid*`（应用 ID，可自应用树钻取）、`subCompanyId="-1"`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/app/getAppInfo?appid=<appid>&subCompanyId=-1&__random__=<毫秒时间戳>`
- **响应要点**：`baseInfo, components, childNum` → 键值详情表
- **钻取**：无

#### 3.3.3 `cube.setting.engine` — 建模引擎设置

- **方法与路由**：`GET /api/cube/setting/getEngineSetting`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`GET /api/cube/setting/getEngineSetting?__random__=<毫秒时间戳>`
- **响应要点**：`waterFont, waterSize, logLevel, ...` → 键值详情表
- **钻取**：无

#### 3.3.4 `cube.mode.list` — 模块列表

- **方法与路由**：`GET /api/cube/mode/mode/getModeList`
- **管线**：`Rows("modeList")`
- **固定参数**：无
- **可填参数**：`appid*`（应用 ID，可自应用树钻取）、`appidForAppname←appid`（应用 ID 为空时取 `appid`）、`aLLorCurrentKey=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/mode/getModeList?appid=<appid>&appidForAppname=<appid>&aLLorCurrentKey=&__random__=<毫秒时间戳>`
- **响应要点**：`appName`、`modeList[{key,domid,name,subname,vformtype,isvirtualform}]` → 表格；关键行键 `key` / `domid`
- **钻取**（均 modeid=row:key|domid，依次取 `key`、`domid` 候选）：
  - 模块详情 → `cube.mode.info` [appid=param:appid, modeid=row:key|domid]
  - 模块权限 → `cube.mode.rights` [modeid=row:key|domid]
  - 默认值字段 → `cube.mode.defaultval` [modeid=row:key|domid]
  - 联动设置 → `cube.mode.linkage` [modeid=row:key|domid]
  - 字段触发 → `cube.mode.fieldtrigger` [modeid=row:key|domid]
  - 页面扩展 → `cube.mode.pageexpend` [modeid=row:key|domid]
  - 布局列表 → `cube.mode.layout` [modeid=row:key|domid]
  - 字段授权 → `cube.mode.fieldauth` [modeid=row:key|domid]
  - 触发流程 → `cube.mode.triggerwf` [modeid=row:key|domid]
  - 关联流程 → `cube.mode.wftomode` [modeid=row:key|domid]
  - 批量导入 → `cube.mode.batchimport` [modeid=row:key|domid]
  - 查询条件 → `cube.mode.condition` [modeid=row:key|domid]

#### 3.3.5 `cube.mode.info` — 模块详情

- **方法与路由**：`GET /api/cube/mode/mode/getModeInfo`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`appid*`、`modeid*`（模块 ID，可自模块列表钻取）、`currentSubCompanyId="-1"`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/mode/getModeInfo?appid=<appid>&modeid=<modeid>&currentSubCompanyId=-1&__random__=<毫秒时间戳>`
- **响应要点**：`datas{formid, modetype, attitle, ...}, fields, ...` → 键值详情表
- **钻取**：无

#### 3.3.6 `cube.mode.rights` — 模块权限

- **方法与路由**：`GET /api/cube/mode/mode/getModeRightList`
- **管线**：`Detail`
- **固定参数**：`operation=getModeRightList`、`loadAllData=1`
- **可填参数**：`modeid*`、`righttype=""`、`currentSubCompanyId="-1"`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/mode/getModeRightList?operation=getModeRightList&loadAllData=1&modeid=<modeid>&righttype=&currentSubCompanyId=-1&__random__=<毫秒时间戳>`
- **响应要点**：`rightListInfo{editRightList, viewRightList, ...}` → 键值详情表
- **钻取**：无

#### 3.3.7 `cube.mode.rightfield` — 模块权限字段

- **方法与路由**：`GET /api/cube/mode/mode/getModeRightList`
- **管线**：`Detail`
- **固定参数**：`operation=getModeRightField`
- **可填参数**：`modeid*`、`righttype=""`、`currentSubCompanyId="-1"`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/mode/getModeRightList?operation=getModeRightField&modeid=<modeid>&righttype=&currentSubCompanyId=-1&__random__=<毫秒时间戳>`
- **响应要点**：`modeRightField` → 键值详情表
- **钻取**：无

#### 3.3.8 `cube.mode.defaultval` — 模块默认值字段

- **方法与路由**：`GET /api/cube/mode/mode/getDefaultValFields`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`modeid*`、`operation="fieldList"`（`Select: fieldList / defualtValList`）、`currentSubCompanyId="-1"`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/mode/getDefaultValFields?modeid=<modeid>&operation=fieldList&currentSubCompanyId=-1&__random__=<毫秒时间戳>`
- **响应要点**：`operation=fieldList` → `otherParam, fieldList`；`operation=defualtValList` → `defualtValList` → 键值详情表
- **钻取**：无

#### 3.3.9 `cube.mode.linkage` — 模块联动设置

- **方法与路由**：`GET /api/cube/mode/mode/getModelLinkageSet`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`modeid*`、`currentSubCompanyId="-1"`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/mode/getModelLinkageSet?modeid=<modeid>&currentSubCompanyId=-1&__random__=<毫秒时间戳>`
- **响应要点**：`modeLinkageData{editfield, selectfieldvalue, datas}` → 键值详情表
- **钻取**：无

#### 3.3.10 `cube.mode.fieldtrigger` — 模块字段触发列表

- **方法与路由**：`GET /api/cube/mode/mode/getFieldTriggerList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：`modeid*`、`operation="getList"`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/mode/getFieldTriggerList?modeid=<modeid>&operation=getList&__random__=<毫秒时间戳>`
- **响应要点**：入口 `{sessionkey}` → WeaTable 字段触发行；`table/counts` 总数
- **钻取**：无

#### 3.3.11 `cube.mode.pageexpend` — 模块页面扩展列表

- **方法与路由**：`GET /api/cube/mode/mode/getPageExpendList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：`modeid*`、`operation="getList"`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/mode/getPageExpendList?modeid=<modeid>&operation=getList&__random__=<毫秒时间戳>`
- **响应要点**：入口 `{sessionkey}` → WeaTable（HAR 观测 10 行/页）；`table/counts` 总数
- **钻取**：无

#### 3.3.12 `cube.mode.layout` — 模块布局列表

- **方法与路由**：`POST /api/cube/mode/mode/getLayoutList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：`searchType=all`
- **可填参数**：`modeid*`
- **条件来源**：无
- **请求示例**：`POST /api/cube/mode/mode/getLayoutList`，表单 `searchType=all&modeid=<modeid>`
- **响应要点**：入口 `{sessionkey}` → WeaTable（HAR 观测 3 行）；`table/counts` 总数
- **钻取**：无

#### 3.3.13 `cube.mode.fieldauth` — 模块字段授权

- **方法与路由**：`GET /api/cube/mode/mode/getFieldAuthorizeInfo`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`modeid*`、`currentSubCompanyId="-1"`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/mode/getFieldAuthorizeInfo?modeid=<modeid>&currentSubCompanyId=-1&__random__=<毫秒时间戳>`
- **响应要点**：`fieldAuthorizeInfo{datas[]}` → 键值详情表
- **钻取**：无

#### 3.3.14 `cube.mode.triggerwf` — 模块触发流程列表

- **方法与路由**：`GET /api/cube/mode/mode/getModeTriggerWorkflowList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：`searchType=all`
- **可填参数**：`modeid*`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/mode/getModeTriggerWorkflowList?searchType=all&modeid=<modeid>&__random__=<毫秒时间戳>`
- **响应要点**：入口 `{sessionkey}` → WeaTable 触发流程行；`table/counts` 总数
- **钻取**：无

#### 3.3.15 `cube.mode.wftomode` — 流程关联模块列表

- **方法与路由**：`GET /api/cube/mode/mode/getWorkflowToModeList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：`searchType=all`、`isFromWorkflow=false`
- **可填参数**：`modeid*`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/mode/getWorkflowToModeList?searchType=all&isFromWorkflow=false&modeid=<modeid>&__random__=<毫秒时间戳>`
- **响应要点**：入口 `{sessionkey}` → WeaTable 关联流程行；`table/counts` 总数
- **钻取**：无

#### 3.3.16 `cube.mode.batchimport` — 模块批量导入信息

- **方法与路由**：`GET /api/cube/mode/mode/getBatchImportInfo`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`modeid*`、`isSinglePage="0"`、`customid=""`、`currentSubCompanyId="-1"`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/mode/getBatchImportInfo?modeid=<modeid>&isSinglePage=0&customid=&currentSubCompanyId=-1&__random__=<毫秒时间戳>`
- **响应要点**：`batchImportInfo{...}` → 键值详情表
- **钻取**：无

#### 3.3.17 `cube.mode.condition` — 模块查询条件

- **方法与路由**：`GET /api/cube/mode/mode/getCondition`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`modeid*`、`type="listCondition"`、`objid=""`、`customid=""`、`operation="getConditionInfo"`（`Select: getConditionInfo / getConditionField`）
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/mode/getCondition?modeid=<modeid>&type=listCondition&objid=&customid=&operation=getConditionInfo&__random__=<毫秒时间戳>`
- **响应要点**：`operation=getConditionInfo` → `conditionInfo, root`；`operation=getConditionField` → `conditionField{browserOption, selectOption}` → 键值详情表
- **钻取**：无

#### 3.3.18 `cube.form.apps` — 建模表单应用下拉

- **方法与路由**：`GET /api/cube/form/getAllApp`
- **管线**：`Rows("appOptions")`
- **固定参数**：无
- **可填参数**：`appid=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/form/getAllApp?appid=&__random__=<毫秒时间戳>`
- **响应要点**：`appOptions[{showname,key}]` → 表格
- **钻取**：无

#### 3.3.19 `cube.form.list` — 建模表单列表

- **方法与路由**：`GET /api/cube/form/getFormList`
- **管线**：`Rows("formList")`
- **固定参数**：无
- **可填参数**：`appid*`、`appidForAppname←appid`、`aLLorCurrentKey=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/form/getFormList?appid=<appid>&appidForAppname=<appid>&aLLorCurrentKey=&__random__=<毫秒时间戳>`
- **响应要点**：`formList[{id, tablename, labelname, detailtablecount, indexid, isvirtualform}]`（HAR 观测 43 条）→ 表格；关键行键 `id`
- **钻取**：
  - 子表 → `cube.form.detailtables` [formid=row:id]
  - 字段元信息 → `cube.form.allfields` [formid=row:id]
  - 字段分页（表结构）→ `cube.form.fields.page` [formid=row:id]
  - 索引 → `cube.form.indexes` [formid=row:id]

#### 3.3.20 `cube.form.detailtables` — 建模表单子表列表

- **方法与路由**：`GET /api/cube/form/getAllDetailTable`
- **管线**：`Rows("dataList")`
- **固定参数**：无
- **可填参数**：`formid*`（表单 ID，可自建模表单列表钻取）
- **条件来源**：无
- **请求示例**：`GET /api/cube/form/getAllDetailTable?formid=<formid>&__random__=<毫秒时间戳>`
- **响应要点**：`dataList[{id, tablename, billid, title, uuid}]` → 表格
- **钻取**：无

#### 3.3.21 `cube.form.allfields` — 建模表单字段元信息

- **方法与路由**：`GET /api/cube/form/getAllFields`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`formid*`、`detailtable=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/form/getAllFields?formid=<formid>&detailtable=&__random__=<毫秒时间戳>`
- **响应要点**：`treeList, browserArr, selectItemInfo` → 键值详情表
- **钻取**：无

#### 3.3.22 `cube.form.fields.page` — 建模表单字段分页（表结构）

- **方法与路由**：`GET /api/cube/form/getFormFieldsByPage`
- **管线**：`WeaTable(TypedDatasString)`
- **固定参数**：无
- **可填参数**：`formid*`、`detailtable=""`、`searchvalue=""`；`columns_hint`：`fieldlabelname` / `fieldname` / `fieldtype` / `htmltype` / `ordernum` / `isselect` / `isencryption` / `needlog`
- **条件来源**：无
- **请求示例**：`GET /api/cube/form/getFormFieldsByPage?formid=<formid>&detailtable=&searchvalue=&__random__=<毫秒时间戳>`
- **响应要点**：入口 `{type:1, datas:"<dataKey>"}` → WeaTable（HAR 观测 35 行：`fieldname, fieldlabelname, fieldtype, htmltype, fielddbtype, label, id, ordernum, isencrypt, ...`）；`columns` 仅 `randomFieldId` 时按 `columns_hint` 建列；`table/counts` 总数
- **钻取**：无

#### 3.3.23 `cube.form.indexes` — 建模表单索引

- **方法与路由**：`GET /api/cube/form/getFormTableIndexes`
- **管线**：`Rows("dataList")`
- **固定参数**：无
- **可填参数**：`formid*`
- **条件来源**：无
- **请求示例**：`GET /api/cube/form/getFormTableIndexes?formid=<formid>&__random__=<毫秒时间戳>`
- **响应要点**：`dataList[{indexname, indextablename, indextype, indexstatus, fieldList[{indexfieldname, indexfieldcolid}]}]` → 表格
- **钻取**：无

#### 3.3.24 `cube.form.datasource` — 数据源列表（建模表单）

- **方法与路由**：`GET /api/cube/form/getDataSource`
- **管线**：`Rows("datalist")`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`GET /api/cube/form/getDataSource?__random__=<毫秒时间戳>`
- **响应要点**：`datalist[{pointid, dbType}]` → 表格
- **钻取**：无

#### 3.3.25 `cube.list.apps` — 查询列表应用下拉

- **方法与路由**：`GET /api/cube/list/getAllApp`
- **管线**：`Rows("appOptions")`
- **固定参数**：无
- **可填参数**：`appid=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/list/getAllApp?appid=&__random__=<毫秒时间戳>`
- **响应要点**：`appOptions[{showname,key}]` → 表格
- **钻取**：无

#### 3.3.26 `cube.list.list` — 查询列表清单

- **方法与路由**：`GET /api/cube/mode/list/getListList`
- **管线**：`Rows("listList")`
- **固定参数**：无
- **可填参数**：`appid*`、`appidForAppname←appid`、`aLLorCurrentKey=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/list/getListList?appid=<appid>&appidForAppname=<appid>&aLLorCurrentKey=&__random__=<毫秒时间戳>`
- **响应要点**：`listList[{key, domid, name, subname, isvirtualform}]` → 表格；关键行键 `key` / `domid`
- **钻取**（均 customid/自定义键 = row:key\|domid，依次取 `key`、`domid` 候选）：
  - 列表详情 → `cube.list.info` [customid=row:key|domid]
  - 页签数量 → `cube.list.tabsnum` [customid=row:key|domid]
  - 脚本区 → `cube.list.jscode` [customId=row:key|domid]（注意目标键为 `customId`）
  - 快捷搜索 → `cube.list.quicksearch` [customid=row:key|domid]
  - 自定义按钮 → `cube.list.buttons` [customId=row:key|domid]（注意目标键为 `customId`）
  - 字段设置入口 → `cube.list.fieldset.info` [customid=row:key|domid]
  - 字段分页 → `cube.list.fieldset.page` [customid=row:key|domid]
  - 统计设置 → `cube.list.countset` [customid=row:key|domid]
  - 权限 → `cube.list.rights` [id=row:key|domid]
  - 批量设置 → `cube.list.batchset` [id=row:key|domid]
  - 合并行 → `cube.list.mergeline` [customid=row:key|domid]

#### 3.3.27 `cube.list.info` — 查询列表详情

- **方法与路由**：`GET /api/cube/mode/list/getListInfo`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`customid*`（查询列表 ID，可自查询列表清单钻取）、`isdetach="1"`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/list/getListInfo?customid=<customid>&isdetach=1&__random__=<毫秒时间戳>`
- **响应要点**：`datas{formid, customname, ...}, fields{detailtable, modeid, disquicksearch}` → 键值详情表
- **钻取**：无

#### 3.3.28 `cube.list.tabsnum` — 查询列表页签数量

- **方法与路由**：`GET /api/cube/list/getTabsNum`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`customid*`、`buttonname=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/list/getTabsNum?customid=<customid>&buttonname=&__random__=<毫秒时间戳>`
- **响应要点**：`customButtonNum, countSetNum, quickSearchNum, ...` → 键值详情表
- **钻取**：无

#### 3.3.29 `cube.list.jscode` — 查询列表脚本区

- **方法与路由**：`GET /api/cube/list/getJsCodeArea`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`customId*`（注意大写 I）
- **条件来源**：无
- **请求示例**：`GET /api/cube/list/getJsCodeArea?customId=<customid>&__random__=<毫秒时间戳>`
- **响应要点**：`scriptStr, script{codejs, codecss}` → 键值详情表（脚本以文本展示，不执行）
- **钻取**：无

#### 3.3.30 `cube.list.quicksearch` — 查询列表快捷搜索

- **方法与路由**：`GET /api/cube/list/getQuickSearchInfo`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`customid*`
- **条件来源**：无
- **请求示例**：`GET /api/cube/list/getQuickSearchInfo?customid=<customid>&__random__=<毫秒时间戳>`
- **响应要点**：`options[{showname, key, fieldid, type, isdetailtable}], datas, setting` → 键值详情表
- **钻取**：无

#### 3.3.31 `cube.list.buttons` — 查询列表自定义按钮

- **方法与路由**：`GET /api/cube/mode/list/getCustomButtonList`
- **管线**：`Rows("buttonList")`
- **固定参数**：无
- **可填参数**：`customId*`（注意大写 I）、`buttonname=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/list/getCustomButtonList?customId=<customid>&buttonname=&__random__=<毫秒时间戳>`
- **响应要点**：`buttonList, modeid` → 表格
- **钻取**：无

#### 3.3.32 `cube.list.fieldset.info` — 查询列表字段设置入口

- **方法与路由**：`GET /api/cube/mode/list/getFieldSetInfo`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`customid*`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/list/getFieldSetInfo?customid=<customid>&__random__=<毫秒时间戳>`
- **响应要点**：`detailtable, norightlist, isWorlFlowTable, isVirtualForm` → 键值详情表
- **钻取**：无

#### 3.3.33 `cube.list.fieldset.page` — 查询列表字段分页

- **方法与路由**：`GET /api/cube/list/getFieldSetInfoByPage`
- **管线**：`WeaTable(TypedDatasString)`
- **固定参数**：无
- **可填参数**：`customid*`、`searchvalue=""`；`columns_hint`：`fieldlabelname` / `fieldname` / `isshow` / `isquery` / `isorder` / `istitle` / `viewtype` / `editable` / `ordernum`
- **条件来源**：无
- **请求示例**：`GET /api/cube/list/getFieldSetInfoByPage?customid=<customid>&searchvalue=&__random__=<毫秒时间戳>`
- **响应要点**：入口 `{type:1, datas:"<dataKey>"}` → WeaTable（HAR 观测 12 行：`fieldname, fieldlabelname, isquery, isorder, isshow, ...`）；按 `columns_hint` 建列；`table/counts` 总数
- **钻取**：无

#### 3.3.34 `cube.list.countset` — 查询列表统计设置

- **方法与路由**：`GET /api/cube/list/getCountSetList`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`customid*`
- **条件来源**：无
- **请求示例**：`GET /api/cube/list/getCountSetList?customid=<customid>&__random__=<毫秒时间戳>`
- **响应要点**：`CountSetData, countDisplayPosition` → 键值详情表
- **钻取**：无

#### 3.3.35 `cube.list.rights` — 查询列表权限

- **方法与路由**：`GET /api/cube/list/getRightInfo`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`id*`（查询列表 ID，可自查询列表清单钻取）
- **条件来源**：无
- **请求示例**：`GET /api/cube/list/getRightInfo?id=<id>&__random__=<毫秒时间戳>`
- **响应要点**：`exportRightList, viewRightList, editRightList, ...` → 键值详情表
- **钻取**：无

#### 3.3.36 `cube.list.batchset` — 查询列表批量设置

- **方法与路由**：`GET /api/cube/list/getBatchSetInfo`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`id*`
- **条件来源**：无
- **请求示例**：`GET /api/cube/list/getBatchSetInfo?id=<id>&__random__=<毫秒时间戳>`
- **响应要点**：`modeid, datas[{expendname, operatename, isuse, ...}]` → 键值详情表
- **钻取**：无

#### 3.3.37 `cube.list.mergeline` — 查询列表合并行

- **方法与路由**：`POST /api/cube/list/getMergeLineInfo`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`customid*`、`operate="get"`（只读获取）
- **条件来源**：无
- **请求示例**：`POST /api/cube/list/getMergeLineInfo`，表单 `customid=<customid>&operate=get`
- **响应要点**：`mergeInfos, mergeFields, fieldinfos[{fieldname, showname, fieldid}]` → 键值详情表
- **钻取**：无
- **备注**：`operate` 固定为 `get`，仅查询不修改

#### 3.3.38 `cube.browser.list` — 浏览按钮清单

- **方法与路由**：`GET /api/cube/mode/browser/getBrowserList`
- **管线**：`Rows("browserList")`
- **固定参数**：无
- **可填参数**：`appid*`、`appidForAppname←appid`、`aLLorCurrentKey=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/browser/getBrowserList?appid=<appid>&appidForAppname=<appid>&aLLorCurrentKey=&__random__=<毫秒时间戳>`
- **响应要点**：`browserList[{key, domid, name, subname, typename, isvirtualform}]`（HAR 观测 5 条）→ 表格；关键行键 `key` / `domid`
- **钻取**：
  - 详情 → `cube.browser.info` [browserid=row:key|domid, appid=param:appid]
  - 字段入口 → `cube.browser.fields.info` [id=row:key|domid]
  - 字段分页 → `cube.browser.fields.page` [id=row:key|domid]

#### 3.3.39 `cube.browser.info` — 浏览按钮详情

- **方法与路由**：`GET /api/cube/mode/browser/getBrowserInfo`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`browserid*`（浏览按钮 ID，可自浏览按钮清单钻取）、`appid*`、`isdetach="1"`
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/browser/getBrowserInfo?browserid=<browserid>&appid=<appid>&isdetach=1&__random__=<毫秒时间戳>`
- **响应要点**：`datas{formid, customname, modetype, defaultsql, pagenumber, ...}, fields` → 键值详情表
- **钻取**：无

#### 3.3.40 `cube.browser.items.page` — 浏览按钮列表项分页

- **方法与路由**：`GET /api/cube/browser/getBrowserListByPage`
- **管线**：`WeaTable(TypedDatasString)`
- **固定参数**：无
- **可填参数**：`showName=""`、`name=""`、`objid=""`、`thisServiceId=""`；`columns_hint`：`showname` / `name` / `refField` / `customid` / `datasourceid` / `sqltext`
- **条件来源**：无
- **请求示例**：`GET /api/cube/browser/getBrowserListByPage?showName=&name=&objid=&thisServiceId=&__random__=<毫秒时间戳>`
- **响应要点**：入口 `{type:1, datas:"<dataKey>"}` → WeaTable（`id, showname, name, refField, customid, sqltext, datasourceid, ...`）；按 `columns_hint` 建列；`table/counts` 总数
- **钻取**：无

#### 3.3.41 `cube.browser.fields.info` — 浏览按钮字段入口

- **方法与路由**：`GET /api/cube/browser/getAllFields`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`id*`（浏览按钮 ID，可自浏览按钮清单钻取）
- **条件来源**：无
- **请求示例**：`GET /api/cube/browser/getAllFields?id=<id>&__random__=<毫秒时间戳>`
- **响应要点**：`{detailtable, isbrowser, isVirtualForm}` → 键值详情表
- **钻取**：无

#### 3.3.42 `cube.browser.fields.page` — 浏览按钮字段分页

- **方法与路由**：`GET /api/cube/browser/getBrowserFieldsByPage`
- **管线**：`WeaTable(TypedDatasString)`
- **固定参数**：无
- **可填参数**：`id*`、`searchvalue=""`；`columns_hint`：`fieldlabelname` / `fieldname` / `fielddbtype` / `fieldtype` / `isshow` / `isquery` / `isorder` / `ispk` / `isquicksearch` / `isencrypt`
- **条件来源**：无
- **请求示例**：`GET /api/cube/browser/getBrowserFieldsByPage?id=<id>&searchvalue=&__random__=<毫秒时间戳>`
- **响应要点**：入口 `{type:1, datas:"<dataKey>"}` → WeaTable（HAR 观测 12 行：`fieldname, fieldlabelname, fielddbtype, fieldtype, isshow, isquery, isorder, ispk, isquicksearch, ...`）；按 `columns_hint` 建列；`table/counts` 总数
- **钻取**：无

#### 3.3.43 `cube.browser.buttoninfo` — 浏览按钮按钮信息

- **方法与路由**：`GET /api/cube/browser/getBrowserButtonInfo`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`showname*`（浏览按钮显示名，如 `bip_qjlx`）
- **条件来源**：无
- **请求示例**：`GET /api/cube/browser/getBrowserButtonInfo?showname=<showname>&__random__=<毫秒时间戳>`
- **响应要点**：`datainfo{initlinkurl, haslinkurl, checkSearchById, searchById, ...}` → 键值详情表
- **钻取**：无

#### 3.3.44 `cube.modetree.list` — 模式树列表

- **方法与路由**：`GET /api/cube/modeTree/getTreeList`
- **管线**：`Rows("treeList")`
- **固定参数**：无
- **可填参数**：`appid*`、`appidForAppname←appid`、`aLLorCurrentKey=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/modeTree/getTreeList?appid=<appid>&appidForAppname=<appid>&aLLorCurrentKey=&__random__=<毫秒时间戳>`
- **响应要点**：`treeList[]` 模式树节点 → 表格
- **钻取**：无

#### 3.3.45 `cube.remind.list` — 提醒列表

- **方法与路由**：`GET /api/cube/remind/getRemindList`
- **管线**：`Rows("remindList")`
- **固定参数**：无
- **可填参数**：`appid*`、`appidForAppname←appid`、`aLLorCurrentKey=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/remind/getRemindList?appid=<appid>&appidForAppname=<appid>&aLLorCurrentKey=&__random__=<毫秒时间戳>`
- **响应要点**：`remindList[{id, name, desc}]` → 表格；关键行键 `id`
- **钻取**：
  - 定时任务 → `cube.remind.timedtask` [appid=param:appid, id=row:id]
  - 任务基础 → `cube.remind.jobbase` [appid=param:appid, id=row:id]
  - 提醒规则 → `cube.remind.rule` [id=row:id]

#### 3.3.46 `cube.remind.timedtask` — 提醒定时任务

- **方法与路由**：`GET /api/cube/remind/getTimedTask`
- **管线**：`Rows("taskList")`
- **固定参数**：无
- **可填参数**：`appid*`、`id*`（提醒 ID，可自提醒列表钻取）
- **条件来源**：无
- **请求示例**：`GET /api/cube/remind/getTimedTask?appid=<appid>&id=<id>&__random__=<毫秒时间戳>`
- **响应要点**：`taskList[{id, name, isenable, remindtype, tasktype}]` → 表格
- **钻取**：无

#### 3.3.47 `cube.remind.jobbase` — 提醒任务基础信息

- **方法与路由**：`GET /api/cube/remind/getRemindJobBase`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`appid*`、`id*`
- **条件来源**：无
- **请求示例**：`GET /api/cube/remind/getRemindJobBase?appid=<appid>&id=<id>&__random__=<毫秒时间戳>`
- **响应要点**：`fieldnameMap, ...` → 键值详情表
- **钻取**：无

#### 3.3.48 `cube.remind.rule` — 提醒规则信息

- **方法与路由**：`GET /api/cube/remind/getRemindRuleinfo`
- **管线**：`Rows("viewRemindRuleList")`
- **固定参数**：无
- **可填参数**：`id*`
- **条件来源**：无
- **请求示例**：`GET /api/cube/remind/getRemindRuleinfo?id=<id>&__random__=<毫秒时间戳>`
- **响应要点**：`viewRemindRuleList` 提醒规则行 → 表格
- **钻取**：无

#### 3.3.49 `cube.resource.list` — 资源列表

- **方法与路由**：`GET /api/cube/resource/getResourceList`
- **管线**：`Rows("dataList")`
- **固定参数**：无
- **可填参数**：`appid*`、`appidForAppname←appid`、`aLLorCurrentKey=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/resource/getResourceList?appid=<appid>&appidForAppname=<appid>&aLLorCurrentKey=&__random__=<毫秒时间戳>`
- **响应要点**：`dataList` 资源行 → 表格
- **钻取**：无

#### 3.3.50 `cube.board.list` — 看板列表

- **方法与路由**：`GET /api/cube/board/getBoardList`
- **管线**：`Rows("boardList")`
- **固定参数**：无
- **可填参数**：`appid*`、`appidForAppname←appid`、`aLLorCurrentKey=""`、`currentSubCompanyId="-1"`
- **条件来源**：无
- **请求示例**：`GET /api/cube/board/getBoardList?appid=<appid>&appidForAppname=<appid>&aLLorCurrentKey=&currentSubCompanyId=-1&__random__=<毫秒时间戳>`
- **响应要点**：`boardList` 看板行 → 表格
- **钻取**：无

#### 3.3.51 `cube.custompage.list` — 自定义页面列表

- **方法与路由**：`GET /api/cube/custompage/getCustomPageList`
- **管线**：`Rows("browserList")`
- **固定参数**：无
- **可填参数**：`appid*`、`appidForAppname←appid`、`aLLorCurrentKey=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/custompage/getCustomPageList?appid=<appid>&appidForAppname=<appid>&aLLorCurrentKey=&__random__=<毫秒时间戳>`
- **响应要点**：`browserList` 自定义页面行 → 表格（行键含页面 ID）
- **钻取**：无

#### 3.3.52 `cube.custompage.info` — 自定义页面信息

- **方法与路由**：`GET /api/cube/custompage/getCustomPageInfo`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`pageid*`（自定义页面 ID）
- **条件来源**：无
- **请求示例**：`GET /api/cube/custompage/getCustomPageInfo?pageid=<pageid>&__random__=<毫秒时间戳>`
- **响应要点**：`datas, propdatas` → 键值详情表
- **钻取**：无

#### 3.3.53 `cube.interface.list` — 接口引擎列表

- **方法与路由**：`GET /api/cube/interface/engine/getInterfaceListCommon`
- **管线**：`Rows("datas")`
- **固定参数**：`action=getInterfaceList`
- **可填参数**：`pageSize="10"`、`current="1"`、`total="0"`、`interfacetype=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/interface/engine/getInterfaceListCommon?action=getInterfaceList&pageSize=10&current=1&total=0&interfacetype=&__random__=<毫秒时间戳>`
- **响应要点**：`{total, datas, current, pageSize}` → `Rows("datas")` 表格
- **钻取**：无
- **备注**：该接口引擎列表为只读；接口引擎的授权列表接口（返回明文密码）已按 §6.5 排除，不在接入目录

#### 3.3.54 `cube.interface.configs` — 接口配置列表

- **方法与路由**：`GET /api/cube/interface/engine/getSaveOrUpdateConfigList`
- **管线**：`Rows("datas")`
- **固定参数**：无
- **可填参数**：`pageSize="10"`、`current="1"`、`showName=""`、`name=""`、`restful_modeid=""`、`interfacetype=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/interface/engine/getSaveOrUpdateConfigList?pageSize=10&current=1&showName=&name=&restful_modeid=&interfacetype=&__random__=<毫秒时间戳>`
- **响应要点**：`{total, datas[{id, showname, name, modename, dotype, lasttime}]}` → 表格
- **钻取**：无
- **备注**：仅只读查询配置列表（路径名虽含 `SaveOrUpdate`，但本应用只做 GET 查询，不发送任何配置修改请求）

#### 3.3.55 `cube.interface.configinfo` — 接口配置详情

- **方法与路由**：`GET /api/cube/interface/engine/getCubeInterfaceConfigInfo`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`id*`（接口配置 ID，可自接口配置列表钻取）
- **条件来源**：无
- **请求示例**：`GET /api/cube/interface/engine/getCubeInterfaceConfigInfo?id=<id>&__random__=<毫秒时间戳>`
- **响应要点**：`baseInfo, detailList, mainList` → 键值详情表（敏感键按 §1.7 掩码）
- **钻取**：无

#### 3.3.56 `cube.setting.fonts` — 服务器字体列表

- **方法与路由**：`GET /api/cube/setting/getServerFonts`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`GET /api/cube/setting/getServerFonts?__random__=<毫秒时间戳>`
- **响应要点**：`font` → 键值详情表
- **钻取**：无

#### 3.3.57 `cube.setting.secondpwd` — 二次密码列表

- **方法与路由**：`GET /api/cube/setting/getSecondPwdList`
- **管线**：`Rows("datas")`
- **固定参数**：无
- **可填参数**：`name=""`、`appname=""`
- **条件来源**：无
- **请求示例**：`GET /api/cube/setting/getSecondPwdList?name=&appname=&__random__=<毫秒时间戳>`
- **响应要点**：`datas` 二次密码配置行 → 表格；`*pwd` 结尾字段按 §1.7 掩码为 `******`（单元格与 raw 均掩码）
- **钻取**：无

#### 3.3.58 `cube.license` — 建模许可检查

- **方法与路由**：`GET /api/cube/lic/checkLic`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`GET /api/cube/lic/checkLic?__random__=<毫秒时间戳>`
- **响应要点**：`result{type, status}` → 键值详情表（只读状态检查）
- **钻取**：无

#### 3.3.59 `cube.right.check` — 建模权限检查

- **方法与路由**：`GET /api/cube/mode/getHasRight`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/getHasRight?__random__=<毫秒时间戳>`
- **响应要点**：`hasRight` → 键值详情表
- **钻取**：无

#### 3.3.60 `cube.mode.right.check` — 建模模块权限检查

- **方法与路由**：`GET /api/cube/mode/getHasModeRight`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`GET /api/cube/mode/getHasModeRight?__random__=<毫秒时间戳>`
- **响应要点**：`hasRight` → 键值详情表
- **钻取**：无

### 3.4 集成中心（31 条 —— `catalog_integration.rs`）

| # | ID | 名称 | 方法与路由 | 管线 |
|---|----|------|-----------|------|
| 1 | `int.home.apps` | 集成中心首页应用 | `GET /api/integration/homepage/getApps` | `Detail` |
| 2 | `int.datasource.list` | 数据源列表 | `POST /api/integration/datasource/getList` | `WeaTable(TypedDatasString)` |
| 3 | `int.datasource.cond` | 数据源查询条件 | `POST /api/integration/datasource/getListConditions` | `Conditions` |
| 4 | `int.datasource.form` | 数据源表单 | `POST /api/integration/datasource/getForm` | `Detail` |
| 5 | `int.ldap.list` | LDAP 列表 | `GET /api/integration/ldap/list/getDatas` | `WeaTable(NestedDataSessionkey)` |
| 6 | `int.ldap.cond` | LDAP 列表条件 | `GET /api/integration/ldap/list/getCondition` | `Conditions` |
| 7 | `int.ldap.custominterface.list` | LDAP 自定义接口列表 | `GET /api/integration/ldap/custominterface/getDatas` | `WeaTable(NestedDataSessionkey)` |
| 8 | `int.ldap.custominterface.cond` | LDAP 自定义接口条件 | `GET /api/integration/ldap/custominterface/getCondition` | `Conditions` |
| 9 | `int.ldap.custominterface.fields` | LDAP 自定义接口字段 | `GET /api/integration/ldap/custominterfacebase/getFields` | `Detail` |
| 10 | `int.ldap.useraccount.list` | LDAP 用户账号列表 | `GET /api/integration/ldap/useraccount/getDatas` | `WeaTable(NestedDataSessionkey)` |
| 11 | `int.ldap.useraccount.cond` | LDAP 用户账号条件 | `GET /api/integration/ldap/useraccount/getCondition` | `Conditions` |
| 12 | `int.schedule.list` | 调度任务列表 | `POST /api/integration/schedule/getList` | `WeaTable(TopDataKeyString)` |
| 13 | `int.schedule.cond` | 调度任务条件 | `POST /api/integration/schedule/getListConditions` | `Conditions` |
| 14 | `int.schedule.form` | 调度任务表单 | `POST /api/integration/schedule/getForm` | `Detail` |
| 15 | `int.workflowflow.list` | 流程接口注册列表 | `POST /api/integration/workflowflow/getInterfaceRegisterList` | `WeaTable(TopSessionkey)` |
| 16 | `int.workflowflow.cond` | 流程接口注册条件 | `POST /api/integration/workflowflow/getInterfaceRegisterCondition` | `Conditions` |
| 17 | `int.datashow.list` | 数据展示列表 | `POST /api/integration/datashow/getDataShowList` | `WeaTable(TopSessionkey)` |
| 18 | `int.datashow.cond` | 数据展示条件 | `POST /api/integration/datashow/getDataShowCondition` | `Conditions` |
| 19 | `int.datashow.form` | 数据展示表单 | `POST /api/integration/datashow/getDataShowEditForm` | `Detail` |
| 20 | `int.todocenter.list` | 待办中心系统列表 | `POST /api/integration/todocenter/getOfsInfoList` | `WeaTable(TopSessionkey)` |
| 21 | `int.todocenter.cond` | 待办中心系统条件 | `POST /api/integration/todocenter/getOfsInfoCondition` | `Conditions` |
| 22 | `int.todocenter.form` | 待办中心系统表单 | `POST /api/integration/todocenter/getOfsInfoAddForm` | `Detail` |
| 23 | `int.todocenter.wftype.list` | 待办中心流程类型列表 | `POST /api/integration/todocenter/getOfsInfoWorkflowTypeList` | `WeaTable(TopSessionkey)` |
| 24 | `int.todocenter.wftype.cond` | 待办中心流程类型条件 | `POST /api/integration/todocenter/getOfsInfoWorkflowTypeCondition` | `Conditions` |
| 25 | `int.todocenter.wf.list` | 待办中心流程列表 | `POST /api/integration/todocenter/getOfsInfoWorkflowList` | `WeaTable(TopSessionkey)` |
| 26 | `int.todocenter.wf.cond` | 待办中心流程条件 | `POST /api/integration/todocenter/getOfsInfoWorkflowCondition` | `Conditions` |
| 27 | `int.todoclient.send` | 待办推送发送列表 | `POST /api/integration/todoclient/getOfsSendList` | `WeaTable(TopSessionkey)` |
| 28 | `int.todoclient.send.cond` | 待办推送发送条件 | `POST /api/integration/todoclient/getOfsSendCondition` | `Conditions` |
| 29 | `int.todoclient.cmd` | 待办推送查询条件命令 | `POST /api/integration/todoclient/getOfsPushDataConditionCmd` | `Conditions` |
| 30 | `int.hrsync.settings` | HR 同步设置表单 | `POST /api/integration/hrsync/getHrSyncSettingsForm` | `Detail` |
| 31 | `int.hrsync.datasync` | HR 同步数据同步表单 | `POST /api/integration/hrsync/getHrSyncDataSyncForm` | `Detail` |

#### 3.4.1 `int.home.apps` — 集成中心首页应用

- **方法与路由**：`GET /api/integration/homepage/getApps`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`GET /api/integration/homepage/getApps?__random__=<毫秒时间戳>`
- **响应要点**：`data.functional[]` → 键值详情表
- **钻取**：无

#### 3.4.2 `int.datasource.list` — 数据源列表

- **方法与路由**：`POST /api/integration/datasource/getList`
- **管线**：`WeaTable(TypedDatasString)`
- **固定参数**：无
- **可填参数**：`pointid=""`（数据源点 ID）、`type=""`（类型）、`iscluster=""`、`usepool=""`、`subcompanyid=""`；筛选由条件来源 `int.datasource.cond` 提供
- **条件来源**：`int.datasource.cond`
- **请求示例**：`POST /api/integration/datasource/getList`，表单 `pointid=&type=&iscluster=&usepool=&subcompanyid=`
- **响应要点**：入口 `{type:1, datas:"<dataKey>"}` → WeaTable 数据源行（关键行键 `id`）；`table/counts` 总数
- **钻取**：数据源表单 → `int.datasource.form` [id=row:id]

#### 3.4.3 `int.datasource.cond` — 数据源查询条件

- **方法与路由**：`POST /api/integration/datasource/getListConditions`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`subcompanyid=""`
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/integration/datasource/getListConditions`，表单 `subcompanyid=`
- **响应要点**：`condition` 条件元数据 → 条件字段表
- **钻取**：无

#### 3.4.4 `int.datasource.form` — 数据源表单

- **方法与路由**：`POST /api/integration/datasource/getForm`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`id*`（数据源 ID，可自数据源列表钻取）
- **条件来源**：无
- **请求示例**：`POST /api/integration/datasource/getForm`，表单 `id=<id>`
- **响应要点**：`condition, rightMenus` → 键值详情表（敏感键按 §1.7 掩码）
- **钻取**：无

#### 3.4.5 `int.ldap.list` — LDAP 列表

- **方法与路由**：`GET /api/integration/ldap/list/getDatas`
- **管线**：`WeaTable(NestedDataSessionkey)`
- **固定参数**：无
- **可填参数**：无静态参数；筛选由条件来源 `int.ldap.cond` 提供
- **条件来源**：`int.ldap.cond`
- **请求示例**：`GET /api/integration/ldap/list/getDatas?__random__=<毫秒时间戳>`
- **响应要点**：入口 `data{sessionkey, condition, ...}`（嵌套 sessionkey）→ WeaTable LDAP 配置行；`table/counts` 总数
- **钻取**：无

#### 3.4.6 `int.ldap.cond` — LDAP 列表条件

- **方法与路由**：`GET /api/integration/ldap/list/getCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`GET /api/integration/ldap/list/getCondition?__random__=<毫秒时间戳>`
- **响应要点**：`data.condition`（嵌套在 `data` 下）条件元数据 → 条件字段表
- **钻取**：无

#### 3.4.7 `int.ldap.custominterface.list` — LDAP 自定义接口列表

- **方法与路由**：`GET /api/integration/ldap/custominterface/getDatas`
- **管线**：`WeaTable(NestedDataSessionkey)`
- **固定参数**：无
- **可填参数**：`ldapname=""`、`ldapid=""`、`ldaptype=""`；筛选由条件来源 `int.ldap.custominterface.cond` 提供
- **条件来源**：`int.ldap.custominterface.cond`
- **请求示例**：`GET /api/integration/ldap/custominterface/getDatas?ldapname=&ldapid=&ldaptype=&__random__=<毫秒时间戳>`
- **响应要点**：入口 `data{sessionkey, ...}` → WeaTable 自定义接口行；`table/counts` 总数
- **钻取**：无

#### 3.4.8 `int.ldap.custominterface.cond` — LDAP 自定义接口条件

- **方法与路由**：`GET /api/integration/ldap/custominterface/getCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`GET /api/integration/ldap/custominterface/getCondition?__random__=<毫秒时间戳>`
- **响应要点**：`data.condition` 条件元数据 → 条件字段表
- **钻取**：无

#### 3.4.9 `int.ldap.custominterface.fields` — LDAP 自定义接口字段

- **方法与路由**：`GET /api/integration/ldap/custominterfacebase/getFields`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`formartid*`（格式 ID）
- **条件来源**：无
- **请求示例**：`GET /api/integration/ldap/custominterfacebase/getFields?formartid=<formartid>&__random__=<毫秒时间戳>`
- **响应要点**：`data{description, ...}` → 键值详情表
- **钻取**：无

#### 3.4.10 `int.ldap.useraccount.list` — LDAP 用户账号列表

- **方法与路由**：`GET /api/integration/ldap/useraccount/getDatas`
- **管线**：`WeaTable(NestedDataSessionkey)`
- **固定参数**：无
- **可填参数**：`ldapname=""`、`ldapid=""`、`ldaptype=""`、`formartname=""`、`formartid=""`、`formarttype=""`、`formartlevel=""`；筛选由条件来源 `int.ldap.useraccount.cond` 提供
- **条件来源**：`int.ldap.useraccount.cond`
- **请求示例**：`GET /api/integration/ldap/useraccount/getDatas?ldapname=&ldapid=&ldaptype=&formartname=&formartid=&formarttype=&formartlevel=&__random__=<毫秒时间戳>`
- **响应要点**：入口 `data{sessionkey, ...}` → WeaTable 用户账号行；`table/counts` 总数
- **钻取**：无

#### 3.4.11 `int.ldap.useraccount.cond` — LDAP 用户账号条件

- **方法与路由**：`GET /api/integration/ldap/useraccount/getCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`GET /api/integration/ldap/useraccount/getCondition?__random__=<毫秒时间戳>`
- **响应要点**：`data.condition` 条件元数据 → 条件字段表
- **钻取**：无

#### 3.4.12 `int.schedule.list` — 调度任务列表

- **方法与路由**：`POST /api/integration/schedule/getList`
- **管线**：`WeaTable(TopDataKeyString)`
- **固定参数**：无
- **可填参数**：`pointid=""`、`subcompanyid=""`；筛选由条件来源 `int.schedule.cond` 提供
- **条件来源**：`int.schedule.cond`
- **请求示例**：`POST /api/integration/schedule/getList`，表单 `pointid=&subcompanyid=`
- **响应要点**：入口 `{datas:"<dataKey>"}`（顶层 `datas` 字符串）→ WeaTable 调度任务行（关键行键 `id`）；`table/counts` 总数
- **钻取**：调度任务表单 → `int.schedule.form` [id=row:id]

#### 3.4.13 `int.schedule.cond` — 调度任务条件

- **方法与路由**：`POST /api/integration/schedule/getListConditions`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`subcompanyid=""`
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/integration/schedule/getListConditions`，表单 `subcompanyid=`
- **响应要点**：`condition` 条件元数据 → 条件字段表
- **钻取**：无

#### 3.4.14 `int.schedule.form` — 调度任务表单

- **方法与路由**：`POST /api/integration/schedule/getForm`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`id*`（调度任务 ID，可自调度任务列表钻取）
- **条件来源**：无
- **请求示例**：`POST /api/integration/schedule/getForm`，表单 `id=<id>`
- **响应要点**：`condition` 等表单数据 → 键值详情表（只读表单）
- **钻取**：无

#### 3.4.15 `int.workflowflow.list` — 流程接口注册列表

- **方法与路由**：`POST /api/integration/workflowflow/getInterfaceRegisterList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：`actionname=""`、`formname=""`、`fromtype=""`、`subcompanyid=""`；筛选由条件来源 `int.workflowflow.cond` 提供
- **条件来源**：`int.workflowflow.cond`
- **请求示例**：`POST /api/integration/workflowflow/getInterfaceRegisterList`，表单 `actionname=&formname=&fromtype=&subcompanyid=`
- **响应要点**：入口 `{sessionkey}` → WeaTable 流程接口注册行；`table/counts` 总数
- **钻取**：无

#### 3.4.16 `int.workflowflow.cond` — 流程接口注册条件

- **方法与路由**：`POST /api/integration/workflowflow/getInterfaceRegisterCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`subcompanyid=""`
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/integration/workflowflow/getInterfaceRegisterCondition`，表单 `subcompanyid=`
- **响应要点**：`condition` 条件元数据 → 条件字段表
- **钻取**：无

#### 3.4.17 `int.datashow.list` — 数据展示列表

- **方法与路由**：`POST /api/integration/datashow/getDataShowList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：`showname=""`、`name=""`、`showclass=""`、`showtype=""`、`thisServiceId=""`、`datafrom=""`、`unconditionalQuery=""`、`isPhyPage=""`、`subcompanyid=""`；筛选由条件来源 `int.datashow.cond` 提供
- **条件来源**：`int.datashow.cond`
- **请求示例**：`POST /api/integration/datashow/getDataShowList`，表单 `showname=&name=&showclass=&showtype=&thisServiceId=&datafrom=&unconditionalQuery=&isPhyPage=&subcompanyid=`
- **响应要点**：入口 `{sessionkey}` → WeaTable 数据展示行（关键行键 `id`）；`table/counts` 总数
- **钻取**：数据展示表单 → `int.datashow.form` [id=row:id]

#### 3.4.18 `int.datashow.cond` — 数据展示条件

- **方法与路由**：`POST /api/integration/datashow/getDataShowCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`subcompanyid=""`
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/integration/datashow/getDataShowCondition`，表单 `subcompanyid=`
- **响应要点**：`condition` 条件元数据 → 条件字段表
- **钻取**：无

#### 3.4.19 `int.datashow.form` — 数据展示表单

- **方法与路由**：`POST /api/integration/datashow/getDataShowEditForm`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`id*`（数据展示 ID，可自数据展示列表钻取）
- **条件来源**：无
- **请求示例**：`POST /api/integration/datashow/getDataShowEditForm`，表单 `id=<id>`
- **响应要点**：数据展示编辑表单（大响应）→ 键值详情表；大响应在「原始 JSON」查看（截断显示）
- **钻取**：无
- **备注**：仅只读查看表单数据；数据展示的配置变更操作接口已按 §5.2 排除，不在目录中

#### 3.4.20 `int.todocenter.list` — 待办中心系统列表

- **方法与路由**：`POST /api/integration/todocenter/getOfsInfoList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：无静态参数；筛选由条件来源 `int.todocenter.cond` 提供
- **条件来源**：`int.todocenter.cond`
- **请求示例**：`POST /api/integration/todocenter/getOfsInfoList`，表单 ``
- **响应要点**：入口 `{sessionkey}` → WeaTable 待办中心系统行；`table/counts` 总数（HAR 样本可能为空）
- **钻取**（sysid=row:id\|randomFieldId\|sysid，依次取 `id`、`randomFieldId`、`sysid` 候选）：
  - 系统表单 → `int.todocenter.form` [sysid=row:id|randomFieldId|sysid]
  - 流程类型列表 → `int.todocenter.wftype.list` [sysid=row:id|randomFieldId|sysid]
  - 流程列表 → `int.todocenter.wf.list` [sysid=row:id|randomFieldId|sysid]

#### 3.4.21 `int.todocenter.cond` — 待办中心系统条件

- **方法与路由**：`POST /api/integration/todocenter/getOfsInfoCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/integration/todocenter/getOfsInfoCondition`，表单 ``
- **响应要点**：`condition` 条件元数据 → 条件字段表
- **钻取**：无

#### 3.4.22 `int.todocenter.form` — 待办中心系统表单

- **方法与路由**：`POST /api/integration/todocenter/getOfsInfoAddForm`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：`sysid*`（待办中心系统 ID，可自待办中心系统列表钻取）
- **条件来源**：无
- **请求示例**：`POST /api/integration/todocenter/getOfsInfoAddForm`，表单 `sysid=<sysid>`
- **响应要点**：系统表单数据 → 键值详情表（敏感键按 §1.7 掩码）
- **钻取**：无

#### 3.4.23 `int.todocenter.wftype.list` — 待办中心流程类型列表

- **方法与路由**：`POST /api/integration/todocenter/getOfsInfoWorkflowTypeList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：`sysid*`（待办中心系统 ID）；筛选由条件来源 `int.todocenter.wftype.cond` 提供
- **条件来源**：`int.todocenter.wftype.cond`
- **请求示例**：`POST /api/integration/todocenter/getOfsInfoWorkflowTypeList`，表单 `sysid=<sysid>`
- **响应要点**：入口 `{sessionkey}` → WeaTable 流程类型行；`table/counts` 总数
- **钻取**：无

#### 3.4.24 `int.todocenter.wftype.cond` — 待办中心流程类型条件

- **方法与路由**：`POST /api/integration/todocenter/getOfsInfoWorkflowTypeCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/integration/todocenter/getOfsInfoWorkflowTypeCondition`，表单 ``
- **响应要点**：`condition` 条件元数据 → 条件字段表
- **钻取**：无

#### 3.4.25 `int.todocenter.wf.list` — 待办中心流程列表

- **方法与路由**：`POST /api/integration/todocenter/getOfsInfoWorkflowList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：`sysid*`（待办中心系统 ID）；筛选由条件来源 `int.todocenter.wf.cond` 提供
- **条件来源**：`int.todocenter.wf.cond`
- **请求示例**：`POST /api/integration/todocenter/getOfsInfoWorkflowList`，表单 `sysid=<sysid>`
- **响应要点**：入口 `{sessionkey}` → WeaTable 流程行；`table/counts` 总数
- **钻取**：无

#### 3.4.26 `int.todocenter.wf.cond` — 待办中心流程条件

- **方法与路由**：`POST /api/integration/todocenter/getOfsInfoWorkflowCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：`sysid=""`
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/integration/todocenter/getOfsInfoWorkflowCondition`，表单 `sysid=`
- **响应要点**：`condition` 条件元数据 → 条件字段表
- **钻取**：无

#### 3.4.27 `int.todoclient.send` — 待办推送发送列表

- **方法与路由**：`POST /api/integration/todoclient/getOfsSendList`
- **管线**：`WeaTable(TopSessionkey)`
- **固定参数**：无
- **可填参数**：无静态参数；筛选由条件来源 `int.todoclient.send.cond` 提供
- **条件来源**：`int.todoclient.send.cond`
- **请求示例**：`POST /api/integration/todoclient/getOfsSendList`，表单 ``
- **响应要点**：入口 `{sessionkey}` → WeaTable 待办推送发送行；`table/counts` 总数
- **钻取**：无

#### 3.4.28 `int.todoclient.send.cond` — 待办推送发送条件

- **方法与路由**：`POST /api/integration/todoclient/getOfsSendCondition`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/integration/todoclient/getOfsSendCondition`，表单 ``
- **响应要点**：`condition` 条件元数据 → 条件字段表
- **钻取**：无

#### 3.4.29 `int.todoclient.cmd` — 待办推送查询条件命令

- **方法与路由**：`POST /api/integration/todoclient/getOfsPushDataConditionCmd`
- **管线**：`Conditions`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无（本条即条件元数据）
- **请求示例**：`POST /api/integration/todoclient/getOfsPushDataConditionCmd`，表单 ``
- **响应要点**：`condition` 条件元数据 → 条件字段表
- **钻取**：无

#### 3.4.30 `int.hrsync.settings` — HR 同步设置表单

- **方法与路由**：`POST /api/integration/hrsync/getHrSyncSettingsForm`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`POST /api/integration/hrsync/getHrSyncSettingsForm`，表单 ``
- **响应要点**：HR 同步设置表单数据 → 键值详情表（POST 仅因 E9 表单接口约定，无写语义；敏感键按 §1.7 掩码）
- **钻取**：无

#### 3.4.31 `int.hrsync.datasync` — HR 同步数据同步表单

- **方法与路由**：`POST /api/integration/hrsync/getHrSyncDataSyncForm`
- **管线**：`Detail`
- **固定参数**：无
- **可填参数**：无
- **条件来源**：无
- **请求示例**：`POST /api/integration/hrsync/getHrSyncDataSyncForm`，表单 ``
- **响应要点**：HR 同步数据同步表单数据 → 键值详情表（同上，只读表单；敏感键按 §1.7 掩码）
- **钻取**：无

---

## 4. 鉴权与权限

| 项 | 说明 |
|---|---|
| 鉴权方式 | 登录会话 Cookie（由 `OaClient` Cookie jar 自动携带）；查询工作台复用当前 `EnvSession.engine.client`，不新建会话、不切换账号、不持久化新凭证。 |
| 会话范围 | 每个环境（`env_id`）独立 Cookie jar；同一环境查询经 `run_env_core` 串行执行（`busy_envs`），不会跨环境混用 Cookie。 |
| 401（`SessionExpired`） | 服务器判定会话失效 → 执行器返回 `SessionExpired` → 工作台清除 loading、调用既有会话失效流程清会话（账号/内存 Cookie/钥匙串 Cookie 条目）并回到登录界面，同时 `query.reset_all()` 清空查询状态。 |
| 403（`NoPermission`） | 当前账号无权访问该接口 → 工作台显示「当前 OA 账号无权访问此接口。」，停留在当前条目，不影响会话；可切换其他条目或环境账号。 |
| 业务失败（`QueryFailed`） | 服务器以 `status` 失败 + `msg` 拒绝（如参数不合法/无数据权限）→ 展示服务器文案（截断 200 字符）。 |
| 权限数据 | 部分条目返回权限相关只读数据（如角色功能权限、机构权限、成员、查询列表权限、字段授权、二次密码列表）；二次密码等敏感键已掩码（§1.7）。 |
| 登录权限前提 | 真实环境 E2E 需要具备流程/建模后台查询权限的账号（建议管理员或配置了对应菜单权限的账号）；无权限时按 403/`QueryFailed` 提示处理。 |

---

## 5. 只读保证与排除清单

### 5.1 只读保证

1. **目录无写接口**：`catalog_system.rs` / `catalog_workflow.rs` / `catalog_cube.rs` / `catalog_integration.rs` 中 155 条路径均不含 `save` / `delete` / `insert` / `update` / `add` / `remove` / `enable` / `disable` 语义；TASK-04 以单测遍历 `all_items()` 断言路径/方法白名单。
2. **执行器只调用两个统一只读 POST**：`/api/ec/dev/table/datas`、`/api/ec/dev/table/counts`；不调用 `/api/ec/dev/table/pageSize`、`/api/ec/dev/table/checks`。
3. **POST 不等于写**：部分只读查询在 E9 中约定以 POST 表单传参（如条件、表单、列表入口 `getFieldList`、`getListConditions`、`getHrSyncSettingsForm` 等），语义均为查询/读取；执行器对查询类条目只做对应 GET/POST 读取，不附带任何变更参数。
4. **无敏感接口**：返回明文密码的接口引擎授权列表接口（§6.5 已排除）不在目录；二次密码列表经掩码。
5. **掩码在数据边界完成**：`raw`、`TableRow.raw`、单元格均经 `mask_value`/`mask_text`（§1.7）。
6. **日志无敏感数据**：查询仅记录 `tracing::debug!(item, page, 错误变体)`；不记录 body、表单值、query 参数值、Cookie。
7. **不渲染 HTML**：`*span` HTML 不直接渲染，仅 `strip_html` 后作为纯文本兜底。
8. **Referer 注入防护**：`normalize_referer` 仅接受 `/` 开头的同源相对路径，否则回退 `/wui/index.html`。
9. **凭证**：真实凭证仅运行时输入，不落盘、不进日志/测试/文档示例。

### 5.2 排除清单（§6.5 全量）

| 排除项 | 类型 | 排除原因 |
|---|---|---|
| `POST /api/cube/mode/mode/saveCondition` | 写接口 | 保存查询条件（会修改配置），禁止接入 |
| `POST /api/integration/datashow/getDataShowOperation` | 可改配置 | 携带 `operator=isOpenPyh` 等可修改配置的操作，非纯查询，禁止接入 |
| 接口引擎授权列表查询接口（返回 `password` / `systemid` 明文） | 敏感接口 | 响应含明文密码与系统标识，禁止接入（不在目录中，也不得调用） |
| `/api/ec/dev/table/datas` | 执行器内部协议 | WeaTable 第二段取数，由执行器统一调用，不作为目录条目 |
| `/api/ec/dev/table/counts` | 执行器内部协议 | WeaTable 第二段计数，由执行器统一调用，不作为目录条目 |
| `/api/ec/dev/table/pageSize` | 执行器内部协议 | 本应用通过 `datas` 的 `pageSize` 字段传分页大小，不调用该接口 |
| `/api/ec/dev/table/checks` | 执行器内部协议 | 勾选校验，查询场景不需要，**不调用** |
| `/workflow/workflowDesign/readOnly.html` | 静态页面 | 非 JSON 接口资源 |
| `resources/grapheditor.txt` | 静态资源 | 非 JSON 接口资源 |
| `styles/default.xml` | 静态资源 | 非 JSON 接口资源 |
| `*RightMenu` 系列：`getInterfaceRegisterRightMenu`、`getOfsInfoRightMenu`、`getWorkflowRightMenu`、`getOfsSendRightMenu`、`getDataShowRightMenu`、`getListRightMenus`、`getFormRightMenus`、`getHrSyncSettingsRightMenu`、`getHrSyncDataSyncRightMenu` | 前端菜单/按钮权限 | 纯前端菜单/按钮权限，非业务数据查询 |
| `getDetachableAll`、`getManageDetachEnable`、`doCheckUserRight`、`getwmsetting`、`getOSinfo`、`isEnableRandomCode`、`checkJoin`、`getTimeOutSwitch`、`checkNonstandardStatus`、`isAll`、`board/dashboard/info` | 客户端能力 / 界面配置 / 渲染数据 | 客户端能力探测、界面配置或看板渲染数据，无业务查询价值 |

> 说明：`getHrSyncSettingsForm` / `getHrSyncDataSyncForm` 为只读表单（POST 但无写语义），纳入集成中心；`role/getHasRight`、`systemrightgroup/getHasRight`、`cube/mode/getHasRight`、`getHasModeRight`、`lic/checkLic` 仅检查状态，只读，纳入。`cube.interface.configs` 路由名虽含 `SaveOrUpdate`，本应用仅以 GET 只读查询列表，不发送任何写入请求。

---

## 6. 与目录一致性

### 6.1 条目总数

| 分类 | Category | 目录文件 | 条目数 |
|---|---|---|---|
| 系统与角色 | `System` | `crates/e9-core/src/query/catalog_system.rs` | 20 |
| 流程管理 | `Workflow` | `crates/e9-core/src/query/catalog_workflow.rs` | 44 |
| 建模引擎 | `Cube` | `crates/e9-core/src/query/catalog_cube.rs` | 60 |
| 集成中心 | `Integration` | `crates/e9-core/src/query/catalog_integration.rs` | 31 |
| **合计** | — | `catalog.rs::all_items()` | **155** |

### 6.2 完整 id 清单（与 `catalog*.rs` 一一对应）

**系统与角色（20）**

```text
sys.role.list
sys.role.cond
sys.role.form
sys.role.tabs
sys.role.func.list
sys.role.func.cond
sys.role.func.form
sys.role.org.list
sys.role.org.cond
sys.role.org.form
sys.role.member.list
sys.role.member.cond
sys.role.member.form
sys.rightgroup.list
sys.rightgroup.cond
sys.rightgroup.tabs
sys.org.tree
sys.role.check
sys.rightgroup.check
sys.wf.index
```

**流程管理（44）**

```text
wf.wftype.cond
wf.wftype.list
wf.path.cond
wf.path.list
wf.path.tree
wf.path.tree.async
wf.path.tabs
wf.path.init
wf.path.baseinfo.cond
wf.path.layout
wf.path.xml
wf.path.checkout
wf.path.function
wf.path.codeset.cond
wf.path.codeset
wf.path.viewattr
wf.path.datainput
wf.path.fieldtrigger
wf.path.bdf.list
wf.path.bdf.config
wf.path.bdf.rangeconfig
wf.path.bdf.rangelist
wf.path.matrix
wf.path.remind
wf.path.funcset
wf.path.titlecus
wf.path.watermark
wf.path.annex
wf.path.reqlog
wf.path.custompage
wf.node.list
wf.node.edit.list
wf.node.addin.tabs
wf.node.pre.addin
wf.node.post.addin
wf.node.action.cond
wf.node.action.form
wf.form.select.list
wf.form.select.items
wf.form.tabs
wf.form.baseinfo.cond
wf.form.fields
wf.form.fields.cond
wf.form.field.detail
```

**建模引擎（60）**

```text
cube.app.list
cube.app.info
cube.setting.engine
cube.mode.list
cube.mode.info
cube.mode.rights
cube.mode.rightfield
cube.mode.defaultval
cube.mode.linkage
cube.mode.fieldtrigger
cube.mode.pageexpend
cube.mode.layout
cube.mode.fieldauth
cube.mode.triggerwf
cube.mode.wftomode
cube.mode.batchimport
cube.mode.condition
cube.form.apps
cube.form.list
cube.form.detailtables
cube.form.allfields
cube.form.fields.page
cube.form.indexes
cube.form.datasource
cube.list.apps
cube.list.list
cube.list.info
cube.list.tabsnum
cube.list.jscode
cube.list.quicksearch
cube.list.buttons
cube.list.fieldset.info
cube.list.fieldset.page
cube.list.countset
cube.list.rights
cube.list.batchset
cube.list.mergeline
cube.browser.list
cube.browser.info
cube.browser.items.page
cube.browser.fields.info
cube.browser.fields.page
cube.browser.buttoninfo
cube.modetree.list
cube.remind.list
cube.remind.timedtask
cube.remind.jobbase
cube.remind.rule
cube.resource.list
cube.board.list
cube.custompage.list
cube.custompage.info
cube.interface.list
cube.interface.configs
cube.interface.configinfo
cube.setting.fonts
cube.setting.secondpwd
cube.license
cube.right.check
cube.mode.right.check
```

**集成中心（31）**

```text
int.home.apps
int.datasource.list
int.datasource.cond
int.datasource.form
int.ldap.list
int.ldap.cond
int.ldap.custominterface.list
int.ldap.custominterface.cond
int.ldap.custominterface.fields
int.ldap.useraccount.list
int.ldap.useraccount.cond
int.schedule.list
int.schedule.cond
int.schedule.form
int.workflowflow.list
int.workflowflow.cond
int.datashow.list
int.datashow.cond
int.datashow.form
int.todocenter.list
int.todocenter.cond
int.todocenter.form
int.todocenter.wftype.list
int.todocenter.wftype.cond
int.todocenter.wf.list
int.todocenter.wf.cond
int.todoclient.send
int.todoclient.send.cond
int.todoclient.cmd
int.hrsync.settings
int.hrsync.datasync
```

### 6.3 一致性核对要点

- 条目 ID 全局唯一，格式 `"<域>.<对象>[.子项]"` 全小写点分；`category` 与所在分类文件一致。
- 所有 `drills[].target` 均存在于目录，且映射键与目标条目 `params` 键大小写一致（如 `workflowId` / `workflowid`、`customid` / `customId`、`formId` / `formid`）。
- 所有 `condition_item` 指向存在且管线为 `Conditions` 的条目；`wf.form.select.list` 条件内嵌于入口响应，无独立条件条目。
- `appidForAppname` 使用 `default_from = appid`，且 `appid` 在其之前。
- WeaTable 条目的 `EntryKey` 与本文章节标注一致：`TopSessionkey` / `TopDataKeyString` / `TypedDatasString` / `NestedDataSessionkey`。

