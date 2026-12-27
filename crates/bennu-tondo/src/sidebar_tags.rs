//! 侧栏「标签」一组里的一行：同名不同色的圆点交叠成一簇、名字、带着它的有几个，有下层的能收起、展开。主窗口和文件选择窗口
//! 画的一样。

use bennu_sidebar::{TagFold, TagTreeRow};
use tondo_ui::{nav_entry, text, NavEntry, NavMark, TextSize, Tone};

use crate::theme::tag_dot;

/// 一簇最多几个点。
const CLUSTER_DOTS: usize = 3;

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
    let entry = match files {
        0 => entry,
        files => {
            let files = text(files.to_string()).size(TextSize::Caption);
            entry.aside(files.tone(Tone::Muted))
        }
    };
    let open = match tag.fold {
        TagFold::Leaf => return entry,
        TagFold::Folded => false,
        TagFold::Unfolded => true,
    };
    let key = tag.key.clone();
    entry.folds(open, move |app: &mut S| on_fold(app, key.clone()))
}
