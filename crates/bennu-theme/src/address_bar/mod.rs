//! 地址栏共享层：面包屑分段/宽度分配算法、编辑会话与过渡状态机、
//! 弹性面包屑布局 widget。主程序（多窗格）与 FileChooser portal
//! （单窗格）消费同一份实现；窗格归属、拖放、滚动区域等前端关注点
//! 留在各自的视图拼装层。

pub(crate) mod elastic;
pub mod model;
mod typed_path;



pub use model::{breadcrumb_segments, AddressBarTransition, AddressEditingSession, AddressEditingSessionId, AddressSuggestionRequest, BreadcrumbSegment, BreadcrumbSegmentKind};
pub use typed_path::{completed_path_text, load_path_suggestions, typed_path, PATH_SUGGESTION_INPUT_STABILIZATION_DELAY};

