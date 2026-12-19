//! 会话要的滚动的事（[`ScrollRequest`]）在 iced 外壳里怎么做：滚动区的控件编号、量布局的探针、滚到某处的操作，
//! 和视图里接在滚动区上的回调。iced 0.14 的控件操作作用于进程里所有窗口的控件树，编号要带会话的命名空间
//! （请求路径），才只命中本窗口的滚动区。门户换成 Tondo 画以后跟着 iced 一起删。

use bennu_theme::scroll_report::{ScrollMotion, ScrollPosition};
use bennu_theme::scrollbar::{scrollbar_layout_probe, ScrollbarViewport};
use iced::advanced::widget as advanced_widget;
use iced::widget::scrollable;
use iced::{window, Size, Task, Vector};

use crate::picker_session::scrollbar::ScrollRequest;
use crate::picker_session::{SessionMessage, SessionScrollRegion};
use crate::Message;

/// 滚动区的控件编号：控件操作跨全部窗口执行，请求路径做命名空间后只会命中建它的那个窗口。
pub(crate) fn scroll_id(request_path: &str, region: SessionScrollRegion) -> iced::widget::Id {
    let name = match region {
        SessionScrollRegion::List => "portal-file-list".to_owned(),
        SessionScrollRegion::Breadcrumb => "portal-breadcrumb".to_owned(),
        SessionScrollRegion::Sidebar => "portal-sidebar".to_owned(),
        SessionScrollRegion::ColumnsRail => "portal-columns-rail".to_owned(),
        SessionScrollRegion::ColumnsLane(lane) => format!("portal-column-{lane}"),
    };
    iced::widget::Id::from(format!("{name}#{request_path}"))
}

/// 窗口 `window_id`（会话请求路径 `request_path`）要的滚动的事，翻成 iced 的控件操作，回信按窗口路由。
pub(crate) fn scroll_request_tasks(
    window_id: window::Id,
    request_path: &str,
    requests: impl IntoIterator<Item = ScrollRequest>,
) -> Vec<Task<Message>> {
    requests
        .into_iter()
        .map(|request| match request {
            ScrollRequest::MeasureLayout(region) => advanced_widget::operate(
                scrollbar_layout_probe(scroll_id(request_path, region), move |viewport| {
                    SessionMessage::ScrollbarLayoutVerified { region, viewport }
                }),
            )
            .map(move |message| Message::Session(window_id, message)),
            ScrollRequest::ScrollTo { region, x, y } => iced::widget::operation::scroll_to(
                scroll_id(request_path, region),
                scrollable::AbsoluteOffset { x, y },
            ),
        })
        .collect()
}

/// `Scrollable::on_scroll` 回调：快照视口并发 `ScrollbarViewportChanged`。
/// 只接在很少滚动的多栏栏容器（横向）上。
pub(crate) fn scrollbar_on_scroll(
    region: SessionScrollRegion,
) -> impl Fn(scrollable::Viewport) -> SessionMessage {
    move |viewport| {
        let absolute_offset = viewport.absolute_offset();
        SessionMessage::ScrollbarViewportChanged {
            region,
            viewport: scrollbar_viewport(
                Vector::new(absolute_offset.x, absolute_offset.y),
                viewport.bounds().size(),
                viewport.content_bounds().size(),
            ),
        }
    }
}

/// `report_scroll` 回调：列表、大图和各栏只在需要时（越过缩略图余量、有输入、停下）报告位置。
pub(crate) fn scrollbar_report(
    region: SessionScrollRegion,
) -> impl Fn(ScrollPosition, ScrollMotion) -> SessionMessage {
    move |position, motion| SessionMessage::ScrollReported {
        region,
        viewport: scrollbar_viewport(
            position.offset,
            position.bounds.size(),
            position.content_bounds.size(),
        ),
        motion,
    }
}

fn scrollbar_viewport(offset: Vector, viewport: Size, content: Size) -> ScrollbarViewport {
    ScrollbarViewport {
        offset_x: offset.x,
        offset_y: offset.y,
        viewport_width: viewport.width,
        viewport_height: viewport.height,
        content_width: content.width,
        content_height: content.height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_ids_are_namespaced_per_session_and_region() {
        let first = scroll_id("/req/a", SessionScrollRegion::List);
        let second = scroll_id("/req/b", SessionScrollRegion::List);
        let breadcrumb = scroll_id("/req/a", SessionScrollRegion::Breadcrumb);

        assert_ne!(first, second);
        assert_ne!(first, breadcrumb);
    }
}
