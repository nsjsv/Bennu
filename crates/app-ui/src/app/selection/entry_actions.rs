//! 复制路径。

use std::path::PathBuf;

use crate::task::Task;

use super::super::FileBrowser;
use super::write_clipboard_text;
use crate::model::Message;

impl FileBrowser {
    /// 「复制路径」:把选中路径按可见顺序拼成多行纯文本写入桌面剪贴板,
    /// 无 file:// 前缀,终端直接可粘。
    pub(in crate::app) fn copy_selected_path_text(&mut self) -> Task<Message> {
        let targets = self.operation_targets();
        if targets.is_empty() {
            return Task::none();
        }
        // 几万个拼成一篇字要好几帧。
        Task::future(async move { copied_paths_text(&targets.paths()) }).then(write_clipboard_text)
    }

    /// 动作里的"复制路径"也用这一条。
    pub(in crate::app) fn copy_paths_text(&mut self, paths: &[PathBuf]) -> Task<Message> {
        if paths.is_empty() {
            return Task::none();
        }
        write_clipboard_text(copied_paths_text(paths))
    }
}

/// 拼接规则独立成纯函数,便于锁定「可见顺序 + 多行 + 无前缀」的文本格式。
fn copied_paths_text(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.to_string_lossy())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_paths_join_in_visible_order_without_uri_prefix() {
        let paths = vec![PathBuf::from("/tmp/a b.txt"), PathBuf::from("/tmp/第二")];

        let text = copied_paths_text(&paths);

        assert_eq!(text, "/tmp/a b.txt\n/tmp/第二");
        assert!(!text.contains("file://"));
    }

    #[test]
    fn single_path_copies_without_trailing_newline() {
        let text = copied_paths_text(&[PathBuf::from("/tmp/report.pdf")]);

        assert_eq!(text, "/tmp/report.pdf");
    }
}
