use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;

use tondo_ui::markdown::{Block, Document, Inline};

use super::*;

/// 只有一段的文章里那段字。
fn only_paragraph(source: &str) -> Inline {
    let document = Document::parse(source);
    match document.blocks() {
        [Block::Text { content, .. }] => content.inline.clone(),
        other => panic!("{source:?} 是 {other:?}"),
    }
}

#[test]
fn a_dropped_file_is_written_so_that_the_article_finds_it_again() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join("my notes");
    let article = folder.join("a.md");
    std::fs::create_dir(&folder).unwrap();
    let names: [&[u8]; 14] = [
        "普通 文件.txt".as_bytes(),
        b"a(b)[c]<d>.txt",
        b"100%20 #1?.txt",
        b"*bold* _both_ my_file_name.txt",
        b"a:b.txt",
        b"back\\slash `tick` \"quote\".txt",
        b"&amp; ~~x~~ ^up^ a|b.txt",
        b"!bang.txt",
        b"https:",
        b" spaces at both ends ",
        b"\xff\xfe.txt",
        b"photo (1).png",
        "图 片.jpg".as_bytes(),
        b"line\nbreak.txt",
    ];
    for place in [&folder, home.path()] {
        for name in names {
            let name = OsString::from_vec(name.to_vec());
            let file = place.join(&name);
            std::fs::write(&file, "").unwrap();
            let dropped = Url::from_file_path(&file).unwrap().to_string();
            let source = written_files(&article, &[dropped]);
            let inline = only_paragraph(&source);
            let (link, shown) = match inline.pictures.as_slice() {
                [picture] => (Arc::clone(&picture.link), picture.alt.clone()),
                _ => (Arc::clone(&inline.links[0].to), inline.text.clone()),
            };
            let found = LinkTarget::of(&folder, &link);
            assert_eq!(found, Ok(LinkTarget::File(file.clone())), "{source}");
            let is_picture =
                matches!(file.extension(), Some(kind) if kind == "png" || kind == "jpg");
            assert_eq!(!inline.pictures.is_empty(), is_picture, "{source}");
            let name = match is_picture {
                true => file.file_stem().unwrap(),
                false => &name,
            };
            assert_eq!(
                shown,
                name.to_string_lossy().replace('\n', " ").trim_matches(' '),
                "{source}"
            );
        }
    }
}

#[test]
fn addresses_start_from_the_folder_of_the_article() {
    let article = Path::new("/home/me/notes/a.md");
    for (file, written) in [
        ("file:///home/me/notes/img/b.png", "![b](img/b.png)"),
        ("file:///home/me/b.txt", "[b.txt](../b.txt)"),
        ("file:///home/me/notes", "[notes](.)"),
        ("file:///etc/hosts", "[hosts](/etc/hosts)"),
        ("file:///", "[/](/)"),
        ("sftp://host/b.txt", "sftp://host/b.txt"),
    ] {
        assert_eq!(written_files(article, &[file.to_owned()]), written);
    }
    let two = ["file:///home/me/notes/b.txt", "file:///home/me/notes/c.png"].map(str::to_owned);
    assert_eq!(written_files(article, &two), "[b.txt](b.txt)\n![c](c.png)");
}

#[test]
fn a_link_leads_to_the_web_or_to_something_here() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path();
    std::fs::create_dir(folder.join("docs")).unwrap();
    std::fs::write(folder.join("docs/two words.md"), "").unwrap();
    std::fs::write(folder.join("c#.md"), "").unwrap();
    let here = |name: &str| Ok(LinkTarget::File(folder.join(name)));
    let web = |address: &str| Ok(LinkTarget::Address(address.to_owned()));
    let whole = format!("file://{}/docs/two%20words.md", folder.display());
    for (link, target) in [
        ("https://x.y/a b", web("https://x.y/a%20b")),
        ("HTTP://x.y", web("http://x.y/")),
        ("//x.y/z", web("https://x.y/z")),
        ("mailto:me@x.y", web("mailto:me@x.y")),
        ("docs/two words.md", here("docs/two words.md")),
        ("./docs/two%20words.md?x#part", here("docs/two words.md")),
        (whole.as_str(), here("docs/two words.md")),
        ("c#.md", here("c#.md")),
        ("docs/", Ok(LinkTarget::Folder(folder.join("docs")))),
        ("docs/../c#.md", here("c#.md")),
    ] {
        assert_eq!(LinkTarget::of(folder, link), target, "{link}");
    }
    // 从软链接进来的文件夹：`..` 是看见的上一级，那里没有才是真正的上一级。
    std::os::unix::fs::symlink(folder.join("docs"), folder.join("deep")).unwrap();
    std::fs::create_dir(folder.join("in")).unwrap();
    std::os::unix::fs::symlink(folder.join("docs"), folder.join("in/deep")).unwrap();
    let real = folder.canonicalize().unwrap().join("c#.md");
    for (folder, target) in [
        (folder.join("deep"), folder.join("c#.md")),
        (folder.join("in/deep"), real),
    ] {
        assert_eq!(
            LinkTarget::of(&folder, "../c#.md"),
            Ok(LinkTarget::File(target))
        );
    }
    for link in [
        "gone.md",
        "docs/gone.md#x",
        "file:///gone",
        "#gone",
        "",
        "javascript:alert(1)",
        "smb://host/share",
        "http://",
    ] {
        assert!(LinkTarget::of(folder, link).is_err(), "{link}");
    }
}
