//! 测试里核对给读屏软件的树：每画一帧查一遍。

use tondo::accesskit::{Role, TreeUpdate};

/// 挤得比这还小（物理像素）的，里面的字已经没有地方了，念不出名字不算。
const SQUEEZED: f64 = 8.0;

/// 读屏那边收得下（编号撞了、焦点指着没报的控件，它的库当场崩掉，整个程序跟着没），能按、能拖的都念得出是什么。
pub fn check_readable(update: TreeUpdate) {
    for (_, node) in &update.nodes {
        let operated = matches!(
            node.role(),
            Role::Button
                | Role::CheckBox
                | Role::RadioButton
                | Role::Slider
                | Role::Switch
                | Role::Tab
                | Role::ComboBox
                | Role::TextInput
                | Role::PasswordInput
                | Role::MultilineTextInput
        );
        // 框里那句灰字提示也会念。
        let named = [node.label(), node.placeholder()]
            .into_iter()
            .flatten()
            .any(|name| !name.trim().is_empty());
        let bounds = node.bounds().unwrap_or_default();
        let squeezed = bounds.width().min(bounds.height()) < SQUEEZED;
        assert!(
            named || squeezed || !operated,
            "{:?} 没有名字，在 {bounds:?}",
            node.role(),
        );
    }
    accesskit_consumer::Tree::new(update, true);
}
