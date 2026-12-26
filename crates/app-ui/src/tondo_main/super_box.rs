//! 超级输入框：开着时在内容区顶上、正中，盖住下面的东西。上面是输入框（有模式时前面是模式的胶囊），下面是结果，
//! 命令模式再往下是输出。行、选中、建议都由状态机算好，这里只画。
//!
//! 键：上下键、回车、Tab、Ctrl+F、Ctrl+S、Ctrl+回车输入框不用，往上交给状态机（[`MainShell::shortcut`]，Tab 在
//! 框开着时也交）；Esc 输入框自己接，收起框；光标已经在最后时按 → 或 End 收下建议（输入框报上来，
//! 见 `on_past_end`），Ctrl+F 也行。建议不是淡淡地接在打的字后面，是框右边一截灰字。

use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use bennu_preview::entry_icons::{path_entry_icon, EntryIcon};
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::IconSymbol;
use tondo_ui::{
    button, container, fill, gathering, icon, item, paragraph, popover, rich_text, row, scroll,
    space, span, text, text_input, wrap, Align, Corner, Edges, Element, TextSize, Tone,
};

use super::MainShell;
use crate::app::SuperBoxMessage;
use crate::formatting::format_system_time;
use crate::model::Message;
use crate::search_result_text::home_relative_text;
use crate::super_box::{
    read_history, BoxMode, BoxRow, Exit, FindStatus, NewEntry, RunEnd, RunState, SuperBox, TabList,
};

/// 框多宽、框里的图标多大（逻辑像素）。
const WIDTH: f32 = 560.0;
const ICON: f32 = 16.0;
/// 输出不超过这么多行就直接排开，再多就放进这么高的滚动区。跑的时候显示最后这么多行。
const OUTPUT_LINES_WITHOUT_SCROLLING: usize = 12;
const OUTPUT_SCROLL_HEIGHT: f32 = 240.0;
/// 改名那一行最多写出几个「旧 → 新」；Tab 最多列出这么多个候选，再多写「…」。
const RENAMES_SHOWN: usize = 3;
const CHOICES_SHOWN: usize = 40;

fn send(message: SuperBoxMessage) -> Message {
    Message::SuperBox(message)
}

/// 工具栏下面一条看不见、不占高的：框开着时从它下面弹出来。框外面按了、Esc 是收起。
pub(super) fn super_box(shell: &MainShell) -> Element<MainShell> {
    let panel = shell
        .browser
        .super_box
        .as_ref()
        .map(|super_box| panel(shell, super_box));
    let anchor = popover(space(WIDTH, 0), panel)
        .on_dismiss(|shell: &mut MainShell| shell.dispatch(Message::DismissFloating));
    row![space(fill(), 0), anchor, space(fill(), 0)]
        .width(fill())
        .into()
}

fn panel<'a>(shell: &'a MainShell, super_box: &'a SuperBox) -> Element<MainShell> {
    let browser = &shell.browser;
    let mut parts = vec![field(super_box)];
    let names = super_box.tab_list().map(tab_list);
    parts.extend(names.map(|names| names.key("补全")));
    let notice = super_box.notice().map(|notice| problem(notice.to_owned()));
    parts.extend(notice.map(|notice| notice.key("提示")));
    let rows = super_box.rows();
    let context = RowContext {
        home: &browser.home_dir,
        folder: browser.tab().current_directory(),
        selected_items: browser.tab().selected_paths.len(),
        icons: browser.user_config().file_icon_style,
    };
    let results = match rows.is_empty() {
        // 说明长了折行，不截掉。
        true => container(
            tondo_ui::paragraph(empty_hint(super_box))
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .width(fill()),
        )
        .padding(8)
        .width(fill())
        .into(),
        false => {
            let result = |(index, row)| {
                let selected = super_box.selected() == Some(index);
                result_row(shell, super_box, index, row, selected, &context)
            };
            let results = rows.iter().enumerate().map(result).collect();
            tondo_ui::column(results).gap(6.0).width(fill()).into()
        }
    };
    // 一边打字一边变的结果马上换，不加动画：眼睛追着打的字走。
    parts.push(results);
    // 命令模式：这次跑的那条的结果；没跑过时，选中的那条历史上次的结果。
    if let Some(run) = super_box.run() {
        parts.push(match &run.state {
            RunState::Running => running(shell, &run.command, run.session).key("在跑"),
            RunState::Ended(end) => ended(None, end).key("跑完"),
        });
    } else if let Some((BoxMode::Shell, command)) =
        super_box.selected_row().and_then(|row| match row {
            BoxRow::History(entry) => Some(read_history(entry)),
            _ => None,
        })
    {
        if let Some(past) = browser.super_box_commands.past(command) {
            let at = UNIX_EPOCH + Duration::from_millis(past.at_ms.max(0) as u64);
            let when = tr!("Last run %1", format_system_time(at));
            parts.push(ended(Some(when), &past.end).key("上次"));
        }
    }
    container(gathering(parts).gap(6.0)).width(WIDTH).into()
}

/// 输入框：打了标签时前面是那个模式的胶囊（默认模式没有），后面是建议的那截灰字。框开着时它一直拿着焦点。
fn field(super_box: &SuperBox) -> Element<MainShell> {
    let mode = super_box.mode();
    let input = text_input(super_box.input())
        .placeholder(placeholder(mode))
        .focused(true)
        .on_change(|shell: &mut MainShell, text| {
            shell.dispatch(send(SuperBoxMessage::InputChanged(text)));
        })
        .on_cancel(|shell: &mut MainShell| shell.dispatch(Message::DismissFloating))
        // 空的又变成空的：状态机据此删掉模式的胶囊。
        .on_backspace_when_empty(|shell: &mut MainShell| {
            shell.dispatch(send(SuperBoxMessage::InputChanged(String::new())));
        })
        // 光标在最后按 → 或 End：收下接在后面的建议。状态机认的是这个键，照它按下时那样交过去。
        .on_past_end(|shell: &mut MainShell| {
            let right = bennu_ui_types::keyboard::Key::Named(
                bennu_ui_types::keyboard::key::Named::ArrowRight,
            );
            shell.dispatch(Message::KeyboardKeyPressed {
                key: right.clone(),
                modified_key: right,
                modifiers: bennu_ui_types::keyboard::Modifiers::empty(),
            });
        })
        .width(fill());
    let mut parts = Vec::new();
    if super_box.shows_tag(mode) {
        parts.push(chip(mode));
    }
    parts.push(input.into());
    parts.extend(
        super_box
            .suggestion()
            .filter(|suggestion| !suggestion.is_empty())
            .map(|suggestion| muted(suggestion.to_owned())),
    );
    row(parts)
        .gap(6.0)
        .align(Align::Center)
        .width(fill())
        .into()
}

/// 模式的胶囊：输入框前面、混在一起的历史行前面。
fn chip(mode: BoxMode) -> Element<MainShell> {
    container(
        text(mode.label())
            .size(TextSize::Caption)
            .tone(Tone::AccentInk),
    )
    .padding(Edges::symmetric(1.0, 8.0))
    .background(Tone::AccentSoft)
    .corner(Corner::Round)
    .into()
}

/// Tab 列出来的：补不动的名字，或者框空着时能打的标签；再按 Tab 换到的那个是亮的。
fn tab_list(list: &TabList) -> Element<MainShell> {
    let (names, chosen): (Vec<String>, Option<usize>) = match list {
        TabList::Names(choices) => (
            choices
                .candidates
                .iter()
                .take(CHOICES_SHOWN)
                .map(|candidate| match candidate.is_dir {
                    true => format!("{}/", candidate.name),
                    false => candidate.name.clone(),
                })
                .collect(),
            choices.chosen,
        ),
        TabList::Tags { tags, chosen } => (
            tags.iter()
                .map(|mode| match mode.tag() {
                    Some(tag) => format!("{} {tag}", mode.label()),
                    None => mode.label(),
                })
                .collect(),
            *chosen,
        ),
    };
    let more = matches!(list, TabList::Names(choices) if choices.candidates.len() > CHOICES_SHOWN);
    let mut chips: Vec<Element<MainShell>> = names
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            let chip = container(text(name).size(TextSize::Caption))
                .padding(Edges::symmetric(1.0, 6.0))
                .corner(Corner::Round);
            match chosen == Some(index) {
                true => chip.background(Tone::AccentSoft).into(),
                false => chip.into(),
            }
        })
        .collect();
    if more {
        chips.push(muted("…".to_owned()));
    }
    container(wrap(chips).gap(4.0))
        .padding(Edges::symmetric(4.0, 8.0))
        .into()
}

fn placeholder(mode: BoxMode) -> String {
    match mode {
        BoxMode::Search => tr!("Find a feature, action, setting or favorite"),
        BoxMode::Files => tr!("Find files in the index"),
        BoxMode::Path => tr!("Go to a path; ~ is your home folder"),
        BoxMode::New => tr!("Name of the new file; end it with / for a folder"),
        BoxMode::Rename => tr!("New name; {n} numbers several items"),
        BoxMode::Shell => tr!("A command for your shell"),
        BoxMode::Calculate => tr!("A sum or a unit conversion"),
        BoxMode::Send => tr!("Which device to send the selected items to"),
    }
}

/// 没有结果时的一行：框是空的就说这个模式能做什么，打了字就说正在找或者没找到。
fn empty_hint(super_box: &SuperBox) -> String {
    if !super_box.input().trim().is_empty() {
        return match super_box.find_status() {
            FindStatus::Searching => tr!("Searching…"),
            FindStatus::Idle | FindStatus::Unavailable(_) => tr!("Nothing matches"),
        };
    }
    match super_box.mode() {
        BoxMode::Files => tr!(
            "Type what to look for. type:, time:, size: and tag: narrow it down, for example type:images time:7d size:>10m tag:work. Ctrl+Enter opens the search page, Ctrl+S saves it as a smart folder in the sidebar."
        ),
        BoxMode::Shell => tr!(
            "Type a command. It runs in this folder with your shell, the selected items are its arguments (\"$@\", in fish $argv). Tab completes, → takes the faded suggestion. Full-screen programs move to the terminal panel; Ctrl+Enter runs the command there."
        ),
        BoxMode::Search => tr!(
            "Type to find what to do. Start with f:, g:, n:, s:, = or @ to find files, go to a path, make a new item, run a command, work out a sum or send the selection; Tab in an empty box lists them. *.mp4 | an action runs actions on files."
        ),
        BoxMode::Path => tr!(
            "Type a path, or start with / or ~ in search. Tab completes it, → takes the faded suggestion."
        ),
        BoxMode::New => tr!("Type a name; end it with / to make a folder"),
        BoxMode::Calculate => tr!(
            "Type a sum: + - * / ^, brackets, % and units, for example 2^10 or 1 GiB to MB. Enter copies the answer."
        ),
        BoxMode::Send => tr!(
            "Type part of a device's name. Enter sends the selected items to it."
        ),
        BoxMode::Rename => tr!(
            "Type the new name. With several items selected it is a pattern: {n} is the number, {name}, {stem} and {ext} the old name, for example photo-{n}.{ext}."
        ),
    }
}

/// 画一行要知道的主窗口情况。
struct RowContext<'a> {
    home: &'a Path,
    /// 命令在哪个文件夹里执行。
    folder: Option<&'a Path>,
    /// 主窗口里选中了几项（命令模式说明它们会作为参数）。
    selected_items: usize,
    icons: FileIconStyle,
}

/// 行首图标：命令用界面图标，找到的文件、文件夹用和列表里一样的文件图标。
enum RowIcon {
    Ui(IconSymbol),
    Entry(EntryIcon),
}

/// 一行的内容：图标、模式胶囊（混在一起的历史）、名字、名字后面的灰字、最右边的灰字。
struct RowParts {
    icon: Option<RowIcon>,
    chip: Option<BoxMode>,
    title: String,
    detail: Option<String>,
    hint: Option<String>,
}

impl RowParts {
    fn plain(icon: IconSymbol, title: String) -> Self {
        Self::with_icon(RowIcon::Ui(icon), title)
    }

    fn with_icon(icon: RowIcon, title: String) -> Self {
        Self {
            icon: Some(icon),
            chip: None,
            title,
            detail: None,
            hint: None,
        }
    }
}

fn entry_icon(icons: FileIconStyle, kind: file_core::FileKind, path: &Path) -> RowIcon {
    RowIcon::Entry(path_entry_icon(icons, kind, path))
}

fn row_parts(super_box: &SuperBox, row: &BoxRow, context: &RowContext<'_>) -> RowParts {
    match row {
        BoxRow::Entry(entry_index) => {
            let entry = super_box.entry(*entry_index);
            let mut hint = entry.kind.label();
            if let Some(key) = &entry.key_hint {
                hint = format!("{hint} · {key}");
            }
            RowParts {
                icon: None,
                chip: None,
                title: entry.title.clone(),
                detail: entry.detail.clone(),
                hint: Some(hint),
            }
        }
        BoxRow::Found(found_index) => {
            let hit = super_box.found(*found_index);
            let kind = match hit.kind {
                file_search::SearchFileKind::Directory => file_core::FileKind::Directory,
                file_search::SearchFileKind::File => file_core::FileKind::File,
                file_search::SearchFileKind::Symlink => file_core::FileKind::Symlink,
                file_search::SearchFileKind::Other => file_core::FileKind::Other,
            };
            RowParts {
                detail: hit
                    .path
                    .parent()
                    .map(|parent| home_relative_text(parent, context.home)),
                ..RowParts::with_icon(
                    entry_icon(context.icons, kind, &hit.path),
                    hit.display_name.clone(),
                )
            }
        }
        BoxRow::Run(command) => {
            let mut hint = match context.folder {
                Some(folder) => tr!("In %1", home_relative_text(folder, context.home)),
                None => String::new(),
            };
            if context.selected_items > 0 {
                hint = format!(
                    "{hint} · {}",
                    tr!("%1 selected as arguments", context.selected_items)
                );
            }
            RowParts {
                hint: Some(hint),
                ..RowParts::plain(IconSymbol::Terminal, format!("$ {command}"))
            }
        }
        // 前缀不写：有胶囊时它说明了是哪种；没有时（各种混在一起）默认模式以外的每行前面带自己的胶囊。
        BoxRow::History(entry) => {
            let (mode, text) = read_history(entry);
            RowParts {
                chip: (!super_box.shows_tag(super_box.mode()) && super_box.shows_tag(mode))
                    .then_some(mode),
                ..RowParts::plain(IconSymbol::RotateCcw, text.to_owned())
            }
        }
        BoxRow::Pipe => RowParts {
            title: tr!(
                "%1 items → %2",
                super_box.picked().map_or(0, <[_]>::len),
                super_box
                    .pipe()
                    .map(|pipe| pipe.labels.join(" → "))
                    .unwrap_or_default()
            ),
            hint: Some(tr!("Enter runs it · Ctrl+S saves it as an action")),
            ..RowParts::plain(IconSymbol::ArrowRight, String::new())
        },
        BoxRow::Answer(answer) => RowParts {
            hint: Some(tr!("Enter copies it")),
            ..RowParts::plain(IconSymbol::Hash, format!("= {answer}"))
        },
        BoxRow::Rename(renamed) => {
            let name = |path: &Path| {
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            };
            let shown: Vec<String> = renamed
                .iter()
                .take(RENAMES_SHOWN)
                .map(|renamed| format!("{} → {}", name(&renamed.from), name(&renamed.to)))
                .collect();
            RowParts {
                hint: (renamed.len() > RENAMES_SHOWN)
                    .then(|| tr!("%1 items in all", renamed.len())),
                ..RowParts::plain(IconSymbol::Pencil, shown.join("，"))
            }
        }
        BoxRow::SendTo(target) => RowParts {
            hint: Some(tr!("%1 selected", context.selected_items)),
            ..RowParts::plain(IconSymbol::Send, tr!("Send to %1", target.name))
        },
        BoxRow::JumpTo(path) => RowParts::plain(
            IconSymbol::ArrowRight,
            tr!("Go to %1", home_relative_text(path, context.home)),
        ),
        BoxRow::JumpSuggestion(path) => RowParts::with_icon(
            entry_icon(context.icons, file_core::FileKind::Directory, path),
            home_relative_text(path, context.home),
        ),
        BoxRow::Create(NewEntry::File(name)) => {
            RowParts::plain(IconSymbol::Plus, tr!("New file “%1”", name))
        }
        BoxRow::Create(NewEntry::Folder(name)) => {
            RowParts::plain(IconSymbol::Plus, tr!("New folder “%1”", name))
        }
        BoxRow::Problem(reason) => RowParts::plain(IconSymbol::TriangleAlert, reason.clone()),
    }
}

/// 一行：点了是选它做；选中的那行（上下键挪）垫着强调色的淡底。指针经过不算选中：项还没有
/// 「指针进来了」可接。
fn result_row(
    shell: &MainShell,
    super_box: &SuperBox,
    index: usize,
    box_row: &BoxRow,
    selected: bool,
    context: &RowContext<'_>,
) -> Element<MainShell> {
    if let BoxRow::Problem(reason) = box_row {
        return problem(reason.clone());
    }
    let parts = row_parts(super_box, box_row, context);
    let mut line = vec![match parts.icon {
        Some(RowIcon::Ui(symbol)) => icon(shell.pictures.symbol(symbol)).size(ICON).into(),
        Some(RowIcon::Entry(entry)) => {
            shell
                .pictures
                .entry_icon(entry, shell.browser.is_dark(), ICON)
        }
        None => space(ICON, ICON).into(),
    }];
    line.extend(parts.chip.map(chip));
    line.push(text(parts.title).into());
    // 名字后面的灰字（在哪）占着剩下的宽，长了中间省掉；没有时空着，最右边的灰字靠右。
    line.push(match parts.detail {
        Some(detail) => text(detail)
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .elide_middle()
            .width(fill())
            .into(),
        None => space(fill(), 0).into(),
    });
    line.extend(parts.hint.filter(|hint| !hint.is_empty()).map(muted));
    let content = row(line)
        .gap(8.0)
        .align(Align::Center)
        .padding(Edges::symmetric(6.0, 8.0))
        .width(fill());
    let content = match selected {
        true => container(content)
            .background(Tone::AccentSoft)
            .corner(Corner::Control)
            .width(fill()),
        false => container(content).width(fill()),
    };
    item(content)
        .on_press(move |shell: &mut MainShell| {
            shell.dispatch(send(SuperBoxMessage::RowPressed(index)));
        })
        .into()
}

/// 正在跑：命令、「转到终端」和「停止」，下面是它终端里最后几行（在等密码时能看到提示）。
fn running(
    shell: &MainShell,
    command: &str,
    session: crate::terminal_panel::session::SessionId,
) -> Element<MainShell> {
    let mut panel = vec![Element::from(
        row![
            text(tr!("Running %1", command)).width(fill()),
            button(tr!("Move to Terminal")).on_press(|shell: &mut MainShell| {
                shell.dispatch(send(SuperBoxMessage::ShowInTerminalPressed));
            }),
            button(tr!("Stop")).on_press(|shell: &mut MainShell| {
                shell.dispatch(send(SuperBoxMessage::StopPressed));
            }),
        ]
        .gap(8.0)
        .align(Align::Center),
    )];
    let live = shell
        .browser
        .hidden_terminal_session(session)
        .map(|session| session.emulator.last_lines(OUTPUT_LINES_WITHOUT_SCROLLING))
        .unwrap_or_default();
    if !live.is_empty() {
        panel.push(output(live));
    }
    container(tondo_ui::column(panel).gap(4.0))
        .padding(Edges::symmetric(4.0, 8.0))
        .into()
}

/// 跑完的结果：标题一行（怎么结束的，以前的还有时间），下面是输出的末尾；长的放进滚动区。
fn ended(when: Option<String>, end: &RunEnd) -> Element<MainShell> {
    let (ended, output_text) = match end {
        RunEnd::Exited {
            exit: Exit::Code(0),
            output,
        } => (Ok(tr!("Finished, exit status 0")), Some(output)),
        RunEnd::Exited {
            exit: Exit::Code(code),
            output,
        } => (Err(tr!("Exit status %1", code)), Some(output)),
        RunEnd::Exited {
            exit: Exit::Signal(name),
            output,
        } => (Err(tr!("Ended by signal: %1", name)), Some(output)),
        RunEnd::Failed(reason) => (Err(reason.clone()), None),
    };
    let heading = |ended: String| match &when {
        Some(when) => format!("{when} · {ended}"),
        None => ended,
    };
    let mut panel = vec![match ended {
        Ok(ended) => muted(heading(ended)),
        Err(ended) => paragraph(heading(ended))
            .size(TextSize::Caption)
            .tone(Tone::Danger)
            .into(),
    }];
    if let Some(shown) = output_text.filter(|shown| !shown.text.trim().is_empty()) {
        panel.push(match shown.lines <= OUTPUT_LINES_WITHOUT_SCROLLING {
            true => output(shown.text.clone()),
            false => scroll(output(shown.text.clone()))
                .height(OUTPUT_SCROLL_HEIGHT)
                .into(),
        });
    }
    container(tondo_ui::column(panel).gap(4.0))
        .padding(Edges::symmetric(4.0, 8.0))
        .into()
}

/// 命令的输出：等宽，照它的行，不折。
fn output(lines: String) -> Element<MainShell> {
    tondo_ui::column(
        lines
            .lines()
            .map(|line| {
                rich_text([span(line).monospace()])
                    .size(TextSize::Caption)
                    .into()
            })
            .collect(),
    )
    .into()
}

fn muted(words: String) -> Element<MainShell> {
    text(words).size(TextSize::Caption).tone(Tone::Muted).into()
}

fn problem(words: String) -> Element<MainShell> {
    container(paragraph(words).size(TextSize::Caption).tone(Tone::Danger))
        .padding(Edges::symmetric(4.0, 8.0))
        .into()
}
