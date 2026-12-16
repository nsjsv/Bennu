//! 设置窗口这个 Tondo 应用：状态是主窗口交来的快照，操作造主窗口的 [`Message`] 送回去。

use std::sync::{Arc, Mutex};

use bennu_theme::icons::IconSymbol;
use tokio::sync::mpsc;
use tondo::{Backdrop, Key, KeyInput, Parent, WindowState};
use tondo_ui::{
    container, drag_window, icon_button, nav, pages, row, scroll, space, split_button, text,
    window_button, Activation, Align, App, Edges, Element, Handle, Icon, Labels, TextSize, Theme,
    Tone, Window, WindowButton, WindowId, MAIN_WINDOW,
};

use super::page::{field_line, FIELD_GAP};
use super::snapshot::Page;
use super::{Link, SettingsSnapshot};
use crate::model::{Message, SearchPathEntryKind, SettingsCategory, WindowControlSide};

/// 没记过大小时开多大、最小多大（放大前的逻辑像素，跟着界面字号放大）：按内容定，分类栏整列放得下、
/// 不用滚；宽到配色刚好排四列（卡片不比缩略图宽出多少），多留两像素，各种缩放取整后也不掉成三列。
/// 不按屏幕的几成算：高分辨率的屏幕靠缩放和界面字号放大，用户拖过的大小记下来。
const DEFAULT_SIZE: (u32, u32) = (744, 640);
const MIN_SIZE: (u32, u32) = (640, 440);
/// 分类栏多宽、项离窗口边多远，顶上那一条（标题、关闭按钮，拖它挪窗口）多高（逻辑像素）。宽度刚好
/// 放下最长的一项（英文的「Context menus」用等宽字体时），再宽中文时右边空得太多。
const RAIL_WIDTH: f32 = 184.0;
const RAIL_INSET: f32 = 10.0;
const HEADER_HEIGHT: f32 = 56.0;
/// 关闭按钮离窗口边多远（左右一样）。
const CLOSE_INSET: f32 = 12.0;
/// 内容离纸边多远：和页里的组对齐。
pub(super) const SHEET_INSET: f32 = 36.0;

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

pub(crate) struct SettingsApp {
    snapshot: SettingsSnapshot,
    messages: mpsc::UnboundedSender<Message>,
    link: Arc<Mutex<Link>>,
    /// 窗口还开着：关了 [`App::windows`] 就不报它，界面线程跟着退出。
    open: bool,
    /// 主窗口那边又要打开时把窗口提到前面。
    activation: Option<Activation>,
    /// 挂在主窗口下面、一开始多大。
    placement: Placement,
    /// 窗口管理器给的状态：平铺、最大化、全屏时大小是布局定的，不算用户拖的。
    window_state: WindowState,
    /// 用到的线条图标（和主窗口同一套）。
    symbols: Vec<(IconSymbol, Icon)>,
    /// 配色缩略图：快照里是 SVG 原文，换上快照时解析没见过的。
    thumbnails: Vec<(String, tondo::Svg)>,
    /// 「关于」里的程序图标：第一次打开那页时解码。
    app_icon: Option<tondo::Image>,
    /// 正在打字的那个输入框和它里面的字：以这里为准，主窗口那边的快照还没跟上时接着打字不会拿旧的值拼。
    typing: Option<(InputField, String)>,
}

/// 设置里的输入框。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum InputField {
    StartupDirectory,
    PreviewExtension(usize),
    PreviewSizeLimit(usize),
    PreviewExpandLevels,
    SearchPath(SearchPathEntryKind),
    TransferPin,
    TransferPort,
    ReceiveDirectory,
    DeviceAlias,
    /// 收藏的设备（按指纹认）的名字。
    FavoriteAlias(String),
    ActionName,
    ActionOtherTypes,
    NoticeTitle,
    NoticeBody,
    /// 动作第几步的文件夹、命令。
    StepText(usize),
}

impl SettingsApp {
    pub(super) fn new(
        snapshot: SettingsSnapshot,
        messages: mpsc::UnboundedSender<Message>,
        link: Arc<Mutex<Link>>,
        placement: Placement,
    ) -> Self {
        let mut app = Self {
            snapshot,
            messages,
            link,
            open: true,
            activation: None,
            placement,
            window_state: WindowState::default(),
            symbols: Vec::new(),
            thumbnails: Vec::new(),
            app_icon: None,
            typing: None,
        };
        app.prepare_pictures();
        app
    }

    pub(super) fn show(&mut self, snapshot: SettingsSnapshot) {
        self.snapshot = snapshot;
        self.prepare_pictures();
    }

    /// 快照要显示的图标、缩略图里没见过的解析一下；用过的留着（换深浅、翻回这页不用再解析）。
    #[allow(clippy::disallowed_methods, reason = "程序自己按配色生成的 SVG")]
    fn prepare_pictures(&mut self) {
        let wanted = SettingsCategory::ALL
            .into_iter()
            .map(|category| category.icon())
            .chain(SYMBOLS)
            .chain(self.snapshot.page.symbols());
        for each in wanted {
            if !self.symbols.iter().any(|(known, _)| *known == each) {
                self.symbols.push((each, symbol(each)));
            }
        }
        if matches!(self.snapshot.page, Page::About(_)) && self.app_icon.is_none() {
            self.app_icon = crate::app_icon::display_icon_image();
        }
        let Page::Appearance(page) = &self.snapshot.page else {
            return;
        };
        for scheme in page.schemes() {
            if self
                .thumbnails
                .iter()
                .any(|(source, _)| *source == scheme.thumbnail)
            {
                continue;
            }
            if let Ok(svg) = tondo::Svg::parse(scheme.thumbnail.as_bytes()) {
                self.thumbnails.push((scheme.thumbnail.clone(), svg));
            }
        }
    }

    /// 配色缩略图。
    pub(super) fn thumbnail(&self, source: &str, (width, height): (f32, f32)) -> Element<Self> {
        match self.thumbnails.iter().find(|(each, _)| each == source) {
            Some((_, svg)) => tondo_ui::svg(svg.clone())
                .width(width)
                .height(height)
                .into(),
            None => space(width, height).into(),
        }
    }

    /// 「关于」里的程序图标。
    pub(super) fn app_icon(&self, side: f32) -> Element<Self> {
        match &self.app_icon {
            Some(image) => tondo_ui::image(image.clone())
                .width(side)
                .height(side)
                .into(),
            None => space(side, side).into(),
        }
    }

    /// 主窗口同一套的线条图标。
    pub(super) fn symbol(&self, symbol: IconSymbol) -> Icon {
        self.symbols
            .iter()
            .find(|(each, _)| *each == symbol)
            .map_or(Icon::Settings, |(_, icon)| icon.clone())
    }

    pub(super) fn raise(&mut self) {
        self.activation = Some(Activation::new(None));
    }

    pub(super) fn close(&mut self) {
        self.open = false;
    }

    /// 交给主窗口处理；主窗口已经没了（程序在退出）就算了。
    pub(super) fn send(&self, message: Message) {
        let _ = self.messages.send(message);
    }

    /// 动一下设置窗口自己手里的快照，不等主窗口交回新的（拖着换了顺序：等一来一回，松手的那一帧会跳）。
    pub(super) fn adjust(&mut self, change: impl FnOnce(&mut Page)) {
        change(&mut self.snapshot.page);
    }

    /// 一个输入框：正在打字时显示自己的草稿，不然显示主窗口那边的 `value`。改了发 `changed`，回车发
    /// `submit`。
    pub(super) fn input(
        &self,
        field: InputField,
        value: &str,
        placeholder: String,
        changed: impl Fn(String) -> Message + 'static,
        submit: Option<Message>,
    ) -> tondo_ui::TextInput<Self> {
        let typing = self
            .typing
            .as_ref()
            .filter(|(typing, _)| *typing == field)
            .map(|(_, text)| text.as_str());
        let shown = typing.unwrap_or(value).to_owned();
        let focused_field = field.clone();
        let input = tondo_ui::text_input(shown.clone())
            .placeholder(placeholder)
            .focused(typing.is_some())
            .on_focus(move |app: &mut SettingsApp, focused| {
                app.typing = focused.then(|| (focused_field.clone(), shown.clone()));
            })
            .on_change(move |app: &mut SettingsApp, text| {
                app.typing = Some((field.clone(), text.clone()));
                app.send(changed(text));
            })
            .width(tondo_ui::fill());
        match submit {
            Some(submit) => input.on_submit(move |app: &mut SettingsApp| app.send(submit.clone())),
            None => input,
        }
    }

    /// 改了要回车才生效的框（端口、设备名）：改过没交时后面多一个「确定」，点它和回车一样；它像果冻一样从框的
    /// 尾巴上扯下来，交了被框吞回去。`trailing` 是跟在后面的按钮（选目录、删掉）。
    pub(super) fn entry(
        &self,
        field: tondo_ui::TextInput<Self>,
        dirty: bool,
        submit: Message,
        trailing: Vec<Element<Self>>,
    ) -> Element<Self> {
        let confirm = split_button(tr!("OK"), dirty)
            .on_press(move |app: &mut SettingsApp| app.send(submit.clone()))
            .gap(FIELD_GAP);
        // 确定按钮带着自己前面的间距一起扯出来、吞回去：框边跟着让，不先跳一下。
        let field = row(vec![field.into(), confirm.into()])
            .align(Align::Center)
            .width(tondo_ui::fill());
        field_line(field.into(), trailing)
    }

    fn rail(&self) -> Element<Self> {
        let entries = |categories: &[SettingsCategory]| {
            categories
                .iter()
                .map(|category| (category.label(), self.symbol(category.icon()), *category))
                .collect::<Vec<_>>()
        };
        use SettingsCategory::*;
        let nav = nav(self.snapshot.category)
            // 按用途分几组，组和组只靠留白分开。
            .section("", entries(&[General, Appearance]))
            .section("", entries(&[View, Preview, ContextMenu]))
            .section("", entries(&[Shortcuts, Actions]))
            .section("", entries(&[Search, Index, Transfer]))
            .section("", entries(&[About]))
            .on_select(|app: &mut SettingsApp, category| {
                app.send(Message::SettingsCategorySelected(category));
            })
            .width(tondo_ui::fill());
        // 分类栏就是模糊的窗口底，顶上是窗口的名字；项离窗口边留一点，选中的那块不贴边。关闭放在左边时
        // 在这里（窗口的左上角），名字跟在它后面。
        let name = text(tr!("Settings")).size(TextSize::Heading);
        let title = match self.snapshot.close_side {
            WindowControlSide::Left => row![window_button(WindowButton::Close), name]
                .gap(4.0)
                .padding(Edges {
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
                .height(HEADER_HEIGHT),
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
        .width(RAIL_WIDTH)
        .height(tondo_ui::fill())
        .into()
    }

    /// 内容那张纸：顶上一条是分类名（二级页是返回和它的名字）、关闭按钮（「窗口控制」里放右边时），拖它
    /// 挪窗口；下面是这一页。进、出二级页时名字和这一页一起滑（[`pages`]），切分类直接换。
    fn sheet(&self, body: Element<Self>) -> Element<Self> {
        let title = |words: String| text(words).size(TextSize::Headline);
        let heading: Element<Self> = match &self.snapshot.subpage {
            Some(name) => row![
                icon_button(self.symbol(IconSymbol::ArrowLeft)).on_press(
                    |app: &mut SettingsApp| {
                        app.send(Message::SettingsSubpageClosed);
                    }
                ),
                title(name.clone()),
            ]
            .align(Align::Center)
            .into(),
            None => title(self.snapshot.category.label()).into(),
        };
        // 二级页的返回按钮放在页边留白里，名字差不多还和页里的字对齐。关闭放在左边时在分类栏顶上。
        let left = match self.snapshot.subpage {
            Some(_) => 4.0,
            None => SHEET_INSET,
        };
        let (close, right) = match self.snapshot.close_side {
            WindowControlSide::Right => (Some(window_button(WindowButton::Close)), CLOSE_INSET),
            WindowControlSide::Left => (None, SHEET_INSET),
        };
        // 名字连同它的留白一起滑，和这一页用同一个 key：一起换、一起滑。垫着纸的底色：滑进来的盖住要走的，两个
        // 名字不叠在一起。
        let depth = usize::from(self.snapshot.subpage.is_some());
        let page_key = std::mem::discriminant(&self.snapshot.page);
        let heading = container(heading)
            .padding(Edges {
                left,
                ..Edges::ZERO
            })
            .background(Tone::Card)
            .align_y(Align::Center)
            .width(tondo_ui::fill())
            .height(HEADER_HEIGHT);
        let mut bar = vec![pages(depth, Element::from(heading).key(page_key)).into()];
        bar.extend(close.map(Element::from));
        let header = drag_window(
            tondo_ui::row(bar)
                .align(Align::Center)
                .padding(Edges {
                    right,
                    ..Edges::ZERO
                })
                .width(tondo_ui::fill())
                .height(HEADER_HEIGHT),
        );
        container(tondo_ui::column![header, pages(depth, body)])
            .background(Tone::Card)
            .width(tondo_ui::fill())
            .height(tondo_ui::fill())
            .into()
    }
}

/// 设置窗口开在哪、开多大。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Placement {
    /// 主窗口导出的句柄：挂在它下面，合成器把设置窗口当对话框浮在主窗口上，不和它并排平铺。
    pub(crate) parent: Option<Parent>,
    /// 一开始多大（放大前的逻辑像素）。
    pub(crate) size: (u32, u32),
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

/// 程序自带的线条图标。
#[allow(clippy::disallowed_methods, reason = "程序自带的图标 SVG")]
fn symbol(symbol: IconSymbol) -> Icon {
    tondo::Svg::parse(symbol.bytes()).map_or(Icon::Settings, Icon::Svg)
}

impl App for SettingsApp {
    fn windows(&self) -> Vec<Window> {
        if !self.open {
            return Vec::new();
        }
        let mut window = Window::new(MAIN_WINDOW, tr!("Settings - Bennu"));
        window.size = self.placement.size;
        window.min_size = MIN_SIZE;
        window.backdrop = Backdrop::Blurred;
        window.activation = self.activation.clone();
        window.parent = self.placement.parent.clone();
        vec![window]
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        // 换了一页是新的一块：上一页滚到的位置不带到这一页。
        let body = self
            .snapshot
            .page
            .view(self)
            .key(std::mem::discriminant(&self.snapshot.page));
        tondo_ui::column![
            super::confirm::confirm_dialog(self.snapshot.confirming.as_ref()),
            row![self.rail(), self.sheet(body)],
        ]
        .into()
    }

    /// 框架自己画、读屏念的字（输入框的右键菜单、后缀小块上的 ×）跟着界面语言。
    fn labels(&self) -> Labels {
        Labels {
            cut: tr!("Cut"),
            copy: tr!("Copy"),
            paste: tr!("Paste"),
            select_all: tr!("Select All"),
            remove: tr!("Remove"),
        }
    }

    /// 跟着主窗口的「界面字号」放大：字、图标、间距一起大。
    fn zoom(&self) -> f32 {
        self.snapshot.zoom
    }

    fn window_state(&mut self, _window: WindowId, state: WindowState) {
        self.window_state = state;
    }

    /// 用户拖的大小告诉主窗口，关的时候记下来；平铺、最大化、全屏时是布局定的，不算。
    fn resized(&mut self, _window: WindowId, size: (u32, u32)) {
        let state = self.window_state;
        if !(state.tiled || state.maximized || state.fullscreen) {
            self.send(Message::SettingsWindowResized(size));
        }
    }

    fn theme(&self) -> Theme {
        if self.snapshot.dark {
            Theme::dark()
        } else {
            Theme::light()
        }
    }

    fn close(&mut self, _window: WindowId) -> bool {
        self.open = false;
        self.send(Message::SettingsWindowClosed);
        true
    }

    /// Esc：主窗口那边按顺序收（确认、二级页、窗口）。别的键设置里不用。
    fn shortcut(&mut self, _window: WindowId, key: &KeyInput) -> bool {
        if key.key != Key::Escape {
            return false;
        }
        self.send(Message::SettingsWindowEscape);
        true
    }

    fn started(&mut self, handle: Handle<Self>) {
        let link = Arc::clone(&self.link);
        let mut link = link
            .lock()
            .expect("锁里只放句柄、快照和一个标记，拿着锁时不会出错");
        if let Some(snapshot) = link.pending.take() {
            self.show(snapshot);
        }
        if link.closing {
            self.open = false;
        }
        link.handle = Some(handle);
    }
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
