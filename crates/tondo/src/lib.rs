//! Tondo：只做 CPU 光栅化、按区域重画的界面框架核心。
//!
//! 这一层不碰任何系统接口；窗口、输入、输入法、把画面交给系统都在平台 crate 里，
//! 平台 crate 只通过 [`Application`] 和应用打交道。

mod app;
mod blur;
mod canvas;
mod color;
mod corner;
mod damage;
mod file_addresses;
mod fontconfig;
pub mod fonts;
mod frame;
mod geometry;
mod glyph;
mod glyph_run;
mod image;
mod image_region;
mod image_scale;
mod painting;
mod paragraph;
mod primitive;
mod raster;
mod remembered_fonts;
mod scene;
mod shadow;
mod spring;
mod strokes;
mod text;
mod text_edit;
pub mod video;
mod window_pixels;

pub use accesskit;
pub use app::{
    Activation, Application, Backdrop, CaretBlink, ClipboardWrite, Drag, DragImage, DragOrigin,
    DropFailure, Dropped, Formats, FrameContext, ImeInput, InputEvent, Key, KeyInput, Modifiers,
    Parent, PointerButton, PointerShape, Popup, PopupSide, Rendering, Resize, Screen, ScrollDelta,
    Size, SystemSettings, Transfer, TransferKinds, Tray, TrayEvent, TrayItem, Waker, Window,
    WindowAction, WindowId, WindowRequests, WindowState, MAIN_WINDOW,
};
pub use blur::{blur_reach, BlurPlan, Frost, Wash};
pub use canvas::Canvas;
pub use color::Color;
pub use corner::rounded_region;
pub use damage::Damage;
pub use file_addresses::FileAddresses;
pub use frame::{Decorated, Frame, FrameGeometry, FrameStyle};
pub use geometry::{Axis, Rect, Shift};
pub use image::{Image, ImageWatch, Svg, WrongPixelCount};
pub use image_scale::Resample;
pub use painting::{PaintTarget, Painter, Painting, Rasterizer, Recorder};
pub use paragraph::{Caret, GlyphLook, GlyphPlace, Glyphs, Paragraph};
pub use primitive::{ready_pixels, GlyphPixels, GlyphStretch, MaskKey, Primitive, Shape};
pub use scene::Step;
pub use shadow::shadow_bounds;
pub use spring::{reduced_motion, set_reduced_motion, Inertia, Spring, SpringParams};
pub use text::{line_height, FontStyle, FontWeight, Level, TextLine, TextSystem, GAP};
pub use text_edit::{DisplayedText, Preedit, TextChange, TextEdit};
pub use video::{VideoFrame, VideoSource};
pub use window_pixels::WindowPixels;
