//! 设置窗口分类栏顶上的搜索：打了字，分类换成搜到的那几项，还按分类放，分类带着图标，底下一条条是它里面的设置；名字
//! 对得上的在前，只是别的叫法对得上的在后。
//! 点一条跳到那一页、那一行（[`crate::app::FileBrowser::seek_setting`]），回车跳第一条。

use bennu_theme::icons::IconSymbol;
use tondo_ui::{
    column, container, fill, icon, item, nav_sizes, paragraph, row, swap, text, text_input, Align,
    Corner, Edges, Element, TextSize, Tone,
};

use super::chrome::RAIL;
use super::names::{matching_settings, Nearness, SettingPlace, SettingsDestination};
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
        let found = categories.filter_map(|category| {
            let inside = settings
                .iter()
                .filter(|(_, each)| each.category == category);
            let named = entry_matches(&category.label(), &needle).then_some(Nearness::Named);
            let nearest = inside
                .clone()
                .map(|(nearness, _)| *nearness)
                .chain(named)
                .min()?;
            let places = inside.map(|(_, each)| each.place.clone()).collect();
            Some((nearest, FoundCategory { category, places }))
        });
        let mut found: Vec<_> = found.collect();
        found.sort_by_key(|(nearest, _)| *nearest);
        found.into_iter().map(|(_, found)| found).collect()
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
    // 空着时 Esc 和别的输入框一样先离开它，再按一下关窗口。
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
    let listed = found.into_iter().map(|FoundCategory { category, places }| {
        let heading = icon(app.symbol(category.icon())).size(nav_sizes::ICON);
        let heading = row![heading, text(category.label())].gap(nav_sizes::ICON_GAP);
        let heading = found_row(heading, nav_sizes::INSET, Found::Category(category), &here);
        let places = places.into_iter().map(|place| {
            // 分类栏窄，长名字（英文的）折行：截掉后半句分不出是哪一条。
            let name = paragraph(place.name().to_owned()).selectable(false);
            found_row(
                name,
                nav_sizes::LABEL,
                Found::Setting(category, place),
                &here,
            )
        });
        let rows = std::iter::once(heading).chain(places).collect();
        column(rows).gap(nav_sizes::ROW_GAP).into()
    });
    container(column(listed.collect()).gap(nav_sizes::QUIET_GAP))
        .padding(Edges {
            top: nav_sizes::TOP,
            ..Edges::ZERO
        })
        .into()
}

/// 搜到的一行，字离左边 `inset`；正看着的那一处垫着选中的底。再点一次也跳：滚走了、淡掉了的重新来。
fn found_row(
    name: impl Into<Element<WindowsApp>>,
    inset: f32,
    found: Found,
    here: &Found,
) -> Element<WindowsApp> {
    let is_here = found == *here;
    let face = container(name)
        .padding(Edges {
            left: inset,
            ..Edges::symmetric(7.0, nav_sizes::INSET)
        })
        .corner(Corner::Control)
        .width(fill());
    let face = match is_here {
        true => face.background(Tone::AccentSoft),
        false => face,
    };
    let row = item(face).on_press(move |app: &mut WindowsApp| app.go_to(found.clone()));
    swap(Element::from(row).key(is_here)).crossfading().into()
}

impl WindowsApp {
    fn go_to(&self, found: Found) {
        self.send(match found {
            Found::Category(category) => Message::SettingsCategorySelected(category),
            Found::Setting(category, place) => Message::SettingSought(SettingsDestination {
                category,
                place: Some(place),
            }),
        });
    }

    /// 设置里搜到了、正跳过去的是不是这一处。别的窗口里的行也问，它们的名字不在设置的名单里。
    pub(in crate::tondo_windows) fn seeks(&self, place: &SettingPlace) -> bool {
        let settings = self.snapshot.contents.settings.as_ref();
        let sought = settings.and_then(|settings| settings.sought.as_ref());
        sought.is_some_and(|sought| sought.place == *place)
    }
}
