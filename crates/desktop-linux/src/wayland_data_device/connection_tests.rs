//! 数据设备线程和窗口共用一条 Wayland 连接。这里在进程里起一个最小的服务端，看线程在连接上建了什么、
//! 发了什么、退出后还剩什么：
//!
//! - 退出后连接只在本进程这头销毁它建的代理，服务端的对象还在；还会收事件的那些（屏幕、seat、指针、
//!   键盘、数据设备）留下来，服务端就一直往这条连接上发：留下的屏幕在窗口进屏幕时被当成空对象发给
//!   窗口，工具包一问刷新率就崩。
//! - 每个 seat 只有一个数据设备、一个主选区设备，在窗口第一次提交之前建好。
//! - 放剪贴板用最近一次输入的 serial；自己放的直接读回；别的程序放的经管道读。

use std::collections::HashMap;
use std::ffi::CString;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_output::WlOutput;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_surface::{self, WlSurface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1;
use wayland_server::backend::protocol::{Argument, Message};
use wayland_server::backend::smallvec::smallvec;
use wayland_server::backend::{
    Backend, ClientData, ClientId, GlobalHandler, GlobalId, Handle, ObjectData, ObjectId,
};
use wayland_server::protocol as server_protocol;
use wayland_server::Resource;

use super::{SelectionContent, SelectionTarget, WaylandDataDevice};
use crate::file_clipboard::{
    read_desktop_clipboard, write_file_clipboard, DesktopClipboardContent,
};
use crate::{DropAcceptance, FileAccess, FileClipboardOperation, FileClipboardSelection};

const SURFACE_COMMIT: u16 = 6;
const SURFACE_ENTER: u16 = 0;
const SEAT_CAPABILITIES: u16 = 0;
const SEAT_POINTER_AND_KEYBOARD: u32 = 1 | 2;
const KEYBOARD_ENTER: u16 = 1;
const KEYBOARD_KEY: u16 = 3;
const DATA_DEVICE_SET_SELECTION: u16 = 1;
const DATA_DEVICE_DATA_OFFER: u16 = 0;
const DATA_DEVICE_SELECTION: u16 = 5;
const DATA_OFFER_OFFER: u16 = 0;
const DATA_OFFER_RECEIVE: u16 = 1;
const PRIMARY_DEVICE_SET_SELECTION: u16 = 0;

/// 服务端这头看到的：每种对象还活着几个、按先后建了什么、窗口什么时候提交、放剪贴板的 serial、
/// 自己给出的剪贴板内容。
#[derive(Default)]
struct Seen {
    live: HashMap<&'static str, usize>,
    outputs: Vec<ObjectId>,
    objects: Vec<ObjectId>,
    /// 建对象、提交窗口的先后。
    order: Vec<&'static str>,
    selection_serials: Vec<(&'static str, u32)>,
    offers: HashMap<ObjectId, Vec<(String, Vec<u8>)>>,
}

impl Seen {
    fn live(&self, interface: &str) -> usize {
        self.live.get(interface).copied().unwrap_or(0)
    }

    fn objects(&self, interface: &str) -> Vec<ObjectId> {
        self.objects
            .iter()
            .filter(|object| object.interface().name == interface)
            .cloned()
            .collect()
    }

    fn created(&mut self, object: &ObjectId) {
        let interface = object.interface().name;
        *self.live.entry(interface).or_default() += 1;
        self.order.push(interface);
        self.objects.push(object.clone());
        if interface == "wl_output" {
            self.outputs.push(object.clone());
        }
    }
}

type SharedSeen = Arc<Mutex<Seen>>;

struct Tracked(SharedSeen);

impl ObjectData<()> for Tracked {
    fn request(
        self: Arc<Self>,
        handle: &Handle,
        _: &mut (),
        _: ClientId,
        msg: Message<ObjectId, OwnedFd>,
    ) -> Option<Arc<dyn ObjectData<()>>> {
        let interface = msg.sender_id.interface().name;
        let mut seen = self.0.lock().unwrap();
        match (interface, msg.opcode, msg.args.as_slice()) {
            // 窗口提交时送它进屏幕：客户端绑了几份屏幕，就各发一次进入。
            ("wl_surface", SURFACE_COMMIT, _) => {
                seen.order.push("commit");
                for output in seen.outputs.clone() {
                    let _ = handle.send_event(Message {
                        sender_id: msg.sender_id.clone(),
                        opcode: SURFACE_ENTER,
                        args: smallvec![Argument::Object(output)],
                    });
                }
            }
            ("wl_data_device", DATA_DEVICE_SET_SELECTION, [_, Argument::Uint(serial)])
            | (
                "zwp_primary_selection_device_v1",
                PRIMARY_DEVICE_SET_SELECTION,
                [_, Argument::Uint(serial)],
            ) => seen.selection_serials.push((interface, *serial)),
            (
                "wl_data_offer",
                DATA_OFFER_RECEIVE,
                [Argument::Str(Some(mime)), Argument::Fd(fd)],
            ) => {
                let mime = mime.to_string_lossy();
                let bytes = seen
                    .offers
                    .get(&msg.sender_id)
                    .and_then(|formats| formats.iter().find(|(offered, _)| *offered == mime))
                    .map(|(_, bytes)| bytes.clone())
                    .unwrap_or_default();
                let mut pipe = std::fs::File::from(fd.try_clone().unwrap());
                pipe.write_all(&bytes).unwrap();
            }
            _ => {}
        }
        let created = msg.args.iter().find_map(|argument| match argument {
            Argument::NewId(id) => Some(id.clone()),
            _ => None,
        })?;
        seen.created(&created);
        Some(Arc::new(Tracked(self.0.clone())))
    }

    fn destroyed(self: Arc<Self>, _: &Handle, _: &mut (), _: ClientId, object: ObjectId) {
        let mut seen = self.0.lock().unwrap();
        *seen.live.entry(object.interface().name).or_default() -= 1;
        seen.outputs.retain(|output| *output != object);
    }
}

impl GlobalHandler<()> for Tracked {
    fn bind(
        self: Arc<Self>,
        handle: &Handle,
        _: &mut (),
        _: ClientId,
        _: GlobalId,
        object: ObjectId,
    ) -> Arc<dyn ObjectData<()>> {
        self.0.lock().unwrap().created(&object);
        if object.interface().name == "wl_seat" {
            let _ = handle.send_event(Message {
                sender_id: object,
                opcode: SEAT_CAPABILITIES,
                args: smallvec![Argument::Uint(SEAT_POINTER_AND_KEYBOARD)],
            });
        }
        Arc::new(Tracked(self.0.clone()))
    }
}

struct AnyClient;

impl ClientData for AnyClient {}

/// 进程内的服务端：合成器、共享内存、seat（有指针和键盘）、屏幕、数据设备管理器、主选区管理器各一个
/// 全局。
struct Server {
    seen: SharedSeen,
    handle: Handle,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    fn start() -> (Self, UnixStream) {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let seen = SharedSeen::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (handle_sender, handle_receiver) = std::sync::mpsc::channel();
        let thread = thread::spawn({
            let seen = seen.clone();
            let stop = stop.clone();
            move || {
                let mut backend = Backend::<()>::new().unwrap();
                let mut handle = backend.handle();
                for (interface, version) in [
                    (server_protocol::wl_compositor::WlCompositor::interface(), 6),
                    (server_protocol::wl_shm::WlShm::interface(), 1),
                    (server_protocol::wl_seat::WlSeat::interface(), 7),
                    (server_protocol::wl_output::WlOutput::interface(), 4),
                    (
                        server_protocol::wl_data_device_manager::WlDataDeviceManager::interface(),
                        3,
                    ),
                    (ZwpPrimarySelectionDeviceManagerV1::interface(), 1),
                ] {
                    handle.create_global::<()>(interface, version, Arc::new(Tracked(seen.clone())));
                }
                handle
                    .insert_client(server_end, Arc::new(AnyClient))
                    .unwrap();
                handle_sender.send(handle).unwrap();
                while !stop.load(Ordering::Relaxed) {
                    backend.dispatch_all_clients(&mut ()).unwrap();
                    backend.flush(None).unwrap();
                    thread::sleep(Duration::from_millis(1));
                }
            }
        });
        let server = Self {
            seen,
            handle: handle_receiver.recv().unwrap(),
            stop,
            thread: Some(thread),
        };
        (server, client_end)
    }

    fn wait_for(&self, what: &str, reached: impl Fn(&Seen) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !reached(&self.seen.lock().unwrap()) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// 键盘焦点进到 `surface`（客户端的面在服务端这头是第几个建的 `wl_surface`），带 `serial`。
    fn keyboard_enter(&self, serial: u32) {
        let seen = self.seen.lock().unwrap();
        let surface = seen.objects("wl_surface")[0].clone();
        for keyboard in seen.objects("wl_keyboard") {
            self.handle
                .send_event(Message {
                    sender_id: keyboard,
                    opcode: KEYBOARD_ENTER,
                    args: smallvec![
                        Argument::Uint(serial),
                        Argument::Object(surface.clone()),
                        Argument::Array(Box::default()),
                    ],
                })
                .unwrap();
        }
    }

    fn key(&self, serial: u32) {
        for keyboard in self.seen.lock().unwrap().objects("wl_keyboard") {
            self.handle
                .send_event(Message {
                    sender_id: keyboard,
                    opcode: KEYBOARD_KEY,
                    args: smallvec![
                        Argument::Uint(serial),
                        Argument::Uint(0),
                        Argument::Uint(30),
                        Argument::Uint(1),
                    ],
                })
                .unwrap();
        }
    }

    /// 别的程序放了剪贴板：给每个数据设备发一个带这些格式的 offer。
    fn offer_selection(&self, formats: &[(&str, &[u8])]) {
        let mut seen = self.seen.lock().unwrap();
        for device in seen.objects("wl_data_device") {
            let client = self.handle.get_client(device.clone()).unwrap();
            let offer = self
                .handle
                .create_object::<()>(
                    client,
                    server_protocol::wl_data_offer::WlDataOffer::interface(),
                    3,
                    Arc::new(Tracked(self.seen.clone())),
                )
                .unwrap();
            self.handle
                .send_event(Message {
                    sender_id: device.clone(),
                    opcode: DATA_DEVICE_DATA_OFFER,
                    args: smallvec![Argument::NewId(offer.clone())],
                })
                .unwrap();
            for (mime, _) in formats {
                self.handle
                    .send_event(Message {
                        sender_id: offer.clone(),
                        opcode: DATA_OFFER_OFFER,
                        args: smallvec![Argument::Str(Some(Box::new(
                            CString::new(*mime).unwrap()
                        )))],
                    })
                    .unwrap();
            }
            self.handle
                .send_event(Message {
                    sender_id: device,
                    opcode: DATA_DEVICE_SELECTION,
                    args: smallvec![Argument::Object(offer.clone())],
                })
                .unwrap();
            let formats = formats
                .iter()
                .map(|(mime, bytes)| ((*mime).to_owned(), bytes.to_vec()))
                .collect();
            seen.offers.insert(offer, formats);
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

/// 窗口这头（窗口库的角色）：自己绑一份屏幕，记下窗口收到的「进入屏幕」。
#[derive(Default)]
struct Window {
    entered: Vec<WlOutput>,
}

impl Dispatch<WlRegistry, GlobalListContents> for Window {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

wayland_client::delegate_noop!(Window: WlCompositor);
wayland_client::delegate_noop!(Window: ignore WlOutput);

impl Dispatch<WlSurface, ()> for Window {
    fn event(
        window: &mut Self,
        _: &WlSurface,
        event: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_surface::Event::Enter { output } = event {
            window.entered.push(output);
        }
    }
}

/// 窗口库一头：连上服务端、绑合成器和屏幕。窗口的面要等数据设备连上以后才建（真窗口库也是先建窗、
/// 后提交）。
struct Toolkit {
    conn: Connection,
    queue: EventQueue<Window>,
    compositor: WlCompositor,
    window: Window,
}

impl Toolkit {
    fn connect(socket: UnixStream) -> Self {
        let conn = Connection::from_socket(socket).unwrap();
        let (globals, mut queue) = registry_queue_init::<Window>(&conn).unwrap();
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).unwrap();
        let _output: WlOutput = globals.bind(&qh, 1..=4, ()).unwrap();
        let mut window = Window::default();
        queue.roundtrip(&mut window).unwrap();
        Self {
            conn,
            queue,
            compositor,
            window,
        }
    }

    fn display_ptr(&self) -> usize {
        self.conn.backend().display_ptr() as usize
    }

    fn create_surface(&mut self) -> WlSurface {
        let surface = self.compositor.create_surface(&self.queue.handle(), ());
        self.roundtrip();
        surface
    }

    fn roundtrip(&mut self) {
        self.queue.roundtrip(&mut self.window).unwrap();
    }
}

fn surface_ptr(surface: &WlSurface) -> usize {
    surface.id().as_ptr() as usize
}

/// 线程处理输入事件和命令的先后不定：一直放，直到服务端收到的最后一次是 `expected`（哪个设备、哪个
/// serial）。线程一旦处理了那次输入，放的就该是它的 serial；一直用旧的就等到超时。
fn write_until(
    server: &Server,
    device: &WaylandDataDevice,
    expected: (&'static str, u32),
    write: impl Fn(&WaylandDataDevice),
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while server.seen.lock().unwrap().selection_serials.last() != Some(&expected) {
        assert!(
            Instant::now() < deadline,
            "the selection was never set with {expected:?}"
        );
        write(device);
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_stopped_data_device_worker_leaves_nothing_behind_that_still_gets_events() {
    let (server, socket) = Server::start();
    let mut toolkit = Toolkit::connect(socket);
    let device = WaylandDataDevice::connect(toolkit.display_ptr()).unwrap();
    let surface = toolkit.create_surface();
    let (events, mut window_events) = tokio::sync::mpsc::unbounded_channel();
    let window = device
        .attach_window(surface_ptr(&surface), DropAcceptance::FilesOnly, events)
        .unwrap();
    server.wait_for("the worker's keyboard", |seen| {
        seen.live("wl_keyboard") == 1
    });

    drop(window);
    // 摘下来就不再给这个窗口发事件（它那头的发送端丢了）：之后关窗不会撞上还在跑的线程。
    assert!(matches!(
        window_events.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)
    ));
    drop(device);
    // 线程写进共用连接的请求由这头发出去；往返一次，服务端就都处理完了。
    toolkit.roundtrip();

    surface.commit();
    toolkit.roundtrip();
    assert!(!toolkit.window.entered.is_empty());
    assert!(
        toolkit
            .window
            .entered
            .iter()
            .all(|output| !output.id().is_null()),
        "the window was sent into an output nobody holds any more"
    );
    let seen = server.seen.lock().unwrap();
    assert_eq!(seen.live("wl_output"), 1, "only the window's own output");
    for interface in [
        "wl_seat",
        "wl_pointer",
        "wl_keyboard",
        "wl_data_device",
        "zwp_primary_selection_device_v1",
    ] {
        assert_eq!(seen.live(interface), 0, "{interface} left behind");
    }
}

#[test]
fn one_data_device_per_seat_exists_before_the_first_window_commit() {
    let (server, socket) = Server::start();
    let mut toolkit = Toolkit::connect(socket);
    let device = WaylandDataDevice::connect(toolkit.display_ptr()).unwrap();
    // 窗口库一建窗就提交：合成器这时可能就把焦点给了这个程序。
    let first = toolkit.create_surface();
    first.commit();
    // 别处再连、再挂几个窗口，用的都是同一个设备。
    let again = WaylandDataDevice::connect(toolkit.display_ptr()).unwrap();
    let second = toolkit.create_surface();
    let (events, _window_events) = tokio::sync::mpsc::unbounded_channel();
    let _first_window = device
        .attach_window(
            surface_ptr(&first),
            DropAcceptance::FilesAndContent,
            events.clone(),
        )
        .unwrap();
    let _second_window = again
        .attach_window(surface_ptr(&second), DropAcceptance::FilesOnly, events)
        .unwrap();
    toolkit.roundtrip();

    let seen = server.seen.lock().unwrap();
    for interface in ["wl_data_device", "zwp_primary_selection_device_v1"] {
        assert_eq!(seen.live(interface), 1, "one {interface} per seat");
    }
    let device_created = seen.order.iter().position(|step| *step == "wl_data_device");
    let first_commit = seen.order.iter().position(|step| *step == "commit");
    assert!(
        device_created < first_commit,
        "the data device must exist before the window can get focus: {:?}",
        seen.order
    );
}

#[test]
fn setting_the_selection_uses_the_latest_input_serial() {
    let (server, socket) = Server::start();
    let mut toolkit = Toolkit::connect(socket);
    let device = WaylandDataDevice::connect(toolkit.display_ptr()).unwrap();
    let _surface = toolkit.create_surface();
    server.wait_for("the worker's keyboard", |seen| {
        seen.live("wl_keyboard") == 1
    });

    server.keyboard_enter(41);
    write_until(&server, &device, ("wl_data_device", 41), |device| {
        device
            .write_selection(
                SelectionTarget::Clipboard,
                SelectionContent::text("a".into()),
            )
            .unwrap();
    });
    server.key(57);
    write_until(
        &server,
        &device,
        ("zwp_primary_selection_device_v1", 57),
        |device| {
            device
                .write_selection(SelectionTarget::Primary, SelectionContent::text("b".into()))
                .unwrap();
        },
    );
}

#[test]
fn this_programs_own_selection_is_read_back_as_it_was_put() {
    let (server, socket) = Server::start();
    let mut toolkit = Toolkit::connect(socket);
    let device = WaylandDataDevice::connect(toolkit.display_ptr()).unwrap();
    let _surface = toolkit.create_surface();
    server.wait_for("the worker's keyboard", |seen| {
        seen.live("wl_keyboard") == 1
    });
    server.keyboard_enter(7);

    let selection = FileClipboardSelection::new(
        FileClipboardOperation::Move,
        vec![PathBuf::from("/root/a b")],
        FileAccess::Administrator,
    );
    write_until(&server, &device, ("wl_data_device", 7), |device| {
        write_file_clipboard(device, &selection).unwrap();
    });
    // 服务端从不给 offer：读到的只能是自己放的那份。
    let read = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(read_desktop_clipboard(&device))
        .unwrap();
    assert_eq!(read, Some(DesktopClipboardContent::Files(selection)));

    write_until(
        &server,
        &device,
        ("zwp_primary_selection_device_v1", 7),
        |device| {
            device
                .write_selection(
                    SelectionTarget::Primary,
                    SelectionContent::text("pri\r\nmary".into()),
                )
                .unwrap();
        },
    );
    assert_eq!(
        device.read_text_now(SelectionTarget::Primary).as_deref(),
        Some("pri\nmary")
    );
    assert_eq!(
        device.read_text_now(SelectionTarget::Clipboard).as_deref(),
        Some("/root/a b")
    );
}

#[test]
fn another_programs_clipboard_is_read_through_a_pipe() {
    let (server, socket) = Server::start();
    let mut toolkit = Toolkit::connect(socket);
    let device = WaylandDataDevice::connect(toolkit.display_ptr()).unwrap();
    let _surface = toolkit.create_surface();
    server.wait_for("the worker's keyboard", |seen| {
        seen.live("wl_keyboard") == 1
    });
    server.keyboard_enter(3);
    server.offer_selection(&[
        ("text/plain;charset=utf-8", b"/tmp/a b"),
        ("text/uri-list", b"file:///tmp/a%20b\r\n"),
        ("x-special/gnome-copied-files", b"cut\nfile:///tmp/a%20b"),
    ]);

    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let read = loop {
        // 线程收到焦点和 offer 之前剪贴板是空的。
        if let Some(read) = runtime.block_on(read_desktop_clipboard(&device)).unwrap() {
            break read;
        }
        assert!(Instant::now() < deadline, "the offer never arrived");
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        read,
        DesktopClipboardContent::Files(FileClipboardSelection::new(
            FileClipboardOperation::Move,
            vec![PathBuf::from("/tmp/a b")],
            FileAccess::Own,
        ))
    );
    assert_eq!(
        device.read_text_now(SelectionTarget::Clipboard).as_deref(),
        Some("/tmp/a b")
    );
}
