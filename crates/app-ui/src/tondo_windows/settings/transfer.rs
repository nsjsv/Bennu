//! 「传输」：接收开关和没开起来的原因、接收确认、PIN、端口、接收目录、设备名；收藏的设备；验证过的设备。

use bennu_theme::icons::IconSymbol;
use tondo_ui::{button, icon_button, switch, tooltip, Element};

use super::chrome::page;
use crate::app::transfer::{
    receiver_failure_message, verification_lines, TransferMessage, VerifiedTransferDevice,
};
use crate::app::FileBrowser;
use crate::config::{TransferAcceptMode, TRANSFER_PORT_RANGE};
use crate::model::Message;
use crate::tondo_windows::app::{InputField, WindowsApp};
use crate::tondo_windows::page::{
    dependent, described_group, group, label_row, notice, setting, trailing_setting, unfolding,
    wide_setting, Choices, Note,
};

/// 指纹只用来分清同名的两台，开头这几个字就够。
const FINGERPRINT_SHOWN: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TransferPage {
    receive: bool,
    notices: Vec<Note>,
    accept: Choices<TransferAcceptMode>,
    /// 要 PIN 时：（存着的，框里的，空的交不了）。
    pin: Option<(String, String, bool)>,
    port: (String, String, bool),
    directory: (String, String, bool),
    alias: (String, String),
    favorites: Vec<Favorite>,
    /// 名字和收到文件时框里写的一样：收藏了的用收藏里的。
    verified: Vec<VerifiedTransferDevice>,
}

#[derive(Clone, Debug, PartialEq)]
struct Favorite {
    fingerprint: String,
    address: String,
    alias: String,
    draft: String,
}

fn transfer(message: TransferMessage) -> Message {
    Message::Transfer(message)
}

impl TransferPage {
    pub(super) fn of(browser: &FileBrowser) -> Self {
        let config = browser.user_config();
        let mut notices = Vec::new();
        notices.extend(
            browser
                .transfer_receiver_failure()
                .map(|failure| Note::Error(receiver_failure_message(failure))),
        );
        if browser.waits_for_receiver_lock() {
            notices.push(Note::Hint(tr!(
                "Another Bennu window receives files. This window takes over when that one closes."
            )));
        }
        Self {
            receive: config.transfer_receive_enabled,
            notices,
            accept: Choices::new(
                TransferAcceptMode::ALL,
                |mode| match mode {
                    TransferAcceptMode::AskEveryone => tr!("Always ask"),
                    TransferAcceptMode::AcceptFavorites => tr!("Accept from favorites"),
                    TransferAcceptMode::AcceptEveryone => tr!("Accept from everyone"),
                },
                &config.transfer_accept_mode,
            ),
            pin: browser.transfer_pin_input.clone().map(|input| {
                (
                    config.transfer_receive_pin.clone().unwrap_or_default(),
                    input,
                    browser.transfer_pin_invalid,
                )
            }),
            port: (
                config.transfer_port.to_string(),
                browser.transfer_port_input.clone(),
                browser.transfer_port_invalid,
            ),
            directory: (
                browser.configured_transfer_download_dir(),
                browser.transfer_download_dir_input.clone(),
                browser.transfer_download_dir_invalid,
            ),
            alias: (
                browser.effective_transfer_device_alias(),
                browser.transfer_device_alias_input.clone(),
            ),
            favorites: config
                .transfer_favorite_devices
                .iter()
                .map(|device| Favorite {
                    fingerprint: device.fingerprint.clone(),
                    address: match device.address {
                        Some(address) => address.ip().to_string(),
                        None => tr!("Not found yet"),
                    },
                    alias: device.alias.clone(),
                    draft: browser
                        .favorite_alias_inputs
                        .get(&device.fingerprint)
                        .unwrap_or(&device.alias)
                        .clone(),
                })
                .collect(),
            verified: config
                .transfer_verified_devices
                .iter()
                .map(|device| VerifiedTransferDevice {
                    fingerprint: device.fingerprint.clone(),
                    alias: config
                        .transfer_favorite_devices
                        .iter()
                        .find(|favorite| favorite.fingerprint == device.fingerprint)
                        .map_or(&device.alias, |favorite| &favorite.alias)
                        .clone(),
                })
                .collect(),
        }
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let mut rows = vec![trailing_setting(
            tr!("Receive files"),
            Some(Note::Hint(tr!(
                "When off, other devices cannot find this computer. You can still send files."
            ))),
            switch(String::new(), self.receive).on_toggle(|app: &mut WindowsApp, _| {
                app.send(transfer(TransferMessage::ReceiveEnabledToggled));
            }),
        )];
        rows.extend(self.notices.iter().cloned().map(notice));
        // 「所有人自动收」时一直用红字提醒：同一网络里谁都能直接往这台电脑塞文件。
        let everyone = self.accept_everyone();
        rows.push(setting(
            tr!("Confirm incoming files"),
            everyone.then(|| {
                Note::Error(tr!(
                    "Anyone on your local network can send you files without asking."
                ))
            }),
            self.accept
                .dropdown(|mode| transfer(TransferMessage::AcceptModeSelected(mode))),
        ));
        // 打开了要 PIN，下面展开一行填它。
        let pin = self.pin.as_ref().map(|(saved, draft, invalid)| {
            let note = match invalid {
                true => Note::Error(tr!("The PIN cannot be empty.")),
                false => Note::Hint(tr!(
                    "Other devices must enter this PIN to send files to this computer, favorites included."
                )),
            };
            let submit = transfer(TransferMessage::ReceivePinCommitted);
            let input = app
                .input(
                    InputField::TransferPin,
                    draft,
                    tr!("PIN"),
                    |value| transfer(TransferMessage::ReceivePinInputChanged(value)),
                    Some(submit.clone()),
                )
                .invalid(*invalid);
            dependent(setting(
                tr!("PIN"),
                Some(note),
                app.entry(input, saved != draft, submit, Vec::new()),
            ))
        });
        rows.push(unfolding(
            trailing_setting(
                tr!("Require PIN to receive"),
                None,
                switch(String::new(), self.pin.is_some()).on_toggle(|app: &mut WindowsApp, _| {
                    app.send(transfer(TransferMessage::ReceivePinToggled));
                }),
            ),
            pin,
        ));
        rows.push(self.port_row(app));
        rows.push(self.directory_row(app));
        let (saved, draft) = &self.alias;
        let submit = transfer(TransferMessage::DeviceAliasCommitted);
        let input = app.input(
            InputField::DeviceAlias,
            draft,
            tr!("Device name"),
            |value| transfer(TransferMessage::DeviceAliasInputChanged(value)),
            Some(submit.clone()),
        );
        rows.push(setting(
            tr!("Device name"),
            None,
            app.entry(input, saved != draft, submit, Vec::new()),
        ));
        page(
            app,
            vec![
                group(Some(tr!("Receive")), rows),
                self.favorites_group(app),
                self.verified_group(),
            ],
        )
    }

    fn accept_everyone(&self) -> bool {
        self.accept.selected() == Some(&TransferAcceptMode::AcceptEveryone)
    }

    /// 端口：说明一直说「两边要一样」，上次交的不对时换成红字。
    fn port_row(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let (saved, draft, invalid) = &self.port;
        let note = match invalid {
            true => Note::Error(tr!(
                "Port must be between %1 and %2.",
                TRANSFER_PORT_RANGE.start(),
                TRANSFER_PORT_RANGE.end()
            )),
            false => Note::Hint(tr!(
                "If you change the port, other devices must use the same port to find each other."
            )),
        };
        let submit = transfer(TransferMessage::PortCommitted);
        let input = app
            .input(
                InputField::TransferPort,
                draft,
                local_send::DEFAULT_PORT.to_string(),
                |value| transfer(TransferMessage::PortInputChanged(value)),
                Some(submit.clone()),
            )
            .invalid(*invalid);
        setting(
            tr!("Port"),
            Some(note),
            app.entry(input, saved != draft, submit, Vec::new()),
        )
    }

    /// 接收目录：路径长，框在名字下面占满；空着是默认的下载文件夹，右边能打开目录选择器。
    fn directory_row(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let (saved, draft, invalid) = &self.directory;
        let note = match invalid {
            true => Note::Error(tr!("Enter an absolute path.")),
            false => Note::Hint(tr!(
                "Files received from other devices are saved to this directory"
            )),
        };
        let submit = transfer(TransferMessage::DownloadDirCommitted);
        let input = app
            .input(
                InputField::ReceiveDirectory,
                draft,
                file_core::app_dirs::home_dir()
                    .join("Downloads")
                    .to_string_lossy()
                    .into_owned(),
                |value| transfer(TransferMessage::DownloadDirInputChanged(value)),
                Some(submit.clone()),
            )
            .invalid(*invalid);
        let choose = tondo_ui::tooltip(
            icon_button(app.symbol(IconSymbol::FolderOpen)).on_press(|app: &mut WindowsApp| {
                app.send(transfer(TransferMessage::DownloadDirChooserPressed));
            }),
            tr!("Choose directory"),
        );
        wide_setting(
            tr!("Receive directory"),
            Some(note),
            app.entry(input, saved != draft, submit, vec![choose.into()]),
        )
    }

    /// 收藏的设备：每台一行，名字能改（回车存），名字下面是地址，右边删掉。名字是对方报的或用户起的，
    /// 不翻译。
    fn favorites_group(&self, app: &WindowsApp) -> Element<WindowsApp> {
        if self.favorites.is_empty() {
            return group(
                Some(tr!("Favorite devices")),
                vec![label_row(
                    tr!("No favorite devices yet"),
                    Some(Note::Hint(tr!(
                        "In the LocalSend window, click the star next to a device to add it. Files from favorite devices are accepted automatically."
                    ))),
                )],
            );
        }
        let rows = self.favorites.iter().map(|device| {
            let fingerprint = device.fingerprint.clone();
            let submit = transfer(TransferMessage::FavoriteAliasCommitted(fingerprint.clone()));
            let changed = {
                let fingerprint = fingerprint.clone();
                move |value| {
                    transfer(TransferMessage::FavoriteAliasInputChanged {
                        fingerprint: fingerprint.clone(),
                        value,
                    })
                }
            };
            let input = app.input(
                InputField::FavoriteAlias(fingerprint.clone()),
                &device.draft,
                tr!("Device name"),
                changed,
                Some(submit.clone()),
            );
            let remove =
                icon_button(app.symbol(IconSymbol::Trash)).on_press(move |app: &mut WindowsApp| {
                    app.send(transfer(TransferMessage::UnfavoritePressed(
                        fingerprint.clone(),
                    )));
                });
            setting(
                device.address.clone(),
                None,
                app.entry(
                    input,
                    device.alias != device.draft,
                    submit,
                    vec![tooltip(remove, tr!("Remove from favorites")).into()],
                ),
            )
            .key(&device.fingerprint)
        });
        described_group(
            tr!("Favorite devices"),
            tr!(
                "Press Enter to save a name. Clear it and press Enter to use the device's own name again."
            ),
            rows.collect(),
        )
    }

    /// 验证过的设备：每台一行，右边随时能取消。同名的靠名字下面那段指纹认。
    fn verified_group(&self) -> Element<WindowsApp> {
        if self.verified.is_empty() {
            return group(
                Some(tr!("Verified devices")),
                vec![label_row(
                    tr!("No verified devices yet"),
                    Some(Note::Hint(tr!(
                        "When a device sends you files, choose Verify and compare the icons on both sides. Devices that match are listed here."
                    ))),
                )],
            );
        }
        let rows = self.verified.iter().map(|device| {
            let fingerprint = device.fingerprint.clone();
            let forget =
                button(tr!("Forget verification")).on_press(move |app: &mut WindowsApp| {
                    app.send(transfer(TransferMessage::VerificationForgotten(
                        fingerprint.clone(),
                    )));
                });
            let start: String = device.fingerprint.chars().take(FINGERPRINT_SHOWN).collect();
            trailing_setting(
                device.alias.clone(),
                Some(Note::Hint(tr!(
                    "Fingerprint %1…",
                    verification_lines(&start).concat()
                ))),
                forget,
            )
            .key(&device.fingerprint)
        });
        described_group(
            tr!("Verified devices"),
            tr!(
                "You compared these devices yourself. When one of them sends you files, it is marked as verified."
            ),
            rows.collect(),
        )
    }
}
