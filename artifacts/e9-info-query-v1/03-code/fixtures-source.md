---
task_id: e9-info-query-v1
stage: TASK-03
author: 开发工程师
date: 2026-12-25
run_mode: manual
---

# fixtures-source.md —— 脱敏 HAR 响应素材与预期解析结果（TASK-04 输入）

> 来源：`E:\Download\流程-建模.har`（泛微 E9，`https://oai.zmc.link`，2026-12-25 抓包）。
> 本文件由 TASK-03（PT-03）整理，供 TASK-04 编写 `crates/e9-core/tests/query_parse.rs` 与
> `crates/e9-core/tests/query_exec.rs` 使用。
>
> 约定与说明：
> - **条目编号** = HAR `log.entries` 的 0 起索引（与 `analysis/endpoints-compact.txt` 一致）。
> - 所有 JSON 均为**最小脱敏片段**：字段名与结构取自 HAR 原文（已核对），值一律替换为占位符
>   （`示例角色`、`DEMO-DATA-KEY-...`、`示例机构` 等）；**不含任何真实 Cookie / token / 密码 /
>   人员与单位信息**。
> - HAR 中未观测到的失败/边界形态标注「构造样本」。
> - 预期结果对应当前实现 `crates/e9-core/src/query/parse.rs` 与 `exec.rs`（tech-design §5.4 / §5.6）。
> - **顺序约定**：`serde_json::Map` 在 e9-core 独立构建（`cargo test -p e9-core`，未启用
>   `preserve_order`）下为 `BTreeMap`（**键字典序**）；全 workspace 同时构建 e9-app 时会统一启用
>   `preserve_order`（响应原序）。因此「推断列」「Detail 行」的顺序取决于 `Map` 迭代顺序：
>   本文档的预期一律按 **e9-core 独立构建的字典序**给出，并同时注明 `preserve_order` 下的原序；
>   建议测试对推断列使用键集合断言，或固定 `cargo test -p e9-core`。
>   显式给定顺序的（`columns[]`、`hint`、条件字段、`AppTree` 固定列、条件可选值）两种构建一致。
> - **掩码**（`mask.rs`）：键名小写后含 `password/passwd/secret/token/authorization/cookie/privatekey`
>   或以 `pwd` 结尾 → 值替换为 `******`；单元格按列键 `mask_text`，行/整包 `raw` 经 `mask_value`。
> - **单元格取值**：标量（字符串/数字/布尔）→ 字符串；字符串为空串/纯空白、键缺失、null → 回退
>   `<key>span` 去 HTML 标签；数组/对象 → 回退 `<key>span`，无则紧凑 JSON。
> - `hint` 列清单以目录（`catalog_*.rs`）的 `columns_hint` 为准，本文示例标题取自当前目录。

---

## 1. 条件元数据（`parse_conditions` / `conditions_to_table`）

覆盖 4 种载体：`formField`（角色）、`conditioninfo`（流程）、`condition`（集成）、
LDAP 的 `data.condition`；另附构造边界样本。

### 1.1 #16 `GET /api/hrm/role/getRoleSetCondition` —— `formField`

- **来源**：HAR #16（`sys.role.cond`）。HAR 原文 7143 字节，1 个分组、6 个字段。
- **用途**：角色列表（`sys.role.list`）筛选元数据；验证分组 `title`、`INPUT/SELECT/BROWSER` 映射、`options`。
- **最小脱敏 JSON**：

```json
{
  "formField": [
    {
      "title": "查询条件",
      "defaultshow": true,
      "items": [
        { "label": "角色名称", "domkey": ["roleName"], "conditionType": "INPUT", "hide": false, "belong": "PC" },
        { "label": "成员", "domkey": ["roleMember"], "conditionType": "BROWSER", "hide": false, "belong": "PC" },
        { "label": "权限名称", "domkey": ["rightId"], "conditionType": "BROWSER", "hide": false, "belong": "PC" },
        { "label": "说明", "domkey": ["roleMemo"], "conditionType": "INPUT", "hide": false, "belong": "PC" },
        {
          "label": "类型",
          "domkey": ["roleType"],
          "conditionType": "SELECT",
          "hide": false,
          "belong": "PC",
          "options": [
            { "key": "", "showname": "全部", "selected": false, "visible": true },
            { "key": "0", "showname": "赋权角色", "selected": false, "visible": true },
            { "key": "1", "showname": "分权角色", "selected": false, "visible": true }
          ]
        },
        { "label": "所属机构", "domkey": ["subCompanyId"], "conditionType": "BROWSER", "hide": false, "belong": "PC" }
      ]
    }
  ],
  "status": "1"
}
```

- **预期 `parse_conditions`**：`groups.len() == 1`，`title == Some("查询条件")`，字段 6 个（按 items 顺序）：

| # | label | key | kind | options |
|---|-------|-----|------|---------|
| 0 | 角色名称 | roleName | Input | — |
| 1 | 成员 | roleMember | Browser | — |
| 2 | 权限名称 | rightId | Browser | — |
| 3 | 说明 | roleMemo | Input | — |
| 4 | 类型 | roleType | Select | `("", "全部", false)`、`("0", "赋权角色", false)`、`("1", "分权角色", false)` |
| 5 | 所属机构 | subCompanyId | Browser | — |

- **预期 `conditions_to_table`**：列固定
  `[(group,"分组"),(label,"标签"),(key,"字段键"),(kind,"类型"),(options,"可选值")]`；6 行，例如：

```text
["查询条件", "角色名称", "roleName", "文本输入", ""]
["查询条件", "类型", "roleType", "下拉选择", "=全部; 0=赋权角色; 1=分权角色"]
["查询条件", "所属机构", "subCompanyId", "浏览按钮", ""]
```

  每行 `raw` 形如 `{"group":"查询条件","label":"类型","key":"roleType","kind":"下拉选择","options":[{"key":"","label":"全部","selected":false}, ...]}`（已掩码）。

### 1.2 #120 `GET /api/workflow/workflowPathSetting/list/getWfListConditionInfo` —— `conditioninfo`

- **来源**：HAR #120（`wf.path.cond`）。HAR 原文 4341 字节。
- **用途**：流程路径列表筛选元数据；验证**分组无 `title` → `title == None`** 与 `SELECT` 预设选中项。
- **最小脱敏 JSON**：

```json
{
  "conditioninfo": [
    {
      "defaultshow": true,
      "items": [
        { "label": "路径名称", "domkey": ["workflowName"], "conditionType": "INPUT", "hide": false, "belong": "PC" },
        { "label": "路径类型", "domkey": ["workflowType"], "conditionType": "BROWSER", "hide": false, "belong": "PC" },
        { "label": "对应表单", "domkey": ["workflowFormId"], "conditionType": "BROWSER", "hide": false, "belong": "PC" },
        {
          "label": "流程状态",
          "domkey": ["workflowStatus"],
          "conditionType": "SELECT",
          "hide": false,
          "belong": "PC",
          "options": [
            { "key": "0", "showname": "全部", "selected": true, "visible": true },
            { "key": "1", "showname": "有效/测试", "selected": false, "visible": true },
            { "key": "2", "showname": "有效", "selected": false, "visible": true },
            { "key": "3", "showname": "测试", "selected": false, "visible": true },
            { "key": "4", "showname": "无效", "selected": false, "visible": true }
          ]
        }
      ]
    }
  ],
  "detachable": true
}
```

- **预期**：`groups.len() == 1`，`title == None`；字段 4 个：`workflowName/Input`、`workflowType/Browser`、
  `workflowFormId/Browser`、`workflowStatus/Select`（5 个选项，`("0","全部",selected=true)`，其余 false）。
- **`conditions_to_table`**：分组列为 `""`；`workflowStatus` 行可选值文本：
  `"0=全部; 1=有效/测试; 2=有效; 3=测试; 4=无效"`。

### 1.3 #864 `POST /api/integration/datasource/getListConditions` —— `condition`

- **来源**：HAR #864（`int.datasource.cond`）。HAR 原文 4805 字节；`type` 字段原文 23 个选项，此处最小片段只保留前 3 个。
- **用途**：集成中心条件载体 `condition` 解析（顶层）。
- **最小脱敏 JSON**：

```json
{
  "condition": [
    {
      "title": "搜索条件",
      "defaultshow": true,
      "items": [
        { "label": "数据源名称", "domkey": ["pointid"], "conditionType": "INPUT", "hide": false, "belong": "PC" },
        {
          "label": "数据库类型",
          "domkey": ["type"],
          "conditionType": "SELECT",
          "hide": false,
          "belong": "PC",
          "options": [
            { "key": "sqlserver", "showname": "sqlserver", "selected": false, "visible": true },
            { "key": "sqlserver2005", "showname": "sqlserver2005", "selected": false, "visible": true },
            { "key": "sqlserver2008", "showname": "sqlserver2008", "selected": false, "visible": true }
          ]
        },
        {
          "label": "连接url",
          "domkey": ["iscluster"],
          "conditionType": "SELECT",
          "hide": false,
          "belong": "PC",
          "options": [
            { "key": "", "showname": "", "selected": false, "visible": true },
            { "key": "2", "showname": "是", "selected": false, "visible": true },
            { "key": "1", "showname": "否", "selected": false, "visible": true }
          ]
        },
        {
          "label": "连接池",
          "domkey": ["usepool"],
          "conditionType": "SELECT",
          "hide": false,
          "belong": "PC",
          "options": [
            { "key": "", "showname": "", "selected": false, "visible": true },
            { "key": "1", "showname": "是", "selected": false, "visible": true },
            { "key": "0", "showname": "否", "selected": false, "visible": true }
          ]
        }
      ]
    }
  ],
  "status": "1"
}
```

- **预期**：`groups.len() == 1`，`title == Some("搜索条件")`；字段 4 个：
  `pointid/Input`、`type/Select`（3 选项）、`iscluster/Select`（3 选项）、`usepool/Select`（3 选项）。
- **备注**：用 HAR 完整 23 项 `type` 选项时，`conditions_to_table` 的可选值文本按字符截断到 **120 字符**
  （`key=label; key=label; ...`）。

### 1.4 #878 `GET /api/integration/ldap/list/getCondition` —— `data.condition`

- **来源**：HAR #878（`int.ldap.cond`）。HAR 原文 727 字节。
- **用途**：验证 **`data` 下嵌套** 条件元数据（顶层无 `conditioninfo/formField/condition/conditions`）。
- **最小脱敏 JSON**：

```json
{
  "data": {
    "condition": [
      {
        "defaultshow": true,
        "items": [
          { "label": "名称", "domkey": ["ldapname"], "conditionType": "INPUT" },
          { "label": "标识", "domkey": ["ldapid"], "conditionType": "INPUT" },
          {
            "label": "类型",
            "domkey": ["ldaptype"],
            "conditionType": "SELECT",
            "options": [
              { "key": "", "showname": "全部" },
              { "key": "AD", "showname": "AD" },
              { "key": "OpenLDAP", "showname": "OpenLDAP" },
              { "key": "SunOne", "showname": "SunOne" }
            ]
          }
        ]
      }
    ]
  },
  "errorCode": 100,
  "showType": "none",
  "status": true
}
```

- **预期**：`groups.len() == 1`，`title == None`；字段 3 个：
  `名称/ldapname/Input`、`标识/ldapid/Input`、`类型/ldaptype/Select`。
- 注意：HAR 原文选项缺少 `visible` / `selected` 键 → 不跳过、`selected = false`；
  `label` 有值时不回退 `domkey[0]`。

### 1.5 构造样本（边界：hide / belong / label 回退 / SELECT_LINKAGE / 单字段元素）

- **来源**：构造样本（HAR 92 个条件元数据响应中无 `hide:true`、`belong:"MOBILE"`、`visible:false` 实例）。
- **用途**：验证过滤与回退规则。
- **JSON**：

```json
{
  "conditioninfo": [
    {
      "title": "构造样本",
      "items": [
        { "label": "隐藏字段", "domkey": ["hiddenField"], "conditionType": "INPUT", "hide": true },
        { "label": "移动字段", "domkey": ["mobileField"], "conditionType": "INPUT", "belong": "MOBILE" },
        { "label": "", "domkey": ["noLabel"], "conditionType": "INPUT" },
        { "label": "", "domkey": [], "conditionType": "INPUT" },
        {
          "label": "多键",
          "domkey": ["firstKey", "secondKey"],
          "conditionType": "SELECT_LINKAGE",
          "options": [
            { "key": "a", "showname": "甲", "selected": true, "visible": true },
            { "key": "b", "showname": "乙", "selected": false, "visible": false },
            { "key": "c", "showname": "", "selected": false, "visible": true }
          ]
        },
        { "label": "日期", "domkey": "dateType", "conditionType": "DATEPICKER" }
      ]
    },
    { "label": "单字段", "domkey": ["solo"], "conditionType": "BROWSER" },
    { "title": "无字段分组", "defaultshow": true }
  ]
}
```

- **预期**：`groups.len() == 2`。
  - group[0]：`title == Some("构造样本")`，字段 4 个：
    1. `label "noLabel", key "noLabel", kind Input`（label 为空回退 `domkey[0]`）
    2. `label "未命名", key "", kind Input`（label 与 domkey 均空 → `"未命名"`）
    3. `label "多键", key "firstKey", kind Select`（`SELECT_LINKAGE` 含 `SELECT`）；options 2 个：
       `("a","甲",true)`、`("c","c",false)`（`b` 因 `visible:false` 跳过；`c` 的 `showname` 空 → 回退 key）
    4. `label "日期", key "dateType", kind Other`（`DATEPICKER`）
  - group[1]：`title == None`，字段 1 个：`label "单字段", key "solo", kind Browser`（单字段元素）。
  - 第 3 个元素 `{title, defaultshow}` 既无 `items` 也无 `domkey` → 跳过。
  - `conditions_to_table`：共 5 行。

---

## 2. WeaTable `table/datas` 响应（`parse_table_data` / `parse_wea_table`）

HAR #22 / #125 / #528 均由 `POST /api/ec/dev/table/datas` 返回；请求表单为
`dataKey, current(1 起), sortParams=[] [, pageSize]`。

### 2.1 #22 `POST /api/ec/dev/table/datas`（角色列表，`dataKey` 来自 #17）

- **来源**：HAR #22（`sys.role.list` 第二段；与 counts #24 配对）。HAR 原文 74464 字节、100 行、17 列。
- **用途**：验证列过滤（`display=="false"`、`hide=="true"`、`randomField*`）、`*span` HTML 兜底剥离、
  纯值优先、`raw` 掩码、`pageSize` 字符串 → `u32`。
- **最小脱敏 JSON**：

```json
{
  "columns": [
    { "dataIndex": "id", "title": "ID", "display": "true" },
    { "dataIndex": "rolesmark", "title": "角色名称", "display": "true" },
    { "dataIndex": "type", "title": "类型", "display": "true" },
    { "dataIndex": "subcompanyid", "title": "所属机构", "display": "true" },
    { "dataIndex": "result", "title": "功能权限数量", "display": "true" },
    { "dataIndex": "result1", "title": "成员", "display": "true" },
    { "dataIndex": "cnt", "title": "", "display": "false", "hide": "true" },
    { "dataIndex": "cnt2", "title": "", "display": "false", "hide": "true" },
    { "dataIndex": "isdefault", "title": "", "display": "false", "hide": "true" },
    { "dataIndex": "randomField0", "title": "cnt" },
    { "dataIndex": "randomFieldId", "title": "randomFieldId" }
  ],
  "datas": [
    {
      "id": "1001",
      "idspan": "<a href='javascript:openDialog(1001);'>1001</a>",
      "rolesmark": "示例角色",
      "rolesmarkspan": "<a href='javascript:openDialog(1001);'>示例角色</a>",
      "type": "0",
      "typespan": "赋权角色",
      "subcompanyid": "10",
      "subcompanyidspan": "示例机构",
      "result": "0",
      "resultspan": "<a href='javascript:toAuthList(1001);'>0</a>",
      "result1": "",
      "result1span": "<a href='javascript:toAuthList(1001);'>3</a>",
      "cnt": "0",
      "cntspan": "0",
      "isdefault": "0",
      "randomField0": "0",
      "randomFieldId": "1001"
    }
  ],
  "pageSize": "100",
  "status": true
}
```

> 说明：`result1` 原文值为空串、`result1span` 原文为纯文本 `"0"`；此处把 span 改为带 `<a>` 的片段以演示
> 去标签与空串回退，其余结构/键名与 HAR 一致（`id`/`rolesmark`/`subcompanyid` 等值均为占位符）。

- **预期 `parse_table_data(v, &[])`**：
  - `columns`（6 个，按 `columns` 顺序）：
    `id/ID`、`rolesmark/角色名称`、`type/类型`、`subcompanyid/所属机构`、`result/功能权限数量`、`result1/成员`。
    被排除：`cnt`/`cnt2`/`isdefault`（`display=="false"` 且 `hide=="true"`）、`randomField0`/`randomFieldId`（`randomField` 前缀）。
  - `rows.len() == 1`，`cells == ["1001", "示例角色", "0", "10", "0", "3"]`：
    - `type` 取纯值 `"0"`（**不**取 `typespan` 的 `"赋权角色"`）；
    - `result1` 纯值为空串 → 回退 `result1span` 并剥离 `<a>` → `"3"`；
  - `raw == mask_value(datas[0])`（含 `idspan` 等 HTML 原文，无敏感键时与原 row 相同）。
  - `total == None`、`page_size == None`（`parse_table_data` 不解析分页；见 `parse_wea_table`）。
- **预期 `parse_wea_table(&datas, Some(&counts_24), &[])`**（`counts_24 = {"count":1463,"status":true}`）：
  - `total == Some(1463)`，`page_size == Some(100)`；列与行同上。

### 2.2 #125 `POST /api/ec/dev/table/datas`（流程路径列表，`dataKey` 来自 #124）

- **来源**：HAR #125（`wf.path.list` 第二段；与 counts #126 配对）。HAR 原文 37673 字节、50 行、10 列。
- **用途**：验证**部分列 `hide:"true"` + `display:"false"`**、`randomField0..2`/`randomFieldId` 辅助列排除、
  钻取所需 `randomFieldId` / `formId` 保留在 `raw`。
- **最小脱敏 JSON**：

```json
{
  "columns": [
    { "dataIndex": "workflowname", "title": "路径名称", "display": "true", "hide": "false" },
    { "dataIndex": "formId", "title": "对应表单", "display": "true", "hide": "false" },
    { "dataIndex": "workflowtype", "title": "路径类型", "display": "true", "hide": "false" },
    { "dataIndex": "dsporder", "title": "显示顺序", "display": "true", "hide": "false" },
    { "dataIndex": "workflowdesc", "title": "路径描述", "display": "false", "hide": "true" },
    { "dataIndex": "subcompanyid", "title": "所属机构", "display": "true", "hide": "false" },
    { "dataIndex": "randomField0", "title": "id" },
    { "dataIndex": "randomField1", "title": "subcompanyid" },
    { "dataIndex": "randomField2", "title": "workflowname" },
    { "dataIndex": "randomFieldId", "title": "randomFieldId" }
  ],
  "datas": [
    {
      "workflowname": "示例流程",
      "workflownamespan": "<a href=\"javascript:workflowPathImportUtils.onEdit(9001,'示例流程');\">示例流程</a>",
      "formId": "-1001",
      "formIdspan": "<a href='javascript:workflowPathImportUtils.openEditFormDialog(-1001, 1)'>示例表单</a>",
      "workflowtype": "152",
      "workflowtypespan": "示例流程类型",
      "dsporder": "-100",
      "dsporderspan": "-100",
      "subcompanyid": "6",
      "subcompanyidspan": "示例机构",
      "workflowdesc": "",
      "workflowdescspan": "",
      "randomField0": "9001",
      "randomField0span": "9001",
      "randomField1": "6",
      "randomField1span": "6",
      "randomField2": "示例流程",
      "randomField2span": "示例流程",
      "randomFieldId": "9001",
      "randomFieldIdspan": ""
    }
  ],
  "pageSize": "50",
  "status": true
}
```

- **预期 `parse_wea_table(&datas, Some(&{"count":1018,"status":true}), &[])`**：
  - `columns`（5 个）：`workflowname/路径名称`、`formId/对应表单`、`workflowtype/路径类型`、
    `dsporder/显示顺序`、`subcompanyid/所属机构`；
    排除 `workflowdesc`（display=false & hide=true）与 4 个 `randomField*`。
  - `rows[0].cells == ["示例流程", "-1001", "152", "-100", "6"]`。
  - `rows[0].raw`：原 row 的掩码结果，含 `randomField0 == "9001"`（= workflowId）、
    `randomFieldId == "9001"`、`formId == "-1001"`。
  - `total == Some(1018)`，`page_size == Some(50)`。
- **钻取示例**（`wf.path.list`）：
  `resolve_drill_params` 对 `workflowId=row:randomFieldId` → `("workflowId","9001")`；
  对 `formId=row:formId, workflowId=row:randomFieldId, isBill=const:1` →
  `[("formId","-1001"),("workflowId","9001"),("isBill","1")]`。

### 2.3 #528 `POST /api/ec/dev/table/datas`（建模表单字段分页，`dataKey` 来自 #527）

- **来源**：HAR #528（`cube.form.fields.page` 第二段）。HAR 原文 15821 字节、35 行；
  响应**仅 1 列** `[randomFieldId]`，自身带 `count: 35`（HAR 中无独立 counts 请求）。
- **用途**：验证「过滤后为空/仅辅助列 → `hint` 推断列 + 首行其余非辅助标量键」；
  `total` 从响应内 `count` 回退；`pageSize` 字符串。
- **最小脱敏 JSON**（键集合与 HAR 首行一致；`label` 原文 `"81287"` 为字段 label 标识）：

```json
{
  "columns": [
    { "dataIndex": "randomFieldId", "title": "randomFieldId" }
  ],
  "datas": [
    {
      "childfieldid": "",
      "fieldattr": "",
      "expendattr": "",
      "ismoney": "",
      "fieldtype": "",
      "htmltype": "",
      "only": "",
      "fieldcheck": "",
      "id": "",
      "pubchilchoiceid": "",
      "placeholder": "",
      "isencryption": "",
      "isselect": "",
      "ordernum": "",
      "selurl": "",
      "label": "81287",
      "needlog": "",
      "labelname": "",
      "isprompt": "",
      "fieldname": "id",
      "fieldtype1": "",
      "docdirurl": "",
      "pubchoiceid": "",
      "fieldlabelname": "编号",
      "docdir": "",
      "refurl": "",
      "needExcel": "0"
    }
  ],
  "count": 35,
  "pageSize": "50",
  "status": true
}
```

- **预期 `parse_wea_table(&datas, None, HINT)`**，其中 `HINT` 取目录 `cube.form.fields.page.columns_hint`：

```rust
&[
    ("fieldlabelname", "字段显示名"),
    ("fieldname", "字段名"),
    ("fieldtype", "字段类型"),
    ("htmltype", "页面类型"),
    ("ordernum", "排序号"),
    ("isselect", "是否选择"),
    ("isencryption", "是否加密"),
    ("needlog", "是否记录日志"),
]
```

  - 过滤后 `columns` 为空 → `infer_columns`。
  - `columns` 共 **27** 个：前 8 个为 `hint` 顺序（标题取 hint 中文，上列）；
    其后为「首行其余非辅助标量键」。**e9-core 独立构建（字典序）**：
    `childfieldid, docdir, docdirurl, expendattr, fieldattr, fieldcheck, fieldtype1, id, ismoney, isprompt, label, labelname, needExcel, only, placeholder, pubchilchoiceid, pubchoiceid, refurl, selurl`（19 个，标题 = 键名）。
    （`preserve_order` 构建下这 19 个按本 JSON/响应原序：`childfieldid, fieldattr, expendattr, ismoney, only, fieldcheck, id, pubchilchoiceid, placeholder, selurl, label, labelname, isprompt, fieldtype1, docdirurl, pubchoiceid, docdir, refurl, needExcel`。）
  - `rows.len() == 1`；前 8 个单元格为 `["编号", "id", "", "", "", "", "", ""]`；
    其余列取首行同键纯值（`label` 列 → `"81287"`，`needExcel` 列 → `"0"`，其余空串 → `""`）。
    `raw == mask_value(datas[0])`。
  - `total == Some(35)`（`counts == None` → 回退 `v["count"]`）；`page_size == Some(50)`。
- **预期 `parse_wea_table(&datas, Some(&{"count":35,"status":true}), HINT)`**：同上（`total == Some(35)`）。
- **备注**：若只关心 hint 列，断言 `columns[..8]` 即可。对应的 #594 / #639 可分别用于
  `cube.list.fieldset.page` / `cube.browser.fields.page` 的 hint（结构相同：`columns=[randomFieldId]` + 行内字段）。

---

## 3. WeaTable `table/counts` 响应（`parse_wea_table` 的 `total`）

| 来源 HAR | 最小脱敏 JSON | 配对 dataKey 生产者 | 预期 `total` |
|----------|---------------|--------------------|--------------|
| #24 | `{"count":1463,"status":true}` | #17 角色列表 | `Some(1463)` |
| #10 | `{"count":30,"status":true}` | #4 权限组列表 | `Some(30)` |
| #126 | `{"count":1018,"status":true}` | #124 流程路径列表 | `Some(1018)` |
| #881 | `{"count":0,"status":true}` | #877 LDAP 列表 | `Some(0)` |
| #914 | `{"count":82,"status":true}` | #910 调度任务列表 | `Some(82)` |
| 构造样本 | `{"count":"1463","status":true}` | — | `Some(1463)`（字符串形态） |
| 构造样本 | `{"status":true}`（无 `count`） | — | 回退 `datas["count"]` / `datas["total"]`，均无则 `None` |

- `counts` 为 `None`（请求失败降级）或 `null` 时的回退示例：
  - `datas` 为 §2.3 #528（内含 `"count":35`）且 `counts=None` → `total == Some(35)`；
  - `datas` 无 `count`/`total` 且 `counts=None` → `total == None`（随后由 `execute` 记 `Some(rows.len())` 仅限非 WeaTable）。
- `counts` 中 `status:false` 且无 `count`：不报错，按上一条回退。

---

## 4. WeaTable 入口 key 四形态（`parse_entry_key`）

| 形态 | 来源 HAR | 最小脱敏 JSON | 预期 |
|------|----------|---------------|------|
| `TopSessionkey` | #17 `POST /api/hrm/role/getRoleSetList` | `{"sessionkey":"DEMO-SESSION-KEY-0001","status":"1"}` | `Ok("DEMO-SESSION-KEY-0001")` |
| `TypedDatasString` | #527 `GET /api/cube/form/getFormFieldsByPage` | `{"type":1,"datas":"DEMO-DATA-KEY-0527","status":"1"}` | `Ok("DEMO-DATA-KEY-0527")` |
| `TopDataKeyString` | #910 `POST /api/integration/schedule/getList` | `{"datas":"DEMO-DATA-KEY-0910","status":"1"}` | `Ok("DEMO-DATA-KEY-0910")` |
| `NestedDataSessionkey` | #877 `GET /api/integration/ldap/list/getDatas` | `{"data":{"logType":15,"logSmallType":1,"sessionkey":"DEMO-DATA-KEY-0877"},"errorCode":100,"showType":"none","status":true}` | `Ok("DEMO-DATA-KEY-0877")` |

说明（实现细节，测试可按此断言）：
- `TypedDatasString` 与 `TopDataKeyString` 都取顶层 `datas` 字符串（不校验 `type` 值）；
  #527 的 JSON 用 `TopDataKeyString` 同样返回 `Ok(...)`，#910 的 JSON 用 `TypedDatasString` 同样 `Ok(...)`。
- 取到的值非字符串 / 空串 / 纯空白 → 视为缺失。

**缺失与失败（构造样本；HAR 中无失败响应）**：

| 输入 JSON | 调用 | 预期 |
|-----------|------|------|
| `{"status":"1","type":1,"datas":123}` | `TypedDatasString` | `Err(UnexpectedResponse)`（`datas` 非字符串，且无失败 msg） |
| `{}` | `TopSessionkey` | `Err(UnexpectedResponse)` |
| `{"data":{}}` | `NestedDataSessionkey` | `Err(UnexpectedResponse)` |
| `{"sessionkey":"","status":"1"}` | `TopSessionkey` | `Err(UnexpectedResponse)` |
| `{"status":"0","msg":"查询条件有误"}` | `TopSessionkey` | `Err(QueryFailed{msg:"查询条件有误"})`，Display 为 `"查询失败：查询条件有误"` |
| `{"status":false,"message":"会话已失效"}` | `TopDataKeyString` | `Err(QueryFailed{msg:"会话已失效"})` |
| `{"status":"1","sessionkey":"DEMO-SESSION-KEY-0001"}` | `TopSessionkey` | `Ok("DEMO-SESSION-KEY-0001")` |

---

## 5. InlineTable（`parse_table_data` 直接用于 `columns+datas` 响应）

### 5.1 #285 `POST /api/workflow/pathSet/codeSet/getCodeRegulateInfo`（`wf.path.codeset`）

- **来源**：HAR #285。HAR 原文 7542 字节、5 行、3 列；列 `title` 均为空串。
- **用途**：验证 `title` 空回退 `dataIndex`；行内嵌套对象（`com`）不影响按列取值；缺键 → `""`。
- **最小脱敏 JSON**：

```json
{
  "columns": [
    { "dataIndex": "fieldType", "title": "" },
    { "dataIndex": "fieldInfo", "title": "" },
    { "dataIndex": "showInfo", "title": "" }
  ],
  "datas": [
    {
      "com": {
        "fieldInfo": [{ "type": "INPUT", "key": "fieldInfo" }],
        "fieldType": [{ "belong": "PC" }]
      },
      "concreteField": "7",
      "codeMemberType": "2",
      "fieldInfo": "CH_EXAMPLE_",
      "fieldType": "字符串1"
    }
  ]
}
```

- **预期**：`columns` 3 个：`fieldType/fieldType`、`fieldInfo/fieldInfo`、`showInfo/showInfo`（title 空 → 回退 `dataIndex`）。
  `rows.len() == 1`，`cells == ["字符串1", "CH_EXAMPLE_", ""]`（`showInfo` 缺键且无 `showInfospan` → `""`）。
  `raw == mask_value(datas[0])`（保留 `com` 对象）；`total == None`，`page_size == None`。
- **经 `execute`（InlineTable）**：`page == 1`、`page_size == 1`（`rows.len().max(1)`）、
  `total == Some(1)`、`data_key == None`、`conditions == []`、`raw == mask_value(整个响应)`。

### 5.2 #109 `GET /api/workflow/formManage/publicselect/editselectItem`（`wf.form.select.items`）

- **来源**：HAR #109。HAR 原文 4688 字节、3 行、7 列；`columns` 存在**重复 `dataIndex: "id"`**（第 1 列 ID、第 6 列子字段选项），
  且 `isAccordToSubCom` 的 `title` 为空串。
- **用途**：验证空 title 回退、重复列键原样保留（不去重）、数字标量转字符串、InlineTable 响应同时携带条件元数据。
- **最小脱敏 JSON**：

```json
{
  "conditioninfo": [
    {
      "title": "基本信息",
      "items": [
        { "label": "名称", "domkey": ["name"], "conditionType": "INPUT" },
        { "label": "描述", "domkey": ["desc"], "conditionType": "TEXTAREA" }
      ]
    }
  ],
  "columns": [
    { "dataIndex": "id", "title": "ID" },
    { "dataIndex": "optiontext", "title": "可选项文字" },
    { "dataIndex": "defaultvalue", "title": "默认" },
    { "dataIndex": "maincategory", "title": "关联文档目录" },
    { "dataIndex": "isAccordToSubCom", "title": "" },
    { "dataIndex": "id", "title": "子字段选项" },
    { "dataIndex": "canel", "title": "封存" }
  ],
  "datas": [
    {
      "id": "104",
      "optiontext": "示例选项",
      "defaultvalue": "",
      "maincategory": "-1",
      "isAccordToSubCom": 0,
      "canel": "0",
      "maincategoryspan": "",
      "jump": 0,
      "subcount": 0
    }
  ]
}
```

- **预期 `parse_table_data(&v, &[])`**：
  - `columns` 7 个（不去重）：`id/ID`、`optiontext/可选项文字`、`defaultvalue/默认`、`maincategory/关联文档目录`、
    `isAccordToSubCom/isAccordToSubCom`、`id/子字段选项`、`canel/封存`。
  - `rows[0].cells == ["104", "示例选项", "", "-1", "0", "104", "0"]`（数字 `0` → `"0"`；重复 `id` 列重复取值）。
- **经 `execute`（InlineTable）**：`conditions` 取响应内嵌 `conditioninfo`：
  1 组 `title == Some("基本信息")`，字段 `名称/name/Input`、`描述/desc/Other`（`TEXTAREA` 不含 INPUT/SELECT/BROWSER）。

---

## 6. Rows（`parse_rows`）

### 6.1 #374 `GET /api/cube/mode/mode/getModeList`（`cube.mode.list`，`Rows("modeList")`）

- **来源**：HAR #374。HAR 原文 813 字节、`modeList` 5 条。
- **用途**：验证 `Rows(key)` 取对象数组、无 `hint` 时按首行非辅助标量键建列、数字/字符串标量转文本。
- **最小脱敏 JSON**：

```json
{
  "appName": "示例应用",
  "appid": "48",
  "status": "1",
  "modeList": [
    { "vformtype": "", "isvirtualform": "0", "subname": "uf_demo_a", "domid": "105", "name": "示例模块A", "virtualformtype": "", "key": "105" },
    { "vformtype": "", "isvirtualform": "0", "subname": "uf_demo_b", "domid": "106", "name": "示例模块B", "virtualformtype": "", "key": "106" }
  ]
}
```

- **预期 `parse_rows(&v, "modeList", &[])`**：
  - `columns`（7 个，e9-core 字典序；`preserve_order` 下顺序为 `vformtype, isvirtualform, subname, domid, name, virtualformtype, key`）：
    `domid, isvirtualform, key, name, subname, vformtype, virtualformtype`（标题 = 键名）。
  - `rows.len() == 2`：
    - row0 `cells == ["105", "0", "105", "示例模块A", "uf_demo_a", "", ""]`
    - row1 `cells == ["106", "0", "106", "示例模块B", "uf_demo_b", "", ""]`
  - 每行 `raw == mask_value(row)`。
- **经 `execute`（Rows）**：`total == Some(2)`、`page == 1`、`page_size == 2`、`data_key == None`、`page_size` 取 `rows.len().max(1)`。
- **备注**：`Rows("")` 时取 `v["datas"]`（构造样本 `{"datas":[{"a":"1"}]}` → 1 列 `a`、1 行 `["1"]`）。

### 6.2 #524 `GET /api/cube/form/getFormList`（`cube.form.list`，`Rows("formList")`）

- **来源**：HAR #524。HAR 原文 6609 字节、`formList` 43 条。
- **用途**：同 6.1；建模表单列表字段集。
- **最小脱敏 JSON**：

```json
{
  "appName": "基础数据",
  "status": "1",
  "formList": [
    {
      "detailtablecount": "1",
      "isvirtualform": "0",
      "indexid": "-95194",
      "id": "-924",
      "tablename": "uf_demo_form",
      "labelname": "示例表单",
      "dsporder": "0.0"
    }
  ]
}
```

- **预期**：`columns`（7 个，字典序）：`detailtablecount, dsporder, id, indexid, isvirtualform, labelname, tablename`；
  row0 `cells == ["1", "0.0", "-924", "-95194", "0", "示例表单", "uf_demo_form"]`；
  经 `execute`：`total == Some(1)`、`page_size == 1`。
- **回退**：`formList` 不是数组（如 `{"formList":{}}` 或缺失）→ `parse_rows` 直接回退 `parse_detail(v)`（列 `field/value`）。

---

## 7. AppTree（`parse_app_tree`，#329）

- **来源**：HAR #329 `GET /api/cube/mode/app/getAppList`（`cube.app.list`）。HAR 原文 4138 字节：
  `appList` 1 个根应用（`id "1"`，`childs` 37 个；child 键为 `haschild/name/domid/id/key/showorder`，**无 `subname`**）。
- **用途**：验证 `appList[].childs[]` 展平、`raw` 合并 `appid`、无 childs 自身一行。
- **最小脱敏 JSON**（child B/C 与独立应用为构造边界）：

```json
{
  "appList": [
    {
      "haschild": true,
      "name": "示例根应用",
      "domid": "1",
      "id": "1",
      "key": "1",
      "showorder": "0",
      "childs": [
        { "haschild": false, "name": "示例子应用A", "domid": "2", "id": "2", "key": "2", "showorder": "0.00" },
        { "haschild": false, "name": "示例子应用B", "domid": "9", "key": "9", "showorder": "0.00" },
        { "haschild": false, "name": "示例子应用C", "domid": "10", "showorder": "0.00" }
      ]
    },
    { "haschild": false, "name": "示例独立应用", "domid": "7", "id": "7" }
  ],
  "detach": 0,
  "status": "1"
}
```

- **预期 `parse_app_tree(&v)`**：
  - `columns` 固定 5 个：`appid/应用ID`、`appname/应用名称`、`childid/子项ID`、`childname/子项名称`、`subname/表名`。
  - `rows.len() == 4`（3 个 child + 1 个无 childs 的自身行）：
    1. `["1", "示例根应用", "2", "示例子应用A", ""]`；`raw` = childA + `"appid":"2"`（child.id）
    2. `["1", "示例根应用", "9", "示例子应用B", ""]`；`raw` = childB + `"appid":"9"`（无 id → child.key）
    3. `["1", "示例根应用", "10", "示例子应用C", ""]`；`raw` = childC + `"appid":"1"`（无 id/key → 父 appid；子项ID 回退 domid）
    4. `["7", "示例独立应用", "", "", ""]`；`raw` = 应用对象 + `"appid":"7"` + `"key":"7"`（原无 key 时补 id）
  - 真实 HAR 的 child 均带 `id`/`key` 且无 `subname` → 表名列恒为 `""`，`raw["appid"] == child.id`。
  - `parse_app_tree` 返回 `total == None`、`page_size == None`；经 `execute`：`total == Some(rows.len())`、`page_size == rows.len().max(1)`。
  - 无 `appList` 数组 → 空 `TableData`（`execute` 再回退 `parse_detail`）。
  - 钻取：`cube.app.list` 的 `appid=row:appid|key|id` 取 `raw["appid"]` 命中（如 `"2"`）。

---

## 8. Tabs（`parse_tabs`）

### 8.1 #121 `POST /api/workflow/formSetting/list/getEditTabInfo`（`wf.form.tabs`，Tabs 管线）

- **来源**：HAR #121。HAR 原文 500 字节、`datas` 5 条。
- **最小脱敏 JSON**：

```json
{
  "userRight": true,
  "datas": [
    { "color": "#000000", "groupid": "baseInfo", "showcount": true, "title": "基本信息", "viewcondition": 0 },
    { "color": "#000000", "groupid": "eidtField", "showcount": true, "title": "编辑字段", "viewcondition": 1 }
  ],
  "formName": ""
}
```

- **预期 `parse_tabs`**：
  - 命中 `datas` 数组；`columns`（5 个，e9-core 字典序）：
    `title/名称`、`color/color`、`groupid/groupid`、`showcount/showcount`、`viewcondition/viewcondition`。
  - `rows`：
    - `["基本信息", "#000000", "baseInfo", "true", "0"]`
    - `["编辑字段", "#000000", "eidtField", "true", "1"]`
  - `raw == mask_value(元素)`。
- 经 `execute`（Tabs）：`total == Some(2)`、`page_size == 2`。

### 8.2 #258 `POST /api/workflow/nodeSetting/addInOperate/getTabInfo`（`wf.node.addin.tabs`，Tabs 管线）

- **来源**：HAR #258。HAR 原文 218 字节、`datas` 2 条。
- **最小脱敏 JSON**：

```json
{
  "datas": [
    { "color": "#000000", "groupid": "fieldSet", "showcount": true, "title": "字段赋值", "viewcondition": 0 },
    { "color": "#000000", "groupid": "actionSet", "showcount": true, "title": "外部接口", "viewcondition": 1 }
  ],
  "hasEditUserRight": true
}
```

- **预期**：`columns` 同 8.1（5 个）；`rows`：
  `["字段赋值", "#000000", "fieldSet", "true", "0"]`、
  `["外部接口", "#000000", "actionSet", "true", "1"]`；经 `execute`：`total == Some(2)`、`page_size == 2`。

### 8.3 #130 `GET /api/workflow/workflowPathSetting/list/getWfTabName`（`wf.path.tabs`）

- **来源**：HAR #130。HAR 原文 2530 字节、`tabs` 4 个（每个含 `subTabs` 数组）。
- **用途**：验证 `tabs` 数组优先、数组/对象键（`subTabs`）被跳过、只取一层。
- **最小脱敏 JSON**：

```json
{
  "formId": -1189,
  "isBill": "1",
  "isXmlExport": false,
  "isFree": "0",
  "detachable": true,
  "canEdit": true,
  "tabs": [
    {
      "groupid": "baseSet",
      "title": "基础设置",
      "viewcondition": 1,
      "subTabs": [{ "groupid": "baseInfo", "title": "基本信息", "viewcondition": 0 }]
    },
    { "groupid": "formManage", "title": "表单管理", "viewcondition": 2, "subTabs": [] }
  ],
  "workflowName": "示例流程",
  "version": "V1"
}
```

- **预期 `parse_tabs`**：命中 `tabs` 数组；`columns` 3 个：`title/名称`、`groupid`、`viewcondition`
  （`subTabs` 为数组 → 跳过，不生成列）；`rows`：
  `["基础设置", "baseSet", "1"]`、`["表单管理", "formManage", "2"]`；`raw == mask_value(元素)`（含 `subTabs`）。
- **重要备注**：目录条目 `wf.path.tabs` 当前按 tech-design §6.2 声明为 `Pipeline::Detail`，因此
  **经 `execute` 实际走 `parse_detail`**（列 `field/value`），不是 `parse_tabs`。`parse_tabs` 对 #130 的预期
  仅用于函数级单测；Tabs 管线的端到端样本请用 #121（`wf.form.tabs`）与 #258（`wf.node.addin.tabs`）。
  - `to_table(&v130, &item_wf_path_tabs, None)` → `parse_detail` 行（e9-core 字典序）：
    `canEdit "true"`、`detachable "true"`、`formId "-1189"`、`isBill "1"`、`isFree "0"`、`isXmlExport "false"`、
    `tabs "<紧凑 JSON，截断 200 字符>"`、`version "V1"`、`workflowName "示例流程"`。
- **`mainListTabNames`**：#124 响应中 `mainListTabNames` 为对象数组（`{showcount,color,groupid,title,viewcondition}`），
  结构同 8.1；`parse_tabs` 在无 `tabs`/`datas` 时命中它。元素为字符串的构造样本
  `{"mainListTabNames":["页签A","页签B"]}` → 列 `[title/名称]`，行 `["页签A"]`、`["页签B"]`。
- **无数组回退**：`{"formName":"x"}` 走 `to_table`（Tabs）→ `parse_detail`。

---

## 9. Detail（`parse_detail`）#172 路径流程图 XML

- **来源**：HAR #172 `POST /api/workflow/layout/getXml`（`wf.path.xml`）。HAR 原文 9729 字节，
  顶层键 `userRight`(bool)、`xml`(string, 9082 字符)、`isE9Save`(bool)。
- **用途**：验证对象键值视图、标量 bool→`"true"`、长字符串单元格**截断 200 字符**而 `raw` 保留完整。
- **最小脱敏 JSON**：

```json
{
  "userRight": true,
  "xml": "<?xml version=\"1.0\" encoding=\"UTF-8\"?><mxGraphModel grid=\"1\"><root><mxCell id=\"0\" vertex=\"1\"/></root></mxGraphModel>",
  "isE9Save": true
}
```

  （真实 `xml` 为约 9 KB 的 mxGraphModel 字符串；测试可用 ≥ 201 字符构造串验证截断。）

- **预期 `parse_detail(&v)`**：
  - `columns`：`field/字段`、`value/值`。
  - `rows.len() == 3`（e9-core 字典序键顺序 `isE9Save, userRight, xml`；`preserve_order` 下为 `userRight, xml, isE9Save`）：
    - `["isE9Save", "true"]`，`raw == {"isE9Save": true}`
    - `["userRight", "true"]`，`raw == {"userRight": true}`
    - `["xml", xml 的前 200 个字符]`，`raw == {"xml": 完整 xml 字符串}`（未截断）
  - `total == None`、`page_size == None`。
- **经 `execute`（Detail）**：`outcome.raw == mask_value(&v)`（完整响应，`xml` 未截断）；
  `total == Some(3)`、`page_size == 3`、`page == 1`、`data_key == None`。
- **对象展开 / 数组 / 敏感键（构造样本）**：

```json
{
  "baseInfo": { "name": "示例名称", "password": "DEMO-PLAINTEXT", "nested": { "k": "v" } },
  "tags": ["a", "b"],
  "empty": {}
}
```

  - `baseInfo.name` → `["baseInfo.name", "示例名称"]`；`raw == {"baseInfo":{"name":"示例名称"}}`；
  - `baseInfo.password` → `["baseInfo.password", "******"]`；`raw == {"baseInfo":{"password":"******"}}`；
  - `baseInfo.nested` → `["baseInfo.nested", "{\"k\":\"v\"}"]`（紧凑 JSON）；
  - `tags` → `[ "tags", "[\"a\",\"b\"]" ]`（数组单行紧凑 JSON）；
  - `empty` → `["empty", "{}"]`；
  - 经 `execute` 时 `outcome.raw["baseInfo"]["password"] == "******"`（`mask_value` 递归掩码）。

---

## 10. 失败 `status` 构造样本（`failure_message` / `QueryFailed`）

HAR 981 条请求响应均为 HTTP 200 且 `status` 为 `"1"` 或 `true`（无失败样本），以下均为**构造样本**。

| 输入 JSON | `failure_message` 预期 |
|-----------|------------------------|
| `{"status":"0","msg":"查询条件有误"}` | `Some("查询条件有误")` |
| `{"status":0,"msg":"参数错误"}` | `Some("参数错误")` |
| `{"status":false,"message":"会话已失效"}` | `Some("会话已失效")` |
| `{"status":"false","errorMsg":"接口异常"}` | `Some("接口异常")` |
| `{"status":false,"data":{"msg":"嵌套文案"}}` | `Some("嵌套文案")`（顶层无文案时兼容 `data`） |
| `{"status":"1","msg":""}` | `None`（**成功响应的空 msg 不算失败**） |
| `{"status":"1","msg":"成功"}` | `None` |
| `{"status":true,"message":"ok"}` | `None` |
| `{"status":"1"}` | `None` |
| `{"msg":"无 status"}` | `None` |
| `{"status":false,"msg":"   "}` | `None`（纯空白文案不算） |
| `{"status":false,"msg":"<201 个字符>"}` | `Some(前 200 个字符)`（按字符截断） |

- **枚举失败**：`execute` 在入口响应 / `table/datas` 响应 / 非 WeaTable 单请求响应上检测到
  `failure_message` → `Err(E9Error::QueryFailed { msg })`，`Display` 为 `"查询失败：{msg}"`。
- **未知 key**：`parse_entry_key` 取不到 key 且无失败文案 → `Err(UnexpectedResponse)`。
- **HTTP 层错误**（非 `status` 字段，来自 `OaClient`）：401 → `SessionExpired`、403 → `NoPermission`、
  非 2xx → `HttpStatus(code)`、非 JSON → `InvalidJson`、连接失败 → `Network`、超时 → `Timeout`，
  均原样透传（`execute` 不吞异常）。

---

## 11. 执行器素材（`build_filters` / `query_path_with_random` / `resolve_drill_params` / `execute` 顺序）

> 以下均为构造样本（参数取自目录条目定义与 HAR 请求形态）。

### 11.1 `build_filters`

- 条目 `cube.mode.list`（`params`: `appid` 必填、`appidForAppname` `default_from: Some("appid")`、`aLLorCurrentKey` 非必填无默认）：
  - `filters = [("appid","48"), ("appidForAppname",""), ("aLLorCurrentKey",""), ("extraKey","x"), ("emptyKey","   ")]`
  - 预期：`[("appid","48"), ("appidForAppname","48"), ("extraKey","x")]`
    - `appidForAppname` 用户值空 → `default_from` 取父参数 `appid="48"`；
    - `aLLorCurrentKey` 非必填且最终为空 → **不输出**；
    - `extraKey` 额外筛选非空 → 透传；`emptyKey` 纯空白 → 跳过。
  - 用户值 `("appid","  48  ")` → 已 trim → `("appid","48")`。
- 必填缺失：`cube.mode.list` 且 `filters = []` → `Err(MissingParam("应用 ID"))`（label）。
- `fixed` 不可覆盖：`wf.path.list` 的 `fixed = [("menuIds","10001,10023,120"), ("menuPathIds","10001,10023,120")]`，
  用户 `filters = [("menuIds","999"), ("workflowStatus","2")]` →
  输出首两项为 fixed 原值（`menuIds` / `menuPathIds`），`menuIds` 不被覆盖、不重复；`workflowStatus` 用户值 `"2"` 覆盖默认 `"0"`。
- 默认值：`wf.path.list` 且 `filters = []`（无必填）→ `[("menuIds","10001,10023,120"),("menuPathIds","10001,10023,120"),("workflowStatus","0")]`。
- 保持插入顺序；重复用户筛选键以首个为准。

### 11.2 `query_path_with_random`

| `path` | `method` | `millis` | 预期返回 |
|--------|----------|----------|----------|
| `/api/cube/mode/app/getAppList` | `Get` | `1700000000000` | `/api/cube/mode/app/getAppList?__random__=1700000000000` |
| `/api/cube/mode/mode/getModeList?appid=48&appidForAppname=48&aLLorCurrentKey=` | `Get` | `1700000000000` | `…&__random__=1700000000000`（追加在 `&` 之后） |
| `/api/workflow/layout/getXml` | `Post` | `1700000000000` | `/api/workflow/layout/getXml`（原样） |

- **GET 参数编码**（`request_json` 内部，经 mock server 断言请求行）：`cube.mode.list`（`filters=[("appid","48")]`
  → `build_filters` 产出 `[("appid","48"),("appidForAppname","48")]`，非必填空参数被省略）→
  `GET /api/cube/mode/mode/getModeList?appid=48&appidForAppname=48&__random__=<毫秒>`；
  若参数含空值（如某条目声明的空串参数）则编码为 `key=`；含空格/中文的参数由
  `url::form_urlencoded` 编码（空格 → `+`，如 `"示例 值"` → `%E7%A4%BA%E4%BE%8B+%E5%80%BC`）。
- **POST**：参数走表单（`application/x-www-form-urlencoded; charset=UTF-8`），路径不带 query、无 `__random__`。

### 11.3 `resolve_drill_params`

- `drill.params = [("workflowId","row:randomFieldId"), ("formId","row:formId"), ("isBill","const:1"), ("targetName","const:"), ("appid","param:appid"), ("nodeid","row:randomFieldId|id")]`
  - `row = {"randomFieldId":"9001","formId":"-1001"}`、`filters = [("appid","48")]`
  - 预期：`[("workflowId","9001"), ("formId","-1001"), ("isBill","1"), ("targetName",""), ("appid","48"), ("nodeid","9001")]`
    - `row:a|b` 候选首个非空命中（`randomFieldId` 命中）；`const:` 空串仍输出；`param:k` 取 filters 值；
    - 全部命中时按 `drill.params` 顺序输出。
- `row = {"id": 1512}`（数字）→ `row:id` → `("roleId","1512")`（数字转字符串）。
- `row = {"address":"","id":"7"}`，`row:address|id` → `("k","7")`（首个候选为空串跳过）。
- `row = {}`、`filters = []`：`row:*` / `param:*` 不命中 → 不输出；仅 `const:*` 输出。
- 未知前缀（如 `"foo:bar"`）→ 跳过，不 panic。

### 11.4 `execute` 请求顺序（mock server 断言）

- **WeaTable 首查**（如 `sys.role.list`，`TopSessionkey`，`condition_item = Some("sys.role.cond")`）：
  1. `GET /api/hrm/role/getRoleSetCondition?__random__=<ms>`（条件预取；`sys.role.cond` 无必填参数）
  2. `POST /api/hrm/role/getRoleSetList`（入口，表单 = 合并后参数，空表单也带 `application/x-www-form-urlencoded`）
  3. `POST /api/ec/dev/table/datas` 表单 `dataKey=<key>&current=1&sortParams=%5B%5D&pageSize=20`（默认 pageSize）
  4. `POST /api/ec/dev/table/counts` 表单 `dataKey=<key>`
  - 所有请求 `Referer: <base>/wui/engine.html`、`X-Requested-With: XMLHttpRequest`。
  - 返回 `QueryOutcome { page: 1, page_size: table.page_size.unwrap_or(req.page_size.unwrap_or(20)), data_key: Some(key), raw: mask_value(datas), conditions: 响应内嵌 else 预取 }`。
- **WeaTable 翻页**（`page = 2`、`data_key = Some("DEMO-KEY")`）：
  跳过步骤 1、2；直接 `table/datas`（`current=2`、`pageSize=请求值`）→ `counts`；`conditions` 为空（不重取）。
  - 请求 `page_size = Some(50)` → `pageSize=50`；响应 `pageSize "50"` → `page_size = 50`。
  - 响应 `pageSize` 缺失 → `page_size = 请求值（或 20）`。
- **counts 降级**：`table/counts` 返回 401 → `Err(SessionExpired)` 透传；返回 500/非 JSON/网络错误 → `counts = None`，
  `total` 回退 `datas["count"]`/`datas["total"]`，否则 `None`（不报错）。
- **条件预取容错**：`execute_conditions` 必填缺失 → `Ok(vec![])`；`SessionExpired/NoPermission/TlsUntrusted/
  FingerprintChanged/SsoRedirect/Timeout/Network/HttpStatus/InvalidJson` → 透传；其他错误（含 `QueryFailed`/
  `UnexpectedResponse`）→ 忽略为空。
- **非 WeaTable 单请求**（如 `cube.mode.list`，Rows）：
  1. （`condition_item` 为 None → 无条件预取）
  2. `GET /api/cube/mode/mode/getModeList?appid=48&appidForAppname=48&__random__=<ms>`
  3. 响应 → `to_table`；`columns` 与 `rows` 均空 → `parse_detail`；
  - `total = table.total.or(Some(rows.len()))`、`page = 1`、`page_size = rows.len().max(1)`、`data_key = None`。
- **入口响应内嵌条件**：WeaTable 入口响应含 `conditioninfo`（如公共选择项列表 #105）→ `conditions` 优先取内嵌；
  为空时才用预取结果。
- **失败透传**：入口 / `table/datas` / 单请求响应 `status` 失败 → `Err(QueryFailed)`；入口缺 key 且无失败文案 → `Err(UnexpectedResponse)`；
  `table/datas` 401/403/非 JSON/网络错误 → `SessionExpired`/`NoPermission`/`InvalidJson`/`Network`。

---

## 12. 未核实/构造项汇总（供 TASK-04 标注）

| 项 | 状态 |
|----|------|
| §1.1–§1.4、§2.1–§2.3、§3（HAR 值）、§4（四形态）、§5.1–§5.2、§6.1–§6.2、§7（根应用与 child 结构）、§8.1–§8.3、§9 #172 结构 | 已核对 HAR 原文（值为脱敏占位符） |
| §1.5 条件边界（hide/MOBILE/visible:false/domkey 缺失） | 构造样本（HAR 中无实例） |
| §3 `{"count":"1463"}` 字符串形态 | 构造样本（HAR 中 count 均为数字） |
| §4 缺失/失败 key 样本 | 构造样本（HAR 无失败响应） |
| §7 child B/C 与独立应用自身行 | 构造样本（HAR child 均带 id/key；真实数据无 subname） |
| §9 对象展开/数组/敏感键 | 构造样本 |
| §10 失败 status 全部样本 | 构造样本（HAR `status` 仅 `"1"`/`true`） |
| §11 执行器样本 | 构造样本（参数取自目录与 HAR 请求形态） |
