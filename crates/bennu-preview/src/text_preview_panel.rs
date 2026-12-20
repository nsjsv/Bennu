//! 文本/Markdown 预览面板：自 app-ui view/text_preview_panel.rs 下沉。
//! 查看器（Paragraph 泛型部件）由宿主实例化注入；Markdown 渲染的滚动接线经
//! ScrollRegionWiring 注入。查看器自己就是滚动区，外面只包细线滑块。



