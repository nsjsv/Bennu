use x11rb::protocol::xproto::Atom;

use crate::dropped_content::MAX_DROPPED_CONTENT_BYTES;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PropertyPayload {
    pub type_: Atom,
    pub format: u8,
    pub bytes_after: u32,
    pub value: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SelectionProgress {
    ReadingIncr,
    Complete(Vec<u8>),
}

#[derive(Debug, Clone)]
pub(super) struct SelectionTransfer {
    incr_type: Atom,
    data: Vec<u8>,
    incremental: bool,
    terminal: bool,
}

impl SelectionTransfer {
    pub fn new(incr_type: Atom) -> Self {
        Self {
            incr_type,
            data: Vec::new(),
            incremental: false,
            terminal: false,
        }
    }

    pub fn accept_initial(
        &mut self,
        payload: PropertyPayload,
    ) -> Result<SelectionProgress, String> {
        self.ensure_active()?;
        if payload.type_ == self.incr_type {
            if payload.format != 32 || payload.value.len() != 4 || payload.bytes_after != 0 {
                return self.fail("invalid INCR selection header");
            }
            let announced = u32::from_ne_bytes(
                payload
                    .value
                    .as_slice()
                    .try_into()
                    .map_err(|_| "invalid INCR selection header".to_owned())?,
            ) as usize;
            if announced > MAX_DROPPED_CONTENT_BYTES {
                return self.fail("X11 file drop payload exceeds the size limit");
            }
            self.incremental = true;
            return Ok(SelectionProgress::ReadingIncr);
        }
        self.validate_data_property(&payload)?;
        self.append(&payload.value)?;
        self.complete()
    }

    pub fn accept_chunk(&mut self, payload: PropertyPayload) -> Result<SelectionProgress, String> {
        self.ensure_active()?;
        if !self.incremental {
            return self.fail("unexpected X11 selection property update");
        }
        self.validate_data_property(&payload)?;
        if payload.value.is_empty() {
            return self.complete();
        }
        self.append(&payload.value)?;
        Ok(SelectionProgress::ReadingIncr)
    }

    #[cfg(test)]
    pub fn fail_terminal(&mut self, details: impl Into<String>) -> Option<String> {
        if self.terminal {
            None
        } else {
            self.terminal = true;
            Some(details.into())
        }
    }

    fn ensure_active(&self) -> Result<(), String> {
        if self.terminal {
            Err("X11 selection transfer already terminated".to_owned())
        } else {
            Ok(())
        }
    }

    /// 源回的类型不一定和要的一样（要 `text/plain` 回 `STRING`）：只看是不是一份完整的 8 位数据。
    fn validate_data_property(&mut self, payload: &PropertyPayload) -> Result<(), String> {
        if payload.format != 8 || payload.bytes_after != 0 {
            return self.fail("invalid X11 drop selection property");
        }
        Ok(())
    }

    fn append(&mut self, chunk: &[u8]) -> Result<(), String> {
        if self.data.len().saturating_add(chunk.len()) > MAX_DROPPED_CONTENT_BYTES {
            return self.fail("X11 file drop payload exceeds the size limit");
        }
        self.data.extend_from_slice(chunk);
        Ok(())
    }

    /// 读到的原样交出去；算文件还是内容由读法（`DropReading`）定。
    fn complete(&mut self) -> Result<SelectionProgress, String> {
        self.terminal = true;
        Ok(SelectionProgress::Complete(std::mem::take(&mut self.data)))
    }

    fn fail<T>(&mut self, details: impl Into<String>) -> Result<T, String> {
        self.terminal = true;
        Err(details.into())
    }
}
