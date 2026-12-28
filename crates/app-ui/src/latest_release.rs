//! 发出来的最新版本是哪个：读我们自己 apt 源的索引，约 1 KB，每次发版在 Release 发出来以后重建。不问 GitHub 的 API：不登录时一个地址
//! 一小时只让问 60 次，走公共代理的人常常被拒。

use bennu_localization::tr;
use bennu_preview::web_download::WebDownloads;
use semver::Version;

use crate::commands::REPOSITORY_URL;

const INDEX_LIMIT_BYTES: u64 = 64 * 1024;

pub(crate) fn running_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo 只收合规的版本号")
}

/// 那一版的发布页：更新说明和安装包。
pub(crate) fn release_page(version: &Version) -> String {
    format!("{REPOSITORY_URL}/releases/tag/v{version}")
}

/// `running` 该跟的最新一版：正式版只看正式版，测试版看最新发的那一版，不管是不是测试版。
pub(crate) async fn latest_release(running: Version) -> Result<Version, String> {
    let channel = match running.pre.is_empty() {
        true => "stable",
        false => "preview",
    };
    let address = format!("https://nsjsv.github.io/Bennu/apt/{channel}/Packages");
    let index = WebDownloads::default()
        .fetch(&address, INDEX_LIMIT_BYTES)
        .await?;
    version_in(&index).ok_or_else(|| tr!("the version list could not be read"))
}

/// 索引里只有一个包，`Version: 0.7.0~rc.4-1`：最后是打包的修订号，`~` 是版本号里的第一个 `-`（见 `build-deb.sh`）。
fn version_in(index: &[u8]) -> Option<Version> {
    let index = std::str::from_utf8(index).ok()?;
    let packaged = index
        .lines()
        .find_map(|line| line.strip_prefix("Version: "))?;
    let (version, _revision) = packaged.rsplit_once('-')?;
    Version::parse(&version.replacen('~', "-", 1)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_as_the_package_index_writes_them() {
        let index =
            |version: &str| format!("Package: bennu\nVersion: {version}\nDepends: a (>= 1.20)\n");
        for (packaged, version) in [("0.6.2-1", "0.6.2"), ("0.7.0~rc.4-1", "0.7.0-rc.4")] {
            let read = version_in(index(packaged).as_bytes()).expect("认得");
            assert_eq!(read.to_string(), version);
        }
        for unreadable in ["", "<html></html>", "Version: 1\n", "Version: x-1\n"] {
            assert_eq!(version_in(unreadable.as_bytes()), None, "{unreadable:?}");
        }
    }

    /// 改了 apt 源的地址、版本写法以后跑一次：`cargo test -p app-ui published_index -- --ignored`。
    #[tokio::test]
    #[ignore = "要联网"]
    async fn the_published_indexes_are_readable() {
        let stable = latest_release(Version::new(0, 6, 0)).await.unwrap();
        assert!(stable.pre.is_empty(), "{stable}");
        let preview = latest_release(Version::parse("0.7.0-rc.1").unwrap()).await;
        assert!(preview.unwrap() >= stable);
    }
}
