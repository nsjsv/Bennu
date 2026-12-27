//! 搜索结果上方的筛选条：一排小按钮（范围、类型、找名字还是连内容、时间、大小、标签、正则），每个写着现在的值，
//! 改过的亮着；点开是菜单。后面是结果数、提示、关闭。按钮上的字来自 `search_filter_labels`。
//! 自定义后缀、自定义大小要打字：菜单（另一块弹出面）里放不了输入框，选了「自定义…」以后按钮下面弹出只有输入框
//! 的小面板（用户 2026-12-18 定的）。

use std::time::Duration;

use bennu_theme::icons::IconSymbol;
use file_search::{SearchMatchMode, SearchTextScope, TagFilter};
use tondo_ui::{
    button, column, container, delayed, fill, icon, icon_button, menu_button, menu_item, popover,
    progress_ring, row, separator, text, text_input, tooltip, wrap, Align, Corner, Edges, Element,
    MenuItem, TextSize, Tone,
};

use super::MainShell;
use crate::model::{
    BrowserPaneId, Message, SearchDateField, SearchDatePreset, SearchFilterPick, SearchSizePreset,
    SearchWorkspaceState,
};
use crate::search_filter_labels::{
    result_count_label, search_notices, tags_label, text_scope_label, time_label, types_label,
};
use crate::tondo_theme::tag_dot;

const FILTER_ICON: f32 = 14.0;
/// 搜了多久还没完才转圈：打一个字就搜一次，快的不闪。
const WORKING_DELAY: Duration = Duration::from_millis(300);
/// 要打字的小面板多宽（逻辑像素）。
const PANEL_WIDTH: f32 = 240.0;

/// 筛选条上要打字的小面板。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FilterPanel {
    /// 自定义后缀，挂在「类型」下面。
    Extensions,
    /// 自定义大小的最小、最大，挂在「大小」下面。
    Size,
}

pub(super) fn search_bar(
    shell: &MainShell,
    pane: BrowserPaneId,
    search: &SearchWorkspaceState,
    results: usize,
) -> Element<MainShell> {
    let browser = &shell.browser;
    let filters = &search.filters;
    let type_order = browser
        .user_config()
        .context_menus
        .search_entry_type_items();
    let regex = filters.match_mode == SearchMatchMode::Regex;
    let mut parts = vec![
        filter(
            shell,
            pane,
            Some(IconSymbol::Search),
            search.root.selected_scope().label(),
            false,
            scope_menu,
        ),
        with_panel(
            (shell, pane),
            search,
            FilterPanel::Extensions,
            filter(
                shell,
                pane,
                Some(IconSymbol::File),
                types_label(filters, &type_order),
                !filters.selected_entry_types.is_empty() || filters.custom_extensions_are_active(),
                types_menu,
            ),
        ),
    ];
    // 正则只在名字上找：固定写「仅文件名」，不能改。
    parts.push(match regex {
        true => face(
            shell,
            None,
            text_scope_label(SearchTextScope::NameOnly),
            false,
        ),
        false => filter(
            shell,
            pane,
            None,
            text_scope_label(filters.text_scope),
            filters.text_scope != SearchTextScope::NameAndContent,
            text_scope_menu,
        ),
    });
    parts.push(filter(
        shell,
        pane,
        Some(IconSymbol::History),
        time_label(filters),
        filters.date_preset != SearchDatePreset::Any,
        time_menu,
    ));
    parts.push(with_panel(
        (shell, pane),
        search,
        FilterPanel::Size,
        filter(
            shell,
            pane,
            Some(IconSymbol::HardDrive),
            filters.size_preset.label(),
            filters.size_preset != SearchSizePreset::Any,
            size_menu,
        ),
    ));
    // 看着标签时它们在上面自己那一条里；一个标签都没有、也没在筛的时候不出现。
    let in_tag_bar = search.tags_view().is_some();
    if !in_tag_bar && (!browser.all_tags.is_empty() || !filters.tags.is_empty()) {
        parts.push(filter(
            shell,
            pane,
            Some(IconSymbol::Tag),
            tags_label(&filters.tags).unwrap_or_else(|| tr!("Tags")),
            !filters.tags.is_empty(),
            tags_menu,
        ));
    }
    parts.push(
        tooltip(
            icon_button(shell.pictures.symbol(IconSymbol::Regex))
                .toggled(regex)
                .on_press(move |shell: &mut MainShell| {
                    act(shell, pane, Message::SearchRegexToggled)
                }),
            tr!("Regex"),
        )
        .into(),
    );
    if search.is_filtered() {
        parts.push(
            button(tr!("Reset filters"))
                .plain()
                .on_press(move |shell: &mut MainShell| {
                    act(shell, pane, Message::SearchFiltersReset)
                })
                .into(),
        );
    }
    if let Some(count) = result_count_label(search, results) {
        parts.push(text(count).size(TextSize::Caption).tone(Tone::Muted).into());
    }
    let notices = search_notices(search, results);
    if !notices.is_empty() {
        let warning = tooltip(
            icon(shell.pictures.symbol(IconSymbol::TriangleAlert))
                .size(FILTER_ICON)
                .tone(Tone::Danger),
            notices.join("\n"),
        );
        // 前面的结果数时有时无，按位置对会当成新的，又淡入一遍。
        parts.push(Element::from(warning).key("警示"));
    }
    // 排在最后：露面、收起都不挤别的。
    if search.window.is_loading {
        let working = progress_ring(None).size(FILTER_ICON);
        parts.push(delayed(working, WORKING_DELAY).into());
    }
    let close = tooltip(
        icon_button(shell.pictures.symbol(IconSymbol::Close)).on_press(
            move |shell: &mut MainShell| act(shell, pane, Message::SearchWorkspaceClosed),
        ),
        tr!("Close search"),
    );
    row![container(wrap(parts).gap(6.0)).width(fill()), close,]
        .gap(10.0)
        .align(Align::Start)
        .padding(Edges {
            top: 6.0,
            bottom: 6.0,
            left: 4.0,
            right: 4.0,
        })
        .width(fill())
        .into()
}

/// 带当前值的筛选按钮，点开是 `items` 给的菜单。
fn filter(
    shell: &MainShell,
    pane: BrowserPaneId,
    symbol: Option<IconSymbol>,
    label: String,
    active: bool,
    items: fn(&MainShell, BrowserPaneId) -> Vec<MenuItem<MainShell>>,
) -> Element<MainShell> {
    menu_button(face(shell, symbol, label, active), move |shell| {
        items(shell, pane)
    })
    .into()
}

/// 按钮的样子：图标、当前值、往下的小箭头；改过的垫一层淡的强调色。
pub(super) fn face(
    shell: &MainShell,
    symbol: Option<IconSymbol>,
    label: String,
    active: bool,
) -> Element<MainShell> {
    let tone = match active {
        true => Tone::OnAccentSoft,
        false => Tone::Text,
    };
    let mut parts: Vec<Element<MainShell>> = Vec::new();
    if let Some(symbol) = symbol {
        parts.push(
            icon(shell.pictures.symbol(symbol))
                .size(FILTER_ICON)
                .tone(tone)
                .into(),
        );
    }
    parts.push(text(label).size(TextSize::Caption).tone(tone).into());
    parts.push(
        icon(tondo_ui::Icon::ChevronDown)
            .size(FILTER_ICON - 2.0)
            .tone(Tone::Muted)
            .into(),
    );
    let face = container(row(parts).gap(5.0).align(Align::Center).padding(Edges {
        top: 5.0,
        bottom: 5.0,
        left: 9.0,
        right: 9.0,
    }))
    .corner(Corner::Control);
    match active {
        true => face.background(Tone::AccentSoft).into(),
        false => face.border(Tone::Outline, 1.0).into(),
    }
}

/// `button` 下面挂着 `panel` 那块小面板（这一次搜索里开着的话）：在外面按了、回车、Esc 都收起。
fn with_panel(
    (shell, pane): (&MainShell, BrowserPaneId),
    search: &SearchWorkspaceState,
    panel: FilterPanel,
    button: Element<MainShell>,
) -> Element<MainShell> {
    let open = shell.filter_panel == Some((search.session_id(), panel));
    let content = open.then(|| match panel {
        FilterPanel::Extensions => column![
            caption(tr!("Custom extensions")),
            field(
                pane,
                &search.filters.custom_extensions,
                tr!("e.g. pdf, docx"),
                Message::SearchCustomExtensionsChanged,
            )
            .focused(true),
        ],
        FilterPanel::Size => column![
            caption(tr!("Min size")),
            field(
                pane,
                &search.filters.custom_size_min,
                tr!("e.g. 10 MiB"),
                Message::SearchCustomSizeMinChanged,
            )
            .focused(true),
            caption(tr!("Max size")),
            field(
                pane,
                &search.filters.custom_size_max,
                tr!("e.g. 2 GiB"),
                Message::SearchCustomSizeMaxChanged,
            ),
        ],
    });
    let content = content.map(|fields| fields.gap(6.0).width(PANEL_WIDTH).into());
    popover(button, content).on_dismiss(close_panel).into()
}

fn caption(label: String) -> Element<MainShell> {
    text(label).size(TextSize::Caption).tone(Tone::Muted).into()
}

/// 小面板里的一个输入框：打的字交给状态机，回车、Esc 收起面板。
fn field(
    pane: BrowserPaneId,
    value: &str,
    placeholder: String,
    changed: fn(String) -> Message,
) -> tondo_ui::TextInput<MainShell> {
    text_input(value)
        .placeholder(placeholder)
        .on_change(move |shell: &mut MainShell, typed| act(shell, pane, changed(typed)))
        .on_submit(close_panel)
        .on_cancel(close_panel)
        .width(fill())
}

fn open_panel(shell: &mut MainShell, pane: BrowserPaneId, panel: FilterPanel) {
    let search = searching(shell, pane).session_id();
    shell.filter_panel = Some((search, panel));
}

fn close_panel(shell: &mut MainShell) {
    shell.filter_panel = None;
}

/// 筛选条说的是它自己那个窗格的搜索：分屏时可能不是正用着的那一边。只在搜索开着时画，菜单开着时也是。
pub(super) fn searching(shell: &MainShell, pane: BrowserPaneId) -> &SearchWorkspaceState {
    let search = shell.browser.pane_tab(pane).open_search();
    search.expect("筛选条只在搜索开着时画")
}

/// 状态机改的是正用着的窗格的搜索：先把这一边换成正用着的。
pub(super) fn act(shell: &mut MainShell, pane: BrowserPaneId, message: Message) {
    shell.dispatch(Message::PaneFocused(pane));
    shell.dispatch(message);
}

/// 菜单里选了一档：开着的要打字的小面板收起（菜单挂在它的按钮上，按菜单不算按在面板外面）。
fn pick(
    pane: BrowserPaneId,
    label: String,
    checked: bool,
    message: Message,
) -> MenuItem<MainShell> {
    menu_item(label)
        .checked(checked)
        .on_press(move |shell: &mut MainShell| {
            close_panel(shell);
            act(shell, pane, message.clone());
        })
}

/// 在哪儿找。「上次位置」后面写是哪个文件夹。
fn scope_menu(shell: &MainShell, pane: BrowserPaneId) -> Vec<MenuItem<MainShell>> {
    let search = searching(shell, pane);
    let selected = search.root.selected_scope();
    let last = search.root.last_location_directory();
    search
        .root
        .available_scopes()
        .into_iter()
        .map(|scope| {
            let label = match (
                scope == crate::model::SearchDirectoryScope::LastLocation,
                last,
            ) {
                (true, Some(directory)) => format!("{} · {}", scope.label(), directory.display()),
                _ => scope.label(),
            };
            pick(
                pane,
                label,
                scope == selected,
                Message::SearchFilterPicked(SearchFilterPick::Scope(scope)),
            )
        })
        .collect()
}

/// 选几种类型；最后是自己打后缀（在用着时打勾），选了在按钮下面弹出输入框。
fn types_menu(shell: &MainShell, pane: BrowserPaneId) -> Vec<MenuItem<MainShell>> {
    let browser = &shell.browser;
    let search = searching(shell, pane);
    let mut items: Vec<MenuItem<MainShell>> = browser
        .user_config()
        .context_menus
        .search_entry_type_items()
        .into_iter()
        .map(|entry_type| {
            pick(
                pane,
                entry_type.label(),
                search.filters.entry_type_is_selected(entry_type),
                Message::SearchEntryTypeToggled(entry_type),
            )
        })
        .collect();
    items.push(separator());
    items.push(
        menu_item(tr!("Custom extensions…"))
            .checked(search.filters.custom_extensions_are_active())
            .on_press(move |shell: &mut MainShell| {
                open_panel(shell, pane, FilterPanel::Extensions);
            }),
    );
    items
}

fn text_scope_menu(shell: &MainShell, pane: BrowserPaneId) -> Vec<MenuItem<MainShell>> {
    let search = searching(shell, pane);
    [SearchTextScope::NameAndContent, SearchTextScope::NameOnly]
        .into_iter()
        .map(|scope| {
            pick(
                pane,
                text_scope_label(scope),
                scope == search.filters.text_scope,
                Message::SearchFilterPicked(SearchFilterPick::TextScope(scope)),
            )
        })
        .collect()
}

/// 先选按哪个时间（修改、创建、访问），再选多近。
fn time_menu(shell: &MainShell, pane: BrowserPaneId) -> Vec<MenuItem<MainShell>> {
    let search = searching(shell, pane);
    let filters = &search.filters;
    let mut items: Vec<MenuItem<MainShell>> = SearchDateField::ALL
        .into_iter()
        .map(|field| {
            pick(
                pane,
                field.label(),
                field == filters.date_field,
                Message::SearchDateFieldSelected(field),
            )
        })
        .collect();
    items.push(separator());
    items.extend(SearchDatePreset::ALL.into_iter().map(|preset| {
        pick(
            pane,
            preset.label(),
            preset == filters.date_preset,
            Message::SearchFilterPicked(SearchFilterPick::DatePreset(preset)),
        )
    }));
    items
}

/// 大小的几档；选「自定义」在按钮下面弹出最小、最大两个输入框（已经是自定义时再选一次是改它）。
fn size_menu(shell: &MainShell, pane: BrowserPaneId) -> Vec<MenuItem<MainShell>> {
    let search = searching(shell, pane);
    SearchSizePreset::ALL
        .into_iter()
        .map(|preset| {
            let item = pick(
                pane,
                preset.label(),
                preset == search.filters.size_preset,
                Message::SearchFilterPicked(SearchFilterPick::Size(preset)),
            );
            if preset != SearchSizePreset::Custom {
                return item;
            }
            item.on_press(move |shell: &mut MainShell| {
                let custom = SearchFilterPick::Size(SearchSizePreset::Custom);
                act(shell, pane, Message::SearchFilterPicked(custom));
                open_panel(shell, pane, FilterPanel::Size);
            })
        })
        .collect()
}

/// 全部标签，点一个加上（都要有）、去掉；「不要有」的画横。
fn tags_menu(shell: &MainShell, pane: BrowserPaneId) -> Vec<MenuItem<MainShell>> {
    let filters = &searching(shell, pane).filters.tags;
    let mut choices: Vec<TagFilter> = shell
        .browser
        .all_tags
        .iter()
        .map(|tag| TagFilter {
            name: tag.name.as_str().to_owned(),
            color: Some(tag.color),
        })
        .collect();
    // 只写了名字的（哪种颜色都算）、清单里没有的，在筛着就也列出来。
    for tag in filters.wanted.iter().chain(&filters.unwanted) {
        if !choices.iter().any(|choice| choice.same_tag(tag)) {
            choices.push(tag.clone());
        }
    }
    let choices = choices.into_iter().map(|tag| {
        let wanted = filters.wants(&tag);
        let label = match tag.color {
            Some(_) => tag.name.clone(),
            None => format!("{} · {}", tag.name, tr!("Any color")),
        };
        let item = pick(pane, label, wanted, Message::SearchTagToggled(tag.clone()));
        let item = match tag.color {
            Some(color) => item.dot(tag_dot(color)),
            None => item,
        };
        match filters.uses(&tag) && !wanted {
            true => item.mixed(),
            false => item,
        }
    });
    choices.collect()
}
