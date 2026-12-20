use super::format_middle_ellipsized_text;

#[test]
fn formatted_middle_ellipsized_text_keeps_short_text() {
    assert_eq!(format_middle_ellipsized_text("Documents", 16), "Documents");
}

#[test]
fn formatted_middle_ellipsized_text_trims_long_text_from_middle() {
    assert_eq!(
        format_middle_ellipsized_text("very-long-directory-name", 12),
        "very-...name"
    );
}
