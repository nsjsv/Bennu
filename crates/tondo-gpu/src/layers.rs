//! 淡入淡出的组先画进去的层。一批组各占层上一块（和图集一样分），一起画进去（一个渲染遍，
//! 各个实例挪到自己那块），再按先后贴回去；层上放不下了，等这一批贴完了再画下一批。一个组开一遍的话，淡入
//! 淡出时一帧几十个组，光交上去就要几毫秒；按原位放的话滑动着的组互相压着，还是一批只放得下一两个。
//!
//! 一层深一张纹理，几块画布共用，只开到用得着的那么大。最外面那一张背景模糊也用（拷底下的像素，谁用谁先写，用完就
//! 不管里面是什么），所以一批不跨过模糊。

use etagere::{size2, AtlasAllocator};
use tondo::{Primitive, Rect, Step};

/// 每画这么多次看一眼：这期间没怎么用到的放掉。动画、菜单和窗口交替着画，一次没用到就放的话每帧都要重建。
const CHECKED_EVERY: u32 = 60;

#[derive(Default)]
pub(crate) struct Layers {
    /// 第 1、2、3……层深的。
    depths: Vec<Depth>,
    painted: u32,
}

#[derive(Default)]
struct Depth {
    texture: Option<wgpu::Texture>,
    /// 上次看过以后最多用到多大。
    used: (u32, u32),
}

/// 一批组画在哪：视图、贴回去时读它的绑定组、视口（纹理多大，原点就是画布的原点）。
pub(crate) struct Layer {
    pub(crate) view: wgpu::TextureView,
    pub(crate) group: wgpu::BindGroup,
    pub(crate) viewport: [f32; 4],
}

impl Layers {
    /// 又画一次。
    pub(crate) fn next(&mut self) {
        self.painted += 1;
        if !self.painted.is_multiple_of(CHECKED_EVERY) {
            return;
        }
        for depth in &mut self.depths {
            let used = std::mem::take(&mut depth.used);
            depth
                .texture
                .take_if(|texture| 2 * used.0 * used.1 < texture.width() * texture.height());
        }
    }

    /// 第 `depth` 层深（最外面的是 1）的那张，至少 `wanted` 那么大。
    pub(crate) fn texture(
        &mut self,
        device: &wgpu::Device,
        depth: usize,
        wanted: (u32, u32),
    ) -> wgpu::Texture {
        if self.depths.len() < depth {
            self.depths.resize_with(depth, Depth::default);
        }
        let depth = &mut self.depths[depth - 1];
        depth.used = (depth.used.0.max(wanted.0), depth.used.1.max(wanted.1));
        let fits =
            |texture: &wgpu::Texture| texture.width() >= wanted.0 && texture.height() >= wanted.1;
        depth.texture.take_if(|texture| !fits(texture));
        let texture = depth.texture.get_or_insert_with(|| {
            // 按档开：正在变大的组不用每帧换一张。
            let (width, height) = depth.used;
            layer_texture(
                device,
                (width.next_multiple_of(256), height.next_multiple_of(256)),
            )
        });
        texture.clone()
    }

    /// 第 `depth` 层深的一批组画在哪：`round` 是它们各自在层上的哪一块。
    pub(crate) fn layer(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        depth: usize,
        round: &[Placed<'_>],
    ) -> Layer {
        let reach = round.iter().fold((0, 0), |reach, place| {
            let (x, y) = place.at;
            let (right, bottom) = (x + place.area.width, y + place.area.height);
            (reach.0.max(right as u32), reach.1.max(bottom as u32))
        });
        let texture = self.texture(device, depth, reach);
        let view = texture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tondo layer"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        let viewport = [texture.width() as f32, texture.height() as f32, 0.0, 0.0];
        Layer {
            view,
            group,
            viewport,
        }
    }
}

fn layer_texture(device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("tondo layer"),
        size: crate::canvas::extent(width, height),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: crate::canvas::FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// `step` 是组、在 `bound` 里露得出来、不是全透明时：它露出来的那块、不透明度（按 1/255 一档取整，和
/// CPU 路一样）、组里的那几步。
pub(crate) fn shown(step: &Step, bound: Rect) -> Option<(Rect, f32, &[Step])> {
    let Some(Primitive::Group {
        area,
        opacity,
        steps,
        ..
    }) = step.primitive()
    else {
        return None;
    };
    let area = area.intersect(step.clip()).intersect(bound);
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0 + 0.5).floor() / 255.0;
    (!area.is_empty() && alpha > 0.0).then_some((area, alpha, steps))
}

/// 一个组在层上的哪一块。
#[derive(Clone, Copy)]
pub(crate) struct Placed<'a> {
    /// 露出来的那块、不透明度、组里的那几步（[`shown`]）。
    pub(crate) area: Rect,
    pub(crate) alpha: f32,
    pub(crate) steps: &'a [Step],
    pub(crate) round: usize,
    /// 层上那块的左上角。
    pub(crate) at: (i32, i32),
}

/// 一样深的几串步骤里的组，画到哪了。几串一起分批：每串各分各的话，一屏条目淡入淡出、每个里面又套着一个组时，
/// 里面的一个就要一个渲染遍。
pub(crate) struct Groups<'a> {
    placed: Vec<Placed<'a>>,
    next: usize,
    /// 现在画在层上的是第几批，和贴回去时用的号（[`crate::frame::Frame::layers`] 里的）。
    drawn: Option<(usize, usize)>,
}

impl<'a> Groups<'a> {
    /// `lists` 是按先后要画的几串步骤，和各自只画在哪块里。
    pub(crate) fn plan(
        lists: impl IntoIterator<Item = (&'a [Step], Rect)>,
        layer: (u32, u32),
    ) -> Self {
        Self {
            placed: place_groups(lists, layer),
            next: 0,
            drawn: None,
        }
    }

    /// 按先后轮到的那个组。
    pub(crate) fn next(&mut self) -> Placed<'a> {
        let place = self.placed[self.next];
        self.next += 1;
        place
    }

    pub(crate) fn drawn(&self, round: usize) -> Option<usize> {
        self.drawn
            .filter(|(drawn, _)| *drawn == round)
            .map(|(_, layer)| layer)
    }

    pub(crate) fn round(&self, round: usize) -> Vec<Placed<'a>> {
        let in_round = self.placed.iter().filter(|place| place.round == round);
        in_round.copied().collect()
    }

    pub(crate) fn drew(&mut self, round: usize, layer: usize) {
        self.drawn = Some((round, layer));
    }
}

/// 把露得出来的组按先后分批、各自在 `layer` 那么大的层上分一块：放不下的、模糊后面的另起一批。
fn place_groups<'a>(
    lists: impl IntoIterator<Item = (&'a [Step], Rect)>,
    layer: (u32, u32),
) -> Vec<Placed<'a>> {
    let mut placed = Vec::new();
    let mut allocator: Option<AtlasAllocator> = None;
    let mut round = 0;
    let steps = lists
        .into_iter()
        .flat_map(|(steps, bound)| steps.iter().map(move |step| (step, bound)));
    for (step, bound) in steps {
        if let Some(Primitive::Blur { .. } | Primitive::BlurAgain { .. }) = step.primitive() {
            round += usize::from(allocator.take().is_some());
            continue;
        }
        let Some((area, alpha, steps)) = shown(step, bound) else {
            continue;
        };
        let wanted = size2(area.width, area.height);
        let mut allocation = allocator.as_mut().and_then(|it| it.allocate(wanted));
        if allocation.is_none() {
            round += usize::from(allocator.is_some());
            let fresh =
                allocator.insert(AtlasAllocator::new(size2(layer.0 as i32, layer.1 as i32)));
            allocation = fresh.allocate(wanted);
        }
        // 组在画布里，空的层（和画布一样大）一定放得下。
        let at = allocation.expect("空的层放得下一个组").rectangle.min;
        placed.push(Placed {
            area,
            alpha,
            steps,
            round,
            at: (at.x, at.y),
        });
    }
    placed
}

#[cfg(test)]
mod tests {
    use tondo::{Color, Painting, Rasterizer, Recorder};

    use super::*;

    const WINDOW: Rect = Rect {
        x: 0,
        y: 0,
        width: 400,
        height: 800,
    };

    /// 每一层深的组分成了几批，从最外面数起。
    #[derive(Default)]
    struct Rounds(Vec<usize>);

    impl Rasterizer for Rounds {
        fn rasterize(&mut self, steps: &[Step], _regions: &[Rect]) {
            let mut lists = vec![(steps, WINDOW)];
            loop {
                let groups = Groups::plan(lists, (WINDOW.width as u32, WINDOW.height as u32));
                let Some(last) = groups.placed.last() else {
                    return;
                };
                self.0.push(last.round + 1);
                let inside = groups.placed.iter().map(|place| (place.steps, place.area));
                lists = inside.collect();
            }
        }
    }

    /// 一屏条目一起淡入淡出，每个里面又套着一个组：里面的也一起画，不是一个条目多一个渲染遍。
    #[test]
    fn groups_inside_a_screenful_of_groups_share_one_round() {
        let mut recorder = Recorder::default();
        let mut rounds = Rounds::default();
        // 记完的几步在它离开时交过去。
        {
            let mut painting = Painting::new(&mut recorder, &mut rounds, WINDOW);
            let mut painter = painting.region(WINDOW);
            for row in 0..30 {
                let row = Rect::new(0, row * 20, 400, 20);
                painter.faded(row, 0.5, |painter| {
                    painter.fill_rect(row, Color::hex(0x223344));
                    let icon = Rect::new(2, row.y + 2, 16, 16);
                    painter.faded(icon, 0.7, |painter| {
                        painter.fill_rect(icon, Color::hex(0xffffff));
                    });
                });
            }
        }
        assert_eq!(rounds.0, [1, 1]);
    }
}
