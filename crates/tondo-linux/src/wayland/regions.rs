//! 交给合成器的几块区域：不透明的部分（它就不必画窗口后面的东西）、接输入的部分（外框外圈的
//! 阴影点了穿过去）、要它把后面模糊掉的部分（ext-background-effect）。

use smithay_client_toolkit::compositor::{CompositorState, Region};
use tondo::{rounded_region, Backdrop, Rect};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1::{
    self, Capability, ExtBackgroundEffectManagerV1,
};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1;

use super::window::Client;

/// 表面上哪一块是内容（窗口的内容、菜单本身），哪一块接输入（逻辑像素）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SurfaceGeometry {
    pub(crate) surface: (i32, i32),
    pub(crate) content: Rect,
    /// 内容的圆角半径；0 = 直角。
    pub(crate) radius: f32,
    /// 空的时候整块都不接，点了穿过去。
    pub(crate) input: Rect,
}

impl SurfaceGeometry {
    fn surface_rect(self) -> Rect {
        Rect::new(0, 0, self.surface.0, self.surface.1)
    }
}

/// 合成器的模糊接口（ext-background-effect），整个程序绑一次。
#[derive(Clone)]
pub(crate) struct BackgroundEffects {
    manager: ExtBackgroundEffectManagerV1,
    blurred: BlurredPart,
}

/// 报哪一块要模糊。
#[derive(Clone, Copy)]
enum BlurredPart {
    /// 照协议说的：内容去掉四个圆角。
    Content,
    /// 整个表面，连着外框，合成器自己裁到窗口几何。
    ///
    /// 有 `kde_output_order_v1` 的合成器（到 6.8.4 都是）把这块区域当成从窗口几何的左上角算，不是从表面
    /// 算，照协议报会往右下歪出一圈外框那么宽，左边、上边一条糊不到。整个表面不管从哪边算，裁完都正好盖住
    /// 内容，它改对以后也不用跟着改；代价是四个圆角外面那一点也糊了，在阴影底下。
    Surface,
}

pub(crate) fn bind_effects(
    globals: &GlobalList,
    queue: &QueueHandle<Client>,
) -> Option<BackgroundEffects> {
    let manager = globals.bind(queue, 1..=1, ()).ok()?;
    let offset_by_frame = globals.contents().with_list(|list| {
        list.iter()
            .any(|global| global.interface == "kde_output_order_v1")
    });
    let blurred = match offset_by_frame {
        true => BlurredPart::Surface,
        false => BlurredPart::Content,
    };
    Some(BackgroundEffects { manager, blurred })
}

pub(crate) struct SurfaceRegions {
    effect: Option<(ExtBackgroundEffectSurfaceV1, BlurredPart)>,
    applied: Option<(Backdrop, SurfaceGeometry)>,
}

impl Drop for SurfaceRegions {
    fn drop(&mut self) {
        if let Some((effect, _)) = &self.effect {
            effect.destroy();
        }
    }
}

impl SurfaceRegions {
    pub(crate) fn new(
        effects: Option<&BackgroundEffects>,
        queue: &QueueHandle<Client>,
        surface: &WlSurface,
    ) -> Self {
        Self {
            effect: effects.map(|effects| {
                let effect = effects.manager.get_background_effect(surface, queue, ());
                (effect, effects.blurred)
            }),
            applied: None,
        }
    }

    /// 按底和几何设三块区域，都随下一次提交画面生效，返回变没变。
    pub(crate) fn apply(
        &mut self,
        backdrop: Backdrop,
        geometry: SurfaceGeometry,
        surface: &WlSurface,
        compositor: &CompositorState,
    ) -> bool {
        if self.applied == Some((backdrop, geometry)) {
            return false;
        }
        self.applied = Some((backdrop, geometry));
        let region_of = |parts: &[Rect]| {
            let region = Region::new(compositor).ok()?;
            for part in parts {
                region.add(part.x, part.y, part.width, part.height);
            }
            Some(region)
        };
        let content = rounded_region(geometry.content, geometry.radius);
        let opaque = (backdrop == Backdrop::Opaque)
            .then(|| region_of(&content))
            .flatten();
        surface.set_opaque_region(opaque.as_ref().map(Region::wl_region));
        let input = region_of(&[geometry.input]);
        surface.set_input_region(input.as_ref().map(Region::wl_region));
        if let Some((effect, blurred)) = &self.effect {
            let blur = (backdrop == Backdrop::Blurred)
                .then(|| match blurred {
                    BlurredPart::Content => region_of(&content),
                    BlurredPart::Surface => region_of(&[geometry.surface_rect()]),
                })
                .flatten();
            effect.set_blur_region(blur.as_ref().map(Region::wl_region));
        }
        true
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 报整个表面时，合成器从表面算也好、从窗口几何算也好，裁到窗口几何以后都是整块内容。
    #[test]
    fn the_whole_surface_covers_the_content_whichever_origin_it_is_read_from() {
        for margin in [0, 28] {
            let content = Rect::new(margin, margin, 1180, 760);
            let geometry = SurfaceGeometry {
                surface: (1180 + 2 * margin, 760 + 2 * margin),
                content,
                radius: 20.0,
                input: content,
            };
            for origin in [(0, 0), (content.x, content.y)] {
                let read = geometry.surface_rect().translate(-origin.0, -origin.1);
                let window = content.translate(-content.x, -content.y);
                assert_eq!(read.intersect(window), window);
            }
        }
    }
}
