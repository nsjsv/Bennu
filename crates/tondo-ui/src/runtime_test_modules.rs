//! 走一遍真的运行（事件、排版、画）的测试，每个文件一个主题。

use super::{harness, Runtime};

#[path = "access_tests.rs"]
mod access_tests;
#[path = "awaited_text_tests.rs"]
mod awaited_text_tests;
#[path = "between_tests.rs"]
mod between_tests;
#[path = "busy_tests.rs"]
mod busy_tests;
#[path = "carry_tests.rs"]
mod carry_tests;
#[path = "checkerboard_tests.rs"]
mod checkerboard_tests;
#[path = "columnar_tests.rs"]
mod columnar_tests;
#[path = "controls_tests.rs"]
mod controls_tests;
#[path = "ctrl_wheel_tests.rs"]
mod ctrl_wheel_tests;
#[path = "delayed_tests.rs"]
mod delayed_tests;
#[path = "details_tests.rs"]
mod details_tests;
#[path = "dialog_tests.rs"]
mod dialog_tests;
#[path = "dock_tests.rs"]
mod dock_tests;
#[path = "dots_tests.rs"]
mod dots_tests;
#[path = "drop_into_tests.rs"]
mod drop_into_tests;
#[path = "dropdown_tests.rs"]
mod dropdown_tests;
#[path = "edit_menu_tests.rs"]
mod edit_menu_tests;
#[path = "faded_tests.rs"]
mod faded_tests;
#[path = "filmstrip_tests.rs"]
mod filmstrip_tests;
#[path = "fitted_tests.rs"]
mod fitted_tests;
#[path = "floating_tests.rs"]
mod floating_tests;
#[path = "gathering_tests.rs"]
mod gathering_tests;
#[path = "gestures_tests.rs"]
mod gestures_tests;
#[path = "glow_tests.rs"]
mod glow_tests;
#[path = "group_tests.rs"]
mod group_tests;
#[path = "handle_tests.rs"]
mod handle_tests;
#[path = "header_tests.rs"]
mod header_tests;
#[path = "hover_caption_tests.rs"]
mod hover_caption_tests;
#[path = "hover_overlay_tests.rs"]
mod hover_overlay_tests;
#[path = "in_place_tests.rs"]
mod in_place_tests;
#[path = "inert_tests.rs"]
mod inert_tests;
#[path = "item_tests.rs"]
mod item_tests;
#[path = "key_capture_tests.rs"]
mod key_capture_tests;
#[path = "keyboard_tests.rs"]
mod keyboard_tests;
#[path = "list_focus_tests.rs"]
mod list_focus_tests;
#[path = "list_place_tests.rs"]
mod list_place_tests;
#[path = "list_random_tests.rs"]
mod list_random_tests;
#[path = "list_rail_tests.rs"]
mod list_rail_tests;
#[path = "long_markdown_tests.rs"]
mod long_markdown_tests;
#[path = "looks_tests.rs"]
mod looks_tests;
#[path = "markdown_costs_tests.rs"]
mod markdown_costs_tests;
#[path = "markdown_editor_marked_tests.rs"]
mod markdown_editor_marked_tests;
#[path = "markdown_editor_tests.rs"]
mod markdown_editor_tests;
#[path = "markdown_html_tests.rs"]
mod markdown_html_tests;
#[path = "markdown_links_tests.rs"]
mod markdown_links_tests;
#[path = "markdown_pictures_tests.rs"]
mod markdown_pictures_tests;
#[path = "markdown_view_tests.rs"]
mod markdown_view_tests;
#[path = "media_tests.rs"]
mod media_tests;
#[path = "menu_tests.rs"]
mod menu_tests;
#[path = "menu_button_row_tests.rs"]
mod menu_button_row_tests;
#[path = "menu_dots_tests.rs"]
mod menu_dots_tests;
#[path = "morph_tests.rs"]
mod morph_tests;
#[path = "motion_tests.rs"]
mod motion_tests;
#[path = "move_tests.rs"]
mod move_tests;
#[path = "nav_arrange_tests.rs"]
mod nav_arrange_tests;
#[path = "nav_extras_tests.rs"]
mod nav_extras_tests;
#[path = "nav_nest_tests.rs"]
mod nav_nest_tests;
#[path = "option_card_tests.rs"]
mod option_card_tests;
#[path = "options_tests.rs"]
mod options_tests;
#[path = "outline_tests.rs"]
mod outline_tests;
#[path = "overflow_row_tests.rs"]
mod overflow_row_tests;
#[path = "overlay_tests.rs"]
mod overlay_tests;
#[path = "pages_tests.rs"]
mod pages_tests;
#[path = "past_end_tests.rs"]
mod past_end_tests;
#[path = "pile_tests.rs"]
mod pile_tests;
#[path = "pull_grid_tests.rs"]
mod pull_grid_tests;
#[path = "pocket_tests.rs"]
mod pocket_tests;
#[path = "pointer_tests.rs"]
mod pointer_tests;
#[path = "records_costs_tests.rs"]
mod records_costs_tests;
#[path = "records_tests.rs"]
mod records_tests;
#[path = "reorder_bar_tests.rs"]
mod reorder_bar_tests;
#[path = "reorder_row_tests.rs"]
mod reorder_row_tests;
#[path = "reorder_tests.rs"]
mod reorder_tests;
#[path = "rested_text_tests.rs"]
mod rested_text_tests;
#[path = "reveal_tests.rs"]
mod reveal_tests;
#[path = "ring_tests.rs"]
mod ring_tests;
#[path = "scroll_across_tests.rs"]
mod scroll_across_tests;
#[path = "scroll_bar_tests.rs"]
mod scroll_bar_tests;
#[path = "scroll_says_tests.rs"]
mod scroll_says_tests;
#[path = "scroll_tests.rs"]
mod scroll_tests;
#[path = "select_tests.rs"]
mod select_tests;
#[path = "settings_tests.rs"]
mod settings_tests;
#[path = "share_line_tests.rs"]
mod share_line_tests;
#[path = "shortcuts_tests.rs"]
mod shortcuts_tests;
#[path = "slider_hint_tests.rs"]
mod slider_hint_tests;
#[path = "sliding_out_tests.rs"]
mod sliding_out_tests;
#[path = "split_button_tests.rs"]
mod split_button_tests;
#[path = "split_fold_tests.rs"]
mod split_fold_tests;
#[path = "split_tests.rs"]
mod split_tests;
#[path = "spotlight_tests.rs"]
mod spotlight_tests;
#[path = "stack_tests.rs"]
mod stack_tests;
#[path = "stage_tests.rs"]
mod stage_tests;
#[path = "stretch_tests.rs"]
mod stretch_tests;
#[path = "strip_tests.rs"]
mod strip_tests;
#[path = "swap_tests.rs"]
mod swap_tests;
#[path = "tag_tests.rs"]
mod tag_tests;
#[path = "runtime_tests.rs"]
mod tests;
#[path = "text_motion_tests.rs"]
mod text_motion_tests;
#[path = "text_overhang_tests.rs"]
mod text_overhang_tests;
#[path = "text_tests.rs"]
mod text_tests;
#[path = "title_bar_tests.rs"]
mod title_bar_tests;
#[path = "translucent_tests.rs"]
mod translucent_tests;
#[path = "underglow_tests.rs"]
mod underglow_tests;
#[path = "unfold_tests.rs"]
mod unfold_tests;
#[path = "unfolded_tests.rs"]
mod unfolded_tests;
#[path = "video_tests.rs"]
mod video_tests;
#[path = "view_change_tests.rs"]
mod view_change_tests;
#[path = "wall_tests.rs"]
mod wall_tests;
#[path = "windows_tests.rs"]
mod windows_tests;
#[path = "zoom_image_tests.rs"]
mod zoom_image_tests;
