// 把画布画到窗口的面上。没有外框时原样；有外框时内容放进外框里：圆角外面切掉、露出底下的阴影，边上描
// 一圈边框，内容外面一圈只有阴影。和 CPU 路（tondo 的 Frame）同一套算法。

struct Look {
    // 内容（画布）在面上的左上角、右下角；没有外框时只用左上角（面比画布小时是负的）。
    content: vec4<f32>,
    // 内容的外形、边框的内沿：四条边。
    outer: vec4<f32>,
    inner: vec4<f32>,
    // 外形、内沿的弯曲范围和指数。
    corners: vec4<f32>,
    // 阴影形状的四条边。
    shadow_shape: vec4<f32>,
    // 阴影的角半径、σ；有没有外框（1 有）。
    shadow: vec4<f32>,
    // 边框、阴影的颜色（直通，不预乘）。
    border: vec4<f32>,
    shade: vec4<f32>,
}

@group(0) @binding(0) var canvas: texture_2d<f32>;
@group(0) @binding(1) var<uniform> look: Look;

@vertex
fn vs_present(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    // 一个盖住整个面的大三角形。
    let unit = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(unit * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

fn premultiplied(color: vec4<f32>, cover: f32) -> vec4<f32> {
    let alpha = clamp(color.a * cover, 0.0, 1.0);
    return vec4<f32>(clamp(color.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * alpha, alpha);
}

// 阴影的浓度按 1/255 一档取整，和 CPU 路存的一样。
fn shade(center: vec2<f32>) -> vec4<f32> {
    let middle = (look.shadow_shape.xy + look.shadow_shape.zw) * 0.5;
    let half = (look.shadow_shape.zw - look.shadow_shape.xy) * 0.5;
    let value = shadow_value(center - middle, half, look.shadow.x, look.shadow.y);
    return premultiplied(look.shade, round(value * 255.0) / 255.0);
}

@fragment
fn fs_present(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(floor(position.xy));
    if look.shadow.z == 0.0 {
        return textureLoad(canvas, pixel - vec2<i32>(look.content.xy), 0);
    }
    let center = position.xy;
    let content = look.content;
    if center.x < content.x || center.y < content.y || center.x >= content.z || center.y >= content.w {
        return shade(center);
    }
    let inside = textureLoad(canvas, pixel - vec2<i32>(content.xy), 0);
    let shape = coverage(look.outer, look.corners.x, look.corners.y, center);
    let ring = shape * (1.0 - coverage(look.inner, look.corners.z, look.corners.w, center));
    if shape >= 1.0 && ring <= 0.0 {
        return inside;
    }
    let line = premultiplied(look.border, ring);
    let outlined = line + inside * (1.0 - line.a);
    return outlined * shape + shade(center) * (1.0 - shape);
}
