//! 泛微 E10（WeApp / eteams）协议与只读接口核心模块。
//!
//! 依据 `E10登录3.har`、`E10-2.har` 与 `E10-1.har` 实测提取：
//! - 登录初始化：`/papi/passport/info/getUrlInfo`、`/papi/passport/login/getNewCustomSkinByDomain`、
//!   `/papi/security/isEnableEncryptedTrans`
//! - 验证码：`/papi/passport/verifyCode/generate` + `/papi/passport/verifyCode/getImage`
//! - 换票建会话：`/papi/baseserver/layout/checkTicket`（`ticket` + `service`）
//! - 会话校验：`/papi/app/baseserver/info/getInfo`（`data.isInvalidEteamsid == false`）
//! - 只读目录：涵盖应用/菜单/许可/角色/自定义浏览按钮/ESB 集成/流程菜单/调度日志/ecode 缓存等。

use aes::Aes128;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use cipher::{BlockCipherDecrypt as _, KeyInit as _};
use rsa::pkcs8::DecodePublicKey as _;
use rsa::{Pkcs1v15Encrypt, PublicKey};
use serde_json::{json, Value};

use crate::error::{E9Error, Result};
use crate::http::OaClient;
use crate::protocol::Account;
use crate::query::{mask_value, Choice, Drill, ParamKind, ParamSpec};

/// E10 `passportweb` 常量 `p = "yoJXYSzZhAOpbEFJklGtqd74X2ChTKOL"` 经
/// `SHA1(SHA1(p).digest())[0..16]` 派生的 AES-128-ECB 密钥（已对实测 HAR 验证）。
const E10_PUBKEY_AES_KEY: [u8; 16] = [
    0x88, 0xa7, 0x01, 0xb9, 0x19, 0xbf, 0x44, 0x0f, 0xf3, 0x2d, 0xa9, 0x1f, 0xc2, 0x2c, 0x53, 0x90,
];

/// E10 登录准备上下文（含解密后的 RSA 公钥、皮肤配置 ID 与验证码 token）。
#[derive(Debug, Clone)]
pub struct E10Prepared {
    pub rsa_pub_b64: String,
    pub custom_page_config_id: String,
    pub image_token: Option<String>,
    pub captcha_bytes: Option<Vec<u8>>,
}

/// 解密 E10 `getUrlInfo.data.publicKey`（hex 编码的 AES-128-ECB / PKCS7 密文 → Base64 SPKI 公钥）。
pub fn decrypt_e10_public_key(hex_cipher: &str) -> Result<String> {
    let hex_clean = hex_cipher.trim();
    if hex_clean.is_empty() || hex_clean.len() % 2 != 0 {
        return Err(E9Error::UnexpectedResponse);
    }
    let mut bytes = Vec::with_capacity(hex_clean.len() / 2);
    for chunk in hex_clean.as_bytes().chunks(2) {
        let s = std::str::from_utf8(chunk).map_err(|_| E9Error::UnexpectedResponse)?;
        let b = u8::from_str_radix(s, 16).map_err(|_| E9Error::UnexpectedResponse)?;
        bytes.push(b);
    }
    if bytes.is_empty() || bytes.len() % 16 != 0 {
        return Err(E9Error::UnexpectedResponse);
    }
    let cipher = Aes128::new_from_slice(&E10_PUBKEY_AES_KEY)
        .map_err(|_| E9Error::UnexpectedResponse)?;
    for block in bytes.as_chunks_mut::<16>().0 {
        cipher.decrypt_block(block.into());
    }
    let pad_len = *bytes.last().ok_or(E9Error::UnexpectedResponse)? as usize;
    if pad_len == 0 || pad_len > 16 || pad_len > bytes.len() {
        return Err(E9Error::UnexpectedResponse);
    }
    if !bytes[bytes.len() - pad_len..].iter().all(|&b| b as usize == pad_len) {
        return Err(E9Error::UnexpectedResponse);
    }
    bytes.truncate(bytes.len() - pad_len);
    String::from_utf8(bytes).map_err(|_| E9Error::UnexpectedResponse)
}

/// 使用 E10 的 Base64 DER SPKI RSA 公钥加密账号或密码（PKCS1v15 → Base64）。
pub fn encrypt_with_spki_b64(spki_b64: &str, plaintext: &str) -> Result<String> {
    let der = BASE64
        .decode(spki_b64.trim().as_bytes())
        .map_err(|_| E9Error::UnexpectedResponse)?;
    let pub_key =
        PublicKey::from_public_key_der(&der).map_err(|_| E9Error::UnexpectedResponse)?;
    let mut rng = getrandom::SysRng;
    let encrypted = pub_key
        .encrypt(&mut rng, Pkcs1v15Encrypt, plaintext.as_bytes())
        .map_err(|_| E9Error::UnexpectedResponse)?;
    Ok(BASE64.encode(encrypted))
}

/// 拉取 E10 图形验证码图片字节（`POST /papi/passport/verifyCode/getImage`）。
///
/// 实测 E10 直接返回原始二进制 PNG/JPEG 字节；若服务器返回 Base64 文本或 JSON 包裹也兼容自动解码。
pub fn fetch_captcha_image(client: &OaClient, token: &str) -> Result<Vec<u8>> {
    let base_str = client.base().as_str().trim_end_matches('/');
    let url = url::Url::parse(&format!("{base_str}/papi/passport/verifyCode/getImage"))
        .map_err(|_| E9Error::Config("接口路径无效".to_string()))?;
    let resp = client.post_json_body_raw(&url, &json!({ "token": token }))?;
    // 魔数检测：PNG / JPEG / GIF / BMP / WebP 直接原样返回
    if resp.starts_with(b"\x89PNG\r\n\x1a\n")
        || resp.starts_with(&[0xFF, 0xD8, 0xFF])
        || resp.starts_with(b"GIF8")
        || resp.starts_with(b"BM")
        || (resp.len() >= 12 && &resp[0..4] == b"RIFF" && &resp[8..12] == b"WEBP")
    {
        return Ok(resp);
    }
    // 兜底：若返回 Base64 字符串或 JSON 包裹
    let trimmed = std::str::from_utf8(&resp).unwrap_or("").trim();
    let b64 = if trimmed.starts_with('{') {
        serde_json::from_str::<Value>(trimmed)
            .ok()
            .and_then(|v| v.get("data").and_then(Value::as_str).map(ToString::to_string))
            .unwrap_or_default()
    } else {
        trimmed.trim_matches('"').to_string()
    };
    BASE64
        .decode(b64.as_bytes())
        .map_err(|_| E9Error::UnexpectedResponse)
}

/// E10 登录准备：拉取并解密 RSA 公钥、皮肤配置 ID 与验证码图片。
pub fn prepare_login(client: &OaClient) -> Result<E10Prepared> {
    let url_info = get_url_info(client)?;
    let pk_hex = url_info
        .pointer("/data/publicKey")
        .and_then(Value::as_str)
        .ok_or(E9Error::UnexpectedResponse)?;
    let rsa_pub_b64 = decrypt_e10_public_key(pk_hex)?;

    let custom_page_config_id = get_custom_skin(client)
        .ok()
        .and_then(|v| {
            v.pointer("/data/pageStrId")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        })
        .unwrap_or_default();

    let (image_token, captcha_bytes) = if !custom_page_config_id.is_empty() {
        match generate_captcha_token(client, &custom_page_config_id) {
            Ok(tok) => {
                let img = fetch_captcha_image(client, &tok).ok();
                (Some(tok), img)
            }
            Err(_) => (None, None),
        }
    } else {
        (None, None)
    };

    Ok(E10Prepared {
        rsa_pub_b64,
        custom_page_config_id,
        image_token,
        captcha_bytes,
    })
}

/// E10 提交账号密码登录：`pclogin` → 提取 `stTicket` → `checkTicket` 建会话 → `verify_session`。
pub fn submit_login(
    client: &OaClient,
    prepared: &E10Prepared,
    account: &str,
    password: &str,
    code: &str,
) -> Result<Account> {
    let base_no_slash = client.base().as_str().trim_end_matches('/');
    let service = format!("{base_no_slash}/");
    let enc_account = encrypt_with_spki_b64(&prepared.rsa_pub_b64, account)?;
    let enc_password = encrypt_with_spki_b64(&prepared.rsa_pub_b64, password)?;

    let verify_param = if let Some(tok) = prepared.image_token.as_deref() {
        json!({ "token": tok, "imageCode": code.trim() })
    } else {
        json!({})
    };

    let service_encoded: String =
        url::form_urlencoded::byte_serialize(service.as_bytes()).collect();
    let teams_info = json!({
        "urlSearchParams": format!("?service={service_encoded}&wea_link_keep_service={service_encoded}")
    })
    .to_string();

    let payload = json!({
        "account": enc_account,
        "registerDataSource": "",
        "registerSource": "",
        "registerSourceUrl": "",
        "moduleSource": "",
        "integratedLoginId": "",
        "agreementChecked": "0",
        "needPassword": true,
        "password": enc_password,
        "service": service,
        "teamsInfo": teams_info,
        "tenantKey": "all_teams",
        "verifyParam": verify_param,
        "passportCusLoginDomain": base_no_slash,
        "serviceToken": "",
        "auxiliaryToken": "",
        "language": "zh_CN",
        "onlySelfTenant": 0,
        "loginRedirectUrl": "",
        "customPageConfigId": prepared.custom_page_config_id,
        "devType": "72",
    });

    let resp = client.post_json_body("/papi/passport/login/pclogin", &payload)?;
    let ok = resp.get("status").and_then(Value::as_bool).unwrap_or(false);
    if !ok {
        let msg = resp
            .get("msg")
            .and_then(Value::as_str)
            .unwrap_or("E10 登录失败");
        return Err(E9Error::QueryFailed {
            msg: msg.to_string(),
        });
    }
    let st_ticket = resp
        .pointer("/data/stTicket")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or(E9Error::UnexpectedResponse)?;

    check_ticket(client, st_ticket, &service)?;
    let _info = verify_session(client)?;

    Ok(Account {
        userid: String::new(),
        username: account.to_string(),
        deptname: "E10".to_string(),
    })
}

/// E10 单个只读接口描述（供桌面端工作台参数输入/钻取与 MCP 共用）。
#[derive(Debug, Clone, Copy)]
pub struct E10Endpoint {
    pub id: &'static str,
    pub title: &'static str,
    pub category: &'static str,
    pub method: &'static str,
    pub path: &'static str,
    /// POST 接口的默认 JSON 请求体（避免传 `{}` 导致 E10 后端报 500）。
    pub default_body: Option<&'static str>,
    /// 可选静态输入参数（桌面端工作台自动生成输入框/下拉按钮）。
    pub params: &'static [ParamSpec],
    /// 选中行后的快捷钻取目标（与 E9 工作台共用 Drill 契约）。
    pub drills: &'static [Drill],
    pub description: &'static str,
}

const E10_MODULE_CHOICES: &[Choice] = &[
    Choice { key: "workflow", label: "流程表单" },
    Choice { key: "ebuildercard", label: "流程建模卡" },
    Choice { key: "ebuilderform", label: "建模表单" },
];

/// 从全部 E10 HAR 提取的 40 个只读接口目录（支持参数输入、平铺列表与多级钻取）。
pub const E10_CATALOG: &[E10Endpoint] = &[
    // ── 系统与租户 ──
    E10Endpoint {
        id: "e10.info",
        title: "当前会话信息",
        category: "system",
        method: "POST",
        path: "/papi/app/baseserver/info/getInfo",
        default_body: Some("{}"),
        params: &[],
        drills: &[],
        description: "返回当前 E10 登录会话有效性（isInvalidEteamsid）、语言与 ETEAMSID。",
    },
    E10Endpoint {
        id: "e10.tenants",
        title: "可切换租户列表",
        category: "system",
        method: "GET",
        path: "/api/app/basicserver/siblingstenant/list",
        default_body: None,
        params: &[],
        drills: &[],
        description: "查询当前账号在 E10 下所属及可切换的全部兄弟租户（含当前租户标识）。",
    },
    E10Endpoint {
        id: "e10.version",
        title: "系统版本信息",
        category: "system",
        method: "GET",
        path: "/api/security/license/getVersion",
        default_body: None,
        params: &[],
        drills: &[],
        description: "获取 E10 当前系统版本号。",
    },
    E10Endpoint {
        id: "e10.modules",
        title: "系统模块列表",
        category: "system",
        method: "GET",
        path: "/api/baseserver/getModules",
        default_body: None,
        params: &[],
        drills: &[],
        description: "获取 E10 已启用的系统模块清单。",
    },
    E10Endpoint {
        id: "e10.apps",
        title: "租户应用列表",
        category: "system",
        method: "GET",
        path: "/api/baseserver/queryTenantApplicationList",
        default_body: None,
        params: &[],
        drills: &[],
        description: "获取租户下已安装的全部应用列表。",
    },
    E10Endpoint {
        id: "e10.license.base",
        title: "许可基础信息",
        category: "system",
        method: "GET",
        path: "/api/basicserver/getLicenseBaseInfo",
        default_body: None,
        params: &[],
        drills: &[],
        description: "获取 E10 租户许可基础信息（到期时间、并发/用户数等）。",
    },
    E10Endpoint {
        id: "e10.license",
        title: "许可模块信息",
        category: "system",
        method: "GET",
        path: "/api/basicserver/queryLicenseModulesInfo",
        default_body: None,
        params: &[],
        drills: &[],
        description: "查看 E10 授权模块与许可状态。",
    },
    E10Endpoint {
        id: "e10.backstage.menus",
        title: "后台管理菜单",
        category: "system",
        method: "GET",
        path: "/api/basicserver/backstage/menu/getBackstageMenus",
        default_body: None,
        params: &[],
        drills: &[],
        description: "获取 E10 后台管理菜单结构。",
    },
    E10Endpoint {
        id: "e10.watermark",
        title: "水印配置",
        category: "system",
        method: "GET",
        path: "/api/bcw/watermarke/queryWatermarkConfig",
        default_body: None,
        params: &[],
        drills: &[],
        description: "获取 E10 系统水印策略配置。",
    },
    // ── 组织与人事 ──
    E10Endpoint {
        id: "e10.org.tree",
        title: "组织架构树",
        category: "hrm",
        method: "GET",
        path: "/api/hrm/common/getOrgTree",
        default_body: None,
        params: &[],
        drills: &[],
        description: "获取 E10 公司/分部/部门组织架构树。",
    },
    E10Endpoint {
        id: "e10.hrm.config",
        title: "人事基础配置",
        category: "hrm",
        method: "GET",
        path: "/api/hrm/common/getHrmConfig",
        default_body: None,
        params: &[],
        drills: &[],
        description: "获取 E10 人事模块全局配置。",
    },
    // ── 权限与菜单 ──
    E10Endpoint {
        id: "e10.auth.menu.tree",
        title: "权限菜单树",
        category: "auth",
        method: "GET",
        path: "/api/bs/auth/menu/tree",
        default_body: None,
        params: &[],
        drills: &[],
        description: "查询 E10 权限菜单树结构（含模块与权限项数量）。",
    },
    E10Endpoint {
        id: "e10.auth.current_tree",
        title: "当前账号权限菜单树",
        category: "auth",
        method: "GET",
        path: "/api/bs/auth/menu/current-tree",
        default_body: None,
        params: &[],
        drills: &[],
        description: "获取当前登录账号可见的完整权限菜单树。",
    },
    // ── 流程管理（支持搜索 + 逐级钻取到表结构 / 节点 / 附加操作 / 布局 / JS）──
    E10Endpoint {
        id: "e10.wf.list",
        title: "流程列表（具体流程）",
        category: "workflow",
        method: "POST",
        path: "/api/bs/workflow/pathdef/baseSet/getBaseInfoListTree",
        default_body: Some(r#"{"belongType":1}"#),
        params: &[ParamSpec {
            key: "keyword",
            label: "流程名称/分类/ID 筛选",
            kind: ParamKind::Text,
            required: false,
            default: "",
            default_from: None,
            choices: &[],
        }],
        drills: &[
            Drill { label: "节点列表", target: "e10.wf.nodes", params: &[("workflowId", "row:id")] },
            Drill { label: "表结构（字段）", target: "e10.wf.fields", params: &[("workflowId", "row:id")] },
            Drill { label: "表单布局列表", target: "e10.wf.layouts", params: &[("workflowId", "row:id")] },
            Drill { label: "流程基本信息", target: "e10.wf.baseinfo", params: &[("workflowId", "row:id")] },
            Drill { label: "流程全景概览", target: "e10.wf.overview", params: &[("workflowId", "row:id")] },
        ],
        description: "扁平列出全部具体流程（支持关键词筛选）；点击任意行可一键钻取节点列表、表结构、布局与 JS、基本信息或全景概览。",
    },
    E10Endpoint {
        id: "e10.wf.baseinfo",
        title: "流程基本信息",
        category: "workflow",
        method: "GET",
        path: "/api/bs/workflow/pathdef/baseSet/getBaseInfo",
        default_body: None,
        params: &[ParamSpec {
            key: "workflowId",
            label: "流程 ID",
            kind: ParamKind::Text,
            required: true,
            default: "",
            default_from: None,
            choices: &[],
        }],
        drills: &[],
        description: "按 workflowId 查询流程基本信息与关联 formId。",
    },
    E10Endpoint {
        id: "e10.wf.nodes",
        title: "流程节点列表",
        category: "workflow",
        method: "GET",
        path: "/api/bs/workflow/pathdef/nodeBase/getNodeList",
        default_body: None,
        params: &[ParamSpec {
            key: "workflowId",
            label: "流程 ID",
            kind: ParamKind::Text,
            required: true,
            default: "",
            default_from: None,
            choices: &[],
        }],
        drills: &[Drill {
            label: "节点附加操作",
            target: "e10.wf.node.actions",
            params: &[("workflowId", "param:workflowId"), ("nodeId", "row:id")],
        }],
        description: "输入 workflowId（或从流程列表钻取）查询全部节点；选中节点可钻取该节点挂载的附加操作。",
    },
    E10Endpoint {
        id: "e10.wf.node.actions",
        title: "节点附加操作清单",
        category: "workflow",
        method: "POST",
        path: "/api/bs/workflow/pathdef/addaction/getAddActionDataList",
        default_body: None,
        params: &[
            ParamSpec {
                key: "workflowId",
                label: "流程 ID",
                kind: ParamKind::Text,
                required: true,
                default: "",
                default_from: None,
                choices: &[],
            },
            ParamSpec {
                key: "nodeId",
                label: "节点 ID",
                kind: ParamKind::Text,
                required: true,
                default: "",
                default_from: None,
                choices: &[],
            },
        ],
        drills: &[],
        description: "查询指定流程节点挂载的全部附加操作（含名称、触发时机 triggerType、启用状态 open、actionId）。",
    },
    E10Endpoint {
        id: "e10.wf.fields",
        title: "流程表单表结构（字段）",
        category: "workflow",
        method: "POST",
        path: "/api/workflow/core/form/field/manage/getFormFieldPage",
        default_body: None,
        params: &[
            ParamSpec {
                key: "workflowId",
                label: "流程 ID（自动查 formId）",
                kind: ParamKind::Text,
                required: false,
                default: "",
                default_from: None,
                choices: &[],
            },
            ParamSpec {
                key: "formId",
                label: "或直接填表单 ID",
                kind: ParamKind::Text,
                required: false,
                default: "",
                default_from: None,
                choices: &[],
            },
        ],
        drills: &[],
        description: "填 workflowId（自动关联查 formId）或直接填 formId，查询 E10 流程表单完整表结构字段。",
    },
    E10Endpoint {
        id: "e10.wf.layouts",
        title: "表单布局模板列表",
        category: "workflow",
        method: "POST",
        path: "/api/workflow/core/form/layout/list",
        default_body: None,
        params: &[
            ParamSpec {
                key: "workflowId",
                label: "流程 ID（自动查 formId）",
                kind: ParamKind::Text,
                required: false,
                default: "",
                default_from: None,
                choices: &[],
            },
            ParamSpec {
                key: "formId",
                label: "或直接填表单 ID",
                kind: ParamKind::Text,
                required: false,
                default: "",
                default_from: None,
                choices: &[],
            },
            ParamSpec {
                key: "module",
                label: "表单类型",
                kind: ParamKind::Select,
                required: false,
                default: "workflow",
                default_from: None,
                choices: E10_MODULE_CHOICES,
            },
        ],
        drills: &[Drill {
            label: "查看 JS / CSS 源码",
            target: "e10.form.js",
            params: &[
                ("formId", "row:formId"),
                ("layoutMultiId", "row:id"),
                ("workflowId", "param:workflowId"),
                ("module", "param:module"),
            ],
        }],
        description: "列出流程/建模表单的全部布局模板；点击任意布局行可一键钻取查看其 JS / CSS 源码。",
    },
    E10Endpoint {
        id: "e10.form.js",
        title: "表单布局 JS / CSS 源码",
        category: "workflow",
        method: "POST",
        path: "/api/workflow/core/form/builder/getFormLayout",
        default_body: None,
        params: &[
            ParamSpec {
                key: "formId",
                label: "表单 ID",
                kind: ParamKind::Text,
                required: true,
                default: "",
                default_from: None,
                choices: &[],
            },
            ParamSpec {
                key: "layoutMultiId",
                label: "布局 ID",
                kind: ParamKind::Text,
                required: true,
                default: "",
                default_from: None,
                choices: &[],
            },
            ParamSpec {
                key: "workflowId",
                label: "流程 ID（可选）",
                kind: ParamKind::Text,
                required: false,
                default: "",
                default_from: None,
                choices: &[],
            },
            ParamSpec {
                key: "module",
                label: "表单类型",
                kind: ParamKind::Select,
                required: false,
                default: "workflow",
                default_from: None,
                choices: E10_MODULE_CHOICES,
            },
        ],
        drills: &[],
        description: "自动解码 sourceCode.ecode，直接展示该布局模板的完整 JS 与 CSS 源码。",
    },
    E10Endpoint {
        id: "e10.wf.overview",
        title: "流程全景概览（一键汇总）",
        category: "workflow",
        method: "GET",
        path: "/api/bs/workflow/pathdef/baseSet/getBaseInfo",
        default_body: None,
        params: &[ParamSpec {
            key: "workflowId",
            label: "流程 ID",
            kind: ParamKind::Text,
            required: true,
            default: "",
            default_from: None,
            choices: &[],
        }],
        drills: &[],
        description: "输入 workflowId 一键汇总：基本信息 + 关联 formId + 表结构字段 + 全部节点 + 各节点附加操作。",
    },
    E10Endpoint {
        id: "e10.wf.types",
        title: "流程类型列表",
        category: "workflow",
        method: "POST",
        path: "/api/bs/workflow/pathdef/typeSet/getTypeInfoList",
        default_body: Some(r#"{"current":1,"pageSize":1000}"#),
        params: &[],
        drills: &[],
        description: "获取 E10 全部流程类型分类清单。",
    },
    E10Endpoint {
        id: "e10.wf.tree",
        title: "流程路径树（按分类）",
        category: "workflow",
        method: "POST",
        path: "/api/bs/workflow/pathdef/baseSet/getBaseInfoListTree",
        default_body: Some(r#"{"belongType":1}"#),
        params: &[],
        drills: &[],
        description: "按流程分类展示的原始路径树；查看具体流程并钻取请优先用「流程列表（具体流程）」。",
    },
    E10Endpoint {
        id: "e10.wf.forms",
        title: "流程表单列表",
        category: "workflow",
        method: "POST",
        path: "/api/workflow/core/form/formmanage/getFormPage",
        default_body: Some(
            r#"{"pageNo":1,"pageSize":50,"module":"workflow","formSearchEntity":{"isDelete":0,"orderData":"","moduleType":"WORKFLOW","menuCode":"","permissionSetCode":""}}"#,
        ),
        params: &[],
        drills: &[
            Drill { label: "表结构（字段）", target: "e10.wf.fields", params: &[("formId", "row:id")] },
            Drill { label: "表单布局列表", target: "e10.wf.layouts", params: &[("formId", "row:id"), ("module", "const:workflow")] },
        ],
        description: "分页查询 E10 流程引擎表单清单；选中行可钻取表结构字段与布局模板。",
    },
    E10Endpoint {
        id: "e10.wf.menuset",
        title: "流程全局菜单设置",
        category: "workflow",
        method: "GET",
        path: "/api/bs/workflow/pathdef/global/getMenuSet",
        default_body: None,
        params: &[],
        drills: &[],
        description: "获取 E10 流程路径全局菜单设置。",
    },
    E10Endpoint {
        id: "e10.wf.search",
        title: "流程查询视图列表",
        category: "workflow",
        method: "POST",
        path: "/api/workflow/list/cusapp/search/list?isPublic=1",
        default_body: Some(
            r#"["wfcl-searchad-todo","wfcl-searchad-done","wfcl-searchad-mine","wfcl-searchad-share","wfcl-searchad-attention","wfcl-searchad-all","wfcl-searchad-draft"]"#,
        ),
        params: &[],
        drills: &[],
        description: "查询 E10 流程公共查询视图配置（待办/已办/我的/全部等）。",
    },
    // ── 建模与浏览按钮 ──
    E10Endpoint {
        id: "e10.ebuilder.forms",
        title: "建模表单列表",
        category: "ebuilder",
        method: "POST",
        path: "/api/ebuilder/form/form/formmanage/getFormPage",
        default_body: Some(
            r#"{"pageNo":1,"pageSize":50,"module":"ebuilderform","formSearchEntity":{"isDelete":0,"orderData":"","customParam":{}},"customParam":{}}"#,
        ),
        params: &[],
        drills: &[
            Drill { label: "建模表结构（字段）", target: "e10.ebuilder.fields", params: &[("formId", "row:id")] },
            Drill { label: "建模布局列表", target: "e10.wf.layouts", params: &[("formId", "row:id"), ("module", "const:ebuilderform")] },
        ],
        description: "分页查询 E10 建模引擎（ebuilderform）表单清单；选中行可钻取表结构字段与布局模板。",
    },
    E10Endpoint {
        id: "e10.ebuilder.fields",
        title: "建模表单表结构（字段）",
        category: "ebuilder",
        method: "POST",
        path: "/api/ebuilder/form/form/field/manage/getFormFieldPage",
        default_body: None,
        params: &[ParamSpec {
            key: "formId",
            label: "建模表单 ID",
            kind: ParamKind::Text,
            required: true,
            default: "",
            default_from: None,
            choices: &[],
        }],
        drills: &[],
        description: "输入建模表单 formId（或从建模表单列表钻取），查询 E10 建模表单表结构字段。",
    },
    E10Endpoint {
        id: "e10.browser.list",
        title: "自定义浏览按钮配置列表",
        category: "ebuilder",
        method: "GET",
        path: "/api/bcw/customBrowser/config/getConfigList",
        default_body: None,
        params: &[],
        drills: &[],
        description: "获取 E10 自定义浏览按钮配置列表。",
    },
    E10Endpoint {
        id: "e10.browser.beans",
        title: "关联浏览按钮定义清单",
        category: "ebuilder",
        method: "GET",
        path: "/api/bcw/relevanceBrowser/browserBean",
        default_body: None,
        params: &[],
        drills: &[],
        description: "获取 E10 系统内置与关联浏览按钮元数据清单。",
    },
    // ── 集成与调度 ──
    E10Endpoint {
        id: "e10.esb.apps",
        title: "ESB 集成应用列表",
        category: "integration",
        method: "POST",
        path: "/api/bs/esb/setting/application/getApplicationListPage",
        default_body: Some(r#"{"pageNum":1,"pageSize":20,"orderBy":"t1.create_time","sortOrder":"desc","action":""}"#),
        params: &[],
        drills: &[],
        description: "分页查询 E10 ESB 集成中心应用列表。",
    },
    E10Endpoint {
        id: "e10.esb.interfaces",
        title: "ESB 接口列表",
        category: "integration",
        method: "GET",
        path: "/api/bs/esb/setting/interface/list",
        default_body: None,
        params: &[],
        drills: &[],
        description: "查询 E10 ESB 已注册的全部外部接口列表。",
    },
    E10Endpoint {
        id: "e10.esb.interface.groups",
        title: "ESB 接口分组",
        category: "integration",
        method: "GET",
        path: "/api/bs/esb/setting/interface/listGroup",
        default_body: None,
        params: &[],
        drills: &[],
        description: "查询 E10 ESB 接口分组目录。",
    },
    E10Endpoint {
        id: "e10.esb.connectors",
        title: "ESB 连接器列表",
        category: "integration",
        method: "GET",
        path: "/api/bs/esb/setting/connector/getConnectorListPage",
        default_body: None,
        params: &[],
        drills: &[],
        description: "查询 E10 ESB 连接器配置列表。",
    },
    E10Endpoint {
        id: "e10.esb.resources",
        title: "ESB 资源列表",
        category: "integration",
        method: "GET",
        path: "/api/bs/esb/setting/resource/getResourceListPage",
        default_body: None,
        params: &[],
        drills: &[],
        description: "查询 E10 ESB 资源（数据库/HTTP 等）列表。",
    },
    E10Endpoint {
        id: "e10.esb.components",
        title: "ESB 触发器与组件清单",
        category: "integration",
        method: "GET",
        path: "/api/bs/esb/setting/flow/design/getComponentForHomePage",
        default_body: None,
        params: &[],
        drills: &[],
        description: "查询 E10 ESB 集成流可用的触发器与组件清单。",
    },
    E10Endpoint {
        id: "e10.esb.moulds",
        title: "ESB 应用模板清单",
        category: "integration",
        method: "GET",
        path: "/api/bs/esb/setting/application/mould/getMouldList?name=&moduleGroup=&noShowModuleIds=&pageSize=1000",
        default_body: None,
        params: &[],
        drills: &[],
        description: "查询 E10 ESB 全部应用模板清单。",
    },
    E10Endpoint {
        id: "e10.esb.flow.used",
        title: "ESB 已使用流程数",
        category: "integration",
        method: "GET",
        path: "/api/bs/esb/setting/application/getUsedFlowNum",
        default_body: None,
        params: &[],
        drills: &[],
        description: "统计 E10 ESB 集成中心已使用的流程数量。",
    },
    E10Endpoint {
        id: "e10.dw.conns",
        title: "数据源连接列表",
        category: "integration",
        method: "GET",
        path: "/api/dw/connSetting/getConnList",
        default_body: None,
        params: &[],
        drills: &[],
        description: "查询 E10 数据集/数据仓库已配置的数据源连接列表。",
    },
    E10Endpoint {
        id: "e10.schedule.logs",
        title: "调度日志分页查询",
        category: "integration",
        method: "POST",
        path: "/api/dw/scheduleLog/getListByPage",
        default_body: Some(r#"{"pageSize":20,"pageNum":1}"#),
        params: &[],
        drills: &[],
        description: "分页查询 E10 调度任务执行日志（默认 pageNum=1, pageSize=20）。",
    },
    // ── e-code 开发平台（完整三级钻取：项目 → 目录/文件树 → 源码）──
    E10Endpoint {
        id: "e10.ecode.projects",
        title: "ecode 二开项目列表",
        category: "ecode",
        method: "GET",
        path: "/api/ecode/project/searchAll?name=&systemProject=false&page=1&size=100",
        default_body: None,
        params: &[ParamSpec {
            key: "keyword",
            label: "项目名称筛选",
            kind: ParamKind::Text,
            required: false,
            default: "",
            default_from: None,
            choices: &[],
        }],
        drills: &[Drill {
            label: "展开目录与文件",
            target: "e10.ecode.tree",
            params: &[("parentId", "row:id")],
        }],
        description: "列出全部 E10 用户二开项目；点击任意项目行（如「合同管理二开」）可钻取查看其子目录与源码文件。",
    },
    E10Endpoint {
        id: "e10.ecode.tree",
        title: "ecode 目录与文件树",
        category: "ecode",
        method: "GET",
        path: "/api/ecode/tree/list",
        default_body: None,
        params: &[ParamSpec {
            key: "parentId",
            label: "项目或目录 ID",
            kind: ParamKind::Text,
            required: true,
            default: "",
            default_from: None,
            choices: &[],
        }],
        drills: &[
            Drill { label: "展开子目录", target: "e10.ecode.tree", params: &[("parentId", "row:id")] },
            Drill { label: "查看文件源码", target: "e10.ecode.code", params: &[("id", "row:id")] },
        ],
        description: "列出指定项目或文件夹下的全部子文件夹与源码文件；文件夹行可继续「展开子目录」，代码文件行可「查看文件源码」。",
    },
    E10Endpoint {
        id: "e10.ecode.code",
        title: "ecode 文件源码详情",
        category: "ecode",
        method: "GET",
        path: "/api/ecode/code/getById",
        default_body: None,
        params: &[ParamSpec {
            key: "id",
            label: "文件 ID",
            kind: ParamKind::Text,
            required: true,
            default: "",
            default_from: None,
            choices: &[],
        }],
        drills: &[],
        description: "查看指定 E10 e-code 源码文件的完整代码内容（entry.js / AISmartSuggest.js / CSS 等）。",
    },
    E10Endpoint {
        id: "e10.ecode.global",
        title: "ecode 全局缓存",
        category: "ecode",
        method: "GET",
        path: "/api/app/ecode/cache/global",
        default_body: None,
        params: &[],
        drills: &[],
        description: "获取 E10 ecode 全局缓存信息。",
    },
    E10Endpoint {
        id: "e10.ecode.global_data",
        title: "ecode 全局数据缓存",
        category: "ecode",
        method: "GET",
        path: "/api/app/ecode/cache/globalData",
        default_body: None,
        params: &[],
        drills: &[],
        description: "获取 E10 ecode 全局数据缓存信息。",
    },
];

/// 按 id 查找 E10 只读接口。
pub fn find_endpoint(id: &str) -> Option<&'static E10Endpoint> {
    E10_CATALOG.iter().find(|e| e.id == id)
}

/// 获取 E10 登录页 URL 信息（含 `publicKey`、`passportUrl`）。
///
/// 必须带 `type=pc&service=<url_encoded_base>`，否则 E10 服务端会拒绝或返回空 data。
pub fn get_url_info(client: &OaClient) -> Result<Value> {
    let base_no_slash = client.base().as_str().trim_end_matches('/');
    let service_enc: String =
        url::form_urlencoded::byte_serialize(base_no_slash.as_bytes()).collect();
    let path = format!("/papi/passport/info/getUrlInfo?type=pc&service={service_enc}");
    client.get_json(&path)
}

/// 获取 E10 登录页自定义皮肤信息（含 `data.pageStrId` 即 `customPageConfigId`）。
pub fn get_custom_skin(client: &OaClient) -> Result<Value> {
    let base_no_slash = client.base().as_str().trim_end_matches('/');
    let path = format!(
        "/papi/passport/login/getNewCustomSkinByDomain?domain={base_no_slash}&langType=zh_CN&type=pc"
    );
    client.get_json(&path)
}

/// 获取 E10 加密传输配置（含标准 `rsa_pub` / `sm2_pub`）。
pub fn get_encrypted_trans_config(client: &OaClient) -> Result<Value> {
    client.get_json("/papi/security/isEnableEncryptedTrans")
}

/// 生成 E10 图形验证码 token。
pub fn generate_captcha_token(client: &OaClient, custom_page_config_id: &str) -> Result<String> {
    let body = json!({ "customPageConfigId": custom_page_config_id });
    let resp = client.post_json_body("/papi/passport/verifyCode/generate", &body)?;
    resp.pointer("/data/imageToken")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .ok_or(E9Error::UnexpectedResponse)
}

/// 使用 CAS/SSO `ticket` 换取 E10 会话 Cookie（`POST /papi/baseserver/layout/checkTicket`）。
pub fn check_ticket(client: &OaClient, ticket: &str, service: &str) -> Result<Value> {
    let body = json!({
        "ticket": ticket.trim(),
        "service": service.trim(),
    });
    let resp = client.post_json_body("/papi/baseserver/layout/checkTicket", &body)?;
    if resp.get("status").and_then(Value::as_bool) == Some(false) {
        let msg = resp
            .get("msg")
            .and_then(Value::as_str)
            .unwrap_or("E10 ticket 校验失败");
        return Err(E9Error::QueryFailed { msg: msg.to_string() });
    }
    Ok(mask_value(&resp))
}

/// E10 单个可切换租户信息（来自 `/api/app/basicserver/siblingstenant/list`）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct E10Tenant {
    /// 目标租户下的员工 ID（`changeTenantNew/{employee_id}` 的路径参数）。
    pub employee_id: String,
    /// 租户唯一标识（如 `tvair0405c`）。
    pub tenant_key: String,
    /// 租户显示名称（如 `三花智控`）。
    pub tenant_name: String,
    /// 公司 / 租户数字 ID。
    pub cid: String,
    /// 是否为当前会话所在的租户。
    pub current: bool,
}

/// 获取当前 E10 会话的 `ETEAMSID`（同时验证会话有效性）。
pub fn get_eteamsid(client: &OaClient) -> Result<String> {
    let resp = client.post_json_body("/papi/app/baseserver/info/getInfo", &json!({}))?;
    let invalid = resp
        .pointer("/data/isInvalidEteamsid")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if invalid {
        return Err(E9Error::SessionExpired);
    }
    resp.pointer("/data/ETEAMSID")
        .or_else(|| resp.pointer("/data/ACCESS_ETEAMSID"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .ok_or(E9Error::UnexpectedResponse)
}

/// 查询当前账号在 E10 下可切换的全部兄弟租户列表（`GET /api/app/basicserver/siblingstenant/list`）。
pub fn list_tenants(client: &OaClient) -> Result<Vec<E10Tenant>> {
    let eteamsid = get_eteamsid(client)?;
    let resp = client.get_json_with_header(
        "/api/app/basicserver/siblingstenant/list",
        "eteamsid",
        &eteamsid,
    )?;
    if resp.get("status").and_then(Value::as_bool) == Some(false) {
        let msg = resp
            .get("msg")
            .and_then(Value::as_str)
            .unwrap_or("获取 E10 租户列表失败");
        return Err(E9Error::query_failed(msg));
    }
    let arr = resp
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut tenants = Vec::with_capacity(arr.len());
    for item in arr {
        let employee_id = item
            .get("employeeId")
            .and_then(|v| match v {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .unwrap_or_default();
        let tenant_key = item
            .get("tenantKey")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let tenant_name = item
            .get("tenantName")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let cid = item
            .get("cid")
            .and_then(|v| match v {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .unwrap_or_default();
        let current = item
            .get("current")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !employee_id.is_empty() && !tenant_key.is_empty() {
            tenants.push(E10Tenant {
                employee_id,
                tenant_key,
                tenant_name,
                cid,
                current,
            });
        }
    }
    Ok(tenants)
}

/// 切换当前 E10 会话到目标租户（免密换票：`changeTenantNew` → `clearCookieByName` → `checkTicket` → `getInfo`）。
///
/// 切换成功后直接更新共享 `OaClient` 的 `SessionJar`，所有后续桌面端与 MCP 请求自动生效。
/// 返回切换后刷新得到的最新租户列表。
pub fn switch_tenant(
    client: &OaClient,
    target_employee_id: &str,
    target_tenant_key: &str,
) -> Result<Vec<E10Tenant>> {
    let emp_id = target_employee_id.trim();
    if emp_id.is_empty() {
        return Err(E9Error::MissingParam("target_employee_id".to_string()));
    }
    let eteamsid = get_eteamsid(client)?;
    let base_no_slash = client.base().as_str().trim_end_matches('/');
    let service_no_slash = base_no_slash.to_string();
    let service_with_slash = format!("{base_no_slash}/");
    let service_enc: String =
        url::form_urlencoded::byte_serialize(service_no_slash.as_bytes()).collect();
    let eteamsid_enc: String =
        url::form_urlencoded::byte_serialize(eteamsid.as_bytes()).collect();
    let emp_enc: String = url::form_urlencoded::byte_serialize(emp_id.as_bytes()).collect();

    // 1. 兼容前置校验（best-effort：部分版本会记录切租户校验态，不阻断主流程）
    let _ = client.get_json_with_header(
        &format!("/api/basicserver/ipconfigrec/checkChangeTenantPermission?employeeId={emp_enc}&client=WEB"),
        "eteamsid",
        &eteamsid,
    );
    let _ = client.post_json_body_with_header(
        "/papi/passport/commonChangeTenantCheck",
        &json!({ "employeeId": emp_id, "adviceType": "Chrome" }),
        Some(("eteamsid", &eteamsid)),
    );
    if !target_tenant_key.trim().is_empty() {
        let _ = client.post_json_body_with_header(
            "/papi/passport/checkTenant/ssoCheck",
            &json!({
                "targetEmployeeId": emp_id,
                "targetTenantKey": target_tenant_key.trim(),
                "eteamsid": eteamsid,
            }),
            Some(("eteamsid", &eteamsid)),
        );
    }

    // 2. 触发切租户 302 重定向，从 Location 提取新 ST ticket
    let location = client.get_redirect_location(&format!(
        "/papi/passport/changeTenantNew/{emp_enc}?service={service_enc}&ETEAMSID={eteamsid_enc}"
    ))?;
    let parsed_loc = client
        .base()
        .join(&location)
        .map_err(|_| E9Error::UnexpectedResponse)?;
    let ticket = parsed_loc
        .query_pairs()
        .find(|(k, _)| k == "ticket")
        .map(|(_, v)| v.into_owned())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| E9Error::query_failed("切租户重定向响应中未包含 ticket"))?;

    // 3. 清理旧租户 Cookie 并用新 ticket 建会话
    let _ = client.get(&format!(
        "/papi/app/baseserver/clearCookieByName?cookieNames=ETEAMSID,WECHAT_ETEAMSID&service={service_enc}"
    ));
    client.jar.clear();
    check_ticket(client, &ticket, &service_with_slash)?;
    let _ = verify_session(client)?;

    // 4. 刷新并返回最新租户列表
    Ok(list_tenants(client).unwrap_or_default())
}

/// 按 `tenant_key` / `tenant_name` / `employee_id` 确保当前会话处于目标租户；
/// 若已在目标租户则零开销直接返回，否则自动执行免密切租户。
pub fn ensure_tenant(client: &OaClient, target: &str) -> Result<E10Tenant> {
    let q = target.trim();
    if q.is_empty() {
        return Err(E9Error::MissingParam("tenant".to_string()));
    }
    let tenants = list_tenants(client)?;
    if tenants.is_empty() {
        return Err(E9Error::query_failed("当前 E10 账号未返回可切换的租户列表"));
    }
    let q_lower = q.to_lowercase();
    let matched = tenants
        .iter()
        .find(|t| {
            t.tenant_key.eq_ignore_ascii_case(q)
                || t.tenant_name == q
                || t.tenant_name.to_lowercase() == q_lower
                || t.employee_id == q
        })
        .cloned();
    let Some(target_tenant) = matched else {
        let available: Vec<String> = tenants
            .iter()
            .map(|t| {
                let mark = if t.current { " [当前]" } else { "" };
                format!("{} ({}){mark}", t.tenant_name, t.tenant_key)
            })
            .collect();
        return Err(E9Error::query_failed(format!(
            "未找到目标租户「{q}」。当前可用租户：{}",
            available.join("、")
        )));
    };

    if target_tenant.current {
        return Ok(target_tenant);
    }

    let updated = switch_tenant(client, &target_tenant.employee_id, &target_tenant.tenant_key)?;
    if let Some(now_cur) = updated.into_iter().find(|t| t.current) {
        return Ok(now_cur);
    }
    let mut fallback = target_tenant;
    fallback.current = true;
    Ok(fallback)
}

/// 验证 E10 当前 Cookie 会话是否仍有效（`POST /papi/app/baseserver/info/getInfo`）。
pub fn verify_session(client: &OaClient) -> Result<Value> {
    let resp = client.post_json_body("/papi/app/baseserver/info/getInfo", &json!({}))?;
    let invalid = resp
        .pointer("/data/isInvalidEteamsid")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if invalid {
        return Err(E9Error::SessionExpired);
    }
    Ok(mask_value(&resp))
}

/// 执行 E10 只读目录中的某个接口（自动填充默认请求体并脱敏）。
pub fn execute_endpoint(
    client: &OaClient,
    endpoint: &E10Endpoint,
    json_body: Option<&Value>,
) -> Result<Value> {
    let resp = if endpoint.method.eq_ignore_ascii_case("POST") {
        let default_val = endpoint
            .default_body
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .unwrap_or_else(|| json!({}));
        client.post_json_body(endpoint.path, json_body.unwrap_or(&default_val))?
    } else {
        client.get_json(endpoint.path)?
    };
    Ok(mask_value(&resp))
}

/// 纯前端表格/表单渲染噪声键（对 AI 理解业务毫无价值，剥离后大幅省 token 并提高可读性）。
const UI_NOISE_KEYS: &[&str] = &[
    "retainTimeFormat",
    "isLocaleDate",
    "isCustomTitle",
    "customTitle",
    "align",
    "textAlign",
    "width",
    "newLine",
    "compile",
    "mustShow",
    "isPrimaryKey",
    "primaryKey",
    "hide",
    "helpfulTipProps",
    "colSpan",
    "labelcol",
    "fieldcol",
    "hasBorder",
    "isQuickSearch",
    "entSearch",
    "dateGroup",
    "defaultDisplayInBar",
    "optimizeCountSql",
    "hitCount",
    "searchCount",
    "com",
];

/// 递归清理纯前端 UI 渲染噪声字段，让 MCP 返回给 AI 的 JSON 紧凑、清晰。
pub fn clean_for_ai(val: &Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                if UI_NOISE_KEYS.contains(&k.as_str()) {
                    continue;
                }
                let cleaned = clean_for_ai(v);
                // 跳过空的嵌套对象/数组以减少噪声
                if matches!(&cleaned, Value::Object(m) if m.is_empty()) {
                    continue;
                }
                out.insert(k.clone(), cleaned);
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(clean_for_ai).collect()),
        other => other.clone(),
    }
}

/// 从任意 E10 响应中智能提取表格（支持 `data` 直接数组，或嵌套 `data.datas` / `data.list` /
/// `data.records` / `data.rows` / `data.treeData` / `data.data`，并自动映射 `columns[].title` 中文表头）。
pub fn extract_table(val: &Value) -> Option<(Vec<crate::Column>, Vec<crate::TableRow>)> {
    let data = val.get("data").unwrap_or(val);

    // 1. 尝试收集列定义（data.columns 或顶层 columns）
    let mut col_defs: Vec<(String, String)> = Vec::new();
    let cols_arr = data
        .get("columns")
        .or_else(|| val.get("columns"))
        .and_then(Value::as_array);
    if let Some(cols) = cols_arr {
        for c in cols {
            let hidden = c.get("hide").and_then(Value::as_bool).unwrap_or(false);
            if hidden {
                continue;
            }
            let key = c
                .get("dataIndex")
                .or_else(|| c.get("key"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if key.is_empty() {
                continue;
            }
            let title = c
                .get("title")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(key);
            col_defs.push((key.to_string(), title.to_string()));
        }
    }

    // 2. 尝试定位行数组（兼容 data.pageDatas.result / data.datas / data.list / data.records 等）
    let rows_arr = if let Some(arr) = data.as_array() {
        Some(arr)
    } else if let Some(obj) = data.as_object() {
        obj.get("pageDatas")
            .and_then(|pd| pd.get("result").or_else(|| pd.get("list")))
            .and_then(Value::as_array)
            .or_else(|| {
                [
                    "datas",
                    "list",
                    "records",
                    "rows",
                    "result",
                    "treeData",
                    "data",
                    "items",
                    "fieldConfigs",
                ]
                .iter()
                .find_map(|k| obj.get(*k).and_then(Value::as_array))
            })
    } else {
        None
    }?;

    if rows_arr.is_empty() {
        if col_defs.is_empty() {
            return None;
        }
        let columns = col_defs
            .into_iter()
            .map(|(key, title)| crate::Column { key, title })
            .collect();
        return Some((columns, Vec::new()));
    }

    // 3. 若接口未返回 columns，则从第一行对象提取前 8 个有效标量/可读字段作为列
    if col_defs.is_empty() {
        if let Some(first_obj) = rows_arr.first().and_then(Value::as_object) {
            for (k, _) in first_obj.iter() {
                if UI_NOISE_KEYS.contains(&k.as_str()) {
                    continue;
                }
                col_defs.push((k.clone(), k.clone()));
                if col_defs.len() >= 8 {
                    break;
                }
            }
        }
    }

    if col_defs.is_empty() {
        return None;
    }

    let columns: Vec<crate::Column> = col_defs
        .iter()
        .map(|(key, title)| crate::Column {
            key: key.clone(),
            title: title.clone(),
        })
        .collect();

    let rows: Vec<crate::TableRow> = rows_arr
        .iter()
        .map(|item| {
            let cells = col_defs
                .iter()
                .map(|(k, _)| {
                    item.get(k)
                        .map(|v| match v {
                            Value::String(s) => s.clone(),
                            Value::Null => String::new(),
                            Value::Bool(b) => if *b { "是" } else { "否" }.to_string(),
                            Value::Number(n) => n.to_string(),
                            Value::Array(a) => format!("[{} 项]", a.len()),
                            Value::Object(_) => "{...}".to_string(),
                        })
                        .unwrap_or_default()
                })
                .collect();
            crate::TableRow {
                cells,
                raw: clean_for_ai(item),
            }
        })
        .collect();

    Some((columns, rows))
}

/// 查询 E10 流程表单或建模表单的字段列表（表结构），已自动清理 UI 噪声。
pub fn get_form_fields(client: &OaClient, form_id: &str, is_ebuilder: bool) -> Result<Value> {
    let form_id = form_id.trim();
    if form_id.is_empty() {
        return Err(E9Error::MissingParam("formId".to_string()));
    }
    let (path, module) = if is_ebuilder {
        ("/api/ebuilder/form/form/field/manage/getFormFieldPage", "ebuilderform")
    } else {
        ("/api/workflow/core/form/field/manage/getFormFieldPage", "workflow")
    };
    let payload = json!({
        "pageNo": 1,
        "pageSize": 200,
        "module": module,
        "formFieldSearchEntity": {
            "isDelete": 0,
            "status": "enable",
            "formId": form_id,
        }
    });
    let raw = mask_value(&client.post_json_body(path, &payload)?);
    if let Some((cols, rows)) = extract_table(&raw) {
        Ok(json!({
            "form_id": form_id,
            "module": module,
            "total": rows.len(),
            "columns": cols.iter().map(|c| json!({"key": c.key, "label": c.title})).collect::<Vec<_>>(),
            "fields": rows.into_iter().map(|r| r.raw).collect::<Vec<_>>(),
        }))
    } else {
        Ok(clean_for_ai(&raw))
    }
}

/// E10 流程全景概览：一键获取流程基本信息、关联 formId、表单表结构（字段清单）、
/// 全部节点列表以及每个节点挂载的附加操作清单（含 actionName / open / triggerType / actionId）。
pub fn workflow_overview(
    client: &OaClient,
    workflow_id: &str,
    include_node_actions: bool,
) -> Result<Value> {
    let wf_id = workflow_id.trim();
    if wf_id.is_empty() {
        return Err(E9Error::MissingParam("workflowId".to_string()));
    }
    let wf_enc: String = url::form_urlencoded::byte_serialize(wf_id.as_bytes()).collect();

    // 1. 基础信息 + 关联表单 formId
    let base_info = client
        .get_json(&format!("/api/bs/workflow/pathdef/baseSet/getBaseInfo?workflowId={wf_enc}"))
        .ok()
        .map(|v| clean_for_ai(&mask_value(&v)));
    let relate_form = client
        .get_json(&format!("/api/bs/workflow/pathdef/baseSet/getRelateForm?workflowId={wf_enc}"))
        .ok();
    let form_id = relate_form
        .as_ref()
        .and_then(|v| v.pointer("/data/formId"))
        .and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .unwrap_or_default();

    // 2. 表单字段（表结构）
    let form_fields = if !form_id.is_empty() {
        get_form_fields(client, &form_id, false).ok()
    } else {
        None
    };

    // 3. 节点列表
    let nodes_raw = client
        .get_json(&format!(
            "/api/bs/workflow/pathdef/nodeBase/getNodeList?workflowId={wf_enc}&current=1&pageSize=100"
        ))
        .ok()
        .map(|v| mask_value(&v));

    let mut nodes_out = Vec::new();
    if let Some(ref nr) = nodes_raw {
        if let Some((_, rows)) = extract_table(nr) {
            for r in rows {
                let node_id = r
                    .raw
                    .get("id")
                    .or_else(|| r.raw.get("nodeId"))
                    .and_then(|v| match v {
                        Value::String(s) => Some(s.clone()),
                        Value::Number(n) => Some(n.to_string()),
                        _ => None,
                    })
                    .unwrap_or_default();
                let mut node_obj = json!({
                    "node_id": node_id,
                    "node": r.raw,
                });
                if include_node_actions && !node_id.is_empty() {
                    let act_payload = json!({
                        "workflowId": wf_id,
                        "triggerType": "all",
                        "objId": node_id,
                        "isNodeFlag": "1",
                    });
                    if let Ok(act_resp) = client.post_json_body(
                        "/api/bs/workflow/pathdef/addaction/getAddActionDataList",
                        &act_payload,
                    ) {
                        let cleaned = clean_for_ai(&mask_value(&act_resp));
                        let actions = cleaned
                            .pointer("/data/data")
                            .cloned()
                            .unwrap_or(Value::Array(Vec::new()));
                        if let Some(obj) = node_obj.as_object_mut() {
                            obj.insert("actions".to_string(), actions);
                        }
                    }
                }
                nodes_out.push(node_obj);
            }
        }
    }

    Ok(json!({
        "system_kind": "E10",
        "workflow_id": wf_id,
        "form_id": form_id,
        "base_info": base_info,
        "form_fields": form_fields,
        "nodes_count": nodes_out.len(),
        "nodes": nodes_out,
    }))
}

/// 列出 E10 表单的所有布局模板（返回 `layoutMultiId`、模板名称、PC/移动端等）。
///
/// `module` 支持 `"workflow"`（流程表单，默认）、`"ebuildercard"`（流程关联建模卡）、`"ebuilderform"`（建模表单）。
pub fn list_form_layouts(
    client: &OaClient,
    form_id: &str,
    workflow_id: Option<&str>,
    module: &str,
) -> Result<Value> {
    let form_id = form_id.trim();
    if form_id.is_empty() {
        return Err(E9Error::MissingParam("formId".to_string()));
    }
    let module = if module.trim().is_empty() {
        "workflow"
    } else {
        module.trim()
    };
    let path = match module {
        "ebuildercard" => "/api/ebuilder/flow/form/layout/list",
        "ebuilderform" => "/api/ebuilder/form/form/layout/list",
        _ => "/api/workflow/core/form/layout/list",
    };

    // 若传入 workflowId，先尝试从 pathLayoutManage/getLayoutInfoParams 收集布局 ID 列表
    let mut custom_param = serde_json::Map::new();
    if let Some(wf) = workflow_id.map(str::trim).filter(|s| !s.is_empty()) {
        custom_param.insert("workflowId".to_string(), Value::String(wf.to_string()));
        let wf_enc: String = url::form_urlencoded::byte_serialize(wf.as_bytes()).collect();
        if let Ok(params_resp) = client.get_json(&format!(
            "/api/bs/workflow/pathdef/pathLayoutManage/getLayoutInfoParams?terminalType=PC&workflowId={wf_enc}"
        )) {
            if let Some(ids) = params_resp.pointer("/data/layoutIds").and_then(Value::as_array) {
                custom_param.insert("layoutIds".to_string(), Value::Array(ids.clone()));
            }
        }
    }

    let payload = json!({
        "formId": form_id,
        "module": module,
        "pageNo": 1,
        "pageSize": 50,
        "customParam": Value::Object(custom_param),
    });
    let raw = mask_value(&client.post_json_body(path, &payload)?);
    Ok(clean_for_ai(&raw))
}

/// 获取 E10 表单指定布局模板（`layoutMultiId`）的完整 JS / CSS 源码。
///
/// 来源：`E10-表单布局和JS4.har` → `POST /api/workflow/core/form/builder/getFormLayout`
/// 自动提取 `data.formLayout.pageLayouts[].sourceCode.ecode`，进行 URL 解码并解析内部 JSON。
pub fn get_form_layout_js(
    client: &OaClient,
    form_id: &str,
    layout_multi_id: &str,
    workflow_id: Option<&str>,
    module: &str,
) -> Result<Value> {
    let form_id = form_id.trim();
    let layout_multi_id = layout_multi_id.trim();
    if form_id.is_empty() {
        return Err(E9Error::MissingParam("formId".to_string()));
    }
    if layout_multi_id.is_empty() {
        return Err(E9Error::MissingParam("layoutMultiId".to_string()));
    }
    let module = if module.trim().is_empty() {
        "workflow"
    } else {
        module.trim()
    };
    let form_enc: String = url::form_urlencoded::byte_serialize(form_id.as_bytes()).collect();
    let path = match module {
        "ebuilderform" => format!("/api/ebuilder/form/form/builder/getFormLayout?formId={form_enc}"),
        "ebuildercard" => format!("/api/ebuilder/flow/form/builder/getFormLayout?formId={form_enc}"),
        _ => format!("/api/workflow/core/form/builder/getFormLayout?formId={form_enc}"),
    };
    let wf_id = workflow_id.unwrap_or("").trim();
    let payload = json!({
        "formId": form_id,
        "module": module,
        "layoutId": "",
        "layoutMultiId": layout_multi_id,
        "customParam": {
            "wfSymbol": module,
            "type": "edit",
            "module": module,
            "layoutMultiId": layout_multi_id,
            "entrance": if wf_id.is_empty() { "" } else { "wfpath" },
            "workflowId": wf_id,
            "formId": form_id,
        }
    });
    let resp = mask_value(&client.post_json_body(&path, &payload)?);
    let data = resp.get("data").cloned().unwrap_or(Value::Null);
    let layout_name = data
        .pointer("/formLayoutMultiple/name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let terminal_type = data
        .pointer("/formLayoutMultiple/terminalType")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let mut scripts_out = Vec::new();
    if let Some(pages) = data.pointer("/formLayout/pageLayouts").and_then(Value::as_array) {
        for (idx, page) in pages.iter().enumerate() {
            let ecode_id = page
                .get("ecodeId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let raw_ecode = page
                .pointer("/sourceCode/ecode")
                .and_then(Value::as_str)
                .unwrap_or("");
            if raw_ecode.is_empty() {
                continue;
            }
            let decoded_str = percent_decode_utf8(raw_ecode);
            let parsed = serde_json::from_str::<Value>(&decoded_str).ok();
            let js_content = parsed
                .as_ref()
                .and_then(|v| v.pointer("/js/content").and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let css_content = parsed
                .as_ref()
                .and_then(|v| v.pointer("/css/content").and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            scripts_out.push(json!({
                "page_index": idx,
                "ecode_id": ecode_id,
                "js": if !js_content.is_empty() { js_content } else if parsed.is_none() { decoded_str } else { String::new() },
                "css": css_content,
            }));
        }
    }

    Ok(json!({
        "system_kind": "E10",
        "form_id": form_id,
        "layout_multi_id": layout_multi_id,
        "layout_name": layout_name,
        "terminal_type": terminal_type,
        "has_scripts": !scripts_out.is_empty(),
        "scripts": scripts_out,
    }))
}

fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

/// 桌面端与 MCP 统一参数化执行器：支持 E10 扁平流程列表、节点/附加操作/表结构/布局/JS 与 ecode 三级钻取。
pub fn execute_with_params(
    client: &OaClient,
    endpoint: &E10Endpoint,
    filters: &[(String, String)],
) -> Result<Value> {
    let param = |key: &str| -> String {
        filters
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.trim().to_string())
            .unwrap_or_default()
    };

    match endpoint.id {
        "e10.wf.list" => {
            let kw = param("keyword").to_lowercase();
            let raw = execute_endpoint(client, endpoint, None)?;
            let mut flat = Vec::new();
            let groups = raw
                .pointer("/data/datas")
                .or_else(|| raw.get("data"))
                .and_then(Value::as_array);
            if let Some(groups) = groups {
                for g in groups {
                    let type_name = g
                        .get("typeName")
                        .or_else(|| g.get("title"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if let Some(children) = g.get("children").and_then(Value::as_array) {
                        for wf in children {
                            let id = wf
                                .get("id")
                                .and_then(|v| match v {
                                    Value::String(s) => Some(s.clone()),
                                    Value::Number(n) => Some(n.to_string()),
                                    _ => None,
                                })
                                .unwrap_or_default();
                            let title = wf
                                .get("title")
                                .or_else(|| wf.get("defaultWorkflowName"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let status = wf
                                .get("status")
                                .and_then(|v| match v {
                                    Value::String(s) => Some(s.clone()),
                                    Value::Number(n) => Some(n.to_string()),
                                    _ => None,
                                })
                                .unwrap_or_default();
                            if !kw.is_empty() {
                                let hay = format!("{id} {title} {type_name}").to_lowercase();
                                if !hay.contains(&kw) {
                                    continue;
                                }
                            }
                            flat.push(json!({
                                "id": id,
                                "title": title,
                                "typeName": type_name,
                                "status": if status == "1" { "有效" } else { status.as_str() },
                                "raw_status": status,
                            }));
                        }
                    }
                }
            }
            Ok(json!({
                "data": {
                    "columns": [
                        {"dataIndex": "title", "title": "流程名称"},
                        {"dataIndex": "typeName", "title": "流程分类"},
                        {"dataIndex": "id", "title": "流程 ID"},
                        {"dataIndex": "status", "title": "状态"},
                    ],
                    "datas": flat,
                }
            }))
        }
        "e10.wf.baseinfo" => {
            let wf_id = param("workflowId");
            if wf_id.is_empty() {
                return Err(E9Error::MissingParam("workflowId".to_string()));
            }
            let wf_enc: String = url::form_urlencoded::byte_serialize(wf_id.as_bytes()).collect();
            let base = mask_value(&client.get_json(&format!(
                "/api/bs/workflow/pathdef/baseSet/getBaseInfo?workflowId={wf_enc}"
            ))?);
            let form_id = resolve_form_id_for_workflow(client, &wf_id).unwrap_or_default();
            Ok(json!({
                "workflowId": wf_id,
                "formId": form_id,
                "baseInfo": clean_for_ai(&base),
            }))
        }
        "e10.wf.nodes" => {
            let wf_id = param("workflowId");
            if wf_id.is_empty() {
                return Err(E9Error::MissingParam("workflowId".to_string()));
            }
            let wf_enc: String = url::form_urlencoded::byte_serialize(wf_id.as_bytes()).collect();
            let raw = mask_value(&client.get_json(&format!(
                "/api/bs/workflow/pathdef/nodeBase/getNodeList?workflowId={wf_enc}&current=1&pageSize=100"
            ))?);
            Ok(clean_for_ai(&raw))
        }
        "e10.wf.node.actions" => {
            let wf_id = param("workflowId");
            let node_id = param("nodeId");
            if wf_id.is_empty() {
                return Err(E9Error::MissingParam("workflowId".to_string()));
            }
            if node_id.is_empty() {
                return Err(E9Error::MissingParam("nodeId".to_string()));
            }
            let payload = json!({
                "workflowId": wf_id,
                "triggerType": "all",
                "objId": node_id,
                "isNodeFlag": "1",
            });
            let raw = mask_value(&client.post_json_body(
                "/api/bs/workflow/pathdef/addaction/getAddActionDataList",
                &payload,
            )?);
            let items = raw
                .pointer("/data/data")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let rows: Vec<Value> = items
                .into_iter()
                .map(|item| {
                    let cleaned = clean_for_ai(&item);
                    let open = cleaned.get("open").and_then(Value::as_bool).unwrap_or(false);
                    json!({
                        "actionName": cleaned.get("actionName").cloned().unwrap_or(Value::String(String::new())),
                        "triggerType": cleaned.get("triggerType").cloned().unwrap_or(Value::String(String::new())),
                        "enabled": if open { "启用" } else { "停用" },
                        "actionId": cleaned.get("actionId").cloned().unwrap_or(Value::String(String::new())),
                        "actionType": cleaned.get("actionType").cloned().unwrap_or(Value::Null),
                        "detail": cleaned,
                    })
                })
                .collect();
            Ok(json!({
                "data": {
                    "columns": [
                        {"dataIndex": "actionName", "title": "操作名称"},
                        {"dataIndex": "triggerType", "title": "触发时机"},
                        {"dataIndex": "enabled", "title": "状态"},
                        {"dataIndex": "actionId", "title": "Action ID"},
                        {"dataIndex": "actionType", "title": "类型"},
                    ],
                    "datas": rows,
                }
            }))
        }
        "e10.wf.fields" => {
            let mut form_id = param("formId");
            let wf_id = param("workflowId");
            if form_id.is_empty() && !wf_id.is_empty() {
                form_id = resolve_form_id_for_workflow(client, &wf_id)?;
            }
            if form_id.is_empty() {
                return Err(E9Error::MissingParam("workflowId 或 formId".to_string()));
            }
            let res = get_form_fields(client, &form_id, false)?;
            // 兼容桌面端表格展示
            let fields = res.get("fields").cloned().unwrap_or(Value::Array(Vec::new()));
            Ok(json!({
                "formId": form_id,
                "data": {
                    "columns": [
                        {"dataIndex": "title", "title": "字段显示名"},
                        {"dataIndex": "dataKey", "title": "数据库字段名"},
                        {"dataIndex": "type", "title": "字段类型"},
                        {"dataIndex": "id", "title": "字段 ID"},
                    ],
                    "datas": fields,
                }
            }))
        }
        "e10.ebuilder.fields" => {
            let form_id = param("formId");
            if form_id.is_empty() {
                return Err(E9Error::MissingParam("formId".to_string()));
            }
            let res = get_form_fields(client, &form_id, true)?;
            let fields = res.get("fields").cloned().unwrap_or(Value::Array(Vec::new()));
            Ok(json!({
                "formId": form_id,
                "data": {
                    "columns": [
                        {"dataIndex": "title", "title": "字段显示名"},
                        {"dataIndex": "dataKey", "title": "数据库字段名"},
                        {"dataIndex": "type", "title": "字段类型"},
                        {"dataIndex": "id", "title": "字段 ID"},
                    ],
                    "datas": fields,
                }
            }))
        }
        "e10.wf.layouts" => {
            let mut form_id = param("formId");
            let wf_id = param("workflowId");
            let module = {
                let m = param("module");
                if m.is_empty() { "workflow".to_string() } else { m }
            };
            if form_id.is_empty() && !wf_id.is_empty() {
                form_id = resolve_form_id_for_workflow(client, &wf_id)?;
            }
            if form_id.is_empty() {
                return Err(E9Error::MissingParam("workflowId 或 formId".to_string()));
            }
            let wf_opt = if wf_id.is_empty() { None } else { Some(wf_id.as_str()) };
            let raw = list_form_layouts(client, &form_id, wf_opt, &module)?;
            let mut rows = Vec::new();
            if let Some((_, extracted)) = extract_table(&raw) {
                for r in extracted {
                    let mut obj = r.raw;
                    if let Some(m) = obj.as_object_mut() {
                        m.entry("formId".to_string())
                            .or_insert_with(|| Value::String(form_id.clone()));
                    }
                    rows.push(obj);
                }
            }
            Ok(json!({
                "formId": form_id,
                "module": module,
                "data": {
                    "columns": [
                        {"dataIndex": "name", "title": "布局名称"},
                        {"dataIndex": "terminalType", "title": "终端"},
                        {"dataIndex": "id", "title": "布局 ID (layoutMultiId)"},
                        {"dataIndex": "formId", "title": "表单 ID"},
                    ],
                    "datas": rows,
                },
                "raw_layouts": raw,
            }))
        }
        "e10.form.js" => {
            let form_id = param("formId");
            let layout_multi_id = param("layoutMultiId");
            let wf_id = param("workflowId");
            let module = {
                let m = param("module");
                if m.is_empty() { "workflow".to_string() } else { m }
            };
            let wf_opt = if wf_id.is_empty() { None } else { Some(wf_id.as_str()) };
            get_form_layout_js(client, &form_id, &layout_multi_id, wf_opt, &module)
        }
        "e10.wf.overview" => {
            let wf_id = param("workflowId");
            workflow_overview(client, &wf_id, true)
        }
        "e10.ecode.projects" => {
            let kw = param("keyword");
            let kw_enc: String = url::form_urlencoded::byte_serialize(kw.as_bytes()).collect();
            let raw = mask_value(&client.get_json(&format!(
                "/api/ecode/project/searchAll?name={kw_enc}&systemProject=false&page=1&size=100"
            ))?);
            Ok(clean_for_ai(&raw))
        }
        "e10.ecode.tree" => {
            let pid = param("parentId");
            if pid.is_empty() {
                return Err(E9Error::MissingParam("parentId".to_string()));
            }
            let pid_enc: String = url::form_urlencoded::byte_serialize(pid.as_bytes()).collect();
            let raw = mask_value(
                &client.get_json(&format!("/api/ecode/tree/list?parentId={pid_enc}"))?,
            );
            let mut rows = Vec::new();
            if let Some(folders) = raw.pointer("/data/folders").and_then(Value::as_array) {
                for f in folders {
                    let mut obj = clean_for_ai(f);
                    if let Some(m) = obj.as_object_mut() {
                        m.insert("nodeType".to_string(), Value::String("📁 文件夹".to_string()));
                    }
                    rows.push(obj);
                }
            }
            if let Some(codes) = raw.pointer("/data/codes").and_then(Value::as_array) {
                for c in codes {
                    let mut obj = clean_for_ai(c);
                    if let Some(m) = obj.as_object_mut() {
                        m.insert("nodeType".to_string(), Value::String("📄 代码文件".to_string()));
                    }
                    rows.push(obj);
                }
            }
            Ok(json!({
                "parentId": pid,
                "data": {
                    "columns": [
                        {"dataIndex": "nodeType", "title": "类型"},
                        {"dataIndex": "name", "title": "名称"},
                        {"dataIndex": "id", "title": "ID"},
                    ],
                    "datas": rows,
                }
            }))
        }
        "e10.ecode.code" => {
            let id = param("id");
            get_ecode_file(client, &id)
        }
        "e10.tenants" => {
            let tenants = list_tenants(client)?;
            let rows: Vec<Value> = tenants
                .iter()
                .map(|t| {
                    json!({
                        "tenantName": t.tenant_name,
                        "tenantKey": t.tenant_key,
                        "employeeId": t.employee_id,
                        "cid": t.cid,
                        "current": if t.current { "当前租户" } else { "" },
                    })
                })
                .collect();
            Ok(json!({
                "data": {
                    "columns": [
                        {"dataIndex": "tenantName", "title": "租户名称"},
                        {"dataIndex": "tenantKey", "title": "Tenant Key"},
                        {"dataIndex": "employeeId", "title": "员工 ID"},
                        {"dataIndex": "current", "title": "状态"},
                    ],
                    "datas": rows,
                }
            }))
        }
        _ => execute_endpoint(client, endpoint, None),
    }
}

fn resolve_form_id_for_workflow(client: &OaClient, wf_id: &str) -> Result<String> {
    let wf_enc: String = url::form_urlencoded::byte_serialize(wf_id.as_bytes()).collect();
    let resp = client.get_json(&format!(
        "/api/bs/workflow/pathdef/baseSet/getRelateForm?workflowId={wf_enc}"
    ))?;
    resp.pointer("/data/formId")
        .and_then(|v| match v {
            Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .ok_or(E9Error::UnexpectedResponse)
}

/// 列出 E10 e-code 项目列表（`parent_id` 为空）或展开指定项目/文件夹的子目录与代码文件（`parent_id` 非空）。
///
/// 来源：`E10-4.har` + `E10-5.har`：
/// - `GET /api/ecode/project/searchAll?name=<kw>&systemProject=false&page=1&size=100`
/// - `GET /api/ecode/tree/list?parentId=<id>`
pub fn list_ecode(client: &OaClient, parent_id: Option<&str>, keyword: &str) -> Result<Value> {
    if let Some(pid) = parent_id.map(str::trim).filter(|s| !s.is_empty()) {
        let pid_enc: String = url::form_urlencoded::byte_serialize(pid.as_bytes()).collect();
        let raw = mask_value(
            &client.get_json(&format!("/api/ecode/tree/list?parentId={pid_enc}"))?,
        );
        return Ok(json!({
            "system_kind": "E10",
            "parent_id": pid,
            "tree": clean_for_ai(&raw),
            "hint": "folders[].id 可继续作为 parent_id 递归展开；codes[].id 传给 e10_get_ecode 读取完整源码。",
        }));
    }
    let kw_enc: String = url::form_urlencoded::byte_serialize(keyword.trim().as_bytes()).collect();
    let projects = mask_value(&client.get_json(&format!(
        "/api/ecode/project/searchAll?name={kw_enc}&systemProject=false&page=1&size=100"
    ))?);
    let sys_info = client
        .get_json("/api/ecode/setting/sysInfo")
        .ok()
        .map(|v| clean_for_ai(&mask_value(&v)));
    Ok(json!({
        "system_kind": "E10",
        "projects": clean_for_ai(&projects),
        "sys_info": sys_info,
        "hint": "请从 projects.data.list[].id 取项目 ID 作为 parent_id 再次调用 e10_list_ecode 展开项目文件树。",
    }))
}

/// 读取单个 E10 e-code 源码文件完整内容（`GET /api/ecode/code/getById/<id>`）。
///
/// E10 服务端返回的 `data.content` 为 Base64 编码，本函数自动解码为可读 UTF-8 源码。
pub fn get_ecode_file(client: &OaClient, code_id: &str) -> Result<Value> {
    let cid = code_id.trim();
    if cid.is_empty() {
        return Err(E9Error::MissingParam("id".to_string()));
    }
    let cid_enc: String = url::form_urlencoded::byte_serialize(cid.as_bytes()).collect();
    let mut cleaned = clean_for_ai(&mask_value(
        &client.get_json(&format!("/api/ecode/code/getById/{cid_enc}"))?,
    ));
    let mut decoded_content = String::new();
    let mut file_name = String::new();
    if let Some(data_obj) = cleaned.get_mut("data").and_then(Value::as_object_mut) {
        if let Some(n) = data_obj.get("name").and_then(Value::as_str) {
            file_name = n.to_string();
        }
        if let Some(raw_b64) = data_obj.get("content").and_then(Value::as_str) {
            decoded_content = decode_base64_utf8_if_valid(raw_b64);
            data_obj.insert(
                "content".to_string(),
                Value::String(decoded_content.clone()),
            );
        }
    }
    Ok(json!({
        "system_kind": "E10",
        "id": cid,
        "name": file_name,
        "content": decoded_content,
        "meta": cleaned.get("data").cloned().unwrap_or(Value::Null),
    }))
}

fn decode_base64_utf8_if_valid(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // 若已明显包含换行或代码符号（非纯 Base64），直接原样返回
    if trimmed.contains('\n') || trimmed.contains(' ') {
        return input.to_string();
    }
    match BASE64.decode(trimmed.as_bytes()) {
        Ok(bytes) => String::from_utf8(bytes).unwrap_or_else(|_| input.to_string()),
        Err(_) => input.to_string(),
    }
}
