use std::path::PathBuf;
use std::time::SystemTime;

use tondo::accesskit::Role;
use tondo::{InputEvent, Key, Modifiers};

use crate::app::transfer::tests::{qr_session, sample_device};
use crate::app::transfer::{
    ChooserTarget, DeviceListOwner, Direction, HistoryItem, HistoryRecord, HistoryResult,
    LocalSendPage, QrLinks, StagedTab, TransferMessage, TransferSessionPhase,
};
use crate::app::FileBrowser;
use crate::config::FavoriteTransferDevice;
use crate::model::Message;
use crate::shortcuts::{KeyPress, NamedKey};
use crate::tondo_windows::app::SideWindow;
use crate::tondo_windows::test_window::{executor, save, shots_dir, Opened};
use crate::tondo_windows::WindowsSnapshot;

const SIZE: (u32, u32) = (460, 1100);

fn favorite(fingerprint: &str, alias: &str) -> FavoriteTransferDevice {
    FavoriteTransferDevice {
        fingerprint: fingerprint.to_owned(),
        alias: alias.to_owned(),
        custom_alias: false,
        address: Some("192.168.1.20:53317".parse().unwrap()),
        device_type: Some("mobile".to_owned()),
        added_at: String::new(),
        hidden_in_sidebar: false,
    }
}

/// 收藏了一台不在线的手机（记得地址），点得到。
fn browser() -> FileBrowser {
    browser_with(vec![favorite("phone-fp", "Pixel")])
}

fn browser_with(favorites: Vec<FavoriteTransferDevice>) -> FileBrowser {
    let mut config = crate::config::default_user_config();
    config.transfer_favorite_devices = favorites;
    let (mut browser, _) = FileBrowser::new(config);
    let _runtime = executor().enter();
    drop(browser.update(Message::Transfer(TransferMessage::LocalSendWindowRequested)));
    browser
}

fn snapshot(browser: &FileBrowser) -> WindowsSnapshot {
    WindowsSnapshot::of(browser).expect("窗口开着")
}

fn open(browser: &FileBrowser) -> Opened {
    Opened::of(snapshot(browser), SideWindow::LocalSend, SIZE)
}

fn record(id: &str, item: HistoryItem) -> HistoryRecord {
    HistoryRecord {
        id: id.to_owned(),
        direction: Direction::Sent,
        device: "Pixel".to_owned(),
        item,
        at: SystemTime::now(),
        result: HistoryResult::Done,
    }
}

/// 调样子用：设备页（空的、有待发文件）、记录页、发送到手机，深浅各一张。默认不跑：
/// `cargo test -p app-ui local_send_shots -- --ignored`。
#[test]
#[ignore = "调样子时手动跑"]
fn local_send_shots() {
    let dir = shots_dir();
    for dark in [true, false] {
        let shade = if dark { "dark" } else { "light" };
        let shoot = |browser: &FileBrowser, window: SideWindow, name: &str| {
            let mut snapshot = WindowsSnapshot::of(browser).expect("窗口开着");
            snapshot.dark = dark;
            snapshot.theme = match dark {
                true => tondo_ui::Theme::dark(),
                false => tondo_ui::Theme::light(),
            };
            let opened = Opened::of(snapshot, window, (460, 900));
            save(&opened.canvas, &dir.join(format!("{name}-{shade}.png")));
        };
        let mut browser = browser();
        shoot(&browser, SideWindow::LocalSend, "local-send-empty");
        drop(
            browser.update(Message::Transfer(TransferMessage::LocalSendPathsChosen(
                Ok(vec![
                    PathBuf::from("/home/a/Pictures/holiday.jpg"),
                    PathBuf::from("/home/a/report.pdf"),
                ]),
            ))),
        );
        shoot(&browser, SideWindow::LocalSend, "local-send-staged");
        browser.local_send_page = LocalSendPage::History;
        std::sync::Arc::make_mut(&mut browser.transfer_history.records).extend([
            record(
                "1",
                HistoryItem::File {
                    name: "holiday.jpg".to_owned(),
                    path: Some(PathBuf::from("/home/a/holiday.jpg")),
                    size: Some(2_400_000),
                    more: 0,
                },
            ),
            record("2", HistoryItem::Text("今晚 8 点见".to_owned())),
        ]);
        shoot(&browser, SideWindow::LocalSend, "local-send-history");
        let mut session = qr_session();
        session.phase = TransferSessionPhase::Ready(QrLinks {
            urls: vec!["http://192.168.1.5:49152/abcdef".to_owned()],
            chosen: Some(0),
        });
        browser.transfer_session = Some(session);
        shoot(&browser, SideWindow::SendToPhone, "send-to-phone");
    }
}

#[test]
fn a_device_gets_what_the_window_sends_and_ctrl_picks_it() {
    let browser = browser();
    let mut window = open(&browser);
    let pixel = window.words("Pixel");
    window.click(pixel);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::Transfer(TransferMessage::DevicePressed {
                owner: DeviceListOwner::LocalSendWindow,
                device,
            })] if device.fingerprint == "phone-fp"
        ),
        "{sent:?}"
    );
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    window.send(InputEvent::Modifiers(ctrl));
    window.click(pixel);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::Transfer(TransferMessage::DeviceToggled {
                owner: DeviceListOwner::LocalSendWindow,
                fingerprint,
            })] if fingerprint == "phone-fp"
        ),
        "{sent:?}"
    );
}

#[test]
fn choosing_files_and_adding_by_ip_ask_the_main_window() {
    let browser = browser();
    let mut window = open(&browser);
    let choose = window.words("Choose files...");
    window.click(choose);
    let add = window.words("Add by IP");
    window.click(add);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [
                Message::Transfer(TransferMessage::ChooserPressed(ChooserTarget::Files)),
                Message::Transfer(TransferMessage::AddressForm(
                    crate::app::transfer::AddressFormMessage::Opened
                )),
            ]
        ),
        "{sent:?}"
    );
}

/// 文字标签：打的字一个个交给主窗口（接着自己的草稿打）；Esc 第一下只离开输入框，第二下才是关窗口。
#[test]
fn typed_text_goes_to_the_main_window_and_escape_leaves_the_field_first() {
    let mut browser = browser();
    drop(
        browser.update(Message::Transfer(TransferMessage::StagedTabSelected(
            StagedTab::Text,
        ))),
    );
    let mut window = open(&browser);
    let field = window.spots(Role::MultilineTextInput)[0];
    window.click(field);
    window.type_text("hi");
    let typed: Vec<String> = window
        .sent()
        .into_iter()
        .filter_map(|message| match message {
            Message::Transfer(TransferMessage::StagedTextChanged(words)) => Some(words),
            _ => None,
        })
        .collect();
    assert_eq!(typed, ["h", "hi"]);
    window.key(Key::Escape, None, Modifiers::default());
    assert!(window.sent().is_empty(), "第一下只离开输入框");
    window.key(Key::Escape, None, Modifiers::default());
    assert!(matches!(
        window.sent().as_slice(),
        [Message::SideWindowKey(SideWindow::LocalSend, escape)]
            if *escape == KeyPress::named(NamedKey::Escape)
    ));
}

#[test]
fn the_history_opens_records_and_goes_back() {
    let mut browser = browser();
    browser.local_send_page = LocalSendPage::History;
    std::sync::Arc::make_mut(&mut browser.transfer_history.records)
        .push(record("text-1", HistoryItem::Text("hello".to_owned())));
    let mut window = open(&browser);
    let entry = window.words("\u{201c}hello\u{201d}");
    window.click(entry);
    let back = window.words("Back");
    window.click(back);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [
                Message::Transfer(TransferMessage::HistoryRecordOpened(id)),
                Message::Transfer(TransferMessage::LocalSendPageSelected(LocalSendPage::Devices)),
            ] if id == "text-1"
        ),
        "{sent:?}"
    );
}

#[test]
fn the_receive_switch_is_the_same_as_in_settings() {
    let browser = browser();
    let mut window = open(&browser);
    let switch = window.spots(Role::Switch)[0];
    window.click(switch);
    assert!(matches!(
        window.sent().as_slice(),
        [Message::Transfer(TransferMessage::ReceiveEnabledToggled)]
    ));
}

#[test]
fn send_to_phone_shows_addresses_then_the_code() {
    let mut browser = browser();
    let mut session = qr_session();
    session.phase = TransferSessionPhase::Ready(QrLinks {
        urls: vec!["http://192.168.1.5:49152/abcdef".to_owned()],
        chosen: None,
    });
    browser.transfer_session = Some(session);
    let mut window = Opened::of(snapshot(&browser), SideWindow::SendToPhone, SIZE);
    let address = window.words("192.168.1.5:49152");
    window.click(address);
    assert!(matches!(
        window.sent().as_slice(),
        [Message::Transfer(TransferMessage::QrAddressSelected(0))]
    ));
    // 设备格子和 LocalSend 一样，发的是这个窗口的那批文件。
    let pixel = window.words("Pixel");
    window.click(pixel);
    assert!(matches!(
        window.sent().as_slice(),
        [Message::Transfer(TransferMessage::DevicePressed {
            owner: DeviceListOwner::TransferWindow,
            ..
        })]
    ));
    let _ = sample_device;
}

/// 量：开着各个窗口时主窗口每次 `update` 多做的事（取一份快照、和上一份比）多久。记录页 200 条、20 台收藏。
/// 默认不跑：`cargo test -p app-ui side_window_snapshot_costs -- --ignored --nocapture`。
#[test]
#[ignore = "量的时候手动跑"]
fn side_window_snapshot_costs() {
    let mut browser = browser_with(
        (0..20)
            .map(|index| favorite(&format!("fp-{index}"), &format!("Device {index}")))
            .collect(),
    );
    std::sync::Arc::make_mut(&mut browser.transfer_history.records).extend((0..200).map(|index| {
        record(
            &index.to_string(),
            HistoryItem::File {
                name: format!("photo-{index}.jpg"),
                path: Some(PathBuf::from(format!("/home/a/photo-{index}.jpg"))),
                size: Some(1_000_000),
                more: 0,
            },
        )
    }));
    let measure = |browser: &FileBrowser, name: &str| {
        const ROUNDS: u32 = 2000;
        let mut shown = WindowsSnapshot::of(browser);
        let started = std::time::Instant::now();
        for _ in 0..ROUNDS {
            let next = WindowsSnapshot::of(browser);
            if next != shown {
                shown = next;
            }
        }
        let each = started.elapsed() / ROUNDS;
        println!("{name}: {:.1} µs", each.as_secs_f64() * 1e6);
    };
    measure(&browser, "LocalSend 设备页（20 台收藏）");
    browser.local_send_page = LocalSendPage::History;
    measure(&browser, "LocalSend 记录页（200 条）");
    browser.local_send = None;
    browser.transfer_session = Some(qr_session());
    measure(&browser, "发送到手机");
    browser.transfer_session = None;
    measure(&browser, "一个窗口都没开");
}
