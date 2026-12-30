//! `org.freedesktop.impl.portal.FileChooser` 后端接口（xdg-desktop-portal
//! 1.22 同步式协议）：portal 把请求的对象路径作为 `handle` 传入，后端在那里放一个 [`PickerRequestObject`]，阻塞至用户
//! 操作完成，直接返回 `(response, results)`。

use std::collections::HashMap;

use tokio::sync::{mpsc, oneshot};
use tondo::Parent;
use zbus::fdo;
use zbus::object_server::{ObjectServer, SignalEmitter};
use zbus::zvariant::{ObjectPath, Value};

use crate::location::{self, PortalMemory};
use crate::picker_request::{FilePattern, FilterRule, PickerKind, PickerRequestSpec};

/// UI 侧回传的选择结果载荷：choices 与激活过滤规则跟 paths 一起回信，
/// 由 D-Bus 层序列化；UI 效果层（SessionEffect）不感知协议细节。
pub(crate) struct ResolutionPayload {
    pub(crate) paths: Vec<std::path::PathBuf>,
    /// (choice id, 选中值)，保持请求里的 choices 顺序。
    pub(crate) choices: Vec<(String, String)>,
    /// 确认时激活的过滤规则；调用方未传 filters = None（响应不带键）。
    pub(crate) current_filter: Option<FilterRule>,
}

/// UI 侧回传的选择结果。
pub(crate) enum PickerResolution {
    Confirmed(ResolutionPayload),
    Cancelled,
}

/// 一次待处理的选取请求（D-Bus → UI）。
pub(crate) struct PickerInvocation {
    /// 请求的对象路径，同时充当窗口的唯一标识。
    pub(crate) request_path: String,
    pub(crate) spec: PickerRequestSpec,
    pub(crate) memory: PortalMemory,
    /// 从哪个文件夹看起。交给窗口之前就定好：要看盘，断着的网络盘不答，所有选择窗在同一个界面线程上。
    pub(crate) start: std::path::PathBuf,
    /// 调用方的窗口（`parent_window`）：选择窗挂在它下面；没给、认不出就是独立窗口。
    pub(crate) parent: Option<Parent>,
    pub(crate) reply: oneshot::Sender<PickerResolution>,
}

/// D-Bus 事件到 UI 的通道消息。
pub(crate) enum BridgeEvent {
    Invocation(Box<PickerInvocation>),
    /// 别的程序不要了（它自己关了、取消了）：这个请求的窗口跟着关。
    Withdrawn {
        request_path: String,
    },
}

/// 等着用户选的时候放在 `handle` 上的请求对象：别的程序不要了，前端叫它 `Close`。
struct PickerRequestObject {
    request_path: String,
    bridge: mpsc::Sender<BridgeEvent>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl PickerRequestObject {
    async fn close(&self) -> fdo::Result<()> {
        let request_path = self.request_path.clone();
        send_to_window(&self.bridge, BridgeEvent::Withdrawn { request_path }).await
    }

    /// 放好了、可以叫 `Close` 了：前端等到这一声再转告，收回得再快也不会叫空。
    #[zbus(signal)]
    async fn created(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(property(emits_changed_signal = "const"))]
    fn version(&self) -> u32 {
        2
    }
}

async fn send_to_window(bridge: &mpsc::Sender<BridgeEvent>, event: BridgeEvent) -> fdo::Result<()> {
    bridge
        .send(event)
        .await
        .map_err(|_| fdo::Error::Failed("the file chooser window is unavailable".to_string()))
}

/// 请求里的 `parent_window`：`wayland:<导出的句柄>`、`x11:<十六进制 XID>`。空的（调用方没有窗口，或在沙箱外拿不到）、
/// 认不出的是 `None`：照常当独立窗口。
fn parent_window_of(text: &str) -> Option<Parent> {
    let (kind, handle) = text.split_once(':')?;
    match kind {
        "wayland" if !handle.is_empty() => Some(Parent::Wayland(handle.to_owned())),
        "x11" => {
            let digits = handle.trim_start_matches("0x").trim_start_matches("0X");
            u32::from_str_radix(digits, 16)
                .ok()
                .filter(|xid| *xid != 0)
                .map(Parent::X11)
        }
        _ => None,
    }
}

/// 成功响应码（results 携带 uris）；1 = 用户取消。
const RESPONSE_SUCCESS: u32 = 0;
const RESPONSE_CANCELLED: u32 = 1;

pub(crate) struct FileChooserInterface {
    bridge: mpsc::Sender<BridgeEvent>,
}

impl FileChooserInterface {
    pub(crate) fn new(bridge: mpsc::Sender<BridgeEvent>) -> Self {
        FileChooserInterface { bridge }
    }

    /// 公共路径：解析 options → 交给 UI → 阻塞等待窗口结果 → 同步返回。
    /// 方法调用本身即为等待期（与 xdg-desktop-portal-gtk 行为一致）。
    async fn begin_invocation(
        &self,
        handle: &ObjectPath<'_>,
        parent_window: &str,
        title: &str,
        options: &HashMap<String, Value<'_>>,
        kind_seed: PickerKind,
        server: &ObjectServer,
    ) -> fdo::Result<(u32, HashMap<String, Value<'_>>)> {
        let (reply_sender, reply_receiver) = oneshot::channel();
        let spec = PickerRequestSpec::from_options(kind_seed, title, options);
        let memory = location::load_portal_memory();
        let start = location::resolve_start_directory(
            spec.start_folder.as_deref(),
            memory.remembered_directory(),
        )
        .await;
        let invocation = PickerInvocation {
            request_path: handle.to_string(),
            spec,
            memory,
            start,
            parent: parent_window_of(parent_window),
            reply: reply_sender,
        };

        // 先交给窗口再放请求对象：收回的那一声总在开窗之后到。
        send_to_window(&self.bridge, BridgeEvent::Invocation(Box::new(invocation))).await?;
        let request = PickerRequestObject {
            request_path: handle.to_string(),
            bridge: self.bridge.clone(),
        };
        server.at(handle, request).await?;
        let exported = server.interface::<_, PickerRequestObject>(handle).await?;
        PickerRequestObject::created(exported.signal_emitter()).await?;
        let resolution = reply_receiver.await;
        server.remove::<PickerRequestObject, _>(handle).await?;

        match resolution {
            Ok(PickerResolution::Confirmed(payload)) => {
                Ok((RESPONSE_SUCCESS, response_results(&payload)))
            }
            Ok(PickerResolution::Cancelled) | Err(_) => Ok((RESPONSE_CANCELLED, HashMap::new())),
        }
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooserInterface {
    /// 选取已有文件（或目录）。选项：multiple / directory / filters /
    /// current_filter / accept_label / current_folder。
    async fn open_file(
        &self,
        handle: ObjectPath<'_>,
        _app_id: &str,
        parent_window: &str,
        title: &str,
        options: HashMap<String, Value<'_>>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> fdo::Result<(u32, HashMap<String, Value<'_>>)> {
        let kind_seed = PickerKind::OpenFile {
            multiple: false,
            directory: false,
        };
        self.begin_invocation(&handle, parent_window, title, &options, kind_seed, server)
            .await
    }

    /// 另存为：选目标目录并输入文件名。选项：current_name / current_folder /
    /// accept_label / choices。
    async fn save_file(
        &self,
        handle: ObjectPath<'_>,
        _app_id: &str,
        parent_window: &str,
        title: &str,
        options: HashMap<String, Value<'_>>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> fdo::Result<(u32, HashMap<String, Value<'_>>)> {
        let kind_seed = PickerKind::SaveFile { default_name: None };
        self.begin_invocation(&handle, parent_window, title, &options, kind_seed, server)
            .await
    }

    /// 批量保存：选目标目录，确认返回 `目录/每个名字` 的完整路径列表。
    /// 文件名列表（`files`）只读展示，窗口复用目录浏览形态。
    async fn save_files(
        &self,
        handle: ObjectPath<'_>,
        _app_id: &str,
        parent_window: &str,
        title: &str,
        options: HashMap<String, Value<'_>>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> fdo::Result<(u32, HashMap<String, Value<'_>>)> {
        let kind_seed = PickerKind::SaveFiles {
            default_names: Vec::new(),
        };
        self.begin_invocation(&handle, parent_window, title, &options, kind_seed, server)
            .await
    }
}

/// 成功结果载荷：`uris`（`as`）、`choices`（`a(ss)`，有选择项才带）
/// 与 `current_filter`（`(sa(us))`，调用方传过 filters 才带）。portal
/// 前端忽略未知响应键，新增键前向兼容。
fn response_results(payload: &ResolutionPayload) -> HashMap<String, Value<'static>> {
    // 必须从具体类型构造数组：`Array::from(Vec<Value>)` 的元素签名
    // 是 `v`，会产出 `av`；portal 协议要求 `uris` 为 `as`，签错了
    // 调用方拿不到结果。
    let uris: Vec<String> = payload
        .paths
        .iter()
        .filter_map(|path| path_to_file_uri(path))
        .collect();
    let mut results = HashMap::with_capacity(3);
    results.insert(
        "uris".to_string(),
        Value::new(zbus::zvariant::Array::from(uris)),
    );
    if !payload.choices.is_empty() {
        // (String, String) 实现了 Type（静态签名 "(ss)"）：从具体元组
        // 类型出发产出 `a(ss)`，而不是包 Value 产出 `av`。
        results.insert(
            "choices".to_string(),
            Value::new(zbus::zvariant::Array::from(payload.choices.clone())),
        );
    }
    if let Some(rule) = &payload.current_filter {
        results.insert(
            "current_filter".to_string(),
            Value::new(filter_rule_to_value(rule)),
        );
    }
    results
}

/// FilterRule → D-Bus `(sa(us))`。模式码沿用协议定义：0 = glob，
/// 1 = mime，与解析侧一致。模式数组从 `(u8, String)` 元组出发
/// （静态签名 "(us)"），避免包 Value 产出 `av`。
fn filter_rule_to_value(rule: &FilterRule) -> zbus::zvariant::Structure<'static> {
    let patterns: Vec<(u32, String)> = rule
        .patterns
        .iter()
        .map(|pattern| match pattern {
            FilePattern::Glob(glob) => (0u32, glob.clone()),
            FilePattern::Mime(mime) => (1u32, mime.clone()),
        })
        .collect();
    zbus::zvariant::Structure::from((rule.name.clone(), zbus::zvariant::Array::from(patterns)))
}

/// 路径 → `file://` URL。
pub(crate) fn path_to_file_uri(path: &std::path::Path) -> Option<String> {
    url::Url::from_file_path(path)
        .ok()
        .map(|url| url.to_string())
}

#[cfg(test)]
#[path = "dbus_file_chooser_bus_tests.rs"]
mod bus_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_parent_window_strings_are_parsed_by_protocol() {
        let wayland = Parent::Wayland("abc-123".to_owned());
        assert_eq!(parent_window_of("wayland:abc-123"), Some(wayland));
        for x11 in ["x11:3c00007", "x11:0x3c00007"] {
            assert_eq!(parent_window_of(x11), Some(Parent::X11(0x3c0_0007)));
        }
        for unusable in ["", "wayland:", "x11:", "x11:zz", "x11:0", "mir:1"] {
            assert_eq!(parent_window_of(unusable), None, "{unusable}");
        }
    }

    fn payload(
        paths: &[&str],
        choices: Vec<(String, String)>,
        current_filter: Option<FilterRule>,
    ) -> ResolutionPayload {
        ResolutionPayload {
            paths: paths.iter().map(std::path::PathBuf::from).collect(),
            choices,
            current_filter,
        }
    }

    #[test]
    fn uris_signature_is_string_array() {
        let results = response_results(&payload(&["/tmp/x.png"], Vec::new(), None));
        let Value::Array(array) = results.get("uris").unwrap() else {
            panic!("uris 必须是数组");
        };
        // 协议不变量：portal 前端按 `as` 解析 uris，签成 `av` 会导致
        // 调用方收不到任何结果。
        assert_eq!(array.signature().to_string(), "as");
    }

    #[test]
    fn uri_escapes_special_characters() {
        assert_eq!(
            path_to_file_uri(std::path::Path::new("/tmp/a b&c.png")).as_deref(),
            Some("file:///tmp/a%20b&c.png")
        );
        assert_eq!(
            path_to_file_uri(std::path::Path::new("/tmp/中文 目录")).as_deref(),
            Some("file:///tmp/%E4%B8%AD%E6%96%87%20%E7%9B%AE%E5%BD%95")
        );
    }

    #[test]
    fn relative_path_has_no_uri() {
        assert!(path_to_file_uri(std::path::Path::new("relative/x")).is_none());
    }

    #[test]
    fn response_results_carries_uris_key() {
        let results = response_results(&payload(&["/tmp/x.png"], Vec::new(), None));
        assert_eq!(results.len(), 1);
        let Value::Array(array) = results.get("uris").unwrap() else {
            panic!("uris 必须是数组");
        };
        assert_eq!(array.len(), 1);
    }

    #[test]
    fn choices_key_is_struct_array_with_id_and_value() {
        let results = response_results(&payload(
            &["/tmp/x.png"],
            vec![("fmt".to_string(), "docx".to_string())],
            None,
        ));
        let Value::Array(array) = results.get("choices").unwrap() else {
            panic!("choices 必须是数组");
        };
        // 协议不变量：choices 是 `a(ss)`（id, 选中值），签成 `av` 前端
        // 解析失败。
        assert_eq!(array.signature().to_string(), "a(ss)");
        assert_eq!(array.len(), 1);
    }

    #[test]
    fn current_filter_present_only_when_filters_were_given() {
        // 未传 filters：不带 current_filter 键。
        let without = response_results(&payload(&["/tmp/x"], Vec::new(), None));
        assert!(!without.contains_key("current_filter"));

        // 传了 filters：结构与传入规则一致 (sa(us))，模式码 0 = glob。
        let rule = FilterRule {
            name: "PNG 图片".to_string(),
            patterns: vec![FilePattern::Glob("*.png".to_string())],
        };
        let with = response_results(&payload(&["/tmp/x.png"], Vec::new(), Some(rule)));
        let Value::Structure(structure) = with.get("current_filter").unwrap() else {
            panic!("current_filter 必须是结构体");
        };
        assert_eq!(structure.signature().to_string(), "(sa(us))");
        assert_eq!(structure.fields().len(), 2);
    }
}
