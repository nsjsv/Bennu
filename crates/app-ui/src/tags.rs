//! 标签在界面上的样子：颜色、文件名旁的小圆点、列出来的文字。标签（名字 + 颜色）只存在文件上
//! （`file_core::tags`），这里只管怎么画。

use file_core::{Tag, TagColor};

/// 颜色、圆点的画法和选择窗共用（`bennu_preview::tag_looks`）。
pub(crate) use bennu_preview::tag_looks::{
    tag_color_cluster, tag_dot, tag_dots, TagColorLook, TAG_DOT_SIZE,
};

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
