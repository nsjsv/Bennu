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

impl SurfaceGeometry {
    /// 内容去掉四个圆角的那块：横竖两条拼起来。
    fn content_rects(self) -> Vec<[i32; 4]> {
        let (margin, corner) = (self.margin as i32, self.corner as i32);
        let (width, height) = (self.content.0 as i32, self.content.1 as i32);
        vec![
            [margin, margin + corner, width, height - 2 * corner],
            [margin + corner, margin, width - 2 * corner, height],
        ]
    }

    fn surface_rect(self) -> [i32; 4] {
        let [width, height] =
            [self.content.0, self.content.1].map(|length| (length + 2 * self.margin) as i32);
        [0, 0, width, height]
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
        let region_of = |rects: Vec<[i32; 4]>| {
            let region = Region::new(compositor).ok()?;
            for [x, y, width, height] in rects {
                region.add(x, y, width, height);
            }
            Some(region)
        };
        let opaque = (backdrop == Backdrop::Opaque)
            .then(|| region_of(geometry.content_rects()))
            .flatten();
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
        if let Some((effect, blurred)) = &self.effect {
            let blur = (backdrop == Backdrop::Blurred)
                .then(|| {
                    region_of(match blurred {
                        BlurredPart::Content => geometry.content_rects(),
                        BlurredPart::Surface => vec![geometry.surface_rect()],
                    })
                })
                .flatten();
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 报整个表面时，合成器从表面算也好、从窗口几何算也好，裁到窗口几何以后都是整块内容。
    #[test]
    fn the_whole_surface_covers_the_content_whichever_origin_it_is_read_from() {
        for margin in [0, 28] {
            let geometry = SurfaceGeometry {
                margin,
                content: (1180, 760),
                corner: 20,
                input_reach: 8,
            };
            let [x, y, width, height] = geometry.surface_rect();
            for origin in [0, margin as i32] {
                let (left, top) = ((x - origin).max(0), (y - origin).max(0));
                let right = (x - origin + width).min(1180);
                let bottom = (y - origin + height).min(760);
                assert_eq!([left, top, right, bottom], [0, 0, 1180, 760]);
            }
        }
    }
}
