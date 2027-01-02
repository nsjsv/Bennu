//! 直接画在交出去的那块内存上：外框一直盖在内容边上，怎么局部重画、滚动都和整个重画一样。

use super::WindowPixels;
use crate::{
    Axis, Color, Damage, Decorated, Frame, FrameGeometry, PaintTarget, Painter, Rect, Shift, Size,
};

const SIZE: (u32, u32) = (100, 60);

fn frame(margin: i32, radius: f32) -> Frame {
    let geometry = FrameGeometry {
        margin,
        radius,
        sigma: 6.0,
        offset: 2,
        border: 1.0,
    };
    let (width, height) = SIZE;
    Frame::new(Size { width, height }, geometry)
}

fn dressed(frame: &Frame, border: Color) -> Decorated<'_> {
    let shadow = Color::rgba(0.0, 0.0, 0.0, 0.4);
    Decorated {
        frame,
        border,
        shadow,
    }
}

fn light() -> Color {
    Color::rgba(1.0, 1.0, 1.0, 0.5)
}

/// 每一行、每一列颜色都不一样的内容，往左、往上滚了 `scrolled`；上面再混一层半透明的（混两遍就看得出来）。
fn draw(painter: &mut Painter, scrolled: (i32, i32)) {
    let whole = Rect::new(0, 0, SIZE.0 as i32, SIZE.1 as i32);
    let shade = |at: i32| (at * 37).rem_euclid(256) as f32 / 255.0;
    for y in 0..whole.height {
        let shade = shade(y + scrolled.1);
        let row = Rect::new(0, y, whole.width, 1);
        painter.fill_rect(row, Color::rgba(shade, 1.0 - shade, 0.3, 1.0));
    }
    for x in 0..whole.width {
        let column = Rect::new(x, 0, 1, whole.height);
        painter.fill_rect(column, Color::rgba(0.2, 0.9, shade(x + scrolled.0), 0.5));
    }
    painter.fill_rect(whole, Color::rgba(0.1, 0.2, 0.9, 0.25));
}

fn repaint(target: &mut dyn PaintTarget, areas: &[Rect], scrolled: (i32, i32)) -> Damage {
    let mut damage = Damage::default();
    let mut painting = target.painting();
    for area in areas {
        draw(&mut painting.region(*area), scrolled);
        damage.add(*area);
    }
    damage
}

struct Shown {
    window: WindowPixels,
    pixels: Vec<u8>,
}

impl Shown {
    fn new(decorated: Option<&Decorated>, scrolled: (i32, i32)) -> Self {
        let mut window = WindowPixels::default();
        assert!(window.place(SIZE, decorated));
        let (width, height) = window.surface_size();
        let pixels = vec![0; (width * height * 4) as usize];
        let mut shown = Self { window, pixels };
        let changed = shown.paint(decorated, |target| {
            assert!(target.fresh());
            let whole = target.bounds();
            repaint(target, &[whole], scrolled)
        });
        let whole = Rect::new(0, 0, width as i32, height as i32);
        assert_eq!(changed.rects(), [whole], "头一帧整个面都是新的");
        shown
    }

    fn paint(
        &mut self,
        decorated: Option<&Decorated>,
        paint: impl FnOnce(&mut dyn PaintTarget) -> Damage,
    ) -> Damage {
        self.window.paint(&mut self.pixels, decorated, paint)
    }

    /// 面上 `(x, y)` 那一点：R、G、B、A。
    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let index = (y * self.window.surface_size().0 as usize + x) * 4;
        let [b, g, r, a] = self.pixels[index..index + 4].try_into().unwrap();
        [r, g, b, a]
    }

    #[track_caller]
    fn assert_same(&self, wanted: &Self) {
        let width = self.window.surface_size().0 as usize;
        let pairs = self.pixels.chunks(4).zip(wanted.pixels.chunks(4));
        for (index, (got, wanted)) in pairs.enumerate() {
            assert_eq!(got, wanted, "({}, {})", index % width, index / width);
        }
    }
}

#[test]
fn the_frame_sits_around_and_on_the_edge_of_the_content() {
    let frame = frame(20, 12.0);
    let decorated = dressed(&frame, light());
    let mut shown = Shown::new(Some(&decorated), (0, 0));
    let whole = Rect::new(0, 0, 100, 60);
    shown.paint(Some(&decorated), |target| {
        target
            .painting()
            .region(whole)
            .fill_rect(whole, Color::hex(0x3366cc));
        let mut damage = Damage::default();
        damage.add(whole);
        damage
    });
    assert_eq!(shown.window.surface_size(), (140, 100));
    assert_eq!(shown.pixel(70, 50), [0x33, 0x66, 0xcc, 255], "中间原样");
    let edge = shown.pixel(70, 20);
    assert!(edge[0] > 0x33 && edge[3] == 255, "最外一圈描了边：{edge:?}");
    let corner = shown.pixel(20, 20);
    assert!(
        corner[3] < 255 && corner[2] < 0xcc,
        "圆角外面是阴影：{corner:?}"
    );
    let [above, below, far] = [18, 81, 97].map(|y| shown.pixel(70, y)[3]);
    assert!(
        below > above && below > far,
        "阴影往下偏、越远越淡：{above} {below} {far}"
    );
}

/// 重画边上、角上的一小块，混半透明的那一层不会混在盖过边框的颜色上。
#[test]
fn repainting_a_part_ends_up_like_repainting_everything() {
    for margin in [0, 20] {
        let frame = frame(margin, 12.0);
        let decorated = dressed(&frame, light());
        let mut shown = Shown::new(Some(&decorated), (0, 0));
        let wanted = Shown::new(Some(&decorated), (0, 0));
        for area in [
            Rect::new(0, 0, 25, 18),
            Rect::new(80, 40, 20, 20),
            Rect::new(0, 30, 100, 1),
            Rect::new(40, 20, 10, 10),
        ] {
            let changed = shown.paint(Some(&decorated), |target| repaint(target, &[area], (0, 0)));
            assert_eq!(changed.rects(), [area.translate(margin, margin)]);
            shown.assert_same(&wanted);
        }
    }
}

/// 一帧花多少只看画了多少：光标闪一下，不去碰别的行上的外框。
#[test]
fn a_small_repaint_leaves_the_frame_on_other_rows_alone() {
    let frame = frame(0, 12.0);
    let decorated = dressed(&frame, light());
    let mut shown = Shown::new(Some(&decorated), (0, 0));
    let marked = [(0, 5), (99, 29), (99, 35), (0, 59)];
    let marker = [1, 2, 3, 4];
    for (x, y) in marked {
        let index = (y * 100 + x) * 4;
        shown.pixels[index..index + 4].copy_from_slice(&marker);
    }
    let caret = Rect::new(80, 30, 20, 5);
    shown.paint(Some(&decorated), |target| repaint(target, &[caret], (0, 0)));
    for (x, y) in marked {
        let index = (y * 100 + x) * 4;
        assert_eq!(shown.pixels[index..index + 4], marker, "({x}, {y})");
    }
}

/// 滚动把像素整片挪走，边框和圆角不跟着挪。
#[test]
fn scrolling_leaves_the_frame_where_it_is() {
    for margin in [0, 20] {
        let frame = frame(margin, 12.0);
        let decorated = dressed(&frame, light());
        for list in [Rect::new(0, 0, 100, 60), Rect::new(30, 7, 70, 50)] {
            let mut shown = Shown::new(Some(&decorated), (0, 0));
            let mut scrolled = (0, 0);
            for (axis, step) in [8, 1, -5, 13, -17]
                .into_iter()
                .flat_map(|step| [(Axis::Vertical, step), (Axis::Horizontal, step)])
            {
                let shift = Shift { axis, by: -step };
                let (dx, dy) = shift.offset();
                scrolled = (scrolled.0 - dx, scrolled.1 - dy);
                shown.paint(Some(&decorated), |target| {
                    let exposed = target.shift_pixels(list, shift);
                    let across = match axis {
                        Axis::Horizontal => exposed.width,
                        Axis::Vertical => exposed.height,
                    };
                    assert_eq!(across, step.abs(), "只剩露出来的一条要画");
                    repaint(target, &[exposed], scrolled);
                    let mut damage = Damage::default();
                    damage.add(list);
                    damage
                });
                let mut wanted = Shown::new(Some(&decorated), (0, 0));
                wanted.paint(Some(&decorated), |target| {
                    repaint(target, &[list], scrolled)
                });
                shown.assert_same(&wanted);
            }
        }
    }
}

/// 窗口得了、失了焦点，边框换颜色：内容不用应用重画。
#[test]
fn a_recolored_frame_goes_on_without_repainting_the_content() {
    let frame = frame(20, 12.0);
    let mut shown = Shown::new(Some(&dressed(&frame, light())), (0, 3));
    let dark = dressed(&frame, Color::rgba(0.0, 0.0, 0.0, 0.8));
    shown.window.change_frame();
    let changed = shown.paint(Some(&dark), |target| {
        assert!(!target.fresh());
        Damage::default()
    });
    assert_eq!(changed.rects(), [Rect::new(0, 0, 140, 100)]);
    shown.assert_same(&Shown::new(Some(&dark), (0, 3)));
}

/// 外框去掉了、换了圆角，面和内容还是那么大：盖住的那一圈露出来的是内容。
#[test]
fn a_frame_that_goes_away_gives_the_content_back() {
    let narrow = frame(0, 4.0);
    let wide = frame(0, 12.0);
    let mut shown = Shown::new(Some(&dressed(&wide, light())), (0, 0));
    let kept = |target: &mut dyn PaintTarget| {
        assert!(!target.fresh());
        Damage::default()
    };
    shown.window.change_frame();
    shown.paint(Some(&dressed(&narrow, light())), kept);
    shown.assert_same(&Shown::new(Some(&dressed(&narrow, light())), (0, 0)));
    assert!(!shown.window.place(SIZE, None));
    shown.window.change_frame();
    shown.paint(None, kept);
    shown.assert_same(&Shown::new(None, (0, 0)));
}

#[test]
fn a_new_size_or_place_starts_over() {
    let frame = frame(20, 12.0);
    let decorated = dressed(&frame, light());
    let mut shown = Shown::new(Some(&decorated), (0, 0));
    assert!(!shown.window.place(SIZE, Some(&decorated)));
    assert!(
        shown.window.place(SIZE, None),
        "没了外面那一圈，内容挪了地方"
    );
    assert!(shown.window.place((101, 60), None));
}
