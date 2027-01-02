//! 设置窗口：左边分类栏，右边一页页的设置。主窗口这边只记它开没开、开在哪块屏幕上多大（关的时候记下用户拖的
//! 大小）；要显示的在 [`SettingsSnapshot`] 里。

mod about;
mod action_editor;
mod actions;
mod appearance;
mod chrome;
mod confirm;
mod context_menus;
mod display;
mod find;
mod general;
mod index;
mod index_status;
mod names;
mod preview;
mod search;
mod shortcuts;
mod snapshot;
mod tags;
#[cfg(test)]
mod tests;
mod transfer;

use bennu_state::StoredWindowSize;

pub(super) use chrome::MIN_SIZE;
pub(crate) use names::{setting_names, SettingPlace, SettingsDestination, SoughtSetting};
pub(super) use snapshot::SettingsSnapshot;

/// 记住的窗口大小里设置窗口用的名字。
pub(crate) const SETTINGS_WINDOW_KEY: &str = "settings";

/// 开着的设置窗口在主窗口这边记的：开在哪块屏幕上（不含界面字号放大的逻辑像素，记大小时按它分开记）、
/// 一开始多大、用户拖成了多大（都是放大前的逻辑像素）。
pub(crate) struct SettingsWindow {
    screen: Option<(u32, u32)>,
    opened_at: (u32, u32),
    dragged_to: Option<(u32, u32)>,
}

impl SettingsWindow {
    /// 开在 `screen`（主窗口所在的屏幕多大，主窗口的逻辑像素，已含界面字号的放大，和设置窗口放大前的单位
    /// 一样）上：这块屏幕上记过大小（`remembered`）就照它开，没记过开默认大小。
    pub(crate) fn open(
        zoom: f32,
        screen: Option<(f32, f32)>,
        remembered: &[StoredWindowSize],
    ) -> Self {
        // 屏幕按不含界面字号放大的大小认：改了字号还是同一块屏幕、同一份记住的大小。
        let screen_key = screen.map(|(width, height)| {
            (
                (width * zoom).round() as u32,
                (height * zoom).round() as u32,
            )
        });
        let remembered = remembered
            .iter()
            .find(|each| Some(each.screen) == screen_key)
            .map(|each| each.size);
        Self {
            screen: screen_key,
            opened_at: chrome::initial_size(screen, remembered),
            dragged_to: None,
        }
    }

    /// 一开始多大。
    fn size(&self) -> (u32, u32) {
        self.opened_at
    }

    /// 用户把窗口拖成了 `size`（放大前的逻辑像素）。
    pub(crate) fn resized(&mut self, size: (u32, u32)) {
        self.dragged_to = Some(size);
    }

    /// 关的时候要记下的大小：拖过、和开的时候不一样，又知道是哪块屏幕。
    pub(crate) fn size_to_remember(&self) -> Option<StoredWindowSize> {
        let size = self.dragged_to.filter(|size| *size != self.opened_at)?;
        Some(StoredWindowSize {
            screen: self.screen?,
            size,
        })
    }
}
