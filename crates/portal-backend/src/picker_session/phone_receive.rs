//! 从手机接收：选文件的窗口里点侧栏「从手机接收」，文件区上面出一个二维码；手机扫码打开网页、选文件发
//! 过来，不用装应用（主程序「通过链接接收」同一个服务）；Bennu 开着时用 LocalSend 应用发给它也行。
//! 收到的放进主程序 LocalSend 的接收目录，收完进到那里选中它们。一次一批：收完、关掉、关窗都停服务。服务在 main 层（`phone_receive_task`），会话
//! 只记到了哪一步。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bennu_localization::tr;

use super::navigation::PendingLanding;
use super::{PickerSession, SessionEffect};
use crate::picker_request::PickerKind;

/// 到了哪一步。
#[derive(Debug, Clone)]
pub(crate) enum PhoneReceive {
    Starting,
    /// 等手机扫码：每个局域网地址一条链接，`shown` 是二维码用的那条。Bennu 开着时手机也能用
    /// LocalSend 应用发给它，`local_send_name` 是它在 LocalSend 里的名字。
    Waiting {
        urls: Vec<String>,
        shown: usize,
        qr: tondo::Image,
        local_send_name: Option<String>,
    },
    /// 手机在发：各文件的大小和收到了多少（键是文件编号）。
    Receiving {
        sizes: HashMap<String, u64>,
        received: HashMap<String, u64>,
    },
    Failed(String),
    /// 10 分钟没人扫：服务已停。
    TimedOut,
}

impl PhoneReceive {
    /// 收到的字节、一共的字节。
    pub(crate) fn progress(&self) -> Option<(u64, u64)> {
        let Self::Receiving { sizes, received } = self else {
            return None;
        };
        Some((received.values().sum(), sizes.values().sum()))
    }
}

/// 从手机接收的消息：侧栏点了、关掉、换地址、服务的进展。
#[derive(Debug, Clone)]
pub(crate) enum PhoneReceiveMessage {
    Requested,
    Closed,
    AddressSwitched,
    Updated(PhoneReceiveUpdate),
}

/// main 层送回来的进展。
#[derive(Debug, Clone)]
pub(crate) enum PhoneReceiveUpdate {
    Started {
        urls: Vec<String>,
        local_send_name: Option<String>,
    },
    Failed(String),
    /// 手机开始发：各文件的编号和大小。
    Sending {
        files: Vec<(String, u64)>,
    },
    Progress {
        file_id: String,
        received: u64,
    },
    /// 这一批完了：存下来的文件（都在接收目录里），没收到的有几个。
    Finished {
        saved: Vec<PathBuf>,
        missing: usize,
    },
    TimedOut,
}

fn qr_picture(url: &str) -> tondo::Image {
    let image = local_send::qr_image(url);
    tondo::Image::from_rgba(image.edge, image.edge, image.rgba).expect("二维码的像素按边长给")
}

impl PickerSession {
    pub(crate) fn phone_receive(&self) -> Option<&PhoneReceive> {
        self.phone_receive.as_ref()
    }

    /// 侧栏要不要放「从手机接收」：只在选文件的窗口里（保存、选文件夹用不上手机发来的文件）。
    pub(crate) fn offers_phone_receive(&self) -> bool {
        matches!(
            self.kind,
            PickerKind::OpenFile {
                directory: false,
                ..
            }
        )
    }

    pub(super) fn phone_receive_message(&mut self, message: PhoneReceiveMessage) -> SessionEffect {
        match message {
            PhoneReceiveMessage::Requested => self.phone_receive_requested(),
            PhoneReceiveMessage::Closed => self.phone_receive_closed(),
            PhoneReceiveMessage::AddressSwitched => {
                self.phone_receive_address_switched();
                SessionEffect::None
            }
            PhoneReceiveMessage::Updated(update) => self.phone_receive_updated(update),
        }
    }

    /// 侧栏点了：已经在等、在收就不重开；失败、超时之后再点是新的一次。
    fn phone_receive_requested(&mut self) -> SessionEffect {
        if matches!(
            self.phone_receive,
            Some(
                PhoneReceive::Starting
                    | PhoneReceive::Waiting { .. }
                    | PhoneReceive::Receiving { .. }
            )
        ) {
            return SessionEffect::None;
        }
        self.phone_receive = Some(PhoneReceive::Starting);
        SessionEffect::StartPhoneReceive
    }

    /// 关掉：服务停下（手机上正在发的照样收完，留在接收目录里）。
    fn phone_receive_closed(&mut self) -> SessionEffect {
        self.phone_receive = None;
        SessionEffect::StopPhoneReceive
    }

    /// 电脑有好几个局域网地址时换一条出码（手机连的网不一定是第一条）。
    fn phone_receive_address_switched(&mut self) {
        if let Some(PhoneReceive::Waiting {
            urls, shown, qr, ..
        }) = &mut self.phone_receive
        {
            *shown = (*shown + 1) % urls.len();
            *qr = qr_picture(&urls[*shown]);
        }
    }

    /// 关掉以后服务还会把收尾的事件送来：不理。
    fn phone_receive_updated(&mut self, update: PhoneReceiveUpdate) -> SessionEffect {
        let Some(phase) = &mut self.phone_receive else {
            return SessionEffect::None;
        };
        match update {
            PhoneReceiveUpdate::Started {
                urls,
                local_send_name,
            } => match urls.first() {
                Some(url) => {
                    let qr = qr_picture(url);
                    *phase = PhoneReceive::Waiting {
                        urls,
                        shown: 0,
                        qr,
                        local_send_name,
                    };
                }
                None => *phase = PhoneReceive::Failed(tr!("This computer has no network address")),
            },
            PhoneReceiveUpdate::Failed(reason) => *phase = PhoneReceive::Failed(reason),
            PhoneReceiveUpdate::TimedOut => *phase = PhoneReceive::TimedOut,
            PhoneReceiveUpdate::Sending { files } => {
                *phase = PhoneReceive::Receiving {
                    sizes: files.into_iter().collect(),
                    received: HashMap::new(),
                }
            }
            PhoneReceiveUpdate::Progress { file_id, received } => {
                if let PhoneReceive::Receiving {
                    received: progress, ..
                } = phase
                {
                    progress.insert(file_id, received);
                }
            }
            PhoneReceiveUpdate::Finished { saved, missing } => {
                self.phone_receive = None;
                if missing > 0 {
                    self.sidebar.notice =
                        Some(tr!("%1 files from the phone did not arrive", missing));
                }
                return self.select_received(saved);
            }
        }
        SessionEffect::None
    }

    /// 收到的文件都在接收目录里：正看着它就重读再选中，不然进去选中。不能多选时只选第一个。
    fn select_received(&mut self, mut saved: Vec<PathBuf>) -> SessionEffect {
        let Some(folder) = saved
            .first()
            .and_then(|path| path.parent())
            .map(Path::to_path_buf)
        else {
            return SessionEffect::None;
        };
        if !self.selects_many() {
            saved.truncate(1);
        }
        if self.current_directory() == Some(folder.as_path()) {
            return self.reread_after_change(saved);
        }
        self.land_in(folder, PendingLanding::Select(saved))
    }
}
