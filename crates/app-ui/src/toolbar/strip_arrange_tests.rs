use super::*;

use SlotKind::{Break, Button, Fixed, Text};

const FLEX: SlotKind = SlotKind::Flex { min: 0.0 };

/// 顶部：分段按钮 34 宽、底槽两端各 3、簇间 8。
const TOP: StripMetrics = StripMetrics {
    cluster_spacing: 8.0,
    run_inset: 3.0,
    overflow_width: 34.0,
};
/// 底部：没有底槽，簇间 18。
const BOTTOM: StripMetrics = StripMetrics {
    cluster_spacing: 18.0,
    run_inset: 0.0,
    overflow_width: 27.0,
};
const ADDRESS: SlotKind = SlotKind::Field { min: 200.0 };

/// 默认顶栏：后退 前进 上一级 · 地址栏 · 搜索框 · 弹性空白 · 三个视图 · 分隔 · 右侧面板。
fn default_top() -> (Vec<SlotKind>, Vec<f32>) {
    let kinds = vec![
        Button, Button, Button, ADDRESS, Fixed, FLEX, Button, Button, Button, Break, Button,
    ];
    let natural = vec![
        34.0, 34.0, 34.0, 200.0, 140.0, 0.0, 34.0, 34.0, 34.0, 0.0, 34.0,
    ];
    (kinds, natural)
}

fn xs(arrangement: &Arrangement) -> Vec<Option<(f32, f32)>> {
    arrangement
        .slots
        .iter()
        .map(|span| span.map(|span| (span.x, span.width)))
        .collect()
}

#[test]
fn toolbar_arrange_puts_the_default_top_bar_where_the_fixed_row_had_it() {
    // 自定义之前是一行间距 8 的 Row：三组分段按钮各自带 3 的底槽边，地址栏占满剩下的。
    let (kinds, natural) = default_top();
    let arrangement = arrange(&kinds, &natural, 1000.0, &TOP);
    assert_eq!(
        xs(&arrangement),
        [
            Some((3.0, 34.0)),
            Some((37.0, 34.0)),
            Some((71.0, 34.0)),
            Some((116.0, 572.0)),
            Some((696.0, 140.0)),
            Some((836.0, 0.0)),
            Some((847.0, 34.0)),
            Some((881.0, 34.0)),
            Some((915.0, 34.0)),
            Some((952.0, 0.0)),
            Some((963.0, 34.0)),
        ]
    );
    assert_eq!(
        arrangement.runs,
        [
            Span {
                x: 0.0,
                width: 108.0
            },
            Span {
                x: 844.0,
                width: 108.0
            },
            Span {
                x: 960.0,
                width: 40.0
            },
        ]
    );
    assert_eq!(arrangement.overflow, None);
}

#[test]
fn toolbar_arrange_narrows_the_address_bar_before_hiding_buttons() {
    let (kinds, natural) = default_top();
    // 地址栏最窄 200 时正好放下。
    let arrangement = arrange(&kinds, &natural, 628.0, &TOP);
    assert!(arrangement.hidden.is_empty());
    assert_eq!(
        arrangement.slots[3],
        Some(Span {
            x: 116.0,
            width: 200.0
        })
    );
}

#[test]
fn toolbar_arrange_hides_buttons_from_the_end_into_the_overflow() {
    let (kinds, natural) = default_top();
    let arrangement = arrange(&kinds, &natural, 600.0, &TOP);
    // 先收右侧面板，「»」占了它的位置还差，再收图标视图。
    assert_eq!(arrangement.hidden, [8, 10]);
    assert_eq!(arrangement.slots[8], None);
    assert_eq!(
        arrangement.slots[3],
        Some(Span {
            x: 116.0,
            width: 206.0
        })
    );
    let overflow = arrangement.overflow.expect("有收起的项就有「»」");
    assert_eq!(overflow.end() + TOP.run_inset, 600.0);
}

#[test]
fn toolbar_arrange_cuts_text_only_after_every_button_is_hidden() {
    let kinds = [Text, Button];
    let arrangement = arrange(&kinds, &[150.0, 27.0], 100.0, &BOTTOM);
    assert_eq!(arrangement.hidden, [1]);
    // 「»」27 + 簇间 18，剩给文字 55。
    assert_eq!(
        arrangement.slots[0],
        Some(Span {
            x: 0.0,
            width: 55.0
        })
    );
    assert_eq!(
        arrangement.overflow,
        Some(Span {
            x: 73.0,
            width: 27.0
        })
    );
}

#[test]
fn toolbar_arrange_gives_flexible_space_the_rest_only_without_an_address_bar() {
    // 默认底部条：选中统计 · 空着的键盘状态 · 弹性空白 · 终端。
    let kinds = [Text, Text, FLEX, Button];
    let arrangement = arrange(&kinds, &[150.0, 0.0, 0.0, 27.0], 800.0, &BOTTOM);
    assert_eq!(
        xs(&arrangement),
        [
            Some((0.0, 150.0)),
            Some((150.0, 0.0)),
            Some((150.0, 605.0)),
            Some((773.0, 27.0)),
        ]
    );

    let (kinds, natural) = default_top();
    let arrangement = arrange(&kinds, &natural, 1000.0, &TOP);
    assert_eq!(
        arrangement.slots[5],
        Some(Span {
            x: 836.0,
            width: 0.0
        })
    );
}

#[test]
fn toolbar_arrange_splits_button_groups_at_separators_and_other_items() {
    let kinds = [Button, Break, Button, Fixed, Button];
    let arrangement = arrange(&kinds, &[34.0, 0.0, 34.0, 100.0, 34.0], 400.0, &TOP);
    assert_eq!(
        arrangement.runs,
        [
            Span {
                x: 0.0,
                width: 40.0
            },
            Span {
                x: 48.0,
                width: 40.0
            },
            Span {
                x: 204.0,
                width: 40.0
            },
        ]
    );
}

#[test]
fn toolbar_arrange_keeps_a_flexible_space_at_its_minimum_beside_an_address_bar() {
    // 编辑时弹性空白至少 40 宽，好看见、好抓；有地址栏时也只有这么宽，剩下的还归地址栏。
    let kinds = [ADDRESS, SlotKind::Flex { min: 40.0 }, Button];
    let arrangement = arrange(&kinds, &[200.0, 0.0, 34.0], 500.0, &TOP);
    assert_eq!(arrangement.slots[1].map(|span| span.width), Some(40.0));
    assert_eq!(
        arrangement.slots[0].map(|span| span.width),
        Some(500.0 - 40.0 - 8.0 - 40.0)
    );
}

#[test]
fn toolbar_arrange_runs_wrap_exactly_their_first_and_last_buttons() {
    // 编辑时底槽按头尾两个按钮画出来的位置重新围；不滑的时候围出来的必须就是排好的底槽。
    let (kinds, natural) = default_top();
    let arrangement = arrange(&kinds, &natural, 600.0, &TOP);
    assert_eq!(arrangement.run_buttons, [Some((0, 2)), Some((6, 7)), None]);
    for (run, buttons) in arrangement.runs.iter().zip(&arrangement.run_buttons) {
        if let Some((first, last)) = buttons {
            let first = arrangement.slots[*first].expect("露着");
            let last = arrangement.slots[*last].expect("露着");
            assert_eq!(first.x - TOP.run_inset, run.x);
            assert_eq!(last.end() + TOP.run_inset, run.end());
        }
    }
}
