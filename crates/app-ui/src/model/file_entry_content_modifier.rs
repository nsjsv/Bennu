use std::path::Path;

use super::PendingOperation;

pub(crate) const CUT_ENTRY_CONTENT_OPACITY: f32 = 0.55;
/// 被 `.gitignore` 忽略的条目比剪切的淡得轻：它一直在那儿，只是不重要。
const GIT_IGNORED_ENTRY_CONTENT_OPACITY: f32 = 0.65;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) enum FileEntryContentModifier {
    #[default]
    None,
    Cut,
    Copied,
    GitIgnored,
}

impl FileEntryContentModifier {
    pub(crate) fn opacity(self) -> f32 {
        match self {
            // 复制的源文件原地保留，不淡化，只挂角标。
            Self::None | Self::Copied => 1.0,
            Self::Cut => CUT_ENTRY_CONTENT_OPACITY,
            Self::GitIgnored => GIT_IGNORED_ENTRY_CONTENT_OPACITY,
        }
    }
}

impl PendingOperation {
    pub(crate) fn content_modifier_for_path(&self, path: &Path) -> FileEntryContentModifier {
        match self {
            Self::Copy(sources) if sources.paths.iter().any(|source| source.as_path() == path) => {
                FileEntryContentModifier::Copied
            }
            Self::Move(sources) if sources.paths.iter().any(|source| source.as_path() == path) => {
                FileEntryContentModifier::Cut
            }
            Self::Copy(_) | Self::Move(_) => FileEntryContentModifier::None,
        }
    }
}
