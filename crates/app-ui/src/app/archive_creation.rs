use std::ffi::OsStr;
use std::fmt;
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::task::{Task, UiTask};
use file_core::{
    validate_entry_name, ArchiveCompressionLevel, ArchiveCreationRequest, ArchiveFormat,
    ArchivePassword, DirectoryEntry, ExternalTool, FileKind, InvalidEntryName,
};

use super::archive_password::ArchivePasswordDraft;
use super::FileBrowser;
use crate::commands::check_archive_target_command;
use crate::model::{outermost_paths, Message};
use crate::ui_request::ClipboardTarget;
use file_operations::QueuedFileOperation;

pub(crate) const ARCHIVE_FORMATS: [ArchiveFormat; 5] = [
    ArchiveFormat::Zip,
    ArchiveFormat::SevenZip,
    ArchiveFormat::TarGz,
    ArchiveFormat::TarXz,
    ArchiveFormat::TarZst,
];
pub(crate) const ARCHIVE_COMPRESSION_LEVELS: [ArchiveCompressionLevel; 4] = [
    ArchiveCompressionLevel::Store,
    ArchiveCompressionLevel::Fast,
    ArchiveCompressionLevel::Balanced,
    ArchiveCompressionLevel::Maximum,
];

/// 分卷的选法：不分、几档常用大小、自己填。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArchiveVolumeChoice {
    Whole,
    /// 每卷多少 MiB。
    Mebibytes(u64),
    Custom,
}

/// FAT32 上单个文件最大 4 GiB 减 1 字节，4096 MiB 一卷放不下，取 4095 MiB。
const FAT32_VOLUME_MEBIBYTES: u64 = 4095;
const MEBIBYTE: u64 = 1024 * 1024;

pub(crate) const ARCHIVE_VOLUME_CHOICES: [ArchiveVolumeChoice; 5] = [
    ArchiveVolumeChoice::Whole,
    ArchiveVolumeChoice::Mebibytes(100),
    ArchiveVolumeChoice::Mebibytes(1024),
    ArchiveVolumeChoice::Mebibytes(FAT32_VOLUME_MEBIBYTES),
    ArchiveVolumeChoice::Custom,
];

impl fmt::Display for ArchiveVolumeChoice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&match self {
            Self::Whole => tr!("No splitting"),
            Self::Mebibytes(FAT32_VOLUME_MEBIBYTES) => tr!("4 GB (FAT32)"),
            Self::Mebibytes(mebibytes) if mebibytes % 1024 == 0 => {
                format!("{} GB", mebibytes / 1024)
            }
            Self::Mebibytes(mebibytes) => format!("{mebibytes} MB"),
            Self::Custom => tr!("Custom size"),
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArchiveCreationState {
    sources: Arc<[PathBuf]>,
    target_directory: PathBuf,
    file_name: String,
    /// 打开时看一眼装了什么：zip、7z 要 7-Zip，tar.gz 系统自带。
    available_formats: Vec<ArchiveFormat>,
    format: ArchiveFormat,
    compression_level: ArchiveCompressionLevel,
    password: ArchivePasswordDraft,
    volume_choice: ArchiveVolumeChoice,
    /// 选「自定义」时填的每卷 MB 数。
    custom_volume: String,
    validation_error: Option<String>,
    checking_target: bool,
}

impl ArchiveCreationState {
    fn new(
        sources: Arc<[PathBuf]>,
        target_directory: PathBuf,
        single_source_kind: Option<FileKind>,
        available_formats: Vec<ArchiveFormat>,
    ) -> Self {
        let file_name = default_archive_name(&sources, single_source_kind);
        let format = available_formats[0];
        Self {
            sources,
            target_directory,
            file_name,
            available_formats,
            format,
            compression_level: ArchiveCompressionLevel::Balanced,
            password: ArchivePasswordDraft::new(String::new()),
            volume_choice: ArchiveVolumeChoice::Whole,
            custom_volume: String::new(),
            validation_error: None,
            checking_target: false,
        }
    }

    pub(crate) fn sources(&self) -> &[PathBuf] {
        &self.sources
    }

    pub(crate) fn target_directory(&self) -> &Path {
        &self.target_directory
    }

    pub(crate) fn file_name(&self) -> &str {
        &self.file_name
    }

    pub(crate) fn format(&self) -> ArchiveFormat {
        self.format
    }

    pub(crate) fn format_available(&self, format: ArchiveFormat) -> bool {
        self.available_formats.contains(&format)
    }

    pub(crate) fn compression_level(&self) -> ArchiveCompressionLevel {
        self.compression_level
    }

    pub(crate) fn password(&self) -> &ArchivePasswordDraft {
        &self.password
    }

    pub(crate) fn volume_choice(&self) -> ArchiveVolumeChoice {
        self.volume_choice
    }

    pub(crate) fn custom_volume(&self) -> &str {
        &self.custom_volume
    }

    pub(crate) fn volumes_supported(&self) -> bool {
        self.format.supports_volumes()
    }

    pub(crate) fn validation_error(&self) -> Option<&str> {
        self.validation_error.as_deref()
    }

    pub(crate) fn is_checking_target(&self) -> bool {
        self.checking_target
    }

    pub(crate) fn password_supported(&self) -> bool {
        self.format.supports_password()
    }

    pub(crate) fn can_submit(&self) -> bool {
        !self.checking_target && self.creation_request().is_ok()
    }

    /// 按现在填的建包请求；名字、密码不行，自定义的分卷大小不对时是要显示的原因。
    pub(crate) fn creation_request(&self) -> Result<ArchiveCreationRequest, String> {
        let name = self.file_name.trim();
        validate_entry_name(OsStr::new(name)).map_err(archive_name_error)?;
        Ok(ArchiveCreationRequest {
            sources: Arc::clone(&self.sources),
            target: self
                .target_directory
                .join(format!("{}.{}", name, self.format.extension())),
            format: self.format,
            compression_level: self.compression_level,
            password: self.archive_password()?,
            volume_size: self.volume_size()?,
        })
    }

    fn volume_size(&self) -> Result<Option<NonZeroU64>, String> {
        if !self.volumes_supported() {
            return Ok(None);
        }
        let mebibytes = match self.volume_choice {
            ArchiveVolumeChoice::Whole => return Ok(None),
            ArchiveVolumeChoice::Mebibytes(mebibytes) => mebibytes,
            ArchiveVolumeChoice::Custom => self
                .custom_volume
                .trim()
                .parse::<u64>()
                .ok()
                .filter(|mebibytes| *mebibytes > 0)
                .ok_or_else(|| tr!("Enter the size of each volume in MB."))?,
        };
        Ok(mebibytes.checked_mul(MEBIBYTE).and_then(NonZeroU64::new))
    }

    fn select_volume_choice(&mut self, choice: ArchiveVolumeChoice) {
        self.volume_choice = choice;
        self.validation_error = None;
        self.checking_target = false;
    }

    fn update_custom_volume(&mut self, mebibytes: String) {
        self.custom_volume = mebibytes;
        self.validation_error = None;
        self.checking_target = false;
    }

    fn update_name(&mut self, name: String) {
        self.file_name = name;
        self.validation_error = None;
        self.checking_target = false;
    }

    fn select_format(&mut self, format: ArchiveFormat) {
        if !self.format_available(format) {
            return;
        }
        self.format = format;
        if !self.password_supported() {
            self.password = ArchivePasswordDraft::new(String::new());
        }
        if !self.volumes_supported() {
            self.volume_choice = ArchiveVolumeChoice::Whole;
        }
        self.validation_error = None;
        self.checking_target = false;
    }

    fn select_compression_level(&mut self, compression_level: ArchiveCompressionLevel) {
        self.compression_level = compression_level;
        self.validation_error = None;
        self.checking_target = false;
    }

    fn update_password(&mut self, password: ArchivePasswordDraft) {
        if self.password_supported() {
            self.password = password;
            self.validation_error = None;
            self.checking_target = false;
        }
    }

    fn start_target_check(&mut self) {
        self.validation_error = None;
        self.checking_target = true;
    }

    fn stop_target_check_with_error(&mut self, error: String) {
        self.validation_error = Some(error);
        self.checking_target = false;
    }

    fn archive_password(&self) -> Result<Option<ArchivePassword>, String> {
        if !self.password_supported() {
            return Ok(None);
        }
        match self.password.to_archive_password() {
            Some(password) if !password.can_lock(self.format) => Err(tr!(
                "ZIP passwords can only use up to 99 English letters, digits and symbols. 7z takes any."
            )),
            password => Ok(password),
        }
    }
}

impl fmt::Debug for ArchiveCreationState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArchiveCreationState")
            .field("sources", &self.sources)
            .field("target_directory", &self.target_directory)
            .field("file_name", &self.file_name)
            .field("available_formats", &self.available_formats)
            .field("format", &self.format)
            .field("compression_level", &self.compression_level)
            .field("password", &self.password)
            .field("volume_choice", &self.volume_choice)
            .field("custom_volume", &self.custom_volume)
            .field("validation_error", &self.validation_error)
            .field("checking_target", &self.checking_target)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub(crate) enum ArchiveCreationMessage {
    OpenSelected,
    Opened(ArchiveCreationState),
    NameChanged(String),
    FormatSelected(ArchiveFormat),
    CompressionLevelSelected(ArchiveCompressionLevel),
    PasswordChanged(ArchivePasswordDraft),
    VolumeChoiceSelected(ArchiveVolumeChoice),
    CustomVolumeChanged(String),
    CopySevenZipInstallCommand,
    Submitted,
    TargetChecked {
        state: ArchiveCreationState,
        available: Result<bool, String>,
    },
}

impl FileBrowser {
    pub(super) fn handle_archive_creation_message(
        &mut self,
        message: ArchiveCreationMessage,
    ) -> Task<Message> {
        match message {
            ArchiveCreationMessage::OpenSelected => self.prepare_archive_creation(),
            ArchiveCreationMessage::Opened(state) => {
                self.open_archive_creation(state);
                Task::none()
            }
            ArchiveCreationMessage::NameChanged(name) => {
                if let Some(state) = &mut self.archive_creation {
                    state.update_name(name);
                }
                Task::none()
            }
            ArchiveCreationMessage::FormatSelected(format) => {
                if let Some(state) = &mut self.archive_creation {
                    state.select_format(format);
                }
                Task::none()
            }
            ArchiveCreationMessage::CompressionLevelSelected(compression_level) => {
                if let Some(state) = &mut self.archive_creation {
                    state.select_compression_level(compression_level);
                }
                Task::none()
            }
            ArchiveCreationMessage::PasswordChanged(password) => {
                if let Some(state) = &mut self.archive_creation {
                    state.update_password(password);
                }
                Task::none()
            }
            ArchiveCreationMessage::VolumeChoiceSelected(choice) => {
                if let Some(state) = &mut self.archive_creation {
                    state.select_volume_choice(choice);
                }
                Task::none()
            }
            ArchiveCreationMessage::CustomVolumeChanged(mebibytes) => {
                if let Some(state) = &mut self.archive_creation {
                    state.update_custom_volume(mebibytes);
                }
                Task::none()
            }
            ArchiveCreationMessage::CopySevenZipInstallCommand => {
                match ExternalTool::SevenZip.install_command() {
                    Some(command) => {
                        Task::write_clipboard(ClipboardTarget::Standard, command.to_owned())
                    }
                    None => Task::none(),
                }
            }
            ArchiveCreationMessage::Submitted => self.submit_archive_creation(),
            ArchiveCreationMessage::TargetChecked { state, available } => {
                self.accept_archive_creation_target_check(state, available)
            }
        }
    }

    /// 选中的可能有几万个，在后台挑出最外层的。
    fn prepare_archive_creation(&self) -> Task<Message> {
        let targets = self.operation_targets();
        let Some(current_directory) = self.tab().current_directory().map(Path::to_path_buf) else {
            return Task::none();
        };
        if targets.is_empty() {
            return Task::none();
        }
        Task::perform(
            async move {
                let sources = outermost_paths(targets.paths());
                let single_source_kind = match sources.as_slice() {
                    [source] => targets
                        .entries()
                        .find(|entry| entry.path() == source)
                        .map(DirectoryEntry::followed_kind),
                    _ => None,
                };
                let target_directory = archive_target_directory(&sources, &current_directory);
                ArchiveCreationState::new(
                    sources.into(),
                    target_directory,
                    single_source_kind,
                    available_archive_formats(),
                )
            },
            |state| Message::ArchiveCreation(ArchiveCreationMessage::Opened(state)),
        )
    }

    fn open_archive_creation(&mut self, state: ArchiveCreationState) {
        self.open_with = None;
        self.archive_extraction = None;
        self.shortcut_capture = None;
        self.operation_queue.close_panel();
        self.cancel_address_editing();
        self.archive_creation = Some(state);
    }

    fn submit_archive_creation(&mut self) -> Task<Message> {
        let Some(mut state) = self.archive_creation.take() else {
            return Task::none();
        };

        if state.is_checking_target() {
            self.archive_creation = Some(state);
            return Task::none();
        }

        // 分卷时看第一卷：其余几卷有没有由建包本身再查一遍。
        let target = match state.creation_request() {
            Ok(request) => request.first_file(),
            Err(error) => {
                state.stop_target_check_with_error(error);
                self.archive_creation = Some(state);
                return Task::none();
            }
        };

        state.start_target_check();
        let issued_state = state.clone();
        self.archive_creation = Some(state);
        check_archive_target_command(issued_state, target)
    }

    fn accept_archive_creation_target_check(
        &mut self,
        mut state: ArchiveCreationState,
        available: Result<bool, String>,
    ) -> Task<Message> {
        if self.archive_creation.as_ref() != Some(&state) {
            return Task::none();
        }

        match (available, state.creation_request()) {
            (Ok(true), Ok(request)) => {
                self.archive_creation = None;
                self.enqueue_file_operation(QueuedFileOperation::CreateArchive { request })
            }
            (Ok(true), Err(error)) => {
                state.stop_target_check_with_error(error);
                self.archive_creation = Some(state);
                Task::none()
            }
            (Ok(false), _) => {
                state.stop_target_check_with_error(tr!(
                    "That archive already exists. Choose another name."
                ));
                self.archive_creation = Some(state);
                Task::none()
            }
            (Err(error), _) => {
                state
                    .stop_target_check_with_error(tr!("Could not check archive target: %1", error));
                self.archive_creation = Some(state);
                Task::none()
            }
        }
    }
}

pub(crate) fn archive_format_label(format: ArchiveFormat) -> String {
    match format {
        ArchiveFormat::Zip => "zip",
        ArchiveFormat::SevenZip => "7z",
        ArchiveFormat::TarGz => "tar.gz",
        ArchiveFormat::TarXz => "tar.xz",
        ArchiveFormat::TarZst => "tar.zst",
    }
    .to_owned()
}

pub(crate) fn archive_compression_level_label(
    compression_level: ArchiveCompressionLevel,
) -> String {
    match compression_level {
        ArchiveCompressionLevel::Store => tr!("No compression"),
        ArchiveCompressionLevel::Fast => tr!("Fast"),
        ArchiveCompressionLevel::Balanced => tr!("Balanced"),
        ArchiveCompressionLevel::Maximum => tr!("Maximum"),
    }
}

/// 排在前面的是默认格式：装了 7-Zip 默认 zip，没装是 tar.gz。
fn available_archive_formats() -> Vec<ArchiveFormat> {
    ARCHIVE_FORMATS
        .into_iter()
        .filter(|format| {
            format
                .required_tool()
                .is_none_or(|tool| tool.locate().is_some())
        })
        .collect()
}

pub(in crate::app) fn archive_target_directory(sources: &[PathBuf], current_dir: &Path) -> PathBuf {
    sources
        .first()
        .and_then(|source| source.parent())
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| current_dir.to_path_buf())
}

pub(in crate::app) fn default_archive_name(
    sources: &[PathBuf],
    single_source_kind: Option<FileKind>,
) -> String {
    if let [source] = sources {
        if single_source_kind == Some(FileKind::File) {
            if let Some(stem) = source
                .file_stem()
                .and_then(|name| name.to_str())
                .filter(|name| !name.is_empty())
            {
                return stem.to_owned();
            }
        }
        source
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(default_archive_base_name)
    } else {
        default_archive_base_name()
    }
}

/// 多选或取不到名字时的默认名，跟界面语言（同副本、新建文件夹）。
fn default_archive_base_name() -> String {
    tr!("Archive")
}

/// 名字规则与重命名、新建一致（`validate_entry_name`）：Linux 上 `\` 是普通字符，
/// 不当作路径分隔符拒绝。校验的是用户输入的基名，所以 `.`、`..` 仍然被拒。
fn archive_name_error(reason: InvalidEntryName) -> String {
    match reason {
        InvalidEntryName::Empty => tr!("Enter an archive name."),
        InvalidEntryName::CurrentDirectory | InvalidEntryName::ParentDirectory => {
            tr!("\".\" and \"..\" cannot be used as names.")
        }
        InvalidEntryName::ContainsSlash => tr!("Archive name cannot contain path separators."),
        InvalidEntryName::ContainsNul => tr!("Names cannot contain NUL characters."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_named(name: &str) -> ArchiveCreationState {
        let mut state = ArchiveCreationState::new(
            [PathBuf::from("/docs/report.pdf")].into(),
            PathBuf::from("/docs"),
            Some(FileKind::File),
            ARCHIVE_FORMATS.to_vec(),
        );
        state.update_name(name.to_owned());
        state
    }

    fn target_of(state: &ArchiveCreationState) -> Result<PathBuf, String> {
        state.creation_request().map(|request| request.target)
    }

    #[test]
    fn archive_names_follow_the_shared_entry_name_rules() {
        assert_eq!(
            target_of(&state_named(r"Q1\Q2")),
            Ok(PathBuf::from(r"/docs/Q1\Q2.zip"))
        );
        for (name, error) in [
            ("  ", "Enter an archive name."),
            ("..", "\".\" and \"..\" cannot be used as names."),
            ("a/b", "Archive name cannot contain path separators."),
            ("a\0b", "Names cannot contain NUL characters."),
        ] {
            assert_eq!(
                target_of(&state_named(name)),
                Err(error.to_owned()),
                "{name:?}"
            );
        }
    }

    /// 7z 建不了中文密码的 zip：没点「创建」就说，换成 7z 格式就行。
    #[test]
    fn a_zip_password_that_cannot_work_is_told_before_creating() {
        let mut state = state_named("report");
        state.update_password(ArchivePasswordDraft::new("密码".to_owned()));
        assert!(!state.can_submit());
        assert!(state.creation_request().unwrap_err().contains("ZIP"));

        state.select_format(ArchiveFormat::SevenZip);
        assert!(state.creation_request().unwrap().password.is_some());
    }

    #[test]
    fn without_seven_zip_only_tar_gz_can_be_chosen() {
        let mut state = ArchiveCreationState::new(
            [PathBuf::from("/docs/report.pdf")].into(),
            PathBuf::from("/docs"),
            Some(FileKind::File),
            vec![ArchiveFormat::TarGz],
        );
        assert_eq!(state.format(), ArchiveFormat::TarGz);
        assert!(!state.format_available(ArchiveFormat::Zip));

        state.select_format(ArchiveFormat::Zip);
        assert_eq!(state.format(), ArchiveFormat::TarGz);
        assert_eq!(target_of(&state), Ok(PathBuf::from("/docs/report.tar.gz")));
    }

    /// 分卷：几档大小按 MiB 算，FAT32 那档放得进 U 盘；自定义要填正整数；换成 tar 就不分了。
    #[test]
    fn volume_choices_become_the_volume_size() {
        let mut state = state_named("report");
        state.select_volume_choice(ArchiveVolumeChoice::Mebibytes(FAT32_VOLUME_MEBIBYTES));
        let request = state.creation_request().unwrap();
        assert!(request.volume_size.unwrap().get() < 4 * 1024 * MEBIBYTE);
        assert_eq!(request.first_file(), PathBuf::from("/docs/report.zip.001"));

        state.select_volume_choice(ArchiveVolumeChoice::Custom);
        for bad in ["", "0", "1.5", "abc"] {
            state.update_custom_volume(bad.to_owned());
            assert!(state.creation_request().is_err(), "{bad:?}");
            assert!(!state.can_submit());
        }
        state.update_custom_volume(" 250 ".to_owned());
        assert_eq!(
            state
                .creation_request()
                .unwrap()
                .volume_size
                .map(NonZeroU64::get),
            Some(250 * MEBIBYTE)
        );

        state.select_format(ArchiveFormat::TarGz);
        assert_eq!(state.volume_choice(), ArchiveVolumeChoice::Whole);
        assert_eq!(state.creation_request().unwrap().volume_size, None);
    }

    #[test]
    fn single_file_default_archive_name_uses_file_stem() {
        let sources = [PathBuf::from("/home/yuanming/test/2291443ff6b5e0ea.png")];

        assert_eq!(
            default_archive_name(&sources, Some(FileKind::File)),
            "2291443ff6b5e0ea"
        );
    }

    #[test]
    fn single_directory_default_archive_name_keeps_directory_name() {
        let sources = [PathBuf::from("/home/yuanming/test/photos.v1")];

        assert_eq!(
            default_archive_name(&sources, Some(FileKind::Directory)),
            "photos.v1"
        );
    }
}
