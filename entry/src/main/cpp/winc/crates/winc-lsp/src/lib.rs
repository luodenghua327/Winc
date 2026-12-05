//! 按需启动的语言服务器客户端。进程、消息编码与解码均在后台线程运行。

mod client;
mod json;
mod position;
mod protocol;
mod server;
mod transport;

pub use client::{Client, DocumentChanges, Event, Request, RequestError, RequestId, Response};
pub use position::{Change, Position, PositionEncoding, Range};
pub use protocol::*;
pub use server::{
    SERVERS, Server, file_path, file_uri, language_id, root_for, root_markers, server_with_command,
    servers_for,
};
