//! 只读、能选中复制的文字（信息面板的值）。
//!
//! 看上去就是一段普通文字：没有底色、边框和内边距，字号、行高、折行都跟 `text` 一样。
//! 鼠标拖选、双击选词、Shift+点击或方向键扩选、Ctrl+A 全选、Ctrl+C 复制都是 iced
//! `TextEditor` 自带的；选好的文字照输入框的规矩进 PRIMARY（外面包的 `PrimarySelection`）。




#[cfg(test)]
#[path = "selectable_text_tests.rs"]
mod tests;
