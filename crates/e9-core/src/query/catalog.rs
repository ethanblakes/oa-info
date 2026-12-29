//! 静态查询目录聚合。
//!
//! 汇总四个分类文件（系统与角色 / 流程管理 / 建模引擎 / 集成中心）的全部只读
//! [`QueryItem`]，并提供查找、按分类过滤与计数能力。条目顺序为：
//! `System → Workflow → Cube → Integration`。

use std::sync::OnceLock;

use crate::query::types::{Category, QueryItem};

#[path = "catalog_cube.rs"]
mod catalog_cube;
#[path = "catalog_integration.rs"]
mod catalog_integration;
#[path = "catalog_system.rs"]
mod catalog_system;
#[path = "catalog_workflow.rs"]
mod catalog_workflow;

use catalog_cube::ITEMS as CUBE_ITEMS;
use catalog_integration::ITEMS as INTEGRATION_ITEMS;
use catalog_system::ITEMS as SYSTEM_ITEMS;
use catalog_workflow::ITEMS as WORKFLOW_ITEMS;

/// 全部查询条目的只读快照（首次访问时初始化）。
static ALL: OnceLock<Vec<QueryItem>> = OnceLock::new();

/// 返回全部查询条目。
///
/// 顺序固定为：系统与角色 → 流程管理 → 建模引擎 → 集成中心。
pub fn all_items() -> &'static [QueryItem] {
    ALL.get_or_init(|| {
        let mut items = Vec::with_capacity(
            SYSTEM_ITEMS.len() + WORKFLOW_ITEMS.len() + CUBE_ITEMS.len() + INTEGRATION_ITEMS.len(),
        );
        items.extend_from_slice(SYSTEM_ITEMS);
        items.extend_from_slice(WORKFLOW_ITEMS);
        items.extend_from_slice(CUBE_ITEMS);
        items.extend_from_slice(INTEGRATION_ITEMS);
        items
    })
}

/// 按条目 id 查找查询条目；不存在时返回 `None`。
pub fn find(id: &str) -> Option<&'static QueryItem> {
    all_items().iter().find(|item| item.id == id)
}

/// 返回指定分类下的全部查询条目，保持目录顺序。
pub fn items_in(category: Category) -> Vec<&'static QueryItem> {
    all_items()
        .iter()
        .filter(|item| item.category == category)
        .collect()
}

/// 返回目录条目总数。
pub fn count() -> usize {
    all_items().len()
}
