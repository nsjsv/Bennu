//! 真的去拿：本机的按几种写法找，网上的由本机起一个只回一次话的网站给。

use tempfile::{tempdir, TempDir};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::*;

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="red"/></svg>"#;

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    ::image::RgbaImage::from_pixel(width, height, ::image::Rgba([1, 2, 3, 255]))
        .write_to(&mut bytes, ::image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

fn wanted(link: &str) -> PictureWanted {
    PictureWanted {
        link: link.into(),
        room: 100,
        shown: None,
        scale: 2.0,
    }
}

/// 一篇放在 `notes/` 里的文章，旁边有几张图。
fn notes() -> TempDir {
    let home = tempdir().unwrap();
    std::fs::create_dir_all(home.path().join("notes/img")).unwrap();
    let put = |name: &str, bytes: &[u8]| std::fs::write(home.path().join(name), bytes).unwrap();
    put("notes/a.png", &png(30, 10));
    put("notes/img/two words.png", &png(400, 100));
    put("notes/100%25.png", &png(5, 5));
    put("above.svg", SVG.as_bytes());
    home
}

/// 照文章那样要一张，等它回来。
async fn load_one(home: &TempDir, wanted: PictureWanted) -> PictureLoaded {
    let (fetch, loaded) = article_pictures(&home.path().join("notes/README.md"));
    fetch(wanted);
    drop(fetch);
    let mut all: Vec<_> = loaded.collect().await;
    assert_eq!(all.len(), 1);
    all.remove(0)
}

/// 解出来多大、图自己多大；显示不了的是原因。
async fn outcome(
    home: &TempDir,
    wanted: PictureWanted,
) -> Result<((u32, u32), (f32, f32)), String> {
    match load_one(home, wanted).await.answer {
        PictureAnswer::Here { image, natural } => Ok(((image.width(), image.height()), natural)),
        PictureAnswer::Missing(reason) => Err(reason),
    }
}

#[tokio::test]
async fn local_pictures_are_found_from_where_the_article_is() {
    let home = notes();
    let small = Ok(((30, 10), (30.0, 10.0)));
    let absolute = home.path().join("notes/a.png");
    let absolute = absolute.to_str().unwrap();
    for link in [
        "a.png",
        "./a.png",
        "img/../a.png",
        "a.png?raw=true",
        "a.png#top",
        absolute,
    ] {
        assert_eq!(outcome(&home, wanted(link)).await, small, "{link}");
    }
    let address = format!("file://{absolute}");
    assert_eq!(outcome(&home, wanted(&address)).await, small);
    for link in ["img/two words.png", "img/two%20words.png"] {
        let shrunk = Ok(((100, 25), (400.0, 100.0)));
        assert_eq!(outcome(&home, wanted(link)).await, shrunk, "{link}");
    }
    let odd = Ok(((5, 5), (5.0, 5.0)));
    assert_eq!(
        outcome(&home, wanted("100%25.png")).await,
        odd,
        "名字里真有百分号"
    );
    for link in ["gone.png", "img", "", "data:image/png;base64,AAAA"] {
        assert_eq!(
            outcome(&home, wanted(link)).await,
            Err(tr!("file not found")),
            "{link}"
        );
    }
}

/// 矢量图照要显示的那么大画，屏幕放大几倍就画细几倍。
#[tokio::test]
async fn vector_pictures_are_drawn_as_large_as_they_are_shown() {
    let home = notes();
    let own = (40.0, 20.0);
    let mut want = wanted("../above.svg");
    assert_eq!(outcome(&home, want.clone()).await, Ok(((80, 40), own)));
    want.shown = Some(300);
    assert_eq!(outcome(&home, want.clone()).await, Ok(((300, 150), own)));
    want.shown = None;
    want.room = 50;
    assert_eq!(outcome(&home, want).await, Ok(((50, 25), own)));
}

/// 只回一次话的网站：连同问的话一起交回来。
async fn website(status: &str, body: Vec<u8>) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/a.png", listener.local_addr().unwrap());
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let served = tokio::spawn(async move {
        let (mut visitor, _) = listener.accept().await.unwrap();
        let mut question = vec![0; 4096];
        let read = visitor.read(&mut question).await.unwrap();
        question.truncate(read);
        // 要的人嫌太大、不听了：写不完也算回过话。
        let _ = visitor.write_all(head.as_bytes()).await;
        let _ = visitor.write_all(&body).await;
        String::from_utf8(question).unwrap()
    });
    (address, served)
}

#[tokio::test]
async fn pictures_on_the_web_are_downloaded_without_saying_who_is_reading() {
    let home = notes();
    let (link, served) = website("200 OK", png(30, 10)).await;
    assert_eq!(
        outcome(&home, wanted(&link)).await,
        Ok(((30, 10), (30.0, 10.0)))
    );
    let question = served.await.unwrap().to_lowercase();
    for telling in ["referer", "cookie", "readme", "accept-language"] {
        assert!(!question.contains(telling), "说出去了：{question}");
    }

    let (link, _) = website("200 OK", format!("\n{SVG}").into_bytes()).await;
    let own = (40.0, 20.0);
    assert_eq!(outcome(&home, wanted(&link)).await, Ok(((80, 40), own)));

    let (link, _) = website("404 Not Found", b"gone".to_vec()).await;
    let reason = tr!("the website answered %1", 404);
    assert_eq!(outcome(&home, wanted(&link)).await, Err(reason));

    let too_large = DOWNLOAD_LIMIT_BYTES as usize + 1;
    let (link, _) = website("200 OK", vec![0; too_large]).await;
    let reason = tr!(
        "larger than %1",
        bennu_localization::format_file_size(DOWNLOAD_LIMIT_BYTES)
    );
    assert_eq!(outcome(&home, wanted(&link)).await, Err(reason));

    let nobody = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap();
    let link = format!("http://{nobody}/a.png");
    let reason = tr!("could not connect to the website");
    assert_eq!(outcome(&home, wanted(&link)).await, Err(reason));
}
