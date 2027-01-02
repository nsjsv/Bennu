//! 设置窗口的架子：左边分类栏（两种样子见 [`bennu_tondo::rail`]），右边一张纸，顶上浮着分类名那一条。

use bennu_theme::icons::IconSymbol;
use bennu_tondo::rail::beside_rail;
use tondo_ui::{
    container, drag_window, icon_button, nav, nav_entry, pages, row, scroll, swap, text, tooltip,
    Align, Edges, Element, TextSize,
};

use super::find;
use super::snapshot::{Page, SettingsSnapshot};
use crate::model::{Message, SettingsCategory, WindowControlSide};
use crate::tondo_windows::app::{close_button, header_row, WindowsApp, CLOSE_INSET, HEADER_HEIGHT};
use crate::tondo_windows::page::{sheet, SHEET_INSET};
use crate::update_dot::update_dot;

/// 没记过大小时开多大、最小多大（放大前的逻辑像素，跟着界面字号放大）：按内容定，分类栏整列放得下、
/// 不用滚；宽到配色刚好排四列（卡片不比缩略图宽出多少），多留两像素，各种缩放取整后也不掉成三列。
/// 不按屏幕的几成算：高分辨率的屏幕靠缩放和界面字号放大，用户拖过的大小记下来。
const DEFAULT_SIZE: (u32, u32) = (744, 684);
pub(in crate::tondo_windows) const MIN_SIZE: (u32, u32) = (640, 440);
/// 分类栏多宽、项离窗口边多远。宽度刚好放下最长的一项（英文的「Context menus」用等宽字体时），再宽中文时
/// 右边空得太多。
const RAIL_WIDTH: f32 = 184.0;
const RAIL_INSET: f32 = 10.0;

/// 分类栏从上到下的分类：按用途分几组，组和组只靠留白分开。
pub(super) const RAIL: [&[SettingsCategory]; 5] = {
    use SettingsCategory::*;
    [
        &[General, Appearance],
        &[View, Preview, Tags, ContextMenu],
        &[Shortcuts, Actions],
        &[Search, Index, Transfer],
        &[About],
    ]
};

/// 设置的一页：顶上浮着分类名那一条（[`WindowsApp::settings_header`]）。
pub(super) fn page(app: &WindowsApp, groups: Vec<Element<WindowsApp>>) -> Element<WindowsApp> {
    sheet(app.settings_header(), groups)
}

impl SettingsSnapshot {
    /// 这一份要用的配色缩略图（SVG 原文），要不要程序图标。
    pub(in crate::tondo_windows) fn pictures(&self) -> (Vec<&String>, bool) {
        let thumbnails = match &self.page {
            Page::Appearance(page) => page
                .schemes()
                .iter()
                .map(|scheme| &scheme.thumbnail)
                .collect(),
            _ => Vec::new(),
        };
        (thumbnails, matches!(self.page, Page::About(_)))
    }

    pub(in crate::tondo_windows) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        // 换了一页是新的一块：上一页滚到的位置不带到这一页。搜到的在同一页里也是：新的一块滚到那一行、亮一下。
        let body = (self.page.view(app)).key((
            std::mem::discriminant(&self.page),
            self.sought.as_ref().map(|sought| sought.turn),
        ));
        // 内容那张纸：这一页，顶栏在页里。进、出二级页时整页一起滑（`pages`）；切分类时原地淡过去，顶上的关闭按钮不动。
        let sheet = match &self.subpage {
            Some(_) => pages(1, body),
            None => pages(0, Element::from(swap(body)).key("分类")),
        };
        tondo_ui::column![
            super::confirm::confirm_dialog(self.confirming.as_ref()),
            beside_rail(app.snapshot.sidebar_style, self.rail(app), sheet.into()).at(RAIL_WIDTH),
        ]
        .into()
    }

    /// 各个分类。
    fn categories(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let entry = |category: &SettingsCategory| {
            let entry = nav_entry(category.label(), app.symbol(category.icon()), *category);
            match category {
                SettingsCategory::About => entry.aside(update_dot(self.unseen_release)),
                _ => entry,
            }
        };
        let mut nav = nav(self.category).width(tondo_ui::fill());
        for together in RAIL {
            nav = nav.section("", together.iter().map(entry));
        }
        nav.on_select(|app: &mut WindowsApp, category| {
            app.send(Message::SettingsCategorySelected(category));
        })
        .into()
    }

    /// 分类栏里：顶上是窗口的名字，下面是搜索框，再下面是各个分类；打了字换成搜到的。
    fn rail(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let searching = app.settings_search.searching();
        let listed = match searching {
            true => find::results(app, self),
            false => self.categories(app),
        };
        // 项离分类栏的边留一点，选中的那块不贴边。关闭放在左边时在这里（窗口的左上角），名字跟在它后面。
        let name = text(tr!("Settings")).size(TextSize::Heading);
        let title = match app.snapshot.close_side {
            WindowControlSide::Left => row![close_button(), name].gap(4.0).padding(Edges {
                left: CLOSE_INSET,
                ..Edges::ZERO
            }),
            WindowControlSide::Right => row![name].padding(Edges {
                left: RAIL_INSET + tondo_ui::nav_sizes::INSET,
                ..Edges::ZERO
            }),
        };
        let title = drag_window(
            title
                .align(Align::Center)
                .width(tondo_ui::fill())
                .height(HEADER_HEIGHT),
        );
        let field = container(find::field(app))
            .padding(Edges {
                bottom: 8.0,
                ..Edges::symmetric(0.0, RAIL_INSET)
            })
            .width(tondo_ui::fill());
        let listed = scroll(container(listed).padding(Edges {
            left: RAIL_INSET,
            bottom: RAIL_INSET,
            ..Edges::ZERO
        }))
        .hiding_bar(RAIL_INSET)
        .height(tondo_ui::fill());
        tondo_ui::column![
            title,
            field,
            swap(Element::from(listed).key(searching)).crossfading(),
        ]
        .height(tondo_ui::fill())
        .into()
    }
}

impl WindowsApp {
    /// 设置窗口开着时它的快照：设置的各页只在设置窗口开着时才画。
    pub(super) fn settings(&self) -> &SettingsSnapshot {
        self.snapshot
            .contents
            .settings
            .as_ref()
            .expect("设置的各页只在设置窗口开着时画")
    }

    /// 动一下手里的设置快照，不等主窗口交回新的（拖着换了顺序：等一来一回，松手的那一帧会跳）。
    pub(super) fn adjust(&mut self, change: impl FnOnce(&mut Page)) {
        if let Some(settings) = &mut self.snapshot.contents.settings {
            change(&mut settings.page);
        }
    }

    /// 内容那张纸顶上浮着的一条：分类名（二级页是返回和它的名字）、关闭按钮（「窗口控制」里放右边时）。每页的
    /// 滚动区自己带着它（[`super::page::page`]），内容从它的毛玻璃底下滚过去，进、出二级页时连同这一页一起滑。
    pub(super) fn settings_header(&self) -> Element<Self> {
        let settings = self.settings();
        let title = |words: String| text(words).size(TextSize::Headline);
        let heading: Element<Self> = match &settings.subpage {
            Some(name) => {
                let back = icon_button(self.symbol(IconSymbol::ArrowLeft)).on_press(
                    |app: &mut WindowsApp| {
                        app.send(Message::SettingsSubpageClosed);
                    },
                );
                row![tooltip(back, tr!("Back")), title(name.clone())]
                    .align(Align::Center)
                    .into()
            }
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
