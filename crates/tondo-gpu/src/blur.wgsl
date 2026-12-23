// 背景模糊，和 CPU 路同一个算法、同样按 8 位整数取整（tondo 的 BlurPlan）：缩小、横竖各三次盒式模糊、
// 盖上玻璃的颜色（tondo 的 Frost）、双线性放大、按圆角覆盖率盖回去。每一遍一个实例，画到哪张纹理、读哪张由
// 绑定组定。

@group(0) @binding(0) var source: texture_2d<f32>;
// 盖回去时：画布上原来的像素（先拷出来的），覆盖率不满的地方要和它混。
@group(0) @binding(1) var backdrop: texture_2d<f32>;

struct Step {
    // 要写的那块（目标纹理上的像素）：左上、右下。
    @location(0) bounds: vec4<f32>,
    // 目标纹理多大；盖回去时圆角的弯曲范围、指数。
    @location(1) target_size: vec2<f32>,
    @location(2) corner: vec2<f32>,
    // 盖回去时圆角矩形的四条边。
    @location(3) edges: vec4<f32>,
    // 取样区在画布上的左上角、宽高。
    @location(4) area: vec4<i32>,
    // 哪一遍（0 缩小，1 横着，2 竖着，3 盖回去）、缩小的倍数或盒子的半径、缩小后的宽高。
    @location(5) params: vec4<u32>,
    // 盖回去时：玻璃的颜色（预乘过的 0..255，RGBA）。
    @location(6) tint: vec4<u32>,
    // 底下的留多少（0..255）。
    @location(7) keep: u32,
    // 盖回去时：离边不到这么远的渐渐淡出来。
    @location(8) feather: f32,
}

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) corner: vec2<f32>,
    @location(1) @interpolate(flat) edges: vec4<f32>,
    @location(2) @interpolate(flat) area: vec4<i32>,
    @location(3) @interpolate(flat) params: vec4<u32>,
    @location(4) @interpolate(flat) tint: vec4<u32>,
    @location(5) @interpolate(flat) keep: u32,
    @location(6) @interpolate(flat) feather: f32,
}

@vertex
fn vs_blur(@builtin(vertex_index) corner: u32, step: Step) -> Varyings {
    let unit = vec2<f32>(f32(corner & 1u), f32(corner >> 1u));
    let pixel = mix(step.bounds.xy, step.bounds.zw, unit);
    let ndc = vec2<f32>(pixel.x / step.target_size.x * 2.0 - 1.0, 1.0 - pixel.y / step.target_size.y * 2.0);
    var out: Varyings;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.corner = step.corner;
    out.edges = step.edges;
    out.area = step.area;
    out.params = step.params;
    out.tint = step.tint;
    out.keep = step.keep;
    out.feather = step.feather;
    return out;
}

fn load(texture: texture_2d<f32>, at: vec2<i32>) -> vec4<u32> {
    return vec4<u32>(round(textureLoad(texture, at, 0) * 255.0));
}

fn store(value: vec4<u32>) -> vec4<f32> {
    return vec4<f32>(value) / 255.0;
}

// 画布上取样区按 factor×factor 取平均（出界的块只平均界内的像素）。
fn downsample(small: vec2<i32>, factor: i32, area: vec4<i32>) -> vec4<f32> {
    var sum = vec4<u32>(0u);
    var count = 0u;
    for (var dy = 0; dy < factor; dy++) {
        let y = small.y * factor + dy;
        if y >= area.w {
            break;
        }
        for (var dx = 0; dx < factor; dx++) {
            let x = small.x * factor + dx;
            if x >= area.z {
                break;
            }
            sum += load(source, area.xy + vec2<i32>(x, y));
            count += 1u;
        }
    }
    return store((sum + count / 2u) / count);
}

// 窗口宽 2r+1 的盒式模糊，出界的按边上的像素算；四舍五入（窗口是奇数，不会正好落在一半上）。
fn box_pass(at: vec2<i32>, step: vec2<i32>, radius: i32, size: vec2<i32>) -> vec4<f32> {
    var sum = vec4<u32>(0u);
    for (var offset = -radius; offset <= radius; offset++) {
        sum += load(source, clamp(at + step * offset, vec2<i32>(0), size - 1));
    }
    let window = u32(2 * radius + 1);
    return store((sum * 2u + window) / (2u * window));
}

// 画布上离取样区起点 offset 个像素的那个像素中心落在缩小后哪两格之间（出界按边上的格算），和后一格的
// 权重（0..=256）。
fn tap(offset: i32, factor: i32, length: i32) -> vec3<i32> {
    let position = (f32(offset) + 0.5) / f32(factor) - 0.5;
    let low = floor(position);
    let near = clamp(i32(low), 0, length - 1);
    let far = clamp(i32(low) + 1, 0, length - 1);
    return vec3<i32>(near, far, i32(floor((position - low) * 256.0 + 0.5)));
}

// 小图上的一格混进玻璃的颜色（`x / 255` 四舍五入）。CPU 那路先盖后放大，这里一样。
fn tinted(at: vec2<i32>, tint: vec4<u32>, keep: u32) -> vec4<u32> {
    return tint + (load(source, at) * keep + 127u) / 255u;
}

fn upsample(pixel: vec2<i32>, factor: i32, area: vec4<i32>, size: vec2<i32>, tint: vec4<u32>, keep: u32) -> vec4<u32> {
    let column = tap(pixel.x - area.x, factor, size.x);
    let row = tap(pixel.y - area.y, factor, size.y);
    let wx = u32(column.z);
    let wy = u32(row.z);
    let top = tinted(vec2<i32>(column.x, row.x), tint, keep) * (256u - wx) + tinted(vec2<i32>(column.y, row.x), tint, keep) * wx;
    let bottom = tinted(vec2<i32>(column.x, row.y), tint, keep) * (256u - wx) + tinted(vec2<i32>(column.y, row.y), tint, keep) * wx;
    return (top * (256u - wy) + bottom * wy + 32768u) >> vec4<u32>(16u);
}

// 离最近的边有多远，合 feather 的几成。
fn ramp(edges: vec4<f32>, center: vec2<f32>, feather: f32) -> f32 {
    if feather <= 0.0 {
        return 1.0;
    }
    let near = min(center - edges.xy, edges.zw - center);
    return clamp(min(near.x, near.y) / feather, 0.0, 1.0);
}

@fragment
fn fs_blur(in: Varyings) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(floor(in.position.xy));
    let size = vec2<i32>(in.params.zw);
    let amount = i32(in.params.y);
    switch in.params.x {
        case 0u: {
            return downsample(pixel, amount, in.area);
        }
        case 1u: {
            return box_pass(pixel, vec2<i32>(1, 0), amount, size);
        }
        case 2u: {
            return box_pass(pixel, vec2<i32>(0, 1), amount, size);
        }
        default: {
            let under = load(backdrop, pixel);
            let cover = coverage(in.edges, in.corner.x, in.corner.y, in.position.xy)
                * ramp(in.edges, in.position.xy, in.feather);
            if cover <= 0.0 {
                return store(under);
            }
            let soft = upsample(pixel, amount, in.area, size, in.tint, in.keep);
            if cover >= 1.0 {
                return store(soft);
            }
            let weight = u32(cover * 256.0);
            return store((under * (256u - weight) + soft * weight + 128u) >> vec4<u32>(8u));
        }
    }
}
