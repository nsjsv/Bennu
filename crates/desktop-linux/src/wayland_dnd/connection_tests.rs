//! 拖放线程和窗口共用一条 Wayland 连接。线程退出时连接只在本进程这头销毁它建的代理，服务端的
//! 对象还在；还会收事件的那些（屏幕、seat、指针、数据设备）留下来，服务端就一直往这条连接上发：
//! 留下的屏幕在窗口进屏幕时被当成空对象发给窗口，工具包一问刷新率就崩。这里在进程里起一个最小的
//! 服务端，看线程退出后连接上还剩什么。

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_output::WlOutput;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_surface::{self, WlSurface};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_server::backend::protocol::{Argument, Message};
use wayland_server::backend::smallvec::smallvec;
use wayland_server::backend::{
    Backend, ClientData, ClientId, GlobalHandler, GlobalId, Handle, ObjectData, ObjectId,
};
use wayland_server::protocol as server_protocol;
use wayland_server::Resource;

use super::{spawn_wayland_file_dnd, WaylandDndController, WaylandDndWindowHandle};
use crate::DropAcceptance;

const SURFACE_COMMIT: u16 = 6;
const SURFACE_ENTER: u16 = 0;
const SEAT_CAPABILITIES: u16 = 0;
const SEAT_CAPABILITY_POINTER: u32 = 1;

/// 服务端这头每种对象还活着几个，和客户端绑了哪几份屏幕。
#[derive(Default)]
struct Seen {
    live: HashMap<&'static str, usize>,
    outputs: Vec<ObjectId>,
}

impl Seen {
    fn live(&self, interface: &str) -> usize {
        self.live.get(interface).copied().unwrap_or(0)
    }

    fn created(&mut self, object: &ObjectId) {
        *self.live.entry(object.interface().name).or_default() += 1;
        if object.interface().name == "wl_output" {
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
        // 窗口提交时送它进屏幕：客户端绑了几份屏幕，就各发一次进入。
        if msg.sender_id.interface().name == "wl_surface" && msg.opcode == SURFACE_COMMIT {
            for output in self.0.lock().unwrap().outputs.clone() {
                let _ = handle.send_event(Message {
                    sender_id: msg.sender_id.clone(),
                    opcode: SURFACE_ENTER,
                    args: smallvec![Argument::Object(output)],
                });
            }
        }
        let created = msg.args.iter().find_map(|argument| match argument {
            Argument::NewId(id) => Some(id.clone()),
            _ => None,
        })?;
        self.0.lock().unwrap().created(&created);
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
                args: smallvec![Argument::Uint(SEAT_CAPABILITY_POINTER)],
            });
        }
        Arc::new(Tracked(self.0.clone()))
    }
}

struct AnyClient;

impl ClientData for AnyClient {}

/// 进程内的服务端：合成器、共享内存、seat（有指针）、屏幕、数据设备管理器各一个全局。
struct Server {
    seen: SharedSeen,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    fn start() -> (Self, UnixStream) {
        let (server_end, client_end) = UnixStream::pair().unwrap();
        let seen = SharedSeen::default();
        let stop = Arc::new(AtomicBool::new(false));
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
                ] {
                    handle.create_global::<()>(interface, version, Arc::new(Tracked(seen.clone())));
                }
                handle
                    .insert_client(server_end, Arc::new(AnyClient))
                    .unwrap();
                while !stop.load(Ordering::Relaxed) {
                    backend.dispatch_all_clients(&mut ()).unwrap();
                    backend.flush(None).unwrap();
                    thread::sleep(Duration::from_millis(1));
                }
            }
        });
        let server = Self {
            seen,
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
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

/// 窗口这头（工具包的角色）：自己绑一份屏幕，记下窗口收到的「进入屏幕」。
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

#[test]
fn a_stopped_drag_and_drop_worker_leaves_nothing_behind_that_still_gets_events() {
    let (server, socket) = Server::start();
    let conn = Connection::from_socket(socket).unwrap();
    let (globals, mut queue) = registry_queue_init::<Window>(&conn).unwrap();
    let qh = queue.handle();
    let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).unwrap();
    let _output: WlOutput = globals.bind(&qh, 1..=4, ()).unwrap();
    let surface = compositor.create_surface(&qh, ());
    let mut window = Window::default();
    queue.roundtrip(&mut window).unwrap();

    let (events, mut worker_events) = tokio::sync::mpsc::unbounded_channel();
    let runtime = spawn_wayland_file_dnd(
        WaylandDndWindowHandle::new(
            conn.backend().display_ptr() as usize,
            surface.id().as_ptr() as usize,
        ),
        WaylandDndController::new(),
        DropAcceptance::FilesOnly,
        events,
    )
    .unwrap();
    server.wait_for("the worker's pointer", |seen| seen.live("wl_pointer") == 1);

    drop(runtime);
    // 句柄 drop 完线程就退完了（它那头的发送端也丢了）：之后关窗不会撞上还在跑的线程。
    assert!(matches!(
        worker_events.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)
    ));
    // 线程写进共用连接的请求由这头发出去；往返一次，服务端就都处理完了。
    queue.roundtrip(&mut window).unwrap();

    surface.commit();
    queue.roundtrip(&mut window).unwrap();
    assert!(!window.entered.is_empty());
    assert!(
        window.entered.iter().all(|output| !output.id().is_null()),
        "the window was sent into an output nobody holds any more"
    );
    let seen = server.seen.lock().unwrap();
    assert_eq!(seen.live("wl_output"), 1, "only the window's own output");
    for interface in ["wl_seat", "wl_pointer", "wl_data_device"] {
        assert_eq!(seen.live(interface), 0, "{interface} left behind");
    }
}
