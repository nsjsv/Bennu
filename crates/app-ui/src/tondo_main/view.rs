//! Tondo 画的主窗口。先接最小的一条路（上面是在哪个文件夹，下面是里面的条目，双击文件夹进去），验证状态机
//! 在 Tondo 外壳里跑得通；骨架按 design.md 的清单一块块补。

use file_core::FileKind;
use tondo_ui::{column, list, text, Element, TextSize, Tone};

use super::MainShell;
use crate::model::Message;

const ROW_HEIGHT: f32 = 28.0;

pub(super) fn main_window(shell: &MainShell) -> Element<MainShell> {
    let tab = shell.browser.tab();
    let location = match tab.location.directory() {
        Some(directory) => directory.display().to_string(),
        None => String::new(),
    };
    let entries = list(tab.entries.len(), ROW_HEIGHT, |shell: &MainShell, index| {
        let name = shell.browser.tab().entries[index]
            .name()
            .to_string_lossy()
            .into_owned();
        text(name).into()
    })
    .on_activate(|shell: &mut MainShell, index| {
        let entry = &shell.browser.tab().entries[index];
        if entry.kind() == FileKind::Directory {
            let path = entry.path().to_path_buf();
            shell.dispatch(Message::NavigateTo(path));
        }
    });
    column![
        text(location).size(TextSize::Heading).tone(Tone::Muted),
        entries
    ]
    .gap(8.0)
    .padding(16.0)
    .into()
}
