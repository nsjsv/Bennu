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

/// 节点自己画的第 `part` 块的编号：标记 1 位、第几块 7 位、节点的位置 24 位、代数 32 位。位置、块数
/// 超不过（控件树里不会有一千多万个节点，菜单不会有一百多项）。
fn part_id(id: NodeId, part: usize) -> accesskit::NodeId {
    let bits = id.to_bits();
    let (generation, index) = (bits >> 32, bits & 0xff_ffff);
    accesskit::NodeId(PART | ((part as u64 & 0x7f) << 56) | (index << 32) | generation)
}

/// 读屏软件给的编号是哪个节点、它自己画的第几块。
pub(crate) fn access_target(id: accesskit::NodeId) -> (NodeId, Option<usize>) {
    let bits = id.0;
    if bits & PART == 0 {
        return (NodeId::from_bits(bits), None);
    }
    let (generation, index) = (bits & 0xffff_ffff, (bits >> 32) & 0xff_ffff);
    let part = ((bits >> 56) & 0x7f) as usize;
    (NodeId::from_bits((generation << 32) | index), Some(part))
}
