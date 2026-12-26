//! 剪贴板、主选区和拖放的数据（X 的选区）：复制是占住 `CLIPBOARD`、选好字是占住 `PRIMARY`，别人要时按要的
//! 格式写进对方窗口的属性；粘贴（中键粘贴读 `PRIMARY`）、放下是先问对方有哪些格式（`TARGETS`），挑一种再要。
//! 大的分批（INCR）：一次只放一段，对方读完删了属性再放下一段。
//!
//! 剪贴板、主选区是自己放的（还没被别人占走）就直接给自己放的内容，不经服务器绕一圈。

use std::collections::HashMap;
use std::io;

use tondo::{ClipboardWrite, InputEvent, Transfer, TransferKinds, WindowId};
use x11rb::connection::Connection;
use x11rb::errors::ReplyOrIdError;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, CreateWindowAux, EventMask,
    PropMode, Property, PropertyNotifyEvent, SelectionClearEvent, SelectionNotifyEvent,
    SelectionRequestEvent, Window as XWindow, WindowClass, SELECTION_NOTIFY_EVENT,
};
use x11rb::wrapper::ConnectionExt as _;
use x11rb::xcb_ffi::XCBConnection;

use super::client::Client;
use super::dnd::Dropped;
use crate::drop_reading::{unread, DropReading};
use crate::transfer::{decode, encode, first_offered, mimes, pick, requested, MAX_RECEIVED_BYTES};

/// 比这大的分批发：一个请求放得下，又不至于让对方等太久。
const CHUNK: usize = 256 * 1024;

pub(crate) struct Clipboard {
    /// 收东西用的不显示的窗口：别人把数据写在它的属性上。
    window: XWindow,
    /// 自己放进剪贴板的（还没被别人占走）。
    copied: Option<Transfer>,
    /// 自己放进主选区的（还没被别人占走）。
    selected: Option<Transfer>,
    /// 正在读的。
    reads: Vec<Read>,
    /// 正在分批发给别人的。
    sends: Vec<Send>,
    /// MIME 名字和原子互查（问一次服务器记下）。
    atoms: HashMap<String, Atom>,
    names: HashMap<Atom, String>,
}

/// 读来做什么。
pub(crate) enum Purpose {
    Paste {
        window: WindowId,
    },
    /// 按格式名读，原样的字节交给应用；读没读到都回话。
    Format {
        window: WindowId,
    },
    /// 拖进来放下的：一种一种读。
    Drop(Dropped, DropReading),
}

/// 知道有哪些格式以后要哪一种。
#[derive(Clone, Copy)]
pub(crate) enum Wanted {
    Kinds(TransferKinds),
    Formats(&'static [&'static str]),
}

pub(crate) enum Stage {
    /// 问过有哪些格式。
    Targets(Wanted),
    /// 要了这一种。
    Data(String),
    /// 对方分批给，攒着。
    Chunks(String, Vec<u8>),
}

struct Read {
    selection: Atom,
    property: Atom,
    purpose: Purpose,
    stage: Stage,
}

struct Send {
    requestor: XWindow,
    property: Atom,
    target: Atom,
    bytes: Vec<u8>,
    sent: usize,
}

impl Clipboard {
    pub(crate) fn new(conn: &XCBConnection, root: XWindow) -> Result<Self, ReplyOrIdError> {
        let window = conn.generate_id()?;
        conn.create_window(
            0,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?;
        Ok(Self {
            window,
            copied: None,
            selected: None,
            reads: Vec::new(),
            sends: Vec::new(),
            atoms: HashMap::new(),
            names: HashMap::new(),
        })
    }

    pub(crate) fn window(&self) -> XWindow {
        self.window
    }

    pub(crate) fn atom(
        &mut self,
        conn: &XCBConnection,
        name: &str,
    ) -> Result<Atom, ReplyOrIdError> {
        if let Some(atom) = self.atoms.get(name) {
            return Ok(*atom);
        }
        let atom = conn.intern_atom(false, name.as_bytes())?.reply()?.atom;
        self.atoms.insert(name.to_owned(), atom);
        self.names.insert(atom, name.to_owned());
        Ok(atom)
    }

    pub(crate) fn name(
        &mut self,
        conn: &XCBConnection,
        atom: Atom,
    ) -> Result<String, ReplyOrIdError> {
        if let Some(name) = self.names.get(&atom) {
            return Ok(name.clone());
        }
        let name = String::from_utf8_lossy(&conn.get_atom_name(atom)?.reply()?.name).into_owned();
        self.atoms.insert(name.clone(), atom);
        self.names.insert(atom, name.clone());
        Ok(name)
    }
}

impl Client {
    /// 应用自己要放进剪贴板、主选区的。
    pub(crate) fn sync_clipboard_writes(&mut self) {
        for write in self.app.clipboard_writes() {
            match write {
                ClipboardWrite::Clipboard(transfer) => self.copy(transfer),
                ClipboardWrite::Primary(text) => self.select_primary(text),
            }
        }
    }

    /// 放进剪贴板：占住 `CLIPBOARD`。
    pub(crate) fn copy(&mut self, transfer: Transfer) {
        self.clipboard.copied = Some(transfer);
        let _ = self.conn.set_selection_owner(
            self.clipboard.window,
            self.atoms.CLIPBOARD,
            self.last_time,
        );
    }

    /// 选好的字放进主选区：还占着的话只换内容，不再经服务器（Shift 加方向键每按一下都选好一次）。
    pub(crate) fn select_primary(&mut self, text: String) {
        let owned = self.clipboard.selected.is_some();
        self.clipboard.selected = Some(Transfer::Text(text));
        if !owned {
            let _ = self.conn.set_selection_owner(
                self.clipboard.window,
                AtomEnum::PRIMARY.into(),
                self.last_time,
            );
        }
    }

    /// 读剪贴板，读到了交给要的那个窗口。
    pub(crate) fn paste(&mut self, window: WindowId, wanted: TransferKinds) {
        let (selection, property) = (self.atoms.CLIPBOARD, self.atoms.TONDO_TRANSFER);
        self.paste_from(selection, property, window, wanted);
    }

    /// 读主选区（中键粘贴），读到了交给要的那个窗口。
    pub(crate) fn paste_primary(&mut self, window: WindowId, wanted: TransferKinds) {
        let property = self.atoms.TONDO_PRIMARY;
        self.paste_from(AtomEnum::PRIMARY.into(), property, window, wanted);
    }

    fn paste_from(
        &mut self,
        selection: Atom,
        property: Atom,
        window: WindowId,
        wanted: TransferKinds,
    ) {
        let own = match selection == self.atoms.CLIPBOARD {
            true => &self.clipboard.copied,
            false => &self.clipboard.selected,
        };
        if let Some(own) = own {
            let Some(mime) = pick(&mimes(own), wanted) else {
                return;
            };
            let pasted = decode(encode(own, &mime), &mime);
            self.loop_handle.insert_idle(move |client| {
                client.dispatch_input(window, InputEvent::Pasted(pasted));
                client.after_event();
            });
            return;
        }
        let stage = Stage::Targets(Wanted::Kinds(wanted));
        self.start_read(selection, property, Purpose::Paste { window }, stage);
    }

    /// 按格式名读剪贴板。
    pub(crate) fn paste_format(&mut self, window: WindowId, wanted: &'static [&'static str]) {
        if let Some(own) = &self.clipboard.copied {
            let found = first_offered(&mimes(own), wanted).map(|mime| {
                let bytes = encode(own, &mime);
                (mime, bytes)
            });
            self.loop_handle.insert_idle(move |client| {
                client.dispatch_input(window, InputEvent::ClipboardFormat(Ok(found)));
                client.after_event();
            });
            return;
        }
        let (selection, property) = (self.atoms.CLIPBOARD, self.atoms.TONDO_TRANSFER);
        let stage = Stage::Targets(Wanted::Formats(wanted));
        self.start_read(selection, property, Purpose::Format { window }, stage);
    }

    /// 从选区 `selection` 读起：先问有哪些格式，已经知道的（拖进来的）直接要那一种。之前同一个选区没读完的
    /// 不要了。
    pub(crate) fn start_read(
        &mut self,
        selection: Atom,
        property: Atom,
        purpose: Purpose,
        stage: Stage,
    ) {
        let target = match &stage {
            Stage::Targets(_) => self.atoms.TARGETS,
            Stage::Data(mime) | Stage::Chunks(mime, _) => {
                match self.clipboard.atom(&self.conn, mime) {
                    Ok(atom) => atom,
                    Err(error) => return self.fail(error.into()),
                }
            }
        };
        let clipboard = &mut self.clipboard;
        let replaced = clipboard
            .reads
            .extract_if(.., |read| read.selection == selection)
            .filter_map(|read| match read.purpose {
                Purpose::Format { window } => Some(window),
                Purpose::Paste { .. } | Purpose::Drop(..) => None,
            });
        for window in replaced {
            self.loop_handle.insert_idle(move |client| {
                let read = Err("another clipboard read took its place".to_owned());
                client.dispatch_input(window, InputEvent::ClipboardFormat(read));
                client.after_event();
            });
        }
        let requested = self.conn.convert_selection(
            clipboard.window,
            selection,
            target,
            property,
            self.last_time,
        );
        if requested.is_ok() {
            clipboard.reads.push(Read {
                selection,
                property,
                purpose,
                stage,
            });
        }
    }

    /// 对方回了：有哪些格式（挑一种再要），或者数据（太大的分批来）。
    pub(crate) fn selection_arrived(&mut self, event: SelectionNotifyEvent) {
        if event.requestor != self.clipboard.window {
            return;
        }
        let Some(index) = self
            .clipboard
            .reads
            .iter()
            .position(|read| read.selection == event.selection)
        else {
            return;
        };
        if event.property == x11rb::NONE {
            self.finish_read(index, Ok(None));
            return;
        }
        if let Err(error) = self.read_property(index) {
            self.fail(error.into());
        }
    }

    fn read_property(&mut self, index: usize) -> Result<(), ReplyOrIdError> {
        let read = &self.clipboard.reads[index];
        let reply = self
            .conn
            .get_property(
                true,
                self.clipboard.window,
                read.property,
                AtomEnum::ANY,
                0,
                u32::MAX,
            )?
            .reply()?;
        match &self.clipboard.reads[index].stage {
            &Stage::Targets(wanted) => {
                let atoms: Vec<Atom> = reply.value32().into_iter().flatten().collect();
                let mut offered = Vec::new();
                for atom in atoms {
                    offered.push(self.clipboard.name(&self.conn, atom)?);
                }
                let mime = match wanted {
                    Wanted::Kinds(wanted) => pick(&offered, wanted),
                    Wanted::Formats(wanted) => first_offered(&offered, wanted),
                };
                let Some(mime) = mime else {
                    self.finish_read(index, Ok(None));
                    return Ok(());
                };
                let target = self.clipboard.atom(&self.conn, &mime)?;
                let read = &mut self.clipboard.reads[index];
                read.stage = Stage::Data(mime);
                self.conn.convert_selection(
                    self.clipboard.window,
                    read.selection,
                    target,
                    read.property,
                    self.last_time,
                )?;
            }
            Stage::Data(mime) if reply.type_ == self.atoms.INCR => {
                let mime = mime.clone();
                self.clipboard.reads[index].stage = Stage::Chunks(mime, Vec::new());
            }
            Stage::Data(mime) => {
                let mime = mime.clone();
                self.finish_read(index, Ok(Some((mime, reply.value))));
            }
            Stage::Chunks(..) => self.next_chunk(index, reply.value),
        }
        Ok(())
    }

    /// 分批来的又一段；空的一段是完了。
    fn next_chunk(&mut self, index: usize, chunk: Vec<u8>) {
        let Stage::Chunks(mime, bytes) = &mut self.clipboard.reads[index].stage else {
            return;
        };
        if bytes.len() + chunk.len() > MAX_RECEIVED_BYTES {
            self.finish_read(index, Err(io::ErrorKind::FileTooLarge.into()));
            return;
        }
        if !chunk.is_empty() {
            bytes.extend_from_slice(&chunk);
            return;
        }
        let read = (mime.clone(), std::mem::take(bytes));
        self.finish_read(index, Ok(Some(read)));
    }

    /// 读完了（`None` 是对方没有要的格式）：交给应用。
    fn finish_read(&mut self, index: usize, read: io::Result<Option<(String, Vec<u8>)>>) {
        let Read { purpose, stage, .. } = self.clipboard.reads.remove(index);
        match purpose {
            Purpose::Format { window } => {
                let read = read.map_err(|error| error.to_string());
                self.dispatch_input(window, InputEvent::ClipboardFormat(read));
            }
            Purpose::Paste { window } => match read {
                Ok(Some((mime, bytes))) => {
                    self.dispatch_input(window, InputEvent::Pasted(decode(bytes, &mime)));
                }
                Ok(None) => {}
                Err(error) => eprintln!("读不了要粘贴的内容：{error}"),
            },
            Purpose::Drop(dropped, reading) => {
                let (Stage::Data(mime) | Stage::Chunks(mime, _)) = stage else {
                    unreachable!("拖进来的有哪些格式进来时就知道了，不再问");
                };
                // 说有却没给的算空的：读法接着试下一种。
                let read = read
                    .map(|found| found.map_or_else(Vec::new, |(_, bytes)| bytes))
                    .map_err(unread);
                self.dropped_format_read(dropped, reading, &mime, read);
            }
        }
    }

    /// 属性变了：分批读的下一段放好了，或者分批发的那段对方读走了。
    pub(crate) fn clipboard_property(&mut self, event: PropertyNotifyEvent) {
        if event.window == self.clipboard.window && event.state == Property::NEW_VALUE {
            let waiting = self.clipboard.reads.iter().position(|read| {
                read.property == event.atom && matches!(read.stage, Stage::Chunks(..))
            });
            if let Some(index) = waiting {
                if let Err(error) = self.read_property(index) {
                    self.fail(error.into());
                }
            }
            return;
        }
        if event.state != Property::DELETE {
            return;
        }
        let Some(index) = self
            .clipboard
            .sends
            .iter()
            .position(|send| send.requestor == event.window && send.property == event.atom)
        else {
            return;
        };
        let send = &mut self.clipboard.sends[index];
        let end = (send.sent + CHUNK).min(send.bytes.len());
        let chunk = &send.bytes[send.sent..end];
        let written = self.conn.change_property8(
            PropMode::REPLACE,
            send.requestor,
            send.property,
            send.target,
            chunk,
        );
        // 发完了也要放一段空的，对方才知道完了。
        let done = chunk.is_empty() || written.is_err();
        send.sent = end;
        if done {
            self.clipboard.sends.remove(index);
        }
    }

    /// 别人占了剪贴板、主选区：自己放的作废。
    pub(crate) fn selection_lost(&mut self, event: SelectionClearEvent) {
        if event.selection == self.atoms.CLIPBOARD {
            self.clipboard.copied = None;
        }
        if event.selection == u32::from(AtomEnum::PRIMARY) {
            self.clipboard.selected = None;
        }
    }

    /// 别人要我们占着的选区（剪贴板、拖出去的）里的东西。
    pub(crate) fn selection_requested(&mut self, event: SelectionRequestEvent) {
        // 老程序不给属性，写在格式同名的属性上。
        let property = match event.property {
            x11rb::NONE => event.target,
            property => property,
        };
        let answered = match self.answer(&event, property) {
            Ok(true) => property,
            _ => x11rb::NONE,
        };
        let notify = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: event.time,
            requestor: event.requestor,
            selection: event.selection,
            target: event.target,
            property: answered,
        };
        let _ = self
            .conn
            .send_event(false, event.requestor, EventMask::NO_EVENT, notify);
    }

    /// 按要的格式写到对方的属性上；没有这个格式返回假。
    fn answer(
        &mut self,
        event: &SelectionRequestEvent,
        property: Atom,
    ) -> Result<bool, ReplyOrIdError> {
        let offered = match event.selection {
            selection if selection == self.atoms.CLIPBOARD => self.clipboard.copied.clone(),
            selection if selection == u32::from(AtomEnum::PRIMARY) => {
                self.clipboard.selected.clone()
            }
            selection if selection == self.atoms.XdndSelection => self.dnd.dragged(),
            _ => None,
        };
        let Some(transfer) = offered else {
            return Ok(false);
        };
        if event.target == self.atoms.TARGETS {
            let mut targets = vec![self.atoms.TARGETS];
            for mime in mimes(&transfer) {
                targets.push(self.clipboard.atom(&self.conn, &mime)?);
            }
            self.conn.change_property32(
                PropMode::REPLACE,
                event.requestor,
                property,
                AtomEnum::ATOM,
                &targets,
            )?;
            return Ok(true);
        }
        let mime = self.clipboard.name(&self.conn, event.target)?;
        let Some(write) = requested(&transfer, mime) else {
            return Ok(false);
        };
        let bytes = write();
        if bytes.len() <= CHUNK {
            self.conn.change_property8(
                PropMode::REPLACE,
                event.requestor,
                property,
                event.target,
                &bytes,
            )?;
            return Ok(true);
        }
        // 太大：先说一共多大，对方删了这个属性再一段段放。
        self.conn.change_window_attributes(
            event.requestor,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?;
        self.conn.change_property32(
            PropMode::REPLACE,
            event.requestor,
            property,
            self.atoms.INCR,
            &[bytes.len() as u32],
        )?;
        self.clipboard.sends.push(Send {
            requestor: event.requestor,
            property,
            target: event.target,
            bytes,
            sent: 0,
        });
        Ok(true)
    }
}
