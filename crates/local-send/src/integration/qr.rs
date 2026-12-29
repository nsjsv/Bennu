//! A5：二维码下载服务（明文 HTTP，浏览器没有客户端证书）。

use std::time::Duration;

use super::{client, wait_for_broadcast as wait_for};
use crate::{QrDownloadServer, QrEvent, QrItem, QrSource};

fn token_of(url: &str) -> String {
    url.rsplit('/').next().unwrap().to_string()
}

fn port_of(url: &str) -> u16 {
    let host_port = url.trim_start_matches("http://").split('/').next().unwrap();
    host_port.rsplit(':').next().unwrap().parse().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qr_serves_index_files_and_zip_then_finishes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("alpha.txt"), b"AAA").unwrap();
    let nested = dir.path().join("docs");
    std::fs::create_dir(&nested).unwrap();
    std::fs::write(nested.join("readme.md"), b"hello zip").unwrap();

    let handle = QrDownloadServer::start_with_idle_timeout(
        "TestPC".into(),
        vec![
            QrItem {
                display_name: "alpha.txt".into(),
                source: QrSource::File(dir.path().join("alpha.txt")),
            },
            QrItem {
                display_name: "docs".into(),
                source: QrSource::Dir(nested.clone()),
            },
        ],
        Duration::from_secs(120),
    )
    .await
    .unwrap();
    // 测试环境必须存在局域网候选地址（与此前 local_ip 路径的隐含前提一致）。
    let primary_url = handle
        .urls()
        .first()
        .expect("qr urls must contain at least one candidate address")
        .clone();
    let token = token_of(&primary_url);
    let port = port_of(&primary_url);
    let base = format!("http://127.0.0.1:{port}");
    let mut events = handle.events();

    // token 是唯一鉴权：错误 token 一律 404。
    assert_eq!(
        client()
            .get(format!("{base}/wrong-token"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    // 列表页含条目与 zip 链接；首个请求产生 Connected。
    let index = client()
        .get(format!("{base}/{token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(index.status(), 200);
    let page = index.text().await.unwrap();
    assert!(page.contains("alpha.txt"));
    assert!(page.contains("/zip"));
    wait_for(&mut events, |e| matches!(e, QrEvent::Connected)).await;

    // 单文件流：内容一致。
    let file = client()
        .get(format!("{base}/{token}/file/0"))
        .send()
        .await
        .unwrap();
    assert_eq!(file.status(), 200);
    assert_eq!(file.bytes().await.unwrap().as_ref(), b"AAA");
    // 不存在的条目 404；目录条目没有单文件下载。
    assert_eq!(
        client()
            .get(format!("{base}/{token}/file/9"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client()
            .get(format!("{base}/{token}/file/1"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    // zip：async_zip 读回校验条目与内容。
    let zip = client()
        .get(format!("{base}/{token}/zip"))
        .send()
        .await
        .unwrap();
    assert_eq!(zip.status(), 200);
    // zip 只写文件条目（目录由路径隐含）：alpha.txt + docs/readme.md。
    let contents = zip_contents(zip.bytes().await.unwrap().to_vec()).await;
    assert_eq!(contents.len(), 2);
    assert!(contents.contains(&("alpha.txt".to_string(), b"AAA".to_vec())));
    assert!(contents.contains(&("docs/readme.md".to_string(), b"hello zip".to_vec())));

    // 全部条目下载完成 → 当场 Finished，不等定时检查。
    tokio::time::timeout(
        Duration::from_millis(200),
        wait_for(&mut events, |e| matches!(e, QrEvent::Finished)),
    )
    .await
    .expect("finished right after the last download");
    // 传完自动关：端口不再监听（A4 验收口径）。
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qr_times_out_when_idle_and_shuts_down() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("idle.txt"), b"z").unwrap();
    let handle = QrDownloadServer::start_with_idle_timeout(
        "TestPC".into(),
        vec![QrItem {
            display_name: "idle.txt".into(),
            source: QrSource::File(dir.path().join("idle.txt")),
        }],
        Duration::from_secs(1),
    )
    .await
    .unwrap();
    let port = port_of(handle.urls().first().expect("qr urls non-empty"));
    let mut events = handle.events();
    wait_for(&mut events, |e| matches!(e, QrEvent::TimedOut)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qr_handle_drop_stops_server() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x.txt"), b"x").unwrap();
    let port = {
        let handle = QrDownloadServer::start_with_idle_timeout(
            "TestPC".into(),
            vec![QrItem {
                display_name: "x.txt".into(),
                source: QrSource::File(dir.path().join("x.txt")),
            }],
            Duration::from_secs(60),
        )
        .await
        .unwrap();
        port_of(handle.urls().first().expect("qr urls non-empty"))
    };
    // 句柄 drop（R4：关窗即关服务）→ 监听停止。
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .is_err());
}

/// 页面里全部链接的地址（浏览器按页面地址解）。
fn links_in(page: &str, page_url: &str) -> Vec<String> {
    let base = reqwest::Url::parse(page_url).unwrap();
    page.split("href=\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap())
        .map(|href| base.join(href).unwrap().to_string())
        .collect()
}

async fn zip_contents(bytes: Vec<u8>) -> Vec<(String, Vec<u8>)> {
    use tokio_util::compat::FuturesAsyncReadCompatExt;

    let mut reader =
        async_zip::tokio::read::seek::ZipFileReader::with_tokio(std::io::Cursor::new(bytes))
            .await
            .unwrap();
    let mut contents = Vec::new();
    for index in 0..reader.file().entries().len() {
        let name = reader.file().entries()[index].filename().clone();
        let mut entry = reader.reader_with_entry(index).await.unwrap().compat();
        let mut buffer = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut entry, &mut buffer)
            .await
            .unwrap();
        contents.push((name.into_string().unwrap(), buffer));
    }
    contents
}

/// 手机只会点页面上的链接：每一个都要打得开，同名的都在，坏链接、指向上级的链接不让整包失败。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_link_on_the_download_page_delivers_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("docs");
    std::fs::create_dir_all(folder.join("deep")).unwrap();
    std::fs::create_dir(dir.path().join("other")).unwrap();
    // 比管道的缓冲大，要分好几次写。
    let large = (0..300_000_u32)
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    std::fs::write(folder.join("deep/large.bin"), &large).unwrap();
    std::fs::write(dir.path().join("a.txt"), "one").unwrap();
    std::fs::write(dir.path().join("other/a.txt"), "").unwrap();
    std::os::unix::fs::symlink("missing", folder.join("broken")).unwrap();
    std::os::unix::fs::symlink("..", folder.join("up")).unwrap();
    std::os::unix::fs::symlink("deep/large.bin", folder.join("link.bin")).unwrap();
    let file = |path: std::path::PathBuf| QrItem {
        display_name: "a.txt".into(),
        source: QrSource::File(path),
    };

    let start = || async {
        let items = vec![
            file(dir.path().join("a.txt")),
            file(dir.path().join("other/a.txt")),
            QrItem {
                display_name: "docs".into(),
                source: QrSource::Dir(folder.clone()),
            },
        ];
        let idle = Duration::from_secs(120);
        let handle = QrDownloadServer::start_with_idle_timeout("TestPC".into(), items, idle)
            .await
            .unwrap();
        let url = &handle.urls()[0];
        let url = format!("http://127.0.0.1:{}/{}", port_of(url), token_of(url));
        let page = client().get(&url).send().await.unwrap();
        let links = links_in(&page.text().await.unwrap(), &url);
        (handle, links)
    };
    let get = |link: String| async move {
        let response = client().get(&link).send().await.unwrap();
        assert_eq!(response.status(), 200, "{link}");
        let announced = response.content_length();
        (announced, response.bytes().await.unwrap().to_vec())
    };

    // 每一行下的就是它自己；全下完服务就关了，「全部下载」另开一次。
    let (rows, links) = start().await;
    let mut events = rows.events();
    let [first, second, docs, _all] = <[String; 4]>::try_from(links).unwrap();
    // 手机要靠大小显示进度。
    assert_eq!(get(first).await, (Some(3), b"one".to_vec()));
    assert_eq!(get(second).await, (Some(0), Vec::new()));
    let folder = [
        ("docs/deep/large.bin".to_owned(), large.clone()),
        ("docs/link.bin".to_owned(), large),
    ];
    assert_eq!(zip_contents(get(docs).await.1).await, folder);
    tokio::time::timeout(
        super::TEST_TIMEOUT,
        wait_for(&mut events, |event| matches!(event, QrEvent::Finished)),
    )
    .await
    .expect("everything was downloaded, one row at a time");

    let (_everything, mut links) = start().await;
    let everything = zip_contents(get(links.pop().unwrap()).await.1).await;
    assert_eq!(
        everything[..2],
        [
            ("a.txt".to_owned(), b"one".to_vec()),
            ("a (1).txt".to_owned(), Vec::new()),
        ]
    );
    assert_eq!(everything[2..], folder);
}

/// 打到一半读不下去：下载要断掉，不能好好地结束成半个包。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_zip_that_cannot_be_finished_fails_the_download() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "one").unwrap();
    std::fs::write(dir.path().join("b.txt"), "two").unwrap();
    let item = |name: &str| QrItem {
        display_name: name.into(),
        source: QrSource::File(dir.path().join(name)),
    };
    let handle = QrDownloadServer::start_with_idle_timeout(
        "TestPC".into(),
        vec![item("a.txt"), item("b.txt")],
        Duration::from_secs(120),
    )
    .await
    .unwrap();
    std::fs::remove_file(dir.path().join("b.txt")).unwrap();

    let url = &handle.urls()[0];
    let zip = client()
        .get(format!(
            "http://127.0.0.1:{}/{}/zip",
            port_of(url),
            token_of(url)
        ))
        .send()
        .await
        .unwrap();

    assert!(zip.bytes().await.is_err());
}
