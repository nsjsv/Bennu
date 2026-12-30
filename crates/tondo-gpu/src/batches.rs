//! 一段里先后记下的批重排：互相碰不到的谁先画都一样，同一种画法的并成一批。格子的底和字交替着记，照先后画的话
//! 几百格就是上千次小的绘制，光录命令就要一毫秒。

use crate::frame::Batch;
use crate::shapes::ShapeInstance;
use crate::sprites::SpriteInstance;

/// 找谁碰着谁时把画布分成这么大一格（像素），一批只和落在同几格里的比。
const TILE: f32 = 64.0;
const NONE: u32 = u32::MAX;

/// 一批画到的范围：左、上、右、下。
pub(crate) type Reach = [f32; 4];

pub(crate) fn cover(a: Reach, b: Reach) -> Reach {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

fn touch(a: Reach, b: Reach) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// 并好的批，实例跟着挪到一起。碰得着的两批还是先记的先画。
pub(crate) fn merged(
    batches: Vec<Batch>,
    shapes: &mut [ShapeInstance],
    sprites: &mut [SpriteInstance],
) -> Vec<Batch> {
    // 相邻的两批画法一定不同，三批才可能有并得起来的。
    if batches.len() < 3 {
        return batches;
    }
    let levels = levels(&batches);
    let mut groups: Vec<(u32, Vec<usize>)> = Vec::new();
    for (index, (batch, level)) in batches.iter().zip(&levels).enumerate() {
        let same = |(at, members): &&mut (u32, Vec<usize>)| {
            at == level && batches[members[0]].pass == batch.pass
        };
        match groups.iter_mut().find(same) {
            Some((_, members)) => members.push(index),
            None => groups.push((*level, vec![index])),
        }
    }
    if groups.len() == batches.len() {
        return batches;
    }
    groups.sort_by_key(|(level, _)| *level);
    let members = |of_shapes: bool| {
        let batches = &batches;
        groups
            .iter()
            .flat_map(|(_, members)| members)
            .map(move |index| &batches[*index])
            .filter(move |batch| batch.pass.draws_shapes() == of_shapes)
            .map(|batch| batch.instances.clone())
    };
    let first_shape = gather(shapes, members(true));
    let first_sprite = gather(sprites, members(false));
    let mut next = [first_sprite, first_shape];
    groups
        .iter()
        .map(|(_, members)| {
            let first = &batches[members[0]];
            let next = &mut next[usize::from(first.pass.draws_shapes())];
            let start = *next;
            *next += members
                .iter()
                .map(|index| batches[*index].instances.len() as u32)
                .sum::<u32>();
            Batch {
                pass: first.pass,
                instances: start..*next,
                reach: members.iter().fold(first.reach, |reach, index| {
                    cover(reach, batches[*index].reach)
                }),
            }
        })
        .collect()
}

/// 每一批在第几层：碰得着的里面先记的不在它上面，画法不同的在它下面。同一层的谁先画都一样。
fn levels(batches: &[Batch]) -> Vec<u32> {
    let whole = batches
        .iter()
        .fold(batches[0].reach, |whole, batch| cover(whole, batch.reach));
    let columns = ((whole[2] - whole[0]) / TILE) as usize + 1;
    let rows = ((whole[3] - whole[1]) / TILE) as usize + 1;
    // 每一格里有哪几批，后放的在前：`heads` 是头一个在 `links` 里的位置，`links` 是（第几批，下一个的位置）。
    let mut heads = vec![NONE; columns * rows];
    let mut links: Vec<(u32, u32)> = Vec::with_capacity(batches.len() * 4);
    let mut levels: Vec<u32> = Vec::with_capacity(batches.len());
    for (index, batch) in batches.iter().enumerate() {
        let below = |other: usize| match touch(batches[other].reach, batch.reach) {
            true => levels[other] + u32::from(batches[other].pass != batch.pass),
            false => 0,
        };
        let across = |from: f32, to: f32, origin: f32| {
            ((from - origin) / TILE) as usize..=((to - origin) / TILE) as usize
        };
        let across_columns = across(batch.reach[0], batch.reach[2], whole[0]);
        let across_rows = across(batch.reach[1], batch.reach[3], whole[1]);
        let covered = across_rows.clone().count() * across_columns.clone().count();
        let tiles = across_rows.flat_map(|row| {
            across_columns
                .clone()
                .map(move |column| row * columns + column)
        });
        // 占的格子比前面的批还多：直接和前面的一批批比。
        let level = match covered > index {
            true => (0..index).map(below).max(),
            false => tiles
                .clone()
                .flat_map(|tile| {
                    let first = (heads[tile] != NONE).then(|| links[heads[tile] as usize]);
                    std::iter::successors(first, |(_, next)| {
                        (*next != NONE).then(|| links[*next as usize])
                    })
                })
                .map(|(other, _)| below(other as usize))
                .max(),
        };
        levels.push(level.unwrap_or(0));
        for tile in tiles {
            links.push((index as u32, heads[tile]));
            heads[tile] = links.len() as u32 - 1;
        }
    }
    levels
}

/// 把 `ranges` 那几段照给的先后排到一起，还占原来那一片。返回那一片从第几个开始。
fn gather<T: Copy>(
    instances: &mut [T],
    ranges: impl Iterator<Item = std::ops::Range<u32>> + Clone,
) -> u32 {
    let Some(start) = ranges.clone().map(|range| range.start).min() else {
        return 0;
    };
    let ordered: Vec<T> = ranges
        .flat_map(|range| &instances[range.start as usize..range.end as usize])
        .copied()
        .collect();
    let start = start as usize;
    instances[start..start + ordered.len()].copy_from_slice(&ordered);
    start as u32
}

#[cfg(test)]
#[path = "batches_tests.rs"]
mod tests;
