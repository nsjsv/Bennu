//! 设置窗口分类栏顶上的搜索：打了字，分类换成搜到的那几项，还按分类排，分类带着图标，底下一条条是它里面的设置。
//! 点一条跳到那一页、那一行（[`crate::app::FileBrowser::seek_setting`]），回车跳第一条。

use bennu_theme::icons::IconSymbol;
use tondo_ui::{
    container, fill, nav, nav_entry, text, text_input, Align, Edges, Element, NavEntry, NavMark,
    TextSize, Tone,
};

use super::chrome::RAIL;
use super::names::{matching_settings, SettingPlace};
use super::SettingsSnapshot;
use crate::app::toolbar_palette::entry_matches;
use crate::model::{Message, SettingsCategory};
use crate::tondo_windows::app::{SettingsSearch, WindowsApp};

/// 搜到的一条：一整类，或者里面的一处。
#[derive(Clone, PartialEq)]
enum Found {
    Category(SettingsCategory),
    Setting(SettingsCategory, SettingPlace),
}

/// 搜到东西的一类，和它里面搜到的。分类自己的名字对上了、里面一条也没有时也在。
struct FoundCategory {
    category: SettingsCategory,
    places: Vec<SettingPlace>,
}

impl SettingsSearch {
    pub(super) fn searching(&self) -> bool {
        !self.words.trim().is_empty()
    }

    fn found(&self) -> Vec<FoundCategory> {
        let needle = self.words.trim().to_lowercase();
        let settings = matching_settings(&self.words);
        let categories = RAIL.iter().copied().flatten().copied();
        categories
            .map(|category| {
                let inside = settings.iter().filter(|each| each.category == category);
                FoundCategory {
                    category,
                    places: inside.map(|each| each.place.clone()).collect(),
                }
            })
            .filter(|found| {
                !found.places.is_empty() || entry_matches(&found.category.label(), &needle)
            })
            .collect()
    }

    /// 回车跳到哪：头一条设置；只对上了分类的名字就是那一类。
    fn first(&self) -> Option<Found> {
        let found = self.found();
        let setting = found.iter().find_map(|each| {
            let place = each.places.first()?;
            Some(Found::Setting(each.category, place.clone()))
        });
        setting.or_else(|| Some(Found::Category(found.first()?.category)))
    }
}

pub(super) fn field(app: &WindowsApp) -> Element<WindowsApp> {
    let search = &app.settings_search;
    let field = text_input(&search.words)
        .icon(app.symbol(IconSymbol::Search))
        .placeholder(tr!("Search settings"))
        .clearable(tr!("Clear search text"))
        .focused(search.focused)
        .on_focus(|app: &mut WindowsApp, focused| app.settings_search.focused = focused)
        .on_change(|app: &mut WindowsApp, words| app.settings_search.words = words)
        .on_submit(|app: &mut WindowsApp| {
            if let Some(first) = app.settings_search.first() {
                app.go_to(first);
            }
        })
        .width(fill());
    // 空着时 Esc 照常关窗口。
    match search.searching() {
        true => field.on_cancel(|app: &mut WindowsApp| app.settings_search.words.clear()),
        false => field,
    }
    .into()
}

pub(super) fn results(app: &WindowsApp, settings: &SettingsSnapshot) -> Element<WindowsApp> {
    let found = app.settings_search.found();
    if found.is_empty() {
        let nothing = text(tr!("No matches"))
            .size(TextSize::Caption)
            .tone(Tone::Muted);
        return container(nothing)
            .align_x(Align::Center)
            .padding(Edges::symmetric(12.0, 0.0))
            .width(fill())
            .into();
    }
    let here = match &settings.sought {
        Some(sought) => Found::Setting(settings.category, sought.place.clone()),
        None => Found::Category(settings.category),
    };
    let mut listed = nav(here).width(fill());
    for FoundCategory { category, places } in found {
        let heading = nav_entry(
            category.label(),
            app.symbol(category.icon()),
            Found::Category(category),
        );
        let places = places.into_iter().map(|place| {
            let name = place.name().to_owned();
            nav_entry(name, NavMark::Blank, Found::Setting(category, place))
        });
        let entries: Vec<NavEntry<WindowsApp, Found>> =
            std::iter::once(heading).chain(places).collect();
        listed = listed.section("", entries);
    }
    listed
        .on_select(|app: &mut WindowsApp, found| app.go_to(found))
        .into()
}

impl WindowsApp {
    fn go_to(&self, found: Found) {
        self.send(match found {
            Found::Category(category) => Message::SettingsCategorySelected(category),
            Found::Setting(category, place) => Message::SettingSought(category, place),
        });
    }

    /// 设置里搜到了、正跳过去的是不是这一处。别的窗口里的行也问，它们的名字不在设置的名单里。
    pub(in crate::tondo_windows) fn seeks(&self, place: &SettingPlace) -> bool {
        let settings = self.snapshot.contents.settings.as_ref();
        let sought = settings.and_then(|settings| settings.sought.as_ref());
        sought.is_some_and(|sought| sought.place == *place)
    }
}
