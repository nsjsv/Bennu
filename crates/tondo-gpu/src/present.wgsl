// 窗口的外框：圆角外面切掉、露出底下的阴影，边上描一圈边框，内容外面一圈只有阴影。和 CPU 路（tondo 的 Frame）同一套
// 算法。盖在画好的内容上：先留下内容的几成（fs_keep），再加上边框和阴影（fs_add）。
//
// 只有四周（圆角、边框、阴影）要算，中间那一大块不碰。经交换链交的还要先把画布原样拷过去（fs_content）。

struct Look {
    // 面的宽高（后两个不用）。
    surface: vec4<f32>,
    // 内容（画布）在面上的四条边；面比画布小时左上角是负的。
    content: vec4<f32>,
    // 外框碰不到的中间那块的四条边；没有外框时是整个面。
    middle: vec4<f32>,
    // 内容的外形、边框的内沿：四条边。
    outer: vec4<f32>,
    inner: vec4<f32>,
    // 外形、内沿的弯曲范围和指数。
    corners: vec4<f32>,
    // 阴影形状的四条边。
    shadow_shape: vec4<f32>,
    // 阴影的角半径、σ（后两个不用）。
    shadow: vec4<f32>,
    // 边框、阴影的颜色（直通，不预乘）。
    border: vec4<f32>,
    shade: vec4<f32>,
}

@group(0) @binding(0) var<uniform> look: Look;
@group(1) @binding(0) var canvas: texture_2d<f32>;

// 面上的一块（四条边）的第 index 个角，按三角形条带的先后。
fn corner(edges: vec4<f32>, index: u32) -> vec4<f32> {
    let point = vec2<f32>(select(edges.x, edges.z, (index & 1u) == 1u), select(edges.y, edges.w, index >= 2u));
    return vec4<f32>(point / look.surface.xy * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

@vertex
fn vs_content(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    return corner(look.content, index);
}

@fragment
fn fs_content(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(canvas, vec2<i32>(floor(position.xy)) - vec2<i32>(look.content.xy), 0);
}

// 中间那块的上、下、左、右。
@vertex
fn vs_around(@builtin(vertex_index) index: u32, @builtin(instance_index) side: u32) -> @builtin(position) vec4<f32> {
    let surface = look.surface.xy;
    let middle = look.middle;
    var sides = array<vec4<f32>, 4>(
        vec4<f32>(0.0, 0.0, surface.x, middle.y),
        vec4<f32>(0.0, middle.w, surface.x, surface.y),
        vec4<f32>(0.0, middle.y, middle.x, middle.w),
        vec4<f32>(middle.z, middle.y, surface.x, middle.w),
    );
    return corner(sides[side], index);
}

// 阴影的浓度按 1/255 一档取整，和 CPU 路存的一样。
fn shade(center: vec2<f32>) -> vec4<f32> {
    let middle = (look.shadow_shape.xy + look.shadow_shape.zw) * 0.5;
    let half = (look.shadow_shape.zw - look.shadow_shape.xy) * 0.5;
    let value = shadow_value(center - middle, half, look.shadow.x, look.shadow.y);
    return premultiplied(look.shade, round(value * 255.0) / 255.0);
}

// 内容上的一点：外形盖住几成、边框（预乘过的）；内容外面都是 0。
struct Edge {
    shape: f32,
    line: vec4<f32>,
}

fn edge(center: vec2<f32>) -> Edge {
    let content = look.content;
    if any(center < content.xy) || any(center >= content.zw) {
        return Edge(0.0, vec4<f32>(0.0));
    }
    let shape = coverage(look.outer, look.corners.x, look.corners.y, center);
    let ring = shape * (1.0 - coverage(look.inner, look.corners.z, look.corners.w, center));
    return Edge(shape, premultiplied(look.border, ring));
}

// 混的时候留下 1 - alpha。
@fragment
fn fs_keep(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let edge = edge(position.xy);
    return vec4<f32>(0.0, 0.0, 0.0, 1.0 - edge.shape * (1.0 - edge.line.a));
}

@fragment
fn fs_add(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let edge = edge(position.xy);
    if edge.shape >= 1.0 {
        return edge.line;
    }
    return edge.line * edge.shape + shade(position.xy) * (1.0 - edge.shape);
}
