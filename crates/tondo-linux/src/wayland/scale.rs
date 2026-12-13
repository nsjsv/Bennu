use tondo::{InputEvent, WindowId};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{
    self, WpFractionalScaleV1,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;

use super::window::Client;

/// 分数缩放的单位：协议里 1.25 倍报作 150。
const FRACTIONAL_DENOMINATOR: f64 = 120.0;

/// 合成器给的缩放接口（视口、分数缩放），整个程序绑一次，各窗口的面都用它们建自己的对象。
pub(crate) struct ScaleManagers {
    fractional: Option<(WpViewporter, WpFractionalScaleManagerV1)>,
}

impl ScaleManagers {
    pub(crate) fn bind(globals: &GlobalList, queue: &QueueHandle<Client>) -> Self {
        let viewporter = globals.bind::<WpViewporter, _, _>(queue, 1..=1, ()).ok();
        let manager = globals
            .bind::<WpFractionalScaleManagerV1, _, _>(queue, 1..=1, ())
            .ok();
        Self {
            fractional: viewporter.zip(manager),
        }
    }
}

/// 分数缩放对象报的是哪个面的：窗口的，还是窗口里哪块弹出面的。
#[derive(Clone, Copy)]
pub(crate) enum ScaleOf {
    Window(WindowId),
    Popup(WindowId, u64),
}

/// 一个窗口的逻辑尺寸和缩放。合成器支持分数缩放时按真实像素画、再由视口缩回逻辑尺寸，1.25 倍
/// 屏上的字和线才不会先按 2 倍画再被合成器缩小而发虚；不支持时退回整数倍。
pub(crate) struct Scaling {
    logical: (u32, u32),
    integer: i32,
    fractional: Option<FractionalScaling>,
}

struct FractionalScaling {
    viewporter: WpViewporter,
    manager: WpFractionalScaleManagerV1,
    viewport: WpViewport,
    scale: WpFractionalScaleV1,
    preferred: u32,
}

impl Drop for FractionalScaling {
    /// 窗口收掉时它的视口、缩放对象一起收：开关很多次窗口也不留下对象。
    fn drop(&mut self) {
        self.viewport.destroy();
        self.scale.destroy();
    }
}

impl Scaling {
    /// 窗口 `window` 的面，一开始按 `logical` 那么大。
    pub(crate) fn new(
        managers: &ScaleManagers,
        queue: &QueueHandle<Client>,
        surface: &WlSurface,
        window: WindowId,
        logical: (u32, u32),
    ) -> Self {
        let fractional =
            managers
                .fractional
                .as_ref()
                .map(|(viewporter, manager)| FractionalScaling {
                    viewport: viewporter.get_viewport(surface, queue, ()),
                    scale: manager.get_fractional_scale(surface, queue, ScaleOf::Window(window)),
                    viewporter: viewporter.clone(),
                    manager: manager.clone(),
                    preferred: FRACTIONAL_DENOMINATOR as u32,
                });
        Self {
            logical,
            integer: 1,
            fractional,
        }
    }

    pub(crate) fn factor(&self) -> f64 {
        match &self.fractional {
            Some(fractional) => f64::from(fractional.preferred) / FRACTIONAL_DENOMINATOR,
            None => f64::from(self.integer),
        }
    }

    /// 内容（窗口几何）的逻辑尺寸：合成器配置的就是它，不含外框。
    pub(crate) fn logical_size(&self) -> (u32, u32) {
        self.logical
    }

    pub(crate) fn set_logical_size(&mut self, size: (u32, u32)) {
        self.logical = size;
    }

    /// 只在没有分数缩放时才用整数倍：两种同时来时以分数的为准。
    pub(crate) fn set_integer(&mut self, factor: i32) {
        self.integer = factor.max(1);
    }

    /// 合成器说了该按多大的分数缩放画（120 分之几）。返回变没变。
    fn set_preferred(&mut self, scale: u32) -> bool {
        match &mut self.fractional {
            Some(fractional) if fractional.preferred != scale => {
                fractional.preferred = scale;
                true
            }
            _ => false,
        }
    }

    /// 逻辑长度换成物理像素（四舍五入：分数缩放下缓冲区要按「逻辑尺寸 × 缩放」取整）。
    pub(crate) fn to_physical(&self, logical: u32) -> u32 {
        (f64::from(logical) * self.factor()).round() as u32
    }

    /// 窗口以外的面（菜单、拖着走的图）按窗口的缩放画：分数缩放时给它一个视口，缩回 `logical`
    /// 那么大；否则按整数倍。返回的视口要和那块面活得一样久。
    pub(crate) fn scale_like_window(
        &self,
        surface: &WlSurface,
        queue: &QueueHandle<Client>,
        logical: (u32, u32),
    ) -> Option<WpViewport> {
        match &self.fractional {
            Some(fractional) => {
                let viewport = fractional.viewporter.get_viewport(surface, queue, ());
                surface.set_buffer_scale(1);
                viewport.set_destination(logical.0 as i32, logical.1 as i32);
                Some(viewport)
            }
            None => {
                surface.set_buffer_scale(self.integer);
                None
            }
        }
    }

    /// 告诉合成器表面的逻辑尺寸（含外框）怎么对上缓冲区。
    pub(crate) fn apply_to(&self, surface: &WlSurface, logical: (u32, u32)) {
        match &self.fractional {
            Some(fractional) => {
                surface.set_buffer_scale(1);
                fractional
                    .viewport
                    .set_destination(logical.0 as i32, logical.1 as i32);
            }
            None => surface.set_buffer_scale(self.integer),
        }
    }

    /// 让合成器告诉窗口 `window` 的弹出面 `id` 该按多大缩放画（菜单弹到缩放不同的屏上），以
    /// [`InputEvent::PopupScaled`] 交给应用。没有分数缩放时没有：弹出面跟着窗口。
    pub(crate) fn watch_popup_scale(
        &self,
        surface: &WlSurface,
        queue: &QueueHandle<Client>,
        window: WindowId,
        id: u64,
    ) -> Option<WpFractionalScaleV1> {
        let fractional = self.fractional.as_ref()?;
        Some(
            fractional
                .manager
                .get_fractional_scale(surface, queue, ScaleOf::Popup(window, id)),
        )
    }
}

impl Dispatch<WpFractionalScaleV1, ScaleOf> for Client {
    fn event(
        client: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        of: &ScaleOf,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let wp_fractional_scale_v1::Event::PreferredScale { scale } = event else {
            return;
        };
        match *of {
            ScaleOf::Window(window) => {
                let Some(index) = client.index_of(window) else {
                    return;
                };
                if client.windows[index].scaling.set_preferred(scale) {
                    client.resized(index);
                    client.after_event();
                }
            }
            ScaleOf::Popup(window, id) => {
                let scale = f64::from(scale) / FRACTIONAL_DENOMINATOR;
                client.dispatch_input(window, InputEvent::PopupScaled { id, scale });
                client.after_event();
            }
        }
    }
}

wayland_client::delegate_noop!(Client: ignore WpViewporter);
wayland_client::delegate_noop!(Client: ignore WpViewport);
wayland_client::delegate_noop!(Client: ignore WpFractionalScaleManagerV1);
