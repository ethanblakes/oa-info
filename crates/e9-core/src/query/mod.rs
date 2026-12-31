//! 只读查询层：类型契约、敏感掩码、静态目录、响应解析与通用执行器（tech-design §五）。
//!
//! - [`types`]：Category / QueryItem / Pipeline / QueryOutcome 等数据契约；
//! - [`mask`]：敏感键掩码（数据边界一次完成）；
//! - [`catalog`]：155 条只读查询条目（静态目录）；
//! - [`parse`]：响应解析（纯函数，无 I/O）；
//! - [`exec`]：通用执行器（WeaTable 两段式 / 条件解析 / 钻取参数解析）。
//!
//! 只读与安全约定：目录不含任何写接口；日志不记录 body/Cookie/表单值；
//! 返回的 raw 与行数据均经 [`mask_value`] 掩码。

pub mod catalog;
pub mod exec;
pub mod extras;
pub mod mask;
pub mod parse;
pub mod types;

pub use catalog::{all_items, count, find, items_in};
pub use exec::{execute, execute_conditions, resolve_drill_params, ExecuteRequest};
pub use extras::{
    cube_overview, decode_workflow_script, get_cube_record_detail, get_ecode_file,
    get_ecode_sys_info, get_ecode_tree, get_mode_form_js, get_node_addin_actions,
    get_workflow_form_js, get_workflow_node_mode_info, get_workflow_request_detail,
    list_ecode_folders, resolve_workflow_id_by_name, workflow_overview,
};
pub use mask::{is_sensitive_key, mask_text, mask_value, MASK};
pub use types::*;
