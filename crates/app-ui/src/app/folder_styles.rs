//! 不是目录条目的地方（侧栏收藏、路径栏）要的文件夹样式：按路径记着。看得见的这些文件夹在 update 出口
//! 统一点一遍，缺的在后台读（网络盘上的收藏读得慢也不卡界面）；自己改了样式时直接换上写进去的。别的
//! 程序改的要等重开才看得到：这几处不受文件夹监视器管。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use file_core::FolderStyle;

use super::FileBrowser;
use crate::model::{displayed_address_directory, BrowserLocation, Message};
use crate::task::Task;

#[derive(Debug, Default)]
pub(crate) struct FolderStyles {
    /// 读过的（没有样式的也记着，免得反复读）。
    known: HashMap<PathBuf, FolderStyle>,
    in_flight: HashSet<PathBuf>,
}

impl FolderStyles {
    /// 设了样式的才有。
    pub(crate) fn get(&self, folder: &Path) -> Option<&FolderStyle> {
        self.known.get(folder).filter(|style| !style.is_default())
    }

    /// 刚写进去的样式（属性窗口里改的）。
    pub(crate) fn remember(&mut self, written: &[(PathBuf, FolderStyle)]) {
        for (folder, style) in written {
            if self.known.contains_key(folder) {
                self.known.insert(folder.clone(), style.clone());
            }
        }
    }

    fn take_unknown(&mut self, folders: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
        let mut unknown = Vec::new();
        for folder in folders {
            if !self.known.contains_key(&folder) && self.in_flight.insert(folder.clone()) {
                unknown.push(folder);
            }
        }
        unknown
    }

    pub(super) fn accept(&mut self, read: Vec<(PathBuf, FolderStyle)>) {
        for (folder, style) in read {
            self.in_flight.remove(&folder);
            self.known.insert(folder, style);
        }
    }
}

impl FileBrowser {
    /// `update` 出口：收藏的文件夹、各窗格路径栏上的文件夹，没读过的后台读。读到有样式的才重画。
    pub(super) fn start_folder_style_reads(&mut self) -> Task<Message> {
        let favorites = self
            .sidebar_locations
            .iter()
            .filter(|location| location.kind.is_user_favorite())
            .map(|location| location.path.clone());
        let path_bars = self
            .pane_layout
            .visible_pane_ids()
            .into_iter()
            .filter_map(|pane_id| {
                let pane = self.pane_view(pane_id)?;
                let BrowserLocation::Directory(current) = pane.location else {
                    return None;
                };
                Some(
                    displayed_address_directory(
                        current,
                        pane.view_mode,
                        pane.deepest_open_column_directory,
                    )
                    .ancestors()
                    .map(Path::to_path_buf)
                    .collect::<Vec<_>>(),
                )
            })
            .flatten()
            .collect::<Vec<_>>();
        let unknown = self.folder_styles.take_unknown(favorites.chain(path_bars));
        if unknown.is_empty() {
            return Task::none();
        }
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    unknown
                        .into_iter()
                        .map(|folder| {
                            let style = file_core::read_folder_style(&folder).unwrap_or_default();
                            (folder, style)
                        })
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default()
            },
            Message::FolderStylesRead,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blue() -> FolderStyle {
        FolderStyle {
            color: Some(file_core::TagColor::Blue),
            ..FolderStyle::default()
        }
    }

    /// 每个文件夹只读一次：在读的不再要，读到没样式的也记着；自己写进去的直接换上。
    #[test]
    fn folders_are_read_once_and_own_writes_replace_what_was_read() {
        let mut styles = FolderStyles::default();
        let music = PathBuf::from("/home/me/Music");
        let work = PathBuf::from("/home/me/Work");

        assert_eq!(styles.take_unknown([music.clone(), work.clone()]).len(), 2);
        assert!(styles.take_unknown([music.clone()]).is_empty(), "already in flight");
        styles.accept(vec![(music.clone(), blue()), (work.clone(), FolderStyle::default())]);
        assert!(styles.take_unknown([music.clone(), work.clone()]).is_empty());
        assert_eq!(styles.get(&music), Some(&blue()));
        assert_eq!(styles.get(&work), None);

        styles.remember(&[(music.clone(), FolderStyle::default()), (work.clone(), blue())]);
        assert_eq!(styles.get(&music), None);
        assert_eq!(styles.get(&work), Some(&blue()));
    }
}
