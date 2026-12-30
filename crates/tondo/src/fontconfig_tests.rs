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
