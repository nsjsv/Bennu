//! 这个进程里 GIO 没接上 GVfs 时，挂网络位置说 GVfs 没在运行，不说后端没装（issue #36）。
//! 单独一个测试程序：GIO 只在进程里第一次用到时选 VFS，要在那之前把 GVfs 关掉。

use desktop_linux::{
    mount_network_connection, NetworkConnection, NetworkConnectionId, NetworkMountError,
    NetworkProtocol,
};

#[tokio::test]
async fn without_gvfs_a_mount_says_gvfs_is_not_running() {
    std::env::set_var("GIO_USE_VFS", "local");
    let connection = NetworkConnection::new(
        NetworkConnectionId::new("share"),
        "",
        NetworkProtocol::Smb,
        "smb://192.168.0.75:4415/Users",
    )
    .expect("valid connection");

    let mounted = mount_network_connection(connection).await;

    assert!(
        matches!(mounted, Err(NetworkMountError::GvfsNotRunning { .. })),
        "{mounted:?}"
    );
}
