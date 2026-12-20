//! 窗口根部决定「可点的控件」显示箭头还是手形。
//!
//! iced 的 `button` 把手形写死在自己的 `mouse_interaction` 里，全程序有几百处按钮，
//! 另有二十来处显式 `.interaction(Pointer)`；逐处改就是把同一条政策撒在各个控件里。
//! 所以政策只在窗口根部有一个主人：根部包一层 [`control_pointer`]，把子树报上来的
//! `Pointer` 按设置改成 `Idle`，各控件完全不知道这件事。
//!
//! `Interaction` 没有单独的「链接」变体，真链接和按钮在子树里都是 `Pointer`，根部分不出来。
//! 所以真链接自己在返回 `Pointer` 时调 [`LinkPointer::mark_hovered`] 报到，根部看到有人报到
//! 就保留手形。
//!
//! 这一层两种设置下都存在：根部控件类型一变，iced 会把每个窗口的部件状态（滚动位置、
//! 输入焦点）整棵重建，切设置不能有这个代价。



#[cfg(test)]
#[path = "control_pointer_tests.rs"]
mod tests;
