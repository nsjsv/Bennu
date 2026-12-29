//! 键盘导航：光标移动（↑↓←→/Home/End/PageUp/PageDown，Shift 扩选）、type-ahead 跳转与滚动跟随。
//! 列表、大图、多栏同一套：都在作用域（全部行 / 焦点栏）里按显示顺序走，落点的选中规则与鼠标单击
//! 同源（`choose`），光标和选中记在一起。本模块只拥有键盘特有的状态：type-ahead 缓冲（缓冲与匹配规则
//! 与主程序同一份 `file_core::type_ahead`，惰性过期，不挂定时器）。

use std::path::{Path, PathBuf};
use std::time::Instant;

use bennu_theme::icon_grid_geometry::IconGridDirection;
use file_core::entry::FileKind;
use file_core::type_ahead::{self, TypeAheadBuffer};
use tondo_ui::Settled;

use super::selection::SelectionGesture;
use super::{PickerKind, PickerSession, PickerViewMode, SessionEffect, SessionMessage};

/// 列表拿着焦点时翻页归它（知道自己多高）；焦点在别处时按这么多条。
const PAGE_ROWS: isize = 10;

#[derive(Debug, Default)]
pub(crate) struct KeyboardNavState {
    /// 键盘 → 进了一个还没列出来的文件夹：列出来后光标落到它的第一项。
    cursor_awaits_listing: Option<PathBuf>,
    type_ahead: TypeAheadBuffer,
}

impl KeyboardNavState {
    pub(super) fn await_listing(&mut self, directory: PathBuf) {
        self.cursor_awaits_listing = Some(directory);
    }

    /// `directory` 刚列出来：光标是不是在等它。
    pub(super) fn take_awaited_listing(&mut self, directory: &Path) -> bool {
        let awaited = self.cursor_awaits_listing.as_deref() == Some(directory);
        if awaited {
            self.cursor_awaits_listing = None;
        }
        awaited
    }

    /// 换目录、换栏：不再等了，缓冲作废。
    pub(crate) fn reset(&mut self) {
        self.cursor_awaits_listing = None;
        self.type_ahead.clear();
    }

    pub(crate) fn clear_type_ahead(&mut self) {
        self.type_ahead.clear();
    }
}

/// 光标要去哪：相对挪几条，或者跳到头尾。
#[derive(Debug, Clone, Copy)]
enum CursorTarget {
    By(isize),
    Start,
    End,
}

impl PickerSession {
    /// ↑↓（大图还有 ←→）：按条挪。
    pub(crate) fn move_list_cursor(
        &mut self,
        delta: isize,
        gesture: SelectionGesture,
    ) -> SessionEffect {
        self.move_cursor(CursorTarget::By(delta), gesture)
    }

    /// Home / End。
    pub(crate) fn jump_list_cursor(
        &mut self,
        to_end: bool,
        gesture: SelectionGesture,
    ) -> SessionEffect {
        self.move_cursor(
            if to_end {
                CursorTarget::End
            } else {
                CursorTarget::Start
            },
            gesture,
        )
    }

    /// PageUp / PageDown。
    pub(crate) fn move_list_page(
        &mut self,
        pages: isize,
        gesture: SelectionGesture,
    ) -> SessionEffect {
        self.move_cursor(CursorTarget::By(pages * PAGE_ROWS), gesture)
    }

    /// 第一次按键只落到起点（选中的第一项，或第一行），不挪：从选中处出发。
    fn move_cursor(&mut self, target: CursorTarget, gesture: SelectionGesture) -> SessionEffect {
        self.keyboard_nav.clear_type_ahead();
        let Some(last) = self.scope().rows.len().checked_sub(1) else {
            return SessionEffect::None;
        };
        let row = match (target, self.selection.cursor()) {
            (CursorTarget::Start, _) => 0,
            (CursorTarget::End, _) => last,
            (CursorTarget::By(delta), Some(current)) => {
                current.saturating_add_signed(delta).min(last)
            }
            (CursorTarget::By(_), None) => self.selection.iter().next().unwrap_or(0),
        };
        self.land_by_key(row, gesture)
    }

    /// 键盘挪到第 `row` 行；多栏里落在文件夹上就在右边打开给人看。
    fn land_by_key(&mut self, row: usize, gesture: SelectionGesture) -> SessionEffect {
        self.land_on_row(row, gesture);
        match (self.view_mode(), gesture) {
            (PickerViewMode::Columns, SelectionGesture::Replace) => {
                self.columns_choice_settled(self.columns.focused(), Settled::Stepped)
            }
            _ => SessionEffect::None,
        }
    }

    /// type-ahead：从光标处往下找名字以所打内容开头的（同一个字母连按轮流跳）；找不到原地不动，
    /// 缓冲也不清（可能正打到一半）。
    pub(crate) fn push_type_ahead_char(&mut self, ch: char) -> SessionEffect {
        let query = self.keyboard_nav.type_ahead.push(ch, Instant::now());
        let scope = self.scope();
        let name = |row: usize| scope.entry(row).name().to_string_lossy();
        let from = self.selection.cursor();
        match type_ahead::find_match(scope.rows.len(), name, from, &query) {
            Some(row) => self.land_by_key(row, SelectionGesture::Replace),
            None => SessionEffect::None,
        }
    }

    pub(crate) fn reset_type_ahead(&mut self) {
        self.keyboard_nav.clear_type_ahead();
    }

    /// Esc 路由用：缓冲还活着（非空且没过期）时 Esc 先清它。
    pub(crate) fn type_ahead_is_active(&self) -> bool {
        self.keyboard_nav.type_ahead.is_active(Instant::now())
    }

    /// 回车：光标在文件夹上（且不是选文件夹）就进去——列表进入目录，多栏打开子栏；
    /// 其余返回 None，调用方走确认。
    pub(crate) fn keyboard_enter_activation(&self) -> Option<SessionMessage> {
        if matches!(
            self.kind,
            PickerKind::OpenFile {
                directory: true,
                ..
            }
        ) {
            return None;
        }
        let entry = self.cursor_entry()?;
        if entry.followed_kind() != FileKind::Directory {
            return None;
        }
        let path = entry.path().to_path_buf();
        Some(match self.view_mode() {
            PickerViewMode::Columns => SessionMessage::ColumnEntryDoubleClicked {
                lane: self.columns.focused(),
                path,
            },
            PickerViewMode::List | PickerViewMode::Icons => {
                SessionMessage::EntryDoubleClicked { path }
            }
        })
    }

    /// ←/→ 没有光标位移语义时的动作：列表 = 光标所在文件夹展开/收起；多栏 = 回父栏 / 进子栏。
    pub(crate) fn arrow_secondary_action(
        &self,
        direction: IconGridDirection,
    ) -> Option<SessionMessage> {
        if self.view_mode() == PickerViewMode::Columns {
            return match direction {
                IconGridDirection::Left => Some(SessionMessage::ColumnsBackwardRequested),
                IconGridDirection::Right => Some(SessionMessage::ColumnsForwardRequested),
                _ => None,
            };
        }
        let entry = self.cursor_entry()?;
        (entry.followed_kind() == FileKind::Directory).then(|| SessionMessage::EntryExpandToggled {
            path: entry.path().to_path_buf(),
        })
    }
}
