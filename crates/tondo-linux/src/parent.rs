//! 父窗口是本程序的另一个窗口时，挂在哪个下面，开着的模态窗口挡着哪些窗口的输入（两种显示协议一样算）。

use tondo::{InputEvent, Parent, Window};

/// 第 `index` 个窗口挂在第几个窗口下面（`spec` 按下标给出开着的 `count` 个窗口）。父窗口没开着、不是
/// 本程序的窗口时没有；挂成一圈（应用让两个窗口互为父窗口，Wayland 合成器会断开连接）时，圈上的都不挂。
pub(crate) fn own_parent<'a>(
    count: usize,
    spec: impl Fn(usize) -> &'a Window,
    index: usize,
) -> Option<usize> {
    let parent_of = |at: usize| match spec(at).parent {
        Some(Parent::Window(id)) => (0..count).find(|&other| spec(other).id == id),
        _ => None,
    };
    let parent = parent_of(index)?;
    let mut ancestor = Some(parent);
    for _ in 0..count {
        match ancestor {
            Some(at) if at == index => return None,
            Some(at) => ancestor = parent_of(at),
            None => break,
        }
    }
    Some(parent)
}

/// 各窗口被哪个模态窗口挡着（`spec` 同 [`own_parent`]）：开着的模态窗口挡着它的各层父窗口。挡着的模态窗口自己
/// 又被挡着时（模态窗口上又开了模态窗口）给最上面那个：在被挡着的窗口上点一下，提到前面的是要先处理的那个。
pub(crate) fn modal_blockers<'a>(
    count: usize,
    spec: impl Fn(usize) -> &'a Window,
) -> Vec<Option<usize>> {
    let mut blockers = vec![None; count];
    for modal in (0..count).filter(|&at| spec(at).modal) {
        let mut ancestor = own_parent(count, &spec, modal);
        // 父窗口链不成圈（`own_parent` 不挂圈上的），最多走 `count` 步。
        for _ in 0..count {
            let Some(at) = ancestor else {
                break;
            };
            blockers[at] = Some(modal);
            ancestor = own_parent(count, &spec, at);
        }
    }
    for index in 0..count {
        for _ in 0..count {
            match blockers[index].and_then(|modal| blockers[modal]) {
                Some(above) => blockers[index] = Some(above),
                None => break,
            }
        }
    }
    blockers
}

/// 被模态窗口挡着的窗口收不收这件事：用户的指针、滚轮、按键、输入法、拖进来的不收；松开照收（按下在模态窗口
/// 开出来之前，按着的控件要知道松开了），窗口管理器、剪贴板、弹出面的消息照收。
pub(crate) fn reaches_blocked_window(event: &InputEvent) -> bool {
    !matches!(
        event,
        InputEvent::PointerMoved { .. }
            | InputEvent::PointerPressed { .. }
            | InputEvent::Scroll { .. }
            | InputEvent::Key(_)
            | InputEvent::Ime(_)
            | InputEvent::DragEntered { .. }
            | InputEvent::DragMoved { .. }
            | InputEvent::Dropped { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::{modal_blockers, own_parent};
    use tondo::{Parent, Window};

    fn windows(parents: &[Option<u64>]) -> Vec<Window> {
        parents
            .iter()
            .enumerate()
            .map(|(id, parent)| {
                let window = Window::new(id as u64, "");
                match parent {
                    Some(parent) => window.parent(Parent::Window(*parent)),
                    None => window,
                }
            })
            .collect()
    }

    fn parents(windows: &[Window]) -> Vec<Option<usize>> {
        (0..windows.len())
            .map(|index| own_parent(windows.len(), |at| &windows[at], index))
            .collect()
    }

    #[test]
    fn a_chain_links_each_window_to_its_parent_wherever_it_is_listed() {
        // 2 挂在 0 下面、0 挂在 1 下面：父窗口排在后面也找得到。
        assert_eq!(
            parents(&windows(&[Some(1), None, Some(0)])),
            [Some(1), None, Some(0)]
        );
    }

    #[test]
    fn missing_parents_and_loops_are_left_standalone() {
        // 0 的父窗口没开着；1、2 互为父窗口；3 挂在自己下面；4 挂在圈上的 1 下面：圈外的照挂。
        assert_eq!(
            parents(&windows(&[Some(9), Some(2), Some(1), Some(3), Some(1)])),
            [None, None, None, None, Some(1)]
        );
        let foreign = [Window::new(0, "").parent(Parent::X11(0x2a00007))];
        assert_eq!(parents(&foreign), [None], "别的程序的窗口不在这里算");
    }

    #[test]
    fn a_modal_window_blocks_its_ancestors_and_the_topmost_modal_wins() {
        // 0 ← 1（模态）← 3（模态）；2 挂在 0 下面但不模态：不挡。4 是模态但父窗口是别的程序的：本程序里不挡。
        let mut list = windows(&[None, Some(0), Some(0), Some(1), None]);
        list[1].modal = true;
        list[3].modal = true;
        list[4] = Window::new(4, "").parent(Parent::X11(0x2a00007)).modal();
        assert_eq!(
            modal_blockers(list.len(), |at| &list[at]),
            [Some(3), Some(3), None, None, None]
        );
        list[3].modal = false;
        assert_eq!(
            modal_blockers(list.len(), |at| &list[at]),
            [Some(1), None, None, None, None],
            "里面那个不模态了，挡着的换成外面那个"
        );
    }
}
