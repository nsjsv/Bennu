use iced::advanced::widget::operation::scrollable::AbsoluteOffset;
use iced::advanced::widget::operation::Scrollable as _;
use iced::widget::text_editor;
use iced::{Point, Rectangle};

use super::*;
use crate::text_document::{document_from_bytes, TextJump, TextViewport};

/// 布局 480 × 400（文字视口高 384）的查看器状态。
fn synced_state(document: &TextPreviewDocument) -> TextPreviewViewerState {
    let mut state = TextPreviewViewerState::default();
    sync(&mut state, document);
    state
}

fn sync(state: &mut TextPreviewViewerState, document: &TextPreviewDocument) {
    let view = state.view.unwrap_or_default();
    sync_with_document(
        state,
        document,
        view,
        HighlightPalette::Light,
        Size::new(480.0, 400.0),
    );
}

fn base_line_height() -> f32 {
    TextViewSettings::default().line_height()
}

fn lines(count: usize) -> Vec<u8> {
    (0..count)
        .map(|index| format!("line {index}\n"))
        .collect::<String>()
        .into_bytes()
}

/// 最后一个可见行的底边相对文字视口顶部的位置。
fn last_visible_bottom(
    state: &TextPreviewViewerState,
    document: &TextPreviewDocument,
) -> (usize, f32) {
    let visible = visible_rows(state, document);
    let last = visible.last().expect("visible rows");
    (last.index, last.visible_y + last.height)
}

#[test]
fn scrolling_to_the_end_puts_the_last_line_exactly_at_the_viewport_bottom() {
    let document = document_from_bytes(lines(100), TextJump::Start);
    let mut state = synced_state(&document);
    assert_eq!(state.viewport_height, 384.0);

    scroll_viewer_by(&mut state, &document, 1.0e6);
    let (index, bottom) = last_visible_bottom(&state, &document);
    assert_eq!(index, document.rows().len() - 1);
    assert!(
        (bottom - state.viewport_height).abs() < 0.01,
        "bottom {bottom}"
    );
    assert!(is_at_bottom(&state, &document));
    assert_eq!(scrollbar::scroll_fraction(&state, &document), 1.0);

    // 再往下滚不动；往回滚离开底部。
    assert_eq!(scroll_viewer_by(&mut state, &document, 50.0), 0.0);
    assert_eq!(
        scroll_viewer_by(&mut state, &document, -base_line_height()),
        -base_line_height()
    );
    assert!(!is_at_bottom(&state, &document));
}

#[test]
fn scrolling_up_stops_at_the_first_line() {
    let document = document_from_bytes(lines(100), TextJump::Start);
    let mut state = synced_state(&document);
    scroll_viewer_by(&mut state, &document, base_line_height() * 3.5);
    assert_eq!(state.anchor, document.rows()[3].start);
    assert!((state.pixel - base_line_height() * 0.5).abs() < 0.01);
    scroll_viewer_by(&mut state, &document, -1.0e6);
    assert_eq!((state.anchor, state.pixel), (0, 0.0));
    assert_eq!(scrollbar::scroll_fraction(&state, &document), 0.0);
}

#[test]
fn wrapped_rows_measure_taller_and_still_end_at_the_viewport_bottom() {
    let mut text = lines(40);
    text.extend_from_slice("word ".repeat(400).as_bytes());
    text.push(b'\n');
    let document = document_from_bytes(text, TextJump::Start);
    let mut state = synced_state(&document);
    // 滚到底再同步：最后的长行排版后量出真实高度，位置按新高度重新夹。
    scroll_viewer_by(&mut state, &document, 1.0e6);
    refresh_retained_content(&mut state, &document);
    scroll_viewer_by(&mut state, &document, 1.0e6);
    let last_start = document.rows().back().expect("last").start;
    assert!(row_height(&state, last_start) > base_line_height() * 2.0);
    let (_, bottom) = last_visible_bottom(&state, &document);
    assert!((bottom - state.viewport_height).abs() < 0.01);
}

/// 只有真正看得见的行才排版：一行超长的文件切成许多段，每段换行后都比视口高。排过的行
/// 都会记下量出的高度，第一次同步和滚动之后，量过的行都得是某一刻真的可见的行，没有按
/// 一行高估进视口、排完才发现看不见的。
#[test]
fn only_the_rows_that_end_up_visible_are_laid_out() {
    let text = "word ".repeat(40_000).into_bytes();
    let document = document_from_bytes(text, TextJump::Start);
    assert!(
        document.rows().len() > 10,
        "the long line is cut into segments"
    );
    let mut state = synced_state(&document);
    let mut seen = visible_starts(&state, &document);
    assert!(row_height(&state, document.rows()[0].start) > state.viewport_height);
    assert_only_seen_rows_were_measured(&state, &seen);

    let three_screens = state.viewport_height * 3.0;
    scroll_viewer_by(&mut state, &document, three_screens);
    refresh_retained_content(&mut state, &document);
    seen.extend(visible_starts(&state, &document));
    assert_only_seen_rows_were_measured(&state, &seen);
}

fn visible_starts(state: &TextPreviewViewerState, document: &TextPreviewDocument) -> Vec<u64> {
    visible_rows(state, document)
        .iter()
        .map(|entry| document.rows()[entry.index].start)
        .collect()
}

fn assert_only_seen_rows_were_measured(state: &TextPreviewViewerState, seen: &[u64]) {
    let mut measured: Vec<u64> = state.heights.keys().copied().collect();
    measured.sort_unstable();
    assert!(
        measured.iter().all(|start| seen.contains(start)),
        "laid out {measured:?}, visible {seen:?}"
    );
}

#[test]
fn scrolling_stops_at_the_window_edge_and_reports_the_visible_range() {
    let document = document_from_bytes(lines(200_000), TextJump::Start);
    assert!(!document.at_end());
    let mut state = synced_state(&document);
    scroll_viewer_by(&mut state, &document, 1.0e7);
    // 窗口外的行还没读到：最后一个窗口行贴住视口底部，不越界。
    let (index, bottom) = last_visible_bottom(&state, &document);
    assert_eq!(index, document.rows().len() - 1);
    assert!((bottom - state.viewport_height).abs() < 0.01);
    assert!(!is_at_bottom(&state, &document));

    queue_viewport_report(&mut state, &document);
    let Some(TextViewerEvent::ViewportChanged(viewport)) = state.pending_events.pop() else {
        panic!("viewport report");
    };
    assert_eq!(
        viewport.last_row,
        document.rows().back().expect("last").start
    );
    assert!(!viewport.at_bottom);
    // 字节比例：在窗口末尾，离文件末尾还很远。
    assert!(scrollbar::scroll_fraction(&state, &document) < 0.2);
}

#[test]
fn a_jump_from_the_document_moves_the_anchor_to_the_target_row() {
    let bytes = lines(200_000);
    let len = bytes.len() as u64;
    let mut document = document_from_bytes(bytes, TextJump::Start);
    let mut state = synced_state(&document);

    let reads = document.jump_to(TextJump::Offset(len / 2));
    apply_reads(&mut document, reads);
    sync(&mut state, &document);
    let jump = document.jump().expect("jump");
    assert_eq!(state.anchor, jump.row);
    assert_eq!(state.pixel, 0.0);
    let fraction = scrollbar::scroll_fraction(&state, &document);
    assert!((fraction - 0.5).abs() < 0.01, "fraction {fraction}");

    // 跳到末尾：贴住底部。
    let reads = document.jump_to(TextJump::End);
    apply_reads(&mut document, reads);
    sync(&mut state, &document);
    assert!(is_at_bottom(&state, &document));
    assert_eq!(scrollbar::scroll_fraction(&state, &document), 1.0);
}

fn apply_reads(document: &mut TextPreviewDocument, reads: Vec<crate::text_document::TextRead>) {
    for read in reads {
        if let crate::text_document::TextRead::Rows {
            generation,
            request,
        } = read
        {
            let source = document.source();
            let outcome = crate::text_document::read_rows(
                source.as_ref(),
                document.decoding(),
                document.len(),
                request,
            )
            .map_err(|error| error.to_string());
            document.accept_rows(generation, request, outcome);
        }
    }
}

#[test]
fn wheel_scroll_by_operation_moves_the_viewer() {
    let document = document_from_bytes(lines(100), TextJump::Start);
    let mut state = synced_state(&document);
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400.0, 400.0));
    let mut bridge = ScrollBridge {
        state: &mut state,
        document: &document,
    };
    bridge.scroll_by(
        AbsoluteOffset {
            x: 0.0,
            y: base_line_height() * 2.0,
        },
        bounds,
        bounds,
    );
    assert_eq!(state.anchor, document.rows()[2].start);
}

#[test]
fn dragging_the_thumb_in_a_large_file_requests_a_proportional_jump() {
    let document = document_from_bytes(lines(200_000), TextJump::Start);
    let mut state = synced_state(&document);
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400.0, 400.0));
    let track_x = bounds.width - 2.0;
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    let cursor = mouse::Cursor::Available(Point::new(track_x, 200.0));
    assert!(scrollbar::handle_event(
        &mut state, &document, &press, bounds, cursor
    ));
    let Some(TextViewerEvent::JumpRequested(TextJump::Offset(offset))) = state.pending_events.pop()
    else {
        panic!("jump request");
    };
    let fraction = offset as f64 / document.len() as f64;
    assert!((fraction - 0.5).abs() < 0.05, "fraction {fraction}");
    // 一帧里拖过好几个位置：只在下一帧按最后的位置（底）跳一次。
    for y in [100.0, 300.0, 1_000.0] {
        let moved = Event::Mouse(mouse::Event::CursorMoved {
            position: Point::new(track_x, y),
        });
        assert!(scrollbar::handle_event(
            &mut state, &document, &moved, bounds, cursor
        ));
    }
    assert!(state.pending_events.is_empty());
    scrollbar::follow_thumb_drag(&mut state, &document);
    assert_eq!(
        std::mem::take(&mut state.pending_events),
        vec![TextViewerEvent::JumpRequested(TextJump::End)]
    );
    scrollbar::follow_thumb_drag(&mut state, &document);
    assert!(state.pending_events.is_empty());
    let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
    assert!(scrollbar::handle_event(
        &mut state, &document, &release, bounds, cursor
    ));
    assert!(state.pending_events.is_empty());
}

#[test]
fn dragging_the_thumb_onto_rows_already_read_scrolls_without_a_jump() {
    let document = document_from_bytes(lines(3_000), TextJump::Start);
    assert!(!document.at_end());
    let (_, window_end) = window_span(&document);
    let mut state = synced_state(&document);
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400.0, 400.0));
    let track_x = bounds.width - 2.0;
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    // 轨道上方约十分之一处：落点在已经读进来的行里。
    let cursor = mouse::Cursor::Available(Point::new(track_x, 40.0));
    assert!(scrollbar::handle_event(
        &mut state, &document, &press, bounds, cursor
    ));
    assert!(state.pending_events.is_empty());
    assert_eq!(state.drag_fraction, None);
    assert!(state.anchor > 0 && state.anchor < window_end);

    // 拖到读进来的行之外：才让引擎去读。
    let moved = Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(track_x, 300.0),
    });
    scrollbar::handle_event(&mut state, &document, &moved, bounds, cursor);
    scrollbar::follow_thumb_drag(&mut state, &document);
    assert!(matches!(
        state.pending_events.as_slice(),
        [TextViewerEvent::JumpRequested(TextJump::Offset(offset))] if *offset >= window_end
    ));
}

#[test]
fn dragging_the_thumb_in_a_loaded_file_scrolls_by_pixels() {
    let document = document_from_bytes(lines(100), TextJump::Start);
    let mut state = synced_state(&document);
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400.0, 400.0));
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    let cursor = mouse::Cursor::Available(Point::new(bounds.width - 2.0, 399.0));
    assert!(scrollbar::handle_event(
        &mut state, &document, &press, bounds, cursor
    ));
    assert!(state.pending_events.is_empty());
    assert!(is_at_bottom(&state, &document));
}

#[test]
fn dragging_the_thumb_scrolls_once_per_frame_and_lands_on_release() {
    let document = document_from_bytes(lines(100), TextJump::Start);
    let mut state = synced_state(&document);
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400.0, 400.0));
    let track_x = bounds.width - 2.0;
    let cursor = mouse::Cursor::Available(Point::new(track_x, 1.0));
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    assert!(scrollbar::handle_event(
        &mut state, &document, &press, bounds, cursor
    ));
    assert_eq!((state.anchor, state.pixel), (0, 0.0));
    let move_to = |y: f32| {
        Event::Mouse(mouse::Event::CursorMoved {
            position: Point::new(track_x, y),
        })
    };

    // 移动只记位置；下一帧按最后一次移动滚到底。
    for y in [100.0, 250.0, 1_000.0] {
        scrollbar::handle_event(&mut state, &document, &move_to(y), bounds, cursor);
    }
    assert_eq!((state.anchor, state.pixel), (0, 0.0));
    scrollbar::follow_thumb_drag(&mut state, &document);
    assert!(is_at_bottom(&state, &document));

    // 还没到下一帧就松开：按松开前最后的位置落定。
    scrollbar::handle_event(&mut state, &document, &move_to(-1_000.0), bounds, cursor);
    let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
    assert!(scrollbar::handle_event(
        &mut state, &document, &release, bounds, cursor
    ));
    assert_eq!((state.anchor, state.pixel), (0, 0.0));
    assert!(state.thumb_drag.is_none());
}

#[test]
fn selection_text_joins_segments_without_breaks_and_lines_with_newlines() {
    let long = "x".repeat(25_000);
    let text = format!("first\n{long}\nlast\n");
    let document = document_from_bytes(text.into_bytes(), TextJump::Start);
    let rows = document.rows();
    assert!(rows.len() >= 5);
    let from = TextPosition {
        row: rows[0].start,
        column: 2,
    };
    let to = TextPosition {
        row: document.len(),
        column: 0,
    };
    assert_eq!(
        selection::selection_text(&document, from, to).as_deref(),
        Some(format!("rst\n{long}\nlast").as_str())
    );
    // 反向选择结果相同。
    assert_eq!(
        selection::selection_text(&document, to, from),
        selection::selection_text(&document, from, to)
    );
}

#[test]
fn selections_reaching_outside_the_window_are_left_to_the_engine() {
    let document = document_from_bytes(lines(200_000), TextJump::Start);
    let from = TextPosition { row: 0, column: 0 };
    let to = TextPosition {
        row: document.len(),
        column: 0,
    };
    assert_eq!(selection::selection_text(&document, from, to), None);
}

#[test]
fn keyboard_motions_move_through_rows_and_reach_the_document_edges() {
    let document = document_from_bytes(lines(100), TextJump::Start);
    let rows = document.rows();
    let start = TextPosition {
        row: rows[0].start,
        column: 4,
    };
    let down = selection::move_position(&document, start, text_editor::Motion::Down, 10);
    assert_eq!(
        down,
        TextPosition {
            row: rows[1].start,
            column: 4
        }
    );
    let page = selection::move_position(&document, start, text_editor::Motion::PageDown, 10);
    assert_eq!(page.row, rows[9].start);
    let end = selection::move_position(&document, start, text_editor::Motion::DocumentEnd, 10);
    assert_eq!(
        end,
        TextPosition {
            row: document.len(),
            column: 0
        }
    );
    let left = selection::move_position(&document, down, text_editor::Motion::Home, 10);
    assert_eq!(left.column, 0);
    let wrapped = selection::move_position(&document, left, text_editor::Motion::Left, 10);
    assert_eq!(
        wrapped,
        TextPosition {
            row: rows[0].start,
            column: rows[0].text.len()
        }
    );
}

#[test]
fn word_range_covers_same_class_run() {
    assert_eq!(selection::word_range("hello world", 2), (0, 5));
    assert_eq!(selection::word_range("hello world", 5), (5, 6));
    assert_eq!(selection::word_range("a.b", 1), (1, 2));
}

#[test]
fn a_new_document_resets_position_and_selection() {
    let document = document_from_bytes(lines(100), TextJump::Start);
    let mut state = synced_state(&document);
    scroll_viewer_by(&mut state, &document, 200.0);
    state.cursor = Some(TextPosition { row: 6, column: 1 });
    let mut other = document_from_bytes(lines(5), TextJump::Start);
    // 不同文档：id 不同。
    other = TextPreviewDocument::reidentified_for_tests(other, 2);
    sync(&mut state, &other);
    assert_eq!(state.anchor, 0);
    assert_eq!(state.cursor, None);
}

#[test]
fn zooming_keeps_the_same_row_at_the_top() {
    let document = document_from_bytes(lines(200), TextJump::Start);
    let mut state = synced_state(&document);
    scroll_viewer_by(&mut state, &document, base_line_height() * 10.0 + 5.0);
    let anchor = state.anchor;
    let zoomed = TextViewSettings::default().apply(TextViewChange::ZoomIn);
    sync_with_document(
        &mut state,
        &document,
        zoomed,
        HighlightPalette::Light,
        Size::new(480.0, 400.0),
    );
    assert_eq!(state.anchor, anchor);
    assert!(
        (state.pixel - 5.0 * 1.1).abs() < 0.01,
        "pixel {}",
        state.pixel
    );
    assert!((state.line_height - zoomed.line_height()).abs() < 0.01);
    // 行号栏随字号变宽。
    let normal_gutter = render::gutter_width(2, TextViewSettings::default());
    assert!(state.gutter_width > normal_gutter);
}

#[test]
fn without_wrapping_long_rows_scroll_horizontally_within_their_width() {
    let mut text = lines(5);
    text.extend_from_slice("x".repeat(400).as_bytes());
    text.push(b'\n');
    let document = document_from_bytes(text, TextJump::Start);
    let mut state = TextPreviewViewerState::default();
    let view = TextViewSettings::default().apply(TextViewChange::ToggleWrap);
    sync_with_document(
        &mut state,
        &document,
        view,
        HighlightPalette::Light,
        Size::new(480.0, 400.0),
    );
    assert!(state.max_scroll_x() > 0.0);
    // 不换行：长行仍是一行高。
    let last_start = document.rows().back().expect("last").start;
    assert!((row_height(&state, last_start) - base_line_height()).abs() < 0.5);

    assert!(scroll_viewer_horizontally(&mut state, 1.0e6));
    assert_eq!(state.scroll_x, state.max_scroll_x());
    assert!(scroll_viewer_horizontally(&mut state, -1.0e6));
    assert_eq!(state.scroll_x, 0.0);

    // 打开换行：横向滚动归零、不再能横向滚。
    sync_with_document(
        &mut state,
        &document,
        TextViewSettings::default(),
        HighlightPalette::Light,
        Size::new(480.0, 400.0),
    );
    assert_eq!(state.max_scroll_x(), 0.0);
}

#[test]
fn wide_scripts_use_the_interface_font() {
    assert_eq!(
        render::wide_runs_for_tests("abc中文，def"),
        vec![
            ("abc".to_owned(), false),
            ("中文，".to_owned(), true),
            ("def".to_owned(), false)
        ]
    );
    assert_eq!(
        render::wide_runs_for_tests(""),
        vec![(String::new(), false)]
    );
}

#[test]
fn view_shortcuts_map_to_zoom_and_wrap_changes() {
    let key = |character: &str| keyboard::Key::Character(character.into());
    let ctrl = keyboard::Modifiers::CTRL;
    assert_eq!(view_shortcut(&key("="), ctrl), Some(TextViewChange::ZoomIn));
    assert_eq!(view_shortcut(&key("+"), ctrl), Some(TextViewChange::ZoomIn));
    assert_eq!(
        view_shortcut(&key("-"), ctrl),
        Some(TextViewChange::ZoomOut)
    );
    assert_eq!(
        view_shortcut(&key("0"), ctrl),
        Some(TextViewChange::ZoomReset)
    );
    assert_eq!(
        view_shortcut(&key("z"), keyboard::Modifiers::ALT),
        Some(TextViewChange::ToggleWrap)
    );
    assert_eq!(view_shortcut(&key("z"), keyboard::Modifiers::empty()), None);
    assert_eq!(view_shortcut(&key("0"), keyboard::Modifiers::empty()), None);
}

/// 记下写入的剪贴板内容（普通 / 主选区）。
#[derive(Default)]
struct RecordingClipboard {
    standard: Option<String>,
    primary: Option<String>,
}

impl iced::advanced::Clipboard for RecordingClipboard {
    fn read(&self, _kind: iced::advanced::clipboard::Kind) -> Option<String> {
        None
    }

    fn write(&mut self, kind: iced::advanced::clipboard::Kind, contents: String) {
        match kind {
            iced::advanced::clipboard::Kind::Standard => self.standard = Some(contents),
            iced::advanced::clipboard::Kind::Primary => self.primary = Some(contents),
        }
    }
}

fn viewer_bounds() -> Rectangle {
    Rectangle::new(Point::ORIGIN, Size::new(480.0, 400.0))
}

fn at(x: f32, y: f32) -> mouse::Cursor {
    mouse::Cursor::Available(Point::new(x, y))
}

fn send(
    state: &mut TextPreviewViewerState,
    document: &TextPreviewDocument,
    event: Event,
    cursor: mouse::Cursor,
    clipboard: &mut RecordingClipboard,
) -> interaction::EventOutcome {
    interaction::handle_event(state, document, &event, viewer_bounds(), cursor, clipboard)
}

fn escape_key() -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(keyboard::key::Named::Escape),
        modified_key: keyboard::Key::Named(keyboard::key::Named::Escape),
        physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    })
}

#[test]
fn escape_first_clears_the_selection_then_lets_the_window_close() {
    let document = document_from_bytes(lines(20), TextJump::Start);
    let mut state = synced_state(&document);
    let mut clipboard = RecordingClipboard::default();
    state.is_focused = true;
    state.selection_anchor = Some(TextPosition { row: 0, column: 0 });
    state.cursor = Some(TextPosition { row: 0, column: 4 });

    assert!(
        send(
            &mut state,
            &document,
            escape_key(),
            at(10.0, 10.0),
            &mut clipboard
        )
        .captured
    );
    assert_eq!(state.selection_anchor, state.cursor);
    // 第二下没东西可取消：不捕获，宿主关窗口。
    assert!(
        !send(
            &mut state,
            &document,
            escape_key(),
            at(10.0, 10.0),
            &mut clipboard
        )
        .captured
    );
}

#[test]
fn dragging_past_the_bottom_edge_keeps_scrolling_and_extending_the_selection() {
    let document = document_from_bytes(lines(500), TextJump::Start);
    let mut state = synced_state(&document);
    let mut clipboard = RecordingClipboard::default();
    let text_x = state.gutter_width + 20.0;
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    send(
        &mut state,
        &document,
        press,
        at(text_x, 20.0),
        &mut clipboard,
    );
    let below = Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(text_x, 460.0),
    });
    assert!(
        send(
            &mut state,
            &document,
            below,
            at(text_x, 460.0),
            &mut clipboard
        )
        .captured
    );
    assert!(state.autoscroll_velocity > 0.0);

    let anchor_before = state.anchor;
    interaction::autoscroll_step(&mut state, &document, std::time::Duration::from_millis(500));
    assert_ne!(state.anchor, anchor_before);
    let cursor = state.cursor.expect("cursor");
    assert!(cursor.row > document.rows()[15].start);

    // 松开：停止滚动，选区写进主选区。
    let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
    send(
        &mut state,
        &document,
        release,
        at(text_x, 460.0),
        &mut clipboard,
    );
    assert_eq!(state.autoscroll_velocity, 0.0);
    assert!(clipboard
        .primary
        .as_deref()
        .is_some_and(|text| text.contains("line 10")));
}

#[test]
fn right_click_menu_offers_select_all_and_greys_out_copy_without_a_selection() {
    let document = document_from_bytes(lines(20), TextJump::Start);
    let mut state = synced_state(&document);
    let mut clipboard = RecordingClipboard::default();
    let text_x = state.gutter_width + 20.0;
    let right = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right));
    assert!(
        send(
            &mut state,
            &document,
            right,
            at(text_x, 30.0),
            &mut clipboard
        )
        .captured
    );
    assert!(state.context_menu.is_some());

    // 没有选区：点「复制」什么也不写。
    let copy =
        interaction::menu_item_center_for_tests(&state, viewer_bounds(), false).expect("menu");
    let click = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    send(
        &mut state,
        &document,
        click.clone(),
        mouse::Cursor::Available(copy),
        &mut clipboard,
    );
    assert!(clipboard.standard.is_none());
    assert!(state.context_menu.is_none());

    // 「全选」：选中整篇并写主选区。
    let right = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right));
    send(
        &mut state,
        &document,
        right,
        at(text_x, 30.0),
        &mut clipboard,
    );
    let select_all =
        interaction::menu_item_center_for_tests(&state, viewer_bounds(), true).expect("menu");
    send(
        &mut state,
        &document,
        click,
        mouse::Cursor::Available(select_all),
        &mut clipboard,
    );
    assert_eq!(
        state.selection_anchor,
        Some(TextPosition { row: 0, column: 0 })
    );
    assert_eq!(
        state.cursor,
        Some(TextPosition {
            row: document.len(),
            column: 0
        })
    );
    assert_eq!(clipboard.primary.as_deref(), Some(lines_text(20).as_str()));
}

fn lines_text(count: usize) -> String {
    (0..count)
        .map(|index| format!("line {index}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn copying_more_than_fifteen_megabytes_shows_a_notice_instead() {
    let document = document_from_bytes(lines(1_600_000), TextJump::Start);
    assert!(document.len() > crate::text_document::COPY_LIMIT_BYTES);
    let mut state = synced_state(&document);
    let mut clipboard = RecordingClipboard::default();
    state.is_focused = true;
    state.selection_anchor = Some(TextPosition { row: 0, column: 0 });
    state.cursor = Some(TextPosition {
        row: document.len(),
        column: 0,
    });
    selection::apply_key_binding(
        text_editor::Binding::<()>::Copy,
        &mut state,
        &document,
        &mut clipboard,
    );
    assert!(state.notice.is_some());
    assert!(clipboard.standard.is_none());
    assert!(state.pending_events.is_empty());
}

#[test]
fn the_focus_operation_gives_the_viewer_the_keyboard() {
    use iced::advanced::widget::operation::Focusable as _;
    let mut state = TextPreviewViewerState::default();
    assert!(!state.is_focused());
    state.focus();
    assert!(state.is_focused);
    state.unfocus();
    assert!(!state.is_focused);
}

#[test]
fn highlight_tokens_split_font_runs_and_carry_colours() {
    use crate::text_highlight::{TextToken, TokenKind};
    let spans = render::styled_spans_for_tests(
        "let 名字 = 1;",
        &[
            TextToken {
                range: 0..3,
                kind: TokenKind::Keyword,
            },
            TextToken {
                range: 13..14,
                kind: TokenKind::Number,
            },
        ],
    );
    assert_eq!(
        spans,
        vec![
            ("let".to_owned(), false, true),
            (" ".to_owned(), false, false),
            ("名字".to_owned(), true, false),
            (" = ".to_owned(), false, false),
            ("1".to_owned(), false, true),
            (";".to_owned(), false, false),
        ]
    );
}

#[test]
fn a_dark_palette_on_a_new_document_still_lays_out_the_text() {
    // 换文档时状态重置回默认（浅色）配色；深色主题下下一次布局发现配色不同，以前只清掉
    // 已排版的行、不重新排版，文字整片空白，只剩行号。
    let document = document_from_bytes(lines(20), TextJump::Start);
    let mut state = TextPreviewViewerState::default();
    for _ in 0..3 {
        sync_with_document(
            &mut state,
            &document,
            TextViewSettings::default(),
            HighlightPalette::Dark,
            Size::new(480.0, 400.0),
        );
        assert!(!state.retained_rows.is_empty(), "visible rows are laid out");
    }
    assert_eq!(state.palette, HighlightPalette::Dark);
}

/// 滚轮在查看器里惯性滚完：途中不向引擎报告可见范围（每条报告都是一条应用消息，
/// 会让所有窗口重建），停下后报一次。
#[test]
fn wheel_scrolls_inside_the_viewer_and_reports_the_range_once_settled() {
    let mut document = document_from_bytes(lines(400), TextJump::Start);
    let mut state = synced_state(&document);
    // 引擎收下报告的范围（宿主照此转交）。
    let deliver = |state: &mut TextPreviewViewerState, document: &mut TextPreviewDocument| {
        let mut delivered = 0;
        for event in std::mem::take(&mut state.pending_events) {
            if let TextViewerEvent::ViewportChanged(viewport) = event {
                let _ = document.accept_viewport(viewport);
                delivered += 1;
            }
        }
        delivered
    };
    queue_viewport_report(&mut state, &document);
    deliver(&mut state, &mut document);
    let mut clipboard = RecordingClipboard::default();
    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: -3.0 },
    });
    assert!(
        send(
            &mut state,
            &document,
            wheel,
            at(100.0, 100.0),
            &mut clipboard
        )
        .captured
    );

    let start = std::time::Instant::now();
    let mut reports = 0;
    for frame in 1..400 {
        let now = start + std::time::Duration::from_millis(16 * frame);
        let tick = Event::Window(iced::window::Event::RedrawRequested(now));
        let outcome = send(
            &mut state,
            &document,
            tick,
            at(100.0, 100.0),
            &mut clipboard,
        );
        queue_viewport_report(&mut state, &document);
        reports += deliver(&mut state, &mut document);
        if outcome.redraw.is_none() {
            break;
        }
    }
    assert!(!state.inertia.is_active());
    assert!(state.anchor > 0);
    assert_eq!(reports, 1);
}

/// 滚动途中只在引擎用得上时报告：刚换了窗口、靠近还没读到文件头尾的一端、或离上次
/// 报告的范围太远。
#[test]
fn the_document_wants_the_range_only_when_it_may_act_on_it() {
    let mut document = document_from_bytes(lines(200_000), TextJump::Start);
    let rows: Vec<u64> = document.rows().iter().map(|row| row.start).collect();
    let viewport = |first: usize| TextViewport {
        first_row: rows[first],
        last_row: rows[first + 30],
        at_bottom: false,
        cursor: None,
    };
    assert!(document.wants_viewport(viewport(0)));
    let _ = document.accept_viewport(viewport(0));
    assert!(!document.wants_viewport(viewport(10)));
    assert!(document.wants_viewport(viewport(120)));
    assert!(document.wants_viewport(viewport(rows.len() - 100)));
}

#[path = "touch_tests.rs"]
mod touch_tests;

#[path = "horizontal_tests.rs"]
mod horizontal_tests;

/// 行号栏只留最大行号要的位数：19 行的文件不为第三位空出位置（行号前面那块空白就是它）。
#[test]
fn the_line_number_gutter_fits_the_largest_line_number() {
    let digits = |count| {
        render::line_number_digit_count(&document_from_bytes(lines(count), TextJump::Start))
    };
    assert_eq!(digits(5), 2);
    assert_eq!(digits(19), 2);
    assert_eq!(digits(150), 3);
    assert_eq!(digits(12_000), 5);
}
