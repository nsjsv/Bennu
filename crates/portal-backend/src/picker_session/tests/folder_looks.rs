//! 看得见的条目读扩展属性（标签、文件夹样式）：滚动停着才读，读过的、在读的不重复要。

use super::*;
use crate::picker_session::scrollbar::ScrollbarViewport;
use bennu_theme::scroll_report::ScrollMotion;

fn viewport() -> ScrollbarViewport {
    ScrollbarViewport {
        offset_x: 0.0,
        offset_y: 0.0,
        viewport_width: 600.0,
        viewport_height: 400.0,
        content_width: 600.0,
        content_height: 400.0,
    }
}

#[test]
fn shown_entries_are_read_once_and_only_while_scrolling_rests() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[("album", FileKind::Directory), ("a.txt", FileKind::File)],
    );
    // 滚动中：先不读。
    session.handle_scroll_message(SessionMessage::ScrollReported {
        region: SessionScrollRegion::List,
        viewport: viewport(),
        motion: ScrollMotion::Moving,
    });
    assert!(session.take_attribute_reads().is_empty());

    session.handle_scroll_message(SessionMessage::ScrollReported {
        region: SessionScrollRegion::List,
        viewport: viewport(),
        motion: ScrollMotion::Resting,
    });
    let wanted = session.take_attribute_reads();
    assert_eq!(wanted.len(), 2);
    // 在读的不再要。
    session.schedule_visible_thumbnails();
    assert!(session.take_attribute_reads().is_empty());

    // 读完（格子填上了）也不再要。
    file_core::read_entry_attributes(&wanted);
    session.update(SessionMessage::EntryAttributesRead {
        paths: wanted
            .iter()
            .map(|entry| entry.path().to_path_buf())
            .collect(),
    });
    session.schedule_visible_thumbnails();
    assert!(session.take_attribute_reads().is_empty());
}
