//! 交给合成器的几块区域：不透明的部分（它就不必画窗口后面的东西）、接输入的部分（外框外圈的
//! 阴影点了穿过去）、要它把后面模糊掉的部分（ext-background-effect）。

use smithay_client_toolkit::compositor::{CompositorState, Region};
use tondo::Backdrop;
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1::{
    self, Capability, ExtBackgroundEffectManagerV1,
};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1;

use super::window::Client;

/// 表面上内容在哪（逻辑像素）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SurfaceGeometry {
    /// 内容外面的外框宽度；0 = 不画外框，内容贴满表面。
    pub(crate) margin: u32,
    pub(crate) content: (u32, u32),
    /// 圆角让开的那一块边长；0 = 直角。
    pub(crate) corner: u32,
    /// 内容外面多宽一圈接输入（拖着改大小）。
    pub(crate) input_reach: u32,
}

/// 合成器的模糊接口（ext-background-effect），整个程序绑一次。
pub(crate) fn bind_effects(
    globals: &GlobalList,
    queue: &QueueHandle<Client>,
) -> Option<ExtBackgroundEffectManagerV1> {
    globals.bind(queue, 1..=1, ()).ok()
}

pub(crate) struct SurfaceRegions {
    effect: Option<ExtBackgroundEffectSurfaceV1>,
    applied: Option<(Backdrop, SurfaceGeometry)>,
}

impl Drop for SurfaceRegions {
    fn drop(&mut self) {
        if let Some(effect) = &self.effect {
            effect.destroy();
        }
    }
}

impl SurfaceRegions {
    pub(crate) fn new(
        effects: Option<&ExtBackgroundEffectManagerV1>,
        queue: &QueueHandle<Client>,
        surface: &WlSurface,
    ) -> Self {
        Self {
            effect: effects.map(|manager| manager.get_background_effect(surface, queue, ())),
            applied: None,
        }
    }

    /// 按窗口底和几何设三块区域，都随下一次提交画面生效。和上次一样就不发。
    pub(crate) fn apply(
        &mut self,
        backdrop: Backdrop,
        geometry: SurfaceGeometry,
        surface: &WlSurface,
        compositor: &CompositorState,
    ) {
        if self.applied == Some((backdrop, geometry)) {
            return;
        }
        self.applied = Some((backdrop, geometry));
        // 内容去掉四个圆角的那块：横竖两条拼起来。
        let content = || {
            let region = Region::new(compositor).ok()?;
            let (margin, corner) = (geometry.margin as i32, geometry.corner as i32);
            let (width, height) = (geometry.content.0 as i32, geometry.content.1 as i32);
            region.add(margin, margin + corner, width, height - 2 * corner);
            region.add(margin + corner, margin, width - 2 * corner, height);
            Some(region)
        };
        let opaque = (backdrop == Backdrop::Opaque).then(content).flatten();
        surface.set_opaque_region(opaque.as_ref().map(Region::wl_region));
        let input = (geometry.margin > 0)
            .then(|| {
                let region = Region::new(compositor).ok()?;
                let reach = geometry.input_reach.min(geometry.margin) as i32;
                let start = geometry.margin as i32 - reach;
                region.add(
                    start,
                    start,
                    geometry.content.0 as i32 + 2 * reach,
                    geometry.content.1 as i32 + 2 * reach,
                );
                Some(region)
            })
            .flatten();
        surface.set_input_region(input.as_ref().map(Region::wl_region));
        if let Some(effect) = &self.effect {
            let blur = (backdrop == Backdrop::Blurred).then(content).flatten();
            effect.set_blur_region(blur.as_ref().map(Region::wl_region));
        }
    }
}

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for Client {
    fn event(
        client: &mut Self,
        _: &ExtBackgroundEffectManagerV1,
        event: ext_background_effect_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_background_effect_manager_v1::Event::Capabilities { flags } = event {
            let can_blur = matches!(flags, WEnum::Value(can) if can.contains(Capability::Blur));
            client.blur_changed(can_blur);
        }
    }
}

wayland_client::delegate_noop!(Client: ignore ExtBackgroundEffectSurfaceV1);
