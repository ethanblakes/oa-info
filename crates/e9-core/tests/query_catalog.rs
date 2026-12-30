//! 目录单测（tech-design §九 / change-report §四 PT-02）：
//! 155 条只读目录（20/44/60/31）的计数、id 唯一性、查找覆盖、只读边界、
//! 钻取/条件引用闭合、default_from 顺序与关键条目 HAR 对照。
//!
//! 纯静态数据断言，无 I/O、无网络、无临时文件。

use std::collections::HashSet;

use e9_core::query::{
    all_items, count, find, items_in, Category, EntryKey, Method, ParamKind, Pipeline, QueryItem,
};

/// 含 `add`/`save` 字面但语义只读的已知路径（change-report §六、tech-design §6.5 口径）。
///
/// 这些路径末段均为 `get*` 只读查询；新增含写语义字面的路径须先评审再更新此白名单。
const READONLY_WRITE_TOKEN_WHITELIST: &[&str] = &[
    "/api/cube/interface/engine/getSaveOrUpdateConfigList",
    "/api/integration/todocenter/getOfsInfoAddForm",
    "/api/workflow/nodeSetting/addInOperate/getTabInfo",
    "/api/workflow/nodeSetting/addInOperate/getPreAddInOperateCondition",
    "/api/workflow/nodeSetting/addInOperate/getAddInOperateCondition",
    "/api/workflow/nodeSetting/addInOperate/getActionSetCondition",
    "/api/integration/workflowflow/getInterfaceRegisterCustomAddForm",
];

/// tech-design §6.5 明确排除的接口路径（写接口 / 可改配置 / 明文密码接口）。
const FORBIDDEN_PATHS: &[&str] = &[
    "/api/cube/mode/mode/saveCondition",
    "/api/integration/datashow/getDataShowOperation",
    "/api/cube/interface/engine/getAuthList",
];

/// 路径中一旦出现即视为写语义片段的词（小写比较）。
const WRITE_TOKENS: &[&str] = &[
    "save", "delete", "insert", "update", "add", "remove", "enable", "disable",
];

/// 是否包含 CJK 统一表意文字（用于断言中文标题/提示）。
fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

/// WeaTable 条目的入口 key 形态（非 WeaTable 返回 None）。
fn wea_table_key(item: &QueryItem) -> Option<EntryKey> {
    match item.pipeline {
        Pipeline::WeaTable(kind) => Some(kind),
        _ => None,
    }
}

/// 从条目取 `columns_hint` 的键列表。
fn hint_keys(item: &QueryItem) -> Vec<&'static str> {
    item.columns_hint.iter().map(|(key, _)| *key).collect()
}

#[test]
fn catalog_counts_match_design_155_and_breakdown() {
    assert_eq!(count(), 166);
    assert_eq!(all_items().len(), 166);

    let per_category: Vec<(Category, usize)> = Category::ALL
        .iter()
        .map(|cat| (*cat, items_in(*cat).len()))
        .collect();
    assert_eq!(
        per_category,
        vec![
            (Category::System, 26),
            (Category::Workflow, 46),
            (Category::Cube, 63),
            (Category::Integration, 31),
        ]
    );
}

#[test]
fn business_data_scope_classification_covers_hrm_workflow_monitor_and_cube_search() {
    use e9_core::query::{business_data_scope_for_query, BusinessDataScope};

    assert_eq!(
        business_data_scope_for_query("sys.hrm.list"),
        Some(BusinessDataScope::Hrm)
    );
    assert_eq!(
        business_data_scope_for_query("sys.hrm.card"),
        Some(BusinessDataScope::Hrm)
    );
    assert_eq!(
        business_data_scope_for_query("wf.monitor.list"),
        Some(BusinessDataScope::WorkflowData)
    );
    assert_eq!(
        business_data_scope_for_query("wf.monitor.cond"),
        Some(BusinessDataScope::WorkflowData)
    );
    assert_eq!(
        business_data_scope_for_query("cube.search.list"),
        Some(BusinessDataScope::CubeData)
    );
    assert_eq!(
        business_data_scope_for_query("cube.search.init"),
        Some(BusinessDataScope::CubeData)
    );
    assert_eq!(business_data_scope_for_query("wf.path.list"), None);
    assert_eq!(business_data_scope_for_query("cube.mode.list"), None);
    assert_eq!(business_data_scope_for_query("sys.role.list"), None);
}

#[test]
fn catalog_is_grouped_system_workflow_cube_integration() {
    let mut seen: Vec<Category> = Vec::new();
    for item in all_items() {
        if seen.last() != Some(&item.category) {
            assert!(
                !seen.contains(&item.category),
                "分类 {} 在目录中不连续",
                item.category.id()
            );
            seen.push(item.category);
        }
    }
    assert_eq!(seen, Category::ALL.to_vec());
}

#[test]
fn ids_are_unique_lowercase_dotted_and_prefixed_by_category() {
    let mut ids: HashSet<&str> = HashSet::new();
    for item in all_items() {
        assert!(ids.insert(item.id), "重复条目 id：{}", item.id);
        assert!(
            item.id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.'),
            "id 仅允许小写字母/数字/点：{}",
            item.id
        );
        assert!(
            !item.id.starts_with('.') && !item.id.ends_with('.') && !item.id.contains(".."),
            "id 不应有空段：{}",
            item.id
        );
        let prefix = match item.category {
            Category::System => "sys.",
            Category::Workflow => "wf.",
            Category::Cube => "cube.",
            Category::Integration => "int.",
        };
        assert!(
            item.id.starts_with(prefix),
            "id {} 应以分类前缀 {} 开头",
            item.id,
            prefix
        );
    }
    assert_eq!(ids.len(), 166);
}

#[test]
fn find_resolves_every_catalog_item_and_misses_unknown() {
    for item in all_items() {
        let hit = find(item.id).unwrap_or_else(|| panic!("find 未命中目录条目 {}", item.id));
        assert_eq!(hit.id, item.id);
        assert_eq!(hit.path, item.path);
        assert_eq!(hit.method, item.method);
        assert_eq!(hit.category, item.category);
    }
    assert!(find("sys.role.not-exist").is_none());
    assert!(find("").is_none());
    assert!(find("SYS.ROLE.LIST").is_none(), "id 查找应区分大小写");
}

#[test]
fn items_in_filters_by_category_in_catalog_order() {
    let all = all_items();
    let mut total = 0usize;
    for cat in Category::ALL {
        let filtered = items_in(cat);
        assert!(filtered.iter().all(|item| item.category == cat));
        let expected: Vec<&str> = all
            .iter()
            .filter(|item| item.category == cat)
            .map(|item| item.id)
            .collect();
        let actual: Vec<&str> = filtered.iter().map(|item| item.id).collect();
        assert_eq!(
            actual,
            expected,
            "分类 {} 的成员与顺序应与 all_items 一致",
            cat.id()
        );
        total += filtered.len();
    }
    assert_eq!(total, all.len());
}

#[test]
fn paths_have_api_shape_without_query_or_whitespace() {
    for item in all_items() {
        assert!(
            item.path.starts_with("/api/"),
            "{} 路径应以 /api/ 开头：{}",
            item.id,
            item.path
        );
        assert!(
            !item.path.contains('?'),
            "{} 路径不得携带 query：{}",
            item.id,
            item.path
        );
        assert!(
            !item.path.chars().any(char::is_whitespace),
            "{} 路径含空白：{}",
            item.id,
            item.path
        );
        assert!(
            !item.path.ends_with('/'),
            "{} 路径不应以 / 结尾：{}",
            item.id,
            item.path
        );
        assert!(
            !item.path.contains("://") && !item.path.contains("//"),
            "{} 路径不应含协议/外链：{}",
            item.id,
            item.path
        );
        assert!(
            matches!(item.method, Method::Get | Method::Post),
            "{} 方法非法",
            item.id
        );
    }
}

#[test]
fn catalog_excludes_write_endpoints_forbidden_and_table_paths() {
    let mut write_like: Vec<&str> = Vec::new();
    for item in all_items() {
        let lower = item.path.to_ascii_lowercase();
        // §6.5 排除清单
        assert!(
            !FORBIDDEN_PATHS.contains(&item.path),
            "条目 {} 使用了排除清单路径：{}",
            item.id,
            item.path
        );
        // 明文密码接口（原字面量）不得进入目录
        assert!(
            !lower.contains("getauthlist"),
            "条目 {} 疑似接入明文密码接口：{}",
            item.id,
            item.path
        );
        // 执行器内部协议端点不得作为目录条目（只由 exec 内部调用 datas/counts）
        assert!(
            !lower.contains("/api/ec/dev/table/"),
            "条目 {} 不得直接声明 table/* 端点：{}",
            item.id,
            item.path
        );
        // 写语义片段：必须白名单内且末段为 get* 只读查询
        if WRITE_TOKENS.iter().any(|token| lower.contains(token)) {
            let last_segment = item.path.rsplit('/').next().unwrap_or_default();
            assert!(
                last_segment.starts_with("get"),
                "条目 {} 含写语义片段且末段非 get*：{}",
                item.id,
                item.path
            );
            write_like.push(item.path);
        }
    }
    write_like.sort_unstable();
    write_like.dedup();
    let mut expected = READONLY_WRITE_TOKEN_WHITELIST.to_vec();
    expected.sort_unstable();
    assert_eq!(
        write_like, expected,
        "含 add/save 等字面的只读路径集合发生变化，须评审后更新白名单"
    );
}

#[test]
fn drills_reference_existing_targets_and_params() {
    let mut drill_total = 0usize;
    for item in all_items() {
        let mut targets: HashSet<&str> = HashSet::new();
        for drill in item.drills {
            drill_total += 1;
            assert!(
                has_cjk(drill.label),
                "条目 {} 钻取标签应为中文：{}",
                item.id,
                drill.label
            );
            assert!(
                targets.insert(drill.target),
                "条目 {} 重复钻取目标：{}",
                item.id,
                drill.target
            );
            let target = find(drill.target)
                .unwrap_or_else(|| panic!("条目 {} 的钻取目标不存在：{}", item.id, drill.target));
            assert_ne!(target.id, item.id, "条目 {} 不应钻取到自身", item.id);

            for (key, source) in drill.params {
                let key_in_target = target.params.iter().any(|p| p.key == *key)
                    || target.fixed.iter().any(|(k, _)| k == key);
                assert!(
                    key_in_target,
                    "条目 {} → {} 的目标参数键 {} 不存在于目标 params/fixed",
                    item.id, target.id, key
                );

                if let Some(candidates) = source.strip_prefix("row:") {
                    assert!(
                        candidates.split('|').any(|c| !c.trim().is_empty()),
                        "条目 {} 钻取 row 候选为空：{}",
                        item.id,
                        source
                    );
                } else if let Some(k) = source.strip_prefix("param:") {
                    let in_self = item.params.iter().any(|p| p.key == k)
                        || item.fixed.iter().any(|(fk, _)| *fk == k);
                    assert!(
                        in_self,
                        "条目 {} 钻取 param:{} 来源不在本条目 params/fixed",
                        item.id, k
                    );
                } else if source.starts_with("const:") {
                    // 允许空串常量（如 targetName=const:）。
                } else {
                    panic!("条目 {} 钻取来源前缀非法：{}", item.id, source);
                }
            }
        }
    }
    assert_eq!(drill_total, 84, "钻取声明总数应与设计一致（84）");
}

#[test]
fn condition_items_exist_and_use_conditions_pipeline() {
    let mut declared = 0usize;
    for item in all_items() {
        let Some(cond_id) = item.condition_item else {
            continue;
        };
        declared += 1;
        let cond = find(cond_id)
            .unwrap_or_else(|| panic!("条目 {} 的 condition_item 不存在：{}", item.id, cond_id));
        assert!(
            matches!(cond.pipeline, Pipeline::Conditions),
            "条目 {} 的 condition_item {} 管线应为 Conditions",
            item.id,
            cond_id
        );
        assert_ne!(cond.id, item.id, "条目 {} 不应引用自身为条件条目", item.id);
        assert!(
            matches!(item.pipeline, Pipeline::WeaTable(_)),
            "只有 WeaTable 条目应声明 condition_item：{}",
            item.id
        );
    }
    assert_eq!(declared, 22, "condition_item 声明数应与设计一致（22）");
}

#[test]
fn default_from_parents_exist_in_params_and_precede_child() {
    let mut declared = 0usize;
    for item in all_items() {
        let keys: Vec<&str> = item.params.iter().map(|spec| spec.key).collect();
        for (index, spec) in item.params.iter().enumerate() {
            let Some(parent) = spec.default_from else {
                continue;
            };
            declared += 1;
            let parent_index = keys.iter().position(|k| *k == parent).unwrap_or_else(|| {
                panic!(
                    "条目 {} 参数 {} 的 default_from 父键 {} 不在同条目 params",
                    item.id, spec.key, parent
                )
            });
            assert!(
                parent_index < index,
                "条目 {} 参数 {} 的 default_from 父键 {} 应排在其之前",
                item.id,
                spec.key,
                parent
            );
            assert_eq!(
                spec.default, "",
                "条目 {} 参数 {} 同时声明 default 与 default_from 时优先级易混淆",
                item.id, spec.key
            );
        }
    }
    assert_eq!(declared, 9, "default_from 声明数应与设计一致（9）");
}

#[test]
fn fixed_and_params_keys_do_not_conflict_and_are_unique() {
    for item in all_items() {
        let mut fixed_keys: HashSet<&str> = HashSet::new();
        for (key, value) in item.fixed {
            assert!(
                fixed_keys.insert(*key),
                "条目 {} 重复 fixed 键 {}",
                item.id,
                key
            );
            assert!(
                !value.is_empty(),
                "条目 {} fixed 值不应为空：{}",
                item.id,
                key
            );
            assert!(
                !item.params.iter().any(|spec| spec.key == *key),
                "条目 {} 的 fixed 键 {} 与 params 冲突",
                item.id,
                key
            );
        }

        let mut param_keys: HashSet<&str> = HashSet::new();
        for spec in item.params {
            assert!(
                param_keys.insert(spec.key),
                "条目 {} 重复 params 键 {}",
                item.id,
                spec.key
            );
            assert!(!spec.key.is_empty(), "条目 {} 存在空参数键", item.id);
            assert!(
                !spec.label.is_empty(),
                "条目 {} 参数 {} label 为空",
                item.id,
                spec.key
            );
            assert!(
                !fixed_keys.contains(spec.key),
                "条目 {} 参数键 {} 与 fixed 冲突",
                item.id,
                spec.key
            );
        }
    }
}

#[test]
fn select_params_have_valid_choices_and_defaults() {
    for item in all_items() {
        for spec in item.params {
            if spec.kind != ParamKind::Select {
                continue;
            }
            assert!(
                !spec.choices.is_empty(),
                "条目 {} Select 参数 {} 缺少 choices",
                item.id,
                spec.key
            );
            let mut keys: HashSet<&str> = HashSet::new();
            for choice in spec.choices {
                assert!(
                    keys.insert(choice.key),
                    "条目 {} 参数 {} 存在重复选项 {}",
                    item.id,
                    spec.key,
                    choice.key
                );
                assert!(
                    !choice.label.is_empty(),
                    "条目 {} 参数 {} 选项 {} label 为空",
                    item.id,
                    spec.key,
                    choice.key
                );
            }
            if !spec.default.is_empty() {
                assert!(
                    keys.contains(spec.default),
                    "条目 {} 参数 {} 默认值 {} 不在 choices 中",
                    item.id,
                    spec.key,
                    spec.default
                );
            }
        }
    }

    // HAR 原文拼写 defualtValList 应保留（tech-design §6.3 备注）。
    let item = find("cube.mode.defaultval").expect("cube.mode.defaultval 应存在");
    let operation = item
        .params
        .iter()
        .find(|spec| spec.key == "operation")
        .expect("operation 参数应存在");
    assert_eq!(operation.kind, ParamKind::Select);
    assert_eq!(operation.default, "fieldList");
    assert!(
        operation
            .choices
            .iter()
            .any(|choice| choice.key == "defualtValList"),
        "HAR 原文拼写 defualtValList 应保留"
    );
}

#[test]
fn titles_notes_and_hint_labels_are_nonempty_chinese() {
    for item in all_items() {
        assert!(
            !item.title.is_empty() && has_cjk(item.title),
            "条目 {} title 应为非空中文：{}",
            item.id,
            item.title
        );
        assert!(
            !item.note.is_empty() && has_cjk(item.note),
            "条目 {} note 应为非空中文：{}",
            item.id,
            item.note
        );
        for (key, title) in item.columns_hint {
            assert!(!key.is_empty(), "条目 {} columns_hint 存在空键", item.id);
            assert!(
                !title.is_empty() && has_cjk(title),
                "条目 {} columns_hint[{}] 标题应为中文：{}",
                item.id,
                key,
                title
            );
        }
        for drill in item.drills {
            assert!(!drill.target.is_empty(), "条目 {} 钻取目标为空", item.id);
            assert!(
                !drill.params.is_empty(),
                "条目 {} 钻取 {} 未声明参数映射",
                item.id,
                drill.label
            );
        }
    }
}

#[test]
fn weatable_entry_keys_and_columns_hints_match_design() {
    let wea: Vec<&QueryItem> = all_items()
        .iter()
        .filter(|item| matches!(item.pipeline, Pipeline::WeaTable(_)))
        .collect();
    assert_eq!(wea.len(), 35, "WeaTable 条目数应与设计一致（35）");

    let mut top_sessionkey = 0usize;
    let mut top_data_key = 0usize;
    let mut typed_datas = 0usize;
    let mut nested_sessionkey = 0usize;
    for item in &wea {
        match wea_table_key(item) {
            Some(EntryKey::TopSessionkey) => top_sessionkey += 1,
            Some(EntryKey::TopDataKeyString) => top_data_key += 1,
            Some(EntryKey::TypedDatasString) => typed_datas += 1,
            Some(EntryKey::NestedDataSessionkey) => nested_sessionkey += 1,
            None => unreachable!("已过滤为 WeaTable"),
        }
    }
    assert_eq!(top_sessionkey, 25);
    assert_eq!(top_data_key, 1);
    assert_eq!(typed_datas, 6);
    assert_eq!(nested_sessionkey, 3);

    assert_eq!(
        wea_table_key(find("sys.role.list").unwrap()),
        Some(EntryKey::TopSessionkey)
    );
    assert_eq!(
        wea_table_key(find("wf.path.list").unwrap()),
        Some(EntryKey::TopSessionkey)
    );
    assert_eq!(
        wea_table_key(find("cube.form.fields.page").unwrap()),
        Some(EntryKey::TypedDatasString)
    );
    assert_eq!(
        wea_table_key(find("cube.list.fieldset.page").unwrap()),
        Some(EntryKey::TypedDatasString)
    );
    assert_eq!(
        wea_table_key(find("cube.browser.fields.page").unwrap()),
        Some(EntryKey::TypedDatasString)
    );
    assert_eq!(
        wea_table_key(find("int.datasource.list").unwrap()),
        Some(EntryKey::TypedDatasString)
    );
    assert_eq!(
        wea_table_key(find("int.schedule.list").unwrap()),
        Some(EntryKey::TopDataKeyString)
    );
    assert_eq!(
        wea_table_key(find("int.ldap.list").unwrap()),
        Some(EntryKey::NestedDataSessionkey)
    );
    assert_eq!(
        wea_table_key(find("int.ldap.custominterface.list").unwrap()),
        Some(EntryKey::NestedDataSessionkey)
    );
    assert_eq!(
        wea_table_key(find("int.ldap.useraccount.list").unwrap()),
        Some(EntryKey::NestedDataSessionkey)
    );

    // ByPage 最小 columns 响应的 hint 列（fixtures-source §2.3）。
    assert_eq!(
        hint_keys(find("cube.form.fields.page").unwrap()),
        vec![
            "fieldlabelname",
            "fieldname",
            "fieldtype",
            "htmltype",
            "ordernum",
            "isselect",
            "isencryption",
            "needlog",
        ]
    );
    assert_eq!(
        hint_keys(find("cube.list.fieldset.page").unwrap()),
        vec![
            "fieldlabelname",
            "fieldname",
            "isshow",
            "isquery",
            "isorder",
            "istitle",
            "viewtype",
            "editable",
            "ordernum",
        ]
    );
    assert_eq!(
        hint_keys(find("cube.browser.items.page").unwrap()),
        vec![
            "showname",
            "name",
            "refField",
            "customid",
            "datasourceid",
            "sqltext"
        ]
    );
    assert_eq!(
        hint_keys(find("cube.browser.fields.page").unwrap()),
        vec![
            "fieldlabelname",
            "fieldname",
            "fielddbtype",
            "fieldtype",
            "isshow",
            "isquery",
            "isorder",
            "ispk",
            "isquicksearch",
            "isencrypt",
        ]
    );
}

#[test]
fn key_entries_match_har_catalog() {
    // (id, 方法, 路径) —— 对照 analysis/har-modeling-api-catalog.md。
    let cases: &[(&str, Method, &str)] = &[
        (
            "sys.role.list",
            Method::Post,
            "/api/hrm/role/getRoleSetList",
        ),
        (
            "sys.role.cond",
            Method::Get,
            "/api/hrm/role/getRoleSetCondition",
        ),
        (
            "sys.role.tabs",
            Method::Get,
            "/api/hrm/role/getRoleSetTabInfo",
        ),
        (
            "sys.org.tree",
            Method::Get,
            "/api/hrm/base/getHrmSearchTree",
        ),
        (
            "wf.wftype.list",
            Method::Post,
            "/api/workflow/workflowType/getSessionKey",
        ),
        (
            "wf.path.list",
            Method::Get,
            "/api/workflow/workflowPathSetting/list/getWfListSessionkey",
        ),
        (
            "wf.path.cond",
            Method::Get,
            "/api/workflow/workflowPathSetting/list/getWfListConditionInfo",
        ),
        (
            "wf.path.tabs",
            Method::Get,
            "/api/workflow/workflowPathSetting/list/getWfTabName",
        ),
        ("wf.path.xml", Method::Post, "/api/workflow/layout/getXml"),
        (
            "wf.path.codeset",
            Method::Post,
            "/api/workflow/pathSet/codeSet/getCodeRegulateInfo",
        ),
        (
            "wf.node.list",
            Method::Post,
            "/api/workflow/nodeSet/getNodeSessionkey",
        ),
        (
            "wf.node.addin.tabs",
            Method::Post,
            "/api/workflow/nodeSetting/addInOperate/getTabInfo",
        ),
        (
            "wf.form.tabs",
            Method::Post,
            "/api/workflow/formSetting/list/getEditTabInfo",
        ),
        (
            "wf.form.fields",
            Method::Post,
            "/api/workflow/formSetting/fieldSet/getFieldList",
        ),
        (
            "wf.form.select.list",
            Method::Get,
            "/api/workflow/formManage/publicselect/getSelectList",
        ),
        (
            "wf.form.select.items",
            Method::Get,
            "/api/workflow/formManage/publicselect/editselectItem",
        ),
        (
            "cube.app.list",
            Method::Get,
            "/api/cube/mode/app/getAppList",
        ),
        (
            "cube.mode.list",
            Method::Get,
            "/api/cube/mode/mode/getModeList",
        ),
        (
            "cube.mode.defaultval",
            Method::Get,
            "/api/cube/mode/mode/getDefaultValFields",
        ),
        ("cube.form.list", Method::Get, "/api/cube/form/getFormList"),
        (
            "cube.form.fields.page",
            Method::Get,
            "/api/cube/form/getFormFieldsByPage",
        ),
        (
            "cube.list.list",
            Method::Get,
            "/api/cube/mode/list/getListList",
        ),
        (
            "cube.list.fieldset.page",
            Method::Get,
            "/api/cube/list/getFieldSetInfoByPage",
        ),
        (
            "cube.browser.fields.page",
            Method::Get,
            "/api/cube/browser/getBrowserFieldsByPage",
        ),
        (
            "int.datasource.list",
            Method::Post,
            "/api/integration/datasource/getList",
        ),
        (
            "int.datasource.cond",
            Method::Post,
            "/api/integration/datasource/getListConditions",
        ),
        (
            "int.ldap.list",
            Method::Get,
            "/api/integration/ldap/list/getDatas",
        ),
        (
            "int.ldap.cond",
            Method::Get,
            "/api/integration/ldap/list/getCondition",
        ),
        (
            "int.schedule.list",
            Method::Post,
            "/api/integration/schedule/getList",
        ),
        (
            "int.todocenter.list",
            Method::Post,
            "/api/integration/todocenter/getOfsInfoList",
        ),
    ];

    for (id, method, path) in cases {
        let item = find(id).unwrap_or_else(|| panic!("缺少关键条目 {id}"));
        assert_eq!(item.method, *method, "{id} 方法");
        assert_eq!(item.path, *path, "{id} 路径");
    }

    // 管线与钻取数量（对照 tech-design §6 表格）。
    let role_list = find("sys.role.list").unwrap();
    assert_eq!(role_list.drills.len(), 4);
    assert!(matches!(role_list.pipeline, Pipeline::WeaTable(_)));
    assert_eq!(role_list.condition_item, Some("sys.role.cond"));

    let path_list = find("wf.path.list").unwrap();
    assert_eq!(path_list.fixed.len(), 2);
    assert_eq!(path_list.drills.len(), 19, "路径列表钻取 19 项");
    assert!(path_list
        .drills
        .iter()
        .any(|drill| drill.target == "wf.form.fields"));

    assert_eq!(find("wf.node.list").unwrap().drills.len(), 5);
    assert_eq!(find("cube.app.list").unwrap().drills.len(), 8);
    assert_eq!(find("cube.mode.list").unwrap().drills.len(), 12);
    assert_eq!(find("cube.form.list").unwrap().drills.len(), 4);

    assert!(matches!(
        find("cube.app.list").unwrap().pipeline,
        Pipeline::AppTree
    ));
    assert!(matches!(
        find("cube.mode.list").unwrap().pipeline,
        Pipeline::Rows("modeList")
    ));
    assert!(matches!(
        find("cube.form.list").unwrap().pipeline,
        Pipeline::Rows("formList")
    ));
    assert!(matches!(
        find("sys.org.tree").unwrap().pipeline,
        Pipeline::Rows("datas")
    ));
    for id in ["sys.role.tabs", "wf.form.tabs", "wf.node.addin.tabs"] {
        assert!(matches!(find(id).unwrap().pipeline, Pipeline::Tabs), "{id}");
    }
    for id in ["wf.path.tabs", "wf.path.xml", "wf.form.field.detail"] {
        assert!(
            matches!(find(id).unwrap().pipeline, Pipeline::Detail),
            "{id}"
        );
    }
    for id in ["wf.path.codeset", "wf.form.select.items"] {
        assert!(
            matches!(find(id).unwrap().pipeline, Pipeline::InlineTable),
            "{id}"
        );
    }
    assert_eq!(find("sys.role.cond").unwrap().condition_item, None);
    assert_eq!(find("wf.form.select.list").unwrap().condition_item, None);
    assert!(find("wf.form.tabs")
        .unwrap()
        .params
        .iter()
        .any(|spec| spec.key == "isBill" && spec.default == "1"));
    assert_eq!(
        find("wf.path.xml").unwrap().fixed.to_vec(),
        vec![("backstageReadOnly", "true")]
    );
    assert_eq!(
        find("wf.path.list").unwrap().fixed.to_vec(),
        vec![
            ("menuIds", "10001,10023,120"),
            ("menuPathIds", "10001,10023,120"),
        ]
    );
}
