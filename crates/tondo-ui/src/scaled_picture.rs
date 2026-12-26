//! 放得比看得见的地方大的一张图：只缩看得见的那一块，放到几十倍也只算一屏的像素；拖着、滚着走时大小没变，缩好的
//! 接着用，只缩新露出来的那一条。预览里放大的图片、文档的页都这样画。

use tondo::{Image, Painter, Rect, Resample};

/// 盖在整张图上面的一块更清楚的（超大图放大后读进来的块、SVG 看得见那部分的渲染）也一样：图和它占整张图的哪一部分
/// （左、上、右、下，0 到 1）。
pub type Piece<'a> = (&'a Image, [f32; 4]);

/// 占整张图的全部。
pub const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// 露出新的一边时至少多缩这么宽（物理像素）备着：接着拖的几帧不用再缩，也不会攒下一堆细条。
const STRIP: i32 = 96;

/// 缩好的样子。里面的位置都从整张图的左上角算起（物理像素），图挪到哪都照用。
#[derive(Default)]
pub struct ScaledPicture {
    /// 按什么缩的：图、大小、取法都没变的接着用。
    source: Source,
    /// 缩好了的是哪一块：里面处处有 `cuts` 盖着，不多不漏。
    covered: Rect,
    cuts: Vec<Cut>,
}

#[derive(Default, PartialEq)]
struct Source {
    pieces: Vec<(usize, [f32; 4])>,
    size: (i32, i32),
    resample: Resample,
}

fn identity((image, area): &Piece<'_>) -> (usize, [f32; 4]) {
    (image.identity(), *area)
}

/// 画好的一块：`image` 的 `region`（按它的像素算）占 `at`，只画 `part` 里的。大小正好的是缩好的（或者本来就这么大）；
/// 按 [`Resample::Quick`] 的画的时候才缩，每一帧都换大小时不缩一张扔一张。
struct Cut {
    /// 是哪张图的。
    piece: (usize, [f32; 4]),
    image: Image,
    region: [f64; 4],
    at: Rect,
    part: Rect,
}

impl ScaledPicture {
    /// 整张图缩到 `width × height`，看得见的是其中的 `visible`。`pieces` 靠后的盖在上面。
    pub fn show(
        &mut self,
        pieces: &[Piece<'_>],
        (width, height): (i32, i32),
        resample: Resample,
        visible: Rect,
    ) {
        let source = Source {
            pieces: pieces.iter().map(identity).collect(),
            size: (width, height),
            resample,
        };
        if self.source != source {
            self.follow(source, pieces);
        }
        let covered = self.covered;
        if !covered.intersects(visible) {
            self.cuts.clear();
            self.covered = visible;
            self.cut(visible, pieces);
            return;
        }
        let before = |visible: i32, covered: i32| match visible < covered {
            true => visible.min(covered - STRIP).max(0),
            false => covered,
        };
        let after = |visible: i32, covered: i32, end: i32| match visible > covered {
            true => visible.max(covered + STRIP).min(end),
            false => covered,
        };
        let grown = Rect::from_edges(
            before(visible.x, covered.x),
            before(visible.y, covered.y),
            after(visible.right(), covered.right(), width),
            after(visible.bottom(), covered.bottom(), height),
        );
        for strip in grown.minus(covered) {
            self.cut(strip, pieces);
        }
        self.covered = grown.intersect(visible.inset(-STRIP));
        for cut in &mut self.cuts {
            cut.part = cut.part.intersect(self.covered);
        }
        self.cuts.retain(|cut| !cut.part.is_empty());
    }

    /// 图、大小、取法变了。只是多了几块（读进来的细节一块块到）时别的不动，只缩多出来的。
    fn follow(&mut self, source: Source, pieces: &[Piece<'_>]) {
        let before = std::mem::replace(&mut self.source, source);
        let now = &self.source;
        let kept = (before.size, before.resample) == (now.size, now.resample)
            && before.pieces.iter().all(|old| now.pieces.contains(old));
        if !kept {
            self.covered = Rect::default();
            return;
        }
        let added = pieces
            .iter()
            .filter(|piece| !before.pieces.contains(&identity(piece)));
        for piece in added {
            self.cuts.extend(Cut::of(piece, &self.source, self.covered));
        }
        self.cuts.sort_by_key(|cut| {
            let mut order = self.source.pieces.iter();
            order.position(|piece| *piece == cut.piece)
        });
    }

    /// 整张图的左上角在 `(x, y)`。备着的那一条画在看得见的外面，由画笔裁掉。
    pub fn paint(&self, painter: &mut Painter, (x, y): (i32, i32)) {
        for cut in &self.cuts {
            let (at, part) = (cut.at.translate(x, y), cut.part.translate(x, y));
            painter.draw_image_region(&cut.image, cut.region, at, part, 0.0);
        }
    }

    /// 缩好 `region` 这一块。被上面不透明的整个盖住的不缩。
    fn cut(&mut self, region: Rect, pieces: &[Piece<'_>]) {
        let mut bare = vec![region];
        let mut cuts = Vec::new();
        for piece in pieces.iter().rev() {
            if bare.is_empty() {
                break;
            }
            let Some(cut) = Cut::of(piece, &self.source, region) else {
                continue;
            };
            if piece.0.is_opaque() {
                bare = bare
                    .into_iter()
                    .flat_map(|rest| rest.minus(cut.part))
                    .collect();
            }
            cuts.push(cut);
        }
        self.cuts.extend(cuts.into_iter().rev());
    }
}

impl Cut {
    /// 一块图落在 `region` 里的部分。块的边界按同一套取整，相邻两块正好接上，不留缝。
    fn of(piece: &Piece<'_>, source: &Source, region: Rect) -> Option<Self> {
        let (image, [left, top, right, bottom]) = *piece;
        let edge = |length: i32, fraction: f32| (length as f32 * fraction).round() as i32;
        let (width, height) = source.size;
        let placed = Rect::from_edges(
            edge(width, left),
            edge(height, top),
            edge(width, right),
            edge(height, bottom),
        );
        let part = placed.intersect(region);
        if part.is_empty() {
            return None;
        }
        let as_is = |image: &Image, region, at| Self {
            piece: identity(piece),
            image: image.clone(),
            region,
            at,
            part,
        };
        if (placed.width, placed.height) == (image.width() as i32, image.height() as i32) {
            return Some(as_is(image, image.whole(), placed));
        }
        // 这一块对应这张图的哪一块（按它的像素，带小数）。
        let per_x = f64::from(image.width()) / f64::from(placed.width);
        let per_y = f64::from(image.height()) / f64::from(placed.height);
        let taken = [
            f64::from(part.x - placed.x) * per_x,
            f64::from(part.y - placed.y) * per_y,
            f64::from(part.width) * per_x,
            f64::from(part.height) * per_y,
        ];
        Some(match source.resample {
            Resample::Quick => as_is(image, taken, part),
            Resample::Smooth | Resample::Pixels => {
                let size = (part.width as u32, part.height as u32);
                let scaled = image.region_scaled(taken, size.0, size.1, source.resample);
                as_is(&scaled, scaled.whole(), part)
            }
        })
    }
}
