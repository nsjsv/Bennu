//! Tondo 的 Wayland 平台层。只有这个 crate 碰 Wayland；应用只实现 [`tondo::Application`]。

mod decoration;
mod input;
mod popups;
mod present;
mod regions;
mod scale;
mod text_input;
mod transfer;
mod window;

use smithay_client_toolkit::reexports::calloop;
use smithay_client_toolkit::shm::CreatePoolError;
use wayland_client::globals::{BindError, GlobalError};
use wayland_client::ConnectError;

pub use window::run;

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("连不上 Wayland 合成器：{0}")]
    Connect(#[from] ConnectError),
    #[error("读 Wayland 全局对象失败：{0}")]
    Globals(#[from] GlobalError),
    #[error("合成器缺少必需的接口：{0}")]
    MissingGlobal(#[from] BindError),
    #[error("事件循环出错：{0}")]
    EventLoop(#[from] calloop::Error),
    #[error("建共享内存失败：{0}")]
    SharedMemory(#[from] CreatePoolError),
}
