//! 查询目录与结果的数据契约（tech-design §5.1）。
//!
//! 本模块只定义类型，不包含逻辑或 I/O；字段名/类型/derive 与
//! tech-design §5.1 逐字一致，供 catalog / parse / exec 与 e9-app 共同引用。

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 查询条目所属的四大分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    /// 系统与角色。
    System,
    /// 流程管理。
    Workflow,
    /// 建模引擎。
    Cube,
    /// 集成中心。
    Integration,
}

impl Category {
    /// 全部分类（展示顺序：系统→流程→建模→集成）。
    pub const ALL: [Category; 4] = [
        Category::System,
        Category::Workflow,
        Category::Cube,
        Category::Integration,
    ];

    /// 分类稳定标识（小写英文）。
    pub fn id(self) -> &'static str {
        match self {
            Category::System => "system",
            Category::Workflow => "workflow",
            Category::Cube => "cube",
            Category::Integration => "integration",
        }
    }

    /// 分类中文标题。
    pub fn title(self) -> &'static str {
        match self {
            Category::System => "系统与角色",
            Category::Workflow => "流程管理",
            Category::Cube => "建模引擎",
            Category::Integration => "集成中心",
        }
    }
}

/// 查询条目的 HTTP 方法。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// GET（参数拼接在 query 中，并追加 `__random__`）。
    Get,
    /// POST 表单（参数走 form 编码）。
    Post,
}

/// 静态参数输入类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    /// 文本输入。
    Text,
    /// 数字输入。
    Number,
    /// 选项选择（选项来自 `choices` 或条件元数据）。
    Select,
}

/// 静态可选项（`ParamKind::Select` 用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    /// 选项值。
    pub key: &'static str,
    /// 选项中文标签。
    pub label: &'static str,
}

/// 条目静态参数声明（条件元数据之外的可填参数与必填作用域参数）。
#[derive(Debug, Clone, Copy)]
pub struct ParamSpec {
    /// 参数键（请求字段名）。
    pub key: &'static str,
    /// 参数中文标签（界面展示）。
    pub label: &'static str,
    /// 输入类型。
    pub kind: ParamKind,
    /// 是否必填（为空时执行器返回 `MissingParam`）。
    pub required: bool,
    /// 默认值（空串表示无默认）。
    pub default: &'static str,
    /// 空值时取同条目另一参数的值（如 appidForAppname ← appid）。
    pub default_from: Option<&'static str>,
    /// 静态可选项（Select 用；空 = 仅文本/由条件元数据补选项）。
    pub choices: &'static [Choice],
}

/// WeaTable 入口响应中 dataKey 的取法。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKey {
    /// 顶层 `sessionkey` 字符串。
    TopSessionkey,
    /// 顶层 `datas` 字符串（作为 dataKey）。
    TopDataKeyString,
    /// `type` 为 1 且 `datas` 为字符串（`{type:1, datas:"<dataKey>"}`）。
    TypedDatasString,
    /// `data.sessionkey` 嵌套字符串。
    NestedDataSessionkey,
}

/// 响应解析管线。
#[derive(Debug, Clone, Copy)]
pub enum Pipeline {
    /// WeaTable 两段式：入口取 key → `table/datas` + `table/counts`。
    WeaTable(EntryKey),
    /// 响应含 columns + datas 数组。
    InlineTable,
    /// 响应[key] 为对象数组；key == "" 表示 datas。
    Rows(&'static str),
    /// appList[].childs[] 展平（raw 合并 appid）。
    AppTree,
    /// tabs[] / datas[{groupid,title}] / mainListTabNames[]。
    Tabs,
    /// 响应本身是条件元数据。
    Conditions,
    /// 对象键值视图。
    Detail,
}

/// 钻取声明：从结果行/当前筛选取值填充目标条目参数。
#[derive(Debug, Clone, Copy)]
pub struct Drill {
    /// 钻取按钮中文标签。
    pub label: &'static str,
    /// 目标 QueryItem id。
    pub target: &'static str,
    /// (目标参数key, "row:a|b" | "param:k" | "const:v")。
    pub params: &'static [(&'static str, &'static str)],
}

/// 一条只读查询声明（静态目录条目）。
#[derive(Debug, Clone, Copy)]
pub struct QueryItem {
    /// 全局唯一 id（小写点分）。
    pub id: &'static str,
    /// 条目中文标题。
    pub title: &'static str,
    /// 所属分类。
    pub category: Category,
    /// HTTP 方法。
    pub method: Method,
    /// 接口路径（以 `/api/` 开头且无 query）。
    pub path: &'static str,
    /// 常量参数（不可被用户筛选覆盖）。
    pub fixed: &'static [(&'static str, &'static str)],
    /// 静态参数（条件外参数 + 必填作用域参数）。
    pub params: &'static [ParamSpec],
    /// 响应解析管线。
    pub pipeline: Pipeline,
    /// 条件元数据来源条目 id。
    pub condition_item: Option<&'static str>,
    /// (列key, 中文标题)。
    pub columns_hint: &'static [(&'static str, &'static str)],
    /// 钻取声明。
    pub drills: &'static [Drill],
    /// 界面提示（必填参数/数据范围说明，简体中文）。
    pub note: &'static str,
}

/// 业务数据访问分类（默认关闭免询问，AI 调用前必须经用户逐次同意或用户经 5 秒免责声明手动开启）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BusinessDataScope {
    /// 人员信息查询（sys.hrm.*）。
    Hrm,
    /// 流程监控与流程实例数据查询（wf.monitor.* + 流程表单详情/流转意见）。
    WorkflowData,
    /// 建模查询列表与详情卡片数据查询（cube.search.* + 建模记录详情）。
    CubeData,
}

impl BusinessDataScope {
    /// 全部业务数据分类（固定展示顺序）。
    pub const ALL: [BusinessDataScope; 3] = [
        BusinessDataScope::Hrm,
        BusinessDataScope::WorkflowData,
        BusinessDataScope::CubeData,
    ];

    /// 稳定英文标识（供 MCP 与配置使用）。
    pub fn id(self) -> &'static str {
        match self {
            BusinessDataScope::Hrm => "hrm",
            BusinessDataScope::WorkflowData => "workflow_data",
            BusinessDataScope::CubeData => "cube_data",
        }
    }

    /// 按英文标识解析（忽略大小写与前后空白）。
    pub fn from_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "hrm" | "personnel" | "user" => Some(Self::Hrm),
            "workflow_data" | "workflow" | "wf_data" | "monitor" => Some(Self::WorkflowData),
            "cube_data" | "cube" | "mode_data" => Some(Self::CubeData),
            _ => None,
        }
    }

    /// 中文标题。
    pub fn title(self) -> &'static str {
        match self {
            BusinessDataScope::Hrm => "人员信息查询",
            BusinessDataScope::WorkflowData => "流程监控与流程数据",
            BusinessDataScope::CubeData => "建模列表与详情数据",
        }
    }

    /// 覆盖范围中文说明。
    pub fn description(self) -> &'static str {
        match self {
            BusinessDataScope::Hrm => {
                "人员列表、人员基本信息卡片、系统信息、所属角色与常用组（sys.hrm.*）"
            }
            BusinessDataScope::WorkflowData => {
                "流程监控列表/条件、流程实例主表与明细表业务数据、审批流转意见（wf.monitor.* / 流程详情）"
            }
            BusinessDataScope::CubeData => {
                "建模查询列表业务数据与条件、建模卡片主表与明细表详情数据（cube.search.* / 建模详情）"
            }
        }
    }
}

/// 根据静态查询条目 ID 判断其是否涉及业务数据及所属权限分类。
pub fn business_data_scope_for_query(query_id: &str) -> Option<BusinessDataScope> {
    if query_id.starts_with("sys.hrm.") {
        Some(BusinessDataScope::Hrm)
    } else if query_id.starts_with("wf.monitor.") {
        Some(BusinessDataScope::WorkflowData)
    } else if query_id.starts_with("cube.search.") {
        Some(BusinessDataScope::CubeData)
    } else {
        None
    }
}

impl QueryItem {
    /// 返回该查询条目所属的业务数据权限分类（非业务数据返回 `None`）。
    pub fn business_data_scope(&self) -> Option<BusinessDataScope> {
        business_data_scope_for_query(self.id)
    }

    /// 是否属于涉及真实业务数据的查询条目。
    pub fn is_business_data(&self) -> bool {
        self.business_data_scope().is_some()
    }
}

/// 表格列定义。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    /// 列键（来自响应 dataIndex 或推断键）。
    pub key: String,
    /// 列中文标题。
    pub title: String,
}

/// 表格数据行（`raw` 已掩码）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableRow {
    /// 与 `TableData.columns` 等长的纯文本单元格。
    pub cells: Vec<String>,
    /// 行原始对象（已掩码）。
    pub raw: Value,
}

/// 解析得到的表格数据（不含分页/条件/完整响应）。
#[derive(Debug, Clone, Default)]
pub struct TableData {
    /// 列定义。
    pub columns: Vec<Column>,
    /// 数据行。
    pub rows: Vec<TableRow>,
    /// 总数（响应提供时）。
    pub total: Option<u64>,
    /// 每页条数（响应提供时）。
    pub page_size: Option<u32>,
}

/// 条件字段类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConditionKind {
    /// 文本输入（INPUT）。
    Input,
    /// 下拉选择（含 SELECT/SELECT_LINKAGE 等）。
    Select,
    /// 浏览按钮（BROWSER）。
    Browser,
    /// 其他类型。
    Other,
}

/// 条件字段可选项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConditionOption {
    /// 选项值。
    pub key: String,
    /// 选项中文标签。
    pub label: String,
    /// 是否默认选中。
    pub selected: bool,
}

/// 单个条件字段。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConditionField {
    /// 中文标签（label 缺失时回退 domkey[0]）。
    pub label: String,
    /// 字段键（domkey[0]）。
    pub key: String,
    /// 字段类型。
    pub kind: ConditionKind,
    /// 可选项。
    pub options: Vec<ConditionOption>,
}

/// 条件分组（元素含 items 时为分组；单字段组 title 为 None）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConditionGroup {
    /// 分组标题。
    pub title: Option<String>,
    /// 分组内条件字段。
    pub fields: Vec<ConditionField>,
}

/// 一次查询的执行结果（`raw` 已掩码）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryOutcome {
    /// 列定义。
    pub columns: Vec<Column>,
    /// 数据行。
    pub rows: Vec<TableRow>,
    /// 总数。
    pub total: Option<u64>,
    /// 当前页码（1 起）。
    pub page: u32,
    /// 每页条数。
    pub page_size: u32,
    /// 分页游标（Some 仅 WeaTable）。
    pub data_key: Option<String>,
    /// 条件元数据。
    pub conditions: Vec<ConditionGroup>,
    /// 已掩码的完整响应 JSON。
    pub raw: Value,
}
