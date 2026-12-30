#![allow(clippy::manual_clamp)]

pub mod buffer;
pub mod clean_up;
pub mod core;
pub mod counter;
pub mod dap_types;
pub mod disk;
pub mod file;
pub mod file_line;
pub mod github;
mod parse;
pub mod plugin;
pub mod proxy;
pub mod source_control;
pub mod stdio;
pub mod style;
pub mod terminal;

pub use parse::{Call, RequestId, RpcObject};
use serde::{Deserialize, Serialize};
pub use stdio::stdio_transport;

#[derive(Debug)]
pub enum RpcMessage<Req, Notif, Resp> {
    Request(RequestId, Req),
    Response(RequestId, Resp),
    Notification(Notif),
    Error(RequestId, RpcError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    /// The code of an autosave that would write a file another program has deleted.
    pub const FILE_DELETED: i64 = 1;
}
