//! 输入框里按 Esc 时发一条消息（输入行用它把草稿恢复成已保存的值）。
//!
//! iced 的 text_input 聚焦时收到 Escape 会自己失焦并捕获这次事件，没聚焦时不碰它
//! （iced_widget 0.14 text_input.rs 的 `Named::Escape` 分支）。所以“这次 Escape 被
//! 里面的内容捕获了”就等于“刚才有输入框在编辑”，不需要另外记录焦点状态。

#[cfg(test)]
mod tests {

}
