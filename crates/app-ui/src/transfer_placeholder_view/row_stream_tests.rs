// 行流几何与 hover 命中的单元测试:与实现分文件以守住单文件 800 行约束。
use std::path::PathBuf;


use super::list_row_layout::ListRowLayout;

#[test]
fn viewport_range_keeps_collapsed_rows_inside_the_window() {
    // 折叠到 0 高的行落在窗口里照样排出来(动画中的行要有控件状态);
    // 窗口之外的行不排,上下空白补齐总高。
    let mut rows = ListRowLayout::new(0, 40.0);
    let open = rows.add_segment(None, 0, 1.0);
    let collapsed = rows.add_segment(Some(PathBuf::from("/d/dir")), 1, 0.0);
    rows.push_entry(open, 0, 0.0, None); // 0..40
    rows.push_entry(collapsed, 0, 0.0, None); // 40..40
    rows.push_entry(open, 1, 0.0, None); // 40..80
    rows.push_entry(open, 2, 0.0, None); // 80..120
    rows.push_entry(open, 3, 0.0, None); // 120..160

    let range = rows.range_for_viewport(0.0, 50.0, 40.0, 0);
    assert_eq!((range.start, range.end), (2, 4));
    assert_eq!((range.before_height, range.after_height), (40.0, 40.0));

    let range = rows.range_for_viewport(0.0, 30.0, 20.0, 0);
    assert_eq!((range.start, range.end), (0, 3));
    assert_eq!((range.before_height, range.after_height), (0.0, 80.0));

    // 窗口在内容之下:什么都不排,上空白就是总高。
    let range = rows.range_for_viewport(0.0, 500.0, 40.0, 0);
    assert_eq!((range.start, range.end), (5, 5));
    assert_eq!((range.before_height, range.after_height), (160.0, 0.0));
}
