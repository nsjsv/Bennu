use file_core::{BatchRenameItem, InvalidEntryName};
use std::fmt;
use std::path::PathBuf;

mod preview;
mod rule_options;
mod state;
mod transforms;
use preview::BatchRenameSource;
pub(crate) use preview::{BatchRenamePreview, BatchRenameSources};
pub(crate) use state::{BatchRenameState, ShownBatchRename};
pub(crate) use transforms::{fill_name_template, split_file_name};

#[cfg(test)]
mod name_validation_tests;
#[cfg(test)]
mod tests;

#[derive(Debug, Clone)]
pub(crate) enum BatchRenameMessage {
    OpenSelected,
    /// 后台读好了要改名的那些。
    Opened(Result<Box<BatchRenameState>, BatchRenameSourceNameError>),
    /// 后台照第几版算好的预览。
    PreviewReady(u64, BatchRenamePreview),
    /// 后台照应用时看到的写好的单子。
    Planned(Vec<BatchRenameItem>),
    AddRuleSelected(BatchRenameRuleKind),
    RuleSelected(u64),
    RuleEnabledToggled(u64),
    /// 拖着换顺序：第几条规则挪到了第几个。
    RuleReordered(usize, usize),
    RuleRemoved(u64),
    SortModeSelected(BatchRenameSortMode),
    TemplateChanged(u64, String),
    TemplateTokenSelected(u64, BatchRenameTemplateToken),
    ExtensionModeSelected(u64, BatchRenameExtensionMode),
    ExtensionReplacementChanged(u64, String),
    SequencePrefixChanged(u64, String),
    SequenceStartChanged(u64, String),
    SequenceStepChanged(u64, String),
    SequencePaddingChanged(u64, String),
    SequenceIncludeOriginalToggled(u64, bool),
    SequencePreserveExtensionToggled(u64, bool),
    ReplaceFindChanged(u64, String),
    ReplaceWithChanged(u64, String),
    ReplaceScopeSelected(u64, BatchRenameReplaceScope),
    ReplaceRangeStartChanged(u64, String),
    ReplaceRangeLengthChanged(u64, String),
    ReplaceIgnoreCaseToggled(u64, bool),
    InsertTextChanged(u64, String),
    InsertPositionChanged(u64, String),
    InsertModeSelected(u64, BatchRenameInsertMode),
    InsertAnchorChanged(u64, String),
    InsertIgnoreExtensionToggled(u64, bool),
    SliceStartChanged(u64, String),
    SliceLengthChanged(u64, String),
    SliceModeSelected(u64, BatchRenameSliceMode),
    SliceAnchorChanged(u64, String),
    CaseSelected(u64, BatchRenameCaseRule),
    RandomModeSelected(u64, BatchRenameRandomMode),
    RandomLengthChanged(u64, String),
    RandomAlphabetChanged(u64, String),
    RemoveTextChanged(u64, String),
    RemoveStartChanged(u64, String),
    RemoveLengthChanged(u64, String),
    RemoveModeSelected(u64, BatchRenameRemoveMode),
    RemoveClassToggled(u64, BatchRenameRemoveClass, bool),
    ListNamesChanged(u64, String),
    RegexPatternChanged(u64, String),
    RegexReplacementChanged(u64, String),
    /// 直接改看到的第几行的新名字。
    PreviewNameEditStarted(usize),
    PreviewNameChanged(String),
    PreviewNameEditCommitted,
    /// 预览里拖着换顺序：看到的第几行挪到了第几行。
    PreviewReordered(usize, usize),
    Apply,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchRenameRuleKind {
    Template,
    Replace,
    Insert,
    Slice,
    Remove,
    Case,
    Sequence,
    Random,
    Extension,
    Regex,
    List,
}

impl BatchRenameRuleKind {
    pub(crate) const ALL: [Self; 11] = [
        Self::Template,
        Self::Replace,
        Self::Insert,
        Self::Slice,
        Self::Remove,
        Self::Case,
        Self::Sequence,
        Self::Random,
        Self::Extension,
        Self::Regex,
        Self::List,
    ];

    pub(crate) fn label(self) -> String {
        match self {
            Self::Template => tr!("Template"),
            Self::Replace => tr!("Replace"),
            Self::Insert => tr!("Insert"),
            Self::Slice => tr!("Slice"),
            Self::Remove => tr!("Remove characters"),
            Self::Case => tr!("Letter case"),
            Self::Sequence => tr!("Numbering"),
            Self::Random => tr!("Random"),
            Self::Extension => tr!("Extension"),
            Self::Regex => tr!("Regex"),
            Self::List => tr!("List"),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct BatchRenameRule {
    pub(crate) id: u64,
    pub(crate) enabled: bool,
    pub(crate) params: BatchRenameRuleParams,
}

#[derive(Debug, Clone)]
pub(crate) enum BatchRenameRuleParams {
    Template(BatchRenameTemplateRule),
    Replace(BatchRenameReplaceRule),
    Insert(BatchRenameInsertRule),
    Slice(BatchRenameSliceRule),
    Remove(BatchRenameRemoveRule),
    Case(BatchRenameCaseRule),
    Sequence(BatchRenameSequenceRule),
    Random(BatchRenameRandomRule),
    Extension(BatchRenameExtensionRule),
    Regex(BatchRenameRegexRule),
    List(BatchRenameListRule),
}

impl BatchRenameRuleParams {
    pub(crate) fn kind(&self) -> BatchRenameRuleKind {
        match self {
            Self::Template(_) => BatchRenameRuleKind::Template,
            Self::Replace(_) => BatchRenameRuleKind::Replace,
            Self::Insert(_) => BatchRenameRuleKind::Insert,
            Self::Slice(_) => BatchRenameRuleKind::Slice,
            Self::Remove(_) => BatchRenameRuleKind::Remove,
            Self::Case(_) => BatchRenameRuleKind::Case,
            Self::Sequence(_) => BatchRenameRuleKind::Sequence,
            Self::Random(_) => BatchRenameRuleKind::Random,
            Self::Extension(_) => BatchRenameRuleKind::Extension,
            Self::Regex(_) => BatchRenameRuleKind::Regex,
            Self::List(_) => BatchRenameRuleKind::List,
        }
    }

    pub(crate) fn default_for(kind: BatchRenameRuleKind) -> Self {
        match kind {
            BatchRenameRuleKind::Template => Self::Template(BatchRenameTemplateRule::default()),
            BatchRenameRuleKind::Replace => Self::Replace(BatchRenameReplaceRule::default()),
            BatchRenameRuleKind::Insert => Self::Insert(BatchRenameInsertRule::default()),
            BatchRenameRuleKind::Slice => Self::Slice(BatchRenameSliceRule::default()),
            BatchRenameRuleKind::Remove => Self::Remove(BatchRenameRemoveRule::default()),
            BatchRenameRuleKind::Case => Self::Case(BatchRenameCaseRule::Unchanged),
            BatchRenameRuleKind::Sequence => Self::Sequence(BatchRenameSequenceRule::default()),
            BatchRenameRuleKind::Random => Self::Random(BatchRenameRandomRule::default()),
            BatchRenameRuleKind::Extension => Self::Extension(BatchRenameExtensionRule::default()),
            BatchRenameRuleKind::Regex => Self::Regex(BatchRenameRegexRule::default()),
            BatchRenameRuleKind::List => Self::List(BatchRenameListRule::default()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchRenameSourceNameError {
    pub(crate) path: PathBuf,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchRenameSortMode {
    SelectionOrder,
    NameAscending,
    NameDescending,
    NaturalAscending,
    ModifiedAscending,
    ModifiedDescending,
    Random,
    ExtensionAscending,
    ExtensionDescending,
    Reverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchRenameExtensionMode {
    Preserve,
    Remove,
    Replace,
    Lowercase,
    Uppercase,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchRenameSortRule {
    pub(crate) mode: BatchRenameSortMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchRenameSequenceRule {
    pub(crate) prefix: String,
    pub(crate) start_input: String,
    pub(crate) step_input: String,
    pub(crate) padding_input: String,
    pub(crate) include_original_stem: bool,
    pub(crate) preserve_extension: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchRenameExtensionRule {
    pub(crate) mode: BatchRenameExtensionMode,
    pub(crate) replacement: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchRenameReplaceRule {
    pub(crate) find: String,
    pub(crate) replacement: String,
    pub(crate) scope: BatchRenameReplaceScope,
    pub(crate) range_start_input: String,
    pub(crate) range_length_input: String,
    pub(crate) ignore_case: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchRenameReplaceScope {
    All,
    First,
    Last,
    Range,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchRenameInsertRule {
    pub(crate) text: String,
    pub(crate) position_input: String,
    pub(crate) mode: BatchRenameInsertMode,
    pub(crate) anchor: String,
    pub(crate) ignore_extension: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchRenameInsertMode {
    Before,
    After,
    Position,
    AfterAnchor,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchRenameSliceRule {
    pub(crate) start_input: String,
    pub(crate) length_input: String,
    pub(crate) mode: BatchRenameSliceMode,
    pub(crate) anchor: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchRenameSliceMode {
    Position,
    AfterAnchor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchRenameCaseRule {
    Unchanged,
    Lowercase,
    Uppercase,
    TitleCase,
    InvertCase,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchRenameRandomRule {
    pub(crate) mode: BatchRenameRandomMode,
    pub(crate) length_input: String,
    pub(crate) alphabet: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchRenameRandomMode {
    Off,
    ReplaceStem,
    Prefix,
    Suffix,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchRenameRemoveRule {
    pub(crate) text: String,
    pub(crate) start_input: String,
    pub(crate) length_input: String,
    pub(crate) mode: BatchRenameRemoveMode,
    pub(crate) classes: Vec<BatchRenameRemoveClass>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchRenameRemoveMode {
    TextAndRange,
    CharacterClasses,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchRenameRemoveClass {
    Lowercase,
    Uppercase,
    Digits,
    Symbols,
    Brackets,
    Whitespace,
    Hanzi,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchRenameListRule {
    pub(crate) names: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchRenameRegexRule {
    pub(crate) pattern: String,
    pub(crate) replacement: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchRenameTemplateRule {
    pub(crate) template: String,
    pub(crate) token_menu_open: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchRenameTemplateToken {
    CurrentName,
    CurrentStem,
    CurrentExtension,
    OriginalName,
    OriginalNameWithoutExtension,
    OriginalExtension,
    Number1,
    Number01,
    Number001,
    Random,
}

impl BatchRenameTemplateToken {
    pub(crate) const ALL: [Self; 10] = [
        Self::CurrentName,
        Self::CurrentStem,
        Self::CurrentExtension,
        Self::OriginalName,
        Self::OriginalNameWithoutExtension,
        Self::OriginalExtension,
        Self::Number1,
        Self::Number01,
        Self::Number001,
        Self::Random,
    ];

    fn label_in(self, language: crate::config::UiLanguage) -> String {
        let name = match self {
            Self::CurrentName => tr_in!(language, "Current name"),
            Self::CurrentStem => tr_in!(language, "Current name without extension"),
            Self::CurrentExtension => tr_in!(language, "Current extension"),
            Self::OriginalName => tr_in!(language, "Original name"),
            Self::OriginalNameWithoutExtension => tr_in!(language, "Name without extension"),
            Self::OriginalExtension => tr_in!(language, "Extension"),
            Self::Number1 => tr_in!(language, "Number 1,2,3"),
            Self::Number01 => tr_in!(language, "Number 01,02,03"),
            Self::Number001 => tr_in!(language, "Number 001,002,003"),
            Self::Random => tr_in!(language, "Random characters"),
        };
        format!("[{name}]")
    }

    pub(crate) fn engine_token(self) -> &'static str {
        match self {
            Self::CurrentName => "{name}",
            Self::CurrentStem => "{stem}",
            Self::CurrentExtension => "{ext}",
            Self::OriginalName => "{original}",
            Self::OriginalNameWithoutExtension => "{original_stem}",
            Self::OriginalExtension => ".{original_ext}",
            Self::Number1 => "{index}",
            Self::Number01 => "{n2}",
            Self::Number001 => "{n3}",
            Self::Random => "{random}",
        }
    }

    pub(crate) fn label(self) -> String {
        self.label_in(bennu_localization::current_language())
    }

    // 模板串按插入时的界面语言存储，渲染端必须同时识别中英两种标签
    pub(crate) fn localized_labels(self) -> [String; 2] {
        [
            self.label_in(crate::config::UiLanguage::English),
            self.label_in(crate::config::UiLanguage::Chinese),
        ]
    }
}

impl Default for BatchRenameTemplateRule {
    fn default() -> Self {
        Self {
            template: BatchRenameTemplateToken::OriginalName.label(),
            token_menu_open: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchRenamePreviewStatus {
    Ready,
    Unchanged,
    DuplicateTarget,
    ExistingTarget,
    /// 名字本身不能用（空、`.`/`..`、含 `/` 或 NUL），与执行端 `validate_entry_name` 同一判定。
    InvalidName(InvalidEntryName),
    RuleError,
}

impl fmt::Display for BatchRenameSourceNameError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            output,
            "Batch rename does not support non-UTF-8 file names: {:?}",
            self.path
        )
    }
}

impl BatchRenamePreviewStatus {
    pub(crate) fn label(self) -> String {
        match self {
            Self::Ready => tr!("Ready"),
            Self::Unchanged => tr!("Unchanged"),
            Self::InvalidName(reason) => super::invalid_entry_name_label(reason),
            Self::DuplicateTarget => tr!("Duplicate target"),
            Self::ExistingTarget => tr!("Already exists"),
            Self::RuleError => tr!("Rule error"),
        }
    }
}
