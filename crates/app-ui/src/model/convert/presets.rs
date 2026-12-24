//! 自定义预设：把对话框里现在的选择起个名字存下，和内置的快捷设置排在一起。

use super::{
    AudioConvertOptions, ConvertState, ImageConvertOptions, MediaOptions, VideoConvertOptions,
};

/// 存预设时对话框里有哪几类，就带哪几类。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConvertPreset {
    pub(crate) name: String,
    pub(crate) image: Option<ImageConvertOptions>,
    pub(crate) video: Option<VideoConvertOptions>,
    pub(crate) audio: Option<AudioConvertOptions>,
}

/// 名字框是在给新预设起名，还是改第几个的名字。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PresetNaming {
    New,
    Rename(usize),
}

/// 快捷设置下面那一行现在是什么。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum PresetPanel {
    #[default]
    Idle,
    /// 点过的那个预设：可以改名、覆盖、删除。
    Chosen(usize),
    Naming {
        naming: PresetNaming,
        name: String,
    },
    /// 刚删掉的，能放回原处。
    Deleted {
        index: usize,
        preset: Box<ConvertPreset>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PresetEdit {
    Apply(usize),
    NameRequested(PresetNaming),
    NameTyped(String),
    NameConfirmed,
    NamingCanceled,
    Overwrite(usize),
    Delete(usize),
    UndoDelete,
}

/// 名字为什么还不能用。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PresetNameProblem {
    Empty,
    Taken,
}

impl ConvertState {
    pub(crate) fn preset_name_problem(
        &self,
        naming: PresetNaming,
        name: &str,
    ) -> Option<PresetNameProblem> {
        let name = name.trim();
        if name.is_empty() {
            return Some(PresetNameProblem::Empty);
        }
        let taken =
            self.presets.iter().enumerate().any(|(index, preset)| {
                preset.name == name && naming != PresetNaming::Rename(index)
            });
        taken.then_some(PresetNameProblem::Taken)
    }

    /// 现在的选择和这个预设一样（只比两边都有的类）。
    pub(crate) fn matches_preset(&self, index: usize) -> bool {
        let preset = &self.presets[index];
        let mut compared = false;
        let mut same = |current: bool| {
            compared = true;
            current
        };
        let image = match (&self.image, &preset.image) {
            (Some(section), Some(options)) => same(section.options.for_preset() == *options),
            _ => true,
        };
        let video = match (&self.video, &preset.video) {
            (Some(section), Some(options)) => same(section.options.for_preset() == *options),
            _ => true,
        };
        let audio = match (&self.audio, &preset.audio) {
            (Some(section), Some(options)) => same(section.options.for_preset() == *options),
            _ => true,
        };
        compared && image && video && audio
    }

    fn preset_of_current_choices(&self, name: String) -> ConvertPreset {
        ConvertPreset {
            name,
            image: self
                .image
                .as_ref()
                .map(|section| section.options.for_preset()),
            video: self
                .video
                .as_ref()
                .map(|section| section.options.for_preset()),
            audio: self
                .audio
                .as_ref()
                .map(|section| section.options.for_preset()),
        }
    }

    pub(super) fn apply_preset_edit(&mut self, edit: PresetEdit) {
        match edit {
            PresetEdit::Apply(index) => {
                self.apply_preset(index);
                self.preset_panel = PresetPanel::Chosen(index);
            }
            PresetEdit::NameRequested(naming) => {
                let name = match naming {
                    PresetNaming::New => String::new(),
                    PresetNaming::Rename(index) => self.presets[index].name.clone(),
                };
                self.preset_panel = PresetPanel::Naming { naming, name };
            }
            PresetEdit::NameTyped(typed) => {
                if let PresetPanel::Naming { name, .. } = &mut self.preset_panel {
                    *name = typed;
                }
            }
            PresetEdit::NameConfirmed => self.confirm_preset_name(),
            PresetEdit::NamingCanceled => {
                self.preset_panel = match self.preset_panel {
                    PresetPanel::Naming {
                        naming: PresetNaming::Rename(index),
                        ..
                    } => PresetPanel::Chosen(index),
                    PresetPanel::Naming {
                        naming: PresetNaming::New,
                        ..
                    }
                    | PresetPanel::Idle
                    | PresetPanel::Chosen(_)
                    | PresetPanel::Deleted { .. } => PresetPanel::Idle,
                };
            }
            PresetEdit::Overwrite(index) => {
                let name = self.presets[index].name.clone();
                self.presets[index] = self.preset_of_current_choices(name);
            }
            PresetEdit::Delete(index) => {
                let preset = self.presets.remove(index);
                self.preset_panel = PresetPanel::Deleted {
                    index,
                    preset: Box::new(preset),
                };
            }
            PresetEdit::UndoDelete => {
                if let PresetPanel::Deleted { index, preset } =
                    std::mem::take(&mut self.preset_panel)
                {
                    self.presets.insert(index, *preset);
                    self.preset_panel = PresetPanel::Chosen(index);
                }
            }
        }
    }

    fn confirm_preset_name(&mut self) {
        let PresetPanel::Naming { naming, name } = &self.preset_panel else {
            return;
        };
        let naming = *naming;
        // 回车不看按钮灰没灰，这里再问一次同一条规则。
        if self.preset_name_problem(naming, name).is_some() {
            return;
        }
        let name = name.trim().to_owned();
        let index = match naming {
            PresetNaming::New => {
                let preset = self.preset_of_current_choices(name);
                self.presets.push(preset);
                self.presets.len() - 1
            }
            PresetNaming::Rename(index) => {
                self.presets[index].name = name;
                index
            }
        };
        self.preset_panel = PresetPanel::Chosen(index);
    }

    /// 截取时间是眼前这个文件的，应用预设不动它。
    fn apply_preset(&mut self, index: usize) {
        let preset = self.presets[index].clone();
        if let (Some(section), Some(options)) = (&mut self.image, preset.image) {
            section.options = options;
        }
        if let (Some(section), Some(mut options)) = (&mut self.video, preset.video) {
            options.clip.trim_start_text =
                std::mem::take(&mut section.options.clip.trim_start_text);
            options.clip.trim_end_text = std::mem::take(&mut section.options.clip.trim_end_text);
            section.options = options;
        }
        if let (Some(section), Some(options)) = (&mut self.audio, preset.audio) {
            section.options.keep_trim_while_taking(options);
        }
        // 预设可能是在别的机器上存的：编不了的格式照常退掉。
        if let Some(encoders) = self.probed_encoders().cloned() {
            self.accept_encoder_probe(encoders);
        }
    }
}
