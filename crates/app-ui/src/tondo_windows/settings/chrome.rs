//! 设置窗口的架子：左边分类栏（两种样子见 [`bennu_tondo::rail`]），右边一张纸，顶上浮着分类名那一条。

use bennu_theme::icons::IconSymbol;
use bennu_tondo::rail::{rail, rail_margin};
use tondo_ui::{
    container, drag_window, icon_button, nav, pages, row, scroll, text, Align, Edges, Element,
    TextSize, Tone,
};

use super::snapshot::{Page, SettingsSnapshot};
use crate::model::{Message, SettingsCategory, WindowControlSide};
use crate::tondo_windows::app::{close_button, header_row, WindowsApp, CLOSE_INSET, HEADER_HEIGHT};
use crate::tondo_windows::page::{sheet, SHEET_INSET};

/// 没记过大小时开多大、最小多大（放大前的逻辑像素，跟着界面字号放大）：按内容定，分类栏整列放得下、
/// 不用滚；宽到配色刚好排四列（卡片不比缩略图宽出多少），多留两像素，各种缩放取整后也不掉成三列。
/// 不按屏幕的几成算：高分辨率的屏幕靠缩放和界面字号放大，用户拖过的大小记下来。
const DEFAULT_SIZE: (u32, u32) = (744, 640);
pub(in crate::tondo_windows) const MIN_SIZE: (u32, u32) = (640, 440);
/// 分类栏多宽、项离窗口边多远。宽度刚好放下最长的一项（英文的「Context menus」用等宽字体时），再宽中文时
/// 右边空得太多。
const RAIL_WIDTH: f32 = 184.0;
const RAIL_INSET: f32 = 10.0;

/// 各页都可能用到的线条图标，一开始解析好；右键菜单那页的菜单项图标换上快照时再补。
const SYMBOLS: [IconSymbol; 14] = [
    IconSymbol::ArrowLeft,
    IconSymbol::ArrowRight,
    IconSymbol::ArrowUpRight,
    IconSymbol::ChevronRight,
    IconSymbol::Plus,
    IconSymbol::RotateCcw,
    IconSymbol::Trash,
    IconSymbol::FolderOpen,
    IconSymbol::Eye,
    IconSymbol::EyeOff,
    IconSymbol::Check,
    IconSymbol::TriangleAlert,
    IconSymbol::Copy,
    IconSymbol::GripVertical,
];

/// 设置的一页：顶上浮着分类名那一条（[`WindowsApp::settings_header`]）。
pub(super) fn page(app: &WindowsApp, groups: Vec<Element<WindowsApp>>) -> Element<WindowsApp> {
    sheet(app.settings_header(), groups)
}

impl SettingsSnapshot {
    /// 这一份要用的线条图标、配色缩略图（SVG 原文），要不要程序图标。
    pub(in crate::tondo_windows) fn pictures(&self) -> (Vec<IconSymbol>, Vec<&String>, bool) {
        let symbols = SettingsCategory::ALL
            .into_iter()
            .map(|category| category.icon())
            .chain(SYMBOLS)
            .chain(self.page.symbols())
            .collect();
        let thumbnails = match &self.page {
            Page::Appearance(page) => page
                .schemes()
                .iter()
                .map(|scheme| &scheme.thumbnail)
                .collect(),
            _ => Vec::new(),
        };
        (symbols, thumbnails, matches!(self.page, Page::About(_)))
    }

    pub(in crate::tondo_windows) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        // 换了一页是新的一块：上一页滚到的位置不带到这一页。
        let body = self.page.view(app).key(std::mem::discriminant(&self.page));
        // 内容那张纸：这一页，顶栏在页里。进、出二级页时整页一起滑（`pages`），切分类直接换。
        let sheet = container(pages(usize::from(self.subpage.is_some()), body))
            .background(Tone::Sheet)
            .width(tondo_ui::fill())
            .height(tondo_ui::fill());
        let style = app.snapshot.sidebar_style;
        let margins = 2.0 * rail_margin(style);
        let rail = container(rail(style, self.rail_content(app, HEADER_HEIGHT - margins)))
            .width(RAIL_WIDTH + margins)
            .height(tondo_ui::fill());
        tondo_ui::column![
            super::confirm::confirm_dialog(self.confirming.as_ref()),
            row![rail, sheet],
        ]
        .into()
    }

    /// 分类栏里：顶上一条 `header_height` 高（窗口的名字），下面是各个分类。
    fn rail_content(&self, app: &WindowsApp, header_height: f32) -> Element<WindowsApp> {
        let entries = |categories: &[SettingsCategory]| {
            categories
                .iter()
                .map(|category| (category.label(), app.symbol(category.icon()), *category))
                .collect::<Vec<_>>()
        };
        use SettingsCategory::*;
        let nav = nav(self.category)
            // 按用途分几组，组和组只靠留白分开。
            .section("", entries(&[General, Appearance]))
            .section("", entries(&[View, Preview, ContextMenu]))
            .section("", entries(&[Shortcuts, Actions]))
            .section("", entries(&[Search, Index, Transfer]))
            .section("", entries(&[About]))
            .on_select(|app: &mut WindowsApp, category| {
                app.send(Message::SettingsCategorySelected(category));
            })
            .width(tondo_ui::fill());
        // 项离分类栏的边留一点，选中的那块不贴边。关闭放在左边时在这里（窗口的左上角），名字跟在它后面。
        let name = text(tr!("Settings")).size(TextSize::Heading);
        let title = match app.snapshot.close_side {
            WindowControlSide::Left => row![close_button(), name].gap(4.0).padding(Edges {
                left: CLOSE_INSET,
                ..Edges::ZERO
            }),
            WindowControlSide::Right => row![name].padding(Edges {
                left: RAIL_INSET + 16.0,
                ..Edges::ZERO
            }),
        };
        let title = drag_window(
            title
                .align(Align::Center)
                .width(tondo_ui::fill())
                .height(header_height),
        );
        tondo_ui::column![
            title,
            scroll(container(nav).padding(Edges {
                left: RAIL_INSET,
                right: RAIL_INSET,
                bottom: RAIL_INSET,
                ..Edges::ZERO
            }))
            .height(tondo_ui::fill()),
        ]
        .into()
    }
}

impl WindowsApp {
    /// 设置窗口开着时它的快照：设置的各页只在设置窗口开着时才画。
    pub(super) fn settings(&self) -> &SettingsSnapshot {
        self.snapshot
            .settings
            .as_ref()
            .expect("设置的各页只在设置窗口开着时画")
    }

    /// 动一下手里的设置快照，不等主窗口交回新的（拖着换了顺序：等一来一回，松手的那一帧会跳）。
    pub(super) fn adjust(&mut self, change: impl FnOnce(&mut Page)) {
        if let Some(settings) = &mut self.snapshot.settings {
            change(&mut settings.page);
        }
    }

    /// 内容那张纸顶上浮着的一条：分类名（二级页是返回和它的名字）、关闭按钮（「窗口控制」里放右边时）。每页的
    /// 滚动区自己带着它（[`super::page::page`]），内容从它的毛玻璃底下滚过去，进、出二级页时连同这一页一起滑。
    pub(super) fn settings_header(&self) -> Element<Self> {
        let settings = self.settings();
        let title = |words: String| text(words).size(TextSize::Headline);
        let heading: Element<Self> = match &settings.subpage {
            Some(name) => row![
                icon_button(self.symbol(IconSymbol::ArrowLeft)).on_press(|app: &mut WindowsApp| {
                    app.send(Message::SettingsSubpageClosed);
                }),
                title(name.clone()),
            ]
            .align(Align::Center)
            .into(),
            None => title(settings.category.label()).into(),
        };
        // 二级页的返回按钮放在页边留白里，名字差不多还和页里的字对齐。关闭放在左边时在分类栏顶上。
        let left = match settings.subpage {
            Some(_) => 4.0,
            None => SHEET_INSET,
        };
        let (trailing, right) = match self.snapshot.close_side {
            WindowControlSide::Right => (vec![close_button()], CLOSE_INSET),
            WindowControlSide::Left => (Vec::new(), SHEET_INSET),
        };
        header_row(heading, trailing, left, right)
    }
}

/// 一开始多大（放大前的逻辑像素）：这块屏幕上记过就照记的，没记过按内容的默认大小；都不小于最小的、
/// 不大于屏幕（`screen` 量不到时不管）。
pub(super) fn initial_size(
    screen: Option<(f32, f32)>,
    remembered: Option<(u32, u32)>,
) -> (u32, u32) {
    let (width, height) = remembered.unwrap_or(DEFAULT_SIZE);
    let fit = |wanted: u32, least: u32, room: Option<f32>| {
        let wanted = wanted.max(least);
        room.filter(|room| *room > 0.0)
            .map_or(wanted, |room| wanted.min(room as u32))
    };
    (
        fit(width, MIN_SIZE.0, screen.map(|screen| screen.0)),
        fit(height, MIN_SIZE.1, screen.map(|screen| screen.1)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_opens_at_the_remembered_or_default_size_within_the_screen() {
        let screen = Some((1902.0, 1070.0));
        assert_eq!(initial_size(screen, None), DEFAULT_SIZE);
        assert_eq!(initial_size(screen, Some((1000, 720))), (1000, 720));
        assert_eq!(
            initial_size(screen, Some((300, 200))),
            MIN_SIZE,
            "不小于最小的"
        );
        assert_eq!(
            initial_size(Some((700.0, 600.0)), None),
            (700, 600),
            "不比屏幕大"
        );
        assert_eq!(initial_size(None, Some((1000, 720))), (1000, 720));
    }
}
