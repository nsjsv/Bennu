//! 直接打字跳到以它开头的那一项（字体这种上百项的下拉框）：连着打（隔不到一秒）的字拼在一起找；同一个字母连按，
//! 在以它开头的几项之间轮着走。

use std::time::{Duration, Instant};

/// 隔这么久没打字，下一个字从头找。
const PAUSE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(crate) struct TypeAhead {
    typed: String,
    last: Option<Instant>,
}

impl TypeAhead {
    /// 正在打着（刚打过字）：这时空格算进要找的字里，不当成按下。
    pub(crate) fn typing(&self, now: Instant) -> bool {
        self.last
            .is_some_and(|last| now.saturating_duration_since(last) < PAUSE)
    }

    /// 打了 `text`：从 `from`（现在高亮的那一项）起找名字以打过的字开头的一项。`labels` 是各项的名字，
    /// 不能选的是 `None`。找不到返回 `None`，高亮不动。
    pub(crate) fn find(
        &mut self,
        text: &str,
        now: Instant,
        from: Option<usize>,
        labels: &[Option<&str>],
    ) -> Option<usize> {
        if !self.typing(now) {
            self.typed.clear();
        }
        self.last = Some(now);
        self.typed.push_str(&text.to_lowercase());
        let count = labels.len();
        // 同一个字母连按（「aaa」）：在以它开头的几项之间轮，不是找以「aaa」开头的。
        let repeated = self.typed.chars().all(|c| self.typed.starts_with(c));
        let wanted: String = match repeated {
            true => self.typed.chars().take(1).collect(),
            false => self.typed.clone(),
        };
        // 一个字时从下一项找（再按一下走到下一个），拼了几个字时从当前这项找（「no」到了 Noto，接着打「t」还停在这）。
        let start = match (from, self.typed.chars().count() == 1 || repeated) {
            (Some(index), true) => index + 1,
            (Some(index), false) => index,
            (None, _) => 0,
        };
        (0..count)
            .map(|offset| (start + offset) % count)
            .find(|index| {
                labels[*index].is_some_and(|label| label.to_lowercase().starts_with(&wanted))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FONTS: [Option<&str>; 6] = [
        Some("Cantarell"),
        Some("DejaVu Sans"),
        None,
        Some("Noto Sans"),
        Some("Noto Serif"),
        Some("noto Mono"),
    ];

    #[test]
    fn typed_letters_find_the_item_and_a_repeated_letter_cycles() {
        let mut search = TypeAhead::default();
        let now = Instant::now();
        assert_eq!(search.find("n", now, Some(0), &FONTS), Some(3));
        assert_eq!(
            search.find("o", now, Some(3), &FONTS),
            Some(3),
            "拼着找停在原处"
        );
        assert_eq!(search.find("t", now, Some(3), &FONTS), Some(3));
        assert_eq!(search.find("o", now, Some(3), &FONTS), Some(3));
        assert!(search.typing(now));
        assert_eq!(
            search.find(" ", now, Some(3), &FONTS),
            Some(3),
            "打着的时候空格算字"
        );
        assert_eq!(search.find("s", now, Some(3), &FONTS), Some(3));
        assert_eq!(search.find("e", now, Some(3), &FONTS), Some(4));
        // 停一秒以后从头找；同一个字母连按在 N 开头的几项之间轮（不分大小写），跳过不能选的。
        let later = now + PAUSE;
        assert_eq!(search.find("n", later, Some(4), &FONTS), Some(5));
        assert_eq!(search.find("n", later, Some(5), &FONTS), Some(3));
        assert_eq!(search.find("x", later + PAUSE, Some(3), &FONTS), None);
    }
}
