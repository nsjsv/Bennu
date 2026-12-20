//! 在主窗口里摆工具栏：编辑状态、拖起 / 放下 / 移除、恢复默认。改布局只走 `ToolbarLayout` 的
//! `insert` / `remove`，每次改完就存。

use std::time::{Duration, Instant};

use bennu_ui_types::Point;
use crate::task::{Task, UiTask};

use super::{FileBrowser, POINTER_DRAG_ACTIVATION_DISTANCE};
use crate::model::Message;
use crate::toolbar::{
    ToolbarBar, ToolbarIcon, ToolbarIcons, ToolbarItem, ToolbarLayout, ToolbarRow,
};

/// 进入编辑时淡罩、面板出现的时长。
pub(crate) const TOOLBAR_EDITING_ENTER_DURATION: Duration = Duration::from_millis(180);

#[derive(Debug, Clone)]
pub(crate) enum ToolbarEditingMessage {
    Finished,
    FilterChanged(String),
    DragStarted(ToolbarDragOrigin),
    /// 拖动中指针在一条栏的某一行上的插入位置变了：`index` 按这条栏不画正在拖的项之后的
    /// 序列算。
    DropTargetMoved(ToolbarDropTarget),
    /// 指针离开了这一行：只在记着的插入位置正是这一行报的时才清掉（各行各报各的，先后不定）。
    DropTargetLeft {
        bar: ToolbarBar,
        strip: u8,
    },
    ResetRequested,
    ResetConfirmed,
    /// 右键栏上的项（布局下标）：能换图标的打开更改图标页。
    IconChoiceRequested {
        bar: ToolbarBar,
        index: usize,
    },
    /// 挑了内置图标；`None` 是恢复默认。
    IconChanged {
        item: ToolbarItem,
        icon: Option<ToolbarIcon>,
    },
    PictureRequested(ToolbarItem),
    IconChoiceClosed,
}

/// 从哪拖起来的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ToolbarDragOrigin {
    Palette(ToolbarItem),
    Bar { bar: ToolbarBar, index: usize },
}

/// 拖着的项此刻要插进哪里。`strip` 是报它的那一行控件（一条栏画成几行时各报各的），`row`
/// 是放进布局的哪一行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ToolbarDropTarget {
    pub(crate) bar: ToolbarBar,
    pub(crate) strip: u8,
    pub(crate) row: ToolbarRow,
    pub(crate) index: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct ToolbarEditing {
    pub(crate) filter: String,
    pub(crate) drag: Option<ToolbarDrag>,
    /// 「恢复默认」点过一次，再点才真恢复。
    pub(crate) reset_confirmation: bool,
    pub(crate) opened_at: Instant,
    /// 正在给它换图标：面板画更改图标页。
    pub(crate) icon_choice: Option<ToolbarItem>,
    /// 编辑期间布局改过几次：栏按布局下标认项来做滑动，布局一改下标就对不上了，要从头算。
    pub(crate) revision: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct ToolbarDrag {
    pub(crate) origin: ToolbarDragOrigin,
    pub(crate) item: ToolbarItem,
    /// 按下后第一次收到指针移动时的位置，激活距离从这里量。不用按下那一刻记着的指针位置：
    /// 指针在面板、淡罩上时它们接住了移动，窗口根部记的位置是旧的。
    press: Option<Point>,
    /// 按下后挪过激活距离才算拖起；之前松手只是点了一下。
    pub(crate) activated: bool,
    pub(crate) target: Option<ToolbarDropTarget>,
}

impl ToolbarDrag {
    /// 拖起来以后，它原来那一格不再画（布局要到放下才改）。
    pub(crate) fn lifted_from(&self) -> Option<(ToolbarBar, usize)> {
        match self.origin {
            ToolbarDragOrigin::Bar { bar, index } if self.activated => Some((bar, index)),
            ToolbarDragOrigin::Bar { .. } | ToolbarDragOrigin::Palette(_) => None,
        }
    }
}

impl ToolbarEditing {
    pub(crate) fn enter_progress(&self) -> f32 {
        crate::animation::elapsed_fraction(self.opened_at, TOOLBAR_EDITING_ENTER_DURATION)
    }

    pub(crate) fn dragging(&self) -> Option<&ToolbarDrag> {
        self.drag.as_ref().filter(|drag| drag.activated)
    }
}

impl FileBrowser {
    pub(super) fn handle_toolbar_editing_message(
        &mut self,
        message: ToolbarEditingMessage,
    ) -> Task<Message> {
        let Some(editing) = self.toolbar_editing.as_mut() else {
            return Task::none();
        };
        match message {
            ToolbarEditingMessage::Finished => return self.finish_toolbar_editing(),
            ToolbarEditingMessage::FilterChanged(filter) => editing.filter = filter,
            ToolbarEditingMessage::DragStarted(origin) => {
                editing.reset_confirmation = false;
                let layout = &self.user_config.toolbars;
                let item = match &origin {
                    // 面板里已经放进栏的项是淡的、不该拖得起来；这里再守一次。
                    ToolbarDragOrigin::Palette(item)
                        if item.repeatable() || !layout.contains(item) =>
                    {
                        item.clone()
                    }
                    ToolbarDragOrigin::Palette(_) => return Task::none(),
                    ToolbarDragOrigin::Bar { bar, index } => match layout.items(*bar).get(*index) {
                        Some(item) => item.clone(),
                        None => return Task::none(),
                    },
                };
                editing.drag = Some(ToolbarDrag {
                    origin,
                    item,
                    press: None,
                    activated: false,
                    target: None,
                });
            }
            ToolbarEditingMessage::DropTargetMoved(target) => {
                if let Some(drag) = editing.drag.as_mut().filter(|drag| drag.activated) {
                    drag.target = Some(target);
                }
            }
            ToolbarEditingMessage::DropTargetLeft { bar, strip } => {
                if let Some(drag) = editing.drag.as_mut() {
                    if drag
                        .target
                        .is_some_and(|target| target.bar == bar && target.strip == strip)
                    {
                        drag.target = None;
                    }
                }
            }
            ToolbarEditingMessage::ResetRequested => editing.reset_confirmation = true,
            ToolbarEditingMessage::ResetConfirmed => {
                editing.reset_confirmation = false;
                editing.revision += 1;
                // 换过的图标一起回去：恢复默认就是整份工具栏设置回到没动过的样子。
                self.user_config.toolbars = ToolbarLayout::default();
                self.user_config.toolbar_icons = ToolbarIcons::default();
                return self.persist_user_preferences_command();
            }
            ToolbarEditingMessage::IconChoiceRequested { bar, index } => {
                self.open_toolbar_icon_choice(bar, index);
            }
            ToolbarEditingMessage::IconChanged { item, icon } => {
                return self.change_toolbar_icon(item, icon);
            }
            ToolbarEditingMessage::PictureRequested(item) => {
                return self.choose_toolbar_picture(item);
            }
            ToolbarEditingMessage::IconChoiceClosed => editing.icon_choice = None,
        }
        Task::none()
    }

    /// 右键菜单「自定义工具栏…」、设置里的入口。从设置窗口来时先把主窗口叫到前面。
    pub(super) fn begin_toolbar_editing(&mut self) -> Task<Message> {
        self.context_menu = None;
        let cancel_address_editing = self.cancel_address_editing();
        self.summoned_search_box = false;
        self.toolbar_editing = Some(ToolbarEditing {
            filter: String::new(),
            drag: None,
            reset_confirmation: false,
            opened_at: Instant::now(),
            icon_choice: None,
            revision: 0,
        });
        Task::batch([
            cancel_address_editing,
            Task::window(
                self.main_window,
                crate::ui_request::WindowRequest::GainFocus,
            ),
        ])
    }

    pub(super) fn finish_toolbar_editing(&mut self) -> Task<Message> {
        self.toolbar_editing = None;
        Task::none()
    }

    /// Esc：拖着的先放弃这次拖动，否则结束编辑（和「完成」一样，改动早已存好）。
    pub(super) fn escape_toolbar_editing(&mut self) -> Option<Task<Message>> {
        let editing = self.toolbar_editing.as_mut()?;
        // 一层一层退：先放下正在拖的，再从更改图标页回到项目列表，最后才结束编辑。
        if editing.drag.take().is_some() || editing.icon_choice.take().is_some() {
            return Some(Task::none());
        }
        Some(self.finish_toolbar_editing())
    }

    pub(super) fn update_toolbar_drag(&mut self, position: Point) {
        let Some(drag) = self
            .toolbar_editing
            .as_mut()
            .and_then(|editing| editing.drag.as_mut())
        else {
            return;
        };
        match drag.press {
            None => drag.press = Some(position),
            Some(press) if !drag.activated => {
                drag.activated = press.distance(position) >= POINTER_DRAG_ACTIVATION_DISTANCE;
            }
            Some(_) => {}
        }
    }

    /// 松手：落在栏里就放到那里；从栏上拖起、落在栏外就移除；从面板拖起落在栏外什么都不做。
    pub(super) fn finish_toolbar_drag(&mut self) -> Task<Message> {
        let Some(editing) = self.toolbar_editing.as_mut() else {
            return Task::none();
        };
        let Some(drag) = editing.drag.take() else {
            return Task::none();
        };
        if !drag.activated {
            return Task::none();
        }
        if drag.target.is_some() || matches!(drag.origin, ToolbarDragOrigin::Bar { .. }) {
            editing.revision += 1;
        }
        let layout = &mut self.user_config.toolbars;
        match (drag.origin, drag.target) {
            (ToolbarDragOrigin::Palette(_), None) => return Task::none(),
            (ToolbarDragOrigin::Palette(item), Some(target)) => {
                layout.insert(item, target.bar, target.row, target.index);
            }
            (ToolbarDragOrigin::Bar { bar, index }, target) => {
                let Some(item) = layout.remove(bar, index) else {
                    return Task::none();
                };
                if let Some(target) = target {
                    layout.insert(item, target.bar, target.row, target.index);
                }
            }
        }
        self.persist_user_preferences_command()
    }

    pub(super) fn toolbar_editing_animation_is_active(&self) -> bool {
        self.toolbar_editing
            .as_ref()
            .is_some_and(|editing| editing.enter_progress() < 1.0)
    }
}

#[cfg(test)]
#[path = "toolbar_editing_tests.rs"]
mod tests;
