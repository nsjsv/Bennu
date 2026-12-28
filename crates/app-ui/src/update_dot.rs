//! 「有新版本」的小圆点：主窗口的设置按钮上、设置窗口分类栏的「关于」上是同一个。

use tondo_ui::{come_and_go, container, space, Corner, Element, Tone};

/// 多大（逻辑像素）。
const SIZE: f32 = 7.0;

/// 占的地方一直在：淡掉的时候停在原处，旁边的也不跟着动。
pub(crate) fn update_dot<S: 'static>(shown: bool) -> Element<S> {
    let dot = shown.then(|| {
        container(space(SIZE, SIZE))
            .background(Tone::Accent)
            .corner(Corner::Round)
            .into()
    });
    container(come_and_go(dot)).width(SIZE).height(SIZE).into()
}
