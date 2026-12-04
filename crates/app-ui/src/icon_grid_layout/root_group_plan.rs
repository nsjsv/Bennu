//! 大图根面板的分组计划:和列表行流用同一份分好的组(`RootGroupKeys::partition`),切成"置顶
//! 目录单元格 + 按组的文件段"。分组是纯视图概念,划分只在排格子时发生,不触目录数据。

use std::rc::Rc;

use crate::root_groups::GroupedRoot;
use crate::transfer_placeholders::PlaceholderPlacement;

use super::cell_plan::{IconGridCellSpan, IconGridCells};

/// 分组后的一个文件组:组头文案与索引栏短标签(构造时已本地化的
/// 成品)+ 组内格子在根面板格子里的那一截(保持合并流原序,沿用现有排序)。
#[derive(Debug, Clone)]
pub(crate) struct IconGridRootFileGroup {
    pub(crate) title: String,
    pub(crate) index_label: String,
    pub(crate) span: IconGridCellSpan,
}

/// 根面板行区计划:未分组时行铺满全部格子;分组开启时行区只覆盖
/// 置顶的目录格子(`directories`),文件段由 build_panel 按组追加[组头条, 组行段]。
#[derive(Debug, Clone)]
pub(crate) enum IconGridRowsPlan {
    Full,
    GroupedFiles {
        directories: IconGridCellSpan,
        groups: Vec<IconGridRootFileGroup>,
    },
}

/// 分好组的根层 -> (根格子, 行区计划)：置顶的文件夹铺成行，每组一截。格子按分好的顺序整段放，只在
/// 插着传输占位处断开；同名传输挂在条目上（按条目下标找），不用断开。
pub(crate) fn grouped_root_cells(
    grouped: &GroupedRoot,
    placement: &PlaceholderPlacement,
) -> (IconGridCells, IconGridRowsPlan) {
    let mut cells =
        IconGridCells::ordered(Rc::clone(&grouped.order), Rc::clone(&grouped.positions));
    cells.decorate(placement.decorations());
    let mut directories = 0..0;
    let mut groups = Vec::new();
    for section in &grouped.sections {
        let start = cells.len();
        let mut next = section.members.start;
        for (before, placeholder) in &section.placeholders {
            let at = section.members.start + before;
            cells.push_entries(next..at);
            cells.push_placeholder(placeholder.clone());
            next = at;
        }
        cells.push_entries(next..section.members.end);
        match &section.descriptor {
            None => directories = start..cells.len(),
            Some(descriptor) => groups.push(IconGridRootFileGroup {
                title: descriptor.title.clone(),
                index_label: descriptor.index_label.clone(),
                span: start..cells.len(),
            }),
        }
    }
    cells.finish();
    (
        cells,
        IconGridRowsPlan::GroupedFiles {
            directories,
            groups,
        },
    )
}
