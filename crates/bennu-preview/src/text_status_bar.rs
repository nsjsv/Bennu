//! 文本预览底部状态栏：编码（点开选别的）、自动换行开关、缩放百分比、当前行与总行数。
//! 面板窄时按宽度收起次要项：先收缩放，再收换行，再收编码，位置一直在。

/// 千分位：35201 → 35,201。
pub(crate) fn group_digits(value: u64) -> String {
    let digits = value.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_are_grouped_by_thousands() {
        assert_eq!(group_digits(0), "0");
        assert_eq!(group_digits(999), "999");
        assert_eq!(group_digits(35_201), "35,201");
        assert_eq!(group_digits(20_000_000), "20,000,000");
    }

}
