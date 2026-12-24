//! 网址存成的链接文件（`.desktop`）：写成什么样、哪些网址能存、读回来认不认。

const DESKTOP_ENTRY: &str = "Desktop Entry";

/// 能存成链接的网址：http、https，有主机，不带账号密码（不把密码写进文件），一行里没有空白。
pub fn web_link(text: &str) -> Option<String> {
    if text.chars().any(char::is_whitespace) {
        return None;
    }
    let url = url::Url::parse(text).ok()?;
    let usable = matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|host| !host.is_empty())
        && url.username().is_empty()
        && url.password().is_none();
    usable.then(|| url.to_string())
}

/// 网址存成的链接文件（`.desktop`）：freedesktop 的 `Type=Link`，没有 `Exec`，打开它不会运行任何
/// 程序；也不加执行权限。
pub fn web_link_desktop_entry(url: &str, name: &str) -> String {
    let file = gio::glib::KeyFile::new();
    file.set_string(DESKTOP_ENTRY, "Type", "Link");
    file.set_string(DESKTOP_ENTRY, "Name", name);
    file.set_string(DESKTOP_ENTRY, "URL", url);
    file.set_string(DESKTOP_ENTRY, "Icon", "text-html");
    file.to_data().to_string()
}

/// 链接文件里的网址：`Type=Link`、没有 `Exec`、网址能存成链接（[`web_link`]）。别的 `.desktop`
/// （程序启动器等）不算，照旧打开。
pub fn web_link_of_desktop_entry(text: &str) -> Option<String> {
    let file = gio::glib::KeyFile::new();
    file.load_from_data(text, gio::glib::KeyFileFlags::NONE)
        .ok()?;
    let is_link = file.string(DESKTOP_ENTRY, "Type").ok()? == "Link"
        && !file.has_key(DESKTOP_ENTRY, "Exec").unwrap_or(true);
    is_link
        .then(|| file.string(DESKTOP_ENTRY, "URL").ok())
        .flatten()
        .and_then(|url| web_link(&url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_web_addresses_count() {
        assert_eq!(
            web_link("https://example.com/a").as_deref(),
            Some("https://example.com/a")
        );
        for refused in [
            "https://user:secret@example.com/",
            "ftp://example.com/",
            "https://example.com/ a",
            "file:///etc/passwd",
        ] {
            assert_eq!(web_link(refused), None, "{refused}");
        }
    }

    #[test]
    fn a_link_file_holds_only_the_address_and_never_runs_anything() {
        let entry = web_link_desktop_entry("https://example.com/a?b=c", "example.com");
        assert!(entry.contains("Type=Link"));
        assert!(!entry.contains("Exec"));
        assert_eq!(
            web_link_of_desktop_entry(&entry).as_deref(),
            Some("https://example.com/a?b=c")
        );
        // 程序启动器、带 Exec 的、不是网页地址的都不当链接打开。
        for other in [
            "[Desktop Entry]\nType=Application\nExec=rm -rf ~\nName=x\n",
            "[Desktop Entry]\nType=Link\nURL=https://example.com\nExec=sh\n",
            "[Desktop Entry]\nType=Link\nURL=file:///etc/passwd\n",
            "not a desktop entry",
        ] {
            assert_eq!(web_link_of_desktop_entry(other), None, "{other}");
        }
    }
}
