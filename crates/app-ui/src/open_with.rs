//! 「打开方式」对话框的状态：要打开的文件、按类型列出的程序、全部程序、输入框（搜程序，也可以
//! 当命令，点「运行命令」那一行才跑）和两个勾选。列哪些行由 `rows` 一处决定，视图和回车都按它。程序图标解好后放在这里，
//! 对话框关掉就丢。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use desktop_linux::{
    Application, ApplicationIcon, ApplicationLaunch, CommandHost, TypeApplications,
};
use bennu_ui_types::image::Handle;

/// 一次对话框；结果按它对上号，关掉或换了对话框之后晚到的丢掉。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OpenWithRequestId(u64);

impl OpenWithRequestId {
    fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// 要打开的文件是什么类型（命令边界里用 file-core 判好）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenWithTypes {
    /// 列程序按的类型：第一个文件的。
    pub(crate) listed: String,
    /// 可以设默认程序的类型：所有文件同一类型、而且不是文件夹时才有。
    pub(crate) default_for: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpenWithSection {
    Default,
    Recommended,
    Related,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OpenWithRow<'a> {
    Section(OpenWithSection),
    Application(&'a Application),
    /// 「显示全部程序」。
    ShowAll,
    LoadingOthers,
    /// 「运行命令：…」，输入框里的字。
    Command(&'a str),
}

#[derive(Debug, Clone)]
struct ListedApplication {
    application: Application,
    /// 搜索比对用的小写名字和 ID。
    search_key: String,
}

impl ListedApplication {
    fn new(application: Application) -> Self {
        let search_key = format!("{}\n{}", application.name, application.desktop_id).to_lowercase();
        Self {
            application,
            search_key,
        }
    }
}

#[derive(Debug, Clone)]
struct TypeListing {
    types: OpenWithTypes,
    groups: Vec<(OpenWithSection, Vec<ListedApplication>)>,
}

#[derive(Debug, Clone)]
enum OtherApplications {
    NotRequested,
    Loading,
    Loaded(Vec<ListedApplication>),
}

#[derive(Debug, Clone)]
pub(crate) struct OpenWithState {
    request: OpenWithRequestId,
    paths: Vec<PathBuf>,
    fallback_error: Option<String>,
    /// None：还在查类型和程序。
    listing: Option<TypeListing>,
    others: OtherApplications,
    query: String,
    set_as_default: bool,
    command_host: CommandHost,
    icons: HashMap<String, Handle>,
}

impl OpenWithState {
    /// `paths` 至少一个；`fallback_error` 是双击打开失败转过来时的原因。
    pub(crate) fn new(paths: Vec<PathBuf>, fallback_error: Option<String>) -> Self {
        Self {
            request: OpenWithRequestId::next(),
            paths,
            fallback_error,
            listing: None,
            others: OtherApplications::NotRequested,
            query: String::new(),
            set_as_default: false,
            command_host: CommandHost::Direct,
            icons: HashMap::new(),
        }
    }

    pub(crate) fn request(&self) -> OpenWithRequestId {
        self.request
    }

    pub(crate) fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    pub(crate) fn into_paths(self) -> Vec<PathBuf> {
        self.paths
    }

    pub(crate) fn fallback_error(&self) -> Option<&str> {
        self.fallback_error.as_deref()
    }

    pub(crate) fn listed_type(&self) -> Option<&str> {
        Some(self.listing.as_ref()?.types.listed.as_str())
    }

    /// 「设为默认程序」只在能设的时候出现。
    pub(crate) fn offers_default(&self) -> bool {
        self.default_type().is_some()
    }

    pub(crate) fn set_as_default(&self) -> bool {
        self.set_as_default
    }

    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    pub(crate) fn command_host(&self) -> CommandHost {
        self.command_host
    }

    /// 解好的程序图标；还没解好、没有图标的为 None（显示通用图标）。
    pub(crate) fn icon(&self, desktop_id: &str) -> Option<&Handle> {
        self.icons.get(desktop_id)
    }

    pub(crate) fn accept_icons(&mut self, icons: Vec<(String, Handle)>) {
        self.icons.extend(icons);
    }

    /// 按类型列出的程序的图标（列表到了就去解）。
    pub(crate) fn listing_icons(&self) -> Vec<(String, ApplicationIcon)> {
        let Some(listing) = &self.listing else {
            return Vec::new();
        };
        icons_of(
            listing
                .groups
                .iter()
                .flat_map(|(_, applications)| applications),
        )
    }

    /// 全部程序里其余程序的图标（按类型列出的那些已经在解了）。
    pub(crate) fn other_icons(&self) -> Vec<(String, ApplicationIcon)> {
        let OtherApplications::Loaded(others) = &self.others else {
            return Vec::new();
        };
        let listed = self.listing_icons();
        icons_of(others.iter().filter(|other| {
            !listed
                .iter()
                .any(|(desktop_id, _)| *desktop_id == other.application.desktop_id)
        }))
    }

    pub(crate) fn accept_listing(&mut self, types: OpenWithTypes, applications: TypeApplications) {
        let TypeApplications {
            default,
            recommended,
            related,
        } = applications;
        let group = |section, applications: Vec<Application>| {
            (
                section,
                applications
                    .into_iter()
                    .map(ListedApplication::new)
                    .collect(),
            )
        };
        self.listing = Some(TypeListing {
            types,
            groups: vec![
                group(OpenWithSection::Default, default.into_iter().collect()),
                group(OpenWithSection::Recommended, recommended),
                group(OpenWithSection::Related, related),
            ],
        });
    }

    /// 要列全部程序了：还没读过就记成读取中并返回 true（调用方去读）。
    pub(crate) fn begin_loading_others(&mut self) -> bool {
        if !matches!(self.others, OtherApplications::NotRequested) {
            return false;
        }
        self.others = OtherApplications::Loading;
        true
    }

    pub(crate) fn accept_others(&mut self, applications: Vec<Application>) {
        self.others = OtherApplications::Loaded(
            applications
                .into_iter()
                .map(ListedApplication::new)
                .collect(),
        );
    }

    /// 改了输入框；有字时要在全部程序里搜，返回 true 表示该去读全部程序了。
    pub(crate) fn change_query(&mut self, query: String) -> bool {
        self.query = query;
        !self.query.trim().is_empty() && self.begin_loading_others()
    }

    pub(crate) fn select_set_as_default(&mut self, selected: bool) {
        self.set_as_default = selected;
    }

    pub(crate) fn select_command_host(&mut self, host: CommandHost) {
        self.command_host = host;
    }

    /// 列表：按类型的几组（有字时只留对得上的），然后全部程序里其余的，最后是命令。
    pub(crate) fn rows(&self) -> Vec<OpenWithRow<'_>> {
        let Some(listing) = &self.listing else {
            return Vec::new();
        };
        let needle = self.query.trim().to_lowercase();
        let matches = |listed: &&ListedApplication| listed.search_key.contains(&needle);
        let mut rows = Vec::new();
        for (section, applications) in &listing.groups {
            push_group(
                &mut rows,
                *section,
                applications.iter().filter(matches).collect(),
            );
        }
        match &self.others {
            OtherApplications::NotRequested => rows.push(OpenWithRow::ShowAll),
            OtherApplications::Loading => {
                rows.push(OpenWithRow::Section(OpenWithSection::Other));
                rows.push(OpenWithRow::LoadingOthers);
            }
            OtherApplications::Loaded(others) => {
                let listed = listing
                    .groups
                    .iter()
                    .flat_map(|(_, applications)| applications)
                    .map(|listed| listed.application.desktop_id.as_str())
                    .collect::<HashSet<_>>();
                let others = others
                    .iter()
                    .filter(|other| !listed.contains(other.application.desktop_id.as_str()))
                    .filter(matches)
                    .collect();
                push_group(&mut rows, OpenWithSection::Other, others);
            }
        }
        if !needle.is_empty() {
            rows.push(OpenWithRow::Command(self.query.trim()));
        }
        rows
    }

    /// 回车：列表里第一个程序。没有对得上的程序时不做事：命令要点「运行命令」那一行才跑——按回车
    /// 是想打开搜到的程序，搜不到时把搜的词当命令对选中的文件跑，不是用户看得见的意图（2026-12-07
    /// B-019，原来是退到命令）。
    pub(crate) fn first_launch(&self) -> Option<(ApplicationLaunch, Option<String>)> {
        self.rows().into_iter().find_map(|row| match row {
            OpenWithRow::Application(application) => {
                Some(self.application_launch(&application.desktop_id))
            }
            _ => None,
        })
    }

    /// 用 `desktop_id` 打开，和要不要顺便设成默认（已经是默认的不用再设）。
    pub(crate) fn application_launch(
        &self,
        desktop_id: &str,
    ) -> (ApplicationLaunch, Option<String>) {
        let already_default = self.listing.as_ref().is_some_and(|listing| {
            listing.groups.iter().any(|(section, applications)| {
                *section == OpenWithSection::Default
                    && applications
                        .iter()
                        .any(|listed| listed.application.desktop_id == desktop_id)
            })
        });
        let default_for = self.chosen_default_type().filter(|_| !already_default);
        (
            ApplicationLaunch::Installed(desktop_id.to_owned()),
            default_for,
        )
    }

    pub(crate) fn command_launch(&self) -> (ApplicationLaunch, Option<String>) {
        (
            ApplicationLaunch::Command {
                command_line: self.query.trim().to_owned(),
                host: self.command_host,
            },
            self.chosen_default_type(),
        )
    }

    fn default_type(&self) -> Option<&String> {
        self.listing.as_ref()?.types.default_for.as_ref()
    }

    fn chosen_default_type(&self) -> Option<String> {
        self.default_type().filter(|_| self.set_as_default).cloned()
    }
}

fn icons_of<'a>(
    applications: impl Iterator<Item = &'a ListedApplication>,
) -> Vec<(String, ApplicationIcon)> {
    applications
        .filter_map(|listed| {
            let application = &listed.application;
            Some((application.desktop_id.clone(), application.icon.clone()?))
        })
        .collect()
}

fn push_group<'a>(
    rows: &mut Vec<OpenWithRow<'a>>,
    section: OpenWithSection,
    applications: Vec<&'a ListedApplication>,
) {
    if !applications.is_empty() {
        rows.push(OpenWithRow::Section(section));
        rows.extend(
            applications
                .into_iter()
                .map(|listed| OpenWithRow::Application(&listed.application)),
        );
    }
}

#[cfg(test)]
#[path = "open_with_tests.rs"]
mod tests;
