//! 属性窗口里的「样式」：改选中文件夹的颜色、小图标、封面。写在文件夹自己的扩展属性里
//! （`file_core::folder_style`）；主窗口里的条目靠文件夹监视器换上新样子，和标签一样。

use std::sync::Arc;

use bennu_localization::tr;
use file_core::{FolderStyleChangeReport, FolderStyleEdit};

use super::{current_file_properties_request, file_properties_request_matches};
use crate::app::FileBrowser;
use crate::model::{
    FilePropertiesKindDetails, FilePropertiesLoadState, FilePropertiesMessage,
    FilePropertiesPresentation, FilePropertiesRequest, Message,
};
use crate::task::Task;

impl FileBrowser {
    pub(super) fn edit_properties_folder_style(&mut self, edit: FolderStyleEdit) -> Task<Message> {
        let Some(properties) = self.properties.as_mut() else {
            return Task::none();
        };
        properties.folder_style_failure = None;
        let request = current_file_properties_request(properties);
        let targets = Arc::clone(request.targets.paths());
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    // 选中的可能有文件：样式只写在文件夹上。
                    let folders = targets.iter().filter(|path| path.is_dir());
                    let folders: Vec<_> = folders.cloned().collect();
                    file_core::change_folder_styles(&folders, &edit)
                })
                .await
                .unwrap_or_default()
            },
            move |report| {
                Message::FileProperties(FilePropertiesMessage::FolderStyleWritten(request, report))
            },
        )
    }

    pub(super) fn request_properties_folder_cover(&mut self) -> Task<Message> {
        Task::future(crate::commands::choose_picture(tr!("Choose a cover picture"))).then(
            |chosen| match chosen {
                Ok(Some(picture)) => Task::done(Message::FileProperties(
                    FilePropertiesMessage::FolderStyleEdited(FolderStyleEdit::Cover(Some(picture))),
                )),
                Ok(None) => Task::none(),
                Err(error) => {
                    tracing::warn!(target: "app_ui::properties", %error, "the picture chooser failed");
                    Task::none()
                }
            },
        )
    }

    pub(super) fn accept_properties_folder_style(
        &mut self,
        request: FilePropertiesRequest,
        report: FolderStyleChangeReport,
    ) -> Task<Message> {
        // 写已经写进去了：侧栏、路径栏照样换上，属性窗口换了目标也一样。
        self.folder_styles.remember(&report.changed);
        let Some(properties) = self.properties.as_mut() else {
            return Task::none();
        };
        if !file_properties_request_matches(properties, &request) {
            return Task::none();
        }
        if let Some((_, error)) = report.failed.first() {
            properties.folder_style_failure = Some(folder_style_error_text(error));
        }
        if let FilePropertiesLoadState::Loaded(FilePropertiesPresentation::Single(snapshot)) =
            &mut properties.load_state
        {
            if let (FilePropertiesKindDetails::Directory(_), Some((_, style))) =
                (&snapshot.details, report.changed.into_iter().next())
            {
                snapshot.folder_style = Ok(style);
            }
        }
        Task::none()
    }
}

pub(crate) fn folder_style_error_text(error: &file_core::AttributeAccessError) -> String {
    match error {
        file_core::AttributeAccessError::Unsupported => {
            tr!("This location can't store a folder style")
        }
        file_core::AttributeAccessError::PermissionDenied => {
            tr!("No permission to change this folder")
        }
        file_core::AttributeAccessError::TooLarge => {
            tr!("The file system has no room left for this folder's attributes")
        }
        file_core::AttributeAccessError::Missing => tr!("The item no longer exists"),
        file_core::AttributeAccessError::Other(detail) => detail.clone(),
    }
}
