//! 启动器文件（`.desktop`）里用户改得了的那几项：读出来，把改过的写回去。没改的键、注释、翻译、
//! 先后都照原样留着。

use std::ops::{Index, IndexMut};
use std::path::{Path, PathBuf};

use gio::glib::{self, KeyFile, KeyFileError, KeyFileFlags};

use crate::command_line::{split_command_line, CommandLineError};
use crate::desktop_file::kconfig_unescape;

const DESKTOP_ENTRY: &str = "Desktop Entry";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LauncherKind {
    /// 启动一个程序：有命令、工作目录、在不在终端里跑。
    Application,
    /// 打开一个网址：只有网址。
    Link,
}

/// 一行字的项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LauncherText {
    Name,
    GenericName,
    Comment,
    /// 图标主题里的名字，或者图片的完整路径。
    Icon,
    /// 写在命令前面的 `名字=值`，和命令合在一个键里。
    Environment,
    Command,
    WorkingDirectory,
    /// 找得到这个程序时才列出来。
    RequiredProgram,
    WindowClass,
    Address,
}

/// 命令和环境变量合在 [`EXEC`] 里，另外读写。
const TEXT_KEYS: [(LauncherText, &str); 8] = [
    (LauncherText::Name, "Name"),
    (LauncherText::GenericName, "GenericName"),
    (LauncherText::Comment, "Comment"),
    (LauncherText::Icon, "Icon"),
    (LauncherText::WorkingDirectory, "Path"),
    (LauncherText::RequiredProgram, "TryExec"),
    (LauncherText::WindowClass, "StartupWMClass"),
    (LauncherText::Address, "URL"),
];
const TEXTS: usize = TEXT_KEYS.len() + 2;
const EXEC: &str = "Exec";
const ACTIONS: &str = "Actions";

/// 开着、关着的项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LauncherSwitch {
    InTerminal,
    /// 程序列表里不放，「打开方式」里照样有。
    Unlisted,
    StartupNotify,
    DedicatedGraphics,
    SingleWindow,
    ThroughBus,
    /// 当作没有这个启动器。
    Disabled,
}

const SWITCH_KEYS: [(LauncherSwitch, &str); 7] = [
    (LauncherSwitch::InTerminal, "Terminal"),
    (LauncherSwitch::Unlisted, "NoDisplay"),
    (LauncherSwitch::StartupNotify, "StartupNotify"),
    (LauncherSwitch::DedicatedGraphics, "PrefersNonDefaultGPU"),
    (LauncherSwitch::SingleWindow, "SingleMainWindow"),
    (LauncherSwitch::ThroughBus, "DBusActivatable"),
    (LauncherSwitch::Disabled, "Hidden"),
];

/// 能写好几个值的项。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LauncherList {
    Keywords,
    Categories,
    FileTypes,
    OnlyOnDesktops,
    NotOnDesktops,
    Interfaces,
}

impl LauncherList {
    pub const ALL: [Self; 6] = [
        Self::Keywords,
        Self::Categories,
        Self::FileTypes,
        Self::OnlyOnDesktops,
        Self::NotOnDesktops,
        Self::Interfaces,
    ];
}

const LIST_KEYS: [(LauncherList, &str); 6] = [
    (LauncherList::Keywords, "Keywords"),
    (LauncherList::Categories, "Categories"),
    (LauncherList::FileTypes, "MimeType"),
    (LauncherList::OnlyOnDesktops, "OnlyShowIn"),
    (LauncherList::NotOnDesktops, "NotShowIn"),
    (LauncherList::Interfaces, "Implements"),
];

/// 右键图标时多出来的一项（新窗口、隐私窗口）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LauncherShortcut {
    id: String,
    pub name: String,
    pub icon: String,
    pub command: String,
}

impl LauncherShortcut {
    fn blank(id: String) -> Self {
        Self {
            id,
            name: String::new(),
            icon: String::new(),
            command: String::new(),
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    fn group(&self) -> String {
        format!("Desktop Action {}", self.id)
    }
}

/// 上面没有的键，照文件里写的样子给看、给改。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherKey {
    pub key: String,
    pub value: String,
}

/// 没写的和写了空的一样。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launcher {
    pub kind: LauncherKind,
    texts: [String; TEXTS],
    lists: [Vec<String>; LIST_KEYS.len()],
    switches: [bool; SWITCH_KEYS.len()],
    pub shortcuts: Vec<LauncherShortcut>,
    pub others: Vec<OtherKey>,
}

impl Index<LauncherText> for Launcher {
    type Output = String;
    fn index(&self, text: LauncherText) -> &String {
        &self.texts[text as usize]
    }
}

impl IndexMut<LauncherText> for Launcher {
    fn index_mut(&mut self, text: LauncherText) -> &mut String {
        &mut self.texts[text as usize]
    }
}

impl Index<LauncherList> for Launcher {
    type Output = Vec<String>;
    fn index(&self, list: LauncherList) -> &Vec<String> {
        &self.lists[list as usize]
    }
}

impl IndexMut<LauncherList> for Launcher {
    fn index_mut(&mut self, list: LauncherList) -> &mut Vec<String> {
        &mut self.lists[list as usize]
    }
}

impl Index<LauncherSwitch> for Launcher {
    type Output = bool;
    fn index(&self, switch: LauncherSwitch) -> &bool {
        &self.switches[switch as usize]
    }
}

impl IndexMut<LauncherSwitch> for Launcher {
    fn index_mut(&mut self, switch: LauncherSwitch) -> &mut bool {
        &mut self.switches[switch as usize]
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LauncherFileError {
    #[error("{0}")]
    Malformed(String),
    /// 不是启动程序的，也不是网址；里面是文件写的 `Type`。
    #[error("unsupported launcher type \"{0}\"")]
    UnsupportedType(String),
}

/// 填的东西存下去就用不了了。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LauncherProblem {
    NameMissing,
    CommandMissing,
    CommandUnreadable(CommandLineError),
    EnvironmentUnreadable,
    AddressInvalid,
    ShortcutNameMissing,
    /// 哪一项快捷操作没写命令。
    ShortcutCommandMissing(String),
    ShortcutCommandUnreadable(String, CommandLineError),
}

impl Launcher {
    /// `locale` 是界面语言（`zh_CN`）：分语言写的读的是这种语言的那一份；不给就读不分语言的。
    pub fn read(text: &str, locale: Option<&str>) -> Result<Self, LauncherFileError> {
        let keys = Keys::parse(text, locale)?;
        let kind = match keys.file.string(DESKTOP_ENTRY, "Type") {
            Ok(kind) if kind == "Application" => LauncherKind::Application,
            Ok(kind) if kind == "Link" => LauncherKind::Link,
            Ok(other) => return Err(LauncherFileError::UnsupportedType(other.into())),
            Err(error) => return Err(malformed(&error)),
        };
        let mut launcher = Self {
            kind,
            texts: Default::default(),
            lists: Default::default(),
            switches: Default::default(),
            shortcuts: Vec::new(),
            others: Vec::new(),
        };
        for (text, key) in TEXT_KEYS {
            launcher[text] = keys.text(DESKTOP_ENTRY, key)?;
        }
        let line = keys.text(DESKTOP_ENTRY, EXEC)?;
        let (environment, command) = split_environment(&line);
        launcher[LauncherText::Environment] = environment.to_owned();
        launcher[LauncherText::Command] = command.to_owned();
        for (list, key) in LIST_KEYS {
            launcher[list] = keys.list(key)?;
        }
        for (switch, key) in SWITCH_KEYS {
            // 写得不对的（`True`、`yes`）启动时按关着的算，这里也这么显示。
            launcher[switch] = keys.file.boolean(DESKTOP_ENTRY, key).unwrap_or(false);
        }
        for id in keys.list(ACTIONS)? {
            let mut shortcut = LauncherShortcut::blank(id);
            let group = shortcut.group();
            // 列了名字、没有内容的，桌面也不显示它。
            if keys.file.has_group(&group) {
                shortcut.name = keys.text(&group, "Name")?;
                shortcut.icon = keys.text(&group, "Icon")?;
                shortcut.command = keys.text(&group, EXEC)?;
                launcher.shortcuts.push(shortcut);
            }
        }
        launcher.others = keys.others()?;
        Ok(launcher)
    }

    /// 加一项空的快捷操作。
    pub fn add_shortcut(&mut self) {
        let id = (1..)
            .map(|number| format!("action-{number}"))
            .find(|id| self.shortcuts.iter().all(|shortcut| shortcut.id != *id))
            .expect("数得到没用过的");
        self.shortcuts.push(LauncherShortcut::blank(id));
    }

    pub fn shortcut_mut(&mut self, id: &str) -> Option<&mut LauncherShortcut> {
        let mut shortcuts = self.shortcuts.iter_mut();
        shortcuts.find(|shortcut| shortcut.id == id)
    }

    /// 从 `before` 改成这样，存得下去吗。原来就缺的、就写坏的不拦：没动过的不会写。
    pub fn problem_after(&self, before: &Self) -> Option<LauncherProblem> {
        if self[LauncherText::Name].trim().is_empty() {
            return Some(LauncherProblem::NameMissing);
        }
        let changed = |text| self[text] != before[text];
        // 由总线启动的可以不写命令。
        let started_by_command = !self[LauncherSwitch::ThroughBus];
        let command = &self[LauncherText::Command];
        if changed(LauncherText::Command) {
            if command.trim().is_empty() {
                if started_by_command {
                    return Some(LauncherProblem::CommandMissing);
                }
            } else if let Err(error) = split_command_line(command) {
                return Some(LauncherProblem::CommandUnreadable(error));
            }
        }
        if changed(LauncherText::Environment) && !only_assignments(&self[LauncherText::Environment])
        {
            return Some(LauncherProblem::EnvironmentUnreadable);
        }
        if changed(LauncherText::Address) && url::Url::parse(&self[LauncherText::Address]).is_err()
        {
            return Some(LauncherProblem::AddressInvalid);
        }
        let changed_shortcuts = self
            .shortcuts
            .iter()
            .filter(|shortcut| !before.shortcuts.contains(shortcut));
        for shortcut in changed_shortcuts {
            let name = shortcut.name.trim();
            if name.is_empty() {
                return Some(LauncherProblem::ShortcutNameMissing);
            }
            if shortcut.command.trim().is_empty() {
                if started_by_command {
                    return Some(LauncherProblem::ShortcutCommandMissing(name.to_owned()));
                }
            } else if let Err(error) = split_command_line(&shortcut.command) {
                return Some(LauncherProblem::ShortcutCommandUnreadable(
                    name.to_owned(),
                    error,
                ));
            }
        }
        None
    }

    /// 把 `text` 里从 `before` 改成了这样的那几项换掉。
    pub fn write_changes(
        &self,
        before: &Self,
        text: &str,
        locale: Option<&str>,
    ) -> Result<String, LauncherFileError> {
        let keys = Keys::parse(text, locale)?;
        for (text, key) in TEXT_KEYS {
            keys.change_text(DESKTOP_ENTRY, key, &before[text], &self[text])?;
        }
        keys.change_text(
            DESKTOP_ENTRY,
            EXEC,
            &before.command_line(),
            &self.command_line(),
        )?;
        for (list, key) in LIST_KEYS {
            if before[list] != self[list] {
                keys.set_list(key, &self[list])?;
            }
        }
        for (switch, key) in SWITCH_KEYS {
            if before[switch] != self[switch] {
                keys.file.set_boolean(DESKTOP_ENTRY, key, self[switch]);
            }
        }
        self.write_shortcuts(before, &keys)?;
        for (other, before) in self.others.iter().zip(&before.others) {
            if other.value != before.value {
                match other.value.is_empty() {
                    true => keys.clear(DESKTOP_ENTRY, &other.key)?,
                    false => keys.file.set_value(DESKTOP_ENTRY, &other.key, &other.value),
                }
            }
        }
        Ok(keys.file.to_data().into())
    }

    /// 命令前面带上环境变量。
    fn command_line(&self) -> String {
        let (environment, command) = (
            self[LauncherText::Environment].trim(),
            &self[LauncherText::Command],
        );
        match environment.is_empty() || command.is_empty() {
            true => command.clone(),
            false => format!("env {environment} {command}"),
        }
    }

    /// 列着哪几项照文件里现在的改：打不开内容的、这期间别的程序加的都留着。
    fn write_shortcuts(&self, before: &Self, keys: &Keys) -> Result<(), LauncherFileError> {
        let listed = keys.list(ACTIONS)?;
        let mut ids = listed.clone();
        for gone in &before.shortcuts {
            if self.shortcuts.iter().all(|kept| kept.id != gone.id) {
                ids.retain(|id| *id != gone.id);
                match keys.file.remove_group(&gone.group()) {
                    Err(error) if !error.matches(KeyFileError::GroupNotFound) => {
                        return Err(malformed(&error))
                    }
                    _ => {}
                }
            }
        }
        for shortcut in &self.shortcuts {
            let blank = LauncherShortcut::blank(shortcut.id.clone());
            let was = before
                .shortcuts
                .iter()
                .find(|was| was.id == shortcut.id)
                .unwrap_or(&blank);
            let group = shortcut.group();
            keys.change_text(&group, "Name", &was.name, &shortcut.name)?;
            keys.change_text(&group, "Icon", &was.icon, &shortcut.icon)?;
            keys.change_text(&group, EXEC, &was.command, &shortcut.command)?;
            if !ids.contains(&shortcut.id) {
                ids.push(shortcut.id.clone());
            }
        }
        match ids == listed {
            true => Ok(()),
            false => keys.set_list(ACTIONS, &ids),
        }
    }
}

/// 读出来的一个文件，和看的是哪种语言。
struct Keys<'a> {
    file: KeyFile,
    locale: Option<&'a str>,
}

impl<'a> Keys<'a> {
    fn parse(text: &str, locale: Option<&'a str>) -> Result<Self, LauncherFileError> {
        let file = KeyFile::new();
        file.load_from_data(
            text,
            KeyFileFlags::KEEP_COMMENTS | KeyFileFlags::KEEP_TRANSLATIONS,
        )
        .map_err(|error| malformed(&error))?;
        Ok(Self { file, locale })
    }

    /// 显示的是哪一份就读、改哪一份：有这种语言的是 `Name[zh_CN]`，没有就是不分语言的 `Name`。
    fn shown(&self, group: &str, key: &str) -> String {
        let translated = self
            .locale
            .and_then(|locale| self.file.locale_for_key(group, key, Some(locale)));
        match translated {
            Some(locale) => format!("{key}[{locale}]"),
            None => key.to_owned(),
        }
    }

    fn text(&self, group: &str, key: &str) -> Result<String, LauncherFileError> {
        let key = self.shown(group, key);
        match self.file.string(group, &key) {
            Ok(value) => Ok(value.into()),
            Err(error) if error.matches(KeyFileError::KeyNotFound) => Ok(String::new()),
            // 引号写成了 `\"`、规范不认的很常见（有的桌面照样能启动），也显示出来让人改。
            Err(error) if error.matches(KeyFileError::InvalidValue) => {
                let raw = self.file.value(group, &key);
                Ok(kconfig_unescape(&raw.map_err(|error| malformed(&error))?))
            }
            Err(error) => Err(malformed(&error)),
        }
    }

    fn list(&self, key: &str) -> Result<Vec<String>, LauncherFileError> {
        let key = self.shown(DESKTOP_ENTRY, key);
        let entries: Vec<String> = match self.file.string_list(DESKTOP_ENTRY, &key) {
            Ok(entries) => entries.iter().map(ToString::to_string).collect(),
            Err(error) if error.matches(KeyFileError::KeyNotFound) => Vec::new(),
            Err(error) if error.matches(KeyFileError::InvalidValue) => {
                let raw = self.file.value(DESKTOP_ENTRY, &key);
                let raw = raw.map_err(|error| malformed(&error))?;
                raw.split(';').map(kconfig_unescape).collect()
            }
            Err(error) => return Err(malformed(&error)),
        };
        // 连着写了两个分号的，中间那个空的不算。
        let written = entries.into_iter().filter(|entry| !entry.is_empty());
        Ok(written.collect())
    }

    fn set_list(&self, key: &str, values: &[String]) -> Result<(), LauncherFileError> {
        let key = self.shown(DESKTOP_ENTRY, key);
        if values.is_empty() {
            return self.clear(DESKTOP_ENTRY, &key);
        }
        let raw: String = values.iter().map(|value| list_entry(value)).collect();
        self.file.set_value(DESKTOP_ENTRY, &key, &raw);
        Ok(())
    }

    fn change_text(
        &self,
        group: &str,
        key: &str,
        before: &str,
        after: &str,
    ) -> Result<(), LauncherFileError> {
        if before == after {
            return Ok(());
        }
        let key = self.shown(group, key);
        if after.is_empty() {
            return self.clear(group, &key);
        }
        self.file.set_string(group, &key, after);
        Ok(())
    }

    /// 清空时翻译的那一份留个空的：删掉的话会露出别的语言的。
    fn clear(&self, group: &str, shown_key: &str) -> Result<(), LauncherFileError> {
        if shown_key.ends_with(']') {
            self.file.set_value(group, shown_key, "");
            return Ok(());
        }
        match self.file.remove_key(group, shown_key) {
            // 存之前重新读的，这期间别的程序可能已经删了它。
            Err(error) if !error.matches(KeyFileError::KeyNotFound) => Err(malformed(&error)),
            _ => Ok(()),
        }
    }

    fn others(&self) -> Result<Vec<OtherKey>, LauncherFileError> {
        let known = |key: &str| {
            [EXEC, ACTIONS, "Type"].contains(&key)
                || TEXT_KEYS.iter().any(|(_, known)| *known == key)
                || LIST_KEYS.iter().any(|(_, known)| *known == key)
                || SWITCH_KEYS.iter().any(|(_, known)| *known == key)
        };
        let keys = self.file.keys(DESKTOP_ENTRY);
        let keys = keys.map_err(|error| malformed(&error))?;
        let untranslated = keys.iter().filter(|key| !key.ends_with(']'));
        untranslated
            .filter(|key| !known(key.as_str()))
            .map(|key| {
                let key = self.shown(DESKTOP_ENTRY, key);
                let value = self.file.value(DESKTOP_ENTRY, &key);
                let value = value.map_err(|error| malformed(&error))?.into();
                Ok(OtherKey { key, value })
            })
            .collect()
    }
}

/// `env 名字=值 … 命令` 拆成环境变量和命令；不是这样写的整行都是命令。
fn split_environment(line: &str) -> (&str, &str) {
    let whole = ("", line);
    let Some((program, rest)) = first_word(line) else {
        return whole;
    };
    if program != "env" && program != "/usr/bin/env" {
        return whole;
    }
    let mut command = rest;
    while let Some((_, after)) = first_word(command).filter(|(word, _)| is_assignment(word)) {
        command = after;
    }
    match command.is_empty() || command.len() == rest.len() {
        true => whole,
        false => (rest[..rest.len() - command.len()].trim_end(), command),
    }
}

fn only_assignments(environment: &str) -> bool {
    let mut left = environment.trim_start();
    while let Some((word, rest)) = first_word(left) {
        if !is_assignment(&word) {
            return false;
        }
        left = rest;
    }
    left.is_empty()
}

fn is_assignment(word: &str) -> bool {
    let name = word.split_once('=').map_or("", |(name, _)| name);
    let letter = |c: char| c.is_ascii_alphabetic() || c == '_';
    name.starts_with(letter) && name.chars().all(|c| letter(c) || c.is_ascii_digit())
}

/// 头一个词（去掉引号的）和它后面的。词到哪里完由切命令行的那一个说了算：引号没配上就再往后看。
fn first_word(line: &str) -> Option<(String, &str)> {
    let line = line.trim_start();
    let ends = line
        .match_indices(char::is_whitespace)
        .map(|(at, _)| at)
        .chain([line.len()]);
    ends.into_iter().find_map(|end| {
        let word = split_command_line(&line[..end]).ok()?.pop()?;
        Some((word, line[end..].trim_start()))
    })
}

/// 值里的分号写成 `\;`。
fn list_entry(value: &str) -> String {
    let escaped = value.replace('\\', r"\\").replace(';', r"\;");
    escaped + ";"
}

/// 改 `path` 这个启动器时存到哪里。系统的程序列表里的（装软件带来的，升级会换掉，多半也写不了）存成
/// 自己那份同名的，程序列表里它盖住系统的；别处的就是它自己。
pub fn launcher_destination(path: &Path) -> PathBuf {
    destination_among(path, &glib::system_data_dirs(), &glib::user_data_dir())
}

fn destination_among(path: &Path, system_data: &[PathBuf], user_data: &Path) -> PathBuf {
    let own = user_data.join("applications");
    if path.starts_with(&own) {
        return path.to_path_buf();
    }
    let Some(listed) = system_data
        .iter()
        .find_map(|folder| path.strip_prefix(folder.join("applications")).ok())
    else {
        return path.to_path_buf();
    };
    // 子文件夹里的程序，标识是把 `/` 换成 `-`：放在自己那边最外层、叫这个名字才盖得住。
    let mut name = std::ffi::OsString::new();
    for part in listed {
        if !name.is_empty() {
            name.push("-");
        }
        name.push(part);
    }
    own.join(name)
}

fn malformed(error: &glib::Error) -> LauncherFileError {
    LauncherFileError::Malformed(error.message().to_owned())
}

#[cfg(test)]
#[path = "launcher_file_tests.rs"]
mod tests;
