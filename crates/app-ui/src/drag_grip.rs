//! 能换先后的一行上画的把手。拖的是整行，把手是说「这一行挪得动」。

use tondo_ui::{icon, tooltip, Element, Icon, Tone};

pub(crate) fn drag_grip<S: 'static>(grip: Icon, size: f32) -> Element<S> {
    tooltip(
        icon(grip).size(size).tone(Tone::Faint),
        tr!("Drag to reorder"),
    )
    .keys("Alt+↑ / Alt+↓")
    .into()
}
