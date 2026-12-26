//! 动手做事时作用在哪几个上（看得见的选中项，按显示的先后），和它们合起来是什么：菜单里出现哪几项、对得上哪些
//! 动作都按后者。

use std::cell::RefCell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use file_core::mime::TypeName;
use file_core::{DirectoryEntry, EntryMetadata, FileKind};

use crate::app::convert::may_be_convertible;
use crate::app::panes::BrowserPaneView;
use crate::app::FileBrowser;
use crate::model::{
    outermost_paths, BrowserPaneId, BrowserViewMode, DirectoryEntrySnapshot, Message,
    OperationTargets, SelectedPaths,
};
use crate::task::Task;

/// 作用的那几个合起来是什么。全选几万个时一个菜单里十来处要问，看一遍就全定下来。
#[derive(Debug, Default)]
pub(in crate::app) struct SelectionTraits {
    pub(in crate::app) count: usize,
    /// 都在同一个文件夹里（一个都没有时也算）。
    pub(in crate::app) same_folder: bool,
    pub(in crate::app) some_on_network: bool,
    pub(in crate::app) some_local: bool,
    pub(in crate::app) some_convertible: bool,
    pub(in crate::app) some_archives: bool,
    /// 有哪几种类型，各算一次；文件夹是 `None`。
    pub(in crate::app) types: Vec<Option<TypeName>>,
}

impl SelectionTraits {
    fn of(targets: &OperationTargets, network_mounts: &[PathBuf]) -> Self {
        let on_network = |path: &Path| network_mounts.iter().any(|mount| path.starts_with(mount));
        let mut traits = Self {
            count: targets.len(),
            same_folder: true,
            ..Self::default()
        };
        let first = targets.entries().next();
        let mut folder = first.and_then(|entry| entry.path().parent());
        let mut folder_on_network = folder.is_some_and(on_network);
        for entry in targets.entries() {
            let parent = entry.path().parent();
            if parent.map(Path::as_os_str) != folder.map(Path::as_os_str) {
                traits.same_folder = false;
                folder = parent;
                folder_on_network = parent.is_some_and(on_network);
            }
            let is_folder = entry.followed_kind() == FileKind::Directory;
            // 文件夹自己可能就是挂上网络位置的地方。
            match folder_on_network || (is_folder && on_network(entry.path())) {
                true => traits.some_on_network = true,
                false => traits.some_local = true,
            }
            traits.some_convertible |= !is_folder && may_be_convertible(entry.media_by_name());
            traits.some_archives |= !is_folder && entry.archive_kind().is_some();
            let kind = (!is_folder).then(|| entry.type_by_name());
            if !traits.types.contains(&kind) {
                traits.types.push(kind);
            }
        }
        traits
    }
}

/// 选中的一多就在后台先看一遍：等按右键才看，十万个要卡几十毫秒。
const MANY: usize = 2_000;

/// 上次算的那一份和它依据的东西：菜单开着时每次重新描述都要问。
#[derive(Default)]
pub(in crate::app) struct SelectionTraitsCache {
    known: RefCell<Option<ComputedTraits>>,
    /// 后台正看着一遍。同时只看一遍，看完时选中又变了就再看一遍。
    looking: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct ComputedTraits {
    source: TraitsSource,
    focus: Option<PathBuf>,
    traits: Arc<SelectionTraits>,
}

impl ComputedTraits {
    /// 一个以上的一定是选中的，和焦点在哪一个上无关。
    fn hold_for(&self, source: &TraitsSource, focus: Option<&PathBuf>) -> bool {
        self.source == *source && (self.traits.count > 1 || self.focus.as_ref() == focus)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TraitsSource {
    pane: BrowserPaneId,
    tab: usize,
    lookup: u64,
    selection: u64,
    /// 链接指向什么补上了，它算文件还是文件夹会变。
    metadata: u64,
    network_mounts: Vec<PathBuf>,
}

impl FileBrowser {
    fn traits_source(&self) -> TraitsSource {
        let pane = self
            .pane_view(self.active_pane_id())
            .expect("活动窗格一直在");
        TraitsSource {
            pane: pane.id,
            tab: pane.active_tab_id,
            lookup: self.selection_lookup_fingerprint(pane),
            selection: pane.selected_paths.revision(),
            metadata: self.entry_metadata_revision,
            network_mounts: self.network_mounts(),
        }
    }

    pub(in crate::app) fn selection_traits(&self) -> Arc<SelectionTraits> {
        let source = self.traits_source();
        let focus = self.tab().selected.as_ref();
        if let Some(known) = &*self.selection_traits.known.borrow() {
            if known.hold_for(&source, focus) {
                return Arc::clone(&known.traits);
            }
        }
        let traits = SelectionTraits::of(&self.operation_targets(), &source.network_mounts);
        let traits = Arc::new(traits);
        self.selection_traits.known.replace(Some(ComputedTraits {
            source,
            focus: focus.cloned(),
            traits: Arc::clone(&traits),
        }));
        traits
    }

    /// 选中了很多、后台还没看完它们合起来是什么。
    pub(crate) fn many_chosen_not_looked_at(&self) -> bool {
        self.tab().selected_paths.len() >= MANY && {
            let (source, focus) = (self.traits_source(), self.tab().selected.as_ref());
            let known = self.selection_traits.known.borrow();
            !known
                .as_ref()
                .is_some_and(|known| known.hold_for(&source, focus))
        }
    }

    /// `update` 出口：选中了很多就让后台看一遍它们合起来是什么。
    pub(in crate::app) fn look_at_many_chosen(&mut self) -> Task<Message> {
        if self.selection_traits.looking || !self.many_chosen_not_looked_at() {
            return Task::none();
        }
        self.selection_traits.looking = true;
        let (source, focus) = (self.traits_source(), self.tab().selected.clone());
        let targets = self.operation_targets();
        Task::perform(
            async move {
                ComputedTraits {
                    traits: Arc::new(SelectionTraits::of(&targets, &source.network_mounts)),
                    source,
                    focus,
                }
            },
            Message::SelectionTraitsComputed,
        )
    }

    pub(in crate::app) fn accept_selection_traits(&mut self, computed: ComputedTraits) {
        self.selection_traits.looking = false;
        self.selection_traits.known.replace(Some(computed));
    }

    /// 作用在哪几个上：看得见的选中项，按显示的先后；一个都没有时是焦点那一个，没加载到的按普通文件算。
    pub(crate) fn operation_targets(&self) -> OperationTargets {
        let mut targets = self.targets_chosen_in_view();
        if !targets.is_empty() {
            return targets;
        }
        if let Some(path) = &self.tab().selected {
            let focus = self.entry_for_path(path).cloned().unwrap_or_else(|| {
                DirectoryEntry::new(
                    path.clone(),
                    FileKind::File,
                    EntryMetadata::default(),
                    false,
                )
            });
            targets.push(&vec![focus].into(), 0..1);
        }
        targets
    }

    pub(crate) fn selected_paths_for_operation(&self) -> Vec<PathBuf> {
        self.operation_targets().paths()
    }

    /// 整个搬走、删掉、压缩、发出去用的：选中的文件夹里又选中的不单独算。
    pub(in crate::app) fn outermost_selected_paths(&self) -> Vec<PathBuf> {
        outermost_paths(self.selected_paths_for_operation())
    }

    fn targets_chosen_in_view(&self) -> OperationTargets {
        let Some(pane) = self.pane_view(self.active_pane_id()) else {
            return OperationTargets::default();
        };
        let chosen = &self.tab().selected_paths;
        match pane.view_mode {
            BrowserViewMode::List | BrowserViewMode::Icons | BrowserViewMode::Gallery => {
                let rows = self.list_items(pane.id);
                rows.item_targets(pane, &rows.selected_items(pane, chosen))
            }
            BrowserViewMode::Columns => {
                let mut targets = OperationTargets::default();
                push_chosen_in_columns(pane, chosen, pane.entries, &mut targets);
                targets
            }
        }
    }
}

/// 一栏里选中的，按先后；开着的文件夹里选中的紧跟在它后面。
fn push_chosen_in_columns(
    pane: BrowserPaneView<'_>,
    chosen: &SelectedPaths,
    column: &DirectoryEntrySnapshot,
    targets: &mut OperationTargets,
) {
    let mut open: Vec<(usize, &DirectoryEntrySnapshot)> = pane
        .expanded_directories
        .iter()
        .filter(|(_, folder)| folder.status.has_listing())
        .filter_map(|(path, folder)| Some((column.position(path)?, &folder.entries)))
        .collect();
    open.sort_unstable_by_key(|(position, _)| *position);
    let mut ranges = chosen.ranges_in(column);
    ranges.sort_unstable_by_key(|range| range.start);
    let mut done = 0;
    let mut push_until = |end: usize, targets: &mut OperationTargets| {
        let first = ranges.partition_point(|range| range.end <= done);
        for Range { start, end: stop } in &ranges[first..] {
            if *start >= end {
                break;
            }
            targets.push(column, (*start).max(done)..(*stop).min(end));
        }
        done = end;
    };
    for (position, inside) in open {
        push_until(position + 1, targets);
        push_chosen_in_columns(pane, chosen, inside, targets);
    }
    push_until(column.len(), targets);
}
