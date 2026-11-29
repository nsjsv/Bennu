// 窗口四角：每个角一个 radius×radius 的方块，圆弧外的部分按覆盖率擦成透明。
// 管线的混合是「目标 × (1 − 输出 alpha)」，所以这里只输出圆外覆盖率，颜色无所谓。

struct Corners {
    // 物理像素。
    size: vec2<f32>,
    radius: f32,
    _padding: f32,
}

@group(0) @binding(0) var<uniform> corners: Corners;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) pixel: vec2<f32>,
    @location(1) center: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    var quad = array<vec2<f32>, 6>(
        vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0),
        vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0),
    );
    // 0 左上、1 右上、2 左下、3 右下：far 为 1 的那一维贴着窗口的右边 / 下边。
    let corner = index / 6u;
    let far = vec2(f32(corner & 1u), f32(corner >> 1u));
    let radius = corners.radius;
    let origin = far * (corners.size - vec2(radius));
    let pixel = origin + quad[index % 6u] * radius;

    var output: VertexOutput;
    output.position = vec4(
        pixel.x / corners.size.x * 2.0 - 1.0,
        1.0 - pixel.y / corners.size.y * 2.0,
        0.0,
        1.0,
    );
    output.pixel = pixel;
    output.center = origin + (vec2(1.0) - far) * radius;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let outside = clamp(distance(input.pixel, input.center) - corners.radius + 0.5, 0.0, 1.0);
    return vec4(0.0, 0.0, 0.0, outside);
}
