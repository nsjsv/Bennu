//! 读屏软件读的：控件报自己时拿到的上下文，和控件、部件的编号。

use tondo::{accesskit, Rect};

use crate::tree::{NodeId, Tree};

/// 描述给读屏软件时控件拿到的。
pub struct AccessCx<'a, S: 'static> {
    pub(crate) tree: &'a Tree<S>,
    pub(crate) node: NodeId,
}

impl<S: 'static> AccessCx<'_, S> {
    /// 第 `index` 个子控件在读屏软件那边的编号（列表用它指出光标在哪一项）。
    pub fn child(&self, index: usize) -> accesskit::NodeId {
        access_id(self.tree.children(self.node)[index])
    }

    /// 自己画的第 `index` 块的编号（菜单用它指出键盘停在哪一项）。
    pub fn part(&self, index: usize) -> accesskit::NodeId {
        part_id(self.node, index)
    }

    /// 这个控件在它所在的面上的范围（物理像素）。
    pub fn bounds(&self) -> Rect {
        self.tree.bounds(self.node)
    }

    /// 它所在的面的缩放（菜单的面可以和窗口不一样）。
    pub fn scale(&self) -> f32 {
        self.tree.surface_scale(self.tree.surface(self.node))
    }
}

/// 换成读屏软件那边的矩形。
pub(crate) fn access_rect(rect: Rect) -> accesskit::Rect {
    accesskit::Rect {
        x0: f64::from(rect.x),
        y0: f64::from(rect.y),
        x1: f64::from(rect.right()),
        y1: f64::from(rect.bottom()),
    }
}

/// 读屏软件那边的编号最高一位：是控件自己画的一块（[`part_id`]），不是控件。
const PART: u64 = 1 << 63;

/// 节点在读屏软件那边的编号：就是节点编号（删了的节点不会被新节点顶替，代数不同），最高一位留给
/// [`part_id`]。代数用到第 2³¹ 代的那一格认不回来，读屏软件对它做的事不做。
pub(crate) fn access_id(id: NodeId) -> accesskit::NodeId {
    accesskit::NodeId(id.to_bits() & !PART)
}

/// 一块的编号里，节点的位置、代数各占几位；剩下的 24 位是第几块。
const INDEX_BITS: u32 = 20;
const GENERATION_BITS: u32 = 19;

/// 节点自己画的第 `part` 块的编号。长文章的段、表格的格子都是一块，几万块是常事：两块撞了号，读屏那边的库
/// 当场崩掉。位置超不过（列表只留看得见的几行，控件树里不会有一百万个节点）；代数留不全，用到第 2¹⁹ 代的
/// 那一格认不回来，读屏软件对它里面的一块做的事不做。
fn part_id(id: NodeId, part: usize) -> accesskit::NodeId {
    let bits = id.to_bits();
    let generation = (bits >> 32) & low(GENERATION_BITS);
    let index = bits & low(INDEX_BITS);
    let within = (index << GENERATION_BITS) | generation;
    accesskit::NodeId(PART | ((part as u64) << (INDEX_BITS + GENERATION_BITS)) | within)
}

const fn low(bits: u32) -> u64 {
    (1 << bits) - 1
}

/// 读屏软件给的编号是哪个节点、它自己画的第几块。
pub(crate) fn access_target(id: accesskit::NodeId) -> (NodeId, Option<usize>) {
    let bits = id.0;
    if bits & PART == 0 {
        return (NodeId::from_bits(bits), None);
    }
    let generation = bits & low(GENERATION_BITS);
    let index = (bits >> GENERATION_BITS) & low(INDEX_BITS);
    let part = (bits & !PART) >> (INDEX_BITS + GENERATION_BITS);
    (
        NodeId::from_bits((generation << 32) | index),
        Some(part as usize),
    )
}
