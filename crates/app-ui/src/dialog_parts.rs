//! 主窗口和小窗口的对话框里都有的几样。

use tondo_ui::{fill, paragraph, row, space, Element, Tone};

/// 对话框底下一排按钮，靠右。
pub(crate) fn actions<S: 'static>(buttons: Vec<Element<S>>) -> Element<S> {
    let mut all = vec![Element::from(space(fill(), 0))];
    all.extend(buttons);
    row(all).gap(8.0).into()
}

/// 框里说明的一句话：折行，要紧的常在句尾，不能省略掉。
pub(crate) fn hint<S: 'static>(line: String) -> Element<S> {
    paragraph(line).tone(Tone::Muted).into()
}
