//! 根层分组的开关和参数:分组是纯视图概念,只对根层(当前位置自己的条目)生效——列表行流与大图
//! 网格共用同一份分好的组(`root_groups`),展开的子目录一律平铺。目录(含目录占位)稳定置顶,文件段
//! 组内保持原序(沿用现有排序),组间按秩排列。

use std::hash::{Hash, Hasher};
use std::time::SystemTime;

use file_core::SortDirection;

use crate::app::FileBrowser;
use crate::config::UiLanguage;
use crate::model::{BrowserLocation, FileGroupingMode};
use bennu_localization::current_language;

/// 根目录分组划分器的全部入参:模式、与根排序同源的方向、组标题
/// 本地化语言、日期桶锚点(每次渲染取一次,同帧行流键一致)。
pub(crate) struct RootGrouping {
    pub(crate) mode: FileGroupingMode,
    pub(crate) direction: SortDirection,
    pub(crate) language: UiLanguage,
    pub(crate) now: SystemTime,
}

impl RootGrouping {
    /// 分组开启时返回根层的划分器;分组关闭返回 None,行流走平铺分支。
    /// 只给根层用,展开的子目录一律平铺。搜索结果按搜索给的顺序（相关度或表头选的
    /// 顺序）排，分组会把它打散，所以搜索里不分组。
    pub(crate) fn for_pane_root(browser: &FileBrowser, location: &BrowserLocation) -> Option<Self> {
        let mode = browser.user_config().file_grouping;
        if mode == FileGroupingMode::None || matches!(location, BrowserLocation::Search(_)) {
            return None;
        }
        Some(Self {
            mode,
            direction: browser.root_sort(location).direction,
            language: current_language(),
            now: SystemTime::now(),
        })
    }

    /// 算分组键的依据（见 `RootGroupKeys`）。
    pub(crate) fn key_spec(&self) -> crate::root_groups::GroupKeySpec {
        crate::root_groups::GroupKeySpec::new(self.mode, self.now)
    }
}

/// 排好的行流按它判断分组变没变:只算划分读的。日期分组按「今天」分桶,过了零点(本机时区,
/// 与 `date_group_key` 一致)组就变了,所以算今天是哪天,不算此刻。
impl Hash for RootGrouping {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.mode.hash(state);
        self.direction.hash(state);
        self.language.hash(state);
        matches!(
            self.mode,
            FileGroupingMode::ModifiedTime
                | FileGroupingMode::CreatedTime
                | FileGroupingMode::AccessedTime
        )
        .then(|| crate::formatting::local_date(self.now))
        .hash(state);
    }
}
