//! 把一份记录画到画布上：按记下的先后排成一帧的活（[`Frame`]），连着同一种画法、同一张纹理的并成一批；
//! 写进缓冲区。挪像素、画内容、交画面录在一起，到交画面时才一次交给显卡：交一次光开销就有零点几毫秒。几个窗口的
//! 画布共用一个（管线、图集、图片纹理都只有一份）。

use bytemuck::Pod;
use tondo::{BlurPlan, Color, MaskKey, Primitive, Rect, Resample, Shape, Step, Wash};

use crate::atlas::Atlas;
use crate::blur::BlurPipeline;
use crate::canvas::CanvasTexture;
use crate::frame::{Frame, Pass, Sheet, Work};
use crate::images::Images;
use crate::layers::{shown, Groups, Layers, Placed};
use crate::present::PresentPipelines;
use crate::shapes::{full_and_rims, ShapeInstance, ShapePipelines};
use crate::sharing::SharedImage;
use crate::sprites::{SpriteInstance, SpritePipeline};
use crate::videos::{VideoPipeline, Videos};

/// 刚开始时图集的边长：单色的一张 1 MB，够一屏的字和图标；彩色字形少见，先给小的，不够再翻倍。
const SIDES: [u32; 2] = [1024, 256];

/// 画到哪：画布本身（能做背景模糊），或者第 `depth` 层深的组的那一层（和画布一样的坐标）。
enum Target<'a> {
    Canvas(&'a CanvasTexture),
    Layer {
        depth: usize,
        view: wgpu::TextureView,
        viewport: [f32; 4],
    },
}

impl Target<'_> {
    fn view(&self) -> &wgpu::TextureView {
        match self {
            Self::Canvas(canvas) => &canvas.view,
            Self::Layer { view, .. } => view,
        }
    }

    /// 套在几层组里（画布是 0）。
    fn depth(&self) -> usize {
        match self {
            Self::Canvas(_) => 0,
            Self::Layer { depth, .. } => *depth,
        }
    }

    fn viewport(&self) -> [f32; 4] {
        match self {
            Self::Canvas(canvas) => {
                let (size, content) = (canvas.texture.size(), canvas.content);
                let origin = (-content.x as f32, -content.y as f32);
                [size.width as f32, size.height as f32, origin.0, origin.1]
            }
            Self::Layer { viewport, .. } => *viewport,
        }
    }
}

pub(crate) struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    shapes: ShapePipelines,
    sprites: SpritePipeline,
    blur: BlurPipeline,
    buffers: Buffers,
    atlases: [Atlas; 2],
    images: Images,
    video: VideoPipeline,
    videos: Videos,
    layers: Layers,
    presents: PresentPipelines,
    /// 录着、还没交的。
    open: Option<wgpu::CommandEncoder>,
    /// 录着的里面画过内容：它用着缓冲区、图集、图片纹理里现在的东西，要往里写新的得先交掉。
    painted: bool,
}

impl Renderer {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let shapes = ShapePipelines::new(device, crate::canvas::FORMAT);
        let sprites = SpritePipeline::new(device, crate::canvas::FORMAT, &shapes.viewport);
        let atlas = |sheet: Sheet, format| {
            Atlas::new(device, &sprites.texture, format, SIDES[sheet as usize])
        };
        let atlases = [
            atlas(Sheet::Masks, wgpu::TextureFormat::R8Unorm),
            atlas(Sheet::Colors, wgpu::TextureFormat::Rgba8Unorm),
        ];
        Self {
            buffers: Buffers::new(device, &shapes),
            device: device.clone(),
            queue: queue.clone(),
            blur: BlurPipeline::new(device),
            shapes,
            sprites,
            atlases,
            images: Images::default(),
            video: VideoPipeline::new(device, crate::canvas::FORMAT),
            videos: Videos::default(),
            layers: Layers::default(),
            presents: PresentPipelines::new(device),
            open: None,
            painted: false,
        }
    }

    /// 接着往上录的命令，到 [`Self::flush`] 才交。
    pub(crate) fn encoder(&mut self) -> &mut wgpu::CommandEncoder {
        opened(&mut self.open, &self.device)
    }

    /// 录着的都交给显卡。
    pub(crate) fn flush(&mut self) {
        if self.open.is_some() {
            self.submit_open(None);
        }
    }

    /// 录着的，和接在它后面的 `last`，一次交给显卡。
    fn submit_open(&mut self, last: Option<wgpu::CommandBuffer>) {
        let open = self.open.take().map(wgpu::CommandEncoder::finish);
        self.videos.finish_uploads();
        self.queue.submit(open.into_iter().chain(last));
        self.videos.recall_uploads();
        self.painted = false;
    }

    /// 把画布 `canvas` 按 `look`（外框）画到窗口的面上（`target`，`format` 格式），连同录着的一起交。
    pub(crate) fn present(
        &mut self,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        canvas: &wgpu::TextureView,
        look: &wgpu::Buffer,
    ) {
        let encoder = opened(&mut self.open, &self.device);
        self.presents
            .draw(&self.device, encoder, target, format, (canvas, look));
        self.flush();
    }

    /// 图 `image` 上的内容都录好了：盖上外框（`frame`：样子、盖哪几块），连同录着的一起交，图归合成器，它等画完了
    /// 才读。
    pub(crate) fn hand_over(
        &mut self,
        image: &mut SharedImage,
        view: &wgpu::TextureView,
        (look, regions): (&wgpu::Buffer, &[Rect]),
    ) -> Result<(), String> {
        let encoder = opened(&mut self.open, &self.device);
        if !regions.is_empty() {
            self.presents
                .frame(&self.device, encoder, view, look, regions);
        }
        let last = image.give_away(&self.device, encoder);
        // 信号挂在下一次交的活上：往这个队列交活都要拿着 `Renderer` 的锁，中间插不进别的窗口的。
        image.signal_when_drawn(&self.queue);
        self.submit_open(Some(last));
        image.let_readers_wait()
    }

    /// 按先后把 `steps` 画到画布上，每一步只画在它自己的裁剪框里。
    pub(crate) fn render(&mut self, steps: &[Step], canvas: &CanvasTexture) {
        if self.painted {
            self.flush();
        }
        self.images.sweep();
        self.videos.sweep();
        self.layers.next();
        tondo::ready_pixels(steps);
        let bounds = Rect::new(0, 0, canvas.content.width, canvas.content.height);
        let size = (bounds.width as u32, bounds.height as u32);
        let mut frame = Frame::default();
        let target = Target::Canvas(canvas);
        frame.begin(canvas.view.clone(), target.viewport());
        let mut groups = Groups::plan([(steps, bounds)], size);
        self.paint(&mut frame, (steps, &mut groups), &target, bounds, canvas);
        frame.end();
        self.submit(&mut frame);
        self.images.release_idle_sources();
    }

    /// 把 `steps` 排进 `frame` 正在画的那一段（画到 `target` 上），只画在 `bound` 里。`groups` 是和它一样深的几串
    /// 里的组，正轮到这一串的。`canvas` 是这一帧的画布。
    fn paint(
        &mut self,
        frame: &mut Frame,
        (steps, groups): (&[Step], &mut Groups<'_>),
        target: &Target,
        bound: Rect,
        canvas: &CanvasTexture,
    ) {
        for step in steps {
            let clip = step.clip().intersect(bound);
            match step.primitive() {
                Some(Primitive::Clear { rect, color }) => {
                    frame.shape(Pass::Clear, ShapeInstance::fill(rect, clip, color));
                }
                Some(Primitive::Fill { rect, color }) => {
                    frame.shape(Pass::Blend, ShapeInstance::fill(rect, clip, color));
                }
                Some(Primitive::Shape { shape, color }) => {
                    frame.shape(Pass::Blend, ShapeInstance::shape(&shape, clip, color));
                }
                Some(Primitive::Replace {
                    shape,
                    color,
                    strength,
                }) => {
                    let (full, rims) = full_and_rims(&shape);
                    // 全换掉的中间盖一遍就行；只换几成的，中间也得和边上一样先擦掉几成再加上。
                    let partly: &[Rect] = if strength < 1.0 {
                        &[clip]
                    } else {
                        frame.shape(Pass::Clear, ShapeInstance::fill(full, clip, color));
                        &rims
                    };
                    let erased = Color::rgba(0.0, 0.0, 0.0, strength);
                    for (pass, color) in [(Pass::Erase, erased), (Pass::Add, color.faded(strength))]
                    {
                        for part in partly {
                            let area = clip.intersect(*part);
                            frame.shape(pass, ShapeInstance::shape(&shape, area, color));
                        }
                    }
                }
                Some(Primitive::Stroke {
                    outer,
                    inner,
                    color,
                }) => {
                    let instance = ShapeInstance::stroke(&outer, &inner, clip, color);
                    frame.shape(Pass::Blend, instance);
                }
                Some(Primitive::Mask {
                    frame: at,
                    coverage,
                    key,
                    color,
                    turn,
                }) => {
                    if let Some(sprite) = SpriteInstance::mask(at, turn, clip, color) {
                        if let Some(place) = self.place(frame, Sheet::Masks, key, at, coverage) {
                            frame.sprite(Pass::Atlas(Sheet::Masks), sprite.at(place));
                        }
                    }
                }
                Some(Primitive::Glyphs { glyphs, color }) => {
                    let [ink, colored_ink] = [false, true]
                        .map(|colored| SpriteInstance::ink(colored, color, frame.offset));
                    for glyph in glyphs.iter() {
                        let shown = glyph.frame.intersect(clip);
                        if shown.is_empty() {
                            continue;
                        }
                        let (sheet, ink) = match glyph.colored {
                            true => (Sheet::Colors, &colored_ink),
                            false => (Sheet::Masks, &ink),
                        };
                        let place = self.place(frame, sheet, glyph.key, glyph.frame, glyph.pixels);
                        if let Some(place) = place {
                            frame.glyph(Pass::Atlas(sheet), ink, (glyph.frame, shown), place);
                        }
                    }
                }
                Some(Primitive::Image {
                    image,
                    origin,
                    frame: shown,
                    rounded,
                }) => {
                    let size = (image.width(), image.height());
                    let Some(sprite) = SpriteInstance::image(origin, size, shown, rounded, clip)
                    else {
                        continue;
                    };
                    let layout = &self.sprites.texture;
                    if let Some((home, at)) =
                        self.images.upload(&self.device, &self.queue, layout, image)
                    {
                        frame.sprite(Pass::Image(home), sprite.at(at));
                    }
                }
                Some(Primitive::ImageRegion {
                    image,
                    region,
                    rect,
                    frame: shown,
                    rounded,
                }) => {
                    if rect.intersect(shown).intersect(clip).is_empty() {
                        continue;
                    }
                    let layout = &self.sprites.texture;
                    let (device, queue) = (&self.device, &self.queue);
                    let size = (image.width(), image.height());
                    let sprite = match self.images.upload_source(device, queue, layout, image) {
                        Some((home, at)) => {
                            let from = (at, size);
                            SpriteInstance::image_region(from, region, rect, shown, rounded, clip)
                                .map(|sprite| (home, sprite))
                        }
                        // 原图大过显卡允许的纹理：在 CPU 上缩到要画的大小。
                        None => {
                            let size = (rect.width as u32, rect.height as u32);
                            let image =
                                image.region_scaled(region, size.0, size.1, Resample::Quick);
                            let origin = (rect.x, rect.y);
                            let sprite = SpriteInstance::image(origin, size, shown, rounded, clip);
                            sprite
                                .zip(self.images.upload(device, queue, layout, &image))
                                .map(|(sprite, (home, at))| {
                                    frame.scaled_here.push(image);
                                    (home, sprite.at(at))
                                })
                        }
                    };
                    if let Some((home, sprite)) = sprite {
                        frame.sprite(Pass::Image(home), sprite);
                    }
                }
                Some(Primitive::Video { video, rect }) => {
                    let size = (rect.width as u32, rect.height as u32);
                    let Some(sprite) =
                        SpriteInstance::image((rect.x, rect.y), size, rect, None, clip)
                    else {
                        continue;
                    };
                    let shaders = (&self.video, &self.sprites.texture);
                    match self
                        .videos
                        .prepare(&self.device, &self.queue, shaders, video, size)
                    {
                        Ok(work) => {
                            video.drawn_by_gpu();
                            if let Some(work) = work {
                                // 转换是另一遍渲染：正在画的这一段先停下，转完接着画。
                                frame.end();
                                frame.work.push(Work::Video(work));
                                frame.begin(target.view().clone(), target.viewport());
                            }
                            frame.sprite(Pass::Video(video.identity(), size), sprite.at((0, 0)));
                        }
                        // 帧大过显卡允许的纹理（弱显卡上的 8K）：在 CPU 上转好、缩到要画的大小，当图片传。
                        Err(_) => {
                            let image = video.scaled(size.0, size.1);
                            let layout = &self.sprites.texture;
                            let (home, at) = self
                                .images
                                .upload(&self.device, &self.queue, layout, &image)
                                .expect("缩到了要画的大小，放得进纹理");
                            frame.scaled_here.push(image);
                            frame.sprite(Pass::Image(home), sprite.at(at));
                        }
                    }
                }
                Some(Primitive::Shadow {
                    shape,
                    corner,
                    sigma,
                    caster,
                    color,
                }) => {
                    let instance =
                        ShapeInstance::shadow(shape, corner, sigma, &caster, clip, color);
                    frame.shape(Pass::Blend, instance);
                }
                Some(Primitive::Polyline {
                    points,
                    width,
                    color,
                }) => {
                    let first = frame.points.len();
                    let instance = ShapeInstance::polyline(first, points, width, clip, color);
                    if instance.is_some() {
                        frame.points.extend(points.iter().map(|&(x, y)| [x, y]));
                    }
                    frame.shape(Pass::Blend, instance);
                }
                Some(Primitive::Circle {
                    center,
                    outer,
                    inner,
                    color,
                }) => {
                    let instance = ShapeInstance::circle(center, outer, inner, clip, color);
                    frame.shape(Pass::Blend, instance);
                }
                Some(Primitive::Arc {
                    center,
                    radius,
                    width,
                    angles,
                    color,
                }) => {
                    let instance = ShapeInstance::arc(center, radius, width, angles, clip, color);
                    frame.shape(Pass::Blend, instance);
                }
                Some(Primitive::Group { rounded, .. }) => {
                    if shown(step, bound).is_none() {
                        continue;
                    }
                    let place = groups.next();
                    // 一批的第一个组：这一批先都画进那一层。
                    let drawn = groups.drawn(place.round).unwrap_or_else(|| {
                        let round = groups.round(place.round);
                        let layer = self.paint_round(frame, &round, target.depth() + 1, canvas);
                        groups.drew(place.round, layer);
                        layer
                    });
                    let sprite = SpriteInstance::layer(place.area, place.at, place.alpha, rounded);
                    frame.sprite(Pass::Layer(drawn), sprite);
                }
                Some(Primitive::Blur {
                    rect,
                    shape,
                    plan,
                    wash,
                }) => {
                    let planned = (rect, shape, Some(plan));
                    self.blur_canvas(frame, target, canvas, planned, wash, clip);
                }
                Some(Primitive::BlurAgain { rect, shape, wash }) => {
                    let planned = (rect, shape, None);
                    self.blur_canvas(frame, target, canvas, planned, wash, clip);
                }
                None => {}
            }
        }
    }

    /// 排一次背景模糊（[`BlurPipeline::plan`]）：正在画的那一段先停下，它做完接着画。组里的读不到组外面画好的，不画
    /// （和 CPU 路一样）。
    fn blur_canvas(
        &mut self,
        frame: &mut Frame,
        target: &Target<'_>,
        canvas: &CanvasTexture,
        planned: (Rect, Shape, Option<BlurPlan>),
        wash: Wash,
        clip: Rect,
    ) {
        let Target::Canvas(_) = target else {
            return;
        };
        let planning = (&mut frame.blurs, &mut self.layers);
        let work = self
            .blur
            .plan(&self.device, planning, canvas, planned, wash, clip);
        if let Some(work) = work {
            frame.end();
            frame.work.push(Work::Blur(Box::new(work)));
            frame.begin(target.view().clone(), target.viewport());
        }
    }

    /// 把一批组画进第 `depth` 层深的那一层各自那块（一个渲染遍），返回贴回去时用的号
    /// （[`Pass::Layer`]）。正在画的那一段先停下，画完接着画。
    fn paint_round(
        &mut self,
        frame: &mut Frame,
        round: &[Placed<'_>],
        depth: usize,
        canvas: &CanvasTexture,
    ) -> usize {
        let resume = frame.suspend();
        let outer = frame.offset;
        let layer = self
            .layers
            .layer(&self.device, &self.sprites.texture, depth, round);
        frame.begin(layer.view.clone(), layer.viewport);
        let target = Target::Layer {
            depth,
            view: layer.view.clone(),
            viewport: layer.viewport,
        };
        let size = (canvas.content.width as u32, canvas.content.height as u32);
        let mut inside = Groups::plan(round.iter().map(|place| (place.steps, place.area)), size);
        for place in round {
            let area = place.area;
            frame.offset = [(place.at.0 - area.x) as f32, (place.at.1 - area.y) as f32];
            // 层里上一批留下的不管是什么，先清成透明。
            let clear = ShapeInstance::fill(area, area, Color::TRANSPARENT);
            frame.shape(Pass::Clear, clear);
            self.paint(frame, (place.steps, &mut inside), &target, area, canvas);
        }
        frame.offset = outer;
        frame.end();
        if let Some((view, viewport)) = resume {
            frame.begin(view, viewport);
        }
        frame.layer(layer.group)
    }

    /// `key` 那块蒙版（贴在 `at`）在图集 `sheet` 的哪里，没有的这时传。图集满了先把排好的交掉（它们用着图集里现在的
    /// 内容），再腾地方；比显卡允许的最大纹理还大的放不下，不画。
    fn place(
        &mut self,
        frame: &mut Frame,
        sheet: Sheet,
        key: MaskKey,
        at: Rect,
        data: &[u8],
    ) -> Option<(i32, i32)> {
        let size = (at.width as u32, at.height as u32);
        let place = self.atlases[sheet as usize].place(&self.queue, key, size, data);
        if place.is_some() {
            return place;
        }
        self.submit(frame);
        self.flush();
        let max = self.device.limits().max_texture_dimension_2d;
        let atlas = &mut self.atlases[sheet as usize];
        atlas.make_room(&self.device, &self.sprites.texture, max);
        let place = atlas.place(&self.queue, key, size, data);
        if place.is_none() {
            tracing::warn!(?size, max, "mask is larger than the GPU allows; not drawn");
        }
        place
    }

    /// 把排好的写进缓冲区、录成命令；正在排的那一段录完接着排。
    fn submit(&mut self, frame: &mut Frame) {
        let resume = frame.suspend();
        if !frame.work.is_empty() {
            self.encode(frame);
        }
        frame.clear();
        if let Some((target, viewport)) = resume {
            frame.begin(target, viewport);
        }
    }

    fn encode(&mut self, frame: &Frame) {
        let viewports: Vec<[f32; 4]> = frame
            .work
            .iter()
            .filter_map(|work| match work {
                Work::Draw(draw) => Some(draw.viewport),
                Work::Blur(_) | Work::Video(_) => None,
            })
            .collect();
        let buffers = &mut self.buffers;
        buffers.write(&self.device, &self.queue, &self.shapes, frame, &viewports);
        self.painted = true;
        let encoder = opened(&mut self.open, &self.device);
        let mut slot = 0;
        for work in &frame.work {
            let draw = match work {
                Work::Draw(draw) => draw,
                Work::Blur(blur) => {
                    self.blur.encode(blur, encoder, &buffers.blurs);
                    continue;
                }
                Work::Video(work) => {
                    self.videos.encode(&self.device, &self.video, work, encoder);
                    continue;
                }
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tondo repaint"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &draw.target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            let offset = slot * buffers.viewport_stride;
            pass.set_bind_group(0, &buffers.viewport_group, &[offset]);
            slot += 1;
            for batch in &draw.batches {
                // 两种管线第 1 组绑的东西不一样（折线的点、要贴的纹理），换批时跟着换。
                let (pipeline, group, instances) = match batch.pass {
                    Pass::Clear => (&self.shapes.replace, &buffers.points_group, &buffers.shapes),
                    Pass::Blend => (&self.shapes.blend, &buffers.points_group, &buffers.shapes),
                    Pass::Erase => (&self.shapes.erase, &buffers.points_group, &buffers.shapes),
                    Pass::Add => (&self.shapes.add, &buffers.points_group, &buffers.shapes),
                    Pass::Atlas(sheet) => (
                        &self.sprites.pipeline,
                        &self.atlases[sheet as usize].group,
                        &buffers.sprites,
                    ),
                    Pass::Image(home) => (
                        &self.sprites.pipeline,
                        self.images.group(home),
                        &buffers.sprites,
                    ),
                    Pass::Layer(index) => (
                        &self.sprites.pipeline,
                        &frame.layers[index],
                        &buffers.sprites,
                    ),
                    Pass::Video(identity, size) => (
                        &self.sprites.pipeline,
                        self.videos.group(identity, size),
                        &buffers.sprites,
                    ),
                };
                pass.set_pipeline(pipeline);
                pass.set_bind_group(1, group, &[]);
                pass.set_vertex_buffer(0, instances.slice(..));
                pass.draw(0..4, batch.instances.clone());
            }
        }
    }
}

fn opened<'a>(
    open: &'a mut Option<wgpu::CommandEncoder>,
    device: &wgpu::Device,
) -> &'a mut wgpu::CommandEncoder {
    open.get_or_insert_with(|| device.create_command_encoder(&Default::default()))
}

/// 一帧的实例、折线的点、各段的视口写在这几个缓冲区里，放不下时换大的。
struct Buffers {
    shapes: wgpu::Buffer,
    sprites: wgpu::Buffer,
    blurs: wgpu::Buffer,
    points: wgpu::Buffer,
    points_group: wgpu::BindGroup,
    /// 每段一个视口，按 `viewport_stride`（显卡要的对齐）隔开，画哪段时把偏移给绑定组。
    viewports: wgpu::Buffer,
    viewport_group: wgpu::BindGroup,
    viewport_stride: u32,
}

impl Buffers {
    fn new(device: &wgpu::Device, shapes: &ShapePipelines) -> Self {
        let viewport_stride = device.limits().min_uniform_buffer_offset_alignment.max(16);
        let (points, points_group) = storage(device, &shapes.points, 256);
        let (viewports, viewport_group) =
            uniform(device, &shapes.viewport, viewport_stride as usize * 4);
        Self {
            shapes: vertices(device, 64 * size_of::<ShapeInstance>()),
            sprites: vertices(device, 256 * size_of::<SpriteInstance>()),
            blurs: vertices(device, 256),
            points,
            points_group,
            viewports,
            viewport_group,
            viewport_stride,
        }
    }

    fn write(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shapes: &ShapePipelines,
        frame: &Frame,
        viewports: &[[f32; 4]],
    ) {
        write_vertices(device, queue, &mut self.shapes, &frame.shapes);
        write_vertices(device, queue, &mut self.sprites, &frame.sprites);
        write_vertices(device, queue, &mut self.blurs, &frame.blurs);
        let points: &[u8] = bytemuck::cast_slice(&frame.points);
        if self.points.size() < points.len() as u64 {
            let size = points.len().next_power_of_two();
            (self.points, self.points_group) = storage(device, &shapes.points, size);
        }
        if !points.is_empty() {
            queue.write_buffer(&self.points, 0, points);
        }
        let stride = self.viewport_stride as usize;
        let mut bytes = vec![0u8; viewports.len() * stride];
        for (slot, viewport) in bytes.chunks_mut(stride).zip(viewports) {
            slot[..16].copy_from_slice(bytemuck::cast_slice(viewport));
        }
        if self.viewports.size() < bytes.len() as u64 {
            let size = bytes.len().next_power_of_two();
            (self.viewports, self.viewport_group) = uniform(device, &shapes.viewport, size);
        }
        if !bytes.is_empty() {
            queue.write_buffer(&self.viewports, 0, &bytes);
        }
    }
}

/// 把实例写进 `buffer`，放不下时换一个够大的（往上取到 2 的幂，少换几回）。
fn write_vertices<T: Pod>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    buffer: &mut wgpu::Buffer,
    instances: &[T],
) {
    let bytes: &[u8] = bytemuck::cast_slice(instances);
    if bytes.is_empty() {
        return;
    }
    if buffer.size() < bytes.len() as u64 {
        *buffer = vertices(device, bytes.len().next_power_of_two());
    }
    queue.write_buffer(buffer, 0, bytes);
}

fn vertices(device: &wgpu::Device, bytes: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tondo instances"),
        size: bytes as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// 放折线的点的缓冲区（`bytes` 那么大），和绑它的组。
fn storage(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    bytes: usize,
) -> (wgpu::Buffer, wgpu::BindGroup) {
    bound_buffer(device, layout, bytes, wgpu::BufferUsages::STORAGE, None)
}

/// 放各段视口的缓冲区，绑定组每次只看一段（16 字节）。
fn uniform(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    bytes: usize,
) -> (wgpu::Buffer, wgpu::BindGroup) {
    let window = std::num::NonZeroU64::new(16);
    bound_buffer(device, layout, bytes, wgpu::BufferUsages::UNIFORM, window)
}

fn bound_buffer(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    bytes: usize,
    usage: wgpu::BufferUsages,
    window: Option<std::num::NonZeroU64>,
) -> (wgpu::Buffer, wgpu::BindGroup) {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tondo frame data"),
        size: bytes as u64,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("tondo frame data"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &buffer,
                offset: 0,
                size: window,
            }),
        }],
    });
    (buffer, group)
}
