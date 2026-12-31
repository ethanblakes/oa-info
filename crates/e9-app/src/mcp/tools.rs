//! MCP 工具 Schema 定义与调用分发。

use e9_core::config::Environment;
use e9_core::e10::{self, E10_CATALOG};
use e9_core::log as oa_log;
use e9_core::query::{
    all_items, business_data_scope_for_query, cube_overview, execute, find,
    get_cube_record_detail, get_ecode_file, get_ecode_sys_info, get_ecode_tree, get_mode_form_js,
    get_node_addin_actions, get_workflow_form_js, get_workflow_node_mode_info,
    get_workflow_request_detail, list_ecode_folders, resolve_workflow_id_by_name,
    workflow_overview, BusinessDataScope, Category, ExecuteRequest,
};
use e9_core::write_ops::{self, CustomActionParam};
use e9_core::{git, svn, E9Error};
use serde_json::{json, Value};

use super::guide::{
    build_api_guide, describe_query_item, describe_query_item_full, normalize_e9_node_id,
};
use super::registry::{ConnectionBackend, McpRegistry, RepoAuthKind};

pub(super) fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "e9_list_connections",
            "description": "查询当前 oa-info 桌面端所有有效的已登录 OA 环境与已挂载离线快照连接（返回 env_id、环境名称、系统类型、服务器地址、登录用户名、部门及归属客户）。不含任何密码或 Cookie。当需要确认有哪些环境可用或多环境操作时首先调用此工具。",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "e9_api_guide",
            "description": "获取 E9 只读查询接口的「场景速查手册」与「常见踩坑说明」。列出针对流程表结构、节点与附加操作 Action、流程/建模表单 JS、ecode 源码、角色权限、集成接口等常见问题的推荐最短调用路径，避免重复试错。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "topic": {
                        "type": "string",
                        "description": "可选。按主题筛选：workflow（流程/节点/Action）、form_js（表单 JS）、cube（建模）、ecode（ecode 源码）、system（角色权限）、integration（集成中心）。留空返回全部。"
                    }
                }
            }
        }),
        json!({
            "name": "e9_describe_query",
            "description": "查询某个具体 query_id 的详细说明：用途、HTTP 方法与路径、返回数据形态（pipeline_type：区分「真实数据列表」与「conditions_metadata 条件元数据」）、完整参数定义、可钻取的下游接口、调用示例及常见误用提醒。调用陌生接口前推荐先查此工具。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query_id": {
                        "type": "string",
                        "description": "必填。要查询说明的接口 ID（例如 wf.node.pre.addin、wf.form.fields、wf.path.list）。"
                    }
                },
                "required": ["query_id"]
            }
        }),
        json!({
            "name": "e9_list_queries",
            "description": "检索 oa-info 内置的只读查询接口目录（自动兼容 E9 与 E10：传 E10 的 env_id 或 system_kind=\"E10\" 时返回 E10 目录，否则返回 E9 全部 161 个接口）。支持按分类和关键词过滤。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": {
                        "type": "string",
                        "description": "可选。目标环境 ID 或名称；传入 E10 环境时自动返回 E10 查询目录。"
                    },
                    "system_kind": {
                        "type": "string",
                        "enum": ["E9", "E10"],
                        "description": "可选。显式指定 E9 或 E10 目录（未传 env_id 时生效，默认按当前连接自动识别）。"
                    },
                    "category": {
                        "type": "string",
                        "description": "可选。按分类过滤：E9 支持 system/workflow/cube/integration；E10 支持 system/auth/workflow/ebuilder/integration/ecode。"
                    },
                    "keyword": {
                        "type": "string",
                        "description": "可选。按接口 id、标题、路径或说明进行不区分大小写的关键词匹配，例如：\"节点\"、\"附加操作\"、\"字段\"、\"表单\"、\"角色\"、\"数据源\"。"
                    }
                }
            }
        }),
        json!({
            "name": "e9_query",
            "description": "调用任意只读查询接口（自动兼容 E9 与 E10：当目标环境为 E10 或 query_id 以 \"e10.\" 开头时自动走 E10 执行链路；先用 e9_list_queries 查看可用的 query_id 和参数说明）。\n常用示例：\n- E9 搜索流程路径：query_id=\"wf.path.list\", params={\"workflowName\":\"报销\"}\n- E9 查询流程节点列表：query_id=\"wf.node.list\", params={\"workflowId\":\"123\"}\n- E9 查询表单字段：query_id=\"wf.form.fields\", params={\"formId\":\"-130\",\"isBill\":\"1\"}\n- E10 流程搜索：query_id=\"e10.wf.search\", body={...}",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": {
                        "type": "string",
                        "description": "可选。目标环境 ID 或名称（见 e9_list_connections）。当只有一个已登录环境时可省略。"
                    },
                    "tenant": {
                        "type": "string",
                        "description": "可选（仅 E10）。目标租户的 tenant_key 或名称；传入后若当前不在该租户则自动免密切换。"
                    },
                    "query_id": {
                        "type": "string",
                        "description": "必填。要调用的查询接口 ID（见 e9_list_queries 返回的 id）。"
                    },
                    "params": {
                        "type": "object",
                        "description": "可选（E9）。请求参数键值对（例如 {\"workflowName\":\"请假\"} 或 {\"workflowId\":\"123\"}）。所有值将自动转为字符串。",
                        "additionalProperties": true
                    },
                    "body": {
                        "type": "object",
                        "description": "可选（E10）。POST 接口的 JSON 请求体。"
                    },
                    "page": {
                        "type": "integer",
                        "description": "可选（E9）。WeaTable 分页页码，从 1 开始，默认 1。"
                    },
                    "page_size": {
                        "type": "integer",
                        "description": "可选（E9）。每页条数，默认 50，最大 200。"
                    },
                    "include_raw": {
                        "type": "boolean",
                        "description": "可选（E9）。是否附带原始 JSON（部分条件/详情类接口默认返回 raw；表格类接口默认省略以节省上下文）。"
                    }
                },
                "required": ["query_id"]
            }
        }),
        json!({
            "name": "e9_workflow_overview",
            "description": "一键获取某个流程的系统全景信息（自动兼容 E9 与 E10）：流程基本信息、关联 formId、表单表结构（全部字段清单）、全部流程节点列表，以及每个节点挂载的附加操作清单。E9 支持直接传 workflow_id 或 workflow_name；E10 传 workflow_id（可选 tenant）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": {
                        "type": "string",
                        "description": "可选。目标环境 ID 或名称；只有一个已登录环境时可省略。"
                    },
                    "tenant": {
                        "type": "string",
                        "description": "可选（仅 E10）。目标租户的 tenant_key 或名称。"
                    },
                    "workflow_id": {
                        "type": "string",
                        "description": "流程 ID（workflowId）；E9 可与 workflow_name 二选一，E10 必填。"
                    },
                    "workflow_name": {
                        "type": "string",
                        "description": "可选（E9）。流程名称关键词（未传 workflow_id 时自动检索并定位唯一流程）。"
                    },
                    "include_node_actions": {
                        "type": "boolean",
                        "description": "可选。是否逐节点拉取附加操作清单，默认 true。"
                    }
                }
            }
        }),
        json!({
            "name": "e9_cube_overview",
            "description": "【建模全景·一步直达】一键聚合指定建模模块（Cube）的基本信息、关联 formId、主表与明细表全部字段结构、所有布局列表（含 layoutId，可直接传给 e9_get_mode_form_js 读 JS）以及页面扩展/自定义按钮清单，省去分步查询 4~5 个接口。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标 E9 环境 ID 或名称。" },
                    "mode_id": { "type": "string", "description": "必填。建模模块 ID（modeId）。" },
                    "app_id": { "type": "string", "description": "可选。所属建模应用 ID（appId），通常可省略。" }
                },
                "required": ["mode_id"]
            }
        }),
        json!({
            "name": "e9_get_workflow_form_js",
            "description": "获取流程指定节点表单模板的 JS 代码。若未传 form_id / layout_id，会自动调用 getModeInfo 获取；若设计器返回加密脚本，会自动调用 wfexceldesign/decode 解码为可读 JS。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标环境 ID 或名称。" },
                    "workflow_id": { "type": "string", "description": "必填。流程 ID。" },
                    "node_id": { "type": "string", "description": "必填。节点 ID。" },
                    "form_id": { "type": "string", "description": "可选。表单 ID（如 -130），留空自动探测。" },
                    "layout_id": { "type": "string", "description": "可选。模板布局 ID，留空自动探测。" },
                    "layout_type": { "type": "string", "description": "可选。模板类型（0=显示模板，1=打印模板，2=移动模板），默认 \"0\"。" },
                    "is_bill": { "type": "string", "description": "可选。是否单据，默认 \"1\"。" }
                },
                "required": ["workflow_id", "node_id"]
            }
        }),
        json!({
            "name": "e9_get_mode_form_js",
            "description": "获取建模表单指定布局模板（layoutid）的 JS 脚本，自动对 scriptstr 进行 Base64 解码返回可读 JavaScript。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标环境 ID 或名称。" },
                    "layout_id": { "type": "string", "description": "必填。建模表单布局模板 ID（layoutid），例如 195 / 199。" }
                },
                "required": ["layout_id"]
            }
        }),
        json!({
            "name": "e9_get_node_actions",
            "description": "精准查询某个流程节点挂载的「节点前附加操作（pre）」与「节点后附加操作（post）」真实清单（含 operateName、actionId、isUse/enabled、kind=action|field_assign），无冗余 conditioninfo 噪声。支持传入 node_id=\"-3\" 或 \"delete\" 查询流程「删除节点附加操作」（ispreoperator=0）。若需某个 Action 的 Java 类名与参数，再调用 e9_query(query_id=\"wf.node.action.form\", params={\"actionid\":\"<actionId>\",\"from\":\"wf\"})。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标环境 ID 或名称。" },
                    "workflow_id": { "type": "string", "description": "必填。流程 ID。" },
                    "node_id": { "type": "string", "description": "必填。节点 ID；传 \"-3\" 或 \"delete\" 表示流程删除节点附加操作。" },
                    "timing": {
                        "type": "string",
                        "enum": ["both", "pre", "post"],
                        "description": "可选。both=同时查前/后（默认），pre=仅节点前，post=仅节点后（删除节点 -3 固定为 post）。"
                    }
                },
                "required": ["workflow_id", "node_id"]
            }
        }),
        json!({
            "name": "e9_list_customers",
            "description": "查询用户在桌面端维护的「客户卡片」列表（客户名称、系统信息描述、二开 Java 代码 SVN 地址、Git 地址、备注）及其关联的全部 OA 环境（含在线状态）。支持按关键词模糊检索，或按 env_id（环境 ID/名称）反查该环境所属客户与代码仓地址。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "keyword": { "type": "string", "description": "可选。按客户名称/系统信息/SVN/Git/备注/关联环境名模糊搜索。" },
                    "env_id": { "type": "string", "description": "可选。按环境 ID 或环境名称反查所属客户及其 SVN/Git 代码仓地址。" }
                }
            }
        }),
        json!({
            "name": "e9_list_ecode",
            "description": "浏览泛微 e-code 开发平台的分类树、项目、文件夹与源码文件（自动兼容 E9 与 E10）。\n- E9 三级钻取：不传参数看根目录分类 → 传 type_id 展开分类 → 传 folder_id 展开源码文件；\n- E10 两级钻取：不传 parent_id 列出全部二开项目（支持 keyword 过滤）→ 传 parent_id 展开子文件夹与源码文件。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标环境 ID 或名称。" },
                    "tenant": { "type": "string", "description": "可选（仅 E10）。目标租户的 tenant_key 或名称。" },
                    "folder_id": { "type": "string", "description": "可选（E9）。项目文件夹 ID（来自 childFolder[].id）。" },
                    "type_id": { "type": "string", "description": "可选（E9）。分类 ID（来自 root_tree.typeList[].id 或子级 typeList[].id）。" },
                    "parent_id": { "type": "string", "description": "可选（E10）。项目 ID 或文件夹 ID，留空列出全部项目。" },
                    "keyword": { "type": "string", "description": "可选（E10）。按项目名称模糊搜索（仅 parent_id 为空时生效）。" }
                }
            }
        }),
        json!({
            "name": "e10_list_tenants",
            "description": "查询泛微 E10 当前账号可切换的全部租户列表（返回 tenant_key / tenant_name / employee_id / current 标识当前租户）。E10 多租户数据按会话隔离，查完租户后可用 e10_switch_tenant 切换，或在各工具中直接传 tenant 参数自动切换。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标 E10 环境 ID 或名称。" }
                }
            }
        }),
        json!({
            "name": "e10_switch_tenant",
            "description": "免密切换泛微 E10 当前会话到指定租户（支持传 tenant_key、租户名称或 employee_id）。切换后后续所有 E10 查询工具均自动作用于新租户。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标 E10 环境 ID 或名称。" },
                    "tenant": { "type": "string", "description": "必填。目标租户的 tenant_key（如 tvair0405c）、租户名称（如 三花智控）或 employee_id。" }
                },
                "required": ["tenant"]
            }
        }),
        json!({
            "name": "e10_list_form_layouts",
            "description": "列出泛微 E10 流程表单或建模表单的所有布局模板（返回 layoutMultiId、模板名称、PC/移动端、是否默认）。拿到 layoutMultiId 后可调用 e10_get_form_js 读取该布局的完整 JS 代码。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标 E10 环境 ID 或名称。" },
                    "tenant": { "type": "string", "description": "可选。目标租户的 tenant_key 或名称；传入后若当前不在该租户则自动免密切换。" },
                    "form_id": { "type": "string", "description": "必填。E10 表单 ID（可从 e9_workflow_overview / e10.wf.forms / e10.ebuilder.forms 获取）。" },
                    "workflow_id": { "type": "string", "description": "可选。关联的 E10 流程 ID（查流程表单布局时建议传入）。" },
                    "module": { "type": "string", "enum": ["workflow", "ebuildercard", "ebuilderform"], "description": "可选。默认 workflow。" }
                },
                "required": ["form_id"]
            }
        }),
        json!({
            "name": "e10_get_form_js",
            "description": "获取泛微 E10 表单指定布局模板（layout_multi_id）的完整前端 JS 与 CSS 源码（自动 URL 解码并解析 sourceCode.ecode，直接返回可读 JS 代码）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标 E10 环境 ID 或名称。" },
                    "tenant": { "type": "string", "description": "可选。目标租户的 tenant_key 或名称；传入后若当前不在该租户则自动免密切换。" },
                    "form_id": { "type": "string", "description": "必填。E10 表单 ID。" },
                    "layout_multi_id": { "type": "string", "description": "必填。布局模板 ID（从 e10_list_form_layouts 获取）。" },
                    "workflow_id": { "type": "string", "description": "可选。关联流程 ID。" },
                    "module": { "type": "string", "enum": ["workflow", "ebuildercard", "ebuilderform"], "description": "可选。默认 workflow。" }
                },
                "required": ["form_id", "layout_multi_id"]
            }
        }),
        json!({
            "name": "e10_get_form_fields",
            "description": "查询泛微 E10 流程表单或建模表单（ebuilderform）的表结构字段列表，已自动剥离前端渲染噪声。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标 E10 环境 ID 或名称。" },
                    "tenant": { "type": "string", "description": "可选。目标租户的 tenant_key 或名称；传入后若当前不在该租户则自动免密切换。" },
                    "form_id": { "type": "string", "description": "必填。E10 表单 ID（可从 e10.wf.forms / e10.ebuilder.forms / e9_workflow_overview 获取）。" },
                    "is_ebuilder": { "type": "boolean", "description": "可选。false=流程表单（默认），true=建模表单（ebuilderform）。" }
                },
                "required": ["form_id"]
            }
        }),
        json!({
            "name": "e9_get_ecode",
            "description": "根据文件 ID 读取单个 e-code 文件的完整源码内容与元信息（自动兼容 E9 与 E10）。文件 ID 可通过 e9_list_ecode 获取。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标环境 ID 或名称。" },
                    "tenant": { "type": "string", "description": "可选（仅 E10）。目标租户的 tenant_key 或名称。" },
                    "id": { "type": "string", "description": "必填。e-code 文件 ID。" }
                },
                "required": ["id"]
            }
        }),
        json!({
            "name": "e9_create_custom_action",
            "description": "【写入】在泛微 E9 集成中心注册一个新的自定义接口 Action（对应 getInterfaceRegisterCustomOperation）。注册前会自动校验唯一性；注册成功后可调用 e9_attach_node_action 将其挂载到流程节点。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标 E9 环境 ID 或名称。" },
                    "action_id": { "type": "string", "description": "必填。Action 唯一标识（如 DgfkRedFlushCheckAction）。" },
                    "action_name": { "type": "string", "description": "可选。Action 显示名称，默认与 action_id 相同。" },
                    "class_name": { "type": "string", "description": "必填。Java 实现类全限定名（如 com.sxebu.bip.action.DgfkRedFlushCheckAction）。" },
                    "params": {
                        "type": "array",
                        "description": "可选。自定义参数列表，每项为 {fieldname, fieldvalue, isdatasource?}。",
                        "items": {
                            "type": "object",
                            "properties": {
                                "fieldname": { "type": "string" },
                                "fieldvalue": { "type": "string" },
                                "isdatasource": { "type": "boolean" }
                            },
                            "required": ["fieldname"]
                        }
                    },
                    "workflow_id": { "type": "string", "description": "可选。关联流程 ID。" },
                    "node_id": { "type": "string", "description": "可选。关联节点 ID。" },
                    "timing": { "type": "string", "enum": ["pre", "post"], "description": "可选。默认 post（节点后）。" }
                },
                "required": ["action_id", "class_name"]
            }
        }),
        json!({
            "name": "e9_attach_node_action",
            "description": "【写入】将已注册的自定义 Action（或其他接口动作）挂载到指定泛微 E9 流程节点的前/后附加操作（对应 doAddAction）。支持传入 node_id=\"-3\" 或 \"delete\"（timing=\"post\"）挂载到流程「删除节点附加操作」。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标 E9 环境 ID 或名称。" },
                    "workflow_id": { "type": "string", "description": "必填。流程 ID。" },
                    "node_id": { "type": "string", "description": "必填。节点 ID；传 \"-3\" 或 \"delete\" 表示挂载到流程删除节点附加操作。" },
                    "action_id": { "type": "string", "description": "必填。已注册的 Action 标识（如 Dgfk01CheckAction）。" },
                    "action_name": { "type": "string", "description": "可选。挂载显示名，默认同 action_id。" },
                    "timing": { "type": "string", "enum": ["pre", "post"], "description": "可选。pre=节点前，post=节点后（默认 post；删除节点 -3 需为 post）。" },
                    "is_used": { "type": "boolean", "description": "可选。挂载后是否立即启用，默认 true。" },
                    "interface_type": { "type": "string", "description": "可选。接口类型：3=自定义接口(默认)、1=DML、2=WebService、4=ESB。" }
                },
                "required": ["workflow_id", "node_id", "action_id"]
            }
        }),
        json!({
            "name": "e9_toggle_node_action",
            "description": "【写入】启用或禁用泛微 E9 流程节点上已挂载的指定 Action（先读取该节点完整附加操作列表，仅修改目标项的启用状态再全量提交 editOperate，不影响其他附加操作）。支持传入 node_id=\"-3\" 或 \"delete\"（timing=\"post\"）启停流程「删除节点附加操作」。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标 E9 环境 ID 或名称。" },
                    "workflow_id": { "type": "string", "description": "必填。流程 ID。" },
                    "node_id": { "type": "string", "description": "必填。节点 ID。" },
                    "timing": { "type": "string", "enum": ["pre", "post"], "description": "必填。pre=节点前附加操作，post=节点后附加操作。" },
                    "target": { "type": "string", "description": "必填。要启用/禁用的目标 Action，支持传行 id（如 2_5422）、actionId（如 336）或 Action 名称。" },
                    "enable": { "type": "boolean", "description": "必填。false=禁用，true=启用。" }
                },
                "required": ["workflow_id", "node_id", "timing", "target", "enable"]
            }
        }),
        json!({
            "name": "e9_save_workflow_form_js",
            "description": "【写入】修改并保存泛微 E9 流程节点表单布局的前端 JS 代码（先加载完整布局/公式/字段权限，再通过服务端 AESencode 加密新脚本并调用 doSaveDesigner 保存，完整保留原布局单元格与样式）。建议修改前先调用 e9_get_workflow_form_js 备份原脚本。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标 E9 环境 ID 或名称。" },
                    "workflow_id": { "type": "string", "description": "必填。流程 ID。" },
                    "node_id": { "type": "string", "description": "必填。节点 ID。" },
                    "scripts": { "type": "string", "description": "必填。新的完整表单前端 JS 代码（通常以 <script>...</script> 包裹，或传空串清空）。" },
                    "form_id": { "type": "string", "description": "可选。表单 ID，留空自动探测。" },
                    "layout_id": { "type": "string", "description": "可选。模板布局 ID，留空自动探测。" },
                    "layout_type": { "type": "string", "description": "可选。模板类型：0=显示模板(默认)、1=打印模板、2=移动模板。" },
                    "is_bill": { "type": "string", "description": "可选。是否单据，默认 \"1\"。" }
                },
                "required": ["workflow_id", "node_id", "scripts"]
            }
        }),
        json!({
            "name": "e9_get_workflow_request_detail",
            "description": "【业务数据】查询泛微 E9 指定流程实例（requestid）的完整业务数据：主表字段值（自动关联中文标签与字段名）、所有明细表行数据，以及审批流转意见（loglist）。默认受业务数据权限保护：未在桌面端手动开启「流程监控与流程数据」免询问权限时，每次调用都会在桌面端弹出审批提示，仅用户同意后返回数据。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标 E9 环境 ID 或名称。" },
                    "request_id": { "type": "string", "description": "必填。流程请求 ID（requestid），可先通过 e9_query(query_id=\"wf.monitor.list\") 检索获取。" },
                    "include_details": { "type": "boolean", "description": "可选。是否同时拉取所有明细表行数据，默认 true。" },
                    "include_logs": { "type": "boolean", "description": "可选。是否同时拉取审批流转意见，默认 true。" },
                    "include_raw": { "type": "boolean", "description": "可选。是否附带原始 maindata JSON，默认 false。" }
                },
                "required": ["request_id"]
            }
        }),
        json!({
            "name": "e9_get_cube_record_detail",
            "description": "【业务数据】查询泛微 E9 建模台账单条记录（billid）的卡片详情数据：主表字段值（含中文标签与字段名）及明细表行数据。若未传 mode_id/form_id，可传入 custom_id 自动解析。默认受业务数据权限保护：未在桌面端手动开启「建模列表与详情数据」免询问权限时，每次调用都会弹出审批提示。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。目标 E9 环境 ID 或名称。" },
                    "bill_id": { "type": "string", "description": "必填。建模记录 ID（billid，即 cube.search.list 返回行的 id）。" },
                    "custom_id": { "type": "string", "description": "可选。建模查询列表 ID（customid）；若未传 mode_id/form_id，提供此项可自动解析。" },
                    "mode_id": { "type": "string", "description": "可选。建模模块 ID（modeId）。" },
                    "form_id": { "type": "string", "description": "可选。表单 ID（formId，如 -1190）。" },
                    "include_details": { "type": "boolean", "description": "可选。是否拉取明细表数据，默认 true。" },
                    "include_raw": { "type": "boolean", "description": "可选。是否附带原始 mainFields JSON，默认 false。" }
                },
                "required": ["bill_id"]
            }
        }),
        json!({
            "name": "e9_get_business_data_permissions",
            "description": "查询当前 oa-info 桌面端的「业务数据 AI 访问权限」开关状态（人员信息查询 / 流程监控与流程数据 / 建模列表与详情数据）。未开启免询问的分类在每次调用时均会弹窗请求用户单次许可。",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "e9_request_business_data_permission",
            "description": "向 oa-info 桌面端用户发起「开启某类业务数据免询问权限」的申请。AI 无法自行开启该权限：调用后桌面端将弹出醒目的客户许可提醒、免责声明与 5 秒倒计时，仅当用户完整阅读并等待 5 秒后点击确认才会开启。若只需偶尔查一次数据，建议直接调用查询接口走单次审批，无需申请常开。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scope": {
                        "type": "string",
                        "enum": ["hrm", "workflow_data", "cube_data"],
                        "description": "必填。要申请开启免询问的业务数据分类：hrm（人员信息查询）、workflow_data（流程监控与流程数据）、cube_data（建模列表与详情数据）。"
                    },
                    "reason": {
                        "type": "string",
                        "description": "必填。向用户说明需要访问该类业务数据的具体用途。"
                    }
                },
                "required": ["scope", "reason"]
            }
        }),
        json!({
            "name": "e9_repo_list",
            "description": "【统一代码仓·只读免检出】列出客户 Git 或 SVN 仓库的目录结构（Git 同时返回分支列表）。默认自动按客户卡片配置优先走 Git、无 Git 自动回退 SVN，也支持 backend 显式指定。未登录时自动弹窗认证并可保存到钥匙串。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "customer": { "type": "string", "description": "可选。客户名称或 ID。" },
                    "env_id": { "type": "string", "description": "可选。OA 环境 ID 或名称，自动反查关联客户卡片的 Git/SVN 地址。" },
                    "repo_url": { "type": "string", "description": "可选。直接指定 Git 或 SVN 仓库地址。" },
                    "backend": { "type": "string", "enum": ["auto", "git", "svn"], "description": "可选。仓库类型，默认 auto（优先 Git，无 Git 用 SVN）。" },
                    "subpath": { "type": "string", "description": "可选。仓库内相对子目录路径，留空列根目录。" },
                    "ref": { "type": "string", "description": "可选。Git 分支/Tag/commit，默认 HEAD（SVN 忽略）。" },
                    "recursive": { "type": "boolean", "description": "可选。是否递归列出子目录，默认 false。" },
                    "max_entries": { "type": "integer", "description": "可选。最多返回条数，默认 100，最大 500。" }
                }
            }
        }),
        json!({
            "name": "e9_repo_find_files",
            "description": "【统一代码仓·只读检索】按文件名、路径片段或 Java 类名（如 com.sxebu.bip.action.BipSyncAction 或简称）在客户 Git/SVN 仓库中检索文件路径。若只需读单个已知类名的源码，可直接调用 e9_repo_read_file 一步到位。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "keyword": { "type": "string", "description": "必填。文件名、路径片段或 Java 类名关键词。" },
                    "customer": { "type": "string", "description": "可选。客户名称或 ID。" },
                    "env_id": { "type": "string", "description": "可选。OA 环境 ID 或名称。" },
                    "repo_url": { "type": "string", "description": "可选。直接指定仓库地址。" },
                    "backend": { "type": "string", "enum": ["auto", "git", "svn"], "description": "可选。仓库类型，默认 auto。" },
                    "subpath": { "type": "string", "description": "可选。限定搜索的子目录前缀。" },
                    "ref": { "type": "string", "description": "可选。Git 分支/Tag/commit，默认 HEAD。" },
                    "max_results": { "type": "integer", "description": "可选。最多返回匹配路径数，默认 50，最大 200。" }
                },
                "required": ["keyword"]
            }
        }),
        json!({
            "name": "e9_repo_read_file",
            "description": "【统一代码仓·一步读源码】读取客户 Git/SVN 仓库中的指定源码文件（自动跳过二进制文件并附带行号）。支持直接传相对路径，或直接传 Java 类名/简称（如 BipSyncAction、Log4jInit）——内部自动搜索并在唯一命中时直接返回源码，把「找文件+读文件」2 步合为 1 步！",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file_path": { "type": "string", "description": "必填。仓库内相对路径，或直接传 Java 全限定类名/文件名（如 BipSyncAction、log4j.properties）。" },
                    "customer": { "type": "string", "description": "可选。客户名称或 ID。" },
                    "env_id": { "type": "string", "description": "可选。OA 环境 ID 或名称。" },
                    "repo_url": { "type": "string", "description": "可选。直接指定仓库地址。" },
                    "backend": { "type": "string", "enum": ["auto", "git", "svn"], "description": "可选。仓库类型，默认 auto。" },
                    "ref": { "type": "string", "description": "可选。Git 分支/Tag/commit 或 SVN revision，留空读 HEAD。" },
                    "start_line": { "type": "integer", "description": "可选。起始行号（1 起），默认 1。" },
                    "end_line": { "type": "integer", "description": "可选。结束行号（默认最多返回 300 行）。" }
                },
                "required": ["file_path"]
            }
        }),
        json!({
            "name": "e9_repo_log",
            "description": "【统一代码仓·提交历史与 Diff】查询客户 Git/SVN 仓库或指定文件的最近提交记录；传入 diff_ref（commit hash 或 SVN 修订号）时直接返回该次提交的代码 Diff。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "customer": { "type": "string", "description": "可选。客户名称或 ID。" },
                    "env_id": { "type": "string", "description": "可选。OA 环境 ID 或名称。" },
                    "repo_url": { "type": "string", "description": "可选。直接指定仓库地址。" },
                    "backend": { "type": "string", "enum": ["auto", "git", "svn"], "description": "可选。仓库类型，默认 auto。" },
                    "subpath": { "type": "string", "description": "可选。限定查询的文件或目录相对路径，留空查整个仓库。" },
                    "ref": { "type": "string", "description": "可选。Git 分支/Tag/commit，默认 HEAD。" },
                    "limit": { "type": "integer", "description": "可选。返回最近提交条数，默认 10，最大 50。" },
                    "include_changed_paths": { "type": "boolean", "description": "可选。是否包含变更文件列表，默认 true。" },
                    "diff_ref": { "type": "string", "description": "可选。指定 commit hash（Git）或修订号（SVN）直接返回该次提交的 Diff。" }
                }
            }
        }),
        json!({
            "name": "e9_log",
            "description": "【E9 二开/系统日志·一步查当天与历史】读取或搜索 E9 服务器 /log/ 或 /weaver/ 下的日志文件（仅支持在线 E9 管理员登录态，需在桌面端开启「E9 二开与系统日志读取权限」）。\n- 传 keyword 自动进入 search 模式（2MB 分块断点续传+增量缓存，按关键字返回命中行及上下文）；不传 keyword 默认 tail 模式（HTTP Range 秒读末尾 N 行）；mode=\"probe\" 仅探测文件信息。\n- 传 date（如 2026-12-30 / 261230 / 2023-05）时自动探测 _yyMMdd、_yyyyMMdd、.yyyy-MM-dd、.zip、.gz 历史归档并一步直接读取/搜索，自动 GBK/UTF-8 转码。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "env_id": { "type": "string", "description": "可选。在线 E9 环境 ID 或名称。" },
                    "path": { "type": "string", "description": "必填。日志基础路径或完整归档路径，如 /log/customlog/newbee/newbeelog 或 /log/customlog/customlog。" },
                    "mode": { "type": "string", "enum": ["auto", "tail", "search", "probe"], "description": "可选。auto（默认：传 keyword 走 search，否则走 tail）、tail、search、probe。" },
                    "date": { "type": "string", "description": "可选。历史日期（YYYY-MM-DD / YYYYMMDD / YYMMDD 如 261230 / YYYY-MM）；传入后自动定位该日归档文件并直接读取/搜索。" },
                    "keyword": { "type": "string", "description": "search 模式必填。搜索关键字（单号、requestid、异常类名等，不区分大小写）。" },
                    "lines": { "type": "integer", "description": "tail 模式可选。返回末尾行数，默认 200，最大 2000。" },
                    "max_kb": { "type": "integer", "description": "tail 模式可选。Range 拉取末尾上限（KB），默认 256，范围 4~2048。" },
                    "context_lines": { "type": "integer", "description": "search 模式可选。命中前后上下文行数，默认 3，最大 20。" },
                    "max_matches": { "type": "integer", "description": "search 模式可选。最多命中条数，默认 50，最大 200。" },
                    "from_tail": { "type": "boolean", "description": "search 模式可选。优先返回最新（末尾）命中，默认 true。" },
                    "max_download_mb": { "type": "integer", "description": "search 模式可选。最大缓存下载上限（MB），默认 64，最大 256。" }
                },
                "required": ["path"]
            }
        }),
    ]
}

pub(super) fn call_tool(name: &str, args: &Value, registry: &McpRegistry) -> (bool, String) {
    let env_id = args.get("env_id").and_then(Value::as_str);

    // 统一 E9/E10 对称工具自动路由（同时保留所有 e10_* 名称作为向后兼容别名）
    let is_e10_env = || {
        registry
            .resolve(env_id)
            .ok()
            .is_some_and(|c| c.system_kind.eq_ignore_ascii_case("E10"))
    };
    let effective_name = match name {
        "e9_list_queries"
            if args
                .get("system_kind")
                .and_then(Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case("E10"))
                || (args.get("system_kind").is_none() && is_e10_env()) =>
        {
            "e10_list_queries"
        }
        "e9_query"
            if args
                .get("query_id")
                .and_then(Value::as_str)
                .is_some_and(|q| q.trim().starts_with("e10."))
                || is_e10_env() =>
        {
            "e10_query"
        }
        "e9_workflow_overview" if is_e10_env() => "e10_workflow_overview",
        "e9_list_ecode" if is_e10_env() => "e10_list_ecode",
        "e9_get_ecode" if is_e10_env() => "e10_get_ecode",
        other => other,
    };

    let result: Result<Value, String> = match effective_name {
        "e9_api_guide" => {
            let topic = args
                .get("topic")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_lowercase())
                .unwrap_or_default();
            Ok(build_api_guide(&topic))
        }
        "e9_describe_query" => (|| {
            let query_id = args
                .get("query_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少必填参数 query_id".to_string())?;
            let item = find(query_id).ok_or_else(|| {
                format!("未知的 query_id「{query_id}」。请先调用 e9_list_queries 搜索可用接口。")
            })?;
            Ok(describe_query_item_full(item))
        })(),
        "e9_list_connections" => {
            let conns = registry.list_meta();
            let perms = registry.business_data_permissions();
            Ok(json!({
                "count": conns.len(),
                "connections": conns,
                "permissions": {
                    "mcp_write_enabled": registry.is_write_enabled(),
                    "mcp_log_read_enabled": registry.is_log_read_enabled(),
                    "business_data": {
                        "hrm": perms.hrm,
                        "workflow_data": perms.workflow_data,
                        "cube_data": perms.cube_data,
                    }
                }
            }))
        }
        "e9_list_queries" => {
            let cat_filter = args.get("category").and_then(Value::as_str).map(|s| s.to_lowercase());
            let kw = args
                .get("keyword")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_lowercase())
                .unwrap_or_default();
            let list: Vec<Value> = all_items()
                .iter()
                .filter(|item| {
                    if let Some(cf) = cat_filter.as_deref() {
                        if item.category.id() != cf {
                            return false;
                        }
                    }
                    if !kw.is_empty() {
                        let hay = format!(
                            "{} {} {} {} {}",
                            item.id,
                            item.title,
                            item.path,
                            item.note,
                            item.category.title()
                        )
                        .to_lowercase();
                        if !hay.contains(&kw) {
                            return false;
                        }
                    }
                    true
                })
                .map(describe_query_item)
                .collect();
            Ok(json!({
                "total": list.len(),
                "categories": Category::ALL.iter().map(|c| json!({"id": c.id(), "title": c.title()})).collect::<Vec<_>>(),
                "queries": list,
            }))
        }
        "e9_query" => (|| {
            let conn = registry.resolve(env_id)?;
            let query_id = args
                .get("query_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少必填参数 query_id".to_string())?;
            let item = find(query_id).ok_or_else(|| {
                format!("未知的 query_id「{query_id}」。请先调用 e9_list_queries 查询可用的接口 ID。")
            })?;
            let mut filters: Vec<(String, String)> = Vec::new();
            if let Some(obj) = args.get("params").and_then(Value::as_object) {
                for (k, v) in obj {
                    let s = match v {
                        Value::String(s) => s.clone(),
                        Value::Number(n) => n.to_string(),
                        Value::Bool(b) => b.to_string(),
                        Value::Null => String::new(),
                        other => other.to_string(),
                    };
                    filters.push((k.clone(), s));
                }
            }
            if let Some(scope) = business_data_scope_for_query(item.id) {
                let preview = if filters.is_empty() {
                    "（无筛选参数）".to_string()
                } else {
                    filters
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                registry.authorize_business_data_call(
                    scope,
                    "e9_query",
                    &conn.name,
                    &format!("{} ({})", item.title, item.id),
                    preview,
                )?;
            }
            let page = args.get("page").and_then(Value::as_u64).unwrap_or(1).max(1) as u32;
            let page_size = args
                .get("page_size")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .clamp(1, 200) as u32;
            let include_raw = args.get("include_raw").and_then(Value::as_bool);

            let outcome = match &conn.backend {
                ConnectionBackend::Offline(snap) => snap
                    .query_e9(item.id)
                    .map_err(|e| format!("查询失败：{e}"))?,
                ConnectionBackend::Live(_) => registry
                    .run_with_relogin(&conn, |client| {
                        let req = ExecuteRequest {
                            item,
                            filters: &filters,
                            page,
                            page_size: Some(page_size),
                            data_key: None,
                        };
                        execute(client, &req)
                    })
                    .map_err(|e| format!("查询失败：{e}"))?,
            };
            let rows_is_empty = outcome.rows.is_empty();
            let want_raw = include_raw.unwrap_or(rows_is_empty);

            let mut out = json!({
                "env": { "env_id": conn.env_id, "name": conn.name },
                "query_id": item.id,
                "title": item.title,
                "total": outcome.total,
                "page": outcome.page,
                "page_size": outcome.page_size,
                "columns": outcome.columns.iter().map(|c| json!({"key": c.key, "label": c.title})).collect::<Vec<_>>(),
                "rows": outcome.rows.iter().map(|r| json!({
                    "cells": r.cells,
                    "raw": r.raw,
                })).collect::<Vec<_>>(),
            });
            if !item.drills.is_empty() {
                out["drills"] = json!(item.drills.iter().map(|d| json!({
                    "label": d.label,
                    "target_query_id": d.target,
                    "params": d.params.iter().map(|(k, v)| json!({"param": k, "source": v})).collect::<Vec<_>>(),
                })).collect::<Vec<_>>());
            }
            if want_raw {
                out["raw"] = e10::clean_for_ai(&outcome.raw);
            }
            if item.id.starts_with("wf.node.") || item.id.starts_with("wf.form.") {
                out["enum_glossary"] = json!({
                    "nodetype": { "0": "创建", "1": "批准", "2": "提交", "3": "归档" },
                    "htmltype": {
                        "1": "单行文本", "2": "多行文本", "3": "浏览按钮",
                        "4": "Check框", "5": "选择框", "6": "附件上传",
                        "7": "特殊字段", "8": "公共选择框", "9": "位置"
                    },
                    "isUse": { "1": "启用", "0": "停用" }
                });
            }
            Ok(out)
        })(),
        "e9_workflow_overview" => (|| {
            let conn = registry.resolve(env_id)?;
            let wf_id_opt = args
                .get("workflow_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let wf_name_opt = args
                .get("workflow_name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let include_actions = args
                .get("include_node_actions")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            match &conn.backend {
                ConnectionBackend::Offline(snap) => {
                    let wf_id = wf_id_opt.ok_or_else(|| {
                        "离线快照查询流程概览需要提供 workflow_id".to_string()
                    })?;
                    snap.workflow_overview(wf_id)
                        .map_err(|e| format!("获取流程概览失败：{e}"))
                }
                ConnectionBackend::Live(_) => registry
                    .run_with_relogin(&conn, |client| {
                        let resolved_id = if let Some(id) = wf_id_opt {
                            id.to_string()
                        } else if let Some(name) = wf_name_opt {
                            resolve_workflow_id_by_name(client, name)?
                        } else {
                            return Err(E9Error::MissingParam(
                                "workflow_id 或 workflow_name".to_string(),
                            ));
                        };
                        workflow_overview(client, &resolved_id, include_actions)
                    })
                    .map_err(|e| format!("获取流程概览失败：{e}")),
            }
        })(),
        "e9_cube_overview" => (|| {
            let conn = registry.resolve(env_id)?;
            let mode_id = args
                .get("mode_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少必填参数 mode_id".to_string())?;
            let app_id = args.get("app_id").and_then(Value::as_str);
            registry
                .run_with_relogin(&conn, |client| cube_overview(client, mode_id, app_id))
                .map_err(|e| format!("获取建模模块全景失败：{e}"))
        })(),
        "e9_get_workflow_node_mode_info" => (|| {
            let conn = registry.resolve(env_id)?;
            let wf_id = args
                .get("workflow_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 workflow_id".to_string())?;
            let node_id = args
                .get("node_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 node_id".to_string())?;
            registry
                .run_with_relogin(&conn, |client| {
                    get_workflow_node_mode_info(client, wf_id, node_id)
                })
                .map_err(|e| format!("获取节点模板信息失败：{e}"))
        })(),
        "e9_get_workflow_form_js" => (|| {
            let conn = registry.resolve(env_id)?;
            let wf_id = args
                .get("workflow_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 workflow_id".to_string())?;
            let node_id = args
                .get("node_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 node_id".to_string())?;
            let form_id = args.get("form_id").and_then(Value::as_str);
            let layout_id = args.get("layout_id").and_then(Value::as_str);
            let layout_type = args
                .get("layout_type")
                .and_then(Value::as_str)
                .unwrap_or("0");
            let is_bill = args
                .get("is_bill")
                .and_then(Value::as_str)
                .unwrap_or("1");
            match &conn.backend {
                ConnectionBackend::Offline(snap) => snap
                    .workflow_form_js(wf_id, node_id)
                    .map_err(|e| format!("获取流程表单 JS 失败：{e}")),
                ConnectionBackend::Live(_) => registry
                    .run_with_relogin(&conn, |client| {
                        get_workflow_form_js(
                            client,
                            wf_id,
                            node_id,
                            form_id,
                            layout_id,
                            layout_type,
                            is_bill,
                        )
                    })
                    .map_err(|e| format!("获取流程表单 JS 失败：{e}")),
            }
        })(),
        "e9_get_mode_form_js" => (|| {
            let conn = registry.resolve(env_id)?;
            let layout_id = args
                .get("layout_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 layout_id".to_string())?;
            registry
                .run_with_relogin(&conn, |client| get_mode_form_js(client, layout_id))
                .map_err(|e| format!("获取建模表单 JS 失败：{e}"))
        })(),
        "e9_get_node_actions" => (|| {
            let conn = registry.resolve(env_id)?;
            let wf_id = args
                .get("workflow_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 workflow_id".to_string())?;
            let raw_node_id = args
                .get("node_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 node_id".to_string())?;
            let node_id = normalize_e9_node_id(raw_node_id);
            let timing = if node_id == "-3" {
                "post"
            } else {
                args.get("timing").and_then(Value::as_str).unwrap_or("both")
            };
            match timing {
                "pre" => registry
                    .run_with_relogin(&conn, |client| {
                        get_node_addin_actions(client, wf_id, node_id, true)
                    })
                    .map_err(|e| format!("获取节点前附加操作失败：{e}")),
                "post" => registry
                    .run_with_relogin(&conn, |client| {
                        get_node_addin_actions(client, wf_id, node_id, false)
                    })
                    .map_err(|e| format!("获取节点后附加操作失败：{e}")),
                _ => {
                    let pre = registry
                        .run_with_relogin(&conn, |client| {
                            get_node_addin_actions(client, wf_id, node_id, true)
                        })
                        .map_err(|e| format!("获取节点前附加操作失败：{e}"))?;
                    let post = registry
                        .run_with_relogin(&conn, |client| {
                            get_node_addin_actions(client, wf_id, node_id, false)
                        })
                        .map_err(|e| format!("获取节点后附加操作失败：{e}"))?;
                    Ok(json!({
                        "workflow_id": wf_id,
                        "node_id": node_id,
                        "pre_actions": pre,
                        "post_actions": post,
                    }))
                }
            }
        })(),
        "e9_list_customers" => {
            let kw = args
                .get("keyword")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_lowercase())
                .unwrap_or_default();
            let env_filter = args
                .get("env_id")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty());
            let all_envs = registry.list_environments();
            let items: Vec<Value> = registry
                .list_customers()
                .into_iter()
                .filter_map(|c| {
                    let linked_envs: Vec<&Environment> = all_envs
                        .iter()
                        .filter(|e| e.customer_id.as_deref() == Some(c.id.as_str()))
                        .collect();
                    if let Some(ref ef) = env_filter {
                        let matched_env = linked_envs.iter().any(|e| {
                            e.id.to_lowercase() == *ef || e.name.to_lowercase() == *ef
                        });
                        if !matched_env {
                            return None;
                        }
                    }
                    if !kw.is_empty() {
                        let env_names: String = linked_envs
                            .iter()
                            .map(|e| format!("{} {}", e.name, e.base_url))
                            .collect::<Vec<_>>()
                            .join(" ");
                        let hay = format!(
                            "{} {} {} {} {} {}",
                            c.name, c.system_info, c.svn_url, c.git_url, c.notes, env_names
                        )
                        .to_lowercase();
                        if !hay.contains(&kw) {
                            return None;
                        }
                    }
                    let mut connected_count = 0usize;
                    let env_json: Vec<Value> = linked_envs
                        .into_iter()
                        .map(|e| {
                            let connected = registry.is_connected(&e.id);
                            if connected {
                                connected_count += 1;
                            }
                            json!({
                                "env_id": e.id,
                                "name": e.name,
                                "system_kind": e.system_kind.as_str(),
                                "base_url": e.base_url,
                                "login_id": e.login_id,
                                "connected": connected,
                            })
                        })
                        .collect();
                    Some(json!({
                        "id": c.id,
                        "name": c.name,
                        "system_info": c.system_info,
                        "svn_url": c.svn_url,
                        "git_url": c.git_url,
                        "notes": c.notes,
                        "connected_count": connected_count,
                        "environments": env_json,
                    }))
                })
                .collect();
            Ok(json!({
                "count": items.len(),
                "customers": items,
            }))
        }
        "e9_list_ecode" => (|| {
            let conn = registry.resolve(env_id)?;
            let folder_id = args
                .get("folder_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let type_id = args
                .get("type_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if let ConnectionBackend::Offline(snap) = &conn.backend {
                return Ok(snap.list_ecode(folder_id));
            }
            if folder_id.is_empty() && type_id.is_empty() {
                let root_tree = registry
                    .run_with_relogin(&conn, |client| get_ecode_tree(client, "", ""))
                    .map_err(|e| format!("获取 ecode 根目录分类树失败：{e}"))?;
                let default_folders = if let ConnectionBackend::Live(ref client) = conn.backend {
                    list_ecode_folders(client).ok()
                } else {
                    None
                };
                let sys_info = if let ConnectionBackend::Live(ref client) = conn.backend {
                    get_ecode_sys_info(client).ok()
                } else {
                    None
                };
                Ok(json!({
                    "root_tree": root_tree,
                    "default_folders": default_folders,
                    "sys_info": sys_info,
                    "hint": "请从 root_tree.typeList 取 id 作为 type_id 再次调用 e9_list_ecode 展开分类；展开后从 childFolder 取 id 作为 folder_id 继续钻取即可拿到 childFile 源码文件列表。"
                }))
            } else {
                registry
                    .run_with_relogin(&conn, |client| get_ecode_tree(client, folder_id, type_id))
                    .map_err(|e| format!("获取 ecode 文件树失败：{e}"))
            }
        })(),
        "e10_list_queries" => {
            let cat = args
                .get("category")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_lowercase())
                .unwrap_or_default();
            let items: Vec<Value> = E10_CATALOG
                .iter()
                .filter(|e| cat.is_empty() || e.category == cat)
                .map(|e| {
                    json!({
                        "id": e.id,
                        "title": e.title,
                        "category": e.category,
                        "method": e.method,
                        "path": e.path,
                        "description": e.description,
                    })
                })
                .collect();
            Ok(json!({ "total": items.len(), "queries": items }))
        }
        "e10_list_tenants" => (|| {
            let conn = registry.resolve(env_id)?;
            if let ConnectionBackend::Offline(snap) = &conn.backend {
                let current = snap.manifest.tenant_key.as_ref().map(|tk| {
                    json!({
                        "tenant_key": tk,
                        "tenant_name": snap.manifest.tenant_name.clone().unwrap_or_default(),
                        "current": true,
                    })
                });
                return Ok(json!({
                    "env": { "env_id": conn.env_id, "name": conn.name, "system_kind": "E10", "mode": "offline_snapshot" },
                    "count": usize::from(current.is_some()),
                    "current_tenant": current,
                    "tenants": current.into_iter().collect::<Vec<_>>(),
                }));
            }
            let tenants = registry
                .run_with_relogin(&conn, e10::list_tenants)
                .map_err(|e| format!("获取 E10 租户列表失败：{e}"))?;
            registry.set_e10_tenants(&conn.env_id, tenants.clone());
            let current = tenants.iter().find(|t| t.current).cloned();
            Ok(json!({
                "env": { "env_id": conn.env_id, "name": conn.name, "system_kind": "E10" },
                "count": tenants.len(),
                "current_tenant": current,
                "tenants": tenants,
            }))
        })(),
        "e10_switch_tenant" => (|| {
            let conn = registry.resolve(env_id)?;
            let tenant = args
                .get("tenant")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少必填参数 tenant（请传入 tenant_key、租户名称或 employee_id）".to_string())?;
            let current = registry
                .run_e10_with_tenant(&conn, Some(tenant), |client| {
                    let list = e10::list_tenants(client)?;
                    Ok(list)
                })
                .map_err(|e| format!("切换 E10 租户失败：{e}"))?;
            registry.set_e10_tenants(&conn.env_id, current.clone());
            let active = current.iter().find(|t| t.current).cloned();
            Ok(json!({
                "env": { "env_id": conn.env_id, "name": conn.name, "system_kind": "E10" },
                "switched": true,
                "current_tenant": active,
                "tenants": current,
            }))
        })(),
        "e10_workflow_overview" => (|| {
            let conn = registry.resolve(env_id)?;
            let tenant = args.get("tenant").and_then(Value::as_str);
            let wf_id = args
                .get("workflow_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 workflow_id".to_string())?;
            let include_actions = args
                .get("include_node_actions")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            match &conn.backend {
                ConnectionBackend::Offline(snap) => snap
                    .workflow_overview(wf_id)
                    .map_err(|e| format!("获取 E10 流程概览失败：{e}")),
                ConnectionBackend::Live(_) => registry
                    .run_e10_with_tenant(&conn, tenant, |client| {
                        e10::workflow_overview(client, wf_id, include_actions)
                    })
                    .map_err(|e| format!("获取 E10 流程概览失败：{e}")),
            }
        })(),
        "e10_list_ecode" => (|| {
            let conn = registry.resolve(env_id)?;
            let tenant = args.get("tenant").and_then(Value::as_str);
            let parent_id = args.get("parent_id").and_then(Value::as_str);
            let keyword = args.get("keyword").and_then(Value::as_str).unwrap_or("");
            match &conn.backend {
                ConnectionBackend::Offline(snap) => Ok(snap.list_ecode(keyword)),
                ConnectionBackend::Live(_) => registry
                    .run_e10_with_tenant(&conn, tenant, |client| {
                        e10::list_ecode(client, parent_id, keyword)
                    })
                    .map_err(|e| format!("获取 E10 ecode 列表失败：{e}")),
            }
        })(),
        "e10_get_ecode" => (|| {
            let conn = registry.resolve(env_id)?;
            let tenant = args.get("tenant").and_then(Value::as_str);
            let id = args
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 id".to_string())?;
            match &conn.backend {
                ConnectionBackend::Offline(snap) => snap
                    .get_ecode_file(id)
                    .map_err(|e| format!("获取 E10 ecode 文件失败：{e}")),
                ConnectionBackend::Live(_) => registry
                    .run_e10_with_tenant(&conn, tenant, |client| e10::get_ecode_file(client, id))
                    .map_err(|e| format!("获取 E10 ecode 文件失败：{e}")),
            }
        })(),
        "e10_list_form_layouts" => (|| {
            let conn = registry.resolve(env_id)?;
            let tenant = args.get("tenant").and_then(Value::as_str);
            let form_id = args
                .get("form_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 form_id".to_string())?;
            let wf_id = args.get("workflow_id").and_then(Value::as_str);
            let module = args
                .get("module")
                .and_then(Value::as_str)
                .unwrap_or("workflow");
            match &conn.backend {
                ConnectionBackend::Offline(snap) => snap
                    .e10_form_layouts(wf_id, form_id)
                    .map_err(|e| format!("获取 E10 表单布局列表失败：{e}")),
                ConnectionBackend::Live(_) => registry
                    .run_e10_with_tenant(&conn, tenant, |client| {
                        e10::list_form_layouts(client, form_id, wf_id, module)
                    })
                    .map_err(|e| format!("获取 E10 表单布局列表失败：{e}")),
            }
        })(),
        "e10_get_form_js" => (|| {
            let conn = registry.resolve(env_id)?;
            let tenant = args.get("tenant").and_then(Value::as_str);
            let form_id = args
                .get("form_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 form_id".to_string())?;
            let layout_multi_id = args
                .get("layout_multi_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 layout_multi_id".to_string())?;
            let wf_id = args.get("workflow_id").and_then(Value::as_str);
            let module = args
                .get("module")
                .and_then(Value::as_str)
                .unwrap_or("workflow");
            match &conn.backend {
                ConnectionBackend::Offline(snap) => snap
                    .workflow_form_js(wf_id.unwrap_or(""), layout_multi_id)
                    .map_err(|e| format!("获取 E10 表单 JS 失败：{e}")),
                ConnectionBackend::Live(_) => registry
                    .run_e10_with_tenant(&conn, tenant, |client| {
                        e10::get_form_layout_js(client, form_id, layout_multi_id, wf_id, module)
                    })
                    .map_err(|e| format!("获取 E10 表单 JS 失败：{e}")),
            }
        })(),
        "e10_get_form_fields" => (|| {
            let conn = registry.resolve(env_id)?;
            let tenant = args.get("tenant").and_then(Value::as_str);
            let form_id = args
                .get("form_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 form_id".to_string())?;
            let is_ebuilder = args
                .get("is_ebuilder")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match &conn.backend {
                ConnectionBackend::Offline(snap) => snap
                    .e10_form_fields(form_id)
                    .map_err(|e| format!("获取 E10 表单字段失败：{e}")),
                ConnectionBackend::Live(_) => registry
                    .run_e10_with_tenant(&conn, tenant, |client| {
                        e10::get_form_fields(client, form_id, is_ebuilder)
                    })
                    .map_err(|e| format!("获取 E10 表单字段失败：{e}")),
            }
        })(),
        "e10_query" => (|| {
            let conn = registry.resolve(env_id)?;
            let tenant = args.get("tenant").and_then(Value::as_str);
            let query_id = args
                .get("query_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少必填参数 query_id".to_string())?;
            let ep = e10::find_endpoint(query_id)
                .ok_or_else(|| format!("未知的 E10 query_id「{query_id}」。请先调用 e10_list_queries。"))?;
            let raw = if let ConnectionBackend::Offline(snap) = &conn.backend {
                snap.query_e10(ep.id)
                    .map_err(|e| format!("E10 查询失败：{e}"))?
            } else if let Some(params_obj) = args.get("params").and_then(Value::as_object) {
                let filters: Vec<(String, String)> = params_obj
                    .iter()
                    .map(|(k, v)| {
                        let s = match v {
                            Value::String(s) => s.clone(),
                            Value::Number(n) => n.to_string(),
                            Value::Bool(b) => b.to_string(),
                            Value::Null => String::new(),
                            other => other.to_string(),
                        };
                        (k.clone(), s)
                    })
                    .collect();
                registry
                    .run_e10_with_tenant(&conn, tenant, |client| {
                        e10::execute_with_params(client, ep, &filters)
                    })
                    .map_err(|e| format!("E10 查询失败：{e}"))?
            } else if !ep.params.is_empty() && args.get("body").is_none() {
                registry
                    .run_e10_with_tenant(&conn, tenant, |client| {
                        e10::execute_with_params(client, ep, &[])
                    })
                    .map_err(|e| format!("E10 查询失败：{e}"))?
            } else {
                let body = args.get("body");
                registry
                    .run_e10_with_tenant(&conn, tenant, |client| {
                        e10::execute_endpoint(client, ep, body)
                    })
                    .map_err(|e| format!("E10 查询失败：{e}"))?
            };
            let current_tenant = registry.current_e10_tenant(&conn.env_id);
            let mut out = json!({
                "env": {
                    "env_id": conn.env_id,
                    "name": conn.name,
                    "system_kind": "E10",
                    "current_tenant": current_tenant,
                },
                "query_id": ep.id,
                "title": ep.title,
                "description": ep.description,
            });
            if let Some((cols, rows)) = e10::extract_table(&raw) {
                out["columns"] = json!(cols.iter().map(|c| json!({"key": c.key, "label": c.title})).collect::<Vec<_>>());
                out["total"] = json!(rows.len());
                out["rows"] = json!(rows.iter().map(|r| json!({"cells": r.cells, "raw": r.raw})).collect::<Vec<_>>());
            } else {
                out["data"] = e10::clean_for_ai(&raw);
            }
            Ok(out)
        })(),
        "e9_get_ecode" => (|| {
            let conn = registry.resolve(env_id)?;
            let id = args
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 id".to_string())?;
            match &conn.backend {
                ConnectionBackend::Offline(snap) => snap
                    .get_ecode_file(id)
                    .map_err(|e| format!("获取 ecode 文件失败：{e}")),
                ConnectionBackend::Live(_) => registry
                    .run_with_relogin(&conn, |client| get_ecode_file(client, id))
                    .map_err(|e| format!("获取 ecode 文件失败：{e}")),
            }
        })(),
        "e9_create_custom_action" => (|| {
            registry.ensure_write_allowed()?;
            let conn = registry.resolve(env_id)?;
            let action_id = args
                .get("action_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 action_id".to_string())?;
            let action_name = args
                .get("action_name")
                .and_then(Value::as_str)
                .unwrap_or(action_id);
            let class_name = args
                .get("class_name")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 class_name".to_string())?;
            let params: Vec<CustomActionParam> = args
                .get("params")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let wf_id = args.get("workflow_id").and_then(Value::as_str);
            let node_id = args.get("node_id").and_then(Value::as_str);
            let is_pre = args.get("timing").and_then(Value::as_str) == Some("pre");
            tracing::info!(env_id = %conn.env_id, action_id, class_name, "MCP 执行注册自定义 Action");
            registry
                .run_with_relogin(&conn, |client| {
                    write_ops::create_custom_action(
                        client,
                        action_id,
                        action_name,
                        class_name,
                        &params,
                        wf_id,
                        node_id,
                        is_pre,
                    )
                })
                .map_err(|e| format!("注册自定义 Action 失败：{e}"))
        })(),
        "e9_attach_node_action" => (|| {
            registry.ensure_write_allowed()?;
            let conn = registry.resolve(env_id)?;
            let wf_id = args
                .get("workflow_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 workflow_id".to_string())?;
            let raw_node_id = args
                .get("node_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 node_id".to_string())?;
            let node_id = normalize_e9_node_id(raw_node_id);
            let action_id = args
                .get("action_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 action_id".to_string())?;
            let action_name = args.get("action_name").and_then(Value::as_str);
            let is_pre = if node_id == "-3" {
                false
            } else {
                args.get("timing").and_then(Value::as_str) == Some("pre")
            };
            let is_used = args.get("is_used").and_then(Value::as_bool).unwrap_or(true);
            let iface_type = args.get("interface_type").and_then(Value::as_str);
            tracing::info!(env_id = %conn.env_id, wf_id, node_id, action_id, is_pre, "MCP 执行挂载节点 Action");
            registry
                .run_with_relogin(&conn, |client| {
                    write_ops::attach_node_action(
                        client,
                        wf_id,
                        node_id,
                        action_id,
                        action_name,
                        is_pre,
                        is_used,
                        iface_type,
                    )
                })
                .map_err(|e| format!("挂载节点 Action 失败：{e}"))
        })(),
        "e9_toggle_node_action" => (|| {
            registry.ensure_write_allowed()?;
            let conn = registry.resolve(env_id)?;
            let wf_id = args
                .get("workflow_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 workflow_id".to_string())?;
            let raw_node_id = args
                .get("node_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 node_id".to_string())?;
            let node_id = normalize_e9_node_id(raw_node_id);
            let is_pre = if node_id == "-3" {
                false
            } else {
                match args.get("timing").and_then(Value::as_str) {
                    Some("pre") => true,
                    Some("post") => false,
                    _ => return Err("缺少必填参数 timing（请传 \"pre\" 或 \"post\"）".to_string()),
                }
            };
            let target = args
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 target".to_string())?;
            let enable = args
                .get("enable")
                .and_then(Value::as_bool)
                .ok_or_else(|| "缺少必填参数 enable（true/false）".to_string())?;
            tracing::info!(env_id = %conn.env_id, wf_id, node_id, target, enable, "MCP 执行启停节点 Action");
            registry
                .run_with_relogin(&conn, |client| {
                    write_ops::toggle_node_action(client, wf_id, node_id, is_pre, target, enable)
                })
                .map_err(|e| format!("更新节点 Action 启用状态失败：{e}"))
        })(),
        "e9_save_workflow_form_js" => (|| {
            registry.ensure_write_allowed()?;
            let conn = registry.resolve(env_id)?;
            let wf_id = args
                .get("workflow_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 workflow_id".to_string())?;
            let node_id = args
                .get("node_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 node_id".to_string())?;
            let scripts = args
                .get("scripts")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 scripts".to_string())?;
            let form_id = args.get("form_id").and_then(Value::as_str);
            let layout_id = args.get("layout_id").and_then(Value::as_str);
            let layout_type = args
                .get("layout_type")
                .and_then(Value::as_str)
                .unwrap_or("0");
            let is_bill = args
                .get("is_bill")
                .and_then(Value::as_str)
                .unwrap_or("1");
            tracing::info!(env_id = %conn.env_id, wf_id, node_id, len = scripts.len(), "MCP 执行保存流程节点布局 JS");
            registry
                .run_with_relogin(&conn, |client| {
                    write_ops::save_workflow_form_js(
                        client,
                        wf_id,
                        node_id,
                        scripts,
                        form_id,
                        layout_id,
                        layout_type,
                        is_bill,
                    )
                })
                .map_err(|e| format!("保存流程节点布局 JS 失败：{e}"))
        })(),
        "e9_get_workflow_request_detail" => (|| {
            let conn = registry.resolve(env_id)?;
            let request_id = args
                .get("request_id")
                .and_then(|v| {
                    v.as_str()
                        .map(ToString::to_string)
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                })
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少必填参数 request_id".to_string())?;
            let include_details = args
                .get("include_details")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let include_logs = args
                .get("include_logs")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let include_raw = args
                .get("include_raw")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            registry.authorize_business_data_call(
                BusinessDataScope::WorkflowData,
                "e9_get_workflow_request_detail",
                &conn.name,
                "流程实例详情数据查询",
                format!(
                    "request_id={request_id}, include_details={include_details}, include_logs={include_logs}"
                ),
            )?;
            registry
                .run_with_relogin(&conn, |client| {
                    get_workflow_request_detail(
                        client,
                        &request_id,
                        include_details,
                        include_logs,
                        include_raw,
                    )
                })
                .map_err(|e| format!("获取流程详情数据失败：{e}"))
        })(),
        "e9_get_cube_record_detail" => (|| {
            let conn = registry.resolve(env_id)?;
            let bill_id = args
                .get("bill_id")
                .and_then(|v| {
                    v.as_str()
                        .map(ToString::to_string)
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                })
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少必填参数 bill_id".to_string())?;
            let custom_id = args.get("custom_id").and_then(|v| {
                v.as_str()
                    .map(ToString::to_string)
                    .or_else(|| v.as_i64().map(|n| n.to_string()))
            });
            let mode_id = args.get("mode_id").and_then(|v| {
                v.as_str()
                    .map(ToString::to_string)
                    .or_else(|| v.as_i64().map(|n| n.to_string()))
            });
            let form_id = args.get("form_id").and_then(|v| {
                v.as_str()
                    .map(ToString::to_string)
                    .or_else(|| v.as_i64().map(|n| n.to_string()))
            });
            let include_details = args
                .get("include_details")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let include_raw = args
                .get("include_raw")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            registry.authorize_business_data_call(
                BusinessDataScope::CubeData,
                "e9_get_cube_record_detail",
                &conn.name,
                "建模卡片详情数据查询",
                format!(
                    "bill_id={bill_id}, custom_id={}, mode_id={}, form_id={}",
                    custom_id.as_deref().unwrap_or(""),
                    mode_id.as_deref().unwrap_or(""),
                    form_id.as_deref().unwrap_or("")
                ),
            )?;
            registry
                .run_with_relogin(&conn, |client| {
                    get_cube_record_detail(
                        client,
                        mode_id.as_deref(),
                        form_id.as_deref(),
                        &bill_id,
                        custom_id.as_deref(),
                        include_details,
                        include_raw,
                    )
                })
                .map_err(|e| format!("获取建模详情数据失败：{e}"))
        })(),
        "e9_get_business_data_permissions" => {
            let perms = registry.business_data_permissions();
            let scopes: Vec<Value> = BusinessDataScope::ALL
                .iter()
                .map(|s| {
                    let enabled = perms.is_enabled(*s);
                    json!({
                        "scope": s.id(),
                        "title": s.title(),
                        "description": s.description(),
                        "direct_access_enabled": enabled,
                        "mode": if enabled { "direct_allowed" } else { "ask_every_time" },
                    })
                })
                .collect();
            Ok(json!({
                "scopes": scopes,
                "note": "direct_access_enabled=false 表示未开启免询问，每次调用对应业务数据接口均需桌面端用户单次确认；AI 不可绕过权限控制。",
            }))
        }
        "e9_request_business_data_permission" => (|| {
            let scope_raw = args
                .get("scope")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 scope（hrm / workflow_data / cube_data）".to_string())?;
            let scope = BusinessDataScope::from_id(scope_raw).ok_or_else(|| {
                format!("未知的 scope「{scope_raw}」，仅支持 hrm / workflow_data / cube_data")
            })?;
            let reason = args
                .get("reason")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少必填参数 reason（请说明访问业务数据的用途）".to_string())?
                .to_string();
            let approved = registry.request_enable_business_data_scope(scope, reason)?;
            if approved {
                Ok(json!({
                    "scope": scope.id(),
                    "title": scope.title(),
                    "direct_access_enabled": true,
                    "message": format!("用户已阅读免责声明并通过 5 秒确认，现已开启「{}」免询问访问权限。", scope.title()),
                }))
            } else {
                Err(format!(
                    "用户已拒绝开启「{}」免询问权限。您仍可在必要时直接调用对应查询接口，每次调用将由用户逐次确认。",
                    scope.title()
                ))
            }
        })(),
        "e9_svn_list" => (|| {
            let (ckey, cname, url) = registry.resolve_svn_target(args)?;
            let subpath = args.get("subpath").and_then(Value::as_str).unwrap_or("");
            let recursive = args.get("recursive").and_then(Value::as_bool).unwrap_or(false);
            let max_entries = args
                .get("max_entries")
                .and_then(Value::as_u64)
                .unwrap_or(100) as usize;
            let mut val = registry.run_svn_with_auth(&ckey, &cname, &url, |creds| {
                svn::svn_list(&url, subpath, recursive, max_entries, creds)
            })?;
            val["customer"] = Value::String(cname);
            Ok(val)
        })(),
        "e9_svn_find_files" => (|| {
            let (ckey, cname, url) = registry.resolve_svn_target(args)?;
            let keyword = args
                .get("keyword")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 keyword".to_string())?;
            let subpath = args.get("subpath").and_then(Value::as_str).unwrap_or("");
            let max_results = args
                .get("max_results")
                .and_then(Value::as_u64)
                .unwrap_or(50) as usize;
            let mut val = registry.run_svn_with_auth(&ckey, &cname, &url, |creds| {
                svn::svn_find_files(&url, keyword, subpath, max_results, creds)
            })?;
            val["customer"] = Value::String(cname);
            Ok(val)
        })(),
        "e9_svn_read_file" => (|| {
            let (ckey, cname, url) = registry.resolve_svn_target(args)?;
            let file_path = args
                .get("file_path")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 file_path".to_string())?;
            let revision = args.get("revision").and_then(Value::as_str);
            let start_line = args
                .get("start_line")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let end_line = args
                .get("end_line")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let mut val = registry.run_svn_with_auth(&ckey, &cname, &url, |creds| {
                svn::svn_read_file(&url, file_path, revision, start_line, end_line, creds)
            })?;
            val["customer"] = Value::String(cname);
            Ok(val)
        })(),
        "e9_svn_log" => (|| {
            let (ckey, cname, url) = registry.resolve_svn_target(args)?;
            let subpath = args.get("subpath").and_then(Value::as_str).unwrap_or("");
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
            let include_changed_paths = args
                .get("include_changed_paths")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let diff_revision = args.get("diff_revision").and_then(Value::as_str);
            let mut val = registry.run_svn_with_auth(&ckey, &cname, &url, |creds| {
                svn::svn_log(
                    &url,
                    subpath,
                    limit,
                    include_changed_paths,
                    diff_revision,
                    creds,
                )
            })?;
            val["customer"] = Value::String(cname);
            Ok(val)
        })(),
        "e9_git_list" => (|| {
            let (ckey, cname, url) = registry.resolve_git_target(args)?;
            let subpath = args.get("subpath").and_then(Value::as_str).unwrap_or("");
            let git_ref = args.get("ref").and_then(Value::as_str);
            let recursive = args.get("recursive").and_then(Value::as_bool).unwrap_or(false);
            let max_entries = args
                .get("max_entries")
                .and_then(Value::as_u64)
                .unwrap_or(100) as usize;
            let mut val = registry.run_git_with_auth(&ckey, &cname, &url, |creds| {
                git::git_list(&url, subpath, git_ref, recursive, max_entries, creds)
            })?;
            val["customer"] = Value::String(cname);
            Ok(val)
        })(),
        "e9_git_find_files" => (|| {
            let (ckey, cname, url) = registry.resolve_git_target(args)?;
            let keyword = args
                .get("keyword")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 keyword".to_string())?;
            let subpath = args.get("subpath").and_then(Value::as_str).unwrap_or("");
            let git_ref = args.get("ref").and_then(Value::as_str);
            let max_results = args
                .get("max_results")
                .and_then(Value::as_u64)
                .unwrap_or(50) as usize;
            let mut val = registry.run_git_with_auth(&ckey, &cname, &url, |creds| {
                git::git_find_files(&url, keyword, subpath, git_ref, max_results, creds)
            })?;
            val["customer"] = Value::String(cname);
            Ok(val)
        })(),
        "e9_git_read_file" => (|| {
            let (ckey, cname, url) = registry.resolve_git_target(args)?;
            let file_path = args
                .get("file_path")
                .and_then(Value::as_str)
                .ok_or_else(|| "缺少必填参数 file_path".to_string())?;
            let git_ref = args.get("ref").and_then(Value::as_str);
            let start_line = args
                .get("start_line")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let end_line = args
                .get("end_line")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let mut val = registry.run_git_with_auth(&ckey, &cname, &url, |creds| {
                git::git_read_file(&url, file_path, git_ref, start_line, end_line, creds)
            })?;
            val["customer"] = Value::String(cname);
            Ok(val)
        })(),
        "e9_git_log" => (|| {
            let (ckey, cname, url) = registry.resolve_git_target(args)?;
            let subpath = args.get("subpath").and_then(Value::as_str).unwrap_or("");
            let git_ref = args.get("ref").and_then(Value::as_str);
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
            let include_changed_paths = args
                .get("include_changed_paths")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let diff_commit = args.get("diff_commit").and_then(Value::as_str);
            let mut val = registry.run_git_with_auth(&ckey, &cname, &url, |creds| {
                git::git_log(
                    &url,
                    subpath,
                    git_ref,
                    limit,
                    include_changed_paths,
                    diff_commit,
                    creds,
                )
            })?;
            val["customer"] = Value::String(cname);
            Ok(val)
        })(),
        "e9_repo_list" => (|| {
            let (kind, ckey, cname, url) = registry.resolve_repo_target(args)?;
            let subpath = args.get("subpath").and_then(Value::as_str).unwrap_or("");
            let recursive = args
                .get("recursive")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let max_entries = args
                .get("max_entries")
                .and_then(Value::as_u64)
                .unwrap_or(100) as usize;
            let mut val = match kind {
                RepoAuthKind::Git => {
                    let git_ref = args.get("ref").and_then(Value::as_str);
                    registry.run_git_with_auth(&ckey, &cname, &url, |creds| {
                        git::git_list(&url, subpath, git_ref, recursive, max_entries, creds)
                    })?
                }
                RepoAuthKind::Svn => registry.run_svn_with_auth(&ckey, &cname, &url, |creds| {
                    svn::svn_list(&url, subpath, recursive, max_entries, creds)
                })?,
            };
            val["backend"] = Value::String(match kind {
                RepoAuthKind::Git => "git".to_string(),
                RepoAuthKind::Svn => "svn".to_string(),
            });
            val["customer"] = Value::String(cname);
            Ok(val)
        })(),
        "e9_repo_find_files" => (|| {
            let (kind, ckey, cname, url) = registry.resolve_repo_target(args)?;
            let keyword = args
                .get("keyword")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少必填参数 keyword".to_string())?;
            let subpath = args.get("subpath").and_then(Value::as_str).unwrap_or("");
            let max_results = args
                .get("max_results")
                .and_then(Value::as_u64)
                .unwrap_or(50) as usize;
            let mut val = match kind {
                RepoAuthKind::Git => {
                    let git_ref = args.get("ref").and_then(Value::as_str);
                    registry.run_git_with_auth(&ckey, &cname, &url, |creds| {
                        git::git_find_files(&url, subpath, keyword, git_ref, max_results, creds)
                    })?
                }
                RepoAuthKind::Svn => registry.run_svn_with_auth(&ckey, &cname, &url, |creds| {
                    svn::svn_find_files(&url, subpath, keyword, max_results, creds)
                })?,
            };
            val["backend"] = Value::String(match kind {
                RepoAuthKind::Git => "git".to_string(),
                RepoAuthKind::Svn => "svn".to_string(),
            });
            val["customer"] = Value::String(cname);
            Ok(val)
        })(),
        "e9_repo_read_file" => (|| {
            let (kind, ckey, cname, url) = registry.resolve_repo_target(args)?;
            let raw_path = args
                .get("file_path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少必填参数 file_path".to_string())?;
            let ref_or_rev = args
                .get("ref")
                .or_else(|| args.get("revision"))
                .and_then(Value::as_str);
            let start_line = args.get("start_line").and_then(Value::as_u64).map(|v| v as usize);
            let end_line = args.get("end_line").and_then(Value::as_u64).map(|v| v as usize);

            // 若传入的是类名或无斜杠短名，或直接读取失败，自动先搜文件；唯一命中直接读源码
            let looks_like_query = !raw_path.contains('/') && !raw_path.contains('\\');
            let read_one = |target_path: &str| -> Result<Value, String> {
                match kind {
                    RepoAuthKind::Git => registry.run_git_with_auth(&ckey, &cname, &url, |creds| {
                        git::git_read_file(&url, target_path, ref_or_rev, start_line, end_line, creds)
                    }),
                    RepoAuthKind::Svn => registry.run_svn_with_auth(&ckey, &cname, &url, |creds| {
                        svn::svn_read_file(&url, target_path, ref_or_rev, start_line, end_line, creds)
                    }),
                }
            };

            let mut val = if !looks_like_query {
                match read_one(raw_path) {
                    Ok(v) => v,
                    Err(direct_err) => {
                        // 直接读取失败时自动回退按文件名检索一次
                        let found = match kind {
                            RepoAuthKind::Git => registry.run_git_with_auth(&ckey, &cname, &url, |creds| {
                                git::git_find_files(&url, "", raw_path, ref_or_rev, 10, creds)
                            })?,
                            RepoAuthKind::Svn => registry.run_svn_with_auth(&ckey, &cname, &url, |creds| {
                                svn::svn_find_files(&url, "", raw_path, 10, creds)
                            })?,
                        };
                        let matches: Vec<String> = found
                            .get("matches")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(Value::as_str)
                                    .map(|s| s.to_string())
                                    .collect()
                            })
                            .unwrap_or_default();
                        if matches.len() == 1 {
                            let mut v = read_one(&matches[0])?;
                            v["resolved_path"] = Value::String(matches[0].clone());
                            v
                        } else if matches.len() > 1 {
                            json!({
                                "matched_multiple": true,
                                "query": raw_path,
                                "matches": matches,
                                "hint": "命中多个文件，请从 matches 中选择精确路径再次调用 e9_repo_read_file。"
                            })
                        } else {
                            return Err(direct_err);
                        }
                    }
                }
            } else {
                let found = match kind {
                    RepoAuthKind::Git => registry.run_git_with_auth(&ckey, &cname, &url, |creds| {
                        git::git_find_files(&url, "", raw_path, ref_or_rev, 10, creds)
                    })?,
                    RepoAuthKind::Svn => registry.run_svn_with_auth(&ckey, &cname, &url, |creds| {
                        svn::svn_find_files(&url, "", raw_path, 10, creds)
                    })?,
                };
                let matches: Vec<String> = found
                    .get("matches")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                if matches.len() == 1 {
                    let mut v = read_one(&matches[0])?;
                    v["resolved_path"] = Value::String(matches[0].clone());
                    v
                } else if matches.len() > 1 {
                    json!({
                        "matched_multiple": true,
                        "query": raw_path,
                        "matches": matches,
                        "hint": "命中多个文件，请从 matches 中选择精确路径再次调用 e9_repo_read_file。"
                    })
                } else {
                    read_one(raw_path)?
                }
            };

            val["backend"] = Value::String(match kind {
                RepoAuthKind::Git => "git".to_string(),
                RepoAuthKind::Svn => "svn".to_string(),
            });
            val["customer"] = Value::String(cname);
            Ok(val)
        })(),
        "e9_repo_log" => (|| {
            let (kind, ckey, cname, url) = registry.resolve_repo_target(args)?;
            let subpath = args.get("subpath").and_then(Value::as_str).unwrap_or("");
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
            let include_changed_paths = args
                .get("include_changed_paths")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let diff_ref = args
                .get("diff_ref")
                .or_else(|| args.get("diff_commit"))
                .or_else(|| args.get("diff_revision"))
                .and_then(Value::as_str);
            let mut val = match kind {
                RepoAuthKind::Git => {
                    let git_ref = args.get("ref").and_then(Value::as_str);
                    registry.run_git_with_auth(&ckey, &cname, &url, |creds| {
                        git::git_log(
                            &url,
                            subpath,
                            git_ref,
                            limit,
                            include_changed_paths,
                            diff_ref,
                            creds,
                        )
                    })?
                }
                RepoAuthKind::Svn => registry.run_svn_with_auth(&ckey, &cname, &url, |creds| {
                    svn::svn_log(&url, subpath, limit, include_changed_paths, diff_ref, creds)
                })?,
            };
            val["backend"] = Value::String(match kind {
                RepoAuthKind::Git => "git".to_string(),
                RepoAuthKind::Svn => "svn".to_string(),
            });
            val["customer"] = Value::String(cname);
            Ok(val)
        })(),
        "e9_log" => (|| {
            let (eid, ename, client) = registry.resolve_live_e9_for_log(env_id)?;
            let raw_path = args
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少必填参数 path".to_string())?;
            let date = args
                .get("date")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let keyword = args
                .get("keyword")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let mode = args
                .get("mode")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_else(|| "auto".to_string());
            let effective_mode = if mode == "auto" {
                if keyword.is_some() {
                    "search"
                } else {
                    "tail"
                }
            } else {
                mode.as_str()
            };

            if effective_mode == "probe" {
                let (base_info, archives) =
                    oa_log::probe_log_with_date(&client, raw_path, date).map_err(|e| e.to_string())?;
                return Ok(json!({
                    "env": ename,
                    "mode": "probe",
                    "base": base_info,
                    "date": date,
                    "found_archives": archives,
                }));
            }

            // 若传了 date，自动探测该日期的实际历史归档路径，一步直达
            let (target_path, auto_archives) = if let Some(d) = date {
                let (_base, archives) = oa_log::probe_log_with_date(&client, raw_path, Some(d))
                    .map_err(|e| e.to_string())?;
                let first = archives.first().ok_or_else(|| {
                    format!(
                        "未在 {raw_path} 下找到日期「{d}」的历史归档文件（已自动尝试 _yyMMdd / _yyyyMMdd / .yyyy-MM-dd / .zip / .gz 等格式；也请确认当前登录账号为系统管理员）。"
                    )
                })?;
                (first.path.clone(), Some(archives))
            } else {
                (raw_path.to_string(), None)
            };

            let mut val = if effective_mode == "search" {
                let kw = keyword.ok_or_else(|| "search 模式缺少必填参数 keyword".to_string())?;
                let context_lines = args
                    .get("context_lines")
                    .and_then(Value::as_u64)
                    .unwrap_or(3) as usize;
                let max_matches = args
                    .get("max_matches")
                    .and_then(Value::as_u64)
                    .unwrap_or(50) as usize;
                let from_tail = args
                    .get("from_tail")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let max_download_mb = args
                    .get("max_download_mb")
                    .and_then(Value::as_u64)
                    .unwrap_or(64);
                let res = oa_log::search_log(
                    &client,
                    &eid,
                    &target_path,
                    kw,
                    context_lines,
                    max_matches,
                    from_tail,
                    max_download_mb * 1024 * 1024,
                )
                .map_err(|e| e.to_string())?;
                serde_json::to_value(res).map_err(|e| e.to_string())?
            } else {
                let lines = args.get("lines").and_then(Value::as_u64).unwrap_or(200) as usize;
                let max_kb = args.get("max_kb").and_then(Value::as_u64).unwrap_or(256);
                let res = oa_log::tail_log(&client, &eid, &target_path, lines, max_kb * 1024)
                    .map_err(|e| e.to_string())?;
                serde_json::to_value(res).map_err(|e| e.to_string())?
            };
            val["env"] = Value::String(ename);
            val["mode"] = Value::String(effective_mode.to_string());
            if let Some(arch) = auto_archives {
                val["resolved_from_date"] = Value::String(date.unwrap_or("").to_string());
                val["matched_archives_count"] = Value::from(arch.len());
            }
            Ok(val)
        })(),
        "e9_log_probe" => (|| {
            let (_eid, ename, client) = registry.resolve_live_e9_for_log(env_id)?;
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少必填参数 path".to_string())?;
            let date = args.get("date").and_then(Value::as_str);
            let (base_info, archives) =
                oa_log::probe_log_with_date(&client, path, date).map_err(|e| e.to_string())?;
            Ok(json!({
                "env": ename,
                "base": base_info,
                "date": date,
                "found_archives": archives,
            }))
        })(),
        "e9_log_tail" => (|| {
            let (eid, ename, client) = registry.resolve_live_e9_for_log(env_id)?;
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少必填参数 path".to_string())?;
            let lines = args.get("lines").and_then(Value::as_u64).unwrap_or(200) as usize;
            let max_kb = args.get("max_kb").and_then(Value::as_u64).unwrap_or(256);
            let res = oa_log::tail_log(&client, &eid, path, lines, max_kb * 1024)
                .map_err(|e| e.to_string())?;
            let mut val = serde_json::to_value(res).map_err(|e| e.to_string())?;
            val["env"] = Value::String(ename);
            Ok(val)
        })(),
        "e9_log_search" => (|| {
            let (eid, ename, client) = registry.resolve_live_e9_for_log(env_id)?;
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少必填参数 path".to_string())?;
            let keyword = args
                .get("keyword")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "缺少必填参数 keyword".to_string())?;
            let context_lines = args
                .get("context_lines")
                .and_then(Value::as_u64)
                .unwrap_or(3) as usize;
            let max_matches = args
                .get("max_matches")
                .and_then(Value::as_u64)
                .unwrap_or(50) as usize;
            let from_tail = args
                .get("from_tail")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let max_download_mb = args
                .get("max_download_mb")
                .and_then(Value::as_u64)
                .unwrap_or(64);
            let res = oa_log::search_log(
                &client,
                &eid,
                path,
                keyword,
                context_lines,
                max_matches,
                from_tail,
                max_download_mb * 1024 * 1024,
            )
            .map_err(|e| e.to_string())?;
            let mut val = serde_json::to_value(res).map_err(|e| e.to_string())?;
            val["env"] = Value::String(ename);
            Ok(val)
        })(),
        other => Err(format!("未知工具：{other}")),
    };

    match result {
        Ok(val) => (
            false,
            serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string()),
        ),
        Err(msg) => (true, msg),
    }
}
