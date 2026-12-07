use super::*;

/// 用户排了两行就是两行，第二行接住后面所有项（临时叫出来的输入框也在那里）；只有一行就是
/// 一行。
#[test]
fn toolbar_rows_are_the_rows_the_user_made() {
    assert_eq!(
        user_rows(Some(3)),
        [
            RowItems::Span {
                row: ToolbarRow::First,
                slots: 0..3
            },
            RowItems::Span {
                row: ToolbarRow::Second,
                slots: 3..usize::MAX
            },
        ]
    );
    assert_eq!(user_rows(None), [RowItems::All]);
    let second = RowItems::Span {
        row: ToolbarRow::Second,
        slots: 3..usize::MAX,
    };
    assert!(!second.holds(2));
    assert!(second.holds(5));
    assert_eq!(second.lands_in(), ToolbarRow::Second);
    assert!(!RowItems::NewRow.holds(0));
    assert_eq!(RowItems::NewRow.lands_in(), ToolbarRow::Second);
}
