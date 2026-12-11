//! 放下以后读对方给的内容：按读法逐种格式 `receive`，读完一种再接着读下一种，全读完才 `finish`。

use smithay_client_toolkit::data_device_manager::data_offer::DragOffer;

use super::handle::WindowKey;
use super::pipe_read::read_to_end;
use super::{
    ActiveDropTarget, DataDeviceWorker, WaylandDndDropOrigin, WaylandDndDropPosition,
    WaylandDndEvent, WaylandDndFileDrop, WaylandFileDropTargetSessionId, INTERNAL_FILE_DRAG_MIME,
};
use crate::dropped_content::{DropReading, DropStep, MAX_DROPPED_CONTENT_BYTES};

pub(super) struct DropRead {
    offer: DragOffer,
    window: WindowKey,
    target_session_id: WaylandFileDropTargetSessionId,
    mime_type: String,
    reading: DropReading,
    origin: WaylandDndDropOrigin,
    position: Option<WaylandDndDropPosition>,
}

impl DataDeviceWorker {
    pub(super) fn register_drop_read(&mut self, offer: DragOffer, target: ActiveDropTarget) {
        let ActiveDropTarget {
            window,
            target_session_id,
            origin,
            mime_type,
            reading,
            position,
        } = target;
        self.read_drop_mime(DropRead {
            offer,
            window,
            target_session_id,
            mime_type,
            reading,
            origin,
            position: Some(position),
        });
    }

    /// 读 `drop_read.mime_type`；同一次拖放可以接着读别的格式（offer 一直留到读完）。
    fn read_drop_mime(&mut self, drop_read: DropRead) {
        let pipe = match drop_read.offer.receive(drop_read.mime_type.clone()) {
            Ok(pipe) => pipe,
            Err(error) => {
                let details = format!(
                    "could not receive Wayland drag payload for {}: {error:?}",
                    drop_read.mime_type
                );
                self.fail_drop_read(drop_read, details);
                return;
            }
        };
        read_to_end(
            &self.loop_handle,
            pipe,
            MAX_DROPPED_CONTENT_BYTES,
            move |worker: &mut Self, data| match data {
                Ok(data) => worker.finish_drop_read(drop_read, &data),
                Err(error) => worker.fail_drop_read(
                    drop_read,
                    format!("could not read Wayland drag payload: {error}"),
                ),
            },
        );
    }

    fn finish_drop_read(&mut self, mut drop_read: DropRead, data: &[u8]) {
        let step = drop_read
            .reading
            .accept(&drop_read.mime_type, data, INTERNAL_FILE_DRAG_MIME);
        match step {
            DropStep::Read(next) => {
                drop_read.mime_type = next;
                self.read_drop_mime(drop_read);
                return;
            }
            DropStep::Finished(Ok(payload)) => {
                self.emit(
                    drop_read.window,
                    WaylandDndEvent::FilesDropped(WaylandDndFileDrop {
                        target_session_id: drop_read.target_session_id,
                        payload,
                        origin: drop_read.origin,
                        position: drop_read.position,
                    }),
                );
            }
            DropStep::Finished(Err(error)) => {
                self.emit_file_drop_failed(drop_read.window, drop_read.target_session_id, error);
            }
        }
        drop_read.offer.finish();
        drop_read.offer.destroy();
    }

    fn fail_drop_read(&mut self, drop_read: DropRead, details: String) {
        self.emit_file_drop_failed(drop_read.window, drop_read.target_session_id, details);
        drop_read.offer.finish();
        drop_read.offer.destroy();
    }
}
