//! 校验和：选了几个文件时上面一列切换哪个，四种算法的值（算着时写百分比，能复制），下面核对：贴一个期望值，或者
//! 读一个校验和文件。

use bennu_theme::icons::IconSymbol;
use file_core::{ChecksumAlgorithm, ALL_CHECKSUM_ALGORITHMS};
use tondo_ui::{
    button, container, fill, gathering, icon, icon_button, item, paragraph, row, rule, scroll,
    text, text_input, Align, Corner, Edges, Element, Tone,
};

use super::dialogs::{field, framed_scrolling};
use super::MainShell;
use crate::app::asks::path_name;
use crate::app::checksum::{
    ChecksumComputation, ChecksumExpectedVerdict, ChecksumFileVerdict, ChecksumMessage,
    ChecksumState,
};
use crate::model::Message;

pub(super) const WIDTH: f32 = 560.0;
/// 文件多了这一列最高这么高，再多就滚。
const FILE_LIST_MAX_HEIGHT: f32 = 110.0;
const FILE_ROW_HEIGHT: f32 = 30.0;
const NOTICE_ICON: f32 = 14.0;
const ALGORITHM_WIDTH: f32 = 64.0;

pub(super) fn checksum(shell: &MainShell, state: &ChecksumState) -> Element<MainShell> {
    let mut body = Vec::new();
    if state.files().len() > 1 {
        body.push(files(shell, state));
    }
    body.push(field(tr!("Checksums"), computation(shell, state)));
    body.push(field(tr!("Verify"), verify(shell, state)));
    let close = button(tr!("Close"))
        .on_press(|shell: &mut MainShell| shell.dispatch(Message::DismissFloating));
    framed_scrolling(
        tr!("File Checksum"),
        Some(path_name(state.active_file())),
        body,
        vec![close.into()],
    )
}

fn send(message: ChecksumMessage) -> Message {
    Message::Checksum(message)
}

/// 选了几个文件时切换算哪个：正算的那个打勾。
fn files(shell: &MainShell, state: &ChecksumState) -> Element<MainShell> {
    let rows = state
        .files()
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let symbol = match index == state.active_index() {
                true => IconSymbol::Check,
                false => IconSymbol::File,
            };
            item(
                row![
                    icon(shell.pictures.symbol(symbol)).size(12.0),
                    text(path_name(path)).elide_middle().width(fill()),
                ]
                .gap(6.0)
                .align(Align::Center)
                .padding(Edges::symmetric(4.0, 6.0)),
            )
            .on_press(move |shell: &mut MainShell| {
                shell.dispatch(send(ChecksumMessage::FileSelected(index)));
            })
            .into()
        })
        .collect();
    // 高度跟着文件数，超过上限才滚。
    let height = (state.files().len() as f32 * FILE_ROW_HEIGHT).min(FILE_LIST_MAX_HEIGHT);
    scroll(tondo_ui::column(rows).gap(2.0).width(fill()))
        .width(fill())
        .height(height)
        .into()
}

/// 四行值一直都在，取消、出错了下面加一行能重算的。行不跟着状态增删：换文件时框的高度不来回跳。
fn computation(shell: &MainShell, state: &ChecksumState) -> Element<MainShell> {
    let digests = match state.computation() {
        ChecksumComputation::Completed(digests) => Some(digests),
        ChecksumComputation::Computing { .. }
        | ChecksumComputation::Canceled
        | ChecksumComputation::Failed(_) => None,
    };
    let mut rows = Vec::new();
    for (index, algorithm) in ALL_CHECKSUM_ALGORITHMS.into_iter().enumerate() {
        if index > 0 {
            rows.push(rule().into());
        }
        let digest = digests.map(|digests| digests.digest(algorithm));
        rows.push(digest_row(shell, state, digest, algorithm));
    }
    let card = container(tondo_ui::column(rows).gap(2.0).width(fill()))
        .background(Tone::Raised)
        .corner(Corner::Control)
        .padding(Edges::symmetric(4.0, 10.0))
        .width(fill());
    // 算着的时候不加「取消」那一行：行一出一没框就跳；不想算了关掉框就停了。
    let notice = match state.computation() {
        ChecksumComputation::Computing { .. } | ChecksumComputation::Completed(_) => None,
        ChecksumComputation::Canceled => Some(retry(shell, tr!("Checksum computation canceled"))),
        ChecksumComputation::Failed(error) => Some(retry(shell, error.clone())),
    };
    let mut section = vec![Element::from(card)];
    section.extend(notice.map(|notice| notice.key("重算")));
    gathering(section).gap(6.0).into()
}

fn digest_row(
    shell: &MainShell,
    state: &ChecksumState,
    digest: Option<&str>,
    algorithm: ChecksumAlgorithm,
) -> Element<MainShell> {
    // 进度写在值的位置：大文件要算很久，只写「—」看着像卡住了。
    let value = match (digest, state.computation()) {
        (Some(digest), _) => digest.to_owned(),
        (
            None,
            ChecksumComputation::Computing {
                bytes_done,
                total_bytes,
            },
        ) => {
            let percent = (bytes_done * 100).checked_div(*total_bytes).unwrap_or(0);
            tr!("Computing %1%", percent)
        }
        (None, _) => String::from("—"),
    };
    // 对勾只在这一行正显示着刚复制的值时有：取消、重算以后旧的对勾不挂在空行上。
    let symbol = match digest.is_some() && state.last_copied() == Some(algorithm) {
        true => IconSymbol::Check,
        false => IconSymbol::Copy,
    };
    let mut copy = icon_button(shell.pictures.symbol(symbol));
    // 还没有值（没算完、取消了、出错了）时没东西可复制。
    if digest.is_some() {
        copy = copy.on_press(move |shell: &mut MainShell| {
            shell.dispatch(send(ChecksumMessage::HashCopyRequested(algorithm)));
        });
    }
    // SHA-512 太长，中间省掉，复制出去的是整个。
    row![
        text(algorithm.label()).width(ALGORITHM_WIDTH),
        text(value).elide_middle().width(fill()),
        copy,
    ]
    .gap(8.0)
    .align(Align::Center)
    .width(fill())
    .into()
}

fn verify(shell: &MainShell, state: &ChecksumState) -> Element<MainShell> {
    let expected = text_input(state.expected_text())
        .placeholder(tr!("Paste expected checksum"))
        .on_change(|shell: &mut MainShell, text| {
            shell.dispatch(send(ChecksumMessage::ExpectedValueChanged(text)));
        });
    let mut rows = vec![Element::from(expected)];
    let expected = expected_verdict(shell, state.expected_value_verdict());
    rows.extend(expected.map(|verdict| verdict.key("期望值")));
    let mut load = vec![Element::from(
        button(tr!("Load checksum file...")).on_press(|shell: &mut MainShell| {
            shell.dispatch(send(ChecksumMessage::ChecksumFileLoadPressed));
        }),
    )];
    if let Some(verification) = state.checksum_file() {
        load.push(
            text(verification.path().to_string_lossy())
                .size(tondo_ui::TextSize::Caption)
                .tone(Tone::Muted)
                .elide_middle()
                .width(fill())
                .into(),
        );
    }
    rows.push(row(load).gap(8.0).align(Align::Center).width(fill()).into());
    if let Some(verdict) = state.checksum_file_verdict() {
        rows.push(file_verdict(shell, verdict).key("校验文件"));
    }
    gathering(rows).gap(6.0).into()
}

/// 贴的期望值对不对；什么都没贴时不占地方。
fn expected_verdict(
    shell: &MainShell,
    verdict: ChecksumExpectedVerdict,
) -> Option<Element<MainShell>> {
    Some(match verdict {
        ChecksumExpectedVerdict::Empty => return None,
        ChecksumExpectedVerdict::Invalid => line(
            shell,
            IconSymbol::TriangleAlert,
            Tone::Muted,
            tr!("Enter a valid hex checksum."),
        ),
        ChecksumExpectedVerdict::Pending => waiting(),
        ChecksumExpectedVerdict::NoMatch => line(
            shell,
            IconSymbol::TriangleAlert,
            Tone::Danger,
            tr!("No checksum matches the expected value."),
        ),
        ChecksumExpectedVerdict::Matched(algorithms) => {
            let labels = algorithms
                .iter()
                .map(|algorithm| algorithm.label())
                .collect::<Vec<_>>()
                .join(" / ");
            line(
                shell,
                IconSymbol::Check,
                Tone::Muted,
                tr!("Checksum matches (%1)", labels),
            )
        }
    })
}

fn file_verdict(shell: &MainShell, verdict: ChecksumFileVerdict) -> Element<MainShell> {
    match verdict {
        ChecksumFileVerdict::Pending => waiting(),
        ChecksumFileVerdict::BareMatched => line(
            shell,
            IconSymbol::Check,
            Tone::Muted,
            tr!("Checksum file value matches."),
        ),
        ChecksumFileVerdict::BareMismatch => line(
            shell,
            IconSymbol::TriangleAlert,
            Tone::Danger,
            tr!("Checksum file value does not match."),
        ),
        ChecksumFileVerdict::EntryMatched => line(
            shell,
            IconSymbol::Check,
            Tone::Muted,
            tr!("File entry in the checksum file matches."),
        ),
        ChecksumFileVerdict::EntryMismatch => line(
            shell,
            IconSymbol::TriangleAlert,
            Tone::Danger,
            tr!("File entry in the checksum file does not match."),
        ),
        ChecksumFileVerdict::EntryNotFound => {
            text(tr!("The checksum file has no entry for this file."))
                .tone(Tone::Muted)
                .into()
        }
    }
}

fn waiting() -> Element<MainShell> {
    text(tr!("Waiting for the computation to finish..."))
        .tone(Tone::Muted)
        .into()
}

/// 一个图标一句话；对不上的是红的。
fn line(shell: &MainShell, symbol: IconSymbol, tone: Tone, words: String) -> Element<MainShell> {
    row![
        icon(shell.pictures.symbol(symbol))
            .size(NOTICE_ICON)
            .tone(tone),
        text(words).tone(tone).width(fill()),
    ]
    .gap(6.0)
    .align(Align::Center)
    .into()
}

/// 取消了、出错了：说一句，旁边一个重算。
fn retry(shell: &MainShell, words: String) -> Element<MainShell> {
    row![
        icon(shell.pictures.symbol(IconSymbol::TriangleAlert))
            .size(NOTICE_ICON)
            .tone(Tone::Danger),
        paragraph(words).width(fill()),
        button(tr!("Retry")).on_press(|shell: &mut MainShell| {
            shell.dispatch(send(ChecksumMessage::RetryPressed));
        }),
    ]
    .gap(6.0)
    .align(Align::Center)
    .width(fill())
    .into()
}
