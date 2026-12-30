//! 任务栏图标上的进度：私有的 dbus-daemon 上听广播，不碰用户的桌面。单独一个文件：会话总线的地址是整个进程的。

mod private_bus;

use std::collections::HashMap;
use std::time::Duration;

use desktop_linux::LauncherProgress;
use futures_util::StreamExt;
use zbus::zvariant::OwnedValue;

const SOON: Duration = Duration::from_secs(5);

#[tokio::test]
async fn work_that_takes_a_while_shows_on_the_launcher_and_is_taken_off_when_done() {
    let bus = private_bus::PrivateBus::start();
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.address);
    let listener = zbus::Connection::session().await.expect("connect");
    let rule = zbus::MatchRule::builder()
        .interface("com.canonical.Unity.LauncherEntry")
        .expect("interface")
        .member("Update")
        .expect("member")
        .build();
    let mut updates = zbus::MessageStream::for_match_rule(rule, &listener, None)
        .await
        .expect("listen");
    let mut next = async || {
        let message = tokio::time::timeout(SOON, updates.next())
            .await
            .expect("没有等到广播")
            .expect("总线没断")
            .expect("读得懂");
        let (app, properties): (String, HashMap<String, OwnedValue>) =
            message.body().deserialize().expect("signature sa{sv}");
        assert_eq!(app, "application://bennu.desktop");
        let visible = bool::try_from(&properties["progress-visible"]).expect("bool");
        let progress = properties
            .get("progress")
            .map(|progress| f64::try_from(progress).expect("double"));
        (visible, progress)
    };

    let progress = LauncherProgress::default();
    let publishing = tokio::spawn(progress.publish());

    // 马上做完的不上任务栏：头一条广播是后面那件慢的。
    progress.show(Some(0.9));
    tokio::time::sleep(Duration::from_millis(100)).await;
    progress.show(None);
    tokio::time::sleep(Duration::from_millis(600)).await;

    progress.show(Some(0.25));
    assert_eq!(next().await, (true, Some(0.25)));
    // 不到百分之一的变化不说。
    progress.show(Some(0.251));
    progress.show(Some(0.5));
    assert_eq!(next().await, (true, Some(0.5)));
    progress.show(None);
    assert_eq!(next().await, (false, None));

    drop(progress);
    tokio::time::timeout(SOON, publishing)
        .await
        .expect("程序退出时跟着停")
        .expect("没有崩")
        .expect("广播出去了");
}
