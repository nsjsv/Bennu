// 按覆盖率算的图元：填色、连续曲率的圆角形状、一圈边、圆、弧、折线、阴影。覆盖率和 CPU 路同一套公式：
// 像素中心到边界的有向距离 d，盖住 clamp(0.5 − d, 0, 1)；阴影是同样那个近似积分。

// 画到的那张纹理多大，它左上角那个像素在画布上的位置。坐标都按画布算（各个实例再挪 offset）。
struct Viewport {
    size: vec2<f32>,
    origin: vec2<f32>,
}

@group(0) @binding(0) var<uniform> viewport: Viewport;
// 一帧里所有折线的点连在一起，每条记着自己从第几个起、几个。
@group(1) @binding(0) var<storage, read> points: array<vec2<f32>>;

struct Shape {
    // 要盖的整像素范围（已经和裁剪框交过）：左上、右下。
    @location(0) bounds: vec4<f32>,
    // 直通的 RGBA（不预乘）。
    @location(1) color: vec4<f32>,
    // 形状、一圈边：外框、内框的四条边，和各自的弯曲范围、指数。别的种类各自怎么用见 fs_shape。
    @location(2) outer: vec4<f32>,
    @location(3) inner: vec4<f32>,
    @location(4) corners: vec4<f32>,
    // 0 整块填，1 形状，2 外框减内框，3 圆盘，4 圆弧，5 折线，6 阴影。
    @location(5) kind: u32,
    // 画到哪：画布坐标加上它（组装进那一层的哪一块）。
    @location(6) offset: vec2<f32>,
}

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) outer: vec4<f32>,
    @location(2) inner: vec4<f32>,
    @location(3) corners: vec4<f32>,
    @location(4) @interpolate(flat) kind: u32,
    @location(5) @interpolate(flat) offset: vec2<f32>,
}

@vertex
fn vs_shape(@builtin(vertex_index) corner: u32, shape: Shape) -> Varyings {
    let unit = vec2<f32>(f32(corner & 1u), f32(corner >> 1u));
    let pixel = mix(shape.bounds.xy, shape.bounds.zw, unit);
    let local = pixel + shape.offset - viewport.origin;
    let ndc = vec2<f32>(local.x / viewport.size.x * 2.0 - 1.0, 1.0 - local.y / viewport.size.y * 2.0);
    var out: Varyings;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.color = shape.color;
    out.outer = shape.outer;
    out.inner = shape.inner;
    out.corners = shape.corners;
    out.kind = shape.kind;
    out.offset = shape.offset;
    return out;
}

fn segment_distance(point: vec2<f32>, start: vec2<f32>, end: vec2<f32>) -> f32 {
    let along = end - start;
    let length = dot(along, along);
    var t = 0.0;
    if length > 0.0 {
        t = clamp(dot(point - start, along) / length, 0.0, 1.0);
    }
    return distance(start + along * t, point);
}

const TAU: f32 = 6.2831853;

// 弧：圆心、半径、半个线宽；从 angles.x 转过 angles.y，两头是圆的。
fn arc_coverage(arc: vec4<f32>, angles: vec2<f32>, point: vec2<f32>) -> f32 {
    let offset = point - arc.xy;
    let turned = atan2(offset.y, offset.x) - angles.x;
    let along = turned - TAU * floor(turned / TAU);
    var away: f32;
    if along <= angles.y {
        away = abs(length(offset) - arc.z);
    } else {
        let first = arc.xy + arc.z * vec2<f32>(cos(angles.x), sin(angles.x));
        let last_angle = angles.x + angles.y;
        let last = arc.xy + arc.z * vec2<f32>(cos(last_angle), sin(last_angle));
        away = min(distance(point, first), distance(point, last));
    }
    return clamp(arc.w + 0.5 - away, 0.0, 1.0);
}

// 折线：整条按「到最近一段的距离」算，拐角不会两段各叠一次。
fn polyline_coverage(line: vec4<f32>, point: vec2<f32>) -> f32 {
    let first = u32(line.x);
    let end = first + u32(line.y);
    var away = 3.4e38;
    for (var index = first; index + 1u < end; index++) {
        away = min(away, segment_distance(point, points[index], points[index + 1u]));
    }
    return clamp(line.z + 0.5 - away, 0.0, 1.0);
}

// 投影子（四条边，弯曲范围 extent）在这一行整个盖住、覆盖率只看这一行的那段里有没有这个像素：这段 CPU 路
// 不画（投影子随后自己画在上面），这里一样跳过，两边画出来一样。
fn under_caster(edges: vec4<f32>, extent: f32, pixel: vec2<f32>) -> bool {
    let y = pixel.y;
    var inner_left = edges.x + 0.5;
    var inner_right = edges.z - 0.5;
    if y < edges.y + extent || y > edges.w - extent {
        inner_left = max(edges.x + extent, inner_left);
        inner_right = min(edges.z - extent, inner_right);
    }
    let start = ceil(inner_left - 0.5);
    let end = max(floor(inner_right - 0.5) + 1.0, start);
    let vertical = max(edges.y - y, y - edges.w);
    let x = floor(pixel.x);
    return 0.5 - vertical >= 1.0 && x >= start && x < end;
}

@fragment
fn fs_shape(in: Varyings) -> @location(0) vec4<f32> {
    let center = in.position.xy + viewport.origin - in.offset;
    var cover = 1.0;
    switch in.kind {
        case 1u: {
            cover = coverage(in.outer, in.corners.x, in.corners.y, center);
        }
        case 2u: {
            cover = coverage(in.outer, in.corners.x, in.corners.y, center)
                * (1.0 - coverage(in.inner, in.corners.z, in.corners.w, center));
        }
        // 圆心、外半径、挖掉的半径。
        case 3u: {
            let away = distance(center, in.outer.xy);
            cover = clamp(in.outer.z + 0.5 - away, 0.0, 1.0) * clamp(away - in.outer.w + 0.5, 0.0, 1.0);
        }
        case 4u: {
            cover = arc_coverage(in.outer, in.inner.xy, center);
        }
        // 从第几个点起、几个点、半个线宽。
        case 5u: {
            cover = polyline_coverage(in.outer, center);
        }
        // 阴影形状的四条边、投影子的四条边；角半径、σ、投影子的弯曲范围。
        case 6u: {
            if under_caster(in.inner, in.corners.z, center) {
                cover = 0.0;
            } else {
                let middle = (in.outer.xy + in.outer.zw) * 0.5;
                let half = (in.outer.zw - in.outer.xy) * 0.5;
                cover = shadow_value(center - middle, half, in.corners.x, in.corners.y);
            }
        }
        default: {}
    }
    let alpha = clamp(in.color.a * cover, 0.0, 1.0);
    return vec4<f32>(clamp(in.color.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * alpha, alpha);
}
