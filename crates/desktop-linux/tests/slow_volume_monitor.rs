//! 系统的磁盘监视服务很久不回话时（刚开机、挂着很慢的网盘），硬盘、U 盘照样马上列出来，找程序也不等它；它回话以后
//! 手机自己出来。单独一个文件：GIO 第一次用时就记下总线。要装了 GVfs，默认跳过：
//!
//! ```sh
//! cargo test -p desktop-linux --test slow_volume_monitor -- --ignored
//! ```

use std::collections::HashMap;
use std::time::Duration;

use desktop_linux::{
    installed_applications, load_storage_devices, storage_changes, StorageDeviceSnapshot,
};
use futures_util::StreamExt;
use tokio::sync::oneshot;
use zbus::message::Type;
use zbus::zvariant::{Array, Signature, StructureBuilder, Value};
use zbus::{Connection, MessageStream};

mod private_bus;
use private_bus::PrivateBus;

const SOON: Duration = Duration::from_secs(3);

fn lists_the_phone(snapshot: &StorageDeviceSnapshot) -> bool {
    let mut devices = snapshot.devices.iter();
    devices.any(|device| device.label == "Test Phone")
}

/// 占着磁盘监视服务的名字；`answer` 来了才开始回话，说接着一部手机。
async fn serve_one_phone(connection: Connection, answer: oneshot::Receiver<()>) {
    let mut messages = MessageStream::from(&connection);
    answer.await.expect("the test lets the service answer");
    while let Some(message) = messages.next().await {
        let message = message.expect("read a message");
        let header = message.header();
        if header.message_type() != Type::MethodCall {
            continue;
        }
        match header.member().expect("a call has a member").as_str() {
            "IsSupported" => connection.reply(&header, &true).await,
            "List" => {
                let none = |signature: &str| {
                    Value::Array(Array::new(&Signature::try_from(signature).unwrap()))
                };
                let mut volumes =
                    Array::new(&Signature::try_from("(ssssssbbssa{ss}sa{sv})").unwrap());
                volumes
                    .append(Value::from((
                        "v1",
                        "Test Phone",
                        "phone",
                        "phone",
                        "",
                        "mtp://phone/",
                        true,
                        false,
                        "",
                        "",
                        HashMap::<&str, &str>::new(),
                        "",
                        HashMap::<&str, Value>::new(),
                    )))
                    .unwrap();
                let listed = StructureBuilder::new()
                    .append_field(none("(ssssbbbbbbbbuasa{ss}sa{sv})"))
                    .append_field(Value::Array(volumes))
                    .append_field(none("(ssssssbsassa{sv})"))
                    .build()
                    .unwrap();
                connection.reply(&header, &listed).await
            }
            other => panic!("unexpected call {other}"),
        }
        .expect("reply");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs GVfs installed"]
async fn a_volume_service_that_does_not_answer_holds_up_nothing_else() {
    let runtime = tempfile::tempdir().expect("temp dir");
    std::env::set_var("XDG_RUNTIME_DIR", runtime.path());
    std::env::set_var("GVFS_DISABLE_FUSE", "1");
    let bus = PrivateBus::start();
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.address);
    let connection = zbus::connection::Builder::session()
        .expect("the private bus")
        .name("org.gtk.vfs.UDisks2VolumeMonitor")
        .expect("a valid name")
        .build()
        .await
        .expect("own the name of the volume service");
    let (let_it_answer, answer) = oneshot::channel();
    tokio::spawn(serve_one_phone(connection, answer));

    let phone_appears = tokio::spawn(async {
        let mut changes = Box::pin(storage_changes());
        while !lists_the_phone(&load_storage_devices().await) {
            changes.next().await;
        }
    });
    let listed = tokio::time::timeout(SOON, tokio::spawn(load_storage_devices()));
    let listed = listed.await.expect("drives wait for the volume service");
    assert!(!lists_the_phone(&listed.unwrap()));
    let applications = tokio::time::timeout(SOON, tokio::spawn(installed_applications(&[])));
    let applications = applications
        .await
        .expect("programs wait for the volume service");
    applications.unwrap().expect("list the programs");

    let_it_answer.send(()).unwrap();
    tokio::time::timeout(SOON, phone_appears)
        .await
        .expect("nobody says that the volume service is up")
        .unwrap();
}
