//! 条目上的标记：名字后面的 git 标记（文件一个字母、文件夹一个点），还没粘贴的剪切、复制在图标左下角的角标，剪切的、
//! 被 `.gitignore` 忽略的整条画淡。

use bennu_theme::entry_badges::EntryBadge;
use file_core::git_status::GitTone;
use file_core::{DirectoryEntry, TagColor};
use tondo::FontWeight;
use tondo_ui::{faded, swap, text, Align, Element, TextSize, TextSizes};

use super::MainShell;
use crate::app::git_status::GitMark;
use crate::model::FileEntryContentModifier;

/// git 标记占的宽（字号的几倍）：一个字宽，字母宽窄不同时后面的标签圆点也对得齐。
const GIT_MARK_WIDTH: f32 = 14.0 / 13.5;

/// 轻重用标签的同一套颜色：冲突红、没暂存橙、没跟踪蓝、全暂存绿，深浅主题都看得清。
fn tone_color(tone: GitTone) -> TagColor {
    match tone {
        GitTone::Conflict => TagColor::Red,
        GitTone::Unstaged => TagColor::Orange,
        GitTone::Untracked => TagColor::Blue,
        GitTone::Staged => TagColor::Green,
    }
}

/// 名字后面的 git 标记，和名字一样大、加粗。不在仓库里、没改动的没有。
pub(super) fn git_mark(
    shell: &MainShell,
    entry: &DirectoryEntry,
    size: TextSize,
) -> Option<Element<MainShell>> {
    let (label, tone) = match shell.browser.git_mark(entry)? {
        GitMark::Letter(letter, tone) => (letter, tone),
        GitMark::Folder(tone) => ("•", tone),
    };
    let color = bennu_tondo::entry_looks::tag_color(tone_color(tone), shell.browser.is_dark());
    Some(
        text(label)
            .size(size)
            .weight(FontWeight::Bold)
            .color(color)
            .align(Align::Center)
            .width(GIT_MARK_WIDTH * TextSizes::default().of(size))
            .into(),
    )
}

/// 图标叠上还没粘贴的剪切、复制的角标（左下角）；角标淡进来、淡掉。
pub(super) fn with_pending_badge(
    shell: &MainShell,
    icon: Element<MainShell>,
    entry: &DirectoryEntry,
    side: f32,
) -> Element<MainShell> {
    let badge = pending_badge(shell, entry);
    let icon = match badge {
        Some(badge) => shell.pictures.with_badge(icon, badge, side),
        None => icon,
    };
    swap(icon.key(badge)).into()
}

pub(super) fn pending_badge(shell: &MainShell, entry: &DirectoryEntry) -> Option<EntryBadge> {
    match shell.browser.file_entry_content_modifier(entry.path()) {
        FileEntryContentModifier::Cut => Some(EntryBadge::Cut),
        FileEntryContentModifier::Copied => Some(EntryBadge::Copied),
        FileEntryContentModifier::None | FileEntryContentModifier::GitIgnored => None,
    }
}

/// 剪切了还没粘贴的、被 `.gitignore` 忽略的整条画淡（图标和名字一起）。
pub(super) fn faded_entry(
    shell: &MainShell,
    entry: &DirectoryEntry,
    content: Element<MainShell>,
) -> Element<MainShell> {
    let opacity = shell
        .browser
        .file_entry_content_modifier(entry.path())
        .opacity();
    faded(content, opacity).into()
}

#[cfg(test)]
mod tests {
    use super::{FontWeight, TextSize, TextSizes, GIT_MARK_WIDTH};

    /// 分栏放大以后字跟着大，格子也要跟着宽，不然字母放不下，成了省略号。
    #[test]
    fn every_git_letter_fits_its_place_at_every_size() {
        let mut shaping = tondo::TextSystem::new();
        let sizes = TextSizes::default();
        for size in [
            TextSize::Caption,
            TextSize::Body,
            TextSize::Heading,
            TextSize::Title,
            TextSize::Headline,
            TextSize::Display,
        ] {
            let size = sizes.of(size);
            for letter in ["A", "M", "R", "D", "C", "U"] {
                let width = shaping.line(letter, size, FontWeight::Bold).width();
                assert!(width <= GIT_MARK_WIDTH * size, "{letter} 在 {size} 号");
            }
        }
    }
}
