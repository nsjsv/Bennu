//! 设备区，LocalSend、发送到手机两个窗口共用：标题和刷新、一行提示、勾了几台时的「一起发」，设备格子，正在发的
//! 那几台。
//!
//! 格子是大圆头像（设备类型图标）+ 名字 + 一行状态，点一下就把这个窗口要发的东西发过去（没东西可发时只检测这
//! 一台）；不在线的收藏按记住的地址照样能点。发送中头像外面一圈进度；收藏的排前面，右上角是实心星；按着 Ctrl 点
//! 是多选，勾上的头像带强调色的圈。要输 PIN、能取消、失败要看详情的，在格子下面一台一行。

use bennu_theme::icons::IconSymbol;
use local_send::{DeviceInfo, Verification};
use tondo_ui::{
    button, column, come_and_go, container, gathering, icon, icon_button, item, layers, paragraph,
    progress_ring, row, text, tooltip, wrap, Align, Corner, Edges, TextSize, Tone,
};

use super::app::{InputField, WindowsApp};
use super::page::{Item, Note};
use crate::app::transfer::{
    device_icon, failed_file_lines, AddressFormMessage, DeviceListOwner, DirectSendFailure,
    DirectSendPhase, DirectSendState, SenderTrust, TransferMessage, VerificationLook,
};
use crate::app::FileBrowser;
use crate::formatting::format_middle_ellipsized_text;
use crate::model::Message;
use crate::verification_view::verification_view;

const TILE_WIDTH: f32 = 112.0;
const AVATAR_SIZE: f32 = 56.0;
/// 进度环比头像大一圈，环和头像之间留一道缝。
const RING_SIZE: f32 = 68.0;
const DEVICE_GLYPH_SIZE: f32 = 26.0;
const NAME_MAX_CHARS: usize = 14;
const STATUS_MAX_CHARS: usize = 18;
const DETAIL_MAX_CHARS: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct DevicesSnapshot {
    owner: DeviceListOwner,
    /// 手动刷新的这一轮还没找完：刷新的箭头一直转。
    refreshing: bool,
    hint: String,
    /// 勾了几台、有没有东西可发；一台都没勾时没有。
    checked: Option<(usize, bool)>,
    tiles: Vec<Tile>,
    active: Vec<ActiveSend>,
}

#[derive(Clone, Debug, PartialEq)]
struct Tile {
    name: String,
    status: Note,
    symbol: IconSymbol,
    online: bool,
    checked: bool,
    /// 进度环：正在检查、正在发时有；在等对方接受、正在取消时是一圈底环（0）。
    progress: Option<f32>,
    press: TilePress,
    star: Option<Star>,
}

impl Tile {
    /// 来了、走了哪一台按它认：还没见过地址的收藏只有名字。
    fn identity(&self) -> &str {
        match &self.press {
            TilePress::Device(device) => &device.fingerprint,
            TilePress::AddByIp => "按 IP 添加",
            TilePress::Nowhere => &self.name,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum TilePress {
    /// 点了发给它（或检测它），按着 Ctrl 点是勾上 / 取消。
    Device(DeviceInfo),
    /// 「按 IP 添加」：展开表单。
    AddByIp,
    /// 还没见过地址的收藏：没地方可连，点不了。
    Nowhere,
}

#[derive(Clone, Debug, PartialEq)]
enum Star {
    /// 收藏的：实心星，点了取消收藏（证书指纹）。
    Unfavorite(String),
    /// 附近的：空心星，点了收藏。
    Favorite(DeviceInfo),
    /// 关了加密的设备收藏不了：星点不了并说明原因。
    Unavailable,
}

/// 正在发、要 PIN、发完有失败的一台。
#[derive(Clone, Debug, PartialEq)]
struct ActiveSend {
    name: String,
    fingerprint: String,
    status: Note,
    /// 能取消（正在检查、正在发）。
    cancelable: bool,
    /// 有失败可看：详情展开着没有。
    details: Option<bool>,
    failures: Vec<String>,
    /// 对方要 PIN：输了一半的。
    pin: Option<String>,
    /// 能和对方对照时有（等对方接受、发送中）。
    verification: Option<SendVerification>,
}

#[derive(Clone, Debug, PartialEq)]
enum SendVerification {
    Folded,
    Shown(Verification, VerificationLook),
}

impl DevicesSnapshot {
    /// LocalSend 窗口里最后一格是「按 IP 添加」：表单跟着那个窗口开关。
    pub(super) fn of(browser: &FileBrowser, owner: DeviceListOwner) -> Self {
        let can_send = browser.has_outgoing(owner);
        let favorites = browser.favorite_rows();
        let nearby = browser.unclaimed_nearby_devices();
        let hint = if favorites.is_empty() && nearby.is_empty() {
            tr!("Looking for nearby devices. The other device needs LocalSend open on the same network.")
        } else if can_send {
            tr!("Click a device to send. Hold Ctrl to pick several.")
        } else {
            tr!("Choose files or type some text, then click a device.")
        };
        let checked = (!browser.checked_devices.of(owner).is_empty())
            .then(|| (browser.checked_targets(owner).len(), can_send));
        let checked_set = browser.checked_devices.of(owner);
        let mut tiles = Vec::new();
        let mut active = Vec::new();
        for row in &favorites {
            let star = Some(Star::Unfavorite(row.favorite.fingerprint.clone()));
            // 名字用收藏时起的（或对方自报的）别名。
            let name = row.favorite.alias.clone();
            tiles.push(match row.target() {
                Some(target) => {
                    active.extend(active_send(browser, &name, &target));
                    device_tile(
                        browser,
                        target,
                        name,
                        row.online.is_some(),
                        checked_set,
                        star,
                    )
                }
                None => Tile {
                    name,
                    status: Note::Hint(tr!("Offline")),
                    symbol: IconSymbol::Monitor,
                    online: false,
                    checked: false,
                    progress: None,
                    press: TilePress::Nowhere,
                    star,
                },
            });
        }
        for device in nearby {
            let star = Some(match device.is_certified() {
                true => Star::Favorite(device.clone()),
                false => Star::Unavailable,
            });
            active.extend(active_send(browser, &device.alias, device));
            tiles.push(device_tile(
                browser,
                device.clone(),
                device.alias.clone(),
                true,
                checked_set,
                star,
            ));
        }
        if owner == DeviceListOwner::LocalSendWindow {
            tiles.push(Tile {
                name: tr!("Add by IP"),
                status: Note::Hint(String::new()),
                symbol: IconSymbol::Plus,
                online: false,
                checked: false,
                progress: None,
                press: TilePress::AddByIp,
                star: None,
            });
        }
        Self {
            owner,
            refreshing: browser.devices_refreshing(),
            hint,
            checked,
            tiles,
            active,
        }
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Item {
        let owner = self.owner;
        let refresh = icon_button(app.symbol(IconSymbol::Refresh));
        let refresh = match self.refreshing {
            true => refresh.busy(),
            false => refresh.on_press(|app: &mut WindowsApp| {
                app.send(transfer(TransferMessage::RefreshDevicesRequested));
            }),
        };
        let mut section = vec![
            row![
                text(tr!("Devices"))
                    .size(TextSize::Heading)
                    .width(tondo_ui::fill()),
                tooltip(refresh, tr!("Refresh")),
            ]
            .align(Align::Center)
            .into(),
            paragraph(self.hint.clone())
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .into(),
        ];
        if let Some((count, can_send)) = self.checked {
            let mut send = button(tr!("Send to %1 selected", count)).primary();
            if can_send && count > 0 {
                send = send.on_press(move |app: &mut WindowsApp| {
                    app.send(transfer(TransferMessage::SendToCheckedPressed(owner)));
                });
            }
            let clear = button(tr!("Clear selection")).on_press(move |app: &mut WindowsApp| {
                app.send(transfer(TransferMessage::CheckedCleared(owner)));
            });
            let checked = Item::from(row![send, clear].gap(8.0));
            section.push(checked.key("选中的"));
        }
        section.push(
            wrap(
                self.tiles
                    .iter()
                    .map(|each| tile_view(app, owner, each).key(each.identity()))
                    .collect(),
            )
            .gap(4.0)
            .into(),
        );
        if !self.active.is_empty() {
            let active = self.active.iter();
            let active = active.map(|each| active_view(app, each).key(&each.fingerprint));
            let active = gathering(active.collect()).gap(10.0);
            section.push(Item::from(active).key("在发的"));
        }
        gathering(section).gap(10.0).into()
    }
}

fn device_tile(
    browser: &FileBrowser,
    device: DeviceInfo,
    name: String,
    online: bool,
    checked: &std::collections::HashSet<String>,
    star: Option<Star>,
) -> Tile {
    let state = browser.direct_send_to(&device.fingerprint);
    let status = match (state, online) {
        _ if browser.is_checking_device(&device.fingerprint) => Note::Hint(tr!("Connecting...")),
        (Some(state), _) => tile_status(browser, state),
        (None, _) if browser.sender_trust(&device) == SenderTrust::FingerprintChanged => {
            Note::Error(tr!("Fingerprint changed"))
        }
        (None, true) if browser.sender_trust(&device) == SenderTrust::Verified => {
            Note::Hint(tr!("Verified"))
        }
        // 很多手机拿型号当名字：一样的不写两遍。
        (None, true) => {
            let model = device.device_model.clone();
            Note::Hint(model.filter(|model| *model != name).unwrap_or_default())
        }
        (None, false) => Note::Hint(tr!("Offline")),
    };
    Tile {
        name,
        status,
        symbol: device_icon(device.device_type.as_deref()),
        online,
        checked: checked.contains(&device.fingerprint),
        progress: state.and_then(|state| ring_progress(browser, state)),
        press: TilePress::Device(device),
        star,
    }
}

/// 进度环：正在检查、正在发时有；在等对方接受、正在取消时只有一圈底环（0）。其它状态不画环。
fn ring_progress(browser: &FileBrowser, state: &DirectSendState) -> Option<f32> {
    match state.phase {
        DirectSendPhase::Checking => Some(browser.checking_percent(state) as f32 / 100.0),
        DirectSendPhase::Sending | DirectSendPhase::Canceling => {
            Some(sent_fraction(state.bytes_done, state.bytes_total))
        }
        _ => None,
    }
}

/// 整批已传的比例；发送端第一次报进度前总量是 0（对方还在决定要不要收）。
fn sent_fraction(bytes_done: u64, bytes_total: u64) -> f32 {
    if bytes_total == 0 {
        return 0.0;
    }
    (bytes_done.min(bytes_total) as f64 / bytes_total as f64) as f32
}

/// 格子上的一行字，要短：详细的说明和操作在格子下面那一行。
fn tile_status(browser: &FileBrowser, state: &DirectSendState) -> Note {
    match &state.phase {
        DirectSendPhase::Checking => {
            Note::Hint(tr!("Checking files %1%", browser.checking_percent(state)))
        }
        DirectSendPhase::Sending if state.bytes_total > 0 => Note::Hint(tr!(
            "Sending %1%",
            (sent_fraction(state.bytes_done, state.bytes_total) * 100.0) as u64
        )),
        DirectSendPhase::Sending => Note::Hint(tr!("Waiting...")),
        DirectSendPhase::Canceling => Note::Hint(tr!("Canceling...")),
        DirectSendPhase::NeedsPin { .. } => Note::Hint(tr!("Needs a PIN")),
        DirectSendPhase::Finished { failed, .. } if failed.is_empty() => Note::Hint(tr!("Sent")),
        DirectSendPhase::Finished { sent: 0, .. } => Note::Error(tr!("Send failed")),
        DirectSendPhase::Finished { failed, .. } => {
            Note::Error(tr!("%1 file(s) failed", failed.len()))
        }
        DirectSendPhase::Canceled => Note::Hint(tr!("Canceled")),
        DirectSendPhase::Failed(DirectSendFailure::Declined) => Note::Error(tr!("Declined")),
        DirectSendPhase::Failed(_) => Note::Error(tr!("Send failed")),
    }
}

/// 发完、取消了这类结果格子上看得清，不用占一行；正在发（能取消）、要 PIN、有失败的才要。
fn active_send(browser: &FileBrowser, name: &str, device: &DeviceInfo) -> Option<ActiveSend> {
    let fingerprint = &device.fingerprint;
    let state = browser.direct_send_to(fingerprint)?;
    let (status, cancelable) = match &state.phase {
        DirectSendPhase::Checking => (
            Note::Hint(tr!("Checking files %1%", browser.checking_percent(state))),
            true,
        ),
        DirectSendPhase::Sending if state.total_files > 0 => (
            Note::Hint(tr!(
                "Sending %1/%2 · %3%",
                // 协议层的序号从 0 开始。
                state.file_index + 1,
                state.total_files,
                file_percent(state)
            )),
            true,
        ),
        // 还没报过进度：对方在决定要不要收。
        DirectSendPhase::Sending => (Note::Hint(tr!("Waiting for the device to accept...")), true),
        DirectSendPhase::Canceling => (Note::Hint(tr!("Canceling...")), false),
        DirectSendPhase::NeedsPin { wrong: false, .. } => {
            (Note::Hint(tr!("This device requires a PIN")), false)
        }
        DirectSendPhase::NeedsPin { wrong: true, .. } => {
            (Note::Error(tr!("Wrong PIN. Try again.")), false)
        }
        DirectSendPhase::Finished { failed, .. } if failed.is_empty() => return None,
        DirectSendPhase::Finished { sent: 0, .. } => (Note::Error(tr!("Send failed")), false),
        DirectSendPhase::Finished { failed, .. } => {
            (Note::Hint(tr!("Sent, %1 failed", failed.len())), false)
        }
        DirectSendPhase::Canceled => return None,
        DirectSendPhase::Failed(DirectSendFailure::Other(error)) => {
            (Note::Error(tr!("Send failed: %1", error)), false)
        }
        DirectSendPhase::Failed(failure) => (Note::Error(failure.message()), false),
    };
    let (details, failures) = match &state.phase {
        DirectSendPhase::Finished {
            failed,
            details_open,
            ..
        } => (
            Some(*details_open),
            match details_open {
                true => failed_file_lines(failed, DETAIL_MAX_CHARS),
                false => Vec::new(),
            },
        ),
        _ => (None, Vec::new()),
    };
    let pin = match &state.phase {
        DirectSendPhase::NeedsPin { input, .. } => Some(input.clone()),
        _ => None,
    };
    let verification = cancelable
        .then(|| browser.verification_with(device))
        .flatten()
        .map(
            |code| match browser.send_verification_shown.as_ref() == Some(fingerprint) {
                true => SendVerification::Shown(code, browser.verification_look),
                false => SendVerification::Folded,
            },
        );
    Some(ActiveSend {
        verification,
        name: name.to_owned(),
        fingerprint: fingerprint.to_owned(),
        status,
        cancelable,
        details,
        failures,
        pin,
    })
}

/// 当前文件的进度百分比；大小为 0 的文件直接算完成。
fn file_percent(state: &DirectSendState) -> u64 {
    if state.file_size == 0 {
        return 100;
    }
    (state.bytes_sent.min(state.file_size) * 100) / state.file_size
}

fn transfer(message: TransferMessage) -> Message {
    Message::Transfer(message)
}

fn tile_view(app: &WindowsApp, owner: DeviceListOwner, tile: &Tile) -> Item {
    // 名字、型号是对方自报或用户起的，不做本地化。
    let (status, tone) = match &tile.status {
        Note::Hint(words) => (words, Tone::Muted),
        Note::Error(words) => (words, Tone::Danger),
    };
    let body = column![
        avatar(app, tile),
        text(format_middle_ellipsized_text(&tile.name, NAME_MAX_CHARS)),
        text(format_middle_ellipsized_text(status, STATUS_MAX_CHARS))
            .size(TextSize::Caption)
            .tone(tone),
    ]
    .gap(2.0)
    .align(Align::Center)
    .padding(Edges::symmetric(8.0, 4.0))
    .width(TILE_WIDTH);
    let body: Item = match &tile.press {
        TilePress::Device(device) => {
            let (pressed, toggled) = (device.clone(), device.fingerprint.clone());
            item(body)
                .on_press(move |app: &mut WindowsApp| {
                    app.send(transfer(TransferMessage::DevicePressed {
                        owner,
                        device: pressed.clone(),
                    }));
                })
                .on_ctrl_press(move |app: &mut WindowsApp| {
                    app.send(transfer(TransferMessage::DeviceToggled {
                        owner,
                        fingerprint: toggled.clone(),
                    }));
                })
                .into()
        }
        TilePress::AddByIp => item(body)
            .on_press(|app: &mut WindowsApp| {
                app.send(transfer(TransferMessage::AddressForm(
                    AddressFormMessage::Opened,
                )));
            })
            .into(),
        TilePress::Nowhere => body.into(),
    };
    let Some(star) = &tile.star else {
        return body;
    };
    layers(vec![
        body,
        container(star_view(app, star))
            .align_x(Align::End)
            .width(tondo_ui::fill())
            .into(),
    ])
    .width(TILE_WIDTH)
    .into()
}

fn star_view(app: &WindowsApp, star: &Star) -> Item {
    match star {
        Star::Unfavorite(fingerprint) => {
            let fingerprint = fingerprint.clone();
            tooltip(
                icon_button(app.symbol(IconSymbol::StarSolid)).on_press(
                    move |app: &mut WindowsApp| {
                        app.send(transfer(TransferMessage::UnfavoritePressed(
                            fingerprint.clone(),
                        )));
                    },
                ),
                tr!("Remove from favorites"),
            )
            .into()
        }
        Star::Favorite(device) => {
            let device = device.clone();
            tooltip(
                icon_button(app.symbol(IconSymbol::Star)).on_press(move |app: &mut WindowsApp| {
                    app.send(transfer(TransferMessage::FavoritePressed(device.clone())));
                }),
                tr!("Add to favorites"),
            )
            .into()
        }
        Star::Unavailable => tooltip(
            icon_button(app.symbol(IconSymbol::Star)),
            tr!("This device has encryption turned off, so it cannot be a favorite."),
        )
        .into(),
    }
}

/// 圆头像（在线的是强调色的淡底），勾上的外面一圈强调色；发送中外面再套一圈进度环。
fn avatar(app: &WindowsApp, tile: &Tile) -> Item {
    let (back, ink) = match tile.online {
        true => (Tone::AccentSoft, Tone::OnAccentSoft),
        false => (Tone::High, Tone::Muted),
    };
    let mut circle = container(
        icon(app.symbol(tile.symbol))
            .size(DEVICE_GLYPH_SIZE)
            .tone(ink),
    )
    .background(back)
    .corner(Corner::Round)
    .width(AVATAR_SIZE)
    .height(AVATAR_SIZE)
    .center();
    if tile.checked {
        circle = circle.border(Tone::Accent, 2.0);
    }
    let circle = container(circle)
        .width(RING_SIZE)
        .height(RING_SIZE)
        .center();
    let ring = tile.progress.map(|progress| {
        progress_ring(Some(f64::from(progress)))
            .size(RING_SIZE)
            .into()
    });
    layers(vec![circle.into(), come_and_go(ring).into()])
        .width(RING_SIZE)
        .height(RING_SIZE)
        .into()
}

/// 一台正在发的：名字，下面状态和能做的事（取消、看详情、输 PIN）。
fn active_view(app: &WindowsApp, send: &ActiveSend) -> Item {
    let fingerprint = send.fingerprint.clone();
    let mut status_line = vec![send.status.view()];
    if send.cancelable {
        let fingerprint = fingerprint.clone();
        status_line.push(
            button(tr!("Cancel"))
                .on_press(move |app: &mut WindowsApp| {
                    app.send(transfer(TransferMessage::DirectSendCancelPressed(
                        fingerprint.clone(),
                    )));
                })
                .into(),
        );
    }
    if send.verification.is_some() {
        let fingerprint = fingerprint.clone();
        status_line.push(
            button(tr!("Verify device"))
                .on_press(move |app: &mut WindowsApp| {
                    app.send(transfer(TransferMessage::DirectSendVerificationToggled(
                        fingerprint.clone(),
                    )));
                })
                .into(),
        );
    }
    if let Some(open) = send.details {
        let fingerprint = fingerprint.clone();
        let label = match open {
            true => tr!("Hide details"),
            false => tr!("Details"),
        };
        status_line.push(
            button(label)
                .on_press(move |app: &mut WindowsApp| {
                    app.send(transfer(TransferMessage::DirectSendDetailsToggled(
                        fingerprint.clone(),
                    )));
                })
                .into(),
        );
    }
    let mut lines: Vec<Item> = vec![
        text(send.name.clone()).size(TextSize::Caption).into(),
        row(status_line).gap(6.0).align(Align::Center).into(),
    ];
    if let Some(SendVerification::Shown(code, look)) = &send.verification {
        let code = verification_view(
            &app.pictures.icons.verification,
            code,
            *look,
            |app: &mut WindowsApp, look| {
                app.send(transfer(TransferMessage::VerificationLookSelected(look)));
            },
        );
        lines.push(code.key("对照"));
    }
    lines.extend(send.failures.iter().enumerate().map(|(index, failure)| {
        let failure = Note::Error(failure.clone()).view();
        failure.key(("没成的", index))
    }));
    if let Some(pin) = &send.pin {
        lines.push(pin_prompt(app, &fingerprint, pin).key("PIN"));
    }
    gathering(lines).gap(4.0).into()
}

/// 对方要 PIN：输入框（回车即发）+ 取消 / 发送；用同一份准备结果重发。
fn pin_prompt(app: &WindowsApp, fingerprint: &str, pin: &str) -> Item {
    let submit = transfer(TransferMessage::DirectSendPinSubmitted(
        fingerprint.to_owned(),
    ));
    let changed_fingerprint = fingerprint.to_owned();
    let field = app.input(
        InputField::DevicePin(fingerprint.to_owned()),
        pin,
        tr!("PIN"),
        move |value| {
            transfer(TransferMessage::DirectSendPinChanged {
                fingerprint: changed_fingerprint.clone(),
                value,
            })
        },
        (!pin.is_empty()).then(|| submit.clone()),
    );
    let cancel_fingerprint = fingerprint.to_owned();
    let cancel = button(tr!("Cancel")).on_press(move |app: &mut WindowsApp| {
        app.send(transfer(TransferMessage::DirectSendCancelPressed(
            cancel_fingerprint.clone(),
        )));
    });
    let mut send = button(tr!("Send")).primary();
    if !pin.is_empty() {
        send = send.on_press(move |app: &mut WindowsApp| app.send(submit.clone()));
    }
    row![field, cancel, send]
        .gap(6.0)
        .align(Align::Center)
        .width(tondo_ui::fill())
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_shows_the_whole_batch_and_an_empty_track_while_waiting() {
        assert_eq!(sent_fraction(25, 100), 0.25);
        assert_eq!(sent_fraction(100, 100), 1.0);
        assert_eq!(sent_fraction(120, 100), 1.0);
        // 发送端还没报进度：对方在决定要不要收，只画底环。
        assert_eq!(sent_fraction(0, 0), 0.0);
    }

    #[test]
    fn a_device_named_after_its_model_does_not_say_it_twice() {
        let (browser, _) = FileBrowser::new(crate::config::default_user_config());
        let below = |name: &str| {
            let mut device = crate::app::transfer::tests::sample_device("phone");
            device.device_model = Some("Pixel 9".to_owned());
            let checked = Default::default();
            device_tile(&browser, device, name.to_owned(), true, &checked, None).status
        };
        assert_eq!(below("Pixel 9"), Note::Hint(String::new()));
        assert_eq!(below("书房"), Note::Hint("Pixel 9".to_owned()));
    }
}
