
mod container {
    
}
mod icon_grid;

// 顶栏/标题栏容器样式只被宿主辅助窗口 chrome 消费，留在这里；四枚
// 窗口控制按钮样式（标准/浮动）已下沉 bennu-theme::window_chrome_styles
// （预览浮动 chrome 迁移需要，随 bennu-preview 的 chrome 机件消费），
// app-ui 侧不再有直接调用点。

// 导航按钮样式已下沉 bennu-theme（与导航输入框同组词汇）；预览/文档
// 视觉词汇在 bennu-theme::preview_styles（面板本体已随 bennu-preview
// 迁移，经 bennu-theme 路径直接消费，app-ui 侧无剩余调用点）。

// 通用样式词汇已迁至共享 crate `bennu-theme::styles`（portal 复用同一份）；
// 这里重导出保持 crate 内调用点不变。
pub(crate) use bennu_theme::styles::subtle_border_color;

#[cfg(test)]
mod tests {
    
    

}
