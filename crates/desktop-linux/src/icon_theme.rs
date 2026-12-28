//! 图标主题：照 freedesktop 的 Icon Theme 规范读一个主题和它的上级，按名字、大小找图标文件。
//! 要读盘，在阻塞线程上用。

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::ErrorKind;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use gio::glib;

use crate::desktop_file::DesktopFile;

/// 哪个主题都算它的下级，最后找它；程序自己的图标装在这里。
const BASE_THEME: &str = "hicolor";
const UNTHEMED_FOLDER: &str = "/usr/share/pixmaps";
/// 规范里还有 XPM，内置解码器不认。
const EXTENSIONS: [&str; 2] = ["png", "svg"];
const DEFAULT_THRESHOLD: u16 = 2;

/// 主题作者给一个文件夹的图标归的类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconContext {
    Places,
    Applications,
    FileTypes,
    Devices,
    Emblems,
    Emotes,
    Actions,
    Status,
    /// 没写、少见的（国旗、分类）。
    Other,
}

impl IconContext {
    /// 动画的一帧帧拼在一张图里，不是一个图标：没有。
    fn read(written: Option<&str>) -> Option<Self> {
        Some(
            match written.unwrap_or_default().to_ascii_lowercase().as_str() {
                "animations" => return None,
                "places" => Self::Places,
                "applications" | "apps" => Self::Applications,
                "mimetypes" | "filetypes" => Self::FileTypes,
                "devices" => Self::Devices,
                "emblems" => Self::Emblems,
                "emotes" => Self::Emotes,
                "actions" => Self::Actions,
                "status" => Self::Status,
                _ => Self::Other,
            },
        )
    }
}

/// 读好的一个主题。之后装上、删掉的主题要重新读才看得见。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconTheme {
    name: Option<String>,
    /// 自己在最前，然后是上级，最后是 [`BASE_THEME`]。
    layers: Vec<Vec<IconFolder>>,
    /// 不在哪个主题里的图标直接放在这些文件夹里。
    unthemed: Vec<PathBuf>,
}

/// 放一种大小的图标的文件夹。
#[derive(Debug, Clone, PartialEq, Eq)]
struct IconFolder {
    path: PathBuf,
    /// 里面的图标多少像素见方时用得上。
    pixels: RangeInclusive<u16>,
    /// 给几倍屏画的。
    scale: u16,
    /// 放动画的没有。
    context: Option<IconContext>,
}

impl IconTheme {
    /// `name` 是主题的目录名；没有、没装的只剩 [`BASE_THEME`]（[`IconTheme::name`] 是 `None`）。
    pub fn load(name: Option<&str>) -> Self {
        let mut roots = vec![
            glib::user_data_dir().join("icons"),
            glib::home_dir().join(".icons"),
        ];
        roots.extend(
            glib::system_data_dirs()
                .iter()
                .map(|folder| folder.join("icons")),
        );
        Self::load_from(roots, name)
    }

    fn load_from(roots: Vec<PathBuf>, name: Option<&str>) -> Self {
        let mut layers = Vec::new();
        let mut seen = HashSet::from([BASE_THEME.to_owned()]);
        let own = name.map(|name| add_with_parents(&roots, name, &mut seen, &mut layers));
        if let Some((folders, _)) = read_theme(&roots, BASE_THEME) {
            layers.push(folders);
        }
        let mut unthemed = roots;
        unthemed.push(UNTHEMED_FOLDER.into());
        Self {
            name: name.filter(|_| own == Some(true)).map(str::to_owned),
            layers,
            unthemed,
        }
    }

    /// 用上了哪个主题。
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// `names` 里头一个找得到的，先具体后笼统，要最接近 `size` 像素的。自己有笼统的就用自己的，
    /// 不去上级找具体的：一屏图标画风一致。
    pub fn file(&self, names: &[String], size: u16) -> Option<PathBuf> {
        self.layers.iter().find_map(|folders| {
            let mut nearest: Vec<&IconFolder> = folders.iter().collect();
            nearest.sort_by_key(|folder| (folder.distance(size), folder.scale));
            names.iter().find_map(|name| {
                nearest
                    .iter()
                    .find_map(|folder| icon_in(&folder.path, name))
            })
        })
    }

    /// 程序的图标：主题里没有时，不属于哪个主题的也找。
    pub fn application_file(&self, name: &str, size: u16) -> Option<PathBuf> {
        self.file(&[name.to_owned()], size).or_else(|| {
            self.unthemed
                .iter()
                .find_map(|folder| icon_in(folder, name))
        })
    }

    /// 挑得出来的每个图标的名字和类别，一个名字一次；自己和上级都有的照自己的归类。界面自己上色的单色图标
    /// （`-symbolic`）不算：照原样画，在深色底上看不见。
    pub fn icons(&self) -> HashMap<String, IconContext> {
        let themed = self.layers.iter().flatten();
        let themed = themed.filter_map(|folder| Some((folder.path.as_path(), folder.context?)));
        let unthemed = self.unthemed.iter();
        let unthemed = unthemed.map(|folder| (folder.as_path(), IconContext::Applications));
        let mut icons = HashMap::new();
        for (folder, context) in themed.chain(unthemed) {
            for name in names_in(folder) {
                icons.entry(name).or_insert(context);
            }
        }
        icons
    }
}

impl IconFolder {
    fn distance(&self, size: u16) -> u16 {
        if size < *self.pixels.start() {
            self.pixels.start() - size
        } else {
            size.saturating_sub(*self.pixels.end())
        }
    }
}

fn icon_in(folder: &Path, name: &str) -> Option<PathBuf> {
    EXTENSIONS
        .iter()
        .map(|extension| folder.join(format!("{name}.{extension}")))
        .find(|file| file.is_file())
}

/// 一个文件夹读不了只少它里面的，记下来，别的照样列。
fn names_in(folder: &Path) -> Vec<String> {
    let files = std::fs::read_dir(folder)
        .and_then(|entries| entries.map(|entry| Ok(entry?.file_name())).collect());
    let files: Vec<OsString> = match files {
        Ok(files) => files,
        // 不属于主题的那几处多半没有。
        Err(error) if error.kind() == ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            tracing::warn!(folder = %folder.display(), %error, "a folder of icons could not be read");
            return Vec::new();
        }
    };
    files
        .iter()
        .filter_map(|file| {
            let (name, extension) = file.to_str()?.rsplit_once('.')?;
            let pickable = EXTENSIONS.contains(&extension)
                && !name.is_empty()
                && !name.ends_with("-symbolic")
                && !name.ends_with(".symbolic");
            pickable.then(|| name.to_owned())
        })
        .collect()
}

/// 装着没有。`seen` 里的不再读：上级可以绕成圈。
fn add_with_parents(
    roots: &[PathBuf],
    name: &str,
    seen: &mut HashSet<String>,
    layers: &mut Vec<Vec<IconFolder>>,
) -> bool {
    if !seen.insert(name.to_owned()) {
        return true;
    }
    let Some((folders, parents)) = read_theme(roots, name) else {
        return false;
    };
    layers.push(folders);
    for parent in parents {
        add_with_parents(roots, &parent, seen, layers);
    }
    true
}

/// 主题的图标文件夹和它的上级。`index.theme` 用头一个找到的，图标可以散在几处。
fn read_theme(roots: &[PathBuf], name: &str) -> Option<(Vec<IconFolder>, Vec<String>)> {
    const GROUP: &str = "Icon Theme";
    let index = roots
        .iter()
        .map(|root| root.join(name).join("index.theme"))
        .find(|index| index.is_file())?;
    let read = std::fs::read_to_string(&index)
        .map_err(|error| error.to_string())
        .and_then(|text| DesktopFile::parse(&text).map_err(|error| error.to_string()));
    let index = match read {
        Ok(file) => file,
        Err(error) => {
            tracing::warn!(index = %index.display(), error, "an icon theme could not be read");
            return None;
        }
    };
    let list = |key: &str| -> Vec<String> {
        let value = index.value(GROUP, key).unwrap_or_default();
        let items = value.split(',').map(str::trim);
        items
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let mut folders = Vec::new();
    for folder in list("Directories").iter().chain(&list("ScaledDirectories")) {
        let Some((pixels, scale)) = folder_sizes(&index, folder) else {
            continue;
        };
        let context = IconContext::read(index.value(folder, "Context").as_deref());
        folders.extend(
            roots
                .iter()
                .map(|root| root.join(name).join(folder))
                .filter(|path| path.is_dir())
                .map(|path| IconFolder {
                    path,
                    pixels: pixels.clone(),
                    scale,
                    context,
                }),
        );
    }
    Some((folders, list("Inherits")))
}

/// 没写 `Size` 的文件夹规范不认。
fn folder_sizes(index: &DesktopFile, folder: &str) -> Option<(RangeInclusive<u16>, u16)> {
    let number = |key: &str| -> Option<u16> { index.value(folder, key)?.trim().parse().ok() };
    let size = number("Size")?;
    let scale = number("Scale").unwrap_or(1);
    let (least, most) = match index.value(folder, "Type").as_deref() {
        Some("Fixed") => (size, size),
        Some("Scalable") => (
            number("MinSize").unwrap_or(size),
            number("MaxSize").unwrap_or(size),
        ),
        _ => {
            let threshold = number("Threshold").unwrap_or(DEFAULT_THRESHOLD);
            (
                size.saturating_sub(threshold),
                size.saturating_add(threshold),
            )
        }
    };
    let pixels = least.saturating_mul(scale)..=most.saturating_mul(scale);
    Some((pixels, scale))
}

#[cfg(test)]
#[path = "icon_theme_tests.rs"]
mod tests;
