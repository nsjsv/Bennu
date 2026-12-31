//! 进程里问的和 `fc-list`、`fc-match` 答的一样：选字体的规矩都是照它们的答案定的。

use std::collections::BTreeSet;
use std::process::Command;

use super::*;

fn command(program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program).args(arguments).output();
    String::from_utf8_lossy(&output.expect("装了 fontconfig").stdout).into_owned()
}

#[test]
fn answers_match_the_commands() {
    let answers = ask("zh-cn").expect("装了 fontconfig");
    let family = |wanted| command("fc-match", &["-f", "%{family[0]}", wanted]);
    assert_eq!(answers.sans, Some(family("sans-serif:lang=en")));
    assert_eq!(answers.mono, Some(family("monospace:lang=en")));
    let sorted = command(
        "fc-match",
        &["-s", "-f", CANDIDATE_FORMAT, "sans-serif:lang=zh-cn"],
    );
    assert_eq!(answers.candidates, sorted);
    // 列出来的先后每次不一样。
    let records =
        |list: &str| -> BTreeSet<String> { list.split('\u{1e}').map(str::to_owned).collect() };
    let listed = command("fc-list", &["--format", FONT_LIST_FORMAT]);
    assert_eq!(records(&answers.faces), records(&listed));
}

/// 放掉以后还能再问：换了界面字体重启不了的（测试）、几份程序各问各的。
#[test]
fn it_can_be_asked_again() {
    let first = ask("ja").expect("装了 fontconfig");
    let again = ask("ja").expect("装了 fontconfig");
    assert_eq!(first.candidates, again.candidates);
}

const SOURCES_CHILD_ENV: &str = "TONDO_FONT_SOURCES_TEST";

/// 子进程那一头：设置从环境变量里读，和别的测试分开跑。
#[test]
fn sources_test_child() {
    let Some(folder) = std::env::var_os(SOURCES_CHILD_ENV).map(PathBuf::from) else {
        return;
    };
    let answers = ask("zh-cn").expect("装了 fontconfig");
    for source in [
        "",
        "fonts.conf",
        "more.d",
        "more.d/10-more.conf",
        "fonts",
        "fonts/nested",
        "later",
    ] {
        let source = folder.join(source);
        let source = source.components().collect::<PathBuf>();
        assert!(
            answers.sources.contains(&source),
            "没看着 {source:?}：{:?}",
            answers.sources
        );
    }
    assert!(answers
        .sources
        .contains(&folder.join("home/.config/fontconfig/fonts.conf")));
}

/// 记住的答案靠这份名单知道过没过期：设置文件、它们的文件夹、每一层字体文件夹，还没有的字体文件夹和用户设置也在。
#[test]
fn everything_the_answers_depend_on_is_listed() {
    let folder = std::env::temp_dir().join(format!("tondo-font-sources-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("fonts/nested")).unwrap();
    std::fs::create_dir_all(folder.join("more.d")).unwrap();
    let at = folder.display();
    std::fs::write(
        folder.join("more.d/10-more.conf"),
        "<fontconfig></fontconfig>",
    )
    .unwrap();
    std::fs::write(
        folder.join("fonts.conf"),
        format!("<fontconfig><dir>{at}/fonts</dir><dir>{at}/later</dir><include>{at}/more.d</include><cachedir>{at}/cache</cachedir></fontconfig>"),
    )
    .unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "fontconfig::tests::sources_test_child"])
        .env(SOURCES_CHILD_ENV, &folder)
        .env("FONTCONFIG_FILE", folder.join("fonts.conf"))
        .env("HOME", folder.join("home"))
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stdout)
    );
}
