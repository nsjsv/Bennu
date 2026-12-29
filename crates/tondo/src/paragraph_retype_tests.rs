use super::*;
use crate::FontWeight;

fn laid(system: &mut TextSystem, text: &str, width: Option<f32>) -> Paragraph {
    system.paragraph(text, 14.0, FontWeight::Regular, width)
}

#[test]
fn typing_in_one_line_leaves_the_others_as_they_were_laid_out() {
    let mut system = TextSystem::new();
    let mut paragraph = laid(&mut system, "first\nsecond\nthird\nfourth", Some(200.0));
    let rows = |paragraph: &Paragraph| -> Vec<_> {
        let lines = paragraph.buffer.lines.iter();
        lines
            .map(|line| line.layout_opt().expect(LAID).as_ptr())
            .collect()
    };
    let before = rows(&paragraph);
    // 第二行多一个字、中间插进一行，第一行和后两行还是原来排好的那几份。
    paragraph.retype(&mut system, "first\nsecond!\nnew\nthird\nfourth");
    let after = rows(&paragraph);
    assert_eq!(after[0], before[0]);
    assert_eq!(after[3..], before[2..]);
    paragraph.retype(&mut system, "first\nfourth");
    assert_eq!(rows(&paragraph), [before[0], before[3]]);
}

/// 一步步随便改，每一步都和从头排的一样。
#[test]
fn a_retyped_paragraph_is_what_laying_it_out_anew_gives() {
    const PARTS: [&str; 12] = [
        "\n",
        "\r\n",
        "\n\n",
        "\r",
        "a",
        "photo 1.jpeg",
        "a long line that has to wrap",
        "\t",
        "照片",
        "שלום",
        "e\u{301}",
        " ",
    ];
    let mut system = TextSystem::new();
    let mut seed = 7_u64;
    let mut below = |sides: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % sides
    };
    for width in [None, Some(90.0)] {
        let mut parts: Vec<&str> = Vec::new();
        let mut paragraph = laid(&mut system, "", width);
        for _ in 0..150 {
            let from = below(parts.len() + 1);
            let to = (from + below(4)).min(parts.len());
            // 先只有英文，中途才有别的字：换排法的那一下也过到。
            let kinds = if parts.len() < 12 { 7 } else { PARTS.len() };
            let added: Vec<&str> = (0..below(5)).map(|_| PARTS[below(kinds)]).collect();
            parts.splice(from..to, added);
            let text = parts.concat();
            paragraph.retype(&mut system, &text);
            let anew = laid(&mut system, &text, width);
            assert_eq!(paragraph.text(), anew.text());
            assert_eq!(paragraph.places(), anew.places(), "{text:?}");
            assert_eq!(paragraph.starts, anew.starts, "{text:?}");
            assert_eq!(paragraph.tops, anew.tops, "{text:?}");
            assert_eq!(
                (paragraph.width, paragraph.height),
                (anew.width, anew.height)
            );
        }
    }
}
