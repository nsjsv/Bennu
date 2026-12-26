//! 「编辑启动器」读文件、存文件、找图标，都在后台线程上。

use std::io::{self, Read};
use std::path::{Path, PathBuf};

use desktop_linux::{
    application_icon_file, icon_theme_name, launcher_destination, ApplicationIcon, Launcher,
    LauncherFileError,
};
use file_core::whole_file::replace_whole_file;

use super::open_with::icon_image;
use crate::app::launcher_editing::{LauncherEditing, LauncherMessage};
use crate::model::Message;
use crate::task::Task;

/// 启动器都是几 KB 的小文件；比这还大的不是启动器，不往内存里读。
const MAX_LAUNCHER_BYTES: u64 = 1024 * 1024;
/// 框里的图标显示 48，留够 2 倍屏。
const ICON_PIXELS: u16 = 96;

pub(crate) async fn read_launcher(path: PathBuf) -> Result<LauncherEditing, String> {
    in_background(move || {
        let saves_to = launcher_destination(&path);
        let text = launcher_text(&path, &saves_to)?;
        let launcher = Launcher::read(&text, locale()).map_err(|error| malformed(&path, &error))?;
        Ok(LauncherEditing::new(path, saves_to, launcher))
    })
    .await
}

/// 重新读一遍现在的内容再改：框开着的这段时间别的程序改过的别的项还在。
pub(crate) async fn save_launcher(
    path: PathBuf,
    saves_to: PathBuf,
    before: Launcher,
    after: Launcher,
) -> Result<(), String> {
    in_background(move || {
        let text = launcher_text(&path, &saves_to)?;
        let text = after
            .write_changes(&before, &text, locale())
            .map_err(|error| malformed(&path, &error))?;
        let folder = saves_to.parent().expect("要存的是一个文件的完整路径");
        std::fs::create_dir_all(folder).map_err(|error| about(folder, &error))?;
        replace_whole_file(&saves_to, &text).map_err(|error| about(&saves_to, &error))
    })
    .await
}

/// 找得到、解得了的才有图。
pub(crate) fn launcher_icon_command(icon: String) -> Task<Message> {
    let named = named_icon(&icon);
    Task::perform(
        async move {
            let theme = icon_theme_name().await;
            let file = tokio::task::spawn_blocking(move || {
                application_icon_file(&named, theme.as_deref(), ICON_PIXELS)
            })
            .await
            .expect("找图标的线程不会崩")?;
            icon_image(&file, ICON_PIXELS).await
        },
        move |image| {
            Message::Launcher(LauncherMessage::IconLoaded {
                icon: icon.clone(),
                image,
            })
        },
    )
}

/// 名字后面带着图片后缀的（`editor.png`）也按主题里的名字找，桌面启动它时也是这样。
fn named_icon(icon: &str) -> ApplicationIcon {
    if Path::new(icon).is_absolute() {
        return ApplicationIcon::File(icon.into());
    }
    let name = [".png", ".svg", ".xpm"]
        .iter()
        .find_map(|suffix| icon.strip_suffix(suffix))
        .unwrap_or(icon);
    ApplicationIcon::Named(name.to_owned())
}

/// 自己已经有一份的（以前改过系统的这一个）接着改那一份：起作用的是它。
fn launcher_text(path: &Path, saves_to: &Path) -> Result<String, String> {
    match bounded_text(saves_to) {
        Err(error) if error.kind() == io::ErrorKind::NotFound && path != saves_to => {
            bounded_text(path).map_err(|error| about(path, &error))
        }
        text => text.map_err(|error| about(saves_to, &error)),
    }
}

fn bounded_text(path: &Path) -> io::Result<String> {
    let mut text = String::new();
    let mut file = std::fs::File::open(path)?.take(MAX_LAUNCHER_BYTES + 1);
    file.read_to_string(&mut text)?;
    if file.limit() == 0 {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(text)
}

fn locale() -> Option<&'static str> {
    let tags = bennu_localization::current_language().locale_tags();
    tags.first().copied()
}

fn malformed(path: &Path, error: &LauncherFileError) -> String {
    let name = path.file_name().unwrap_or_default().display();
    match error {
        LauncherFileError::Malformed(reason) => {
            tr!("“%1” is not a readable launcher: %2", name, reason)
        }
        LauncherFileError::UnsupportedType(kind) => {
            tr!(
                "“%1” starts neither a program nor a web address (type %2)",
                name,
                kind
            )
        }
    }
}

fn about(path: &Path, error: &io::Error) -> String {
    format!("{}: {error}", path.display())
}

async fn in_background<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|error| Err(error.to_string()))
}

#[cfg(test)]
mod tests {
    use desktop_linux::LauncherText;

    use super::*;

    const PROGRAM: &str = "[Desktop Entry]\nType=Application\nName=Editor\nExec=editor\n";

    fn renamed(launcher: &Launcher, name: &str) -> Launcher {
        let mut renamed = launcher.clone();
        renamed[LauncherText::Name] = name.to_owned();
        renamed
    }

    /// 系统的那份一个字不动，改的存在自己这份；再改时接着自己这份，不从系统的重来。
    #[tokio::test]
    async fn changes_to_a_system_launcher_collect_in_the_own_copy() {
        let folder = tempfile::tempdir().unwrap();
        let system = folder.path().join("editor.desktop");
        std::fs::write(&system, PROGRAM).unwrap();
        let own = folder.path().join("own/applications/editor.desktop");
        let original = Launcher::read(PROGRAM, None).unwrap();

        let first = renamed(&original, "Pad");
        save_launcher(system.clone(), own.clone(), original, first.clone())
            .await
            .unwrap();
        let mut second = first.clone();
        second[LauncherText::Command] = "editor --new".to_owned();
        save_launcher(system.clone(), own.clone(), first, second.clone())
            .await
            .unwrap();

        assert_eq!(std::fs::read_to_string(&system).unwrap(), PROGRAM);
        let text = std::fs::read_to_string(&own).unwrap();
        assert_eq!(Launcher::read(&text, None).unwrap(), second);
    }

    #[tokio::test]
    async fn saving_keeps_what_another_program_changed_meanwhile() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("editor.desktop");
        let original = Launcher::read(PROGRAM, None).unwrap();
        std::fs::write(&path, PROGRAM.replace("Exec=editor", "Exec=other")).unwrap();

        let pad = renamed(&original, "Pad");
        save_launcher(path.clone(), path.clone(), original, pad)
            .await
            .unwrap();

        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            PROGRAM
                .replace("Exec=editor", "Exec=other")
                .replace("Name=Editor", "Name=Pad")
        );
    }

    #[test]
    fn a_huge_file_is_refused_instead_of_read() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("huge.desktop");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_LAUNCHER_BYTES + 1).unwrap();
        let error = bounded_text(&path).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
    }
}
