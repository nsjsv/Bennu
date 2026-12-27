//! 侧栏从上到下的一行行：每组的小标题、项，还有应用加的灰字（还没有保存的连接、设备读不出来）、应用自己画的行
//! （标签颜色那一排）。每行该在哪、现在画在哪：多了少了、换了先后时，各行从画着的地方滑过去；多出来的从上面那一行
//! 底下滑出来淡入，没了的收回上面那一行底下淡掉。

use std::rc::Rc;

use tondo::{Spring, SpringParams};

use super::super::appear::Appear;
use super::super::text::text;
use super::sizes::{
    AXIS, CAPTION_HEIGHT, DRAWN_HEIGHT, GROUP_GAP, INSET, LABEL, NOTE_HEIGHT, QUIET_GAP, ROW_GAP,
    ROW_HEIGHT, TOP,
};
use super::{Fold, Nav, NavEntry};
use crate::element::{Element, Key};
use crate::theme::{TextSize, Tone};
use crate::tree::NodeId;
use crate::units::Constraints;
use crate::widget::{LayoutCx, Slot};

/// 一行是什么。项是它那一组的第几项。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum RowKind {
    Caption,
    Entry(usize),
    /// 一行灰字：和项的名字对齐。
    Note,
    /// 应用自己画的一行：和项一样宽。
    Drawn,
}

/// 认得出是同一行的：组按小标题认（空着的按是第几个空的），项按值认，另外几行按是这组的第几个认。
#[derive(Clone, PartialEq)]
enum RowId<T> {
    Caption,
    Entry(T),
    Extra(usize),
}

pub(super) struct Row<T> {
    pub(super) section: usize,
    pub(super) kind: RowKind,
    group: (String, usize),
    id: RowId<T>,
    /// 树上认它的 key：是同一行的一直用这一个。
    pub(super) key: Key,
    /// 顶边画在哪（逻辑像素，离导航的顶）。
    pub(super) top: Spring,
    /// 多出来的淡入几成，没了的还剩几成。
    pub(super) appear: Appear,
}

impl<T> Row<T> {
    /// 顶边现在画在哪（逻辑像素）。
    pub(super) fn shown(&self) -> f32 {
        self.top.value() as f32
    }

    pub(super) fn height(&self) -> f32 {
        match self.kind {
            RowKind::Caption if self.group.0.is_empty() => 0.0,
            RowKind::Caption => CAPTION_HEIGHT,
            RowKind::Entry(_) => ROW_HEIGHT,
            RowKind::Note => NOTE_HEIGHT,
            RowKind::Drawn => DRAWN_HEIGHT,
        }
    }
}

impl<S: 'static, T: PartialEq + Clone + 'static> Nav<S, T> {
    /// 刚加的这一组小标题右边放一个控件（一般是个小图标按钮）。小标题空着时也放在那一条上。
    pub fn section_action(mut self, action: impl Into<Element<S>>) -> Self {
        let section = self.sections.len().checked_sub(1).expect("先加一组");
        self.actions.push((section, action.into()));
        self
    }

    /// 点刚加的这一组的小标题收起、展开它；指针停在小标题上时后面淡出一个箭头。收着时只剩小标题和它右边的控件，这一组
    /// 已经加的、接着加的都不列。
    pub fn section_folds(mut self, open: bool, on_toggle: impl Fn(&mut S) + 'static) -> Self {
        let section = self.sections.last_mut().expect("先加一组");
        section.fold = Some(Fold {
            open,
            on_toggle: Rc::new(on_toggle),
        });
        if !open {
            section.tucked = section.entries.len();
            section.rows.clear();
            section.entries.clear();
            section.extras.clear();
        }
        self
    }

    /// 刚加的这一组接着往下一行灰字：选不了，和项的名字对齐。
    pub fn section_note(self, note: impl Into<String>) -> Self {
        let note = text(note.into()).size(TextSize::Caption).tone(Tone::Muted);
        self.push_extra(RowKind::Note, note.into())
    }

    /// 刚加的这一组接着往下应用自己画的一行，和项一样宽：导航不选它，方向键跳过它，点、悬停、菜单都归它自己。
    pub fn section_row(self, row: impl Into<Element<S>>) -> Self {
        self.push_extra(RowKind::Drawn, row.into())
    }

    /// 刚加的这一组接着往下再加几项。
    pub fn section_entries(
        mut self,
        entries: impl IntoIterator<Item = impl Into<NavEntry<S, T>>>,
    ) -> Self {
        let section = self.sections.last_mut().expect("先加一组");
        if section.is_folded() {
            section.tucked += entries.into_iter().count();
            return self;
        }
        for entry in entries {
            section.rows.push(RowKind::Entry(section.entries.len()));
            section.entries.push(entry.into());
        }
        self
    }

    fn push_extra(mut self, kind: RowKind, element: Element<S>) -> Self {
        let section = self.sections.last_mut().expect("先加一组");
        if !section.is_folded() {
            section.rows.push(kind);
            section.extras.push(element);
        }
        self
    }

    /// 照现在的描述列出每一行；和原来是同一行的接着从画着的地方走。
    pub(super) fn relist(&mut self) {
        let old = std::mem::take(&mut self.rows);
        let mut rows: Vec<Row<T>> = Vec::with_capacity(old.len());
        for (index, section) in self.sections.iter().enumerate() {
            let same_caption = self.sections[..index]
                .iter()
                .filter(|before| before.caption == section.caption)
                .count();
            let group = (section.caption.clone(), same_caption);
            let row = |kind, id| Row {
                section: index,
                kind,
                group: group.clone(),
                id,
                key: 0,
                top: resting(TOP),
                appear: Appear::shown(),
            };
            rows.push(row(RowKind::Caption, RowId::Caption));
            let mut extras = 0..;
            rows.extend(section.rows.iter().map(|kind| match kind {
                RowKind::Entry(entry) => {
                    row(*kind, RowId::Entry(section.entries[*entry].value.clone()))
                }
                RowKind::Caption | RowKind::Note | RowKind::Drawn => {
                    row(*kind, RowId::Extra(extras.next().expect("数不完")))
                }
            }));
        }
        let was_at = |row: &Row<T>, guess: usize| {
            let same = |other: &Row<T>| other.group == row.group && other.id == row.id;
            // 多半还跟在原来的上一行后面，先看那里。
            match old.get(guess).is_some_and(same) {
                true => Some(guess),
                false => old.iter().position(same),
            }
        };
        let (mut held, mut carried) = (None, None);
        let first = old.is_empty();
        let mut kept = vec![None; old.len()];
        let mut follows = 0;
        let mut above = None;
        let mut added = Vec::new();
        for (index, row) in rows.iter_mut().enumerate() {
            let Some(was) = was_at(row, follows) else {
                row.key = self.fresh;
                self.fresh += 1;
                added.push((index, above));
                continue;
            };
            kept[was] = Some(index);
            follows = was + 1;
            row.key = old[was].key;
            row.top = old[was].top;
            row.appear = old[was].appear;
            above = Some(row.shown());
            if self.grab.as_ref().is_some_and(|grab| grab.row == was) {
                held = Some(index);
            }
            if self.carried == Some(was) {
                carried = Some(index);
            }
        }
        // 拖着的那一行没了（盘拔了），拖着的也就没了。
        self.grab = self.grab.take().zip(held).map(|(mut grab, row)| {
            grab.row = row;
            grab
        });
        self.carried = carried;
        self.rows = rows;
        let (tops, _) = self.tops(&self.described());
        for (index, above) in added {
            let row = &mut self.rows[index];
            row.top = resting(above.filter(|_| !first).unwrap_or(tops[index]));
            if !first {
                row.appear = Appear::hidden();
                row.appear.come();
            }
        }
        // 没了的往还在的上面那一行收。
        let mut above = TOP;
        for (mut row, kept) in old.into_iter().zip(kept) {
            if let Some(now) = kept {
                above = tops[now];
                continue;
            }
            row.top.set_target(f64::from(above));
            row.appear.leave();
            self.gone.push(row);
        }
    }

    /// 没了的几行在 `nodes`（和它们一一对应）：接着往上收、淡掉，淡完的从树里拿掉。
    pub(super) fn place_gone(&mut self, cx: &mut LayoutCx<'_, S>, nodes: &[NodeId]) {
        let faded: Vec<NodeId> = nodes
            .iter()
            .zip(&self.gone)
            .filter(|(_, row)| row.appear.is_settled())
            .map(|(node, _)| *node)
            .collect();
        for (node, row) in nodes.iter().zip(&self.gone) {
            self.set_row(cx, *node, row, Constraints::tight(0.0, 0.0));
        }
        if !faded.is_empty() {
            self.gone.retain(|row| !row.appear.is_settled());
            let mut children = cx.children();
            children.retain(|node| !faded.contains(node));
            cx.set_children(children.into_iter().map(Slot::Keep).collect());
        }
    }

    /// 量、摆一行的控件：灰字和项的名字对齐、竖着在中间，别的贴着左边。
    fn set_row(&self, cx: &mut LayoutCx<'_, S>, node: NodeId, row: &Row<T>, room: Constraints) {
        let size = cx.measure(node, room);
        let top = row.shown() * cx.scale();
        let (x, y) = match row.kind {
            RowKind::Caption | RowKind::Entry(_) | RowKind::Drawn => (0.0, top),
            RowKind::Note => {
                let spare = cx.px(row.height()) - size.height;
                (cx.px(LABEL), top + spare / 2.0)
            }
        };
        cx.place(node, x.round(), y.round());
        cx.fade(node, row.appear.look().opacity());
    }

    /// 按 `order`（各行的序号，从上到下）排时每一行的顶边（逻辑像素，按行的序号给），以及总高。不画的组小标题
    /// 在那里，不占地方。
    pub(super) fn tops(&self, order: &[usize]) -> (Vec<f32>, f32) {
        let mut tops = vec![TOP; self.rows.len()];
        let mut y = TOP;
        let mut first = true;
        // 上面紧挨着的是小标题：那一组收着，或者空着。
        let mut below_caption = false;
        for &index in order {
            let row = &self.rows[index];
            let hidden = self.hidden(row.section);
            if row.kind != RowKind::Caption {
                tops[index] = y;
                y += row.height() + ROW_GAP;
                below_caption = false;
                continue;
            }
            if !first && !hidden {
                y += if below_caption { ROW_GAP } else { GROUP_GAP };
            }
            tops[index] = y;
            if hidden {
                continue;
            }
            y += match (self.sections[row.section].caption.is_empty(), first) {
                (false, _) => CAPTION_HEIGHT,
                (true, true) => 0.0,
                (true, false) => QUIET_GAP,
            };
            first = false;
            below_caption = true;
        }
        (tops, y + GROUP_GAP)
    }

    /// 第 `section` 组的项是哪几行。
    pub(super) fn entry_rows(&self, section: usize) -> impl Iterator<Item = &Row<T>> + '_ {
        self.rows
            .iter()
            .filter(move |row| row.section == section && matches!(row.kind, RowKind::Entry(_)))
    }

    /// 第 `row` 行是哪一项。
    pub(super) fn entry(&self, row: usize) -> Option<&NavEntry<S, T>> {
        match self.rows[row].kind {
            RowKind::Entry(entry) => Some(&self.sections[self.rows[row].section].entries[entry]),
            RowKind::Caption | RowKind::Note | RowKind::Drawn => None,
        }
    }

    /// 逻辑像素的高度 `y` 上是第几行。
    pub(super) fn row_at(&self, y: f32) -> Option<usize> {
        self.rows.iter().position(|row| {
            let top = row.shown();
            !self.hidden(row.section) && (top..top + row.height()).contains(&y)
        })
    }

    /// 选中的是第几行。
    pub(super) fn selected_row(&self) -> Option<usize> {
        (0..self.rows.len()).find(|row| {
            self.entry(*row)
                .is_some_and(|entry| entry.value == self.selected)
        })
    }

    /// 量、摆第 `index` 行的控件，宽 `width`（物理像素）。
    pub(super) fn place_row(
        &self,
        cx: &mut LayoutCx<'_, S>,
        node: NodeId,
        index: usize,
        width: f32,
    ) {
        let row = &self.rows[index];
        if self.hidden(row.section) {
            cx.measure(node, Constraints::tight(0.0, 0.0));
            cx.place(node, 0.0, 0.0);
            return;
        }
        let height = cx.px(row.height());
        let room = match row.kind {
            RowKind::Caption | RowKind::Entry(_) | RowKind::Drawn => {
                Constraints::tight(width, height.round())
            }
            RowKind::Note => Constraints::new((width - cx.px(LABEL + INSET)).max(0.0), height),
        };
        self.set_row(cx, node, row, room);
    }

    /// 小标题右边的控件竖着在那一条中间，中线离右边和图标的中线离左边一样远。
    pub(super) fn place_action(
        &self,
        cx: &mut LayoutCx<'_, S>,
        node: NodeId,
        section: usize,
        width: f32,
    ) {
        if self.hidden(section) {
            cx.measure(node, Constraints::tight(0.0, 0.0));
            cx.place(node, 0.0, 0.0);
            return;
        }
        let caption = self
            .rows
            .iter()
            .find(|row| row.section == section)
            .expect("每组都有小标题那一行");
        let room = cx.px(CAPTION_HEIGHT);
        let size = cx.measure(node, Constraints::new(width, room));
        let x = width - cx.px(AXIS) - size.width / 2.0;
        let y = caption.shown() * cx.scale() + (room - size.height) / 2.0;
        cx.place(node, x.round(), y.round());
        cx.fade(node, caption.appear.look().opacity());
    }

    /// 各行往 `tops` 走；`held` 是拖着的那几行和它们画在哪，跟着指针，不走弹簧。
    pub(super) fn aim_rows(&mut self, tops: &[f32], held: impl Fn(usize) -> Option<f32>) {
        for (index, (row, top)) in self.rows.iter_mut().zip(tops).enumerate() {
            match held(index) {
                Some(at) => row.top = resting(at),
                None => row.top.set_target(f64::from(*top)),
            }
        }
    }
}

/// 停在 `top` 的一行。
fn resting(top: f32) -> Spring {
    Spring::new(f64::from(top), SpringParams::MOTION)
}
