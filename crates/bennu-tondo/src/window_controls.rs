//! 窗口按钮（最小化、最大化、关闭）：照用户的设置放在顶栏的左头或右头，自成一组。

use bennu_theme::window_controls::{WindowControlKind, WindowControlSide, WindowControlsConfig};
use tondo_ui::{row, tooltip, window_button, Align, Edges, Element, WindowButton, WindowState};

/// 这一组和旁边的按钮之间，比顶栏平常的间隔多空多少（逻辑像素）：挨得一样近看着就是一组。
pub const APART: f32 = 12.0;

/// 放在 `side` 这边的，互相隔 `gap`；这边没有时是 `None`。只照用户的设置放：平铺的合成器不报能最小化，放上的按钮也不能
/// 因此没了（2026-12-21 用户：「最小化按钮不见了」）。
pub fn window_controls<S: 'static>(
    config: &WindowControlsConfig,
    side: WindowControlSide,
    state: WindowState,
    gap: f32,
) -> Option<Element<S>> {
    let buttons: Vec<Element<S>> = config
        .shown_on(side)
        .map(|kind| {
            let button = match kind {
                WindowControlKind::Minimize => WindowButton::Minimize,
                WindowControlKind::MaximizeRestore if state.maximized => WindowButton::Restore,
                WindowControlKind::MaximizeRestore => WindowButton::Maximize,
                WindowControlKind::Close => WindowButton::Close,
            };
            tooltip(window_button(button), kind.label()).into()
        })
        .collect();
    let apart = match side {
        WindowControlSide::Left => Edges {
            right: APART,
            ..Edges::ZERO
        },
        WindowControlSide::Right => Edges {
            left: APART,
            ..Edges::ZERO
        },
    };
    let shown = !buttons.is_empty();
    shown.then(|| {
        let group = row(buttons).gap(gap).align(Align::Center);
        group.padding(apart).into()
    })
}
