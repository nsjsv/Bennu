//! 只有一种看法才有的那一身：列头和隔行的底色。换到这种看法时列头从顶上滑下来、条纹淡出来，换走时照原路回去，和条目
//! 同时到，不一下子冒出来、没掉。

use tondo::{Spring, SpringParams};

use super::header::Table;
use super::stripes::Stripes;
use super::List;
use crate::tree::NodeId;
use crate::widget::{LayoutCx, Slot};

pub(super) struct Dress<S: 'static> {
    /// 0 都收着，1 都在。
    shown: Spring,
    /// 换走的那一身，收完才拿掉。
    shed: Option<Shed<S>>,
}

struct Shed<S: 'static> {
    table: Box<Table<S>>,
    stripes: Option<Stripes>,
}

impl<S: 'static> Dress<S> {
    pub(super) fn on() -> Self {
        Self {
            shown: Spring::new(1.0, SpringParams::REARRANGE),
            shed: None,
        }
    }

    /// 换成了有这一身的看法：从收着的样子出来。换走的还没收完的，从现在的样子接着出来。
    pub(super) fn put_on(&mut self) {
        if self.shed.take().is_none() {
            self.shown = Spring::new(0.0, SpringParams::REARRANGE);
        }
        self.shown.set_target(1.0);
    }

    pub(super) fn take_off(&mut self, table: Box<Table<S>>, stripes: Option<Stripes>) {
        self.shed = Some(Shed { table, stripes });
        self.shown.set_target(0.0);
    }

    pub(super) fn shown(&self) -> f64 {
        self.shown.value()
    }

    pub(super) fn is_settled(&self) -> bool {
        self.shown.is_settled()
    }

    /// 推一步，返回动没动。
    pub(super) fn step(&mut self, seconds: f64) -> bool {
        let moving = !self.shown.is_settled();
        self.shown.step(seconds);
        moving
    }

    /// 正收着的那张表：列头照它画。
    pub(super) fn shed_table(&self) -> Option<&Table<S>> {
        self.shed.as_ref().map(|shed| &*shed.table)
    }

    pub(super) fn shed_stripes(&self) -> Option<&Stripes> {
        self.shed.as_ref()?.stripes.as_ref()
    }
}

impl<S: 'static> List<S> {
    /// 画着列头的那张表：详细列表自己的，或者刚换走、列头还在往回滑的。
    pub(super) fn headed_table(&self) -> Option<&Table<S>> {
        self.table().or(self.dress.shed_table())
    }

    /// 换走的那一身收完了：列头从子控件里拿掉。
    pub(super) fn drop_shed_header(&mut self, cx: &mut LayoutCx<'_, S>) {
        if self.dress.shed.is_none() || !self.dress.is_settled() {
            return;
        }
        let children = cx.children();
        let header = children.len() - self.tail();
        self.dress.shed = None;
        let kept = |(index, node): (usize, NodeId)| (index != header).then_some(Slot::Keep(node));
        cx.set_children(children.into_iter().enumerate().filter_map(kept).collect());
    }
}
