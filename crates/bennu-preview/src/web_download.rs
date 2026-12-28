//! 从网上取一小份东西（文章里的图、最新的版本号）：只在用户要了以后才来取，取不到时说一句人看得懂的原因。

use std::time::Duration;

use bennu_localization::{format_file_size, tr};
use futures::StreamExt;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// 多久一个字节都没来就算断了。总共多久不限：网慢的图大的也等得到。
const SILENCE_TIMEOUT: Duration = Duration::from_secs(20);

/// 接着用同一份的，同一个网站的连接也接着用。
pub struct WebDownloads {
    client: reqwest::Client,
}

impl Default for WebDownloads {
    fn default() -> Self {
        let client = reqwest::Client::builder()
            .user_agent(concat!("Bennu/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(SILENCE_TIMEOUT)
            .build()
            .expect("根证书和加密都编在程序里，设置是写死的");
        Self { client }
    }
}

impl WebDownloads {
    /// 取 `address` 上的全部内容，多过 `limit` 字节就不取了。
    pub async fn fetch(&self, address: &str, limit: u64) -> Result<Vec<u8>, String> {
        let answer = self.client.get(address).send().await.map_err(web_failure)?;
        if !answer.status().is_success() {
            return Err(tr!("the website answered %1", answer.status().as_u16()));
        }
        let mut bytes = Vec::new();
        let mut pieces = answer.bytes_stream();
        while let Some(piece) = pieces.next().await {
            bytes.extend_from_slice(&piece.map_err(web_failure)?);
            if bytes.len() as u64 > limit {
                return Err(tr!("larger than %1", format_file_size(limit)));
            }
        }
        Ok(bytes)
    }
}

fn web_failure(error: reqwest::Error) -> String {
    if error.is_timeout() {
        tr!("the website took too long to answer")
    } else if error.is_connect() {
        tr!("could not connect to the website")
    } else {
        error.to_string()
    }
}
