use super::*;
use crate::{FontStyle, FontWeight, Painting, Rasterizer, Recorder, Step, TextSystem};

/// 不画，只留下每一步记了第几个字形。
#[derive(Default)]
struct Recorded(Vec<Range<u32>>);

impl Rasterizer for Recorded {
    fn rasterize(&mut self, steps: &[Step], _regions: &[Rect]) {
        let range = |step: &Step| match &step.command {
            Command::Glyphs { range, .. } => Some(range.clone()),
            _ => None,
        };
        self.0.extend(steps.iter().filter_map(range));
    }
}

fn recorded(clip: Rect, draw: impl FnOnce(&mut Painter)) -> Vec<Range<u32>> {
    let (mut recorder, mut recorded) = (Recorder::default(), Recorded::default());
    draw(&mut Painting::new(&mut recorder, &mut recorded, clip).region(clip));
    recorded.0
}

/// 一行有几万个字、只露出中间一截：只记露得出来的那几个，画一帧的活不随这一行多长变。
#[test]
fn a_long_line_records_only_the_letters_that_show() {
    let mut text = TextSystem::new();
    let line = text.line(&"0123456789".repeat(2000), 14.0, FontWeight::Regular);
    let left = -(line.width() / 2.0) as i32;
    let clip = Rect::new(0, 0, 200, 20);
    let shown = recorded(clip, |painter| {
        line.draw(painter, &mut text, left, 0, Color::hex(0x101010));
    });
    let [range] = &shown[..] else {
        panic!("一种颜色的一行只有一步：{shown:?}");
    };
    assert!(range.contains(&10_000), "{range:?}");
    assert!(range.len() < 60, "{range:?}");
}

/// 画法变了才另起一步：三截两种颜色是三步，省略号截掉的不记。
#[test]
fn letters_drawn_alike_share_one_step() {
    let mut text = TextSystem::new();
    let plain = FontStyle::default();
    let line = text.rich_line(&[("abc", plain), ("def", plain), ("ghi", plain)], 14.0);
    let clip = Rect::new(0, 0, 400, 20);
    let mut steps = |colors: &[Color], width: i32| {
        recorded(clip, |painter| {
            line.draw_spans(painter, &mut text, (0, 0), width, colors);
        })
    };
    let (dark, light) = (Color::hex(0x101010), Color::hex(0x808080));
    assert_eq!(steps(&[dark; 3], 400), std::slice::from_ref(&(0..9)));
    assert_eq!(steps(&[dark, light, dark], 400), [0..3, 3..6, 6..9]);
    // 后面那一步是省略号自己。
    let cut = steps(&[dark; 3], line.width() as i32 - 8);
    assert_eq!(cut.len(), 2, "{cut:?}");
    assert!(cut[0].start == 0 && cut[0].end < 9, "{cut:?}");
}
