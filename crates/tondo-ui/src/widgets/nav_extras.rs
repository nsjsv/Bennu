//! 一组里除了项还能有的：小标题右边一个控件（加一个网络连接、展开标签的颜色），项下面几行灰字（还没有保存的连接、
//! 设备读不出来），项下面应用自己画的行（标签那一组的树：缩进、颜色点、展开收起）。

use super::super::text::text;
use super::{Nav, Tops, CAPTION_HEIGHT, GROUP_GAP, INSET, QUIET_GAP, ROW_GAP, ROW_HEIGHT, TOP};
use crate::element::Element;
use crate::theme::{TextSize, Tone};
use crate::tree::NodeId;
use crate::units::Constraints;
use crate::widget::LayoutCx;

/// 项下面的一行是什么。
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Below {
    /// 一行灰字：和项里的图标对齐，竖着在中间。
    Note,
    /// 应用自己画的一行：和项一样宽、一样高。
    Row,
}

impl<S: 'static, T: PartialEq + Clone + 'static> Nav<S, T> {
    /// 刚加的这一组小标题右边放一个控件（一般是个小图标按钮）。小标题空着时也放在那一条上。
    pub fn section_action(mut self, action: impl Into<Element<S>>) -> Self {
        let section = self.sections.len().checked_sub(1).expect("先加一组");
        self.actions.push((section, action.into()));
        self
    }

    /// 刚加的这一组项下面一行灰字：选不了，和项一样高、和项里的图标对齐。
    pub fn section_note(self, note: impl Into<String>) -> Self {
        let note = text(note.into()).size(TextSize::Caption).tone(Tone::Muted);
        self.push_below(Below::Note, note.into())
    }

    /// 刚加的这一组项下面应用自己画的一行，和项一样宽、一样高：导航不选它，方向键跳过它，点、悬停、菜单都归它自己。
    pub fn section_row(self, row: impl Into<Element<S>>) -> Self {
        self.push_below(Below::Row, row.into())
    }

    fn push_below(mut self, kind: Below, element: Element<S>) -> Self {
        let section = self.sections.last_mut().expect("先加一组");
        section.below.push(kind);
        // 组一组组按顺序加，只能往最后一组里加：存着的顺序就是按组排的顺序。
        self.below.push(element);
        self
    }

    /// 小标题右边的控件、项下面的那几行，排在项后面。控件交给树，只留它在第几组。
    pub(super) fn extra_children(&mut self) -> Vec<Element<S>> {
        let actions = std::mem::take(&mut self.actions);
        self.action_sections = actions.iter().map(|(section, _)| *section).collect();
        let mut children: Vec<Element<S>> = actions.into_iter().map(|(_, action)| action).collect();
        children.append(&mut self.below);
        children
    }

    /// 每个小标题、每项、项下面每一行的顶边（逻辑像素），以及总高。不画的组小标题在那里，不占地方。
    pub(super) fn tops(&self) -> Tops {
        let (mut captions, mut rows, mut below) = (Vec::new(), Vec::new(), Vec::new());
        let mut y = TOP;
        for (index, section) in self.sections.iter().enumerate() {
            captions.push(y);
            if self.hidden(index) {
                continue;
            }
            y += match (section.caption.is_empty(), index) {
                (false, _) => CAPTION_HEIGHT,
                (true, 0) => 0.0,
                (true, _) => QUIET_GAP,
            };
            for _ in &section.entries {
                rows.push(y);
                y += ROW_HEIGHT + ROW_GAP;
            }
            for _ in &section.below {
                below.push(y);
                y += ROW_HEIGHT + ROW_GAP;
            }
            y += GROUP_GAP;
        }
        Tops {
            captions,
            rows,
            below,
            height: y,
        }
    }

    /// `extras` 是 [`Nav::extra_children`] 给的那些：控件竖着在小标题那一条中间、贴右边；灰字在它的那一行中间，
    /// 和项里的图标对齐；应用画的行占满那一行。不画的组里的不占地方。
    pub(super) fn place_extras(
        &self,
        cx: &mut LayoutCx<'_, S>,
        extras: &[NodeId],
        tops: &Tops,
        width: f32,
    ) {
        let scale = cx.scale();
        let (actions, below) = extras.split_at(self.action_sections.len());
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
        let kinds = self
            .sections
            .iter()
            .enumerate()
            .flat_map(|(index, section)| section.below.iter().map(move |kind| (index, *kind)));
        let mut tops_of_shown = tops.below.iter();
        let room = cx.px(ROW_HEIGHT);
        for (node, (section, kind)) in below.iter().zip(kinds) {
            if self.hidden(section) {
                cx.measure(*node, Constraints::tight(0.0, 0.0));
                cx.place(*node, 0.0, 0.0);
                continue;
            }
            let top = tops_of_shown.next().expect("画出来的组里每一行都有位置") * scale;
            match kind {
                Below::Note => {
                    let size = cx.measure(
                        *node,
                        Constraints::new((width - 2.0 * cx.px(INSET)).max(0.0), room),
                    );
                    let y = top + (room - size.height) / 2.0;
                    cx.place(*node, cx.px(INSET).round(), y.round());
                }
                Below::Row => {
                    cx.measure(*node, Constraints::tight(width, room.round()));
                    cx.place(*node, 0.0, top.round());
                }
            }
        }
    }
}
