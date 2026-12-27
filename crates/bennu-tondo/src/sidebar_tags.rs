//! 侧栏「标签」一组里的一行：同名不同色的圆点交叠成一簇、名字、带着它的有几个，有下层时右边一个箭头。主窗口和文件选择窗口
//! 画的一样。

use bennu_sidebar::{TagFold, TagTreeRow};
use tondo_ui::{
    icon_button, nav_entry, row, space, text, Align, Icon, NavEntry, NavMark, TextSize, Tone,
};

use crate::theme::tag_dot;

/// 一簇最多几个点。
const CLUSTER_DOTS: usize = 3;
/// 没有箭头时个数离右边多远（逻辑像素）：和箭头的右边对齐。
const COUNT_MARGIN: f32 = 8.0;

/// `files` 是带着这一支标签的有几个，一个都没有时不写；点箭头时 `on_fold` 拿到这一行的 `key`。
pub fn tag_entry<S: 'static, T>(
    tag: &TagTreeRow,
    files: u64,
    value: T,
    on_fold: impl Fn(&mut S, String) + 'static,
) -> NavEntry<S, T> {
    let cluster = tag.colors.iter().take(CLUSTER_DOTS);
    let cluster = NavMark::Dots(cluster.map(|color| tag_dot(*color)).collect());
    let entry = nav_entry(tag.label.clone(), cluster, value).depth(tag.depth);
    let margin = match tag.fold {
        TagFold::Leaf => COUNT_MARGIN,
        TagFold::Folded | TagFold::Unfolded => 0.0,
    };
    let entry = match files {
        0 => entry,
        files => entry.aside(
            row![
                text(files.to_string())
                    .size(TextSize::Caption)
                    .tone(Tone::Muted),
                space(margin, 0.0),
            ]
            .align(Align::Center),
        ),
    };
    let chevron = match tag.fold {
        TagFold::Leaf => return entry,
        TagFold::Folded => Icon::ChevronRight,
        TagFold::Unfolded => Icon::ChevronDown,
    };
    let key = tag.key.clone();
    entry.trailing(icon_button(chevron).on_press(move |app: &mut S| on_fold(app, key.clone())))
}
