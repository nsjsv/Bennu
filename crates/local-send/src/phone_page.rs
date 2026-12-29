//! 手机上打开的网页：扫码下载的列表、往电脑发文件的那一页，共用一套样式。文字按 Bennu 当前语言直接写进页面，
//! 少一次请求。

use bennu_localization::{current_language, tr, UiLanguage};

const STYLE: &str = include_str!("phone_page/style.css");
const UPLOAD_TEMPLATE: &str = include_str!("phone_page/upload.html");
const DOWNLOAD_TEMPLATE: &str = include_str!("phone_page/download.html");

/// 下载页上的一行：点了下的就是它自己。
pub(crate) struct Download {
    pub(crate) href: String,
    pub(crate) name: String,
    pub(crate) size: String,
}

/// `all` 是打包下全部的链接；只有一样东西时那一行就是全部，不给。
pub(crate) fn download(computer_name: &str, downloads: &[Download], all: Option<&str>) -> String {
    let rows: String = downloads
        .iter()
        .map(|download| {
            format!(
                "<li><a href=\"{}\"><span class=\"name\">{}</span><span class=\"size\">{}</span></a></li>",
                download.href,
                html_escape(&download.name),
                download.size,
            )
        })
        .collect();
    let all = all.map(|href| {
        let words = html_escape(&tr!("Download all (zip)"));
        format!("<a class=\"action\" href=\"{href}\">{words}</a>")
    });
    DOWNLOAD_TEMPLATE
        .replace("{{STYLE}}", STYLE)
        .replace("{{LANG}}", language_tag())
        .replace(
            "{{TITLE}}",
            &html_escape(&tr!("Files from %1", computer_name)),
        )
        .replace("{{ALL}}", &all.unwrap_or_default())
        .replace("{{ROWS}}", &rows)
}

pub(crate) fn upload(computer_name: &str, base_path: &str) -> String {
    let strings = serde_json::json!({
        "base": base_path,
        "connecting": tr!("Connecting..."),
        "fileOf": tr!("file %1 of %2", "%1", "%2"),
        "sent": tr!("Sent %1 file(s). You can send more.", "%1"),
        "canceled": tr!("The computer canceled this transfer."),
        "stopped": tr!("The computer has stopped receiving."),
        "unreachable": tr!("Cannot reach the computer."),
        "failed": tr!("Could not send %1: %2", "%1", "%2"),
        "notStarted": tr!("Could not start sending: %1", "%1"),
    });
    // 脚本里的 JSON：`</` 会提前结束 <script>，文件名之类的内容不能借此注入。
    let strings = strings.to_string().replace("</", "<\\/");
    UPLOAD_TEMPLATE
        .replace("{{STYLE}}", STYLE)
        .replace("{{LANG}}", language_tag())
        .replace("{{TITLE}}", &title(computer_name))
        .replace(
            "{{NOSCRIPT}}",
            &html_escape(&tr!("This page needs JavaScript.")),
        )
        .replace("{{CHOOSE}}", &html_escape(&tr!("Choose files...")))
        .replace("{{DROP_HINT}}", &html_escape(&tr!("Or drop files here.")))
        .replace("{{STRINGS}}", &strings)
}

/// 停下之后再打开链接看到的页面。
pub(crate) fn stopped(computer_name: &str) -> String {
    format!(
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{title}</title><style>{STYLE}</style></head>\
         <body><h1>{title}</h1><p>{}</p></body></html>",
        language_tag(),
        html_escape(&tr!("The computer has stopped receiving.")),
        title = title(computer_name),
    )
}

/// 文件名、电脑名是用户内容，不能当成标签。
fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn title(computer_name: &str) -> String {
    html_escape(&tr!("Send files to %1", computer_name))
}

fn language_tag() -> &'static str {
    match current_language() {
        UiLanguage::English => "en",
        UiLanguage::Chinese => "zh-CN",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cannot_break_out_of_the_page() {
        let page = upload("<b>PC</b></script>", "/token");

        assert!(!page.contains("<b>PC"));
        assert!(page.contains("&lt;b&gt;PC"));
        assert!(!page.contains("{{"));

        let row = Download {
            href: "/token/file/0".to_owned(),
            name: "<img src=x>&\"{{ALL}}\"".to_owned(),
            size: "3 B".to_owned(),
        };
        let page = download("<b>PC</b>", &[row], Some("/token/zip"));

        assert!(!page.contains("<img") && !page.contains("<b>PC"));
        assert!(page.contains("&lt;img src=x&gt;&amp;&quot;{{ALL}}&quot;"));
    }
}
