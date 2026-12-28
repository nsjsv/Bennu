//! 「选择图标」里列的图标：装了的程序的，和系统图标主题里的。在后台列一次，之后搜索、换类别只在这一份里筛。

use std::collections::{BTreeSet, HashMap};

use desktop_linux::{Application, ApplicationIcon, IconContext};
use file_core::FolderIcon;

/// 图标的类别，照这个先后排。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum IconCategory {
    Folders,
    Applications,
    FileTypes,
    Devices,
    Emblems,
    Emotes,
    Actions,
    Status,
    Other,
}

impl IconCategory {
    fn of(context: IconContext) -> Self {
        match context {
            IconContext::Places => Self::Folders,
            IconContext::Applications => Self::Applications,
            IconContext::FileTypes => Self::FileTypes,
            IconContext::Devices => Self::Devices,
            IconContext::Emblems => Self::Emblems,
            IconContext::Emotes => Self::Emotes,
            IconContext::Actions => Self::Actions,
            IconContext::Status => Self::Status,
            IconContext::Other => Self::Other,
        }
    }

    pub(crate) fn label(self) -> String {
        match self {
            Self::Folders => tr!("Folders"),
            Self::Applications => tr!("Applications"),
            Self::FileTypes => tr!("File Types"),
            Self::Devices => tr!("Devices"),
            Self::Emblems => tr!("Emblems"),
            Self::Emotes => tr!("Emotes"),
            Self::Actions => tr!("Actions"),
            Self::Status => tr!("Status"),
            Self::Other => tr!("Other"),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CatalogIcon {
    pub(crate) icon: FolderIcon,
    /// 程序的图标写程序的名字，别的写图标的名字。
    pub(crate) label: String,
    pub(crate) category: IconCategory,
    /// 搜得到它的字，小写：图标的名字，用它的每个程序的名字。
    searched: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct IconCatalog {
    /// 按类别排，程序的排在「应用」最前面。
    pub(crate) icons: Vec<CatalogIcon>,
    pub(crate) categories: BTreeSet<IconCategory>,
}

/// 筛出来的：清单里的第几个，和每个类别有几个。
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ShownIcons {
    pub(crate) order: Vec<u32>,
    pub(crate) groups: Vec<(IconCategory, usize)>,
}

impl IconCatalog {
    /// `applications` 按名字排好了；`themed` 是主题里每个图标的名字和类别。程序写的图标主题里没有的不列：画不出来。
    /// 要看图片文件在不在，在阻塞线程上调。
    pub(crate) fn new(
        applications: Vec<Application>,
        mut themed: HashMap<String, IconContext>,
    ) -> Self {
        let mut icons: Vec<CatalogIcon> = Vec::new();
        let mut listed: HashMap<FolderIcon, usize> = HashMap::new();
        for application in applications {
            let (icon, name) = match application.icon {
                Some(ApplicationIcon::Named(name)) if themed.contains_key(&name) => {
                    (FolderIcon::Themed(name.as_str().into()), name)
                }
                Some(ApplicationIcon::File(file)) if file.is_file() => {
                    let name = file.file_stem().unwrap_or_default().to_string_lossy();
                    (FolderIcon::Picture(file.clone()), name.into_owned())
                }
                Some(ApplicationIcon::Named(_) | ApplicationIcon::File(_)) | None => continue,
            };
            let label = application.name;
            if let Some(&at) = listed.get(&icon) {
                let same: &mut CatalogIcon = &mut icons[at];
                same.searched = format!("{}\n{}", same.searched, label.to_lowercase());
                continue;
            }
            listed.insert(icon.clone(), icons.len());
            icons.push(CatalogIcon {
                icon,
                searched: format!("{label}\n{name}").to_lowercase(),
                label,
                category: IconCategory::Applications,
            });
        }
        for icon in listed.keys() {
            if let FolderIcon::Themed(name) = icon {
                themed.remove(name.as_ref());
            }
        }
        let mut themed: Vec<(String, IconContext)> = themed.into_iter().collect();
        themed.sort_unstable_by(|(one, _), (other, _)| one.cmp(other));
        icons.extend(themed.into_iter().map(|(name, context)| CatalogIcon {
            icon: FolderIcon::Themed(name.as_str().into()),
            searched: name.to_lowercase(),
            label: name,
            category: IconCategory::of(context),
        }));
        icons.sort_by_key(|icon| icon.category);
        let categories = icons.iter().map(|icon| icon.category).collect();
        Self { icons, categories }
    }

    /// 名字里带着 `query` 每个词的；`category` 没有时每个类别都要。
    pub(crate) fn matching(&self, query: &str, category: Option<IconCategory>) -> ShownIcons {
        let query = query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut shown = ShownIcons::default();
        for (at, icon) in self.icons.iter().enumerate() {
            let wanted = category.is_none_or(|category| category == icon.category)
                && words.iter().all(|word| icon.searched.contains(word));
            if !wanted {
                continue;
            }
            shown.order.push(at as u32);
            match shown.groups.last_mut() {
                Some((category, count)) if *category == icon.category => *count += 1,
                _ => shown.groups.push((icon.category, 1)),
            }
        }
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn application(name: &str, icon: &str) -> Application {
        Application {
            desktop_id: format!("{name}.desktop"),
            name: name.to_owned(),
            icon: Some(ApplicationIcon::Named(icon.to_owned())),
        }
    }

    fn catalog() -> IconCatalog {
        let themed = [
            ("folder-music", IconContext::Places),
            ("folder", IconContext::Places),
            ("org.example.Camp", IconContext::Applications),
            ("another-tool", IconContext::Applications),
            ("audio-x-generic", IconContext::FileTypes),
        ];
        IconCatalog::new(
            vec![
                application("Tent Camp", "org.example.Camp"),
                application("Tent Camp (New Window)", "org.example.Camp"),
                application("Ghost", "icon-nobody-installed"),
            ],
            themed
                .map(|(name, context)| (name.to_owned(), context))
                .into(),
        )
    }

    fn labels(catalog: &IconCatalog, shown: &ShownIcons) -> Vec<String> {
        let icons = shown.order.iter().map(|at| &catalog.icons[*at as usize]);
        icons.map(|icon| icon.label.clone()).collect()
    }

    /// 程序用着的图标写程序的名字，只列一次；主题里没有的画不出来，不列。
    #[test]
    fn each_icon_is_listed_once_under_the_name_people_know() {
        let catalog = catalog();
        let everything = catalog.matching("", None);

        assert_eq!(
            labels(&catalog, &everything),
            [
                "folder",
                "folder-music",
                "Tent Camp",
                "another-tool",
                "audio-x-generic"
            ]
        );
        assert_eq!(
            everything.groups,
            [
                (IconCategory::Folders, 2),
                (IconCategory::Applications, 2),
                (IconCategory::FileTypes, 1),
            ]
        );
    }

    #[test]
    fn a_search_looks_at_program_names_and_icon_names_in_the_chosen_category() {
        let catalog = catalog();
        let found = |query, category| labels(&catalog, &catalog.matching(query, category));

        assert_eq!(found("TENT", None), ["Tent Camp"]);
        assert_eq!(found("example.camp", None), ["Tent Camp"]);
        assert_eq!(found("new window", None), ["Tent Camp"]);
        assert_eq!(found("music folder", None), ["folder-music"]);
        assert_eq!(
            found("o", Some(IconCategory::FileTypes)),
            ["audio-x-generic"]
        );
        assert!(found("nothing like it", None).is_empty());
    }
}
