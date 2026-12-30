//! 真的经总线来问：私有的 dbus-daemon，搜索服务是假的（只会答一条）。环境变量是整个进程的，只有这一条测试改它。

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use file_search::{
    default_socket_path, read_service_request, write_service_event, MatchSource, SearchFileKind,
    SearchHit, SearchResultBatch, SearchServiceEvent, SearchServiceRequest,
};
use tokio::net::UnixListener;
use zbus::zvariant::OwnedValue;

use super::*;

/// 每次都答同一个文件，交回问的是什么词。
async fn answer_with(hit: SearchHit, asked: tokio::sync::mpsc::UnboundedSender<String>) {
    let listener = UnixListener::bind(default_socket_path().unwrap()).expect("socket");
    loop {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let request = read_service_request(&mut stream).await.expect("request");
        let SearchServiceRequest::Search(query) = request else {
            panic!("只会搜：{request:?}");
        };
        asked.send(query.terms.clone()).expect("测试还在");
        let batch = SearchResultBatch {
            query_id: query.query_id,
            hits: vec![hit.clone()],
            next_cursor: None,
            finished: true,
        };
        write_service_event(&mut stream, &SearchServiceEvent::Results(batch))
            .await
            .expect("answer");
    }
}

#[tokio::test]
async fn both_desktops_find_indexed_files_and_the_service_leaves_when_nobody_asks() {
    let mut daemon = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("start a private dbus-daemon");
    let mut address = String::new();
    BufReader::new(daemon.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", address.trim());
    for name in ["HOME", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME"] {
        std::env::set_var(name, home.path());
    }

    let path = home.path().join("照片/海边 1.png");
    let hit = SearchHit {
        path: path.clone(),
        display_name: "海边 1.png".to_owned(),
        kind: SearchFileKind::File,
        size: 1,
        modified_ms: None,
        accessed_ms: None,
        created_ms: None,
        rank: 1.0,
        snippet: None,
        match_source: MatchSource::Name,
        tags: Vec::new(),
    };
    let (asked, mut terms) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(answer_with(hit, asked));
    let service = tokio::spawn(serve(TerminalChoice::Automatic, Duration::from_millis(700)));

    let desktop = zbus::Connection::session().await.unwrap();
    let bus = zbus::fdo::DBusProxy::new(&desktop).await.unwrap();
    while !bus
        .name_has_owner(BUS_NAME.try_into().unwrap())
        .await
        .unwrap()
    {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let proxy = async |interface| {
        zbus::Proxy::new(&desktop, BUS_NAME, OBJECT_PATH, interface)
            .await
            .unwrap()
    };

    type Match = (
        String,
        String,
        String,
        i32,
        f64,
        HashMap<String, OwnedValue>,
    );
    let runner = proxy("org.kde.krunner1").await;
    let matches: Vec<Match> = runner.call("Match", &("海边",)).await.unwrap();
    let [(id, name, icon, _, _, more)] = matches.as_slice() else {
        panic!("该有一条：{matches:?}");
    };
    assert_eq!(
        (name.as_str(), icon.as_str()),
        ("海边 1.png", "image-x-generic")
    );
    assert_eq!(<&str>::try_from(&more["subtext"]).unwrap(), "~/照片");
    assert_eq!(
        desktop_linux::parse_file_uri_list(id).unwrap(),
        [PathBuf::from(&path)]
    );
    assert_eq!(terms.recv().await.unwrap(), "海边");

    let provider = proxy("org.gnome.Shell.SearchProvider2").await;
    let ids: Vec<String> = provider
        .call("GetInitialResultSet", &(vec!["海边", "png"],))
        .await
        .unwrap();
    assert_eq!(ids, std::slice::from_ref(id));
    assert_eq!(terms.recv().await.unwrap(), "海边 png");
    let metas: Vec<HashMap<String, OwnedValue>> =
        provider.call("GetResultMetas", &(ids,)).await.unwrap();
    assert_eq!(<&str>::try_from(&metas[0]["name"]).unwrap(), "海边 1.png");
    assert_eq!(<&str>::try_from(&metas[0]["id"]).unwrap(), id);

    // 索引关了就什么都没有，也不去问搜索服务。
    let config = file_core::app_dirs::app_config_file();
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, "search_index_enabled = false\n").unwrap();
    let none: Vec<Match> = runner.call("Match", &("海边",)).await.unwrap();
    assert!(none.is_empty() && terms.try_recv().is_err());

    tokio::time::timeout(Duration::from_secs(5), service)
        .await
        .expect("没人问了该自己退出")
        .unwrap()
        .expect("好好地退出");
    daemon.kill().unwrap();
    daemon.wait().unwrap();
}
