use super::*;

fn command_button(action: ShortcutAction) -> ToolbarItem {
    ToolbarItem::Button(ShortcutTarget::Builtin(action))
}

fn action_button(id: ActionId) -> ToolbarItem {
    ToolbarItem::Button(ShortcutTarget::Action(id))
}

fn names(items: &[&str]) -> Vec<String> {
    items.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn toolbar_layout_reads_back_what_it_stored() {
    let mut layout = ToolbarLayout::default();
    // 顶部排两行：读回来还是两行，第二行从同一个地方开始。
    layout.insert(
        ToolbarItem::LocalSend,
        ToolbarBar::Top,
        ToolbarRow::Second,
        0,
    );
    let [top, top_second] = layout.storage_names(ToolbarBar::Top);
    let [bottom, bottom_second] = layout.storage_names(ToolbarBar::Bottom);
    assert_eq!(top_second, ["local_send"]);
    assert!(bottom_second.is_empty());
    let (read, dropped) =
        ToolbarLayout::from_storage_names([&top, &top_second], [&bottom, &bottom_second]);
    assert_eq!(read, layout);
    assert!(!dropped);
}

#[test]
fn toolbar_layout_keeps_actions_whose_file_is_gone() {
    let (read, dropped) = ToolbarLayout::from_storage_names(
        [
            &names(&["action:deploy", "servicemenu:tools.desktop/hash"]),
            &[],
        ],
        [&[], &[]],
    );
    assert_eq!(
        read.items(ToolbarBar::Top),
        [
            action_button(ActionId::from_file_stem("deploy")),
            action_button(ActionId::service_menu("tools.desktop", "hash")),
        ]
    );
    assert!(!dropped);
}

#[test]
fn toolbar_layout_drops_unknown_names_and_reports_it() {
    let (read, dropped) = ToolbarLayout::from_storage_names(
        [&names(&["navigate_back", "teleport"]), &[]],
        [&[], &[]],
    );
    assert_eq!(
        read.items(ToolbarBar::Top),
        [command_button(ShortcutAction::NavigateBack)]
    );
    assert!(dropped);
}

#[test]
fn toolbar_layout_keeps_one_of_each_item_across_both_bars() {
    let (read, dropped) = ToolbarLayout::from_storage_names(
        [&names(&["copy", "address_bar"]), &names(&["copy"])],
        [&names(&["address_bar", "paste"]), &[]],
    );
    assert_eq!(
        read.items(ToolbarBar::Top),
        [
            command_button(ShortcutAction::Copy),
            ToolbarItem::AddressBar,
        ]
    );
    assert_eq!(
        read.items(ToolbarBar::Bottom),
        [command_button(ShortcutAction::Paste)]
    );
    assert!(dropped);
}

#[test]
fn toolbar_layout_allows_any_number_of_separators_and_spaces() {
    let stored = names(&["separator", "flexible_space", "separator", "flexible_space"]);
    let (read, dropped) = ToolbarLayout::from_storage_names([&stored, &[]], [&stored, &[]]);
    assert_eq!(read.storage_names(ToolbarBar::Top)[0], stored);
    assert_eq!(read.storage_names(ToolbarBar::Bottom)[0], stored);
    assert!(!dropped);
}

#[test]
fn storage_names_never_collide() {
    let mut items: Vec<ToolbarItem> = ELEMENT_NAMES.iter().map(|(item, _)| item.clone()).collect();
    items.extend(ShortcutAction::all().iter().copied().map(command_button));
    items.push(action_button(ActionId::from_file_stem("search")));
    items.push(action_button(ActionId::service_menu("a.desktop", "copy")));
    items.push(ToolbarItem::LocalSendDevice("3f9a".to_owned()));
    for item in items {
        assert_eq!(
            ToolbarItem::from_storage_name(&item.storage_name()),
            Some(item.clone()),
            "{item:?}"
        );
    }
}

#[test]
fn toolbar_layout_insert_moves_an_item_that_is_already_placed() {
    let mut layout = ToolbarLayout::default();
    layout.insert(
        ToolbarItem::AddressBar,
        ToolbarBar::Bottom,
        ToolbarRow::First,
        0,
    );
    assert!(!layout
        .items(ToolbarBar::Top)
        .contains(&ToolbarItem::AddressBar));
    assert_eq!(layout.items(ToolbarBar::Bottom)[0], ToolbarItem::AddressBar);

    let separators = |layout: &ToolbarLayout| {
        layout
            .items(ToolbarBar::Top)
            .iter()
            .filter(|item| **item == ToolbarItem::Separator)
            .count()
    };
    let before = separators(&layout);
    layout.insert(
        ToolbarItem::Separator,
        ToolbarBar::Top,
        ToolbarRow::First,
        0,
    );
    assert_eq!(separators(&layout), before + 1);
}

#[test]
fn toolbar_layout_remove_then_insert_is_a_move() {
    let mut layout = ToolbarLayout::default();
    let first = layout.remove(ToolbarBar::Top, 0).expect("后退");
    layout.insert(first.clone(), ToolbarBar::Top, ToolbarRow::First, 2);
    assert_eq!(layout.items(ToolbarBar::Top)[2], first);
    assert_eq!(layout.remove(ToolbarBar::Bottom, 99), None);
    // 超出末尾就放末尾。
    layout.insert(
        ToolbarItem::FlexibleSpace,
        ToolbarBar::Bottom,
        ToolbarRow::First,
        99,
    );
    assert_eq!(
        layout.items(ToolbarBar::Bottom).last(),
        Some(&ToolbarItem::FlexibleSpace)
    );
}

/// 放进还没有的第二行就有了第二行；两行之间挪来挪去，分界跟着走；哪一行拿空了就只剩一行。
#[test]
fn toolbar_layout_rows_appear_move_and_collapse() {
    let copy = command_button(ShortcutAction::Copy);
    let paste = command_button(ShortcutAction::Paste);
    let mut layout = ToolbarLayout::default();
    let top_len = layout.items(ToolbarBar::Top).len();
    assert_eq!(layout.second_row(ToolbarBar::Top), None);

    layout.insert(copy.clone(), ToolbarBar::Top, ToolbarRow::Second, 0);
    assert_eq!(layout.second_row(ToolbarBar::Top), Some(top_len));
    // 第二行的位置按整条算，放不进第一行那一段。
    layout.insert(paste.clone(), ToolbarBar::Top, ToolbarRow::Second, 0);
    assert_eq!(layout.items(ToolbarBar::Top)[top_len], paste);
    assert_eq!(layout.second_row(ToolbarBar::Top), Some(top_len));

    // 第一行的项挪进第二行：第一行少一项，分界前移。
    let back = layout.remove(ToolbarBar::Top, 0).expect("后退");
    layout.insert(
        back.clone(),
        ToolbarBar::Top,
        ToolbarRow::Second,
        usize::MAX,
    );
    assert_eq!(layout.second_row(ToolbarBar::Top), Some(top_len - 1));
    assert_eq!(layout.items(ToolbarBar::Top).last(), Some(&back));

    // 第二行的项一个个拿走，拿空了就只剩一行。
    for _ in 0..3 {
        let start = layout.second_row(ToolbarBar::Top).expect("还有第二行");
        layout.remove(ToolbarBar::Top, start);
    }
    assert_eq!(layout.second_row(ToolbarBar::Top), None);

    // 第一行拿空了：第二行就是第一行。
    let mut layout =
        ToolbarLayout::from_storage_names([&names(&["copy"]), &names(&["paste"])], [&[], &[]]).0;
    assert_eq!(layout.second_row(ToolbarBar::Top), Some(1));
    layout.remove(ToolbarBar::Top, 0);
    assert_eq!(layout.second_row(ToolbarBar::Top), None);
    assert_eq!(layout.items(ToolbarBar::Top), [paste]);
}

/// 把放在别处的项拖进第二行：先从原处拿掉（分界跟着前移），再放进去。
#[test]
fn toolbar_layout_moving_an_item_into_the_second_row_keeps_both_rows_right() {
    let copy = command_button(ShortcutAction::Copy);
    let paste = command_button(ShortcutAction::Paste);
    let cut = command_button(ShortcutAction::Cut);
    let mut layout = ToolbarLayout::from_storage_names(
        [&names(&["copy", "paste"]), &names(&["cut"])],
        [&[], &[]],
    )
    .0;
    // 拿掉之后是「粘贴 | 剪切」，位置 1 是第二行开头。
    layout.insert(copy.clone(), ToolbarBar::Top, ToolbarRow::Second, 1);
    assert_eq!(layout.items(ToolbarBar::Top), [paste, copy, cut]);
    assert_eq!(layout.second_row(ToolbarBar::Top), Some(1));
}
