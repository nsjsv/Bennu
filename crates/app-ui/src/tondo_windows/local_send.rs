//! LocalSend 窗口：打开就能发。上面选要发的（文件或文字），中间点一台设备就发过去，底下是本机能不能被找到。
//! 传输记录、从手机接收在顶栏两边。

mod history;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;

use bennu_theme::icons::IconSymbol;
use tondo_ui::{
    button, column, container, gathering, icon, icon_button, pages, row, segmented, switch, text,
    tooltip, Align, Edges, Element, TextSize, Tone,
};

use super::app::{close_button, header_row, InputField, WindowsApp, CLOSE_INSET};
use super::devices::DevicesSnapshot;
use super::page::{sheet, Item, Note, ROW_INSET, SHEET_INSET};
use super::qr::qr_view;
use crate::app::transfer::{
    receiver_failure_message, AddressFormMessage, ChooserTarget, DeviceListOwner,
    FavoriteAddressForm, HistoryRecord, LinkReceiveMessage, LinkReceivePhase, LocalSendPage,
    StagedSize, StagedTab, TransferMessage,
};
use crate::app::FileBrowser;
use crate::directory_summary::RecursiveTotalSize;
use crate::formatting::format_middle_ellipsized_text;
use crate::model::{Message, WindowControlSide};

/// 开多大、最小多大（放大前的逻辑像素）。
pub(super) const DEFAULT_SIZE: (u32, u32) = (460, 640);
pub(super) const MIN_SIZE: (u32, u32) = (380, 460);
const STAGED_NAME_MAX_CHARS: usize = 40;
/// 待发的最多列几行：选几千个时没人会一行行看，每行都画的话开着窗口就一直卡。
const STAGED_ROWS_SHOWN: usize = 100;
const EMPTY_ICON_SIZE: f32 = 28.0;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LocalSendSnapshot {
    body: Body,
}

#[derive(Clone, Debug, PartialEq)]
enum Body {
    Devices(Box<DevicesPage>),
    /// 传输记录（新的在前），和主窗口共用一份。
    History(Arc<Vec<HistoryRecord>>),
}

#[derive(Clone, Debug, PartialEq)]
struct DevicesPage {
    /// 正在从手机接收时的那一块。
    link: Option<LinkReceivePhase>,
    tab: StagedTab,
    /// 最前面几个，见 [`STAGED_ROWS_SHOWN`]。
    staged: Vec<StagedRow>,
    staged_count: usize,
    /// 待发的总大小。
    total: String,
    text: String,
    address_form: Option<FavoriteAddressForm>,
    devices: DevicesSnapshot,
    footer: Footer,
}

#[derive(Clone, Debug, PartialEq)]
struct StagedRow {
    path: PathBuf,
    name: String,
    size: String,
}

/// 底栏：本机名、能不能被找到（或接收服务为什么没起来），右边是接收开关（和设置里同一个）。
#[derive(Clone, Debug, PartialEq)]
struct Footer {
    alias: String,
    status: Note,
    receiving: bool,
}

impl LocalSendSnapshot {
    /// LocalSend 窗口开着时那一份。
    pub(crate) fn of(browser: &FileBrowser) -> Option<Self> {
        let window = browser.local_send.as_ref()?;
        let body = match browser.local_send_page {
            LocalSendPage::History => Body::History(Arc::clone(&browser.transfer_history.records)),
            LocalSendPage::Devices => Body::Devices(Box::new(DevicesPage {
                link: browser
                    .link_receiving
                    .current
                    .as_ref()
                    .map(|current| current.phase.clone()),
                tab: window.tab,
                staged: window
                    .staged
                    .iter()
                    .take(STAGED_ROWS_SHOWN)
                    .map(|item| StagedRow {
                        path: item.path.clone(),
                        // 文件名是用户内容，不做本地化；根目录没有文件名时显示完整路径。
                        name: format_middle_ellipsized_text(
                            &item
                                .path
                                .file_name()
                                .unwrap_or(item.path.as_os_str())
                                .to_string_lossy(),
                            STAGED_NAME_MAX_CHARS,
                        ),
                        size: staged_size_text(&item.size),
                    })
                    .collect(),
                staged_count: window.staged.len(),
                total: staged_total_text(window.staged.iter().map(|item| &item.size)),
                text: window.text.clone(),
                address_form: window.address_form.clone(),
                devices: DevicesSnapshot::of(browser, DeviceListOwner::LocalSendWindow),
                footer: footer(browser),
            })),
        };
        Some(Self { body })
    }

    pub(super) fn symbols(&self) -> Vec<IconSymbol> {
        let mut symbols = vec![
            IconSymbol::History,
            IconSymbol::QrCode,
            IconSymbol::ArrowLeft,
            IconSymbol::Trash,
            IconSymbol::Close,
            IconSymbol::Send,
            IconSymbol::Monitor,
            IconSymbol::ArrowUp,
            IconSymbol::ArrowDown,
        ];
        if let Body::Devices(page) = &self.body {
            symbols.extend(page.devices.symbols());
        }
        symbols
    }

    /// 要画的二维码链接。
    pub(super) fn qr_url(&self) -> Option<&str> {
        let Body::Devices(page) = &self.body else {
            return None;
        };
        let Some(LinkReceivePhase::Ready(links)) = &page.link else {
            return None;
        };
        links
            .chosen
            .and_then(|index| links.urls.get(index))
            .map(String::as_str)
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        // 记录是从设备页点进去的一页：整页滑进来、滑回去。
        let (depth, page) = match &self.body {
            Body::History(records) => {
                let days = history::history_list(app, records);
                (1, sheet(history_header(app, records), days))
            }
            Body::Devices(page) => {
                let mut groups = Vec::new();
                if let Some(link) = &page.link {
                    let phase = link_receive_view(app, link).key(std::mem::discriminant(link));
                    let heading = text(tr!("Receive from phone")).size(TextSize::Heading);
                    let link = gathering(vec![heading.into(), phase]).gap(10.0);
                    groups.push(panel(link).key("从手机接收"));
                }
                groups.push(panel(outgoing_view(app, page)));
                groups.push(page.devices.view(app));
                if let Some(form) = &page.address_form {
                    groups.push(panel(address_form_view(app, form)).key("地址"));
                }
                let page = column![
                    sheet(devices_header(app, page.link.is_some()), groups),
                    footer_view(app, &page.footer),
                ];
                (0, page.height(tondo_ui::fill()).into())
            }
        };
        pages(depth, page.key(depth)).into()
    }
}

fn transfer(message: TransferMessage) -> Message {
    Message::Transfer(message)
}

fn page_button(app: &WindowsApp, symbol: IconSymbol, label: String, page: LocalSendPage) -> Item {
    tooltip(
        icon_button(app.symbol(symbol)).on_press(move |app: &mut WindowsApp| {
            app.send(transfer(TransferMessage::LocalSendPageSelected(page)));
        }),
        label,
    )
    .into()
}

/// 顶上一条：左边进、出记录页的按钮和标题，右边各页自己的按钮、关闭。
fn header(app: &WindowsApp, start: Item, title: String, end: Item) -> Element<WindowsApp> {
    let title: Item = text(title).size(TextSize::Headline).into();
    let heading = match app.snapshot.close_side {
        WindowControlSide::Right => row![start, title],
        WindowControlSide::Left => row![close_button(), start, title],
    };
    let heading = heading.gap(4.0).align(Align::Center).into();
    let trailing = match app.snapshot.close_side {
        WindowControlSide::Right => vec![end, close_button()],
        WindowControlSide::Left => vec![end],
    };
    header_row(heading, trailing, CLOSE_INSET, CLOSE_INSET)
}

/// 设备页：左边「传输记录」，右边「从手机接收」（开着时高亮，再点就停）。
fn devices_header(app: &WindowsApp, receiving_from_phone: bool) -> Element<WindowsApp> {
    let phone = match receiving_from_phone {
        true => LinkReceiveMessage::StopPressed,
        false => LinkReceiveMessage::StartPressed,
    };
    let toggle = icon_button(app.symbol(IconSymbol::QrCode))
        .toggled(receiving_from_phone)
        .on_press(move |app: &mut WindowsApp| {
            app.send(transfer(TransferMessage::LinkReceive(phone.clone())));
        });
    header(
        app,
        page_button(
            app,
            IconSymbol::History,
            tr!("Transfer history"),
            LocalSendPage::History,
        ),
        tr!("LocalSend"),
        tooltip(toggle, tr!("Receive from phone")).into(),
    )
}

/// 记录页：左边后退，右边清空。
fn history_header(app: &WindowsApp, records: &[HistoryRecord]) -> Element<WindowsApp> {
    let mut clear = icon_button(app.symbol(IconSymbol::Trash));
    if !records.is_empty() {
        clear = clear.on_press(|app: &mut WindowsApp| {
            app.send(transfer(TransferMessage::HistoryClearPressed));
        });
    }
    header(
        app,
        page_button(
            app,
            IconSymbol::ArrowLeft,
            tr!("Back"),
            LocalSendPage::Devices,
        ),
        tr!("Transfer history"),
        tooltip(clear, tr!("Clear history")).into(),
    )
}

/// 一块内容：亮一档的底，没有边框。
fn panel(content: impl Into<Item>) -> Item {
    container(content.into())
        .padding(14.0)
        .background(Tone::Raised)
        .corner(tondo_ui::Corner::Panel)
        .width(tondo_ui::fill())
        .into()
}

/// 要发什么：文件（默认）或一段文字，上面一个分段换。
fn outgoing_view(app: &WindowsApp, page: &DevicesPage) -> Item {
    let tabs = segmented(
        [tr!("Files"), tr!("Text")],
        usize::from(page.tab == StagedTab::Text),
    )
    .on_select(|app: &mut WindowsApp, index| {
        let tab = match index {
            0 => StagedTab::Files,
            _ => StagedTab::Text,
        };
        app.send(transfer(TransferMessage::StagedTabSelected(tab)));
    });
    let content = match page.tab {
        StagedTab::Files if page.staged.is_empty() => empty_files(app).key("没选文件"),
        StagedTab::Files => staged_files(app, page).key("文件"),
        StagedTab::Text => staged_text(app, &page.text).key("文字"),
    };
    gathering(vec![tabs.into(), content]).gap(12.0).into()
}

/// 没选文件时是一块大的「选择文件」。
fn empty_files(app: &WindowsApp) -> Item {
    column![
        icon(app.symbol(IconSymbol::Send))
            .size(EMPTY_ICON_SIZE)
            .tone(Tone::Muted),
        text(tr!("Choose what to send")).size(TextSize::Heading),
        choose_buttons(),
        tondo_ui::paragraph(tr!(
            "Drag files onto LocalSend in the sidebar, or choose them here."
        ))
        .size(TextSize::Caption)
        .tone(Tone::Muted)
        .width(tondo_ui::Length::Hug),
    ]
    .gap(8.0)
    .align(Align::Center)
    .width(tondo_ui::fill())
    .into()
}

fn choose_buttons() -> Item {
    let choose = |label: String, target: ChooserTarget| {
        button(label).on_press(move |app: &mut WindowsApp| {
            app.send(transfer(TransferMessage::ChooserPressed(target)));
        })
    };
    row![
        choose(tr!("Choose files..."), ChooserTarget::Files),
        choose(tr!("Choose folders..."), ChooserTarget::Folders),
    ]
    .gap(8.0)
    .into()
}

fn staged_files(app: &WindowsApp, page: &DevicesPage) -> Item {
    let mut lines: Vec<Item> = vec![row![
        text(tr!("%1 item(s) · %2", page.staged_count, page.total))
            .size(TextSize::Heading)
            .width(tondo_ui::fill()),
        button(tr!("Clear list")).on_press(|app: &mut WindowsApp| {
            app.send(transfer(TransferMessage::StagedItemsCleared));
        }),
    ]
    .align(Align::Center)
    .into()];
    lines.extend(page.staged.iter().map(|each| {
        let path = each.path.clone();
        let line = row![
            text(each.name.clone()).width(tondo_ui::fill()),
            text(each.size.clone())
                .size(TextSize::Caption)
                .tone(Tone::Muted),
            tooltip(
                icon_button(app.symbol(IconSymbol::Close)).on_press(move |app: &mut WindowsApp| {
                    app.send(transfer(TransferMessage::StagedItemRemoved(path.clone())));
                }),
                tr!("Remove"),
            ),
        ];
        Item::from(line.gap(8.0).align(Align::Center)).key(&each.path)
    }));
    if page.staged_count > page.staged.len() {
        let left_out = page.staged_count - page.staged.len();
        let left_out = text(tr!("and %1 more", left_out)).size(TextSize::Caption);
        lines.push(Item::from(left_out.tone(Tone::Muted)).key("没列的"));
    }
    lines.push(choose_buttons());
    gathering(lines).gap(6.0).into()
}

/// 要发的文字：多行，发完还在，可以接着发给别人。
fn staged_text(app: &WindowsApp, words: &str) -> Item {
    let mut clear = button(tr!("Clear"));
    if !words.is_empty() {
        clear = clear.on_press(|app: &mut WindowsApp| {
            app.send(transfer(TransferMessage::StagedTextChanged(String::new())));
        });
    }
    column![
        app.area(
            InputField::SendText,
            words,
            tr!("Type the text to send"),
            |words| transfer(TransferMessage::StagedTextChanged(words)),
        )
        .rows(4),
        container(clear).align_x(Align::End).width(tondo_ui::fill()),
    ]
    .gap(8.0)
    .width(tondo_ui::fill())
    .into()
}

/// 「从手机接收」：准备中、二维码和「停止接收」、失败与超时的说明。
fn link_receive_view(app: &WindowsApp, phase: &LinkReceivePhase) -> Item {
    let restart = || {
        button(tr!("Receive from phone")).on_press(|app: &mut WindowsApp| {
            app.send(transfer(TransferMessage::LinkReceive(
                LinkReceiveMessage::StartPressed,
            )));
        })
    };
    match phase {
        LinkReceivePhase::Starting => Note::Hint(tr!("Preparing the link...")).view(),
        LinkReceivePhase::Ready(links) => column![
            qr_view(
                app,
                links,
                |url| tr!(
                    "Scan the code or open the link on your phone to send files here: %1",
                    url
                ),
                |index| {
                    transfer(TransferMessage::LinkReceive(
                        LinkReceiveMessage::AddressChosen(index),
                    ))
                },
                transfer(TransferMessage::LinkReceive(
                    LinkReceiveMessage::AddressListRequested,
                )),
            ),
            button(tr!("Stop receiving")).on_press(|app: &mut WindowsApp| {
                app.send(transfer(TransferMessage::LinkReceive(
                    LinkReceiveMessage::StopPressed,
                )));
            }),
        ]
        .gap(10.0)
        .into(),
        LinkReceivePhase::Failed(error) => column![
            Note::Error(tr!("Could not start receiving from a phone: %1", error)).view(),
            restart(),
        ]
        .gap(8.0)
        .into(),
        LinkReceivePhase::TimedOut => column![
            Note::Hint(tr!(
                "No one used the link for 10 minutes, so receiving stopped."
            ))
            .view(),
            restart(),
        ]
        .gap(8.0)
        .into(),
    }
}

/// 「按 IP 添加」：名字（可不填）、IP、端口；回车即提交。连接中不能改、「添加」变「正在连接…」：结果要对上
/// 用户看到的那个地址。
fn address_form_view(app: &WindowsApp, form: &FavoriteAddressForm) -> Item {
    let editable = form.connecting.is_none();
    let form_message =
        |message: AddressFormMessage| transfer(TransferMessage::AddressForm(message));
    let submit = editable.then(|| form_message(AddressFormMessage::Submitted));
    let field = |field: InputField,
                 value: &str,
                 placeholder: String,
                 changed: fn(String) -> AddressFormMessage| {
        app.input(
            field,
            value,
            placeholder,
            move |value| transfer(TransferMessage::AddressForm(changed(value))),
            submit.clone(),
        )
    };
    let label = |words: String| text(words).width(40.0);
    let mut lines: Vec<Item> = vec![
        row![
            label(tr!("Name")),
            field(
                InputField::AddressName,
                &form.name,
                tr!("Optional. Uses the device's own name."),
                AddressFormMessage::NameChanged,
            ),
        ]
        .gap(8.0)
        .align(Align::Center)
        .into(),
        row![
            label(tr!("IP")),
            field(
                InputField::AddressIp,
                &form.ip,
                "192.168.1.20".to_owned(),
                AddressFormMessage::IpChanged,
            ),
            text(tr!("Port")),
            container(field(
                InputField::AddressPort,
                &form.port,
                local_send::DEFAULT_PORT.to_string(),
                AddressFormMessage::PortChanged,
            ))
            .width(80.0),
        ]
        .gap(8.0)
        .align(Align::Center)
        .into(),
    ];
    let error = form.error.clone().map(|error| Note::Error(error).view());
    lines.extend(error.map(|error| error.key("出错")));
    let cancel = button(tr!("Cancel")).on_press(|app: &mut WindowsApp| {
        app.send(transfer(TransferMessage::AddressForm(
            AddressFormMessage::Canceled,
        )));
    });
    let add = match submit {
        Some(submit) => button(tr!("Add"))
            .primary()
            .on_press(move |app: &mut WindowsApp| app.send(submit.clone())),
        None => button(tr!("Connecting...")),
    };
    lines.push(
        container(row![cancel, add].gap(8.0))
            .align_x(Align::End)
            .width(tondo_ui::fill())
            .into(),
    );
    gathering(lines).gap(8.0).into()
}

fn footer(browser: &FileBrowser) -> Footer {
    let receiving = browser.user_config().transfer_receive_enabled;
    let status = if let Some(failure) = browser.transfer_receiver_failure() {
        Note::Error(receiver_failure_message(failure))
    } else if browser.transfer_runtime.is_none() {
        Note::Error(tr!("LocalSend is not running."))
    } else if !receiving {
        Note::Hint(tr!(
            "Receiving is off. Other devices cannot find this computer."
        ))
    } else if browser.waits_for_receiver_lock() {
        Note::Hint(tr!(
            "Another Bennu window receives files. This window takes over when that one closes."
        ))
    } else {
        Note::Hint(tr!("Other devices can find this computer."))
    };
    Footer {
        alias: browser.effective_transfer_device_alias(),
        status,
        receiving,
    }
}

/// 底栏比内容暗一层（和窗口底一样），不用分隔线也和上面分得开。
fn footer_view(app: &WindowsApp, footer: &Footer) -> Item {
    container(
        row![
            icon(app.symbol(IconSymbol::Monitor))
                .size(18.0)
                .tone(Tone::Muted),
            column![
                text(tr!("This computer: %1", footer.alias)),
                footer.status.view(),
            ]
            .gap(2.0)
            .width(tondo_ui::fill()),
            switch(tr!("Receive"), footer.receiving).on_toggle(|app: &mut WindowsApp, _| {
                app.send(transfer(TransferMessage::ReceiveEnabledToggled));
            }),
        ]
        .gap(10.0)
        .align(Align::Center),
    )
    .padding(Edges::symmetric(10.0, SHEET_INSET - ROW_INSET))
    .width(tondo_ui::fill())
    .into()
}

fn staged_size_text(size: &StagedSize) -> String {
    match size {
        StagedSize::Measuring => tr!("Calculating..."),
        StagedSize::Measured(size) => size.display_text(),
        StagedSize::Unreadable(_) => tr!("Unreadable"),
    }
}

/// 总大小：还有在算的显示「正在计算…」；有读不全或读不了的项时显示「≥」。
fn staged_total_text<'a>(sizes: impl Iterator<Item = &'a StagedSize>) -> String {
    let mut total = RecursiveTotalSize {
        bytes: 0,
        complete: true,
    };
    for size in sizes {
        match size {
            StagedSize::Measuring => return tr!("Calculating..."),
            StagedSize::Measured(size) => {
                total.bytes = total.bytes.saturating_add(size.bytes);
                total.complete &= size.complete;
            }
            StagedSize::Unreadable(_) => total.complete = false,
        }
    }
    total.display_text()
}
