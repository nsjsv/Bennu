//! 确认对面是哪台设备：两边各自算出同一串字、同一组图标，人眼对照。
//!
//! 算法照官方客户端的验证页（`app/lib/pages/verify_page.dart`、`app/lib/util/fingerprint_alphabet.dart`，1.18.0 到
//! 1.19.1 都一样）：两台设备的证书指纹（大写 hex）按字典序排好后直接拼接，「文本」一页原样显示这串，「图标」一页显示它的
//! SHA-256 前 128 位换成的 16 个图标。对方不用装本程序也能对。
//!
//! 不截短成几位数字：拼接串开头只是其中一台的指纹，中间人造证书凑几位数字也很便宜。

use sha2::{Digest, Sha256};

/// 图标字母表有多少个图标。
pub const ICON_ALPHABET_LEN: usize = 260;
/// 128 位换成 260 进制要这么多位。
const ICONS_SHOWN: usize = 16;

/// 两边对照的东西，图标和字说的是同一件事，对一样就行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verification {
    pub text: String,
    /// 每个是字母表里的第几个。
    pub icons: [usize; ICONS_SHOWN],
}

impl Verification {
    /// 谁在前只看指纹本身，和谁发谁收无关。
    pub fn between(own: &str, peer: &str) -> Self {
        let (first, second) = if own <= peer {
            (own, peer)
        } else {
            (peer, own)
        };
        let text = format!("{first}{second}");
        let icons = icons_of(&text);
        Self { text, icons }
    }
}

fn icons_of(text: &str) -> [usize; ICONS_SHOWN] {
    let digest = Sha256::digest(text);
    let (leading, _) = digest.split_first_chunk().expect("SHA-256 有 32 个字节");
    let mut value = u128::from_be_bytes(*leading);
    let mut icons = [0; ICONS_SHOWN];
    for icon in icons.iter_mut().rev() {
        *icon = (value % ICON_ALPHABET_LEN as u128) as usize;
        value /= ICON_ALPHABET_LEN as u128;
    }
    icons
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_compute_the_same_whoever_is_sending() {
        let ours = Verification::between("BB11", "AA22");
        assert_eq!(ours.text, "AA22BB11");
        assert_eq!(ours, Verification::between("AA22", "BB11"));
    }

    /// 标准答案是照官方算法另外算的。
    #[test]
    fn the_icons_are_the_ones_the_official_client_shows() {
        assert_eq!(
            Verification::between("BB11", "AA22").icons,
            [34, 242, 214, 154, 241, 159, 153, 203, 107, 27, 126, 186, 45, 215, 49, 43]
        );
        assert_eq!(
            icons_of(&"A1B2C3".repeat(20)),
            [109, 38, 242, 70, 202, 116, 250, 201, 94, 168, 141, 236, 136, 24, 45, 156]
        );
    }
}
