//! 没最大化的窗口的外框：1px 边框，能透明的时候四角是圆的。
//!
//! iced 只能按矩形裁剪，贴着窗口角的东西（侧栏、预览黑底、终端面板……）都会把角画方，所以圆角不靠
//! 每个控件自己收，而是整窗画完以后用一个着色器把四个角擦成透明，同一帧告诉合成器四角不再不透明
//! （合成器在不透明区域里不混合，报错了角就是黑的）。擦不了的时候——软件渲染、表面不带 alpha、
//! 不是 Wayland 窗口——边框是直角的，不擦。

#[cfg(test)]
mod tests {

    #[test]
    fn shader_compiles() {
        let source = include_str!("window_corners.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{error:?}"));
    }

}
