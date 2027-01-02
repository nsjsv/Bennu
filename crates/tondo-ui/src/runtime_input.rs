//! 平台交给一个窗口的输入：指针、滚轮、按键、输入法、剪贴板、拖放、弹出面的消息，翻成控件的事件
//! 交下去。

use std::time::Instant;

use tondo::{Axis, InputEvent, Key, ScrollDelta, Transfer, TransferKinds};

use super::{Common, IncomingDrag, Pane};
use crate::tree::{NodeId, Surface};
use crate::widget::{Event, Status};
use crate::{App, ClipboardRead};

impl<A: App> Pane<A> {
    /// 应用要读剪贴板里的字：和控件要读一样交给平台，读到了交给应用（[`App::pasted`]）。
    pub(super) fn read_for_app(&mut self, read: ClipboardRead) {
        let text = Some(TransferKinds::TEXT);
        match read {
            ClipboardRead::Clipboard => self.requests.paste = text,
            ClipboardRead::Primary => self.requests.paste_primary = text,
            // 回话是另一种事件，不会和控件要读的混在一起，不用记着是应用要的。
            ClipboardRead::Format(wanted) => {
                self.requests.paste_format = Some(wanted);
                return;
            }
        }
        self.app_reads = true;
    }

    pub(super) fn input(&mut self, common: &mut Common<A>, event: InputEvent, now: Instant) {
        // 修饰键是座位上的，不管这个窗口还在不在都记下。
        if let InputEvent::Modifiers(modifiers) = event {
            common.modifiers = modifiers;
            if common.app.modifiers(self.id, modifiers) {
                common.view_stale = true;
            }
            // 拿着焦点的控件看得到按着哪几个（录键时实时显示「Ctrl+Shift+…」）。
            if let (true, Some(id)) = (self.listed, self.focused) {
                self.send(common, id, &Event::Modifiers(modifiers), now);
            }
            return;
        }
        if !self.listed {
            return;
        }
        match event {
            InputEvent::Key(_) => {
                self.keys_drive();
                self.spend_hover(common, now);
            }
            InputEvent::PointerPressed { .. } => {
                self.pointer_drives(common, now);
                self.spend_hover(common, now);
            }
            _ => {}
        }
        match event {
            InputEvent::PointerMoved { x, y } => {
                let moved = self.pointer != Some((x, y));
                self.pointer = Some((x, y));
                let event = Event::PointerMoved { x, y };
                // 按住拖动时悬停不换：拖出按钮、拖滚动条时，按住的那个一直亮着。
                match self.captured {
                    Some(id) => {
                        self.send(common, id, &event, now);
                        if let Some(carry) = self.carry {
                            self.carry_over(common, carry, (x, y), now);
                        }
                    }
                    None => {
                        let path = self.hit(x, y);
                        // 指针真挪到了别的控件上才收回悬停底：内容在不动的指针底下滚过去（键盘挪焦点滚的）不算。
                        if moved && path.last() != self.hovered.last() {
                            self.pointer_drives(common, now);
                        }
                        self.update_hover(common, path.clone(), now);
                        // 指针还在窗口上挪：悬停底正等着回去的话从头等，划过控件之间的空白时不回去又出来。
                        if moved && self.pointer_on_window() {
                            self.glow.pointer_moved();
                        }
                        self.bubble(common, &path, &event, now);
                    }
                }
            }
            InputEvent::PointerLeft => {
                self.pointer = None;
                self.update_hover(common, Vec::new(), now);
            }
            // 菜单开着时在窗口上按一下（菜单的面都在窗口外面另算）只是把菜单收起来。
            InputEvent::PointerPressed { .. }
                if self.pointer_surface == Surface::Window && self.close_menus(common, now) => {}
            InputEvent::PointerPressed { x, y, button } => {
                let path = self.hit(x, y);
                let focused = self.focused;
                self.press_keeps_focus = false;
                self.bubble(common, &path, &Event::PointerPressed { x, y, button }, now);
                self.dismiss_dropdowns_outside(common, &path, now);
                if self.pointer_surface == Surface::Window && common.app.pressed(self.id, button) {
                    common.view_stale = true;
                }
                // 菜单（弹出面）上按的不算别处：点输入框自己的右键菜单，焦点留在框里。
                let elsewhere = focused.filter(|id| {
                    self.pointer_surface == Surface::Window
                        && !self.press_keeps_focus
                        && self.focused == Some(*id)
                        && !path.contains(id)
                });
                if let Some(id) = elsewhere {
                    self.send(common, id, &Event::PressedElsewhere, now);
                }
            }
            InputEvent::PointerReleased { x, y, button } => {
                let event = Event::PointerReleased { x, y, button };
                match self.captured.take() {
                    Some(id) => {
                        self.send(common, id, &event, now);
                        // 先松开再离开：按住的那个松手时还看得到放在了哪。
                        if let Some(carry) = self.carry.take() {
                            self.end_carry(common, carry, now);
                        }
                        let path = self.hit(x, y);
                        self.update_hover(common, path, now);
                    }
                    None => {
                        let path = self.hit(x, y);
                        self.bubble(common, &path, &event, now);
                    }
                }
            }
            // 菜单开着时在窗口上滚也不动后面的内容：菜单停在原地，后面滚走了就和它对不上了。和按一下一样，
            // 菜单上的滚轮归菜单（菜单的面另算）。
            InputEvent::Scroll { .. }
                if self.pointer_surface == Surface::Window && self.tree.open_menu().is_some() => {}
            InputEvent::Scroll { x, y, axis, delta } => {
                // 只有竖着滚的滚轮的鼠标，按着 Shift 转是横着滚。触控板本来就能横着滑，不换。
                let axis = match (axis, delta) {
                    (Axis::Vertical, ScrollDelta::Steps(_)) if common.modifiers.shift => {
                        Axis::Horizontal
                    }
                    _ => axis,
                };
                let path = self.hit(x, y);
                self.bubble(common, &path, &Event::Scroll { x, y, axis, delta }, now);
            }
            InputEvent::Key(input) if input.key == Key::Escape && self.cancel_hold(common, now) => {
            }
            InputEvent::Key(input)
                if input.key == Key::Escape && self.close_top_menu(common, now) => {}
            // 对话框开着时 Esc 直接给它（关掉）：框里的输入框拿着焦点时也是按一下就关。
            InputEvent::Key(input)
                if input.key == Key::Escape && self.tree.open_dialog().is_some() =>
            {
                let dialog = self.tree.open_dialog().expect("刚看过开着");
                self.send(common, dialog, &Event::Key(input), now);
            }
            InputEvent::Key(input) => {
                // 菜单开着时键盘归最里层的菜单（上下选、回车点、左右进出子菜单）；对话框开着时归框里
                // 拿着焦点的，没有就归对话框（Esc、回车），背后的快捷键不响。
                let dialog = self.tree.open_dialog();
                let target = self.tree.open_menu().or(match dialog {
                    Some(dialog) => self
                        .focused
                        .filter(|id| self.tree.is_within(*id, dialog))
                        .or(Some(dialog)),
                    None => self.focused,
                });
                let path = target.map(|id| self.tree.path_to(id)).unwrap_or_default();
                if self.key_along(common, &path, &input, now) == Status::Handled {
                    return;
                }
                // 菜单没用上的左右、翻页到它为止：底下的列表跟着走了，菜单对着的就不是原来那一项了。
                let moves = matches!(
                    input.key,
                    Key::Left | Key::Right | Key::PageUp | Key::PageDown
                );
                if moves && self.tree.open_menu().is_some() {
                    return;
                }
                if dialog.is_none() && common.app.shortcut(self.id, &input) {
                    common.view_stale = true;
                } else if input.key == Key::Tab {
                    self.cycle_focus(common, input.modifiers.shift, now);
                } else if let Some(pages) = self.tree.only_pages() {
                    self.send(common, pages, &Event::Key(input), now);
                }
            }
            InputEvent::Ime(input) => {
                if let Some(id) = self.focused {
                    self.send(common, id, &Event::Ime(input), now);
                }
            }
            InputEvent::Modifiers(_) | InputEvent::KeyboardFocus(_) => {}
            InputEvent::WindowState(state) => {
                // 平台变了才说，头一次一定说：和默认值一样也要交，应用靠它知道窗口用着。
                let was_active = std::mem::replace(&mut self.window_state, state).active;
                self.refresh_grounds(&common.shared.theme);
                if let Some(id) = self.focused.filter(|_| state.active != was_active) {
                    self.send(common, id, &Event::WindowActive(state.active), now);
                }
                common.app.window_state(self.id, state);
                common.view_stale = true;
            }
            InputEvent::CloseRequested => self.close(common),
            InputEvent::Exported(parent) => {
                common.app.exported(self.id, parent);
                common.view_stale = true;
            }
            InputEvent::Pasted(transfer) if self.app_reads => {
                self.app_reads = false;
                let text = match transfer {
                    Transfer::Text(text) => Some(text),
                    Transfer::Files(_)
                    | Transfer::OwnFiles(_)
                    | Transfer::Links(_)
                    | Transfer::Image { .. }
                    | Transfer::Formats(_) => None,
                };
                common.app.pasted(self.id, text);
                common.view_stale = true;
            }
            InputEvent::Pasted(transfer) => {
                let target = self
                    .paste_target
                    .take()
                    .filter(|id| self.tree.contains(*id))
                    .or(self.focused);
                if let Some(id) = target {
                    self.send(common, id, &Event::Pasted(transfer), now);
                }
            }
            InputEvent::ClipboardFormat(read) => {
                common.app.pasted_format(self.id, read);
                common.view_stale = true;
            }
            InputEvent::DragEntered {
                x,
                y,
                offered,
                origin,
            } => self.drag_over(common, (x, y), (offered, origin), now),
            InputEvent::DragMoved { x, y } => {
                if let Some(drag) = self.dragging_in {
                    self.drag_over(common, (x, y), (drag.offered, drag.origin), now);
                }
            }
            InputEvent::DragLeft => {
                let left = self.dragging_in;
                self.set_dragging_in(common, None);
                if let Some(IncomingDrag {
                    taker: Some(taker), ..
                }) = left
                {
                    if self.tree.contains(taker) {
                        self.send(common, taker, &Event::DragLeft, now);
                    }
                }
            }
            InputEvent::Dropped {
                x,
                y,
                transfer,
                origin,
            } => {
                self.set_dragging_in(common, None);
                let path = self.tree.hit(Surface::Window, x, y);
                let dropped = Event::Drop {
                    x,
                    y,
                    transfer,
                    origin,
                };
                self.bubble(common, &path, &dropped, now);
            }
            // 没了、收起中的弹出面也照样记着：指针在它上面时什么都点不到，不能当成在窗口上。
            InputEvent::PointerSurface(popup) => {
                self.pointer_surface = popup
                    .map(NodeId::from_bits)
                    .map_or(Surface::Window, Surface::Popup);
            }
            InputEvent::PopupClosed(_) => {
                self.close_menus(common, now);
            }
            InputEvent::PopupPlaced { id, x, y } => {
                self.tree.set_popup_origin(NodeId::from_bits(id), (x, y));
            }
            // 合成器说的是屏幕的缩放，乘上应用的放大才是排、画用的。
            InputEvent::PopupScaled { id, scale } => {
                self.tree
                    .set_popup_scale(NodeId::from_bits(id), scale as f32 * common.zoom);
            }
        }
    }
}
