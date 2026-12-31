//! e9-core —— 泛微 E9 登录协议核心库。
//!
//! 同步 API，无 GUI 依赖；由 e9-app 在 GPUI BackgroundExecutor 线程中调用。
//! 模块划分（tech-design §四）：
//! - [`error`]：错误类型与简体中文可操作提示
//! - [`config`]：非敏感配置（config.json 原子读写，禁止任何凭证字段）
//! - [`secrets`]：OS 钥匙串封装 + 内存降级（凭证唯一落盘通道）
//! - [`cookies`]：会话 Cookie jar（reqwest CookieStore 实现 + 导入导出）
//! - [`tls`]：严格证书校验 + 指纹固定 + TOFU 捕获
//! - [`http`]：OaClient（请求头/手动重定向/状态码语义）
//! - [`rsa`]：登录 RSA 变换（分段 PKCS1v15）
//! - [`protocol`]：六个协议端点 + 能力边界判定
//! - [`login`]：LoginEngine（prepare/submit + 失败护栏）
//! - [`session`]：EnvSession + B+C 启动编排 + 登出/401
//! - [`query`]：只读查询类型契约/敏感掩码/静态目录/解析与通用执行器（v2 查询工作台）
//!
//! 安全约定：密码/Cookie 只经 [`secrets`] 进出钥匙串；任何日志不得包含凭证值。

pub mod captcha_ai;
pub mod config;
pub mod cookies;
pub mod e10;
pub mod error;
pub mod git;
pub mod http;
pub mod log;
pub mod login;
pub mod protocol;
pub mod query;
pub mod rsa;
pub mod secrets;
pub mod session;
pub mod snapshot;
pub mod svn;
pub mod tls;
pub mod updater;
pub mod write_ops;

pub use config::{AppConfig, Environment};
pub use cookies::SessionJar;
pub use error::{E9Error, RejectReason, Result};
pub use http::{OaClient, OaResponse};
pub use login::{LoginEngine, PrepareOutcome};
pub use protocol::{Account, Captcha, CheckLoginResult, LoginSetting};
pub use query::{
    Category, Column, ExecuteRequest, ParamKind, ParamSpec, Pipeline, QueryItem, QueryOutcome,
    TableRow,
};
pub use rsa::RsaInfo;
pub use secrets::{SecretKind, SecretStore};
/// 重新导出 `serde_json`：e9-app 未直接声明该依赖，复用 core 的同一 crate 实例以保持类型一致。
pub use serde_json;
pub use session::{EnvSession, ReloginCoordinator, SilentReloginOutcome, StartupOutcome};
pub use tls::TrustMode;
