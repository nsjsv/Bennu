//! 放下以后读对方给的内容：按读法逐种格式 `receive`，管道可读时读一段，读完一种再接着读下一种，
//! 全读完才 `finish`。

use std::fs;
use std::io::{BufRead, BufReader};

use smithay_client_toolkit::data_device_manager::data_offer::DragOffer;
use smithay_client_toolkit::reexports::calloop::generic::NoIoDrop;
use smithay_client_toolkit::reexports::calloop::PostAction;

use super::{
    ActiveDropTarget, WaylandDndDropOrigin, WaylandDndDropPosition, WaylandDndEvent,
    WaylandDndFileDrop, WaylandFileDnd, WaylandFileDropTargetSessionId, INTERNAL_FILE_DRAG_MIME,
};
use crate::dropped_content::{DropReading, DropStep, MAX_DROPPED_CONTENT_BYTES};

pub(super) struct DropRead {
    offer: DragOffer,
    target_session_id: WaylandFileDropTargetSessionId,
    mime_type: String,
    reading: DropReading,
    origin: WaylandDndDropOrigin,
    data: Vec<u8>,
    position: Option<WaylandDndDropPosition>,
}

impl WaylandFileDnd {
    pub(super) fn register_drop_read(&mut self, offer: DragOffer, target: ActiveDropTarget) {
        let ActiveDropTarget {
            target_session_id,
            origin,
            mime_type,
            reading,
            position,
        } = target;
        self.read_drop_mime(DropRead {
            offer,
            target_session_id,
            mime_type,
            reading,
            origin,
            data: Vec::new(),
            position: Some(position),
        });
    }

    /// 读 `drop_read.mime_type`；同一次拖放可以接着读别的格式（offer 一直留到读完）。
    fn read_drop_mime(&mut self, drop_read: DropRead) {
        let offer = drop_read.offer.clone();
        let target_session_id = drop_read.target_session_id;
        let read_pipe = match offer.receive(drop_read.mime_type.clone()) {
            Ok(read_pipe) => read_pipe,
            Err(error) => {
                self.emit_file_drop_failed(
                    target_session_id,
                    format!(
                        "could not receive Wayland drag payload for {}: {error:?}",
                        drop_read.mime_type
                    ),
                );
                offer.finish();
                offer.destroy();
                return;
            }
        };

        self.drop_reads.push(drop_read);

        let offer_key = offer.clone();
        if let Err(error) = self
            .loop_handle
            .insert_source(read_pipe, move |_, file, state| {
                state.read_drop_payload(&offer_key, file)
            })
        {
            self.drop_reads.retain(|read| read.offer != offer);
            self.emit_file_drop_failed(
                target_session_id,
                format!("could not register Wayland drag payload reader: {error}"),
            );
            offer.finish();
            offer.destroy();
        }
    }

    fn read_drop_payload(
        &mut self,
        offer_key: &DragOffer,
        file: &mut NoIoDrop<fs::File>,
    ) -> PostAction {
        let Some(position) = self
            .drop_reads
            .iter()
            .position(|read| &read.offer == offer_key)
        else {
            return PostAction::Continue;
        };
        let mut drop_read = self.drop_reads.remove(position);
        let mut consumed = 0;

        let read_outcome = {
            let file = unsafe { file.get_mut() };
            let mut reader = BufReader::new(file);
            match reader.fill_buf() {
                Ok([]) => DropReadOutcome::Finished,
                Ok(buffer) if drop_read.data.len() + buffer.len() > MAX_DROPPED_CONTENT_BYTES => {
                    DropReadOutcome::Failed(std::io::Error::other(format!(
                        "it is larger than {} MB",
                        MAX_DROPPED_CONTENT_BYTES / 1024 / 1024
                    )))
                }
                Ok(buffer) => {
                    drop_read.data.extend_from_slice(buffer);
                    consumed = buffer.len();
                    DropReadOutcome::Continue
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                    DropReadOutcome::Continue
                }
                Err(error) => DropReadOutcome::Failed(error),
            }
            .also_consume(&mut reader, consumed)
        };

        match read_outcome {
            DropReadOutcome::Continue => {
                self.drop_reads.push(drop_read);
                PostAction::Continue
            }
            DropReadOutcome::Finished => {
                self.finish_drop_read(drop_read);
                PostAction::Remove
            }
            DropReadOutcome::Failed(error) => {
                self.emit_file_drop_failed(
                    drop_read.target_session_id,
                    format!("could not read Wayland drag payload: {error}"),
                );
                drop_read.offer.finish();
                drop_read.offer.destroy();
                PostAction::Remove
            }
        }
    }

    fn finish_drop_read(&mut self, mut drop_read: DropRead) {
        let step = drop_read.reading.accept(
            &drop_read.mime_type,
            &drop_read.data,
            INTERNAL_FILE_DRAG_MIME,
        );
        match step {
            DropStep::Read(next) => {
                drop_read.mime_type = next;
                drop_read.data.clear();
                self.read_drop_mime(drop_read);
                return;
            }
            DropStep::Finished(Ok(payload)) => {
                let _ = self
                    .event_sender
                    .send(WaylandDndEvent::FilesDropped(WaylandDndFileDrop {
                        target_session_id: drop_read.target_session_id,
                        payload,
                        origin: drop_read.origin,
                        position: drop_read.position,
                    }));
            }
            DropStep::Finished(Err(error)) => {
                self.emit_file_drop_failed(drop_read.target_session_id, error);
            }
        }
        drop_read.offer.finish();
        drop_read.offer.destroy();
    }
}

enum DropReadOutcome {
    Continue,
    Finished,
    Failed(std::io::Error),
}

impl DropReadOutcome {
    fn also_consume<R: BufRead>(self, reader: &mut R, consumed: usize) -> Self {
        if consumed > 0 {
            reader.consume(consumed);
        }
        self
    }
}
