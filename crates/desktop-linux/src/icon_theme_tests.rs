use super::*;

struct Installed(tempfile::TempDir);

impl Installed {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn root(&self, root: &str) -> PathBuf {
        self.0.path().join(root)
    }

    /// 在 `root` 里装一个主题；`folders` 是文件夹和它那一节的键，`files` 是有哪些图标。
    fn theme(
        &self,
        root: &str,
        name: &str,
        inherits: &str,
        folders: &[(&str, &str)],
        files: &[&str],
    ) {
        let theme = self.root(root).join(name);
        std::fs::create_dir_all(&theme).unwrap();
        let listed: Vec<&str> = folders.iter().map(|(folder, _)| *folder).collect();
        let mut index = format!(
            "[Icon Theme]\nName={name}\nInherits={inherits}\nDirectories={}\n",
            listed.join(",")
        );
        for (folder, keys) in folders {
            index.push_str(&format!("[{folder}]\n{keys}\n"));
        }
        std::fs::write(theme.join("index.theme"), index).unwrap();
        self.files(root, name, files);
    }

    fn files(&self, root: &str, name: &str, files: &[&str]) {
        for file in files {
            let file = self.root(root).join(name).join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
    }

    fn load(&self, name: &str) -> IconTheme {
        IconTheme::load_from(vec![self.root("own"), self.root("shared")], Some(name))
    }
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

const FIXED_16: (&str, &str) = ("16/mimetypes", "Size=16\nType=Fixed");
const FIXED_48: (&str, &str) = ("48/mimetypes", "Size=48\nType=Fixed");

#[test]
fn the_nearest_size_wins_and_sharp_ones_are_for_sharp_screens() {
    let installed = Installed::new();
    installed.theme(
        "shared",
        "Paper",
        "",
        &[
            ("48@2/mimetypes", "Size=48\nScale=2\nType=Fixed"),
            FIXED_16,
            FIXED_48,
            (
                "scalable/mimetypes",
                "Size=96\nMinSize=64\nMaxSize=512\nType=Scalable",
            ),
        ],
        &[
            "16/mimetypes/text.svg",
            "48/mimetypes/text.svg",
            "48@2/mimetypes/text.svg",
            "scalable/mimetypes/text.svg",
        ],
    );
    let theme = installed.load("Paper");
    let found = |size| {
        let file = theme.file(&names(&["text"]), size).unwrap();
        let folder = file.strip_prefix(installed.root("shared/Paper")).unwrap();
        folder.iter().next().unwrap().to_str().unwrap().to_owned()
    };

    assert_eq!(found(16), "16");
    assert_eq!(found(24), "16");
    assert_eq!(found(48), "48");
    assert_eq!(found(96), "scalable");
    assert_eq!(found(256), "scalable");
}

#[test]
fn a_theme_uses_its_own_general_icon_before_a_parents_special_one() {
    let installed = Installed::new();
    installed.theme(
        "shared",
        "Leaf",
        "Branch",
        &[FIXED_48],
        &["48/mimetypes/text.svg"],
    );
    installed.theme(
        "shared",
        "Branch",
        "Root",
        &[FIXED_48],
        &["48/mimetypes/rust.svg"],
    );
    // 上级的上级也找得到；绕成圈的不会没完没了。
    installed.theme(
        "shared",
        "Root",
        "Leaf",
        &[FIXED_48],
        &["48/mimetypes/disc.svg"],
    );
    installed.theme(
        "shared",
        "hicolor",
        "",
        &[FIXED_48],
        &["48/mimetypes/paint.svg"],
    );
    let theme = installed.load("Leaf");
    let found = |wanted: &[&str]| {
        let file = theme.file(&names(wanted), 48)?;
        Some(
            file.strip_prefix(installed.root("shared"))
                .unwrap()
                .to_owned(),
        )
    };

    assert_eq!(
        found(&["rust", "text"]),
        Some("Leaf/48/mimetypes/text.svg".into())
    );
    assert_eq!(
        found(&["rust"]),
        Some("Branch/48/mimetypes/rust.svg".into())
    );
    assert_eq!(found(&["disc"]), Some("Root/48/mimetypes/disc.svg".into()));
    assert_eq!(
        found(&["paint"]),
        Some("hicolor/48/mimetypes/paint.svg".into())
    );
    assert_eq!(found(&["nothing"]), None);
}

/// 自己文件夹里补几个图标，不用整个主题抄一份。
#[test]
fn icons_of_one_theme_may_lie_in_several_places() {
    let installed = Installed::new();
    installed.theme(
        "shared",
        "Paper",
        "",
        &[FIXED_48],
        &["48/mimetypes/text.svg"],
    );
    installed.files(
        "own",
        "Paper",
        &["48/mimetypes/text.svg", "48/mimetypes/mine.png"],
    );
    let theme = installed.load("Paper");

    let file = |name: &str| theme.file(&names(&[name]), 48);
    assert_eq!(
        file("text"),
        Some(installed.root("own/Paper/48/mimetypes/text.svg"))
    );
    assert_eq!(
        file("mine"),
        Some(installed.root("own/Paper/48/mimetypes/mine.png"))
    );
}

#[test]
fn a_theme_that_is_not_installed_says_so_and_leaves_the_base_icons() {
    let installed = Installed::new();
    installed.theme(
        "shared",
        "hicolor",
        "",
        &[FIXED_48],
        &["48/mimetypes/paint.svg"],
    );

    let theme = installed.load("Gone");
    assert_eq!(theme.name(), None);
    assert!(theme.file(&names(&["paint"]), 48).is_some());

    // 装上以后再读就有了，不用重开程序。
    installed.theme("own", "Gone", "", &[FIXED_48], &[]);
    assert_eq!(installed.load("Gone").name(), Some("Gone"));
}

/// 挑图标时列出来的：一个名字一次、照自己主题归的类，界面自己上色的单色图标和动画不列；列出来的都找得到文件。
#[test]
fn every_pickable_icon_is_listed_once_under_its_own_themes_category() {
    let installed = Installed::new();
    const PLACES: (&str, &str) = ("48/places", "Size=48\nContext=Places");
    const APPS: (&str, &str) = ("48/apps", "Size=48\nContext=Applications");
    const SMALL_PLACES: (&str, &str) = ("16/places", "Size=16\nContext=Places");
    const ANIMATIONS: (&str, &str) = ("48/animations", "Size=48\nContext=Animations");
    installed.theme(
        "shared",
        "Leaf",
        "Branch",
        &[PLACES, SMALL_PLACES, ANIMATIONS],
        &[
            "48/places/folder-games.svg",
            "16/places/folder-games.svg",
            "48/places/folder-games-symbolic.svg",
            "48/places/org.example.Camp.png",
            "48/places/README.txt",
            "48/animations/working.svg",
        ],
    );
    installed.theme(
        "shared",
        "Branch",
        "",
        &[APPS, FIXED_48],
        &[
            "48/apps/folder-games.svg",
            "48/apps/painter.svg",
            "48/mimetypes/text.svg",
        ],
    );
    std::fs::write(installed.root("shared").join("loose.png"), "").unwrap();
    let theme = installed.load("Leaf");

    let icons = theme.icons();
    // `/usr/share/pixmaps` 里有什么看这台电脑。
    for (name, context) in [
        ("folder-games", IconContext::Places),
        ("org.example.Camp", IconContext::Places),
        ("painter", IconContext::Applications),
        ("text", IconContext::Other),
        ("loose", IconContext::Applications),
    ] {
        assert_eq!(icons.get(name), Some(&context), "{name}");
        assert!(theme.application_file(name, 48).is_some(), "{name}");
    }
    for name in ["folder-games-symbolic", "README", "working"] {
        assert!(!icons.contains_key(name), "{name}");
    }
}
