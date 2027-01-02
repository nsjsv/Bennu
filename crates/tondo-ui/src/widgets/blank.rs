//! 空着的地方正中写的（空文件夹、没搜到、没选东西、打不开）：一个大图标，一句为什么空着，下面是补充的话和能做的事。

use super::icon::{icon, Icon};
use super::layout::{column, container};
use super::text_block::paragraph;
use crate::element::Element;
use crate::theme::Tone;
use crate::units::{fill, Align, Edges};

/// 图标多大，一样样之间隔多远，一行最宽多宽，离边至少多远（逻辑像素）。
const ICON: f32 = 40.0;
const GAP: f32 = 12.0;
const WIDEST: f32 = 340.0;
const INSET: f32 = 16.0;

/// 占满给的地方，`symbol`、`why` 和 `below` 从上到下放在正中。
pub fn blank<S: 'static>(
    symbol: Icon,
    why: impl Into<String>,
    below: Vec<Element<S>>,
) -> Element<S> {
    let mut lines: Vec<Element<S>> = vec![
        icon(symbol).size(ICON).tone(Tone::Faint).into(),
        blank_line(why),
    ];
    lines.extend(below);
    let lines = column(lines).gap(GAP).align(Align::Center);
    container(container(lines).width(fill()).max_width(WIDEST))
        .padding(Edges::all(INSET))
        .center()
        .width(fill())
        .height(fill())
        .into()
}

/// 那里的一行灰字，长了居中折行。
pub fn blank_line<S: 'static>(line: impl Into<String>) -> Element<S> {
    paragraph(line)
        .tone(Tone::Muted)
        .align(Align::Center)
        .into()
}
