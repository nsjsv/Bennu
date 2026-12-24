//! 对照两台设备用的图标：对方显示什么图形，这边也得是什么图形，所以不用界面自己那一套。一行一个，次序是对照算法的字母表，
//! 不能动。

const OUTLINES: &str = include_str!("../assets/icons/verification/icons.txt");

/// 字母表里第 `index` 个图标，单色，24 见方。
pub fn svg(index: usize) -> String {
    let (_, outline) = OUTLINES
        .lines()
        .nth(index)
        .and_then(|line| line.split_once(' '))
        .expect("对照算出来的都在字母表里");
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="{outline}"/></svg>"#
    )
}

/// 字母表有多少个。
pub fn count() -> usize {
    OUTLINES.lines().count()
}
