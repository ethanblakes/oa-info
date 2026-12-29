---
task_id: e9-info-query-v1
stage: TASK-03
author: 开发工程师
date: 2026-12-25
run_mode: manual
---

# 真实环境人工 E2E 清单草稿（e2e-checklist-draft）

本文件是 **TASK-04 素材草稿**，由 test-engineer 整理为 `04-e2e/` 正式清单；覆盖需求报告 §6 验收项 **1–7**。
每项标注归属：
- **人工门禁** = 需在真实 E9 环境（登录会话）中由人工操作验证；凭证运行时输入。
- **单测覆盖** = TASK-04 以脱敏 HAR fixture / mock HTTP server 验证（素材见 `03-code/fixtures-source.md`，解析/目录/执行单测）。

## 通用规则（每项均适用）

1. **凭证处理规则**：
   - 真实账号、密码、验证码只在应用登录界面**运行时输入**；不写入代码、文档、fixture、测试数据、日志、截图、录屏或清单记录。
   - 清单记录只写「通过/失败/阻塞 + 现象 + 可复现步骤（不含凭证）」。
   - 登录会话 Cookie 由应用 Cookie jar 自动携带；不导出、不手工复制到命令行、不写入 `config.json` 或其他新文件。
   - 截图/录屏须先确认不包含账号信息、Cookie、原始敏感数据；建议只截结果区域。
2. **环境与账号**：真实 E9 环境（建议使用与 `analysis/har-modeling-api-catalog.md` 同源的样本 `https://<oa-host>` 或团队测试环境）；使用具备流程/建模后台查询权限的账号（无权限场景另用小号验证 403）。
3. **日志核查路径**：`%APPDATA%\e9-info\logs\`（Windows）/ `~/Library/Application Support/e9-info/logs/`（macOS）/ `~/.config/e9-info/logs/`（Linux）。
4. **每项记录**：平台 / 构建版本 / 日期 / 结果（通过/失败/阻塞）/ 现象；失败附可复现步骤（不含凭证）。
5. **真实环境已知风险**（tech-design §十）：
   - `Referer: /wui/engine.html` 与 `menuIds/menuPathIds=10001,10023,120` 的服务器相关性——若路径列表/条件为空或异常，先记录现象并回报（目录 `fixed` 常量可调整，不在本清单内直接改动）。
   - 条件字段 `domkey` 与入口筛选参数名一致性——以真实响应核对。
   - 部分接口 HAR 样本为空（如待办中心系统列表、树数据）——空数组正常显示空态，不判失败。

---

## #1 登录后侧边栏分类导航与通用查询能力（需求 §6 验收 1）

归属：**人工门禁 + 单测覆盖**

步骤（人工）：
1. 在登录界面输入账号/密码/验证码（运行时输入）完成登录 → 进入主界面。
2. 观察左侧边栏：标题「E9 信息查询」、环境/账号一行、「账号信息」入口、四个分类标题「系统与角色 / 流程管理 / 建模引擎 / 集成中心」、底部「退出登录」。
3. 点击「账号信息」→ 显示账号卡片（用户名/部门/环境/服务器地址/会话状态「已登录」）；点击任一分类标题 → 展开/收起该分类条目列表（条目数分别 20 / 44 / 60 / 31，可滚动）。
4. 展开「系统与角色」，点击「角色页签」（无参数、返回 `tabs`）→ 观察：自动发起查询并展示动态表格（列头取响应 `columns`/解析结果，行数据正确）。
5. 点击任意有数据条目：观察表格列头、行、长文本截断（超过 80 字符加「…」）、横向滚动；点击某行 → 右侧「选中行详情」JSON 面板显示该行 raw（已掩码）；点击「原始 JSON」→ 显示整包响应（已掩码），可关闭。
6. 翻页：对 `WeaTable` 条目（如流程类型列表）点击「下一页」「上一页」、切换每页 10/20/50/100 → 观察总条数/页码/每页条数回显正确，翻页请求复用同一 `dataKey`（抓包或日志观察无新增入口请求）。
7. 空态：选择 `int.todocenter.list` 等 HAR 样本为空或筛选后无结果的条目 → 显示「未查询到数据。」，不显示错误。
8. 有权限但无数据/无权限条目：使用无后台权限账号点击某条目 → 显示中文错误提示（无权限/查询失败文案），界面不崩溃。
9. 错误恢复：错误后点击「重置」或再次点击「查询」→ 清错误并重新发起查询。
10. 切换条目/返回登录：点击其他条目结果区正确刷新（无旧响应覆盖）；退出登录后侧边栏与查询状态清空，回登录界面。

预期：分类导航可展开/收起；任一查询条目以当前会话执行并展示动态表格；空表显示空态；错误显示中文提示；分页/行详情/原始 JSON 可用；无旧响应覆盖新条目。

单测覆盖（TASK-04）：目录单测（155 条、分类计数 20/44/60/31）；`QueryWorkbenchState` 纯方法（`reset_all`/`reset_result`/`total_pages`/`has_next_page`/`collect_filters`）；表格列过滤（`display=false`/`hide`/`randomField*`）与 ByPage hint 回退。

凭证处理：账号/密码/验证码仅登录界面运行时输入；不落盘、不进日志/截图/记录；会话 Cookie 由应用自动携带。

## #2 系统角色：角色列表筛选/分页/钻取（需求 §6 验收 2）

归属：**人工门禁 + 单测覆盖**

步骤（人工）：
1. 展开「系统与角色」→ 点击「角色列表」→ 观察自动查询：表格显示角色行，分页条显示总数（`counts.count`）；筛选区按条件元数据 `sys.role.cond` 生成字段（如「角色名称」INPUT、「角色成员」等）。
2. 在「角色名称」输入关键字（如 `<角色关键字>`）→ 点击「查询」→ 观察列表按条件过滤、总数变化、页码回到 1；点击「重置」→ 筛选清空并重新查询全部。
3. 翻页/每页条数：切换每页 10/20/50/100 → 数据与总数正确。
4. 选中一行角色 → 右侧「选中行详情」出现钻取按钮，逐一验证：
   - 点击「功能权限」→ 面包屑变为「系统与角色 › 角色列表 › 角色功能权限列表」；`roleId` 自动填入（来自行 `id`）、`targetName` 为空；自动查询显示功能权限行；条件区来自 `sys.role.func.cond`；点击「返回上级」回到角色列表（保留上一次筛选条件并重新查询）。
   - 「机构权限」→ 同法验证 `sys.role.org.list`（`roleId=row:id`），条件来自 `sys.role.org.cond`。
   - 「成员」→ 同法验证 `sys.role.member.list`（`roleId=row:id`），条件来自 `sys.role.member.cond`。
   - 「角色详情」→ `sys.role.form`（`id=row:id`）显示条件元数据表单（含当前角色值）。
5. 分别独立打开「角色查询条件」「角色详情表单」「角色页签」：条件/表单条目显示分组/标签/字段键/类型/可选值表格；页签显示 `tabs`（角色信息 / 功能权限 / 机构权限 / 成员设置）。
6. 点击「权限组列表」→ 筛选（`rightgroupname`）与总数正常；打开「权限组查询条件」「权限组页签」。
7. 点击「组织树查询」→ 显示 `datas` 组织节点表；修改 `rightStr`/`keyword` 后查询有响应。
8. 点击「角色权限检查」「权限组权限检查」→ 显示 `hasRight`/`canEdit` 详情表。
9. 必填校验：直接打开「角色功能权限列表」不填 `roleId` 点击「查询」→ 显示「请填写必填参数：……。」（`MissingParam`）。

预期：角色列表可筛选/重置/分页并显示总数；角色详情、功能权限、机构权限、成员均可查看且可通过行钻取逐级进入与返回；条件元数据筛选生效；必填缺失有中文提示。

单测覆盖（TASK-04）：`sys.role.*` 目录项与钻取映射（`row:id`）；`parse_conditions`（`formField` 顶层）；`build_filters`（必填缺失→`MissingParam`）；`resolve_drill_params`（`row:id`）。

凭证处理：账号/密码/验证码仅登录界面运行时输入；不落盘、不进日志/截图/记录；角色数据截图前确认不含敏感信息。

## #3 流程管理：类型/路径/节点-Action/表单与表结构（需求 §6 验收 3）

归属：**人工门禁 + 单测覆盖**

### 3.1 流程类型

步骤（人工）：
1. 展开「流程管理」→ 点击「流程类型列表」→ 显示流程类型行与总数（HAR 观测 131，50 行/页）；筛选区来自 `wf.wftype.cond`（`typename`、`typedesc`）。
2. 按类型名称筛选 → 总数与行变化；分页「下一页/上一页」正常（复用 `dataKey`）；切换每页条数重新首查。
3. 打开「流程类型查询条件」→ 条件字段表（`typename`、`typedesc`）。

预期：流程类型列表有总数、筛选生效、分页正确。

### 3.2 流程路径与树

步骤（人工）：
1. 点击「流程路径列表」→ 显示路径行（路径名称 / 对应表单 / 路径类型 / 显示顺序 / 所属机构）与总数；筛选区来自 `wf.path.cond`（`workflowName`、`workflowType`、`workflowFormId`、`workflowStatus`、`isBill` 等）。
2. 输入路径名称关键字筛选 → 列表与总数变化；清空筛选 → 恢复全部；翻页/每页条数正常。
3. 点击「流程路径查询条件」→ 条件字段表（`menuIds`/`menuPathIds` 已作为固定参数）。
4. 点击「流程路径树」→ 显示 `treedata` 类型节点（如 HAR 为空则显示空态）；点击「路径树按类型加载」不填 `wfTypeId` 查询 → 提示必填；从路径树取 `type_<id>` 填入后查询 → 显示流程节点（`wf_<id>`）。

预期：路径列表可筛选/分页并显示总数；路径树与按类型加载可查询；固定参数 `menuIds/menuPathIds` 生效（如为空结果记录现象回报）。

### 3.3 路径行钻取 → 节点列表 → 附加操作与 Action

步骤（人工）：
1. 在「流程路径列表」选中一行 → 右侧出现钻取按钮；点击「节点列表」→ 面包屑「流程管理 › 流程路径列表 › 流程节点列表」，`workflowId` 已由行 `randomFieldId` 自动填入并自动查询；表格显示节点（节点名称 / 节点类型 / 操作者 / 表单内容 / 操作菜单 / 节点前附加操作 / 节点后附加操作）与总数。
2. 在节点列表选中一行 → 钻取按钮：
   - 点击「前附加操作」→ 进入节点前附加操作条件页（`workflowId=当前筛选值`、`nodeid=行 randomFieldId`、`ispreoperator=1`），显示条件元数据表（大响应，加载完成不卡死）；「返回上级」回到节点列表。
   - 点击「后附加操作」→ 同上，`ispreoperator=0`。
   - 点击「节点编辑列表」→ 显示 `columns+datas` 表格（`wfid=行 randomFieldId`、`workflowId=当前值`）。
   - 点击「Action 接口条件」→ 显示条件元数据（含 `interfaceType` 等）。
   - 点击「节点附加操作页签」→ 显示页签（字段赋值 / 外部接口）。
3. 点击「节点 Action 外部接口表单」：输入 `actionid=<Action ID>`（如 HAR 观测 305/329，`from` 默认 `wf`）→ 查询显示 `hiddenFields`/`condition` 详情表；不填 `actionid` 查询 → 提示必填。

预期：节点列表按 `workflowId` 钻取成功；前/后附加操作条件、节点编辑列表、Action 条件与 Action 表单可查询；返回上级恢复节点列表（保留 `workflowId` 筛选）。

### 3.4 路径行钻取 → 表单与表结构

步骤（人工）：
1. 回到「流程路径列表」，选中一行 → 点击「表单字段（表结构）」→ 进入「流程表单字段列表（表结构）」：`formId`、`workflowId` 自动填入、`isBill=1`；表格列含字段显示名、数据库字段名称、字段位置、表现形式、字段类型、显示顺序、所属分组、加密设置等（HAR 观测 73 行）；筛选区来自 `wf.form.fields.cond`。
2. 按条件筛选（如字段显示名/数据库字段名）→ 列表与总数变化；翻页正常。
3. 选中一个字段行 → 点击钻取「字段详情」→ 进入 `wf.form.field.detail`（`fieldId=行 id`、`formId=当前 formId`、`isBill=1`），显示 `fieldInfo` 详情（含 `fieldName`、`ownerTable`、`fieldType` 等）；「返回上级」恢复字段列表。
4. 回到路径行，依次点击其他钻取：`路径页签`（`wf.path.tabs`，显示 `formId`/`tabs`/`version`）、`路径基础设置`（`wf.path.init`）、`表单页签`（`wf.form.tabs`）、`表单字段查询条件`（`wf.form.fields.cond`）、`表单基本信息条件`（`wf.form.baseinfo.cond`），均验证参数自动填入且返回正常。
5. 点击「流程图 XML」→ 显示 `xml` 文本（mxGraph XML 字符串）+ `userRight`/`isE9Save`；XML 以文本展示，不渲染图形、不执行脚本。
6. 独立打开「表单编辑页签」（填 `formId`）、「表单基本信息条件」、「流程表单字段查询条件」、「流程表单字段详情」。

预期：流程表单字段列表（表结构）含字段显示名/数据库字段名/位置/表现形式/类型等列且可筛选/分页；字段详情可钻取/返回；流程图 XML 以文本展示；表单页签/表单基本信息条件可查询。

### 3.5 路径其它只读查询

步骤（人工）：
1. 在路径行钻取：编号规则（`wf.path.codeset`）、显示属性（`wf.path.viewattr`）、数据输入（`wf.path.datainput`）、浏览数据定义列表（`wf.path.bdf.list`）、提醒设置（`wf.path.remind`）、水印设置（`wf.path.watermark`）、附件设置（`wf.path.annex`）、请求日志（`wf.path.reqlog`）、自定义页面（`wf.path.custompage`）、功能管理（`wf.path.function`）、路径布局图数据（`wf.path.layout`）、路径编辑占用（`wf.path.checkout`）→ 各自返回表格或详情；无数据时显示空态。
2. 有参数条目按提示填入 `<workflowId>` 等（如 `wf.path.bdf.config`、`wf.path.bdf.rangeconfig`、`wf.path.bdf.rangelist`、`wf.path.matrix`、`wf.path.titlecus`、`wf.path.fieldtrigger`、`wf.path.tree.async`）→ 返回对应数据或空态；必填缺失时中文提示。

### 3.6 公共选择项

步骤（人工）：
1. 点击「公共选择项列表」→ 显示选择项行（名称 / 描述 / 是否有明细 / 操作时间）与总数；内嵌 `conditioninfo` 生成筛选区。
2. 选中一行 → 点击钻取「选项」→ 进入「公共选择项选项」（`id=行 id`，固定 `pid=0,statelev=1,is_multilang_set=1`）→ 显示选项行（`id`、`optiontext` 等）。

预期：公共选择项列表/选项可查询并钻取。

单测覆盖（TASK-04）：`wf.wftype.*`/`wf.path.*`/`wf.node.*`/`wf.form.*` 目录项、`condition_item`、钻取映射（含 `workflowId` vs `workflowid`、`formId` vs `formid` 大小写）；WeaTable 两段式与 `dataKey` 复用；`Rows("treedata")`/`InlineTable`/`Tabs`/`Detail`/`Conditions`；内嵌 `conditioninfo`（`wf.form.select.list`）；`Rows`/`Tables` 兜底 `Detail`。

凭证处理：账号/密码/验证码仅登录界面运行时输入；不落盘、不进日志/截图/记录；流程/表单数据可能含业务信息，截图/记录前先脱敏，不复制真实数据到问题单。

## #4 建模引擎：应用→模块/表单/查询列表/浏览按钮（需求 §6 验收 4）

归属：**人工门禁 + 单测覆盖**

### 4.1 应用树 → 模块

步骤（人工）：
1. 展开「建模引擎」→ 点击「建模应用树」→ 表格显示应用/子项（应用ID / 应用名称 / 子项ID / 子项名称 / 表名）。
2. 选中一行应用 → 逐一验证钻取：「模块列表」「建模表单」「查询列表」「浏览按钮」「模式树」「看板」「自定义页面」均以 `appid`（行 `appid|key|id`）自动填入并自动查询；「应用信息」显示 `baseInfo`/`components`/`childNum` 详情。
3. 在「模块列表」：筛选/查询正常（`appid` 必填、`appidForAppname` 自动取 `appid`）；选中一行模块 → 逐一验证钻取：「模块详情」（`appid` 来自当前筛选、`modeid=行 key|domid`）、「模块权限」「模块字段」「默认值字段」（切换 `operation`：`fieldList` / `defualtValList`）、「联动设置」「字段触发」「页面扩展」「布局列表」「字段授权」「触发流程」「关联流程」「批量导入」「查询条件」（切换 `operation`：`getConditionInfo` / `getConditionField`）。
4. 查看「模块详情」→ 显示 `datas`/`fields` 详情表；模块权限/默认值/联动/字段授权/批量导入/查询条件为键值详情表；字段触发/页面扩展/布局列表/触发流程/关联流程为表格（分页正常）。
5. 点击「建模引擎设置」「建模权限检查」「建模模块权限检查」「建模许可检查」→ 显示详情表。

预期：应用→模块→模块详情/权限/默认值/联动等均可通过界面可见入口逐级查询并返回。

### 4.2 建模表单 → 子表/字段分页（表结构）/索引

步骤（人工）：
1. 从应用树钻取「建模表单」→ 显示表单行（`tablename`、`labelname`、`detailtablecount` 等，HAR 观测 43 条）。
2. 选中一个表单行 → 逐一验证钻取：「子表」→ `cube.form.detailtables`（`dataList` 表格）；「字段元信息」→ `cube.form.allfields`（`treeList`/`browserArr`/`selectItemInfo` 详情）；「字段分页（表结构）」→ `cube.form.fields.page`（`WeaTable(TypedDatasString)`，列按 `columns_hint`：`fieldlabelname`/`fieldname`/`fieldtype`/`htmltype`/`ordernum`/`isselect`/`isencryption`/`needlog`）；「索引」→ `cube.form.indexes`（索引行与 `fieldList`）。
3. 在字段分页输入 `searchvalue` 筛选 → 结果与总数变化；翻页正常（复用 `dataKey`）。
4. 独立打开「建模表单应用下拉」「数据源列表（建模表单）」。

预期：建模表单列表→子表/字段分页（表结构）/索引/字段元信息可钻取查询；ByPage 类接口列名友好可读；分页/筛选正常。

### 4.3 查询列表 → 详情/快捷搜索/字段分页

步骤（人工）：
1. 从应用树钻取「查询列表」→ 显示查询列表行（`name`、`subname` 等）。
2. 选中一行 → 逐一验证钻取（均取 `key|domid`）：「列表详情」（`customid`）、「页签数量」、「脚本区」（`customId`，显示 `scriptStr`/`script` 文本，不执行）、「快捷搜索」（`options`/`datas`/`setting`）、「自定义按钮」（`buttonList` 表格）、「字段设置入口」、「字段分页」（`WeaTable(TypedDatasString)`，`columns_hint` 建列）、「统计设置」、「权限」（`id`）、「批量设置」（`id`）、「合并行」（`operate` 固定 `get`，只读）。
3. 在字段分页输入 `searchvalue` 筛选与翻页 → 正常。

预期：查询列表清单→列表详情/快捷搜索/字段分页/自定义按钮/统计/权限/合并行等均可查询并返回。

### 4.4 浏览按钮 → 详情/列表项/字段分页

步骤（人工）：
1. 从应用树钻取「浏览按钮」→ 显示浏览按钮行（`name`、`subname`、`typename` 等，HAR 观测 5 条）。
2. 选中一行 → 逐一验证钻取：「详情」（`browserid=行 key|domid`、`appid=当前筛选`，显示 `datas`/`fields` 详情）、「字段入口」（`id`，`detailtable`/`isbrowser`/`isVirtualForm`）、「字段分页」（`WeaTable(TypedDatasString)`，`columns_hint`：`fieldlabelname`/`fieldname`/`fielddbtype`/`fieldtype`/`isshow`/`isquery`/`isorder`/`ispk`/`isquicksearch`/`isencrypt`）。
3. 独立打开「浏览按钮列表项分页」（填 `showName`/`name`/`objid`/`thisServiceId` 之一/全部筛选）→ 显示列表项表格与总数；「浏览按钮按钮信息」填 `showname=<showname>` → 显示 `datainfo` 详情。

预期：浏览按钮清单→详情/列表项/字段分页/按钮信息均可查询。

### 4.5 建模其它只读查询

步骤（人工）：
1. 从应用树钻取「提醒列表」→ 选中一行验证钻取「定时任务」「任务基础」「提醒规则」；资源列表、看板列表、自定义页面列表/信息（填 `pageid`）、模式树列表 → 返回表格或详情。
2. 接口引擎列表、接口配置列表、接口配置详情（填 `id`）→ 返回表格/详情；确认页面无配置写入按钮，接口配置详情中的敏感键（`password`/`secret`/`token` 等）显示 `******`。
3. 服务器字体列表、二次密码列表（**掩码核查**）、建模许可/权限检查 → 返回详情/表格。

预期：建模其它只读条目可查询；二次密码列表与接口配置详情无明文敏感值。

单测覆盖（TASK-04）：`cube.*` 目录项与钻取映射；`AppTree` 展平与 `appid` 合并；`Rows`（`modeList`/`formList`/`listList`/`browserList` 等）；ByPage 最小 columns → `columns_hint` 建列；`default_from`（`appidForAppname←appid`）；敏感键掩码（`*pwd` 结尾等）。

凭证处理：账号/密码/验证码仅登录界面运行时输入；不落盘、不进日志/截图/记录；建模配置数据截图/记录前先脱敏。

## #5 只读保证、掩码与日志（需求 §6 验收 5）

归属：**单测覆盖（目录白名单/掩码）+ CODE-REVIEW（代码检索）+ 人工门禁（日志检查）**

### 5.1 代码检索：无写接口路径、无敏感接口

步骤（命令检索，不依赖真实环境）：
1. 在仓库根目录检索目录源文件（`crates/e9-core/src/query/catalog*.rs`）与执行器：
   - 断言 `catalog*.rs` 中不存在写语义接口路径（`save`/`delete`/`insert`/`update`/`add`/`remove`/`enable`/`disable`）；仅允许只读 `get*`/`load*`/`check*`/`list*` 语义（以及 `datashow/getDataShowEditForm`、`hrsync/getHrSync*Form` 等只读表单）。
   - 断言全仓无 `getAuthList` 字符串（返回明文密码的接口已排除）。
2. 断言执行器仅调用 `/api/ec/dev/table/datas` 与 `/api/ec/dev/table/counts`；不调用 `/api/ec/dev/table/checks` 与 `/api/ec/dev/table/pageSize`。
3. 断言目录 155 条、分类计数 20/44/60/31（TASK-04 目录单测守护）。

预期：检索结果无写接口路径可调用；无 `getAuthList`；`table/checks` 不被调用；计数一致。

归属：单测覆盖（TASK-04 遍历 `all_items()` 断言路径/方法白名单、id 唯一、钻取目标存在）+ CODE-REVIEW 静态审查。

### 5.2 敏感字段掩码

步骤（人工，登录后）：
1. 打开「二次密码列表」→ 任何键名含 `password/passwd/secret/token/authorization/cookie/privatekey` 或以 `pwd` 结尾的字段，单元格显示 `******`。
2. 打开任一含敏感键的详情（如接口配置详情、数据源表单、待办中心系统表单）→ 表格单元格与「选中行详情」「原始 JSON」中对应键值均为 `******`，无明文。
3. 随机抽取 2–3 个条目查看「原始 JSON」→ 递归检查嵌套对象/数组中的敏感键无明文；`null` 值保持 `null`。
4. 确认界面不渲染 `<col>span` 的 HTML（不出现链接/脚本/标签文本；仅纯文本）。

预期：敏感键在单元格、选中行 raw、整包 raw 中全部掩码；无明文密码/Token；HTML 不作为 HTML 渲染。

单测覆盖（TASK-04）：`mask_value` 递归掩码（嵌套对象/数组、null 不变）、`mask_text`/`is_sensitive_key` 全键名用例；`parse_table_data` 敏感列掩码、`raw` 掩码；`strip_html`。

### 5.3 日志无 body/Cookie/表单值

步骤（人工，完成 #1–#4 若干查询后）：
1. 打开 `%APPDATA%\e9-info\logs\` 全部日志 → 检索登录账号/密码/Cookie 值/响应 body 关键字（如角色名称、表单值、`Cookie`、`password`）→ 均不应出现。
2. 观察查询相关日志：仅事件名、`item` id、页码、ok/错误变体等脱敏信息；无请求体、响应体、query 参数值、Cookie。
3. 检查 `%APPDATA%\e9-info\config.json`：仅非敏感配置（环境列表、上次活跃环境、证书指纹）；无 Cookie、无密码。
4. 检查应用目录/临时目录：无非预期凭证文件；查询未新增任何 Cookie 持久化文件（Cookie 仍仅由既有钥匙串条目管理）。

预期：日志与配置无 body/Cookie/表单值/凭证；关闭日志后查询功能正常（日志默认 INFO 不产生查询噪声）。

归属：人工门禁 + CODE-REVIEW。

凭证处理：检查日志时仅搜索/查看，不把日志中含环境地址的内容外发；不在问题单粘贴日志原文片段中的任何账号/会话信息。

## #6 会话复用与 401 回登录（需求 §6 验收 6）

归属：**人工门禁 + 单测覆盖（mock 401）**

步骤（人工）：
1. 登录后连续执行多个分类查询（如角色列表 → 节点列表 → 模块列表）→ 观察全部请求成功，无需重复登录（复用当前会话 Cookie）；不弹出任何新的登录窗口。
2. 会话失效构造：在 OA 网页端退出同账号会话（或等待服务端会话超时/由管理员在服务端注销该会话），回到应用点击任一查询条目的「查询」。
3. 观察返回 HTTP 401 时的处理：工作台停止 loading，显示会话失效流程 → 回到登录界面（会话已清，钥匙串 Cookie 条目被清理）；侧边栏查询状态清空（`query.reset_all()`）；不残留旧结果/旧条目高亮。
4. 重新登录后进入主界面 → 侧边栏恢复默认（账号信息视图），重新选择条目可正常查询。
5. 403 构造（用无该后台权限的账号登录，点击无权限条目）：显示「当前 OA 账号无权访问此接口。」，停留在当前条目，会话不被清除，可切换其他条目。
6. 超时/网络错误构造（断开网络或指向不可达地址，点击「查询」）：显示「连接 OA 超时，请检查网络或服务器状态后重试。」/「无法连接 OA，请确认当前网络可访问该服务器地址。」中文提示，不崩溃；恢复网络后可再次查询。
7. busy 防重入：查询进行中快速再次点击「查询」/切换条目 → 按钮 loading，不并发重复发请求；若命中 busy 显示「正在处理上一次操作，请稍候。」。
8. 登出/切换环境：查询在途或完成后点击「退出登录」/切换环境 → 查询状态清空，不出现跨环境 Cookie 混用或旧响应覆盖。

预期：所有查询复用登录会话；401 触发会话失效处理并回登录流程；403/超时/网络错误中文提示；busy 防重入；切换/登出清空查询状态。

单测覆盖（TASK-04，mock HTTP）：`execute` 遇 401 → `SessionExpired`、403 → `NoPermission`、非 JSON → `InvalidJson`、网络断开 → `Network`、超时 → `Timeout`、counts 非 401 失败降级、入口失败 `status` → `QueryFailed`、未知结构 → `UnexpectedResponse`；`build_filters` 必填 → `MissingParam`；`resolve_drill_params`；`Referer` 头为 `/wui/engine.html`（覆盖 Referer 生效，非法值回退 `/wui/index.html`）。

凭证处理：重新登录时账号/密码/验证码仍只在登录界面运行时输入；不把 Cookie 复制到命令行/文件；构造 401/403 时由管理员操作服务端会话或使用专门测试账号，不在清单记录账号信息。

## #7 测试与质量门禁（需求 §6 验收 7）

归属：**单测/集成门禁（TASK-04 执行并记录）+ 人工门禁（真实 E2E 清单即本文件）**

步骤（命令）：
1. `cargo test -p e9-core` → 既有登录协议单测 + 新增查询单测全部通过（解析/目录/执行器/掩码/钻取）。
2. `cargo clippy --workspace -- -D warnings` → 无警告。
3. `cargo build --release` → 构建成功（产物 `target/release/e9-info(.exe)`）。
4. `cargo fmt --check`（若项目启用）→ 通过。
5. 新增单测最低覆盖（TASK-04 归属）：
   - 目录：155 条 id 唯一、`find` 全部命中、无写接口/`getAuthList`/`table/` 路径、`drills[].target` 存在且映射键在目标 `params`、`condition_item` 存在且为 `Conditions`、`fixed` 与 params 键不冲突、`default_from` 父键在前、计数 20/44/60/31。
   - 解析：WeaTable 列过滤（`display=false`/`hide`/`randomField*`）、span 兜底剥标签、ByPage 最小 columns → hint 建列、total 字符串/数字、入口 key 四形态（缺失 → `UnexpectedResponse`、`status` 失败 → `QueryFailed`）、`Rows`/`AppTree`/`Tabs`/`Detail`/`Conditions`（含 `data.condition` LDAP 嵌套）、掩码、`strip_html`。
   - 执行：`build_filters`（fixed 不覆盖、default/default_from、必填 `MissingParam`、额外筛选透传）、GET `__random__` 追加与 URL 编码、POST 表单、WeaTable 两段式请求顺序（入口→datas→counts）与 `dataKey/current/sortParams/pageSize`、counts 失败降级、内嵌条件、`resolve_drill_params`、401/403/InvalidJson/Network 透传错误、Referer 头。
   - 应用状态：`QueryWorkbenchState` 纯方法（`reset_all`/`reset_result`/`total_pages`/`has_next_page`/`collect_filters`）与 Select 值/重置逻辑（如可测）。
6. 人工 E2E：按本清单 #1–#6 在真实 E9 环境逐项执行并记录结论；失败项记录现象（不含凭证）。

预期：上述命令全部通过；新增单测覆盖 155 条目录与核心解析/执行路径；真实环境人工 E2E 清单执行记录完整。

凭证处理：自动化测试全部使用脱敏/构造数据（`03-code/fixtures-source.md`），不含真实凭证/Cookie；人工 E2E 凭证只在运行时输入，不落盘、不进日志/记录。

---

## 验收覆盖核对表（需求 §6 → 本清单）

| 需求 §6 验收项 | 清单编号 | 归属 |
|---|---|---|
| 1. 登录后分类导航 + 任一查询条目动态表格/空态/错误 | #1 | 人工门禁 + 单测覆盖 |
| 2. 系统角色：角色列表筛选/总数、详情/功能权限/机构权限/成员 | #2 | 人工门禁 + 单测覆盖 |
| 3. 流程：类型、路径（筛选/分页）、路径树/节点、前后附加操作与 Action、表单字段（表结构）、公共选择项、XML/基础信息 | #3（3.1–3.6） | 人工门禁 + 单测覆盖 |
| 4. 建模：应用→模块/详情、表单→子表/字段分页/索引、查询列表→详情/快捷搜索/字段分页、浏览按钮→详情/列表项/字段分页 | #4（4.1–4.5） | 人工门禁 + 单测覆盖 |
| 5. 只读保证：无写接口路径；敏感键掩码；日志无 body/Cookie | #5（5.1–5.3） | 单测覆盖 + CODE-REVIEW + 人工门禁 |
| 6. 会话复用；401 触发会话失效并回登录 | #6 | 人工门禁 + 单测覆盖 |
| 7. 测试与质量：cargo test -p e9-core / clippy -D warnings / build --release；新增解析/目录/表格单测；人工 E2E 清单 | #7 | 集成门禁 / TASK-04 + 人工门禁 |
