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

/// 整行露着的一步记完，和一个个字地看记下的一样：从哪边露出多少都一样。
#[test]
fn a_line_recorded_at_once_is_the_same_as_letter_by_letter() {
    /// 每一步记了第几个字形、会画到哪。
    #[derive(Default)]
    struct Reached(Vec<(Range<u32>, Rect)>);

    impl Rasterizer for Reached {
        fn rasterize(&mut self, steps: &[Step], _regions: &[Rect]) {
            for step in steps {
                if let Command::Glyphs { range, .. } = &step.command {
                    self.0.push((range.clone(), step.reach));
                }
            }
        }
    }

    let mut text = TextSystem::new();
    let line = LineBox {
        top: 0.0,
        baseline: 14.0,
        height: 20.0,
    };
    let color = Color::hex(0x101010);
    for words in ["一行字 with letters, 12.5", "שלום عليكم", "i", ""] {
        let laid = text.line(words, 14.0, FontWeight::Regular);
        let glyphs = laid.laid_glyphs().to_vec();
        let run = text.glyph_run(&glyphs);
        for left in -200..220 {
            let steps = |draw: &dyn Fn(&mut Painter)| {
                let clip = Rect::new(0, 0, 180, 20);
                let (mut recorder, mut reached) = (Recorder::default(), Reached::default());
                draw(&mut Painting::new(&mut recorder, &mut reached, clip).region(clip));
                reached.0
            };
            let at_once = steps(&|painter| {
                record_line(painter, &glyphs, &run, (line, (left, 0)), &[color]);
            });
            let one_by_one = steps(&|painter| {
                record_row(painter, &glyphs, &run, |_, _| {
                    Some(GlyphPaint {
                        line,
                        origin: (left, 0),
                        color,
                    })
                });
            });
            assert_eq!(at_once, one_by_one, "{words} 从 {left} 开始");
        }
    }
}
