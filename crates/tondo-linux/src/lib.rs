//! Tondo 的 Linux 平台层：Wayland、X11 两个后端。只有这个 crate 碰窗口系统；应用只实现
//! [`tondo::Application`]。

mod access;
mod bus;
mod cursor;
mod decoration;
mod drop_reading;
mod gpu;
mod icon;
mod inhibit;
mod keys;
mod launch;
mod parent;
mod pixels;
mod settings;
mod transfer;
mod tray;
mod tray_menu;
mod wakeup;
mod wayland;
mod x11;

use smithay_client_toolkit::shm::CreatePoolError;
use tondo::Application;
use wayland_client::backend::protocol::ProtocolError;
use wayland_client::globals::{BindError, GlobalError};
use wayland_client::ConnectError;

/// 跑应用，直到它窗口一个都不报、也没有托盘图标了（或者要退出）。Wayland 会话里走 Wayland（经 XWayland 的
/// X11 窗口没有分数缩放，字发虚），不然走 X11。
pub fn run(app: Box<dyn Application>, app_id: &str) -> Result<(), RunError> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        match wayland::connect() {
            Ok(session) => return wayland::run(session, app, app_id),
            // 留下的 WAYLAND_DISPLAY 已经失效（换了会话、经 ssh、换了用户）、合成器太老缺开窗口的接口：
            // 应用还没碰，有 X 就改走 X11，总比打不开强。
            Err(error) if std::env::var_os("DISPLAY").is_some() => {
                eprintln!("Wayland 用不了，改走 X11：{error}");
            }
            Err(error) => return Err(error),
        }
    }
    x11::run(app, app_id)
}

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("连不上 Wayland 合成器：{0}")]
    Connect(#[from] ConnectError),
    #[error("读 Wayland 全局对象失败：{0}")]
    Globals(#[from] GlobalError),
    #[error("合成器缺少必需的接口：{0}")]
    MissingGlobal(#[from] BindError),
    #[error("合成器断开了连接：{0}")]
    Protocol(#[from] ProtocolError),
    #[error("事件循环出错：{0}")]
    EventLoop(#[from] calloop::Error),
    #[error("建共享内存失败：{0}")]
    SharedMemory(#[from] CreatePoolError),
    #[error("连不上 X 服务器：{0}")]
    X11Connect(#[from] x11rb::errors::ConnectError),
    #[error("和 X 服务器之间出错：{0}")]
    X11(#[from] x11rb::errors::ReplyOrIdError),
}

impl From<x11rb::errors::ConnectionError> for RunError {
    fn from(error: x11rb::errors::ConnectionError) -> Self {
        Self::X11(error.into())
    }
}

impl From<x11rb::errors::ReplyError> for RunError {
    fn from(error: x11rb::errors::ReplyError) -> Self {
        Self::X11(error.into())
    }
}
