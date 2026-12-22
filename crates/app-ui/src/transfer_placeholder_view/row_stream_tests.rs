// 行流几何与 hover 命中的单元测试:与实现分文件以守住单文件 800 行约束。
use std::path::PathBuf;

use super::list_row_layout::ListRowLayout;

#[test]
fn viewport_range_covers_the_window_and_pads_the_rest() {
    let mut rows = ListRowLayout::new(0, 40.0);
    let root = rows.add_segment(None, 0);
    let inside = rows.add_segment(Some(PathBuf::from("/d/dir")), 1);
    rows.push_entry(root, 0, 0.0, None); // 0..40
    rows.push_entry(inside, 0, 0.0, None); // 40..80
    rows.push_entry(root, 1, 0.0, None); // 80..120
    rows.push_entry(root, 2, 0.0, None); // 120..160

    let range = rows.range_for_viewport(0.0, 50.0, 40.0, 0);
    assert_eq!((range.start, range.end), (1, 3));
    assert_eq!((range.before_height, range.after_height), (40.0, 40.0));

    // 窗口在内容之下:什么都不排,上空白就是总高。
    let range = rows.range_for_viewport(0.0, 500.0, 40.0, 0);
    assert_eq!((range.start, range.end), (4, 4));
    assert_eq!((range.before_height, range.after_height), (160.0, 0.0));
}
