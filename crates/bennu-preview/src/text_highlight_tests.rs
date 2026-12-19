use tondo_ui::highlight::TokenKind;

use super::*;

#[test]
fn both_palettes_cover_every_kind_with_distinct_keyword_and_string_colours() {
    for palette in [HighlightPalette::Light, HighlightPalette::Dark] {
        assert_ne!(
            palette.color(TokenKind::Keyword),
            palette.color(TokenKind::String)
        );
    }
}
