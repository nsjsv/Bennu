//! 弹出面（菜单）：每块一个不归窗口管理器管的窗口（override-redirect），自己按屏幕摆：往下弹的放不下翻到
//! 上面，往旁边弹的放不下翻到左边，再往里挪到屏幕里。
//!
//! - 照应用报的建、收；报的样子（锚点、大小）变了在原来那个 X 窗口上改：抓着输入的是它，销毁了抓也没了。
//! - 开着菜单时抓住指针和键盘：别的程序那里按一下收起菜单，按键归菜单。
//! - 有混合器时整块面（带阴影那圈）都建出来，透明的地方透出后面；没有混合器时只建菜单本身那一块，阴影
//!   画出来会是黑的。

use tondo::{Damage, InputEvent, Popup, PopupSide, Rect, WindowId};
use x11rb::connection::Connection;
use x11rb::errors::ReplyOrIdError;
use x11rb::protocol::xproto::{
    AtomEnum, ButtonPressEvent, ConfigureWindowAux, ConnectionExt as _, CreateGCAux,
    CreateWindowAux, EventMask, Gcontext, GrabMode, PropMode, Window as XWindow, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;
use x11rb::xcb_ffi::XCBConnection;

use super::client::Client;
use super::frame::region_cardinals;
use super::output::{Drawable, Output};

/// 弹出面要收的事件。
fn events() -> EventMask {
    EventMask::EXPOSURE
        | EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::POINTER_MOTION
        | EventMask::ENTER_WINDOW
        | EventMask::LEAVE_WINDOW
        | EventMask::KEY_PRESS
        | EventMask::KEY_RELEASE
}

/// 一个窗口开着的弹出面。
#[derive(Default)]
pub(crate) struct Popups {
    /// 建出来的，按建的先后（父面在前）。
    open: Vec<PopupWindow>,
    /// 收起来了（在外面按了）、应用还在报的。
    dismissed: Vec<u64>,
    /// 抓着指针和键盘。
    grabbed: bool,
}

struct PopupWindow {
    spec: Popup,
    xid: XWindow,
    gc: Gcontext,
    output: Output,
    spot: Spot,
    exposed: bool,
    /// 告诉过混合器要模糊后面的哪一块。
    blurred: Option<(Rect, f32)>,
}

/// 弹出面摆在屏幕上的哪。
struct Spot {
    /// X 窗口占的那块。
    area: Rect,
    /// 面上哪一点对着 X 窗口的左上角：整块面建出来时是 (0, 0)，只建菜单那块时是菜单在面上的位置。
    origin: (i32, i32),
    /// 面的左上角（子菜单按它摆）。
    surface: (i32, i32),
    /// 菜单本身从父面的左上角算在哪。
    in_parent: (i32, i32),
}

impl PopupWindow {
    /// 应用报的这一块是不是还是建出来的那一块（缩放在 X11 下跟着窗口，不算）。
    fn same_as(&self, spec: &Popup) -> bool {
        let old = &self.spec;
        (
            old.id, old.parent, old.side, old.anchor, old.offset, old.size, old.body,
        ) == (
            spec.id,
            spec.parent,
            spec.side,
            spec.anchor,
            spec.offset,
            spec.size,
            spec.body,
        )
    }
}

impl Popups {
    pub(crate) fn id_of(&self, xid: XWindow) -> Option<u64> {
        self.open
            .iter()
            .find(|open| open.xid == xid)
            .map(|open| open.spec.id)
    }

    /// 弹出面 `id` 上哪一点对着它的 X 窗口的左上角。
    pub(crate) fn origin(&self, id: u64) -> Option<(i32, i32)> {
        self.open
            .iter()
            .find(|open| open.spec.id == id)
            .map(|open| open.spot.origin)
    }

    pub(crate) fn expose(&mut self, id: u64) {
        if let Some(open) = self.open.iter_mut().find(|open| open.spec.id == id) {
            open.exposed = true;
        }
    }

    pub(crate) fn windows(&self) -> impl Iterator<Item = XWindow> + '_ {
        self.open.iter().map(|open| open.xid)
    }

    /// 收掉 `index` 和它后面的（后面的可能是它的子菜单），从后往前。
    fn close_from(&mut self, conn: &XCBConnection, index: usize) {
        while self.open.len() > index {
            let open = self.open.pop().expect("刚看过还有");
            open.output.destroy(conn);
            let _ = conn.free_gc(open.gc);
            let _ = conn.destroy_window(open.xid);
        }
    }

    pub(crate) fn destroy(mut self, conn: &XCBConnection) {
        self.close_from(conn, 0);
    }
}

impl Client {
    /// 照应用现在报的窗口 `index` 的弹出面建、收（排版在画里，所以在画之后调），开着时抓住指针和键盘。
    pub(crate) fn sync_popups(&mut self, index: usize) -> Result<(), ReplyOrIdError> {
        let window = self.windows[index].id;
        let wanted = self.app.popups(window);
        let popups = &mut self.windows[index].popups;
        popups
            .dismissed
            .retain(|id| wanted.iter().any(|popup| popup.id == *id));
        let wanted: Vec<Popup> = wanted
            .into_iter()
            .filter(|popup| !popups.dismissed.contains(&popup.id))
            .collect();
        let kept = popups
            .open
            .iter()
            .zip(&wanted)
            .take_while(|(open, spec)| open.spec.id == spec.id)
            .count();
        popups.close_from(&self.conn, kept);
        for (position, spec) in wanted[..kept].iter().enumerate() {
            if !self.windows[index].popups.open[position].same_as(spec) {
                self.move_popup(index, position, spec)?;
            }
            self.windows[index].popups.open[position].spec = spec.clone();
            self.announce_popup_blur(index, position)?;
        }
        for spec in &wanted[kept..] {
            let open = self.create_popup(index, spec)?;
            let popups = &mut self.windows[index].popups.open;
            popups.push(open);
            let position = popups.len() - 1;
            self.announce_popup_blur(index, position)?;
        }
        self.sync_grab(index)
    }

    /// 有弹出面就抓住指针和键盘（我们自己的窗口照样收到它们上面的事件），都收了放开。
    fn sync_grab(&mut self, index: usize) -> Result<(), ReplyOrIdError> {
        let popups = &mut self.windows[index].popups;
        match (popups.open.first(), popups.grabbed) {
            (Some(first), false) => {
                let mask = EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::POINTER_MOTION
                    | EventMask::ENTER_WINDOW
                    | EventMask::LEAVE_WINDOW;
                let time = self.last_time;
                drop(self.conn.grab_pointer(
                    true,
                    first.xid,
                    mask,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                    x11rb::NONE,
                    x11rb::NONE,
                    time,
                )?);
                drop(self.conn.grab_keyboard(
                    true,
                    first.xid,
                    time,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )?);
                popups.grabbed = true;
            }
            (None, true) => {
                self.conn.ungrab_pointer(x11rb::CURRENT_TIME)?;
                self.conn.ungrab_keyboard(x11rb::CURRENT_TIME)?;
                popups.grabbed = false;
            }
            _ => {}
        }
        Ok(())
    }

    /// 父面（`None` 是窗口内容）的左上角在屏幕上的哪。
    fn parent_on_screen(
        &self,
        index: usize,
        parent: Option<u64>,
    ) -> Result<(i32, i32), ReplyOrIdError> {
        let top = &self.windows[index];
        if let Some(parent) =
            parent.and_then(|id| top.popups.open.iter().find(|open| open.spec.id == id))
        {
            return Ok(parent.spot.surface);
        }
        // 弹出面的锚点按内容算，内容在外框里面。
        let margin = top.frame.margin;
        let reply = self
            .conn
            .translate_coordinates(top.xid, self.root, 0, 0)?
            .reply()?;
        Ok((
            i32::from(reply.dst_x) + margin,
            i32::from(reply.dst_y) + margin,
        ))
    }

    /// 弹出面 `spec` 现在该摆在哪。
    fn popup_spot(&self, index: usize, spec: &Popup) -> Result<Spot, ReplyOrIdError> {
        let parent = self.parent_on_screen(index, spec.parent)?;
        let root = &self.conn.setup().roots[self.screen];
        let screen = Rect::new(
            0,
            0,
            i32::from(root.width_in_pixels),
            i32::from(root.height_in_pixels),
        );
        let anchor = spec.anchor.translate(parent.0, parent.1);
        let body = place(spec, anchor, screen);
        let surface = (body.0 - spec.body.x, body.1 - spec.body.y);
        let (area, origin) = match self.composited {
            true => {
                let (width, height) = (spec.size.width as i32, spec.size.height as i32);
                (Rect::new(surface.0, surface.1, width, height), (0, 0))
            }
            false => (
                Rect::new(body.0, body.1, spec.body.width, spec.body.height),
                (spec.body.x, spec.body.y),
            ),
        };
        Ok(Spot {
            area,
            origin,
            surface,
            in_parent: (body.0 - parent.0, body.1 - parent.1),
        })
    }

    /// 窗口 `index` 开着的第 `position` 块弹出面挪到 `spec` 说的地方、改成那么大，整面重画。
    fn move_popup(
        &mut self,
        index: usize,
        position: usize,
        spec: &Popup,
    ) -> Result<(), ReplyOrIdError> {
        let spot = self.popup_spot(index, spec)?;
        let area = spot.area;
        let (window, in_parent) = (self.windows[index].id, spot.in_parent);
        let open = &mut self.windows[index].popups.open[position];
        self.conn.configure_window(
            open.xid,
            &ConfigureWindowAux::new()
                .x(area.x)
                .y(area.y)
                .width(area.width.max(1) as u32)
                .height(area.height.max(1) as u32),
        )?;
        open.spot = spot;
        open.exposed = true;
        self.popup_placed(window, spec.id, in_parent);
        Ok(())
    }

    /// 请混合器模糊菜单后面，或者不用了。
    fn announce_popup_blur(&mut self, index: usize, position: usize) -> Result<(), ReplyOrIdError> {
        let open = &mut self.windows[index].popups.open[position];
        let (spec, (left, top)) = (&open.spec, open.spot.origin);
        let wanted = spec
            .blur_behind
            .then(|| (spec.body.translate(-left, -top), spec.radius));
        if open.blurred == wanted {
            return Ok(());
        }
        open.blurred = wanted;
        let property = self.atoms._KDE_NET_WM_BLUR_BEHIND_REGION;
        match wanted {
            Some((body, radius)) => self.conn.change_property32(
                PropMode::REPLACE,
                open.xid,
                property,
                AtomEnum::CARDINAL,
                &region_cardinals(body, radius),
            )?,
            None => self.conn.delete_property(open.xid, property)?,
        };
        Ok(())
    }

    fn popup_placed(&mut self, window: WindowId, id: u64, (x, y): (i32, i32)) {
        self.dispatch_input(window, InputEvent::PopupPlaced { id, x, y });
    }

    fn create_popup(&mut self, index: usize, spec: &Popup) -> Result<PopupWindow, ReplyOrIdError> {
        let spot = self.popup_spot(index, spec)?;
        let area = spot.area;
        let conn = &*self.conn;
        let xid = conn.generate_id()?;
        conn.create_window(
            self.visual.depth,
            xid,
            self.root,
            area.x as i16,
            area.y as i16,
            area.width.max(1) as u16,
            area.height.max(1) as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            self.visual.id,
            &CreateWindowAux::new()
                .background_pixmap(x11rb::NONE)
                .border_pixel(0)
                .colormap(self.visual.colormap)
                .override_redirect(1)
                .save_under(1)
                .event_mask(events()),
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            xid,
            self.atoms._NET_WM_WINDOW_TYPE,
            AtomEnum::ATOM,
            &[self.atoms._NET_WM_WINDOW_TYPE_POPUP_MENU],
        )?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, xid, &CreateGCAux::new().graphics_exposures(0))?;
        conn.map_window(xid)?;
        let window = self.windows[index].id;
        self.popup_placed(window, spec.id, spot.in_parent);
        // 和窗口用同一种画法。
        let wanted = self.windows[index].output.context().cloned();
        let mut output = self.output_for(wanted, xid);
        output.resize(spec.size.width, spec.size.height);
        Ok(PopupWindow {
            spec: spec.clone(),
            xid,
            gc,
            output,
            spot,
            exposed: true,
            blurred: None,
        })
    }

    /// 画窗口 `index` 的弹出面。返回头一块要等服务器回信的。
    pub(crate) fn present_popups(
        &mut self,
        index: usize,
    ) -> Result<Option<XWindow>, ReplyOrIdError> {
        let top = &mut self.windows[index];
        let window = top.id;
        let mut sent = Vec::new();
        for open in &mut top.popups.open {
            let (width, height) = (open.spec.size.width, open.spec.size.height);
            let bounds = open.output.bounds();
            if (bounds.width as u32, bounds.height as u32) != (width, height) {
                open.output.resize(width, height);
                open.exposed = true;
            }
            open.output.begin(&self.conn, self.shared_memory, None)?;
            if std::mem::take(&mut open.exposed) {
                open.output.expose();
            }
            let popup = open.spec.id;
            let damage = open.output.paint(None, |target| {
                let mut damage = Damage::default();
                self.app.paint_popup(window, popup, target, &mut damage);
                damage
            });
            let drawable = Drawable {
                xid: open.xid,
                gc: open.gc,
                size: (open.spot.area.width as u32, open.spot.area.height as u32),
                origin: open.spot.origin,
                // 四周画影子的那一圈是透明的。
                translucent: true,
            };
            let presented = open.output.present(&self.conn, &drawable, &damage, None)?;
            sent.push((open.xid, presented));
        }
        let mut waited = None;
        for (xid, sent) in sent {
            if self.sent(index, sent) {
                waited = waited.or(Some(xid));
            }
        }
        Ok(waited)
    }

    /// 窗口 `index` 换了画法：开着的弹出面跟着换上新的画布（应用看到新画布会整面画）。
    pub(crate) fn switch_popups(&mut self, index: usize) {
        let wanted = self.windows[index].output.context().cloned();
        for position in 0..self.windows[index].popups.open.len() {
            let open = &self.windows[index].popups.open[position];
            let (xid, size) = (open.xid, open.spec.size);
            let mut output = self.output_for(wanted.clone(), xid);
            output.resize(size.width, size.height);
            let open = &mut self.windows[index].popups.open[position];
            std::mem::replace(&mut open.output, output).destroy(&self.conn);
            open.exposed = true;
        }
    }

    /// 抓着指针时在我们所有窗口外面按了（按的事件交给抓着的那块弹出面，位置在它外面）：收起所有菜单。
    pub(crate) fn pressed_outside(&mut self, event: &ButtonPressEvent) -> bool {
        let Some(index) = self
            .windows
            .iter()
            .position(|top| top.popups.grabbed && top.popups.id_of(event.event).is_some())
        else {
            return false;
        };
        let top = &self.windows[index];
        let (x, y) = (f64::from(event.root_x) + 0.5, f64::from(event.root_y) + 0.5);
        let inside = top
            .popups
            .open
            .iter()
            .any(|open| open.spot.area.contains(x, y));
        if inside || self.locate_on_screen(event.root_x, event.root_y) {
            return false;
        }
        let window = top.id;
        let first = top.popups.open[0].spec.id;
        let popups = &mut self.windows[index].popups;
        let ids: Vec<u64> = popups.open.iter().map(|open| open.spec.id).collect();
        popups.dismissed.extend(ids);
        popups.close_from(&self.conn, 0);
        let _ = self.sync_grab(index);
        self.dispatch_input(window, InputEvent::PopupClosed(first));
        true
    }

    /// 屏幕上这一点在不在我们的哪个窗口里（指针抓着时，在自己的窗口上按的照样交给那个窗口）。
    fn locate_on_screen(&self, x: i16, y: i16) -> bool {
        self.windows.iter().any(|top| {
            let Ok(reply) = self
                .conn
                .translate_coordinates(self.root, top.xid, x, y)
                .map_err(drop)
                .and_then(|cookie| cookie.reply().map_err(drop))
            else {
                return false;
            };
            let (width, height) = top.size();
            (0..width as i32).contains(&i32::from(reply.dst_x))
                && (0..height as i32).contains(&i32::from(reply.dst_y))
        })
    }
}

/// 菜单本身（`spec.body`）的左上角放在屏幕上的哪：贴着锚点（屏幕坐标）放，放不下翻过去，再挪进屏幕。
fn place(spec: &Popup, anchor: Rect, screen: Rect) -> (i32, i32) {
    let (width, height) = (spec.body.width, spec.body.height);
    let slide = |value: i32, length: i32, low: i32, high: i32| value.min(high - length).max(low);
    match spec.side {
        PopupSide::Below => {
            let below = anchor.bottom() + spec.offset.1;
            let y = match below + height > screen.bottom() {
                true => anchor.y - spec.offset.1 - height,
                false => below,
            };
            let x = slide(anchor.x + spec.offset.0, width, screen.x, screen.right());
            (x, slide(y, height, screen.y, screen.bottom()))
        }
        PopupSide::Beside => {
            let beside = anchor.right() + spec.offset.0;
            let x = match beside + width > screen.right() {
                true => anchor.x - spec.offset.0 - width,
                false => beside,
            };
            let y = slide(anchor.y + spec.offset.1, height, screen.y, screen.bottom());
            (slide(x, width, screen.x, screen.right()), y)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tondo::Size;

    fn menu(side: PopupSide, anchor: Rect) -> Popup {
        Popup {
            id: 1,
            parent: None,
            anchor,
            side,
            offset: (0, 6),
            size: Size {
                width: 220,
                height: 320,
            },
            body: Rect::new(10, 10, 200, 300),
            radius: 12.0,
            scale: 1.0,
            closing: false,
            blur_behind: false,
        }
    }

    const SCREEN: Rect = Rect::new(0, 0, 1920, 1080);

    #[test]
    fn a_menu_drops_below_its_anchor_and_flips_above_when_there_is_no_room() {
        let below = menu(PopupSide::Below, Rect::new(100, 100, 80, 30));
        assert_eq!(place(&below, below.anchor, SCREEN), (100, 136));
        let near_bottom = menu(PopupSide::Below, Rect::new(100, 900, 80, 30));
        assert_eq!(place(&near_bottom, near_bottom.anchor, SCREEN), (100, 594));
        let near_right = menu(PopupSide::Below, Rect::new(1850, 100, 60, 30));
        assert_eq!(
            place(&near_right, near_right.anchor, SCREEN).0,
            1720,
            "往里挪"
        );
    }

    #[test]
    fn a_submenu_opens_to_the_right_and_flips_left_at_the_edge() {
        let mut beside = menu(PopupSide::Beside, Rect::new(400, 200, 200, 32));
        beside.offset = (0, -6);
        assert_eq!(place(&beside, beside.anchor, SCREEN), (600, 194));
        let mut at_edge = menu(PopupSide::Beside, Rect::new(1700, 200, 200, 32));
        at_edge.offset = (0, -6);
        assert_eq!(place(&at_edge, at_edge.anchor, SCREEN).0, 1500);
    }
}
