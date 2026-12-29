//! 查询工作台状态机（tech-design §5.7）。
//!
//! 纯数据结构 + 输入同步/筛选收集逻辑；不发起任何 I/O（执行由
//! [`crate::app_state::RootView`] 经 `run_env_core` 桥接调用 `e9_core::query::execute`）。
//!
//! - `params` 是筛选表单当前输入：静态参数来自 `QueryItem.params`，条件字段由后台结果
//!   的 `conditions` 在 render 期经 [`QueryWorkbenchState::sync_pending_inputs`] 合并；
//! - Select 型以 `value` 为准；Text/Number/Browser 以 `input: Entity<InputState>` 为准；
//! - `default` 仅用于「重置」；
//! - `last_filters` 保存最近一次执行的用户筛选，翻页/钻取/返回复用。

use e9_core::query::{
    Category, Column, ConditionField, ConditionKind, ConditionOption, ParamKind, ParamSpec,
    TableRow,
};
use e9_core::serde_json;
use gpui_kit::component::input::InputState;
use gpui_kit::AppContext as _;
use gpui_kit::{App, Context, Entity, SharedString, Window};

use crate::app_state::RootView;

/// 主界面内容视图：账号信息 / 查询工作台。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryView {
    /// 账号信息（默认视图）。
    Account,
    /// 查询工作台。
    Query,
}

/// 单个筛选参数的输入状态。
pub struct ParamInput {
    /// 参数键（请求字段名）。
    pub key: String,
    /// 中文标签。
    pub label: String,
    /// 输入类型。
    pub kind: ParamKind,
    /// 是否必填（仅展示用；必填校验由 core 的 `MissingParam` 返回）。
    pub required: bool,
    /// Select 当前值；Text/Number/Browser 以 `input` 为准。
    pub value: String,
    /// 重置用默认值。
    pub default: String,
    /// Select 选项（`selected` 与 `value` 同步）。
    pub options: Vec<ConditionOption>,
    /// Text/Number/Browser 的输入框 Entity。
    pub input: Option<Entity<InputState>>,
}

/// 钻取返回栈条目：上一级条目 id / 标题 / 上次筛选。
pub struct QueryBackEntry {
    /// 上一级条目 id。
    pub item_id: String,
    /// 上一级条目标题（面包屑用）。
    pub title: String,
    /// 上一级最近一次执行时的用户筛选。
    pub filters: Vec<(String, String)>,
}

/// 查询工作台状态（tech-design §5.7）。
pub struct QueryWorkbenchState {
    /// 当前内容视图（默认账号信息）。
    pub active_view: QueryView,
    /// 侧边栏已展开分类。
    pub expanded: Vec<Category>,
    /// 当前打开条目 id。
    pub active_item: Option<String>,
    /// 面包屑（分类标题 → 条目标题 → 钻取目标标题）。
    pub breadcrumb: Vec<String>,
    /// 钻取返回栈。
    pub back_stack: Vec<QueryBackEntry>,
    /// 筛选表单。
    pub params: Vec<ParamInput>,
    /// 后台返回、待 render 期合并的条件字段。
    pub pending_conditions: Vec<ConditionField>,
    /// 查询进行中。
    pub loading: bool,
    /// 进行中文案。
    pub status_text: Option<SharedString>,
    /// 错误文案。
    pub error: Option<SharedString>,
    /// 结果列。
    pub columns: Vec<Column>,
    /// 结果行。
    pub rows: Vec<TableRow>,
    /// 结果总数。
    pub total: Option<u64>,
    /// 当前页（1 起）。
    pub page: u32,
    /// 每页条数（默认 20；结果返回后取响应 pageSize）。
    pub page_size: u32,
    /// WeaTable 分页游标。
    pub data_key: Option<String>,
    /// 整包原始响应（已掩码）。
    pub raw_json: Option<serde_json::Value>,
    /// 选中行下标。
    pub selected_row: Option<usize>,
    /// 是否显示 JSON 面板。
    pub show_json: bool,
    /// true = 展示选中行 raw；false = 展示整包 raw_json。
    pub json_is_row: bool,
    /// 筛选字段超过默认折叠阈值时，是否展开全部高级筛选条件。
    pub show_all_filters: bool,
    /// 最近一次执行的用户筛选。
    pub last_filters: Vec<(String, String)>,
}

impl QueryWorkbenchState {
    /// 默认状态：账号信息视图、第 1 页、每页 20 条，其余为空/关闭。
    pub fn new() -> Self {
        Self {
            active_view: QueryView::Account,
            expanded: Vec::new(),
            active_item: None,
            breadcrumb: Vec::new(),
            back_stack: Vec::new(),
            params: Vec::new(),
            pending_conditions: Vec::new(),
            loading: false,
            status_text: None,
            error: None,
            columns: Vec::new(),
            rows: Vec::new(),
            total: None,
            page: 1,
            page_size: 20,
            data_key: None,
            raw_json: None,
            selected_row: None,
            show_json: false,
            json_is_row: false,
            show_all_filters: false,
            last_filters: Vec::new(),
        }
    }

    /// 全部字段回默认（登出/切换环境/会话失效/登录成功时调用）。
    pub fn reset_all(&mut self) {
        *self = Self::new();
    }

    /// 结果区清空（打开新条目时调用）：列/行/总数/页码/JSON/选中行/错误/游标/loading。
    pub fn reset_result(&mut self) {
        self.columns.clear();
        self.rows.clear();
        self.total = None;
        self.page = 1;
        self.data_key = None;
        self.raw_json = None;
        self.selected_row = None;
        self.show_json = false;
        self.json_is_row = false;
        self.loading = false;
        self.status_text = None;
        self.error = None;
    }

    /// 展开/收起侧边栏分类。
    pub fn toggle_category(&mut self, cat: Category) {
        match self.expanded.iter().position(|c| *c == cat) {
            Some(index) => {
                self.expanded.remove(index);
            }
            None => self.expanded.push(cat),
        }
    }

    /// 新建静态筛选输入：`specs`（`item.params`）+ 预填 `filters`（钻取/返回）。
    ///
    /// Select 初始值 = 预填值 或 默认命中选项 key 或空串；
    /// Text/Number/Browser 创建 InputState（预填值或默认值）。
    pub fn set_param_inputs(
        &mut self,
        specs: &[ParamSpec],
        filters: &[(String, String)],
        window: &mut Window,
        cx: &mut Context<RootView>,
    ) {
        self.params.clear();
        self.pending_conditions.clear();
        self.show_all_filters = false;
        for spec in specs {
            let prefilled = filters
                .iter()
                .find(|(k, _)| k == spec.key)
                .map(|(_, v)| v.clone())
                .filter(|v| !v.is_empty());
            let default = spec.default.to_string();
            match spec.kind {
                ParamKind::Select => {
                    let value = prefilled.unwrap_or_else(|| {
                        if !spec.default.is_empty()
                            && spec.choices.iter().any(|c| c.key == spec.default)
                        {
                            default.clone()
                        } else {
                            String::new()
                        }
                    });
                    let options = spec
                        .choices
                        .iter()
                        .map(|c| ConditionOption {
                            key: c.key.to_string(),
                            label: c.label.to_string(),
                            selected: c.key == value,
                        })
                        .collect();
                    self.params.push(ParamInput {
                        key: spec.key.to_string(),
                        label: spec.label.to_string(),
                        kind: ParamKind::Select,
                        required: spec.required,
                        value,
                        default,
                        options,
                        input: None,
                    });
                }
                ParamKind::Text | ParamKind::Number => {
                    let value = prefilled.unwrap_or_else(|| default.clone());
                    let placeholder = spec.label.to_string();
                    let initial = value.clone();
                    let input = cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder(placeholder)
                            .default_value(initial)
                    });
                    self.params.push(ParamInput {
                        key: spec.key.to_string(),
                        label: spec.label.to_string(),
                        kind: spec.kind,
                        required: spec.required,
                        value,
                        default,
                        options: Vec::new(),
                        input: Some(input),
                    });
                }
            }
        }
    }

    /// 登记后台返回的条件字段（render 期由 [`Self::sync_pending_inputs`] 合并）。
    pub fn apply_conditions(&mut self, fields: Vec<ConditionField>) {
        self.pending_conditions = fields;
    }

    /// render 期调用：合并 `pending_conditions` → `params`，处理后清空 pending。
    ///
    /// 同 key 已存在 → 更新 label/kind/options（Select↔Text 切换时丢弃/创建 input，
    /// 保留当前 value 或默认值）；不存在 → 追加（Select 取选中项 key 或空串；
    /// 其他类型创建空 InputState，placeholder = label）。
    pub fn sync_pending_inputs(&mut self, window: &mut Window, cx: &mut Context<RootView>) {
        if self.pending_conditions.is_empty() {
            return;
        }
        let fields = std::mem::take(&mut self.pending_conditions);
        for field in fields {
            let kind = condition_param_kind(field.kind);
            let label = if field.label.is_empty() {
                field.key.clone()
            } else {
                field.label.clone()
            };
            if let Some(param) = self.params.iter_mut().find(|p| p.key == field.key) {
                param.label = label;
                match kind {
                    ParamKind::Select => {
                        let previous = if param.kind == ParamKind::Select {
                            param.value.clone()
                        } else {
                            String::new()
                        };
                        let mut options = field.options;
                        let mut value = if options.iter().any(|o| o.key == previous) {
                            previous
                        } else {
                            selected_option_key(&options).unwrap_or_default()
                        };
                        if value.is_empty()
                            && !param.default.is_empty()
                            && options.iter().any(|o| o.key == param.default)
                        {
                            value = param.default.clone();
                        }
                        mark_selected(&mut options, &value);
                        param.kind = ParamKind::Select;
                        param.options = options;
                        param.value = value;
                        param.input = None;
                    }
                    ParamKind::Text | ParamKind::Number => {
                        let was_select = param.kind == ParamKind::Select;
                        param.kind = ParamKind::Text;
                        param.options.clear();
                        if was_select || param.input.is_none() {
                            let initial = if !param.value.is_empty() {
                                param.value.clone()
                            } else {
                                param.default.clone()
                            };
                            let placeholder = param.label.clone();
                            let input = cx.new(|cx| {
                                InputState::new(window, cx)
                                    .placeholder(placeholder)
                                    .default_value(initial)
                            });
                            param.input = Some(input);
                            if was_select {
                                param.value = String::new();
                            }
                        }
                    }
                }
            } else {
                match kind {
                    ParamKind::Select => {
                        let mut options = field.options;
                        let value = selected_option_key(&options).unwrap_or_default();
                        mark_selected(&mut options, &value);
                        self.params.push(ParamInput {
                            key: field.key,
                            label,
                            kind: ParamKind::Select,
                            required: false,
                            value,
                            default: String::new(),
                            options,
                            input: None,
                        });
                    }
                    ParamKind::Text | ParamKind::Number => {
                        let placeholder = label.clone();
                        let input =
                            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                        self.params.push(ParamInput {
                            key: field.key,
                            label,
                            kind: ParamKind::Text,
                            required: false,
                            value: String::new(),
                            default: String::new(),
                            options: Vec::new(),
                            input: Some(input),
                        });
                    }
                }
            }
        }
    }

    /// 顺序收集 `(key, value)`：input 为 Some → 输入框当前值（trim）；否则 `value.clone()`。
    pub fn collect_filters(&self, cx: &App) -> Vec<(String, String)> {
        self.params
            .iter()
            .map(|param| {
                let value = match &param.input {
                    Some(input) => input.read(cx).value().trim().to_string(),
                    None => param.value.clone(),
                };
                (param.key.clone(), value)
            })
            .collect()
    }

    /// 选中行的原始对象（已掩码）。
    pub fn selected_row_value(&self) -> Option<&serde_json::Value> {
        self.selected_row
            .and_then(|index| self.rows.get(index))
            .map(|row| &row.raw)
    }

    /// 总页数：total 已知 → `ceil(total / page_size).max(1)`；否则 `page.max(1)`。
    pub fn total_pages(&self) -> u32 {
        match self.total {
            Some(total) => {
                let pages = total.div_ceil(u64::from(self.page_size.max(1)));
                u32::try_from(pages.max(1)).unwrap_or(u32::MAX)
            }
            None => self.page.max(1),
        }
    }

    /// 是否有下一页：total 已知 → `page * page_size < total`；否则 `rows.len() >= page_size`。
    pub fn has_next_page(&self) -> bool {
        let page_size = self.page_size.max(1);
        match self.total {
            Some(total) => u64::from(self.page) * u64::from(page_size) < total,
            None => self.rows.len() as u32 >= page_size,
        }
    }
}

impl Default for QueryWorkbenchState {
    fn default() -> Self {
        Self::new()
    }
}

/// 条件字段类型 → 筛选输入类型（Select 保持选项；Input/Browser/Other 统一文本输入）。
fn condition_param_kind(kind: ConditionKind) -> ParamKind {
    match kind {
        ConditionKind::Select => ParamKind::Select,
        ConditionKind::Input | ConditionKind::Browser | ConditionKind::Other => ParamKind::Text,
    }
}

/// 取条件元数据中默认选中的选项 key（无选中 → None）。
fn selected_option_key(options: &[ConditionOption]) -> Option<String> {
    options.iter().find(|o| o.selected).map(|o| o.key.clone())
}

/// 按当前值同步 Select 选项的 `selected` 标记。
fn mark_selected(options: &mut [ConditionOption], value: &str) {
    for opt in options {
        opt.selected = opt.key == value;
    }
}
