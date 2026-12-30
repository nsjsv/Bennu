// 几个着色器共用的：颜色换成预乘的、连续曲率圆角的覆盖率、圆角矩形阴影的浓度。和 CPU 路同一套公式（tondo 的
// RoundedShape::coverage、ShadowProfile::value）：画出来一样。拼在各个着色器前面一起编。

// 直通的颜色按覆盖率换成预乘的。
fn premultiplied(color: vec4<f32>, cover: f32) -> vec4<f32> {
    let alpha = clamp(color.a * cover, 0.0, 1.0);
    return vec4<f32>(clamp(color.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * alpha, alpha);
}

// 角里一点（离角心 dx、dy，都大于 0）到超椭圆 |x|ⁿ + |y|ⁿ = extentⁿ 的有向距离，换算成像素。
fn corner_distance(dx: f32, dy: f32, extent: f32, n: f32) -> f32 {
    if n == 2.0 {
        return sqrt(dx * dx + dy * dy) - extent;
    }
    let norm = pow(pow(dx, n) + pow(dy, n), 1.0 / n);
    let gradient = sqrt(pow(dx, 2.0 * n - 2.0) + pow(dy, 2.0 * n - 2.0)) / pow(norm, n - 1.0);
    return (norm - extent) / gradient;
}

fn coverage(edges: vec4<f32>, extent: f32, n: f32, center: vec2<f32>) -> f32 {
    if edges.z <= edges.x || edges.w <= edges.y {
        return 0.0;
    }
    let dx = max(max(edges.x + extent - center.x, center.x - (edges.z - extent)), 0.0);
    let dy = max(max(edges.y + extent - center.y, center.y - (edges.w - extent)), 0.0);
    var outside: f32;
    if dx > 0.0 && dy > 0.0 {
        outside = corner_distance(dx, dy, extent, n);
    } else {
        let horizontal = max(edges.x - center.x, center.x - edges.z);
        let vertical = max(edges.y - center.y, center.y - edges.w);
        outside = max(horizontal, vertical);
    }
    return clamp(0.5 - outside, 0.0, 1.0);
}

// 误差函数的有理近似（最大误差约 5e-4），和 CPU 路一样。
fn erf(x: f32) -> f32 {
    let magnitude = abs(x);
    let t = 1.0 + (0.278393 + (0.230389 + 0.078108 * magnitude * magnitude) * magnitude) * magnitude;
    let t2 = t * t;
    return sign(x) - sign(x) / (t2 * t2);
}

fn gaussian(x: f32, sigma: f32) -> f32 {
    return exp(-(x * x) / (2.0 * sigma * sigma)) / (2.5066283 * sigma);
}

// 圆角矩形（以中心为原点，半宽半高 half，角半径 corner）在高度 y 那一行经 x 方向模糊后在 x 处的值。
fn row_coverage(x: f32, y: f32, half: vec2<f32>, corner: f32, sigma: f32) -> f32 {
    let delta = min(half.y - corner - abs(y), 0.0);
    let curved = half.x - corner + sqrt(max(corner * corner - delta * delta, 0.0));
    let scale = 0.70710678 / sigma;
    return 0.5 * erf((x + curved) * scale) - 0.5 * erf((x - curved) * scale);
}

// 圆角矩形做高斯模糊后在 local（以中心为原点）处的浓度：沿 y 对核取 4 个样本，每个样本在 x 方向求积分。
fn shadow_value(local: vec2<f32>, half: vec2<f32>, corner: f32, sigma: f32) -> f32 {
    let reach = sigma * 3.0;
    let start = clamp(-reach, local.y - half.y, local.y + half.y);
    let end = clamp(reach, local.y - half.y, local.y + half.y);
    let step = (end - start) / 4.0;
    var sample = start + step * 0.5;
    var total = 0.0;
    for (var index = 0; index < 4; index++) {
        total += row_coverage(local.x, local.y - sample, half, corner, sigma) * gaussian(sample, sigma) * step;
        sample += step;
    }
    return clamp(total, 0.0, 1.0);
}

