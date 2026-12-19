//! 一组里除了项还能有的：小标题右边一个控件（加一个网络连接），项下面几行灰字（还没有保存的连接、设备读不出来）。

use super::super::text::text;
use super::{Nav, Tops, CAPTION_HEIGHT, INSET, ROW_HEIGHT};
use crate::element::Element;
use crate::theme::{TextSize, Tone};
use crate::tree::NodeId;
use crate::units::Constraints;
use crate::widget::LayoutCx;

impl<S: 'static, T: PartialEq + Clone + 'static> Nav<S, T> {
    /// 刚加的这一组小标题右边放一个控件（一般是个小图标按钮）。小标题空着时也放在那一条上。
    pub fn section_action(mut self, action: impl Into<Element<S>>) -> Self {
        let section = self.sections.len().checked_sub(1).expect("先加一组");
        self.actions.push((section, action.into()));
        self
    }

    /// 刚加的这一组项下面一行灰字：选不了，和项一样高、和项里的图标对齐。
    pub fn section_note(mut self, note: impl Into<String>) -> Self {
        let section = self.sections.last_mut().expect("先加一组");
        section.notes.push(note.into());
        self
    }

    /// 小标题右边的控件、项下面的灰字，排在项后面。控件交给树，只留它在第几组。
    pub(super) fn extra_children(&mut self) -> Vec<Element<S>> {
        let actions = std::mem::take(&mut self.actions);
        self.action_sections = actions.iter().map(|(section, _)| *section).collect();
        let mut children: Vec<Element<S>> = actions.into_iter().map(|(_, action)| action).collect();
        children.extend(self.sections.iter().flat_map(|section| {
            section.notes.iter().map(|note| {
                Element::from(
                    text(note.as_str())
                        .size(TextSize::Caption)
                        .tone(Tone::Muted),
                )
            })
        }));
        children
    }

    /// `extras` 是 [`Nav::extra_children`] 给的那些：控件竖着在小标题那一条中间、贴右边，灰字在它的那一行中间。
    /// 不画的组里的不占地方。
    pub(super) fn place_extras(
        &self,
        cx: &mut LayoutCx<'_, S>,
        extras: &[NodeId],
        tops: &Tops,
        width: f32,
    ) {
        let scale = cx.scale();
        let (actions, notes) = extras.split_at(self.action_sections.len());
        for (action, section) in actions.iter().zip(&self.action_sections) {
            if self.hidden(*section) {
                cx.measure(*action, Constraints::tight(0.0, 0.0));
                cx.place(*action, 0.0, 0.0);
                continue;
            }
            let room = cx.px(CAPTION_HEIGHT);
            let size = cx.measure(*action, Constraints::new(width, room));
            let x = width - size.width - cx.px(INSET / 2.0);
            let y = tops.captions[*section] * scale + (room - size.height) / 2.0;
            cx.place(*action, x.round(), y.round());
        }
        let shown_notes = self
            .sections
            .iter()
            .enumerate()
            .flat_map(|(index, section)| section.notes.iter().map(move |_| index));
        let mut tops_of_shown = tops.notes.iter();
        for (note, section) in notes.iter().zip(shown_notes) {
            if self.hidden(section) {
                cx.measure(*note, Constraints::tight(0.0, 0.0));
                cx.place(*note, 0.0, 0.0);
                continue;
            }
            let top = tops_of_shown.next().expect("画出来的灰字都有一行");
            let room = cx.px(ROW_HEIGHT);
            let size = cx.measure(
                *note,
                Constraints::new((width - 2.0 * cx.px(INSET)).max(0.0), room),
            );
            let y = top * scale + (room - size.height) / 2.0;
            cx.place(*note, cx.px(INSET).round(), y.round());
        }
    }
}
