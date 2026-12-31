//! 一帧要交给显卡的活：各种实例、折线的点各连成一串，活按先后排成一段段（往哪张纹理上画哪几批、
//! 背景模糊），最后一次写进缓冲区、一次交上去（[`crate::render::Renderer`]）。一帧交一次：淡入淡出时
//! 几十个组各交一次，光交的开销就要一两毫秒。

use std::ops::Range;

use tondo::Rect;

use crate::batches::{cover, merged, Reach};
use crate::blur::{BlurInstance, BlurWork};
use crate::images::Home;
use crate::shapes::ShapeInstance;
use crate::sprites::SpriteInstance;

/// 两张图集：单色蒙版（图标、灰度字形，一个通道）和彩色字形（RGBA）。
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Sheet {
    Masks = 0,
    Colors = 1,
}

/// 一批怎么画：直接换掉（清空）、混上去的按覆盖率算的，或者从哪张纹理贴。
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Pass {
    Clear,
    Blend,
    /// 换掉一块的边上分两步：先按覆盖率把原来的擦掉，再把新的按覆盖率加上去。
    Erase,
    Add,
    Atlas(Sheet),
    /// 图片在哪张纹理上。
    Image(Home),
    /// 贴回第几个组画好的层（[`Frame::layers`] 里的绑定组）。
    Layer(usize),
    /// 贴这一帧转好的视频画面（按帧的身份认）。
    Video(usize, (u32, u32)),
}

impl Pass {
    /// 它的实例在 [`Frame::shapes`] 里，不然在 [`Frame::sprites`] 里。
    pub(crate) fn draws_shapes(self) -> bool {
        match self {
            Self::Clear | Self::Blend | Self::Erase | Self::Add => true,
            Self::Atlas(_) | Self::Image(_) | Self::Layer(_) | Self::Video(..) => false,
        }
    }
}

pub(crate) struct Batch {
    pub(crate) pass: Pass,
    pub(crate) instances: Range<u32>,
    pub(crate) reach: Reach,
}

/// 往一张纹理上按先后画的几批。
pub(crate) struct Draw {
    pub(crate) target: wgpu::TextureView,
    /// 纹理的宽高，和它左上角那个像素在画布上的位置（画布自己是原点，组的那一层是组那块的左上角）。
    pub(crate) viewport: [f32; 4],
    pub(crate) batches: Vec<Batch>,
}

pub(crate) enum Work {
    Draw(Draw),
    Blur(Box<BlurWork>),
    /// 把一帧视频转进它的输出纹理：要贴它的那一批之前做。
    Video(crate::videos::VideoWork),
}

#[derive(Default)]
pub(crate) struct Frame {
    pub(crate) shapes: Vec<ShapeInstance>,
    pub(crate) sprites: Vec<SpriteInstance>,
    pub(crate) points: Vec<[f32; 2]>,
    pub(crate) blurs: Vec<BlurInstance>,
    /// 这一帧画好的组的层，贴回去时读（[`Pass::Layer`]）。
    pub(crate) layers: Vec<wgpu::BindGroup>,
    pub(crate) work: Vec<Work>,
    /// 这一帧在 CPU 上缩的：交上去以前留着，地址不能让给别的图（纹理按地址认）。
    pub(crate) scaled_here: Vec<tondo::Image>,
    /// 正在往上加批的那一段。
    current: Option<Draw>,
    /// 接下来加的实例都挪这么多（画组的内容时，组装进那一层的哪一块）。
    pub(crate) offset: [f32; 2],
}

impl Frame {
    /// 接下来的批画到 `target` 上（原来的像素留着）。
    pub(crate) fn begin(&mut self, target: wgpu::TextureView, viewport: [f32; 4]) {
        self.end();
        self.current = Some(Draw {
            target,
            viewport,
            batches: Vec::new(),
        });
    }

    /// 正在加的那一段排进活里。
    pub(crate) fn end(&mut self) {
        if let Some(mut draw) = self.current.take() {
            if !draw.batches.is_empty() {
                draw.batches = merged(draw.batches, &mut self.shapes, &mut self.sprites);
                self.work.push(Work::Draw(draw));
            }
        }
    }

    /// 记下一个组画好的层，返回贴回去时 [`Pass::Layer`] 用的号。
    pub(crate) fn layer(&mut self, group: wgpu::BindGroup) -> usize {
        self.layers.push(group);
        self.layers.len() - 1
    }

    pub(crate) fn shape(&mut self, pass: Pass, instance: Option<ShapeInstance>) {
        if let Some(instance) = instance {
            let instance = instance.moved(self.offset);
            self.shapes.push(instance);
            self.extend(pass, self.shapes.len(), instance.reach());
        }
    }

    pub(crate) fn sprite(&mut self, pass: Pass, instance: SpriteInstance) {
        let instance = instance.moved(self.offset);
        self.sprites.push(instance);
        self.extend(pass, self.sprites.len(), instance.reach());
    }

    /// 一行字里的一个字形：抄一份 `ink`（一行一份），再填它自己的位置。一个字拼一整份的话，零碎写进去的马上又要整块读出来
    /// 搬走，处理器得等前面的写完，一个字等几十个周期，一屏上千个字。
    pub(crate) fn glyph(
        &mut self,
        pass: Pass,
        ink: &SpriteInstance,
        (frame, shown): (Rect, Rect),
        at: (i32, i32),
    ) {
        self.sprites.push(*ink);
        let glyph = self.sprites.last_mut().expect("刚放进去");
        glyph.stand(frame, shown, at);
        let reach = glyph.reach();
        self.extend(pass, self.sprites.len(), reach);
    }

    /// 刚加的那个（它那一串的第 `end - 1` 个）接在上一批后面，画法不同时另起一批。
    fn extend(&mut self, pass: Pass, end: usize, reach: Reach) {
        let end = end as u32;
        let batches = &mut self.current.as_mut().expect("加批之前先 begin").batches;
        match batches.last_mut() {
            Some(batch) if batch.pass == pass => {
                batch.instances.end = end;
                batch.reach = cover(batch.reach, reach);
            }
            _ => batches.push(Batch {
                pass,
                instances: end - 1..end,
                reach,
            }),
        }
    }

    /// 要交上去了：正在加的那一段排进活里，返回它画到哪（交完接着往那上面加，留着已经画的）。
    pub(crate) fn suspend(&mut self) -> Option<(wgpu::TextureView, [f32; 4])> {
        let resume = self
            .current
            .as_ref()
            .map(|draw| (draw.target.clone(), draw.viewport));
        self.end();
        resume
    }

    /// 交上去以后都清空。
    pub(crate) fn clear(&mut self) {
        self.shapes.clear();
        self.sprites.clear();
        self.points.clear();
        self.blurs.clear();
        self.layers.clear();
        self.work.clear();
        self.scaled_here.clear();
    }
}
