//! LocalSend 窗口：待发列表与窗口生命周期。
//!
//! Bennu 的拖放只在主窗口上收（Wayland、X11 两套底层都是单窗口），所以文件经
//! 侧栏"LocalSend"落点或窗口里的选择器进待发列表，再点设备发送；也可以切到"文字"
//! 标签发一段文字。待发列表、文字、"按 IP 添加"表单都在 [`LocalSendWindow`] 里，随窗口：
//! 关窗整个丢掉（还在测的大小跟着停），进行中的直推不受影响。

use bennu_localization::io_error_text;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::task::Task;
use bennu_ui_types::stream;
use futures::SinkExt;
use tokio_util::sync::CancellationToken;

use super::super::FileBrowser;
use super::{FavoriteAddressForm, Outgoing, TransferMessage};
use crate::directory_summary::{measure_directories, MeasureFailure, RecursiveTotalSize};
use crate::model::Message;

/// 开着的 LocalSend 窗口里的东西：没开就没有。
#[derive(Default)]
pub(crate) struct LocalSendWindow {
    pub(crate) staged: Vec<StagedItem>,
    /// 待发卡片停在"文件"还是"文字"标签。
    pub(crate) tab: StagedTab,
    /// 要发的文字：发完还在，可以接着发给别人。
    pub(crate) text: String,
    /// 展开着的"按 IP 添加"表单。
    pub(crate) address_form: Option<FavoriteAddressForm>,
}

/// 待发列表里的一项：路径 + 大小（文件夹递归算，后台进行）。丢掉它（移出列表、关窗口）就停掉还在测的大小。
pub(crate) struct StagedItem {
    pub(crate) path: PathBuf,
    pub(crate) size: StagedSize,
    measuring: CancellationToken,
}

impl Drop for StagedItem {
    fn drop(&mut self) {
        self.measuring.cancel();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StagedSize {
    Measuring,
    Measured(RecursiveTotalSize),
    Unreadable(String),
}

/// LocalSend 窗口本机卡片下面的两个标签：设备（待发 + 收藏 + 附近）与传输记录。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LocalSendPage {
    #[default]
    Devices,
    History,
}

/// 待发卡片的两个标签：发文件还是发文字。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum StagedTab {
    #[default]
    Files,
    Text,
}

/// 门户选择器选什么：文件与文件夹是两种选择对话框，不能混选。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChooserTarget {
    Files,
    Folders,
}

impl FileBrowser {
    /// 侧栏入口：打开或提到前面。
    pub(super) fn open_local_send_window(&mut self) -> Task<Message> {
        let command = self.prepare_auxiliary_window_open();
        match self.local_send {
            Some(_) => self.raise_tondo_window(crate::tondo_windows::SideWindow::LocalSend),
            None => self.local_send = Some(LocalSendWindow::default()),
        }
        command
    }

    pub(in crate::app) fn close_local_send_window(&mut self) {
        self.stop_link_receive();
        self.local_send = None;
        self.checked_devices
            .clear(super::DeviceListOwner::LocalSendWindow);
    }

    /// 进待发列表的唯一入口（侧栏落点、选择器）：已在列表里的不重复加；其余追加并后台测
    /// 大小，然后打开窗口。
    pub(in crate::app) fn stage_local_send_paths(&mut self, paths: Vec<PathBuf>) -> Task<Message> {
        let paths = self.sendable_paths(paths);
        let opened = self.open_local_send_window();
        let window = self.local_send.get_or_insert_with(LocalSendWindow::default);
        let mut known: HashSet<PathBuf> =
            window.staged.iter().map(|item| item.path.clone()).collect();
        let added: Vec<_> = paths
            .into_iter()
            .filter(|path| known.insert(path.clone()))
            .map(|path| (path, CancellationToken::new()))
            .collect();
        window
            .staged
            .extend(added.iter().map(|(path, measuring)| StagedItem {
                path: path.clone(),
                size: StagedSize::Measuring,
                measuring: measuring.clone(),
            }));
        Task::batch([opened, measure_staged(added)])
    }

    /// 拖进来的路径里能发的：压缩包里的虚拟路径发不了，跳过并提示一次。
    pub(super) fn sendable_paths(&mut self, paths: Vec<PathBuf>) -> Vec<PathBuf> {
        let mut membership = file_core::ArchiveMembership::default();
        let (inside_archive, sendable): (Vec<_>, Vec<_>) = paths
            .into_iter()
            .partition(|path| membership.is_inside(path));
        if !inside_archive.is_empty() {
            self.show_global_error(tr!(
                "Files inside an archive cannot be sent directly. Extract them first."
            ));
        }
        sendable
    }

    /// 按路径回填；已被移除的项找不到就丢弃。同一路径移除后又加入时，旧测量的
    /// 结果量的也是这个路径，照样可用。
    pub(super) fn accept_staged_sizes(&mut self, mut sizes: HashMap<PathBuf, StagedSize>) {
        if let Some(window) = &mut self.local_send {
            for item in &mut window.staged {
                if let Some(size) = sizes.remove(&item.path) {
                    item.size = size;
                }
            }
        }
    }

    pub(super) fn remove_staged_item(&mut self, path: &Path) {
        if let Some(window) = &mut self.local_send {
            window.staged.retain(|item| item.path != path);
        }
    }

    /// 这个窗口发什么只在这里定：看待发卡片停在哪个标签。发完待发列表与文字都保留，
    /// 可以接着发给别的设备。窗口没开时什么也不发。
    pub(super) fn local_send_outgoing(&self) -> Outgoing {
        match &self.local_send {
            Some(window) if window.tab == StagedTab::Text => Outgoing::Text(window.text.clone()),
            Some(window) => {
                Outgoing::Files(window.staged.iter().map(|item| item.path.clone()).collect())
            }
            None => Outgoing::Files(Vec::new()),
        }
    }

    pub(super) fn local_send_has_outgoing(&self) -> bool {
        self.local_send
            .as_ref()
            .is_some_and(|window| match window.tab {
                StagedTab::Files => !window.staged.is_empty(),
                StagedTab::Text => !window.text.trim().is_empty(),
            })
    }
}

/// 一起加进来的几个各多大：文件一趟看完一起报（一个报一次的话，几千个就把窗口重画几千遍），文件夹量完一个报一个。
fn measure_staged(added: Vec<(PathBuf, CancellationToken)>) -> Task<Message> {
    let measured = |sizes| Message::Transfer(TransferMessage::StagedSizesMeasured(sizes));
    Task::stream(stream::channel(4, async move |mut output| {
        let (files, folders) = tokio::task::spawn_blocking(move || staged_file_sizes(added))
            .await
            .expect("看大小不会崩");
        // 收的那头没了是窗口关了：不用再量。
        if output.send(measured(files)).await.is_err() {
            return;
        }
        for (path, measuring) in folders {
            if measuring.is_cancelled() {
                continue;
            }
            let size = staged_folder_size(&path, &measuring).await;
            if output
                .send(measured(HashMap::from([(path, size)])))
                .await
                .is_err()
            {
                return;
            }
        }
    }))
}

/// 文件（和看不了的）的大小；文件夹挑出来另外量。
fn staged_file_sizes(
    added: Vec<(PathBuf, CancellationToken)>,
) -> (
    HashMap<PathBuf, StagedSize>,
    Vec<(PathBuf, CancellationToken)>,
) {
    let mut files = HashMap::new();
    let mut folders = Vec::new();
    for (path, measuring) in added {
        let size = match std::fs::metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {
                folders.push((path, measuring));
                continue;
            }
            Ok(metadata) => StagedSize::Measured(RecursiveTotalSize {
                bytes: metadata.len(),
                complete: true,
            }),
            Err(error) => StagedSize::Unreadable(io_error_text(&error)),
        };
        files.insert(path, size);
    }
    (files, folders)
}

/// 与列表视图同一规则递归求和，读不全时标"≥"。
async fn staged_folder_size(folder: &Path, measuring: &CancellationToken) -> StagedSize {
    match measure_directories(&[folder.to_path_buf()], measuring, |_| {}).await {
        Ok(usage) => StagedSize::Measured(usage.into()),
        // 被取消的结果到达时该项已不在列表里，回填时会被丢弃。
        Err(MeasureFailure::Cancelled) => StagedSize::Measuring,
        Err(MeasureFailure::Unreadable(_, error)) => StagedSize::Unreadable(io_error_text(&error)),
    }
}

/// 门户选择器（同接收目录选择的 ashpd 用法），可多选；取消返回空。
pub(super) fn chooser_command(target: ChooserTarget) -> Task<Message> {
    Task::perform(choose_paths(target), |outcome| {
        Message::Transfer(TransferMessage::LocalSendPathsChosen(outcome))
    })
}

async fn choose_paths(target: ChooserTarget) -> Result<Vec<PathBuf>, String> {
    let title = match target {
        ChooserTarget::Files => tr!("Choose files to send"),
        ChooserTarget::Folders => tr!("Choose folders to send"),
    };
    let accept_label = tr!("Select");
    let request = ashpd::desktop::file_chooser::SelectedFiles::open_file()
        .title(title.as_str())
        .accept_label(accept_label.as_str())
        .modal(true)
        .directory(target == ChooserTarget::Folders)
        .multiple(true)
        .send()
        .await
        .map_err(|error| error.to_string())?;
    let selected = match request.response() {
        Ok(selected) => selected,
        Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => {
            return Ok(Vec::new())
        }
        Err(error) => return Err(error.to_string()),
    };
    selected
        .uris()
        .iter()
        .map(|uri| {
            uri.to_file_path()
                .map_err(|_| tr!("the selected item is not on this computer"))
        })
        .collect()
}

#[cfg(test)]
mod tests;
