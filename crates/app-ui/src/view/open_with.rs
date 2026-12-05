use iced::widget::{button, column, container, image, row, scrollable, Column};
use iced::{Alignment, Element, Length};

use desktop_linux::CommandHost;

use crate::app::open_with::{open_with_query_input_id, OpenWithMessage};
use crate::app::smooth_scroll::{smooth_scroll, smooth_scroll_id};
use crate::appearance::{
    context_menu_item_button_style, enhanced_scrollbar_style, enhanced_vertical_scrollbar_direction,
};
use crate::formatting::format_middle_ellipsized_text;
use crate::model::{Message, ScrollbarRegion};
use crate::open_with::{OpenWithRow, OpenWithSection, OpenWithState};
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{check_box, normal_button, text_field};
use bennu_theme::icons::IconSymbol;
use bennu_theme::scrollbar::{enhanced_scrollbar, ScrollbarAxis};
use bennu_theme::typography::CAPTION_SIZE;

use super::dialog::{self, Dialog};
use super::{themed_icon, IconTone, MENU_ICON_SIZE};

const PANEL_WIDTH: f32 = 420.0;
/// 程序图标显示多大（逻辑像素）；没有图标时通用图标也占这么大，行不跳。
const APPLICATION_ICON_SIZE: f32 = 24.0;
const LIST_HEIGHT: f32 = 280.0;
const PATH_MAX_CHARS: usize = 62;
const ERROR_MAX_CHARS: usize = 96;

pub(super) fn open_with_panel(state: &OpenWithState) -> Element<'_, Message> {
    let paths = state.paths();
    let title = match paths {
        [_] => tr!("Open With"),
        _ => tr!("Open %1 Items", paths.len()),
    };
    let mut subtitle = match paths {
        [path] => format_middle_ellipsized_text(&dialog::path_name(path), PATH_MAX_CHARS),
        _ => String::new(),
    };
    if let Some(listed_type) = state.listed_type() {
        subtitle = if subtitle.is_empty() {
            listed_type.to_owned()
        } else {
            format!("{subtitle} · {listed_type}")
        };
    }

    let mut body = dialog::fields(Vec::new());
    if let Some(fallback_error) = state.fallback_error() {
        body = body.push(dialog::error(tr!(
            "Default open failed: %1",
            format_middle_ellipsized_text(fallback_error, ERROR_MAX_CHARS)
        )));
    }
    let query = text_field(&tr!("Search applications or type a command"), state.query())
        .id(open_with_query_input_id())
        .on_input(|query| Message::OpenWith(OpenWithMessage::QueryChanged(query)))
        .on_submit(Message::OpenWith(OpenWithMessage::QuerySubmitted))
        .width(Length::Fill);
    body = body.push(
        row![
            query,
            normal_button(readable_text(tr!("Choose...")))
                .on_press(Message::OpenWith(OpenWithMessage::BrowseRequested)),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    );
    body = match state.listed_type() {
        None => body.push(dialog::hint(tr!("Loading applications..."))),
        Some(_) => body.push(application_list(state)),
    };
    if !state.query().trim().is_empty() {
        body = body.push(
            check_box(state.command_host() == CommandHost::Terminal)
                .label(tr!("Run the command in a terminal"))
                .on_toggle(|selected| {
                    Message::OpenWith(OpenWithMessage::RunInTerminalToggled(selected))
                }),
        );
    }
    if state.offers_default() {
        body = body.push(
            check_box(state.set_as_default())
                .label(tr!("Set as default application"))
                .on_toggle(|selected| {
                    Message::OpenWith(OpenWithMessage::SetAsDefaultToggled(selected))
                }),
        );
    }
    Dialog::new(title, body)
        .subtitle(subtitle)
        .actions(vec![normal_button(readable_text(tr!("Cancel")))
            .on_press(Message::DismissFloating)
            .into()])
        .width(PANEL_WIDTH)
        .into()
}

fn application_list(state: &OpenWithState) -> Element<'_, Message> {
    let rows = state.rows();
    let mut list = Column::new().spacing(4);
    let lists_an_application = rows
        .iter()
        .any(|row| matches!(row, OpenWithRow::Application(_)));
    let loading = rows
        .iter()
        .any(|row| matches!(row, OpenWithRow::LoadingOthers));
    if !lists_an_application && !loading {
        list = list.push(dialog::hint(tr!("No applications found")));
    }
    for row in rows {
        list = list.push(match row {
            OpenWithRow::Section(section) => dialog::hint(section_label(section)),
            OpenWithRow::Application(application) => choice_row(
                application_icon(state, &application.desktop_id),
                application.name.clone(),
                Some(application.desktop_id.clone()),
                Message::OpenWith(OpenWithMessage::ApplicationChosen(
                    application.desktop_id.clone(),
                )),
            ),
            OpenWithRow::ShowAll => choice_row(
                symbol_icon(IconSymbol::Monitor),
                tr!("Show All Applications"),
                None,
                Message::OpenWith(OpenWithMessage::ShowAllRequested),
            ),
            OpenWithRow::LoadingOthers => dialog::hint(tr!("Loading applications...")),
            OpenWithRow::Command(command_line) => choice_row(
                symbol_icon(IconSymbol::Terminal),
                tr!("Run command: %1", command_line),
                None,
                Message::OpenWith(OpenWithMessage::CommandChosen),
            ),
        });
    }

    let scroll_region = ScrollbarRegion::OpenWithApplications;
    let smooth = smooth_scroll(&scroll_region);
    let scroller = scrollable(smooth.capture(list))
        .id(smooth_scroll_id(&scroll_region))
        .direction(enhanced_vertical_scrollbar_direction())
        .style(enhanced_scrollbar_style)
        .height(Length::Fixed(LIST_HEIGHT))
        .width(Length::Fill);
    smooth.drive(enhanced_scrollbar(scroller, ScrollbarAxis::Vertical))
}

fn section_label(section: OpenWithSection) -> String {
    match section {
        OpenWithSection::Default => tr!("Default Application"),
        OpenWithSection::Recommended => tr!("Recommended Applications"),
        OpenWithSection::Related => tr!("Related Applications"),
        OpenWithSection::Other => tr!("Other Applications"),
    }
}

fn application_icon(state: &OpenWithState, desktop_id: &str) -> Element<'static, Message> {
    match state.icon(desktop_id) {
        Some(handle) => image(handle.clone())
            .width(APPLICATION_ICON_SIZE)
            .height(APPLICATION_ICON_SIZE)
            .into(),
        None => symbol_icon(IconSymbol::Monitor),
    }
}

fn symbol_icon(symbol: IconSymbol) -> Element<'static, Message> {
    container(themed_icon(symbol, IconTone::Normal, MENU_ICON_SIZE))
        .center(APPLICATION_ICON_SIZE)
        .into()
}

fn choice_row(
    icon: Element<'static, Message>,
    label: String,
    caption: Option<String>,
    message: Message,
) -> Element<'static, Message> {
    let mut text = column![readable_text(label).width(Length::Fill)]
        .spacing(2)
        .width(Length::Fill);
    if let Some(caption) = caption {
        text = text.push(readable_text(caption).size(CAPTION_SIZE));
    }
    button(row![icon, text].spacing(8).align_y(Alignment::Center))
        .on_press(message)
        .padding([7, 8])
        .width(Length::Fill)
        .style(context_menu_item_button_style())
        .into()
}
