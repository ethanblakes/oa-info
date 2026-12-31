//! 内置 MCP (Model Context Protocol) Streamable HTTP 服务。
//!
//! 拆分为四个职责清晰的子模块：
//! - [`registry`]：线程安全连接注册表、客户卡片、审批队列与代码仓认证；
//! - [`server`]：回环 HTTP/1.1 传输层（含 Host/Origin 防护、chunked 解析与并发上限）与 JSON-RPC 路由；
//! - [`tools`]：MCP 工具 Schema 定义与调用分发；
//! - [`guide`]：查询目录描述与调用指南。

mod guide;
mod registry;
mod server;
mod tools;

pub use registry::{
    short_conn_error, BusinessApprovalKind, ConnectionBackend, LiveConnection, McpRegistry,
    RepoAuthKind, SvnAuthSubmission, SvnAuthTicket,
};
pub use server::{start_server, McpServerInfo};