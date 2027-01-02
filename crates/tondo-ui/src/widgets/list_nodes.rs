//! 列表生成哪些子节点：底色那一块、看得见的条目、组名、拉的框的各条、往外走的条目（[`super::motion`]），
//! 最后是钉着不跟着滚的滑块、列头。

use std::collections::BTreeMap;
use std::ops::Range;

use tondo::FontWeight;

use super::cell::{cell, Entry, Mark};
use super::columns::{branching, detail_row};
use super::course::Course;
use super::motion::{key_at, Seat};
use super::weave::Weave;
use super::{List, Rows, TITLE_BOTTOM, TITLE_HEIGHT, TITLE_INSET};
use crate::element::{hash_key, Element, Key};
use crate::theme::{TextSize, Tone};
use crate::tree::NodeId;
use crate::units::Constraints;
use crate::widget::{EventCx, LayoutCx, Slot};
use crate::widgets::swap::swap;
use crate::widgets::text::{rich_text, span};

/// 往外走的一个条目：键、它在哪、它的节点。
pub(super) type Leaver = (Key, Seat, NodeId);

impl<S: 'static> List<S> {
    /// 第 `index` 格，内容包在格子里：选了多个时格子自己画选中的底色。
    pub(super) fn row(&self, app: &S, index: usize) -> Element<S> {
        let (slot, index) = (index, self.item(index));
        let twig = |content| match (&self.outline, self.unfold_corner) {
            (Some(outline), None) => outline.twig(app, index, content),
            (Some(outline), Some(corner)) => {
                let selected = self.selection.contains(slot);
                outline.corner(app, index, content, corner, selected)
            }
            (None, _) => content,
        };
        let content = match &self.rows {
            Rows::Items(build) => twig(build(app, index)),
            Rows::Table(table) => {
                let branching = branching(&table.columns);
                let cells = table.columns.iter().enumerate();
                let cells = cells.map(|(column, head)| {
                    let content = (table.cell)(app, index, column);
                    let cell = match column == branching {
                        true => twig(content),
                        false => content,
                    };
                    // 多出一列、换了先后时各格还是各自的：按位置认，新的一列会接着写旁边那一列的字。
                    cell.key(&head.title)
                });
                detail_row(table.columns.clone(), cells.collect())
            }
        };
        let entry = Entry {
            index: slot,
            count: self.count,
            selected: self.selection.contains(slot),
        };
        // 行换成格子：原来那一行里格子没有的（日期、大小）淡掉，不一下子没了。
        let content = swap(content.key(self.look_shown())).into();
        let mut element = cell(content, self.fit, self.mark(slot), entry);
        element.key = Some(key_at(self.order.as_ref(), slot));
        element
    }

    /// 第 `index` 格选中相关的样子：底色由 [`super::glow`] 的各块画，格子只画焦点的细边。
    fn mark(&self, index: usize) -> Mark {
        let selection = &self.selection;
        Mark {
            focus_ring: selection.cursor() == Some(index) && !selection.contains(index),
        }
    }

    /// 第 `index` 个条目的格子（生成了的话）。
    pub(super) fn cell_node(&self, cx: &EventCx<'_, S>, index: usize) -> Option<NodeId> {
        self.items
            .contains(&index)
            .then(|| cx.tree.children(cx.node)[1 + index - self.items.start])
    }

    /// 条目和框后面钉着不跟着滚的子控件有几个：滑块；详细列表还有列头、横着的滑块；有分组索引栏时还有它。
    pub(super) fn tail(&self) -> usize {
        1 + usize::from(self.headed_table().is_some())
            + usize::from(self.table().is_some())
            + usize::from(self.rail.drawn())
    }

    /// 第 `group` 组的组名：组名淡一点，后面跟着几个，更淡。
    pub(super) fn title(&self, group: usize) -> Element<S> {
        let (title, count) = &self.groups[group];
        let mut element: Element<S> = rich_text([
            span(title.as_str()).tone(Tone::Muted),
            span(format!("  {count}")).tone(Tone::Faint),
        ])
        .size(TextSize::Caption)
        .weight(FontWeight::Medium)
        .into();
        // 和条目的 key（下标或应用给的）、框的各条分开。
        element.key = Some(hash_key(&("group", group)));
        element
    }

    /// 摆组名：在它那一行里贴近下面的条目；一列列的在那一组头一列的顶上，不比一列宽。`width` 是条目横着占多宽（物理
    /// 像素），`origin` 见 [`List::to_content`]。
    pub(super) fn place_titles(
        &self,
        cx: &mut LayoutCx<'_, S>,
        nodes: &[NodeId],
        width: f32,
        origin: (f64, f64),
    ) {
        let height = cx.px(TITLE_HEIGHT);
        let (inset, below) = (cx.px(TITLE_INSET).round(), cx.px(TITLE_BOTTOM));
        let room = match self.course {
            Course::Down | Course::Film => width,
            Course::Columns => cx.px(self.row_height),
        };
        for (group, node) in self.titles.clone().zip(nodes) {
            let size = cx.measure(
                *node,
                Constraints::new((room - 2.0 * inset).max(0.0), height),
            );
            let start = self.lines.title_top(group) * f64::from(cx.scale()) + origin.1;
            let raised = height - below - size.height;
            let (x, y) = match self.course {
                Course::Down | Course::Film => (origin.0, start + f64::from(raised)),
                Course::Columns => (start, f64::from(raised)),
            };
            cx.place(*node, x as f32 + inset, y.round() as f32);
        }
    }

    /// 往外走的条目和它们的节点（排在框的各条后面）。
    fn leavers<'a>(&'a self, children: &'a [NodeId]) -> impl Iterator<Item = Leaver> + 'a {
        let tail_at = children.len() - self.tail();
        let leavers_at = tail_at - self.motion.leaving.len();
        self.motion
            .leaving
            .iter()
            .zip(&children[leavers_at..tail_at])
            .map(|((key, seat), node)| (*key, *seat, *node))
    }

    /// 只是滚动、换了看得见的那段时还要留着的往外走的条目：还没走完的。
    pub(super) fn still_leaving(&self, children: &[NodeId]) -> Vec<Leaver> {
        self.leavers(children)
            .filter(|(key, _, _)| self.motion.in_flight(*key))
            .collect()
    }

    /// 生成了的条目在第几格、它的节点。刚换过格的（[`List::reweave`]，`was` 是原来的那份）给的是新的格。
    pub(super) fn drawn_cells(
        &self,
        children: &[NodeId],
        was: Option<&Weave>,
    ) -> BTreeMap<usize, NodeId> {
        let now = |slot| was.map_or(slot, |was| self.weave.slot(was.item(slot)));
        self.items
            .clone()
            .map(now)
            .zip(children[1..].iter().copied())
            .collect()
    }

    /// 排列变了以后往外走的条目：原来往外走的从现在的地方接着走，原来画着（`drawn`）、在新的排列里不在
    /// `range` 里的也走。
    pub(super) fn leaving_after_rearrange(
        &self,
        children: &[NodeId],
        drawn: &BTreeMap<usize, NodeId>,
        range: &Range<usize>,
    ) -> Vec<Leaver> {
        let departing = drawn
            .iter()
            .map(|(index, node)| (key_at(self.order.as_ref(), *index), *index, *node))
            .filter(|(key, index, _)| {
                *index < self.count && !range.contains(index) && self.motion.was_drawn(*key)
            })
            .map(|(key, index, node)| (key, Seat::At(index), node));
        self.leavers(children).chain(departing).collect()
    }

    /// 生成的条目从 `drawn` 换成 `range` 这些：还在的留着，滚出去的删掉，滚进来的新建。组名、拉的框的各条同理，
    /// 按组、按行换。`leaving` 排在框的各条后面；其中又回到 `range` 里的接着当条目用。
    pub(super) fn materialize(
        &mut self,
        cx: &mut LayoutCx<'_, S>,
        drawn: &BTreeMap<usize, NodeId>,
        range: Range<usize>,
        titles: Range<usize>,
        strips: Range<usize>,
        mut leaving: Vec<Leaver>,
    ) {
        let children = cx.children();
        let tail_at = children.len() - self.tail();
        let (pill, tail) = (children[0], &children[tail_at..]);
        let old_titles = 1 + self.items.len();
        let old_strips = old_titles + self.titles.len();
        let mut items = Vec::with_capacity(range.len());
        for index in range.clone() {
            let slot = match drawn.get(&index) {
                Some(node) => Slot::Keep(*node),
                None => {
                    let key = key_at(self.order.as_ref(), index);
                    let back = leaving.iter().position(|(leaver, ..)| *leaver == key);
                    match back.map(|position| leaving.remove(position)) {
                        Some((_, Seat::At(_), node)) => Slot::Keep(node),
                        // 收起时没了的只剩样子，又有了的重新生成。
                        Some((_, Seat::Gone, _)) | None => Slot::New(self.row(cx.app(), index)),
                    }
                }
            };
            items.push(slot);
        }
        let slots: Vec<Slot<S>> = [Slot::Keep(pill)]
            .into_iter()
            .chain(items)
            .chain(
                titles
                    .clone()
                    .map(|group| match self.titles.contains(&group) {
                        true => Slot::Keep(children[old_titles + group - self.titles.start]),
                        false => Slot::New(self.title(group)),
                    }),
            )
            .chain(
                strips
                    .clone()
                    .map(|line| match self.strips.contains(&line) {
                        true => Slot::Keep(children[old_strips + line - self.strips.start]),
                        false => Slot::New(self.strip(line)),
                    }),
            )
            .chain(leaving.iter().map(|(_, _, node)| Slot::Keep(*node)))
            .chain(tail.iter().map(|node| Slot::Keep(*node)))
            .collect();
        cx.set_children(slots);
        self.motion.leaving = leaving
            .into_iter()
            .map(|(key, seat, _)| (key, seat))
            .collect();
        if self.on_shown.is_some() && self.items != range {
            // 下一帧推动画时要一个 Wake，在那里交给应用。
            cx.tree.start_animating(cx.node);
        }
        self.items = range;
        self.titles = titles;
        self.strips = strips;
    }
}
