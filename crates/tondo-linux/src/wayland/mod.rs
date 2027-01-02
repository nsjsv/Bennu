//! Wayland 后端。

mod access;
mod activation;
mod awake;
mod export;
mod icon;
mod input;
mod key_repeat;
mod output;
mod parent;
mod popups;
mod present;
mod primary;
mod regions;
mod scale;
mod shared_images;
mod text_input;
mod toplevel;
mod transfer;
mod window;

pub(crate) use window::{connect, run};
