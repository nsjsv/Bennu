//! LocalSend 窗口：待发列表与窗口生命周期。
//!
//! Bennu 的拖放只在主窗口上收（Wayland、X11 两套底层都是单窗口），所以文件经
//! 侧栏"LocalSend"落点或窗口里的选择器进待发列表，再点设备发送；也可以切到"文字"
//! 标签发一段文字。待发列表、文字、"按 IP 添加"表单都在 [`LocalSendWindow`] 里，随窗口：
//! 关窗整个丢掉（还在测的大小跟着停），进行中的直推不受影响。

use std::path::{Path, PathBuf};

use crate::task::Task;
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
        let mut commands = vec![self.open_local_send_window()];
        let window = self.local_send.get_or_insert_with(LocalSendWindow::default);
        for path in paths {
            if window.staged.iter().any(|item| item.path == path) {
                continue;
            }
            let measuring = CancellationToken::new();
            commands.push(measure_staged_size(path.clone(), measuring.clone()));
            window.staged.push(StagedItem {
                path,
                size: StagedSize::Measuring,
                measuring,
            });
        }
        Task::batch(commands)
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
    pub(super) fn accept_staged_size(&mut self, path: &Path, size: StagedSize) {
        if let Some(item) = self
            .local_send
            .iter_mut()
            .flat_map(|window| window.staged.iter_mut())
            .find(|item| item.path == path)
        {
            item.size = size;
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

/// 文件取元数据长度；文件夹与列表视图同一规则递归求和，读不全时标"≥"。
fn measure_staged_size(path: PathBuf, measuring: CancellationToken) -> Task<Message> {
    let measured_path = path.clone();
    Task::perform(staged_size(measured_path, measuring), move |size| {
        Message::Transfer(TransferMessage::StagedSizeMeasured { path, size })
    })
}

async fn staged_size(path: PathBuf, measuring: CancellationToken) -> StagedSize {
    let metadata = match tokio::fs::metadata(&path).await {
        Ok(metadata) => metadata,
        Err(error) => return StagedSize::Unreadable(error.to_string()),
    };
    if !metadata.is_dir() {
        return StagedSize::Measured(RecursiveTotalSize {
            bytes: metadata.len(),
            complete: true,
        });
    }
    match measure_directories(&[path], &measuring, |_| {}).await {
        Ok(usage) => StagedSize::Measured(usage.into()),
        // 被取消的结果到达时该项已不在列表里，回填时会被丢弃。
        Err(MeasureFailure::Cancelled) => StagedSize::Measuring,
        Err(MeasureFailure::Unreadable(_, error)) => StagedSize::Unreadable(error),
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
