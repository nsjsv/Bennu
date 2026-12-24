//! 托盘的菜单（dbusmenu）：托盘按我们给的布局自己画菜单，点了一项回 `Event(编号, "clicked")`。菜单只有一层：编号 0
//! 是根，第几项就是第几号（从 1 数）；点了按它找到应用给的编号交回去（[`TrayEvent::Menu`]）。

use std::collections::HashMap;

use calloop::channel::Sender;
use tondo::{TrayEvent, TrayItem};
use zbus::zvariant::{OwnedValue, Value};

use crate::bus::FromBus;
use crate::tray::{read, SharedTray};

type Properties = HashMap<String, OwnedValue>;
/// 一项和它下面的：编号、属性、子项（每个子项又是这样一份，包在变体里）。
type Node = (i32, Properties, Vec<OwnedValue>);

pub(crate) struct TrayMenu {
    shown: SharedTray,
    events: Sender<FromBus>,
}

impl TrayMenu {
    pub(crate) fn new(shown: SharedTray, events: Sender<FromBus>) -> Self {
        Self { shown, events }
    }

    /// 编号 `id` 那一项的属性（只要 `wanted` 里的，空的是全要）；没有这一项是 `None`。
    fn properties(&self, id: i32, wanted: &[String]) -> Option<Properties> {
        let shown = read(&self.shown);
        let mut properties: Vec<(&str, Value)> = match id {
            0 => vec![("children-display", Value::from("submenu"))],
            _ => match shown.tray.menu.get(usize::try_from(id - 1).ok()?)? {
                TrayItem::Action { label, enabled, .. } => vec![
                    ("label", Value::from(mnemonic_free(label))),
                    ("enabled", Value::from(*enabled)),
                ],
                TrayItem::Check { label, checked, .. } => vec![
                    ("label", Value::from(mnemonic_free(label))),
                    ("toggle-type", Value::from("checkmark")),
                    ("toggle-state", Value::from(i32::from(*checked))),
                ],
                TrayItem::Separator => vec![("type", Value::from("separator"))],
            },
        };
        properties.retain(|(name, _)| wanted.is_empty() || wanted.iter().any(|want| want == name));
        Some(
            properties
                .into_iter()
                .map(|(name, value)| (name.to_owned(), owned(value)))
                .collect(),
        )
    }

    fn clicked(&self, id: i32) -> bool {
        let shown = read(&self.shown);
        let Some(item) = usize::try_from(id - 1)
            .ok()
            .and_then(|index| shown.tray.menu.get(index))
        else {
            return false;
        };
        if let TrayItem::Action {
            id, enabled: true, ..
        }
        | TrayItem::Check { id, .. } = item
        {
            let _ = self.events.send(FromBus::Tray(TrayEvent::Menu(*id)));
        }
        true
    }
}

/// dbusmenu 里下划线是助记符的记号：字里本来的下划线要写两个。
fn mnemonic_free(label: &str) -> String {
    label.replace('_', "__")
}

/// 不带文件描述符的值换成自己拿着的，不会失败。
fn owned(value: Value) -> OwnedValue {
    OwnedValue::try_from(value).expect("不带文件描述符的值")
}

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl TrayMenu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    /// 从 `parent_id` 往下的布局：只有一层，要根就连着各项给，要某一项就只给它。
    fn get_layout(
        &self,
        parent_id: i32,
        _recursion_depth: i32,
        property_names: Vec<String>,
    ) -> zbus::fdo::Result<(u32, Node)> {
        let revision = read(&self.shown).revision;
        let properties = self
            .properties(parent_id, &property_names)
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs(format!("no menu item {parent_id}")))?;
        let children = match parent_id {
            0 => {
                let count = read(&self.shown).tray.menu.len() as i32;
                (1..=count)
                    .filter_map(|id| {
                        let properties = self.properties(id, &property_names)?;
                        Some(owned(Value::from((
                            id,
                            properties,
                            Vec::<OwnedValue>::new(),
                        ))))
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        Ok((revision, (parent_id, properties, children)))
    }

    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        property_names: Vec<String>,
    ) -> Vec<(i32, Properties)> {
        ids.into_iter()
            .filter_map(|id| Some((id, self.properties(id, &property_names)?)))
            .collect()
    }

    fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<OwnedValue> {
        self.properties(id, std::slice::from_ref(&name))
            .and_then(|mut properties| properties.remove(&name))
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs(format!("no {name} on item {id}")))
    }

    fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
        if event_id == "clicked" {
            self.clicked(id);
        }
    }

    /// 一次交好几个；回认不得的编号。
    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        events
            .into_iter()
            .filter(|(id, event_id, _, _)| event_id == "clicked" && !self.clicked(*id))
            .map(|(id, ..)| id)
            .collect()
    }

    /// 菜单是应用报着的，打开前不用更新。
    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (Vec::new(), Vec::new())
    }
}
