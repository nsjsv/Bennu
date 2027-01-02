//! 弹出面（菜单）：每块一个 xdg_popup，能超出窗口，合成器按锚点摆、放不下自己翻过去。
//!
//! - 照应用报的建、收：父面在子面前面；收的时候从后往前，子菜单总比它的菜单先收（协议要求）。
//! - 报的样子（锚点、大小）变了在原来那块上改（按着 Shift 时菜单里换了一行字，宽度就变了）：收掉重建要再抓
//!   一次输入，那时手上没有刚按下的那一下，有的合成器不给，菜单当场没了。
//! - 菜单都抓住输入（grab）：别的程序那里点一下合成器就收掉它们，键盘也归菜单。
//! - 合成器收掉的（`popup_done`）记下来，应用还在报的时候不再建，等应用自己收起。
//! - 按窗口的缩放画；四周画影子的那一圈不收指针，指针穿到窗口上（菜单外面按一下就收起）。
//! - 收起中的（还在淡出）整块都不收指针：刚点完一项接着点底下的东西，不会被它挡住。

use smithay_client_toolkit::delegate_xdg_popup;
use smithay_client_toolkit::shell::xdg::popup::{Popup as XdgPopup, PopupConfigure, PopupHandler};
use smithay_client_toolkit::shell::xdg::{XdgPositioner, XdgShell};
use tondo::{Backdrop, Damage, InputEvent, Popup, PopupSide, Rect, WindowId};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy, QueueHandle};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::xdg::shell::client::xdg_popup;
use wayland_protocols::xdg::shell::client::xdg_positioner::{
    Anchor, ConstraintAdjustment, Gravity,
};

use super::output::{Output, Presented};
use super::regions::{SurfaceGeometry, SurfaceRegions};
use super::window::Client;

/// 一个窗口开着的弹出面。
#[derive(Default)]
pub(crate) struct Popups {
    /// 建出来的，按建的先后（父面在前）。
    open: Vec<PopupSurface>,
    /// 合成器收掉、应用还在报的。
    dismissed: Vec<u64>,
}

struct PopupSurface {
    spec: Popup,
    /// 上次交给合成器的样子。
    placement: Placement,
    /// 挂在下面的面上，要先收。
    regions: SurfaceRegions,
    /// 画布和交画面的：显卡的面挂在下面的面上，要先收。
    output: Output,
    popup: XdgPopup,
    viewport: Option<WpViewport>,
    /// 合成器说它该按多大缩放画。
    scale_watch: Option<WpFractionalScaleV1>,
    configured: bool,
}

impl PopupSurface {
    /// 只有菜单本身那一块收指针，收起中的整块都不收；后面要不要模糊。
    fn regions_wanted(&self) -> (Backdrop, SurfaceGeometry) {
        let [x, y, width, height] = self.placement.body;
        let body = Rect::new(x, y, width, height);
        let geometry = SurfaceGeometry {
            surface: self.placement.size,
            content: body,
            radius: self.spec.radius / self.spec.scale as f32,
            input: match self.spec.closing {
                true => Rect::default(),
                false => body,
            },
        };
        // 菜单四周画影子的那一圈是透明的。
        let backdrop = match self.spec.blur_behind {
            true => Backdrop::Blurred,
            false => Backdrop::Translucent,
        };
        (backdrop, geometry)
    }
}

impl Drop for PopupSurface {
    /// 视口和缩放跟着面一起收掉，不然每开一次菜单都留下两个对象。
    fn drop(&mut self) {
        if let Some(viewport) = &self.viewport {
            viewport.destroy();
        }
        if let Some(watch) = &self.scale_watch {
            watch.destroy();
        }
    }
}

impl Popups {
    /// 都配置好了，画好的也都交出去了。
    pub(crate) fn all_handed_over(&self) -> bool {
        let mut open = self.open.iter();
        open.all(|popup| popup.configured && !popup.output.has_unsent())
    }

    /// 指针、键盘事件落在的表面是哪块弹出面。
    pub(crate) fn id_of(&self, surface: &WlSurface) -> Option<u64> {
        self.open
            .iter()
            .find(|open| open.popup.wl_surface() == surface)
            .map(|open| open.spec.id)
    }

    /// 收掉 `index` 和它后面的（后面的可能是它的子菜单）。
    fn close_from(&mut self, index: usize) {
        while self.open.len() > index {
            self.open.pop();
        }
    }

    /// 合成器还了 `buffer`。
    pub(crate) fn released(&mut self, buffer: &WlBuffer) {
        for open in &mut self.open {
            open.output.released(buffer);
        }
    }
}

impl Client {
    /// 照应用现在报的窗口 `index` 的弹出面建、收。排版在 [`tondo::Application::paint`] 里，所以在它
    /// 之后调。
    pub(crate) fn sync_popups(&mut self, index: usize) {
        let window = self.windows[index].id;
        let wanted = self.app.popups(window);
        let factor = self.windows[index].scaling.factor();
        let popups = &mut self.windows[index].popups;
        popups
            .dismissed
            .retain(|id| wanted.iter().any(|popup| popup.id == *id));
        let wanted: Vec<Popup> = wanted
            .into_iter()
            .filter(|popup| !popups.dismissed.contains(&popup.id))
            .collect();
        let placements = placements(&wanted, factor);
        // 太老的合成器不会在原地改，只能收掉重建。
        let movable = self.xdg_shell.xdg_wm_base().version() >= xdg_popup::REQ_REPOSITION_SINCE;
        let kept = popups
            .open
            .iter()
            .zip(&placements)
            .take_while(|(open, placement)| {
                open.placement == **placement || (movable && open.placement.id == placement.id)
            })
            .count();
        popups.close_from(kept);
        for (position, placement) in placements[..kept].iter().enumerate() {
            self.move_popup(index, position, *placement);
        }
        let popups = &mut self.windows[index].popups;
        for (open, spec) in popups.open.iter_mut().zip(&wanted) {
            if spec.size != open.spec.size {
                open.output.resize(spec.size.width, spec.size.height);
            }
            open.spec = spec.clone();
        }
        for (spec, placement) in wanted[kept..].iter().zip(&placements[kept..]) {
            if let Some(open) = self.create_popup(index, spec, *placement) {
                self.windows[index].popups.open.push(open);
            }
        }
    }

    /// 父面（`None` 是窗口）的缩放，和它的窗口几何在它自己面上的左上角：弹出面的锚点、位置按
    /// 父面的窗口几何算，窗口是内容（外框以内），弹出面是菜单本身那一块。
    fn parent_frame(&self, index: usize, parent: Option<u64>) -> Option<(f64, (i32, i32))> {
        let top = &self.windows[index];
        match parent {
            None => Some((top.scaling.factor(), (0, 0))),
            Some(id) => {
                let parent = top.popups.open.iter().find(|open| open.spec.id == id)?;
                Some((parent.spec.scale, (parent.spec.body.x, parent.spec.body.y)))
            }
        }
    }

    /// 窗口 `index` 开着的第 `position` 块弹出面的样子变了的话改成 `placement`。新的样子等合成器摆好（下一次
    /// 配置）再和画面一起交：抢先交的话，有的合成器把菜单挪偏。
    fn move_popup(&mut self, index: usize, position: usize, placement: Placement) {
        let open = &mut self.windows[index].popups.open[position];
        if open.placement == placement {
            return;
        }
        open.placement = placement;
        open.configured = false;
        // 应用只看摆好后的位置，不用分清是第几次改的。
        const TOKEN: u32 = 0;
        open.popup
            .reposition(&placement.positioner(&self.xdg_shell), TOKEN);
        if let Some(viewport) = &open.viewport {
            viewport.set_destination(placement.size.0, placement.size.1);
        }
    }

    fn create_popup(
        &mut self,
        index: usize,
        spec: &Popup,
        placement: Placement,
    ) -> Option<PopupSurface> {
        let top = &self.windows[index];
        let parent = match spec.parent {
            None => top.xdg_surface().clone(),
            Some(id) => {
                let parent = top.popups.open.iter().find(|open| open.spec.id == id)?;
                parent.popup.xdg_surface().clone()
            }
        };
        let surface = self.compositor.create_surface(&self.queue);
        let popup = XdgPopup::from_surface(
            Some(&parent),
            &placement.positioner(&self.xdg_shell),
            &self.queue,
            surface,
            &self.xdg_shell,
        )
        .ok()?;
        let regions = SurfaceRegions::new(self.effects.as_ref(), &self.queue, popup.wl_surface());
        let size = (placement.size.0 as u32, placement.size.1 as u32);
        let viewport = top
            .scaling
            .scale_like_window(popup.wl_surface(), &self.queue, size);
        let scale_watch =
            top.scaling
                .watch_popup_scale(popup.wl_surface(), &self.queue, top.id, spec.id);
        // 抓住输入要在第一次提交以前；用刚才打开菜单的那一下（按下、按键）的序号。
        if let Some(seat) = self.seats.seats().next() {
            popup.xdg_popup().grab(&seat, self.press_serial);
        }
        popup.wl_surface().commit();
        // 和窗口用同一种画法。
        let wanted = self.windows[index].output.context().cloned();
        let mut output = self.output_for(wanted, popup.wl_surface());
        output.resize(spec.size.width, spec.size.height);
        Some(PopupSurface {
            spec: spec.clone(),
            placement,
            regions,
            output,
            popup,
            viewport,
            scale_watch,
            configured: false,
        })
    }

    /// 窗口 `index` 换了画法：开着的弹出面跟着换上新的画布（应用看到新画布会整面画）。
    pub(crate) fn switch_popups(&mut self, index: usize) {
        let wanted = self.windows[index].output.context().cloned();
        for position in 0..self.windows[index].popups.open.len() {
            let open = &self.windows[index].popups.open[position];
            let (surface, size) = (open.popup.wl_surface().clone(), open.spec.size);
            let mut output = self.output_for(wanted.clone(), &surface);
            output.resize(size.width, size.height);
            self.windows[index].popups.open[position].output = output;
        }
    }

    /// 画窗口 `index` 配置好的弹出面，变了的交给合成器（还没提交），返回交了的。
    pub(crate) fn present_popups(&mut self, index: usize) -> Vec<Presented> {
        let mut presented = Vec::new();
        let mut broken = None;
        let top = &mut self.windows[index];
        let window = top.id;
        for open in top.popups.open.iter_mut().filter(|open| open.configured) {
            match open.output.begin(None, &self.shared_images) {
                Ok(true) => {}
                Ok(false) => {
                    top.woken = true;
                    continue;
                }
                Err(error) => {
                    broken = Some(error);
                    continue;
                }
            }
            let popup = open.spec.id;
            let damage = open.output.paint(None, |target| {
                let mut damage = Damage::default();
                self.app.paint_popup(window, popup, target, &mut damage);
                damage
            });
            let surface = open.popup.wl_surface().clone();
            let (backdrop, geometry) = open.regions_wanted();
            let regions = &mut open.regions;
            if regions.apply(backdrop, geometry, &surface, &self.compositor) {
                open.output.invalidate();
            }
            if damage.is_empty() && !open.output.has_unsent() {
                continue;
            }
            match open.output.present(&damage, &surface, backdrop, None) {
                Ok(frame) => presented.extend(frame),
                Err(error) => broken = Some(error),
            }
        }
        if let Some(broken) = broken {
            self.gpu_broke(index, broken);
        }
        presented
    }

    /// 这块弹出面是哪个窗口的第几块。
    fn find_popup(&self, popup: &XdgPopup) -> Option<(usize, usize, WindowId)> {
        self.windows.iter().enumerate().find_map(|(index, top)| {
            top.popups
                .open
                .iter()
                .position(|open| open.popup.wl_surface() == popup.wl_surface())
                .map(|position| (index, position, top.id))
        })
    }
}

/// 合成器看到的一块弹出面（逻辑像素）。缩放变了它不变，只是换缓冲区重画。
#[derive(Clone, Copy, PartialEq)]
struct Placement {
    id: u64,
    parent: Option<u64>,
    side: PopupSide,
    /// 锚点，从父面的窗口几何左上角算：窗口是内容（外框以内），弹出面是菜单本身那一块。
    anchor: [i32; 4],
    offset: (i32, i32),
    /// 整块面。
    size: (i32, i32),
    /// 菜单本身在面上的那一块（窗口几何）。
    body: [i32; 4],
}

impl Placement {
    /// 请合成器照这个样子摆：放不下的翻到另一边、往里挪。
    fn positioner(&self, shell: &XdgShell) -> XdgPositioner {
        let positioner = XdgPositioner::new(shell).expect("绑上了 xdg_wm_base 才有窗口");
        let [_, _, width, height] = self.body;
        positioner.set_size(width.max(1), height.max(1));
        let [x, y, width, height] = self.anchor;
        positioner.set_anchor_rect(x, y, width.max(1), height.max(1));
        let (edge, adjust) = match self.side {
            PopupSide::Below => (
                Anchor::BottomLeft,
                ConstraintAdjustment::FlipY
                    | ConstraintAdjustment::SlideX
                    | ConstraintAdjustment::SlideY,
            ),
            PopupSide::Beside => (
                Anchor::TopRight,
                ConstraintAdjustment::FlipX
                    | ConstraintAdjustment::SlideY
                    | ConstraintAdjustment::SlideX,
            ),
        };
        positioner.set_anchor(edge);
        positioner.set_gravity(Gravity::BottomRight);
        positioner.set_constraint_adjustment(adjust);
        positioner.set_offset(self.offset.0, self.offset.1);
        positioner
    }

}

/// 每块弹出面在合成器看来的样子：锚点、错开按父面的缩放换算，大小按自己的。
fn placements(wanted: &[Popup], window_scale: f64) -> Vec<Placement> {
    wanted
        .iter()
        .map(|spec| {
            let parent = spec
                .parent
                .and_then(|id| wanted.iter().find(|popup| popup.id == id));
            let (parent_scale, origin) = parent.map_or((window_scale, (0, 0)), |parent| {
                (parent.scale, (parent.body.x, parent.body.y))
            });
            let in_parent = |value: i32| (f64::from(value) / parent_scale).round() as i32;
            let logical = |value: i32| (f64::from(value) / spec.scale).round() as i32;
            let anchor = spec.anchor.translate(-origin.0, -origin.1);
            let body = spec.body;
            Placement {
                id: spec.id,
                parent: spec.parent,
                side: spec.side,
                anchor: [anchor.x, anchor.y, anchor.width, anchor.height].map(in_parent),
                offset: (in_parent(spec.offset.0), in_parent(spec.offset.1)),
                size: (
                    logical(spec.size.width as i32),
                    logical(spec.size.height as i32),
                ),
                body: [body.x, body.y, body.width, body.height].map(logical),
            }
        })
        .collect()
}

impl PopupHandler for Client {
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        popup: &XdgPopup,
        configure: PopupConfigure,
    ) {
        let Some((index, position, window)) = self.find_popup(popup) else {
            return;
        };
        let open = &mut self.windows[index].popups.open[position];
        open.configured = true;
        // 只挪了地方、画面没变的也要交一次：合成器等到提交才照新位置摆。
        open.output.invalidate();
        // 哪一块是菜单本身要和画面一起交：在还没有画面的第一次提交里说的，有的合成器不记，菜单偏出影子那一圈。
        let [x, y, width, height] = open.placement.body;
        open.popup
            .xdg_surface()
            .set_window_geometry(x, y, width, height);
        let spec = open.spec.clone();
        let Some((parent_scale, origin)) = self.parent_frame(index, spec.parent) else {
            return;
        };
        let physical = |value: i32| (f64::from(value) * parent_scale).round() as i32;
        self.dispatch_input(
            window,
            InputEvent::PopupPlaced {
                id: spec.id,
                x: origin.0 + physical(configure.position.0),
                y: origin.1 + physical(configure.position.1),
            },
        );
        // 新的一块要整面画：不等应用说要不要帧。
        self.windows[index].woken = true;
    }

    fn done(&mut self, _: &Connection, _: &QueueHandle<Self>, popup: &XdgPopup) {
        let Some((index, position, window)) = self.find_popup(popup) else {
            return;
        };
        let popups = &mut self.windows[index].popups;
        let id = popups.open[position].spec.id;
        // 合成器收掉一块，它上面的子菜单也一起没了。
        for open in &popups.open[position..] {
            popups.dismissed.push(open.spec.id);
        }
        popups.close_from(position);
        self.dispatch_input(window, InputEvent::PopupClosed(id));
    }
}

delegate_xdg_popup!(Client);
