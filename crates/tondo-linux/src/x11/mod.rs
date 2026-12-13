//! X11 后端。

mod access;
mod atoms;
mod client;
mod clipboard;
mod dnd;
mod ime;
mod input;
mod output;
mod popups;
mod present;
mod window;

pub(crate) use client::run;
