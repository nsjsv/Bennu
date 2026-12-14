//! X11 后端。

mod access;
mod atoms;
mod client;
mod clipboard;
mod dnd;
mod frame;
mod ime;
mod input;
mod output;
mod popups;
mod present;
mod state;
mod window;

pub(crate) use client::run;
