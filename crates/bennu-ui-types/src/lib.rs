//! 主窗口、文件选择窗、预览的状态机说话用的界面数据：坐标和大小（逻辑像素）、按键、鼠标、窗口号、
//! 输入框号、图片、后台流。画是 Tondo 的事，这里只放数据，不依赖任何界面框架。

mod geometry;

pub mod event;
pub mod image;
pub mod keyboard;
pub mod mouse;
pub mod stream;
pub mod widget;
pub mod window;

pub use geometry::{Padding, Point, Rectangle, Size, Vector};
