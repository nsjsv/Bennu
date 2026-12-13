//! Wayland 后端。

mod access;
mod decoration;
mod input;
mod output;
mod popups;
mod present;
mod regions;
mod scale;
mod text_input;
mod toplevel;
mod transfer;
mod window;

pub(crate) use window::run;
