//! 主窗口、文件选择窗、预览的状态机说话用的界面数据：坐标和大小（逻辑像素）、按键、鼠标、窗口号、
//! 输入框号、图片、后台流。画是 Tondo 的事，这里只放数据，不依赖任何界面框架。
//!
//! 2026-12-20 去掉 iced 时从 iced 的同名类型换过来（用户：「如果是分支的话直接删掉吧，我切到tondo用一阵子
//! 看看效果」）：名字、字段、语义和原来一样，状态机的代码只换了路径。只放用得到的。

mod geometry;

pub mod event;
pub mod image;
pub mod keyboard;
pub mod mouse;
pub mod stream;
pub mod widget;
pub mod window;

pub use geometry::{Padding, Point, Rectangle, Size, Vector};
