//! 打开方式：搜程序或者打一条命令，列出默认的、推荐的、相关的、别的程序，点一个就用它打开；打了命令时能选在终端里
//! 跑，单选一个文件时能设成默认。字、按了发的消息和 iced 版一样。

use std::cell::RefCell;
use std::collections::HashMap;

use bennu_theme::icons::IconSymbol;
use desktop_linux::CommandHost;
use iced::advanced::image::{Handle, Id};
use tondo_ui::{
    button, checkbox, column, container, fill, icon, image, item, row, scroll, text, text_input,
    Align, Element, TextSize, Tone,
};

use super::dialogs::actions;
use super::MainShell;
use crate::app::asks::path_name;
use crate::app::open_with::OpenWithMessage;
use crate::formatting::format_middle_ellipsized_text;
use crate::model::Message;
use crate::open_with::{OpenWithRow, OpenWithSection, OpenWithState};

pub(super) const WIDTH: f32 = 420.0;
/// 程序图标多大（逻辑像素）；没有图标时通用图标也占这么大，行不跳。
const APPLICATION_ICON: f32 = 24.0;
const SYMBOL_ICON: f32 = 18.0;
const LIST_HEIGHT: f32 = 280.0;
const PATH_MAX_CHARS: usize = 62;
const ERROR_MAX_CHARS: usize = 96;

/// 程序图标换成的 Tondo 的图。图标是解码进程交回的 48 像素小图，换一次几微秒；框开着时打字每次都重新描述，
/// 留着不用每回把几十上百个都换一遍。框关了就清掉。
#[derive(Default)]
pub(super) struct ApplicationIcons(RefCell<HashMap<Id, tondo::Image>>);

impl ApplicationIcons {
    fn image(&self, handle: &Handle) -> tondo::Image {
        let Handle::Rgba {
            id,
            width,
            height,
            pixels,
        } = handle
        else {
            unreachable!("程序图标都是解码进程交回的像素")
        };
        self.0
            .borrow_mut()
            .entry(*id)
            .or_insert_with(|| {
                tondo::Image::from_rgba(*width, *height, pixels.to_vec())
                    .expect("iced 的图是按宽高给的像素")
            })
            .clone()
    }

    pub(super) fn forget(&self) {
        self.0.borrow_mut().clear();
    }
}

pub(super) fn open_with<'a>(shell: &'a MainShell, state: &'a OpenWithState) -> Element<MainShell> {
    let paths = state.paths();
    let title = match paths {
        [_] => tr!("Open With"),
        _ => tr!("Open %1 Items", paths.len()),
    };
    let mut subtitle = match paths {
        [path] => format_middle_ellipsized_text(&path_name(path), PATH_MAX_CHARS),
        _ => String::new(),
    };
    if let Some(listed_type) = state.listed_type() {
        subtitle = match subtitle.is_empty() {
            true => listed_type.to_owned(),
            false => format!("{subtitle} · {listed_type}"),
        };
    }
    let mut heading = vec![Element::from(text(title).size(TextSize::Title))];
    if !subtitle.is_empty() {
        heading.push(
            text(subtitle)
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .into(),
        );
    }
    let mut body: Vec<Element<MainShell>> = Vec::new();
    if let Some(failure) = state.fallback_error() {
        body.push(
            text(tr!(
                "Default open failed: %1",
                format_middle_ellipsized_text(failure, ERROR_MAX_CHARS)
            ))
            .size(TextSize::Caption)
            .tone(Tone::Danger)
            .into(),
        );
    }
    let query = text_input(state.query())
        .placeholder(tr!("Search applications or type a command"))
        .focused(true)
        .on_change(|shell: &mut MainShell, query| {
            shell.dispatch(send(OpenWithMessage::QueryChanged(query)));
        })
        .on_submit(|shell: &mut MainShell| shell.dispatch(send(OpenWithMessage::QuerySubmitted)))
        .width(fill());
    body.push(
        row![
            query,
            button(tr!("Choose...")).on_press(|shell: &mut MainShell| {
                shell.dispatch(send(OpenWithMessage::BrowseRequested));
            }),
        ]
        .gap(6.0)
        .align(Align::Center)
        .into(),
    );
    body.push(match state.listed_type() {
        None => hint(tr!("Loading applications...")),
        Some(_) => applications(shell, state),
    });
    if !state.query().trim().is_empty() {
        body.push(
            checkbox(
                tr!("Run the command in a terminal"),
                state.command_host() == CommandHost::Terminal,
            )
            .on_toggle(|shell: &mut MainShell, chosen| {
                shell.dispatch(send(OpenWithMessage::RunInTerminalToggled(chosen)));
            })
            .into(),
        );
    }
    if state.offers_default() {
        body.push(
            checkbox(tr!("Set as default application"), state.set_as_default())
                .on_toggle(|shell: &mut MainShell, chosen| {
                    shell.dispatch(send(OpenWithMessage::SetAsDefaultToggled(chosen)));
                })
                .into(),
        );
    }
    let cancel = button(tr!("Cancel"))
        .plain()
        .on_press(|shell: &mut MainShell| shell.dispatch(Message::DismissFloating));
    column![
        tondo_ui::column(heading).gap(4.0),
        tondo_ui::column(body).gap(12.0),
        actions(vec![cancel.into()]),
    ]
    .gap(18.0)
    .into()
}

fn send(message: OpenWithMessage) -> Message {
    Message::OpenWith(message)
}

fn hint(line: String) -> Element<MainShell> {
    text(line).tone(Tone::Muted).into()
}

/// 列出的程序：分组的小标题、程序（图标、名字、桌面文件名）、「显示全部」、打着的命令。
fn applications<'a>(shell: &'a MainShell, state: &'a OpenWithState) -> Element<MainShell> {
    let rows = state.rows();
    let lists_an_application = rows
        .iter()
        .any(|row| matches!(row, OpenWithRow::Application(_)));
    let loading = rows
        .iter()
        .any(|row| matches!(row, OpenWithRow::LoadingOthers));
    let mut list: Vec<Element<MainShell>> = Vec::new();
    if !lists_an_application && !loading {
        list.push(hint(tr!("No applications found")));
    }
    for each in rows {
        list.push(match each {
            OpenWithRow::Section(section) => text(section_label(section))
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .into(),
            OpenWithRow::Application(application) => {
                let icon = match state.icon(&application.desktop_id) {
                    Some(handle) => image(shell.application_icons.image(handle))
                        .width(APPLICATION_ICON)
                        .height(APPLICATION_ICON)
                        .into(),
                    None => symbol(shell, IconSymbol::Monitor),
                };
                choice(
                    icon,
                    application.name.clone(),
                    Some(application.desktop_id.clone()),
                    send(OpenWithMessage::ApplicationChosen(
                        application.desktop_id.clone(),
                    )),
                )
            }
            OpenWithRow::ShowAll => choice(
                symbol(shell, IconSymbol::Monitor),
                tr!("Show All Applications"),
                None,
                send(OpenWithMessage::ShowAllRequested),
            ),
            OpenWithRow::LoadingOthers => hint(tr!("Loading applications...")),
            OpenWithRow::Command(command_line) => choice(
                symbol(shell, IconSymbol::Terminal),
                tr!("Run command: %1", command_line),
                None,
                send(OpenWithMessage::CommandChosen),
            ),
        });
    }
    scroll(tondo_ui::column(list).gap(4.0).width(fill()))
        .height(LIST_HEIGHT)
        .into()
}

fn section_label(section: OpenWithSection) -> String {
    match section {
        OpenWithSection::Default => tr!("Default Application"),
        OpenWithSection::Recommended => tr!("Recommended Applications"),
        OpenWithSection::Related => tr!("Related Applications"),
        OpenWithSection::Other => tr!("Other Applications"),
    }
}

fn symbol(shell: &MainShell, symbol: IconSymbol) -> Element<MainShell> {
    container(icon(shell.pictures.symbol(symbol)).size(SYMBOL_ICON))
        .center()
        .width(APPLICATION_ICON)
        .height(APPLICATION_ICON)
        .into()
}

/// 一行能点的：图标、名字，名字下面一行小字（程序的桌面文件名）。
fn choice(
    icon: Element<MainShell>,
    label: String,
    caption: Option<String>,
    message: Message,
) -> Element<MainShell> {
    let mut words = vec![Element::from(text(label))];
    words.extend(caption.map(|caption| {
        text(caption)
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .into()
    }));
    item(
        row![icon, tondo_ui::column(words).gap(2.0).width(fill())]
            .gap(8.0)
            .align(Align::Center)
            .padding(tondo_ui::Edges::symmetric(7.0, 8.0))
            .width(fill()),
    )
    .on_press(move |shell: &mut MainShell| shell.dispatch(message.clone()))
    .into()
}
