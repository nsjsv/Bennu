//! 对照两台设备的图标（[`bennu_theme::verification_icons`]）：画到时才解析，之后留着。

use std::cell::RefCell;
use std::collections::HashMap;

use tondo_ui::Icon;

#[derive(Default)]
pub struct VerificationIcons {
    parsed: RefCell<HashMap<usize, Icon>>,
}

impl VerificationIcons {
    pub fn icon(&self, index: usize) -> Icon {
        self.parsed
            .borrow_mut()
            .entry(index)
            .or_insert_with(|| parse(index))
            .clone()
    }
}

#[allow(clippy::disallowed_methods, reason = "程序自带的图标 SVG")]
fn parse(index: usize) -> Icon {
    let svg = bennu_theme::verification_icons::svg(index);
    Icon::Svg(tondo::Svg::parse(svg.as_bytes()).expect("测试里每一个都解析过"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_of_the_alphabet_can_be_drawn() {
        let icons = VerificationIcons::default();
        for index in 0..bennu_theme::verification_icons::count() {
            let Icon::Svg(svg) = icons.icon(index) else {
                panic!("第 {index} 个不是图形");
            };
            let drawn = svg.render(24, 24);
            assert!(
                drawn.premultiplied_pixels().iter().any(|byte| *byte > 0),
                "第 {index} 个画出来是空的"
            );
        }
    }
}
