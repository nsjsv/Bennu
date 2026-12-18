use std::time::Instant;

use crate::task::Task;

use super::FileBrowser;
use crate::app::{DOUBLE_CLICK_DISTANCE, DOUBLE_CLICK_THRESHOLD};
use crate::config::BlankDoubleClick;
use crate::model::{BlankArea, BrowserPaneId, LastPointerPress, Message, PressSpot};

impl FileBrowser {
    /// 这一下和上一下合成双击吗。合成了就把记录用掉，第三下重新算第一下；按着 Ctrl/Shift
    /// 是在多选，既不算双击，也不当下一次双击的第一下。
    pub(super) fn press_completes_double_click(&mut self, spot: PressSpot) -> bool {
        let previous = self.last_pointer_press.take();
        if self.keyboard_modifiers.control() || self.keyboard_modifiers.shift() {
            return false;
        }
        let now = Instant::now();
        let completes = previous.is_some_and(|previous| {
            now.duration_since(previous.at) <= DOUBLE_CLICK_THRESHOLD
                && match (&previous.spot, &spot) {
                    (PressSpot::Entry(first), PressSpot::Entry(second)) => first == second,
                    (PressSpot::Blank(first), PressSpot::Blank(second)) => {
                        first.distance(*second) < DOUBLE_CLICK_DISTANCE
                    }
                    _ => false,
                }
        });
        if !completes {
            self.last_pointer_press = Some(LastPointerPress { spot, at: now });
        }
        completes
    }

    /// 空白处按下：几块空白各有各的单击；和上一下合成双击、又设了要执行的命令时，
    /// 这一下只执行命令（第一下已经做完单击该做的）。
    pub(in crate::app) fn press_blank(
        &mut self,
        pane_id: BrowserPaneId,
        area: BlankArea,
    ) -> Task<Message> {
        self.activate_pane(pane_id);
        if self.pane_drag.is_some() || self.ctrl_shift_pane_drag_shortcut_is_pressed() {
            return Task::none();
        }
        if self.press_completes_double_click(PressSpot::Blank(self.cursor_or_origin())) {
            if let BlankDoubleClick::Run(target) = &self.user_config.blank_double_click {
                return self.invoke_shortcut_target(target.clone());
            }
        }
        match area {
            BlankArea::Pane => self.start_selection_marquee(),
            BlankArea::Column(directory) => self.start_column_blank_selection_marquee(directory),
            BlankArea::ColumnPlaceholder => self.handle_column_placeholder_pressed(),
            BlankArea::IconGridPanel(directory) => {
                self.cancel_expansion_follow_plans();
                self.start_icon_grid_panel_selection_marquee(directory)
            }
        }
    }
}
