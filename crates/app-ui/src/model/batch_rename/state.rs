use file_core::BatchRenameItem;

use super::preview::{BatchRenameDraft, BatchRenamePreview, BatchRenameSources};
use super::{
    BatchRenameMessage, BatchRenamePreviewStatus, BatchRenameRule, BatchRenameRuleKind,
    BatchRenameRuleParams, BatchRenameSortMode,
};
use crate::model::next_content_revision;

/// 开着的批量改名框。预览在后台照 `draft` 算，算好之前看到的、能不能应用都还是上一份的。
#[derive(Debug, Clone)]
pub(crate) struct BatchRenameState {
    pub(crate) draft: BatchRenameDraft,
    next_rule_id: u64,
    pub(crate) selected_rule: Option<u64>,
    pub(crate) add_rule_menu_open: bool,
    /// 直接改着哪一个的新名字，框里现在的字。
    editing: Option<(u32, String)>,
    pub(crate) preview: BatchRenamePreview,
    /// `draft` 是第几版（全进程不重：关了再开的框收不到上一个框的预览），`preview` 是照哪一版算的。
    revision: u64,
    previewed: u64,
    /// 后台正照哪一版算着。同时只算一份，算好时又改过就再算一份。
    computing: Option<u64>,
    /// 点「应用」时预览还没跟上：等它好了再应用，不拿旧预览去改名。
    apply_when_ready: bool,
}

/// 预览上的一行。
pub(crate) struct ShownBatchRename<'a> {
    pub(crate) original_name: &'a str,
    pub(crate) target_name: &'a str,
    pub(crate) status: BatchRenamePreviewStatus,
    /// 正在直接改它的新名字：框里的字。
    pub(crate) editing: Option<&'a str>,
}

impl BatchRenameState {
    pub(crate) fn new(sources: BatchRenameSources) -> Self {
        let draft = BatchRenameDraft::new(sources);
        let revision = next_content_revision();
        let mut opened = Self {
            preview: draft.preview(),
            draft,
            next_rule_id: 1,
            selected_rule: None,
            add_rule_menu_open: false,
            editing: None,
            revision,
            previewed: revision,
            computing: None,
            apply_when_ready: false,
        };
        // 最常用的先放好，还没填时什么都不改：预览照旧是对的。
        opened.add_rule(BatchRenameRuleKind::Replace);
        opened
    }

    fn preview_is_current(&self) -> bool {
        self.previewed == self.revision
    }

    /// 预览要重算、又没在算：照现在的样子拿一份去后台算，算好交给 [`Self::accept_preview`]。
    pub(crate) fn start_preview(&mut self) -> Option<(u64, BatchRenameDraft)> {
        if self.preview_is_current() || self.computing.is_some() {
            return None;
        }
        self.computing = Some(self.revision);
        Some((self.revision, self.draft.clone()))
    }

    pub(crate) fn accept_preview(&mut self, revision: u64, preview: BatchRenamePreview) {
        if self.computing == Some(revision) {
            self.computing = None;
            self.previewed = revision;
            self.preview = preview;
        }
    }

    /// 点了「应用」。
    pub(crate) fn ask_to_apply(&mut self) {
        self.apply_when_ready = true;
    }

    /// 点过「应用」、预览也跟上了：能不能就照它改。有问题的留在框里改，改好了再点。
    pub(crate) fn ready_to_apply(&mut self) -> bool {
        if !self.apply_when_ready || !self.preview_is_current() {
            return false;
        }
        self.apply_when_ready = false;
        self.can_apply()
    }

    pub(crate) fn apply_update(&mut self, message: BatchRenameMessage) {
        self.revision = next_content_revision();
        // 点了「应用」又接着改：等看过新的样子再点。
        self.apply_when_ready = false;
        match message {
            BatchRenameMessage::AddRuleSelected(kind) => self.add_rule(kind),
            BatchRenameMessage::RuleSelected(id) => {
                self.add_rule_menu_open = false;
                self.selected_rule = Some(id);
            }
            BatchRenameMessage::RuleEnabledToggled(id) => {
                if let Some(rule) = self.rule_mut(id) {
                    rule.enabled = !rule.enabled;
                }
            }
            BatchRenameMessage::RuleReordered(from, to) => {
                let rule = self.draft.rules.remove(from);
                self.draft.rules.insert(to, rule);
            }
            BatchRenameMessage::RuleRemoved(id) => self.remove_rule(id),
            BatchRenameMessage::SortModeSelected(mode) => self.draft.sort.mode = mode,
            BatchRenameMessage::TemplateChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Template(params)) = self.rule_params_mut(id) {
                    params.template = value;
                }
            }
            BatchRenameMessage::TemplateTokenSelected(id, token) => {
                if let Some(BatchRenameRuleParams::Template(params)) = self.rule_params_mut(id) {
                    params.template.push_str(&token.label());
                    params.token_menu_open = false;
                }
            }
            BatchRenameMessage::ExtensionModeSelected(id, mode) => {
                if let Some(BatchRenameRuleParams::Extension(params)) = self.rule_params_mut(id) {
                    params.mode = mode;
                }
            }
            BatchRenameMessage::ExtensionReplacementChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Extension(params)) = self.rule_params_mut(id) {
                    params.replacement = value;
                }
            }
            BatchRenameMessage::SequencePrefixChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Sequence(params)) = self.rule_params_mut(id) {
                    params.prefix = value;
                }
            }
            BatchRenameMessage::SequenceStartChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Sequence(params)) = self.rule_params_mut(id) {
                    params.start_input = value;
                }
            }
            BatchRenameMessage::SequenceStepChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Sequence(params)) = self.rule_params_mut(id) {
                    params.step_input = value;
                }
            }
            BatchRenameMessage::SequencePaddingChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Sequence(params)) = self.rule_params_mut(id) {
                    params.padding_input = value;
                }
            }
            BatchRenameMessage::SequenceIncludeOriginalToggled(id, value) => {
                if let Some(BatchRenameRuleParams::Sequence(params)) = self.rule_params_mut(id) {
                    params.include_original_stem = value;
                }
            }
            BatchRenameMessage::SequencePreserveExtensionToggled(id, value) => {
                if let Some(BatchRenameRuleParams::Sequence(params)) = self.rule_params_mut(id) {
                    params.preserve_extension = value;
                }
            }
            BatchRenameMessage::ReplaceFindChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Replace(params)) = self.rule_params_mut(id) {
                    params.find = value;
                }
            }
            BatchRenameMessage::ReplaceWithChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Replace(params)) = self.rule_params_mut(id) {
                    params.replacement = value;
                }
            }
            BatchRenameMessage::ReplaceScopeSelected(id, value) => {
                if let Some(BatchRenameRuleParams::Replace(params)) = self.rule_params_mut(id) {
                    params.scope = value;
                }
            }
            BatchRenameMessage::ReplaceRangeStartChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Replace(params)) = self.rule_params_mut(id) {
                    params.range_start_input = value;
                }
            }
            BatchRenameMessage::ReplaceRangeLengthChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Replace(params)) = self.rule_params_mut(id) {
                    params.range_length_input = value;
                }
            }
            BatchRenameMessage::ReplaceIgnoreCaseToggled(id, value) => {
                if let Some(BatchRenameRuleParams::Replace(params)) = self.rule_params_mut(id) {
                    params.ignore_case = value;
                }
            }
            BatchRenameMessage::InsertTextChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Insert(params)) = self.rule_params_mut(id) {
                    params.text = value;
                }
            }
            BatchRenameMessage::InsertPositionChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Insert(params)) = self.rule_params_mut(id) {
                    params.position_input = value;
                }
            }
            BatchRenameMessage::InsertModeSelected(id, value) => {
                if let Some(BatchRenameRuleParams::Insert(params)) = self.rule_params_mut(id) {
                    params.mode = value;
                }
            }
            BatchRenameMessage::InsertAnchorChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Insert(params)) = self.rule_params_mut(id) {
                    params.anchor = value;
                }
            }
            BatchRenameMessage::InsertIgnoreExtensionToggled(id, value) => {
                if let Some(BatchRenameRuleParams::Insert(params)) = self.rule_params_mut(id) {
                    params.ignore_extension = value;
                }
            }
            BatchRenameMessage::SliceStartChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Slice(params)) = self.rule_params_mut(id) {
                    params.start_input = value;
                }
            }
            BatchRenameMessage::SliceLengthChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Slice(params)) = self.rule_params_mut(id) {
                    params.length_input = value;
                }
            }
            BatchRenameMessage::SliceModeSelected(id, value) => {
                if let Some(BatchRenameRuleParams::Slice(params)) = self.rule_params_mut(id) {
                    params.mode = value;
                }
            }
            BatchRenameMessage::SliceAnchorChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Slice(params)) = self.rule_params_mut(id) {
                    params.anchor = value;
                }
            }
            BatchRenameMessage::CaseSelected(id, value) => {
                if let Some(BatchRenameRuleParams::Case(params)) = self.rule_params_mut(id) {
                    *params = value;
                }
            }
            BatchRenameMessage::RandomModeSelected(id, value) => {
                if let Some(BatchRenameRuleParams::Random(params)) = self.rule_params_mut(id) {
                    params.mode = value;
                }
            }
            BatchRenameMessage::RandomLengthChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Random(params)) = self.rule_params_mut(id) {
                    params.length_input = value;
                }
            }
            BatchRenameMessage::RandomAlphabetChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Random(params)) = self.rule_params_mut(id) {
                    params.alphabet = value;
                }
            }
            BatchRenameMessage::RemoveTextChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Remove(params)) = self.rule_params_mut(id) {
                    params.text = value;
                }
            }
            BatchRenameMessage::RemoveStartChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Remove(params)) = self.rule_params_mut(id) {
                    params.start_input = value;
                }
            }
            BatchRenameMessage::RemoveLengthChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Remove(params)) = self.rule_params_mut(id) {
                    params.length_input = value;
                }
            }
            BatchRenameMessage::RemoveModeSelected(id, value) => {
                if let Some(BatchRenameRuleParams::Remove(params)) = self.rule_params_mut(id) {
                    params.mode = value;
                }
            }
            BatchRenameMessage::RemoveClassToggled(id, class, enabled) => {
                if let Some(BatchRenameRuleParams::Remove(params)) = self.rule_params_mut(id) {
                    if enabled {
                        if !params.classes.contains(&class) {
                            params.classes.push(class);
                        }
                    } else {
                        params.classes.retain(|candidate| *candidate != class);
                    }
                }
            }
            BatchRenameMessage::ListNamesChanged(id, value) => {
                if let Some(BatchRenameRuleParams::List(params)) = self.rule_params_mut(id) {
                    params.names = value;
                }
            }
            BatchRenameMessage::RegexPatternChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Regex(params)) = self.rule_params_mut(id) {
                    params.pattern = value;
                }
            }
            BatchRenameMessage::RegexReplacementChanged(id, value) => {
                if let Some(BatchRenameRuleParams::Regex(params)) = self.rule_params_mut(id) {
                    params.replacement = value;
                }
            }
            BatchRenameMessage::PreviewNameEditStarted(row) => {
                let row = &self.preview.rows[row];
                self.editing = Some((row.item, row.target_name.clone()));
            }
            BatchRenameMessage::PreviewNameChanged(name) => {
                if let Some((item, input)) = &mut self.editing {
                    self.draft.names_by_hand.insert(*item, name.clone());
                    *input = name;
                }
            }
            BatchRenameMessage::PreviewNameEditCommitted => self.editing = None,
            BatchRenameMessage::PreviewReordered(from, to) => self.reorder_preview(from, to),
            BatchRenameMessage::OpenSelected
            | BatchRenameMessage::Opened(_)
            | BatchRenameMessage::PreviewReady(..)
            | BatchRenameMessage::Planned(_)
            | BatchRenameMessage::Apply
            | BatchRenameMessage::Cancel => {}
        }
    }

    fn add_rule(&mut self, kind: BatchRenameRuleKind) {
        let id = self.next_rule_id;
        self.next_rule_id += 1;
        self.draft.rules.push(BatchRenameRule {
            id,
            enabled: true,
            params: BatchRenameRuleParams::default_for(kind),
        });
        self.selected_rule = Some(id);
        self.add_rule_menu_open = false;
    }

    fn remove_rule(&mut self, id: u64) {
        self.draft.rules.retain(|rule| rule.id != id);
        if self.selected_rule == Some(id) {
            self.selected_rule = self.draft.rules.last().map(|rule| rule.id);
        }
    }

    pub(crate) fn selected_rule(&self) -> Option<&BatchRenameRule> {
        self.draft
            .rules
            .iter()
            .find(|rule| Some(rule.id) == self.selected_rule)
    }

    fn rule_mut(&mut self, id: u64) -> Option<&mut BatchRenameRule> {
        self.draft.rules.iter_mut().find(|rule| rule.id == id)
    }

    fn rule_params_mut(&mut self, id: u64) -> Option<&mut BatchRenameRuleParams> {
        self.rule_mut(id).map(|rule| &mut rule.params)
    }

    pub(crate) fn shown(&self, row: usize) -> ShownBatchRename<'_> {
        let row = &self.preview.rows[row];
        ShownBatchRename {
            original_name: self.draft.original_name(row.item),
            target_name: &row.target_name,
            status: row.status,
            editing: self
                .editing
                .as_ref()
                .and_then(|(item, input)| (*item == row.item).then_some(input.as_str())),
        }
    }

    /// 这条规则写错了时错在哪儿。
    pub(crate) fn rule_trouble(&self, rule: u64) -> Option<&str> {
        let mut troubles = self.preview.troubles.iter();
        let trouble = troubles.find(|(id, _)| *id == rule);
        trouble.map(|(_, words)| words.as_str())
    }

    pub(crate) fn can_apply(&self) -> bool {
        self.preview.applicable
    }

    /// 照看到的改：每一个从哪里到哪里。
    pub(crate) fn into_plan(self) -> Vec<BatchRenameItem> {
        self.draft.plan(self.preview)
    }

    /// 预览按看到的顺序挪一行：当场就挪，之后照这个顺序（选择顺序）编号。
    fn reorder_preview(&mut self, from: usize, to: usize) {
        let row = self.preview.rows.remove(from);
        self.preview.rows.insert(to, row);
        self.draft.order = self.preview.rows.iter().map(|row| row.item).collect();
        self.draft.sort.mode = BatchRenameSortMode::SelectionOrder;
    }
}
