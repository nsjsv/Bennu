//! 键盘导航：光标移动（↑↓←→/Home/End/PageUp/PageDown，Shift 扩选）、type-ahead 跳转与滚动跟随。
//! 列表、大图、多栏同一套：都在作用域（全部行 / 焦点栏）里按显示顺序走，落点的选中规则与鼠标单击
//! 同源（`land_on_entry`）。本模块只拥有键盘特有的状态：光标路径和 type-ahead 缓冲（缓冲与匹配规则
//! 与主程序同一份 `file_core::type_ahead`，惰性过期，不挂定时器）。

use std::path::{Path, PathBuf};
use std::time::Instant;

use bennu_theme::icon_grid_geometry::IconGridDirection;
use file_core::entry::FileKind;
use file_core::type_ahead::{self, TypeAheadBuffer};

use super::selection::SelectionGesture;
use super::{PickerKind, PickerSession, PickerViewMode, SessionEffect, SessionMessage};

/// 视口还没量到（首帧探针未回）时翻页按这么多条。
pub(super) const PAGE_FALLBACK_ROWS: isize = 10;

#[derive(Debug, Default)]
pub(crate) struct KeyboardNavState {
    /// 光标所在条目；None = 这个目录（这一栏）还没开始键盘导航。
    cursor: Option<PathBuf>,
    /// 键盘 → 进了一个还没列出来的文件夹：列出来后光标落到它的第一项。
    cursor_awaits_listing: Option<PathBuf>,
    type_ahead: TypeAheadBuffer,
}

impl KeyboardNavState {
    pub(crate) fn cursor(&self) -> Option<&Path> {
        self.cursor.as_deref()
    }

    pub(super) fn place_cursor(&mut self, path: &Path) {
        self.cursor = Some(path.to_path_buf());
        self.cursor_awaits_listing = None;
    }

    pub(super) fn clear_cursor(&mut self) {
        self.cursor = None;
        self.cursor_awaits_listing = None;
    }

    pub(super) fn await_listing(&mut self, directory: PathBuf) {
        self.cursor = None;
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

    /// 换目录：光标与缓冲一起作废。
    pub(crate) fn reset(&mut self) {
        self.clear_cursor();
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

    /// PageUp / PageDown：按一屏的条数挪（大图 = 屏行数 × 列数）。
    pub(crate) fn move_list_page(
        &mut self,
        pages: isize,
        gesture: SelectionGesture,
    ) -> SessionEffect {
        let step = self.page_step_entries_or_fallback();
        self.move_cursor(CursorTarget::By(pages.saturating_mul(step)), gesture)
    }

    /// 第一次按键只落到起点（选中的第一项，或第一行），不挪：从选中处出发。
    fn move_cursor(&mut self, target: CursorTarget, gesture: SelectionGesture) -> SessionEffect {
        self.keyboard_nav.clear_type_ahead();
        let scope = self.scope_entries();
        let Some(last) = scope.len().checked_sub(1) else {
            return SessionEffect::None;
        };
        let current = self
            .keyboard_nav
            .cursor()
            .and_then(|cursor| scope.iter().position(|entry| entry.path() == cursor));
        let index = match (target, current) {
            (CursorTarget::Start, _) => 0,
            (CursorTarget::End, _) => last,
            (CursorTarget::By(delta), Some(current)) => {
                current.saturating_add_signed(delta).min(last)
            }
            (CursorTarget::By(_), None) => scope
                .iter()
                .position(|entry| self.selection.contains(entry.path()))
                .unwrap_or(0),
        };
        let path = scope[index].path().to_path_buf();
        self.land_on_entry(&path, gesture);
        self.reveal_cursor()
    }

    /// type-ahead：从光标处往下找名字以所打内容开头的（同一个字母连按轮流跳）；找不到原地不动，
    /// 缓冲也不清（可能正打到一半）。
    pub(crate) fn push_type_ahead_char(&mut self, ch: char) -> SessionEffect {
        let query = self.keyboard_nav.type_ahead.push(ch, Instant::now());
        let scope = self.scope_entries();
        let names: Vec<_> = scope
            .iter()
            .map(|entry| entry.name().to_string_lossy())
            .collect();
        let current = self
            .keyboard_nav
            .cursor()
            .and_then(|cursor| scope.iter().position(|entry| entry.path() == cursor));
        let name = |index: usize| std::borrow::Cow::Borrowed(&*names[index]);
        let Some(index) = type_ahead::find_match(names.len(), name, current, &query) else {
            return SessionEffect::None;
        };
        let path = scope[index].path().to_path_buf();
        self.land_on_entry(&path, SelectionGesture::Replace);
        self.reveal_cursor()
    }

    pub(crate) fn reset_type_ahead(&mut self) {
        self.keyboard_nav.clear_type_ahead();
    }

    /// Esc 路由用：缓冲还活着（非空且没过期）时 Esc 先清它。
    pub(crate) fn type_ahead_is_active(&self) -> bool {
        self.keyboard_nav.type_ahead.is_active(Instant::now())
    }

    /// 光标所在的作用域条目。
    fn cursor_entry(&self) -> Option<&file_core::entry::DirectoryEntry> {
        let cursor = self.keyboard_nav.cursor()?;
        self.scope_entries()
            .into_iter()
            .find(|entry| entry.path() == cursor)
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

    /// 视图切换后揭示主选中项：只落光标并滚动跟随，不改选中集（多选集要完整保留）。
    pub(super) fn reveal_cursor_on(&mut self, path: &Path) -> SessionEffect {
        self.keyboard_nav.place_cursor(path);
        self.reveal_cursor()
    }

    /// 光标滚进视野：列表、大图在主滚动区；多栏在焦点栏。
    fn reveal_cursor(&mut self) -> SessionEffect {
        match self.view_mode() {
            PickerViewMode::Columns => self.columns_reveal_cursor(),
            PickerViewMode::List | PickerViewMode::Icons => self.scroll_list_to_cursor(),
        }
    }

    /// 光标条目不在视口里时把偏移贴到对应边（上方贴顶、下方贴底），交给 main 执行 scroll_to（即时到位，
    /// 不触发惯性）。视口还没量到时跳过，量到后下一次移动就能跟上。
    fn scroll_list_to_cursor(&mut self) -> SessionEffect {
        let Some(cursor) = self.keyboard_nav.cursor() else {
            return SessionEffect::None;
        };
        let Some(index) = self.rows.iter().position(|row| row.entry.path() == cursor) else {
            return SessionEffect::None;
        };
        let Some(viewport) = self.scrollbar_viewport_for(&super::SessionScrollRegion::List) else {
            return SessionEffect::None;
        };
        let (row_top, row_height) = self.cursor_row_span(index);
        let row_bottom = row_top + row_height;
        let target = if row_top < viewport.offset_y {
            row_top
        } else if row_bottom > viewport.offset_y + viewport.viewport_height {
            row_bottom - viewport.viewport_height
        } else {
            return SessionEffect::None;
        };
        let max_offset = (viewport.content_height - viewport.viewport_height).max(0.0);
        let clamped = target.clamp(0.0, max_offset);
        self.record_keyboard_list_scroll(clamped);
        // 偏移突变让新行进入可见区间：与滚动路径同源补排缩略图。
        self.schedule_visible_thumbnails();
        SessionEffect::ScrollListTo { offset_y: clamped }
    }
}
