//! `lazy`：依赖没变，这一块连描述都不重新生成，整棵子树原样留着。

use std::rc::Rc;

use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Change, Children, LayoutCx, Widget};

type Build<S, D> = Rc<dyn Fn(&S, &D) -> Element<S>>;

pub struct Lazy<S: 'static, D: PartialEq + 'static> {
    deps: D,
    build: Build<S, D>,
    /// 依赖变了（或刚建出来），要重新生成子树。
    stale: bool,
    /// 子树最外层要多大：父控件排版时问的是这个节点，答案在子树上。
    child_frame: Frame,
}

/// 只在 `deps` 变了时才调 `build` 生成这一块；没变就连描述都不生成，子树原样留着。
/// 顶栏、侧栏这种大部分时候不变的整块，列表里的一项项包一层，状态改了以后 view 的成本只和变了的部分有关。
/// `build` 看了应用里别的、没算进 `deps` 的，画面就会停在旧的样子：带断言的构建里留着的每一块都重新描述一遍来核对。
pub fn lazy<S: 'static, D: PartialEq + 'static>(
    deps: D,
    build: impl Fn(&S, &D) -> Element<S> + 'static,
) -> Lazy<S, D> {
    Lazy {
        deps,
        build: Rc::new(build),
        stale: true,
        child_frame: Frame::default(),
    }
}

impl<S: 'static, D: PartialEq + 'static> Widget<S> for Lazy<S, D> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Lazy<S, D> = newer(newer_widget);
        self.stale = self.deps != incoming.deps;
        self.deps = incoming.deps;
        self.build = incoming.build;
        Change::NONE
    }

    fn children(&mut self, app: &S) -> Children<S> {
        if !self.stale {
            return Children::Keep;
        }
        self.stale = false;
        let element = (self.build)(app, &self.deps);
        self.child_frame = element.widget.frame();
        Children::New(vec![element])
    }

    #[cfg(debug_assertions)]
    fn describe_again(&self, app: &S) -> Option<Element<S>> {
        Some((self.build)(app, &self.deps))
    }

    fn frame(&self) -> Frame {
        self.child_frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let Some(child) = cx.children().first().copied() else {
            return Extent::ZERO;
        };
        let size = cx.measure(child, constraints);
        cx.place(child, 0.0, 0.0);
        size
    }
}

impl<S: 'static, D: PartialEq + 'static> From<Lazy<S, D>> for Element<S> {
    fn from(lazy: Lazy<S, D>) -> Self {
        Element::new(lazy)
    }
}
