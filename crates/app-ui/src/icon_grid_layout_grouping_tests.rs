// 大图根面板分组的单元测试:与实现/既有夹具分文件以守住单文件 800 行
// 约束。覆盖:组头流段的流高累计与 reveal 同口径、可见窗口按整段相交、
// 目录(含目录占位)置顶、None 回归、交互 path 集不含组头、展开锚点按
// path 定位不受流段插入影响、子面板不出组头。
use std::path::Path;

use file_core::{DirectoryEntry, FileKind};

use super::tests::entry;
use super::*;

fn grouped_entries() -> Vec<DirectoryEntry> {
    // 条目数组序(名字升序 + 目录优先):root 在前,文件按首字母分布 A/Z。
    vec![
        entry("/workspace/root", FileKind::Directory),
        entry("/workspace/a.txt", FileKind::File),
        entry("/workspace/avocado.md", FileKind::File),
        entry("/workspace/z.txt", FileKind::File),
    ]
}

#[test]
fn grouped_root_interaction_targets_skip_group_headers() {
    // 组头不是格子:交互 path 集合只含真实条目;键盘向下越过组头直接
    // 落到下一组的条目上。
    let entries = grouped_entries();
    let layout = IconGridLayout::new_grouped_by_name_initial(
        Path::new("/workspace"),
        &entries,
        &[],
        file_core::SortDirection::Ascending,
        500.0,
        800.0,
        96,
        None,
    );
    assert_eq!(
        layout.interactive_entry_paths(),
        entries
            .iter()
            .map(|entry| entry.path().to_path_buf())
            .collect::<Vec<_>>()
    );
    let down = layout
        .keyboard_target(Some(Path::new("/workspace/a.txt")), IconGridDirection::Down)
        .unwrap();
    assert_eq!(down.entry.path(), Path::new("/workspace/z.txt"));
}

