//! 系统图标主题里代表一个条目的图标叫什么：文件按类型（照共享类型库和图标命名规范的叫法），文件夹按是不是
//! 用户的那几个。各主题叫法不一，一样东西给几个名字，先具体后笼统。

use bennu_theme::file_icons::FileIcon;
use file_core::mime::{MimeDatabase, TypeName};

const UNKNOWN_TYPE: &str = "application/octet-stream";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SystemIcon {
    File(TypeName),
    Folder(Option<UserFolder>),
    /// 展开着的。主题里没有专门画打开的下载、音乐这些，那几个照原样。
    OpenFolder,
}

/// 主目录和 XDG 用户目录。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UserFolder {
    Home,
    Desktop,
    Documents,
    Download,
    Music,
    Pictures,
    Videos,
    Templates,
    Public,
}

impl UserFolder {
    pub(crate) fn colored_icon(self) -> FileIcon {
        match self {
            Self::Home => FileIcon::FOLDER_HOME,
            Self::Desktop => FileIcon::FOLDER_DESKTOP,
            Self::Documents => FileIcon::FOLDER_DOCS,
            Self::Download => FileIcon::FOLDER_DOWNLOAD,
            Self::Music => FileIcon::FOLDER_AUDIO,
            Self::Pictures => FileIcon::FOLDER_IMAGES,
            Self::Videos => FileIcon::FOLDER_VIDEO,
            Self::Templates => FileIcon::FOLDER_TEMPLATE,
            Self::Public => FileIcon::FOLDER_PUBLIC,
        }
    }

    fn names(self) -> &'static [&'static str] {
        match self {
            Self::Home => &["user-home", "folder-home"],
            Self::Desktop => &["user-desktop", "folder-desktop"],
            Self::Documents => &["folder-documents", "folder-document"],
            Self::Download => &["folder-download", "folder-downloads"],
            Self::Music => &["folder-music", "folder-sound"],
            Self::Pictures => &["folder-pictures", "folder-images", "folder-image"],
            Self::Videos => &["folder-videos", "folder-video"],
            Self::Templates => &["folder-templates"],
            Self::Public => &["folder-publicshare", "folder-public"],
        }
    }
}

impl SystemIcon {
    /// 认不出类型的，和管道、设备这些。
    pub const UNKNOWN: Self = Self::File(TypeName::UNKNOWN);

    pub(crate) fn opened(self) -> Self {
        match self {
            Self::Folder(None) => Self::OpenFolder,
            other => other,
        }
    }

    /// 要查类型库，在后台问。
    pub fn names(self) -> Vec<String> {
        match self {
            Self::File(kind) => type_names(kind),
            Self::Folder(place) => {
                let own = place.map_or(&[][..], UserFolder::names);
                let any = &["folder", "inode-directory"];
                own.iter().chain(any).map(|name| (*name).into()).collect()
            }
            Self::OpenFolder => vec!["folder-open".into(), "folder".into()],
        }
    }
}

fn type_names(kind: TypeName) -> Vec<String> {
    let mime = kind.as_str().unwrap_or(UNKNOWN_TYPE);
    let media = mime.split('/').next().expect("切开至少有一段");
    let mut names = vec![mime.replace('/', "-")];
    let types = MimeDatabase::system();
    names.extend(types.generic_icon(mime).map(str::to_owned));
    names.push(format!("{media}-x-generic"));
    if mime == UNKNOWN_TYPE {
        names.extend(["unknown".into(), "text-x-generic".into()]);
    }
    names
}

#[cfg(test)]
mod tests {
    use file_core::type_family::type_by_name;

    use super::*;

    #[test]
    fn names_go_from_the_exact_type_to_its_general_kind() {
        let names = |name: &str| SystemIcon::File(type_by_name(name)).names();

        let photo = names("photo.png");
        assert_eq!(photo.first().map(String::as_str), Some("image-png"));
        assert_eq!(photo.last().map(String::as_str), Some("image-x-generic"));
        assert_eq!(
            names("no idea").first().map(String::as_str),
            Some("application-octet-stream")
        );
        assert!(names("no idea").contains(&"unknown".to_owned()));
    }

    #[test]
    fn every_folder_can_be_drawn_as_a_plain_one() {
        for icon in [
            SystemIcon::Folder(None),
            SystemIcon::Folder(Some(UserFolder::Download)),
            SystemIcon::OpenFolder,
        ] {
            assert!(icon.names().contains(&"folder".to_owned()), "{icon:?}");
        }
    }
}
