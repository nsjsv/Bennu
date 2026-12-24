// 贴图类图元：单色蒙版（图标、灰度字形，图集里一个通道）、彩色字形（图集里直通的 RGBA）、图片（预乘的，
// 可以带圆角）、组先画进去的那一层。都按整像素一一对应地取（不缩放、不过滤），和 CPU 路逐像素一样；转着的
// 蒙版自己取四格混，也和 CPU 路一样地算。

// 画到的那张纹理多大，它左上角那个像素在画布上的位置。坐标都按画布算（各个实例再挪 offset）。
struct Viewport {
    size: vec2<f32>,
    origin: vec2<f32>,
}

@group(0) @binding(0) var<uniform> viewport: Viewport;
@group(1) @binding(0) var source: texture_2d<f32>;

struct Sprite {
    @location(0) bounds: vec4<f32>,
    // 贴图左上角在画布上的位置、在纹理里的位置。
    @location(1) place: vec4<f32>,
    @location(2) color: vec4<f32>,
    // 图片的圆角：四条边，弯曲范围、指数。转着的蒙版：宽、高，转角的 cos、sin。
    @location(3) edges: vec4<f32>,
    @location(4) corner: vec2<f32>,
    // 0 单色蒙版，1 彩色字形，2 图片，3 带圆角的图片，4 组的那一层（按 color.a 的不透明度贴），5 带圆角的组的那一层，
    // 6 转着的单色蒙版。
    @location(5) kind: u32,
    // 画到哪：画布坐标加上它（组装进那一层的哪一块）。
    @location(6) offset: vec2<f32>,
}

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) place: vec4<f32>,
    @location(1) color: vec4<f32>,
    @location(2) edges: vec4<f32>,
    @location(3) corner: vec2<f32>,
    @location(4) @interpolate(flat) kind: u32,
    @location(5) @interpolate(flat) offset: vec2<f32>,
}

@vertex
fn vs_sprite(@builtin(vertex_index) corner: u32, sprite: Sprite) -> Varyings {
    let unit = vec2<f32>(f32(corner & 1u), f32(corner >> 1u));
    let pixel = mix(sprite.bounds.xy, sprite.bounds.zw, unit);
    let local = pixel + sprite.offset - viewport.origin;
    let ndc = vec2<f32>(local.x / viewport.size.x * 2.0 - 1.0, 1.0 - local.y / viewport.size.y * 2.0);
    var out: Varyings;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.place = sprite.place;
    out.color = sprite.color;
    out.edges = sprite.edges;
    out.corner = sprite.corner;
    out.kind = sprite.kind;
    out.offset = sprite.offset;
    return out;
}

// 蒙版第 cell 格的覆盖率（0..=255），蒙版外面是 0：不取到图集里挨着的别的蒙版。
fn mask_texel(cell: vec2<i32>, size: vec2<f32>, at: vec2<f32>) -> f32 {
    if any(cell < vec2<i32>(0)) || any(vec2<f32>(cell) >= size) {
        return 0.0;
    }
    return textureLoad(source, cell + vec2<i32>(at), 0).r * 255.0;
}

// 像素中心转回到没转的蒙版上，取周围四格按远近混；和 CPU 路的 `draw_turned_mask` 一步步一样地算。
fn turned_coverage(in: Varyings, center: vec2<f32>) -> f32 {
    let size = in.edges.xy;
    let half = size / 2.0;
    let d = center - (in.place.xy + half);
    // 转角的 cos、sin。
    let turn = in.edges.zw;
    let source = vec2<f32>(turn.x * d.x + turn.y * d.y, turn.x * d.y - turn.y * d.x) + half - 0.5;
    let corner = floor(source);
    let t = source - corner;
    let cell = vec2<i32>(corner);
    let at = in.place.zw;
    let a = mask_texel(cell, size, at);
    let b = mask_texel(cell + vec2<i32>(1, 0), size, at);
    let c = mask_texel(cell + vec2<i32>(0, 1), size, at);
    let e = mask_texel(cell + vec2<i32>(1, 1), size, at);
    let upper = a + (b - a) * t.x;
    let lower = c + (e - c) * t.x;
    return round(upper + (lower - upper) * t.y) / 255.0;
}

@fragment
fn fs_sprite(in: Varyings) -> @location(0) vec4<f32> {
    let center = in.position.xy + viewport.origin - in.offset;
    if in.kind == 6u {
        let alpha = clamp(in.color.a, 0.0, 1.0) * turned_coverage(in, center);
        return vec4<f32>(clamp(in.color.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * alpha, alpha);
    }
    let texel = vec2<i32>(floor(center) - in.place.xy + in.place.zw);
    let sample = textureLoad(source, texel, 0);
    if in.kind == 0u {
        let alpha = clamp(in.color.a, 0.0, 1.0) * sample.r;
        return vec4<f32>(clamp(in.color.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * alpha, alpha);
    }
    if in.kind == 1u {
        return vec4<f32>(sample.rgb * sample.a, sample.a);
    }
    if in.kind == 3u {
        return sample * coverage(in.edges, in.corner.x, in.corner.y, center);
    }
    if in.kind == 4u {
        return sample * in.color.a;
    }
    if in.kind == 5u {
        return sample * (in.color.a * coverage(in.edges, in.corner.x, in.corner.y, center));
    }
    return sample;
}
