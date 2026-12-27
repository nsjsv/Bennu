//! 标签在界面上的样子：颜色、文件名旁的小圆点、列出来的文字。标签（名字 + 颜色）只存在文件上
//! （`file_core::tags`），这里只管怎么画。

use bennu_tondo::theme::tag_dot;
use file_core::{Tag, TagColor};
use tondo_ui::{container, dots, item, row, tooltip, wrap, Align, Corner, Element, Tone};

/// 颜色、圆点的画法和选择窗共用（`bennu_preview::tag_looks`）。
pub(crate) use bennu_preview::tag_looks::TagColorLook;

/// 新建的标签轮流取的颜色；灰色是没记颜色的（别的程序写的）。
const ROTATION: [TagColor; 6] = [
    TagColor::Red,
    TagColor::Orange,
    TagColor::Yellow,
    TagColor::Green,
    TagColor::Blue,
    TagColor::Purple,
];

/// 新标签的颜色：已知标签里还没用过的第一个；都用过了按已有个数轮下去。
pub(crate) fn next_color(known: &[Tag]) -> TagColor {
    ROTATION
        .into_iter()
        .find(|color| !known.iter().any(|tag| tag.color == *color))
        .unwrap_or(ROTATION[known.len() % ROTATION.len()])
}

/// 标签名用顿号（英文逗号）连起来：列表的标签列、信息面板、属性窗口同一种写法。
pub(crate) fn tag_names_text(tags: &[Tag]) -> String {
    tags.iter()
        .map(|tag| tag.name.as_str())
        .collect::<Vec<_>>()
        .join(&tr!(", "))
}

/// 几个标签，一个一小块，圆点加名字，放不下折行。
pub(crate) fn tag_blocks<S: 'static>(tags: &[Tag]) -> Element<S> {
    let blocks = tags.iter().map(|tag| {
        let block = tondo_ui::tag(tag.name.as_str()).dot(tag_dot(tag.color));
        Element::from(block).key(tag.identity())
    });
    wrap(blocks.collect()).gap(6.0).into()
}

/// 挑颜色的一个圆点占多大一块（逻辑像素），地方够的时候。
pub(crate) const COLOR_BUTTON: f32 = 26.0;

/// 一排颜色，每个占 `width` 宽，点一个交给 `on_pick`；`picked` 那个垫着选中的底，指针停上去说是什么颜色。旁边正打着字的
/// 接着打。
pub(crate) fn color_buttons<S: 'static>(
    colors: &[TagColor],
    picked: Option<TagColor>,
    width: f32,
    on_pick: impl Fn(&mut S, TagColor) + Clone + 'static,
) -> Element<S> {
    let buttons = colors.iter().map(|&color| {
        let dot = container(dots(vec![tag_dot(color)]))
            .center()
            .width(width)
            .height(COLOR_BUTTON)
            .corner(Corner::Control);
        let dot = match picked == Some(color) {
            true => dot.background(Tone::AccentSoft),
            false => dot,
        };
        let on_pick = on_pick.clone();
        let button = item(dot)
            .keep_focus()
            .on_press(move |app: &mut S| on_pick(app, color));
        tooltip(button, color.label()).into()
    });
    row(buttons.collect()).align(Align::Center).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(name: &str, color: TagColor) -> Tag {
        Tag {
            name: file_core::TagName::parse(name).unwrap(),
            color,
        }
    }

    #[test]
    fn new_tags_take_the_first_unused_color_then_go_round() {
        let mut known = Vec::new();
        assert_eq!(next_color(&known), TagColor::Red);
        known.extend([tag("a", TagColor::Red), tag("b", TagColor::Yellow)]);
        assert_eq!(next_color(&known), TagColor::Orange);
        for (name, color) in [
            ("c", TagColor::Orange),
            ("d", TagColor::Green),
            ("e", TagColor::Blue),
            ("f", TagColor::Purple),
        ] {
            known.push(tag(name, color));
        }
        assert_eq!(next_color(&known), TagColor::Red);
        known.push(tag("g", TagColor::Red));
        assert_eq!(next_color(&known), TagColor::Orange);
    }
}
