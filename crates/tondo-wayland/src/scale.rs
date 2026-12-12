use tondo::InputEvent;
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{
    self, WpFractionalScaleV1,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;

use crate::window::WindowState;

/// 分数缩放的单位：协议里 1.25 倍报作 150。
const FRACTIONAL_DENOMINATOR: f64 = 120.0;

/// 窗口的逻辑尺寸和缩放。合成器支持分数缩放时按真实像素画、再由视口缩回逻辑尺寸，1.25 倍
/// 屏上的字和线才不会先按 2 倍画再被合成器缩小而发虚；不支持时退回整数倍。
pub(crate) struct Scaling {
    logical: (u32, u32),
    integer: i32,
    fractional: Option<FractionalScaling>,
}

struct FractionalScaling {
    manager: WpFractionalScaleManagerV1,
    viewporter: WpViewporter,
    viewport: WpViewport,
    _scale: WpFractionalScaleV1,
    preferred: u32,
}

impl Scaling {
    pub(crate) fn bind(
        globals: &GlobalList,
        queue: &QueueHandle<WindowState>,
        surface: &WlSurface,
    ) -> Self {
        let viewporter = globals.bind::<WpViewporter, _, _>(queue, 1..=1, ()).ok();
        let manager = globals
            .bind::<WpFractionalScaleManagerV1, _, _>(queue, 1..=1, ())
            .ok();
        let fractional = viewporter
            .zip(manager)
            .map(|(viewporter, manager)| FractionalScaling {
                viewport: viewporter.get_viewport(surface, queue, ()),
                _scale: manager.get_fractional_scale(surface, queue, ()),
                manager,
                viewporter,
                preferred: FRACTIONAL_DENOMINATOR as u32,
            });
        Self {
            logical: (1180, 760),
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

    /// 逻辑长度换成物理像素（四舍五入：分数缩放下缓冲区要按「逻辑尺寸 × 缩放」取整）。
    pub(crate) fn to_physical(&self, logical: u32) -> u32 {
        (f64::from(logical) * self.factor()).round() as u32
    }

    /// 窗口以外的面（菜单、拖着走的图）按窗口的缩放画：分数缩放时给它一个视口，缩回 `logical`
    /// 那么大；否则按整数倍。返回的视口要和那块面活得一样久。
    pub(crate) fn scale_like_window(
        &self,
        surface: &WlSurface,
        queue: &QueueHandle<WindowState>,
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
}

impl Scaling {
    /// 让合成器告诉弹出面 `id` 该按多大缩放画（菜单弹到缩放不同的屏上），以
    /// [`InputEvent::PopupScaled`] 交给应用。没有分数缩放时没有：弹出面跟着窗口。
    pub(crate) fn watch_popup_scale(
        &self,
        surface: &WlSurface,
        queue: &QueueHandle<WindowState>,
        id: u64,
    ) -> Option<WpFractionalScaleV1> {
        let fractional = self.fractional.as_ref()?;
        Some(fractional.manager.get_fractional_scale(surface, queue, id))
    }
}

impl Dispatch<WpFractionalScaleV1, u64> for WindowState {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            let scale = f64::from(scale) / FRACTIONAL_DENOMINATOR;
            state.dispatch_input(InputEvent::PopupScaled { id: *id, scale });
            state.after_input();
        }
    }
}

impl Dispatch<WpFractionalScaleV1, ()> for WindowState {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            if let Some(fractional) = &mut state.scaling.fractional {
                if fractional.preferred != scale {
                    fractional.preferred = scale;
                    state.resized();
                }
            }
        }
    }
}

wayland_client::delegate_noop!(WindowState: ignore WpViewporter);
wayland_client::delegate_noop!(WindowState: ignore WpViewport);
wayland_client::delegate_noop!(WindowState: ignore WpFractionalScaleManagerV1);
