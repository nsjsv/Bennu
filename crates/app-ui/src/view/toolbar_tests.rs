//! 整个主窗口按真实控件排一遍：上下两条在宽、窄（缩地址栏、收「»」）、排两行时都排得出来。

use std::path::PathBuf;

use iced::advanced::layout;
use iced::advanced::widget::Tree;
use iced::{Font, Pixels, Size};

use crate::app::FileBrowser;
use crate::config;
use crate::model::BrowserLocation;

pub(crate) fn browser(width: f32) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/tmp"));
    browser.main_window_width = width;
    browser.main_window_height = 700.0;
    browser
}

/// 把主窗口按 `browser` 此刻的状态真排一遍（编辑工具栏的测试也用）。
pub(crate) fn lay_out(browser: &FileBrowser) {
    let width = browser.main_window_width;
    let mut element = super::super::view_browser(browser);
    let mut tree = Tree::new(&element);
    let renderer =
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(13.0)));
    let limits = layout::Limits::new(Size::ZERO, Size::new(width, 700.0));
    let node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &limits);
    assert_eq!(node.size(), Size::new(width, 700.0));
}

#[test]
fn the_main_window_lays_out_with_both_toolbars_wide_and_narrow() {
    lay_out(&browser(1200.0));
    // 内容栏只剩两百多：地址栏缩到最窄，按钮收进「»」。
    lay_out(&browser(480.0));
}

/// 上下两条都排了两行：宽、窄都排得出来，顶栏按画出来的行数让位。
#[test]
fn the_main_window_lays_out_with_two_rows_on_both_bars() {
    use crate::toolbar::{ToolbarBar, ToolbarItem, ToolbarRow};

    for width in [1200.0, 480.0] {
        let mut config = config::default_user_config();
        config.toolbars.insert(
            ToolbarItem::LocalSend,
            ToolbarBar::Top,
            ToolbarRow::Second,
            0,
        );
        config.toolbars.insert(
            ToolbarItem::SearchBox,
            ToolbarBar::Bottom,
            ToolbarRow::Second,
            0,
        );
        let (mut browser, _) = FileBrowser::new(config);
        browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/tmp"));
        browser.main_window_width = width;
        browser.main_window_height = 700.0;
        assert_eq!(browser.top_toolbar().rows.len(), 2);
        assert_eq!(browser.bottom_toolbar_rows().len(), 2);
        lay_out(&browser);
    }
}

/// 主窗口里挂着落点标记的工具栏项：拖文件时量得到的就是这些。侧栏里的 LocalSend 行用同一种
/// 标记，按它们在侧栏宽度以内筛掉。
pub(crate) fn toolbar_drop_targets(browser: &FileBrowser) -> Vec<crate::model::FileDropTarget> {
    use iced::advanced::widget::{self, Operation};
    use iced::advanced::Layout;

    use crate::file_drag_hit_test_bounds::FileDragHitTestMarker;

    struct Collect {
        content_left: f32,
        targets: Vec<crate::model::FileDropTarget>,
    }
    impl Operation for Collect {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
        fn custom(
            &mut self,
            _id: Option<&widget::Id>,
            bounds: iced::Rectangle,
            state: &mut dyn std::any::Any,
        ) {
            if let Some(FileDragHitTestMarker::FixedTarget { target }) =
                state.downcast_ref::<FileDragHitTestMarker>()
            {
                if bounds.x >= self.content_left {
                    self.targets.push(target.clone());
                }
            }
        }
    }

    let width = browser.main_window_width;
    let mut element = super::super::view_browser(browser);
    let mut tree = Tree::new(&element);
    let renderer =
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(13.0)));
    let limits = layout::Limits::new(Size::ZERO, Size::new(width, 700.0));
    let node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &limits);
    let mut collect = Collect {
        content_left: browser.sidebar_layout_width(),
        targets: Vec::new(),
    };
    element
        .as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut collect);
    collect.targets
}
