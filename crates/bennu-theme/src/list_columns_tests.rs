use super::*;
use iced::widget::Space;

fn demand(weight: f32, role: ColumnRole, floor: f32) -> ColumnDemand {
    ColumnDemand {
        weight,
        role,
        floor,
    }
}

/// 名称、修改时间、大小、类型，份数是默认列宽。
fn default_columns() -> [ColumnDemand; 4] {
    [
        demand(320.0, ColumnRole::Name, 100.0),
        demand(168.0, ColumnRole::Detail, 182.0),
        demand(96.0, ColumnRole::Detail, 96.0),
        demand(96.0, ColumnRole::Detail, 40.0),
    ]
}

fn assert_widths(actual: &[f32], expected: &[f32]) {
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert!(
            (actual - expected).abs() < 0.01,
            "{actual:?} != {expected:?}"
        );
    }
}

#[test]
fn wide_lists_split_by_weight() {
    let widths = allocate_list_column_widths(1360.0, &default_columns());

    assert_widths(&widths, &[640.0, 336.0, 192.0, 192.0]);
}

#[test]
fn narrow_lists_shrink_names_before_details() {
    let widths = allocate_list_column_widths(520.0, &default_columns());

    // 时间、大小抬到放得下，类型照比例；差的全从名称里扣。
    let kind = 520.0 * 96.0 / 680.0;
    assert_widths(&widths, &[520.0 - 182.0 - 96.0 - kind, 182.0, 96.0, kind]);
}

#[test]
fn names_at_their_floor_let_details_give_their_excess() {
    let widths = allocate_list_column_widths(420.0, &default_columns());

    assert_widths(&widths, &[100.0, 182.0, 96.0, 42.0]);
}

#[test]
fn lists_narrower_than_their_floors_lay_every_column_at_its_floor() {
    let widths = allocate_list_column_widths(209.0, &default_columns());

    // 不挤：整行比窗格宽，横向滚动去看。
    assert_widths(&widths, &[100.0, 182.0, 96.0, 40.0]);
}

#[test]
fn column_widths_fill_the_budget_or_overflow_it_at_their_floors() {
    let columns = default_columns();
    for step in 0..220 {
        let budget = step as f32 * 7.0;
        let widths = allocate_list_column_widths(budget, &columns);
        let total: f32 = widths.iter().sum();
        assert!(
            (total - budget.max(418.0)).abs() < 0.01,
            "{budget}: {widths:?}"
        );
        assert!(
            widths
                .iter()
                .zip(&columns)
                .all(|(width, column)| *width >= column.floor - 0.01),
            "{budget}: {widths:?}"
        );
    }
}

#[test]
fn a_column_floor_is_its_widest_candidate() {
    let half_em = |content: &str, size: f32| content.chars().count() as f32 * size * 0.5;
    let timestamp =
        ColumnSizing::detail(100.0, "Modified", ["0000-00-00 00:00:00".to_owned()], 13.0);
    let kind = ColumnSizing::detail(1.0, "Kind", [], 13.0);
    let name = ColumnSizing::name(1.0, "Name", 52.0, 13.0);
    // 设定的宽度（用户拖出来的列宽）也是最小宽度。
    let wide_kind = ColumnSizing::detail(96.0, "Kind", [], 13.0);

    assert_eq!(
        timestamp.floor_width(half_em),
        19.0 * 13.0 * 0.5 + VALUE_TRAILING_SPACE
    );
    assert_eq!(
        kind.floor_width(half_em),
        4.0 * LIST_HEADER_TEXT_SIZE * 0.5 + LIST_HEADER_LABEL_CHROME
    );
    assert_eq!(name.floor_width(half_em), 52.0 + NAME_KEEP_EMS * 13.0);
    assert_eq!(wide_kind.floor_width(half_em), 96.0);
}

#[test]
fn text_width_cache_drops_the_oldest_beyond_capacity() {
    let mut cache = TextWidthCache::default();
    for index in 0..=TEXT_WIDTH_CACHE_CAPACITY {
        cache.width(&index.to_string(), 13.0, Font::DEFAULT, || index as f32);
    }

    let mut measured_again = Vec::new();
    for index in [1, 0] {
        cache.width(&index.to_string(), 13.0, Font::DEFAULT, || {
            measured_again.push(index);
            0.0
        });
    }
    assert_eq!(measured_again, vec![0]);
    assert_eq!(
        cache.width("1", 12.0, Font::DEFAULT, || 99.0),
        99.0,
        "the size is part of the key"
    );
}

type TestColumns = ListColumns<'static, (), iced::Theme, ()>;

fn row_of(sizing: &Rc<ListColumnSizing>, cell_height: f32) -> TestColumns {
    let mut row = TestColumns::new(sizing.clone());
    for _ in 0..sizing.columns.len() {
        row = row.push(
            Space::new()
                .width(Length::Fill)
                .height(Length::Fixed(cell_height)),
            Space::new().width(Length::Fixed(LIST_COLUMN_GAP_WIDTH)),
        );
    }
    row
}

fn laid_out(mut row: TestColumns, width: f32, height: f32) -> layout::Node {
    let mut tree = widget::Tree::new(&row as &dyn Widget<(), iced::Theme, ()>);
    let limits = layout::Limits::new(Size::ZERO, Size::new(width, height));
    Widget::layout(&mut row, &mut tree, &(), &limits)
}

fn widths_of(node: &layout::Node) -> Vec<f32> {
    node.children()
        .iter()
        .map(|child| child.bounds().width)
        .collect()
}

fn name_and_modified() -> Rc<ListColumnSizing> {
    ListColumnSizing::new(
        vec![
            ColumnSizing::name(320.0, "Name", 0.0, 10.0),
            ColumnSizing::detail(168.0, "Modified", [], 13.0),
        ],
        16.0,
    )
}

#[test]
fn header_and_rows_put_every_column_at_the_same_place() {
    let sizing = name_and_modified();

    let header = laid_out(row_of(&sizing, 24.0), 600.0, 24.0);
    let row = laid_out(row_of(&sizing, 10.0), 600.0, 28.0);

    let columns_of = |node: &layout::Node| {
        node.children()
            .iter()
            .map(|child| (child.bounds().x, child.bounds().width))
            .collect::<Vec<_>>()
    };
    assert_eq!(columns_of(&header), columns_of(&row));
    // 600 宽放得下 320 + 168：按设定宽度的比例铺满（总宽减两个分隔）。
    let budget = 600.0 - 2.0 * LIST_COLUMN_GAP_WIDTH;
    assert_widths(
        &widths_of(&row),
        &[
            budget * 320.0 / 488.0,
            LIST_COLUMN_GAP_WIDTH,
            budget * 168.0 / 488.0,
            LIST_COLUMN_GAP_WIDTH,
        ],
    );
    assert_eq!(row.size().height, 10.0);
}

#[test]
fn a_row_narrower_than_its_floors_overflows_instead_of_squeezing() {
    let row = laid_out(row_of(&name_and_modified(), 10.0), 300.0, 28.0);

    assert_widths(
        &widths_of(&row),
        &[320.0, LIST_COLUMN_GAP_WIDTH, 168.0, LIST_COLUMN_GAP_WIDTH],
    );
    assert_eq!(row.size().width, 488.0 + 2.0 * LIST_COLUMN_GAP_WIDTH);
}

#[test]
fn a_row_is_as_narrow_as_its_floors_gaps_and_padding() {
    // 320 + 168 + 两个分隔 + 左右内边距 16。
    assert_eq!(
        name_and_modified().natural_width(&()),
        488.0 + 2.0 * LIST_COLUMN_GAP_WIDTH + 16.0
    );
}

fn one_name_column() -> Rc<ListColumnSizing> {
    ListColumnSizing::new(vec![ColumnSizing::name(1.0, "Name", 0.0, 10.0)], 0.0)
}

#[test]
fn cells_are_centered_in_a_taller_row() {
    let mut row = TestColumns::new(one_name_column()).push(
        Space::new().width(Length::Fill).height(Length::Fixed(10.0)),
        Space::new()
            .width(Length::Fixed(LIST_COLUMN_GAP_WIDTH))
            .height(Length::Fixed(28.0)),
    );
    let mut tree = widget::Tree::new(&row as &dyn Widget<(), iced::Theme, ()>);
    let limits = layout::Limits::new(Size::ZERO, Size::new(200.0, 28.0));
    let node = Widget::layout(&mut row, &mut tree, &(), &limits);

    assert_eq!(node.children()[0].bounds().y, 9.0);
}

#[test]
fn separators_that_fill_the_height_take_the_height_of_the_row() {
    // 表头的拖动热区高度是 Fill，表头又在不限高的滚动区里：不能把整行撑成无穷高。
    let mut header = TestColumns::new(one_name_column()).push(
        Space::new().width(Length::Fill).height(Length::Fixed(24.0)),
        Space::new()
            .width(Length::Fixed(LIST_COLUMN_GAP_WIDTH))
            .height(Length::Fill),
    );
    let mut tree = widget::Tree::new(&header as &dyn Widget<(), iced::Theme, ()>);
    let limits = layout::Limits::new(Size::ZERO, Size::new(200.0, f32::INFINITY));
    let node = Widget::layout(&mut header, &mut tree, &(), &limits);

    assert_eq!(node.size().height, 24.0);
    let separator = node.children()[1].bounds();
    assert_eq!((separator.y, separator.height), (0.0, 24.0));
}
