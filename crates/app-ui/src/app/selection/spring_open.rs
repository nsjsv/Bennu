use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::task::Task;

use super::super::FileBrowser;
use crate::model::{
    BrowserPaneId, BrowserViewMode, FileDragDropIntent, FileDragSpringHover, FileDragSpringSource,
    FileDropSessionPhase, Message, NavigationMode,
};

/// 悬停多久才自动打开;固定值,不做设置项。对齐 macOS Finder 的
/// springing delay 默认值 0.5s(Windows 导航窗格自动展开同样在半秒内)。
pub(crate) const FILE_DRAG_SPRING_OPEN_DELAY: Duration = Duration::from_millis(500);
/// 候选存在期间的收敛 tick:同时驱动进度环重绘与到点触发。
pub(crate) const FILE_DRAG_SPRING_OPEN_TICK_INTERVAL: Duration = Duration::from_millis(50);

impl FileBrowser {
    /// spring 只在拖拽进行中成立:内部拖拽实际进入 Dragging,或落点
    /// 会话处于悬停(内部原生交接 / 外部拖入)。
    fn file_drag_spring_is_armed(&self) -> bool {
        self.file_drag
            .as_ref()
            .is_some_and(|drag| drag.is_dragging())
            || self
                .file_drop_session
                .as_ref()
                .is_some_and(|session| session.phase == FileDropSessionPhase::Hovering)
    }

    /// 移动意图下落点是拖拽源自身或其子树会造成循环移动(落地被整批
    /// 拒绝),spring 必须抑制;复制/链接无此限制,Ctrl 拖进自身子树合法。
    fn file_drag_spring_open_allowed(&self, directory: &Path) -> bool {
        let Some(drag) = &self.file_drag else {
            return true;
        };
        // 落点或它的某一级上级就是被拖的项。
        let cycle_risk = directory
            .ancestors()
            .any(|ancestor| self.drag_sources_contain(&drag.sources, ancestor));
        !cycle_risk
            || self.dragged_drop_intent(&drag.sources, directory) != FileDragDropIntent::Move
    }

    /// 面包屑 spring 的资格:悬停 pane 的当前目录段落导航是空操作不
    /// 触发;回收站 pane 在 note 的拖放资格 gate 处已被排除。多栏视图
    /// 允许——导航回祖先即重置栏链(拖拽栏链快照由导航路径清空,渲染
    /// 回到活链)。按候选 pane 判定:跨 pane 悬停时"当前目录"属于被
    /// 悬停的 pane,不是活动 pane。
    fn file_drag_spring_breadcrumb_allowed(
        &self,
        pane_id: BrowserPaneId,
        directory: &Path,
    ) -> bool {
        self.pane_view(pane_id)
            .is_some_and(|pane| pane.current_directory() != Some(directory))
    }

    /// 所有悬停状态变化后的统一收敛点。`hover` 是 (pane, 目录路径, 来源):
    /// iced hover 路径由 `handle_entry_hovered` / `handle_file_drag_entry_hovered_in_pane`
    /// 传入目录条目,原生 dnd 路径由布局快照命中结果传入条目或面包屑
    /// 段落,面包屑消息由 `handle_breadcrumb_drop_target_hovered` 传入。
    /// 传 None(移开/非目录条目/空白/侧边栏/标签页/清理)即清除候选。
    ///
    /// 不变量:候选存在 ⟺ 拖拽中且被悬停 pane(任意接受拖放的 pane,
    /// 含跨 pane 悬停)悬停着 spring 资格目录;同目录同 pane 同来源的
    /// 重复收敛保持计时起点,其余重置。
    pub(super) fn note_file_drag_spring_hover(
        &mut self,
        hover: Option<(BrowserPaneId, PathBuf, FileDragSpringSource)>,
    ) {
        let candidate = hover
            .filter(|(pane_id, _, _)| self.pane_accepts_file_drag(*pane_id))
            .filter(|_| self.file_drag_spring_is_armed())
            .filter(|(pane_id, directory, source)| match source {
                FileDragSpringSource::Entry => self.file_drag_spring_open_allowed(directory),
                FileDragSpringSource::Breadcrumb => {
                    self.file_drag_spring_open_allowed(directory)
                        && self.file_drag_spring_breadcrumb_allowed(*pane_id, directory)
                }
            })
            .map(|(pane_id, directory, source)| FileDragSpringHover {
                directory,
                pane_id,
                source,
                since: Instant::now(),
                fired: false,
            });
        let unchanged = match (&self.file_drag_spring_hover, &candidate) {
            (Some(current), Some(next)) => {
                current.directory == next.directory
                    && current.pane_id == next.pane_id
                    && current.source == next.source
            }
            _ => false,
        };
        if !unchanged {
            self.file_drag_spring_hover = candidate;
        }
    }

    /// 到点触发:列表/大图直接进目录(与双击同路径,历史入栈),多栏
    /// 在下一栏打开(与双击/按住打开同路径)。跨 pane 候选先激活被悬停
    /// pane——导航状态(current_dir/历史/多栏链)属于该 pane,激活与
    /// 点击进入同路。打开属于拖拽中途的目录变化,落点布局过期由 stale
    /// 标记置位、后续 tick 消化重测(导航加载完成再置一次),否则松手
    /// 会按旧快照解析落点。
    ///
    /// 触发只置 fired 不清候选:悬停未离开时布局重测会原样重建同一
    /// 目录的候选,清掉会导致每过一个阈值重复触发;同一次悬停仅触发
    /// 一次由 fired 状态表达,移开(note 收到 None)才允许重新计时。
    pub(in crate::app) fn handle_file_drag_spring_open_tick(&mut self) -> Task<Message> {
        let Some(current) = self.file_drag_spring_hover.clone() else {
            return Task::none();
        };
        if !self.file_drag_spring_is_armed() {
            // 拖拽会话已终结:候选是悬停态的衍生,滞留即清(下个 tick 兜底)。
            self.file_drag_spring_hover = None;
            return Task::none();
        }
        // 条目内容变化(spring 导航加载完成/watcher/元数据落地)后布局
        // 过期:先重测,等新布局 Ready 后 refresh 恢复悬停高亮与链式候选。
        if self.file_drop_layout_stale {
            self.file_drop_layout_stale = false;
            return self.remeasure_active_file_drop_layout();
        }
        // 候选 pane 在拖拽中途消失(窗格合并等):候选随 pane 失效。
        if !self.pane_accepts_file_drag(current.pane_id) {
            self.file_drag_spring_hover = None;
            return Task::none();
        }
        if current.fired || current.since.elapsed() < FILE_DRAG_SPRING_OPEN_DELAY {
            return Task::none();
        }
        let mut fired = current.clone();
        fired.fired = true;
        self.file_drag_spring_hover = Some(fired);
        if current.pane_id != self.active_pane_id() {
            self.activate_pane(current.pane_id);
        }
        let columns_mode = self
            .pane_view(current.pane_id)
            .is_some_and(|pane| pane.view_mode == BrowserViewMode::Columns);
        match current.source {
            // 面包屑:直接按记录历史导航回该级,继续拖(面包屑目录不在
            // 条目集里,不能走 activate_path)。
            FileDragSpringSource::Breadcrumb => {
                self.navigate_to(current.directory, NavigationMode::RecordHistory)
            }
            FileDragSpringSource::Entry if columns_mode => {
                // 先延伸 deepest 并写回链快照:open_column_for_directory 内部
                // 的 focus_latest_column 数的是拖拽中的冻结快照,顺序反了会
                // 滚不到新栏。
                self.set_deepest_open_column_directory(Some(current.directory.clone()));
                self.refresh_file_drag_column_chain_snapshot(current.pane_id);
                self.open_column_for_directory(current.directory)
            }
            FileDragSpringSource::Entry => self.activate_path(current.directory),
        }
    }

    /// 拖拽期间多栏链由 `source_column_directories` 快照冻结(拖拽预览
    /// 与落点稳定的不变量);spring 开栏是唯一的拖拽中途扩链,且只在
    /// 链尾追加(deepest 延伸),已有栏位置与预览偏移不受影响——把重算
    /// 后的链写回快照,新栏才会出现在拖拽中的视图里。
    fn refresh_file_drag_column_chain_snapshot(&mut self, pane_id: BrowserPaneId) {
        let snapshot_applies = self.pane_view(pane_id).is_some_and(|pane| {
            self.file_drag.as_ref().is_some_and(|drag| {
                drag.source_pane_id == pane_id
                    && drag.source_tab_id == pane.active_tab_id
                    && !drag.column_directories_snapshot.is_empty()
            })
        });
        if !snapshot_applies {
            return;
        }
        // 不能用 column_directories(self):拖拽中它返回的正是冻结快照,
        // 写回等于没变。按同一展开规则取 deepest 更新后的活链。
        let tab = self.tab();
        let Some(current_directory) = tab.current_directory() else {
            return;
        };
        let mut chain = vec![current_directory.to_path_buf()];
        if let Some(open_directory) = &tab.deepest_open_column_directory {
            crate::three_column_view::append_column_directory_chain(
                &mut chain,
                current_directory,
                open_directory,
            );
        }
        if let Some(drag) = &mut self.file_drag {
            drag.column_directories_snapshot = chain;
        }
    }

}

#[cfg(test)]
mod tests {
    
    

    
    

    
    
    
    
    

}
