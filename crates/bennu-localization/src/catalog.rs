//! 文案表：每条是（英文句式，中文句式），英文句式就是 `tr!` 的消息 ID。按界面区域
//! 分文件；同一句英文全表只能出现一次（`message_tests` 检查）。

mod actions;
mod common;
mod files;
mod operations;
mod picker;
mod preview;
mod search;
mod settings;
mod super_box;
mod tags;
mod tools;
mod transfer;

pub(crate) const TABLES: &[&[(&str, &str)]] = &[
    actions::ENTRIES,
    common::ENTRIES,
    files::ENTRIES,
    operations::ENTRIES,
    picker::ENTRIES,
    preview::ENTRIES,
    search::ENTRIES,
    settings::ENTRIES,
    super_box::ENTRIES,
    tags::ENTRIES,
    tools::ENTRIES,
    transfer::ENTRIES,
];
