use tondo::{Color, Rect};

use super::{merged, touch, Reach};
use crate::frame::{Batch, Pass, Sheet};
use crate::shapes::ShapeInstance;
use crate::sprites::SpriteInstance;

/// 照着记的先后一个个加进来，和一帧里一样：连着同一种画法的是一批。
#[derive(Default)]
struct Recorded {
    batches: Vec<Batch>,
    shapes: Vec<ShapeInstance>,
    sprites: Vec<SpriteInstance>,
}

impl Recorded {
    fn add(&mut self, pass: Pass, rect: Rect) {
        let end = if pass.draws_shapes() {
            let shape = ShapeInstance::fill(rect, rect, Color::hex(0)).expect("不是空的");
            self.shapes.push(shape);
            self.shapes.len()
        } else {
            let sprite = SpriteInstance::mask(rect, 0.0, rect, Color::hex(0)).expect("不是空的");
            self.sprites.push(sprite);
            self.sprites.len()
        } as u32;
        let reach = [rect.x, rect.y, rect.right(), rect.bottom()].map(|edge| edge as f32);
        match self.batches.last_mut() {
            Some(batch) if batch.pass == pass => {
                batch.instances.end = end;
                batch.reach = super::cover(batch.reach, reach);
            }
            _ => self.batches.push(Batch {
                pass,
                instances: end - 1..end,
                reach,
            }),
        }
    }

    /// 照现在的批，一个个画的先后：画法和画到哪。
    fn drawn(&self) -> Vec<(Pass, Reach)> {
        let of = |batch: &Batch| -> Vec<(Pass, Reach)> {
            let range = batch.instances.start as usize..batch.instances.end as usize;
            let reaches: Vec<Reach> = match batch.pass.draws_shapes() {
                true => self.shapes[range]
                    .iter()
                    .map(ShapeInstance::reach)
                    .collect(),
                false => self.sprites[range]
                    .iter()
                    .map(SpriteInstance::reach)
                    .collect(),
            };
            reaches
                .into_iter()
                .map(|reach| (batch.pass, reach))
                .collect()
        };
        self.batches.iter().flat_map(of).collect()
    }

    fn merge(&mut self) {
        let batches = std::mem::take(&mut self.batches);
        self.batches = merged(batches, &mut self.shapes, &mut self.sprites);
    }
}

#[test]
fn a_table_of_cells_and_words_is_drawn_in_one_batch_of_each() {
    let mut recorded = Recorded::default();
    recorded.add(Pass::Clear, Rect::new(0, 0, 1600, 1200));
    for row in 0..30 {
        for column in 0..20 {
            let (x, y) = (column * 80, row * 40);
            recorded.add(Pass::Blend, Rect::new(x, y, 80, 40));
            for letter in 0..5 {
                recorded.add(
                    Pass::Atlas(Sheet::Masks),
                    Rect::new(x + 10 + letter * 12, y + 8, 11, 20),
                );
            }
        }
    }
    recorded.merge();
    let passes: Vec<Pass> = recorded.batches.iter().map(|batch| batch.pass).collect();
    assert!(passes == [Pass::Clear, Pass::Blend, Pass::Atlas(Sheet::Masks)]);
    assert_eq!(recorded.drawn().len(), 1 + 600 + 3000, "一个不少");
}

/// 随便记一堆互相压着的：并完一个不少，碰得着的两个还是先记的先画。
#[test]
fn whatever_overlaps_is_still_drawn_in_the_order_it_was_recorded() {
    let passes = [
        Pass::Clear,
        Pass::Blend,
        Pass::Atlas(Sheet::Masks),
        Pass::Atlas(Sheet::Colors),
    ];
    let mut seed = 7u64;
    let mut random = |below: i32| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((seed >> 33) % below as u64) as i32
    };
    let mut merges = 0;
    for _ in 0..200 {
        let mut recorded = Recorded::default();
        for _ in 0..60 {
            let largest = [30, 120, 700][random(3) as usize];
            let pass = passes[random(4) as usize];
            let (x, y) = (random(800), random(600));
            recorded.add(
                pass,
                Rect::new(x, y, 1 + random(largest), 1 + random(largest)),
            );
        }
        let before = recorded.drawn();
        let batches = recorded.batches.len();
        recorded.merge();
        merges += batches - recorded.batches.len();
        let after = recorded.drawn();
        assert_eq!(after.len(), before.len());
        let place = |wanted: &(Pass, Reach)| {
            after
                .iter()
                .position(|drawn| drawn == wanted)
                .expect("还在")
        };
        for (later, above) in before.iter().enumerate() {
            for below in before[..later]
                .iter()
                .filter(|below| touch(below.1, above.1))
            {
                assert!(place(below) < place(above) || below == above);
            }
        }
    }
    assert!(merges > 200, "没怎么并，试不出什么：{merges}");
}
