use tondo::FontWeight;

use super::*;

/// 每个字正画在哪、多浓，按字节的先后。
fn drawn(typing: &Typing, text: &Paragraph) -> Vec<(usize, f32, f32, f32)> {
    let places = text.places().into_iter();
    let mut drawn: Vec<_> = places
        .map(|place| {
            let Start { offset, alpha } = typing.drawn(place.byte);
            (place.byte, place.x + offset.0, place.top + offset.1, alpha)
        })
        .collect();
    drawn.sort_by_key(|(byte, ..)| *byte);
    drawn
}

/// 一步步随便改，有时上一趟还没走完：留下的字都从正画着的地方出发，新打的从看不见开始。
#[test]
fn letters_set_off_from_where_they_were_drawn() {
    const PARTS: [&str; 8] = [
        "\n",
        "\n",
        "a",
        "bc",
        "photo 1",
        "a line that has to wrap",
        "照片",
        " ",
    ];
    let mut system = TextSystem::new();
    let mut seed = 3_u64;
    let mut below = |sides: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % sides
    };
    let mut parts = vec!["one", "\n", "two", "\n", "three", "\n", "four"];
    let mut text = system.paragraph(&parts.concat(), 14.0, FontWeight::Regular, Some(90.0));
    let mut typing = Typing::new();
    for _ in 0..300 {
        let from = below(parts.len() + 1);
        let to = (from + below(3)).min(parts.len());
        let added: Vec<&str> = (0..below(3)).map(|_| PARTS[below(PARTS.len())]).collect();
        parts.splice(from..to, added);
        let shown = parts.concat();
        if shown == text.text() {
            continue;
        }
        let was = text.text().to_owned();
        let before = drawn(&typing, &text);
        typing.typed(&mut text, None, &shown, |text| {
            text.retype(&mut system, &shown)
        });
        let head = common_prefix(&was, &shown);
        let tail = common_suffix(&was[head..], &shown[head..]);
        for (byte, x, top, alpha) in drawn(&typing, &text) {
            let old = match byte {
                byte if byte < head => byte,
                byte if byte >= shown.len() - tail => byte + was.len() - shown.len(),
                _ => {
                    assert_eq!(alpha, 0.0, "新打的字从看不见开始");
                    continue;
                }
            };
            // 折行处的空格有时排、有时不排。
            let Ok(index) = before.binary_search_by_key(&old, |(byte, ..)| *byte) else {
                continue;
            };
            let (_, old_x, old_top, old_alpha) = before[index];
            assert!(
                (x - old_x).abs() < 0.51
                    && (top - old_top).abs() < 0.51
                    && alpha >= old_alpha - 0.01,
                "{was:?} 改成 {shown:?}，第 {byte} 个字节的字跳了：{:?} 到 {:?}",
                (old_x, old_top, old_alpha),
                (x, top, alpha)
            );
        }
        for _ in 0..below(6) * below(8) {
            typing.step(1.0 / 60.0);
        }
    }
}

#[test]
fn a_new_line_at_the_top_moves_the_rest_without_looking_at_every_letter() {
    let mut system = TextSystem::new();
    let list = "photo.jpeg\n".repeat(500);
    let mut text = system.paragraph(&list, 14.0, FontWeight::Regular, Some(200.0));
    let last = list.len() - 2;
    let was = text.caret(last).top;
    let mut typing = Typing::new();
    let shown = format!("\n{list}");
    typing.typed(&mut text, None, &shown, |text| {
        text.retype(&mut system, &shown)
    });
    assert!(typing.from.len() < 20, "一个个记的有 {}", typing.from.len());
    let now = text.caret(last + 1).top;
    assert!(now > was);
    assert_eq!(now + typing.drawn(last + 1).offset.1, was);
}
