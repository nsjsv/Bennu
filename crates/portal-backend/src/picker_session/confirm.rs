//! 确认/覆盖/取消的收尾路径：OpenFile 按选中集回发路径，SaveFile 按
//! 名字定目标（已存在则进入两步覆盖确认），SaveFiles 批量定目标，取
//! 消统一回 Cancelled。从 mod.rs 拆出以守住其 800 行上限。

use std::path::{Path, PathBuf};

use bennu_localization::tr;
use bennu_theme::address_bar::typed_path;

use super::scan::DirectoryListing;
use super::{PickerLocation, PickerSession, SessionEffect};
use crate::dbus_file_chooser::{PickerResolution, ResolutionPayload};
use crate::picker_request::{FilePattern, FilterRule, PickerKind};

/// 扩展名自动补全：只在激活规则的第一个 `*.ext` 型 glob 能确定唯一
/// 扩展名时追加（PRD R1）。MIME 模式不映射扩展名；用户已带扩展名
/// （`Path::extension` 语义）尊重用户输入。已知边角（接受）：
/// `.bashrc` 无扩展名会被补成 `.bashrc.png`；`photo.` 的空扩展名按
/// "已有"处理不改写。
fn complete_extension(name: &str, rule: Option<&FilterRule>) -> String {
    let Some(rule) = rule else {
        return name.to_string();
    };
    if Path::new(name).extension().is_some() {
        return name.to_string();
    }
    for pattern in &rule.patterns {
        let FilePattern::Glob(glob) = pattern else {
            continue;
        };
        // `*` 后必须紧跟 `.`，ext 内不得再有通配符，才能保证唯一扩
        // 展名；`*.tar.gz` 解析出 "tar.gz" 直接追加即正确。
        let Some(ext) = glob
            .strip_prefix('*')
            .and_then(|rest| rest.strip_prefix('.'))
        else {
            continue;
        };
        if ext.contains(['*', '?', '[']) {
            continue;
        }
        return format!("{name}.{ext}");
    }
    name.to_string()
}

/// 点了保存却先停下的：对这几个地方说的，等用户再点一次或者改。
#[derive(Debug)]
pub(super) struct SaveHold {
    targets: Vec<PathBuf>,
    pub(super) reason: SaveHoldReason,
}

#[derive(Debug)]
pub(super) enum SaveHoldReason {
    /// 这些已经有了：再点一次就是答应覆盖。
    Overwrites(Vec<PathBuf>),
    /// 存不进去，为什么。
    Impossible(String),
}

/// 交出去之前要看盘的：断着的网络盘不答，在界面线程上看，这个和别的程序的选择窗都定住了，连取消都按不了。
#[derive(Debug, Clone)]
pub(crate) enum UncheckedAnswer {
    /// 选文件夹时什么都没选。还没读出来的可能根本不存在。
    Folder(PathBuf),
    Save(SaveTargets),
}

/// 点「保存」那一刻要存到哪。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SaveTargets {
    /// 名字框里写的地方，还没补扩展名。
    typed: Option<PathBuf>,
    files: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub(crate) enum CheckedAnswer {
    Folder {
        folder: PathBuf,
        exists: bool,
    },
    Save {
        asked: SaveTargets,
        found: FoundThere,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum FoundThere {
    /// 名字框里写的是已有的文件夹。
    TypedFolder(PathBuf),
    /// 要存的里面哪些已经有了；存不进去的话是为什么。
    Files(Result<Vec<PathBuf>, String>),
}

pub(crate) async fn check_answer(unchecked: UncheckedAnswer) -> CheckedAnswer {
    match unchecked {
        UncheckedAnswer::Folder(folder) => CheckedAnswer::Folder {
            exists: is_folder(&folder).await,
            folder,
        },
        UncheckedAnswer::Save(asked) => {
            let found = match &asked.typed {
                Some(typed) if is_folder(typed).await => FoundThere::TypedFolder(typed.clone()),
                Some(_) | None => FoundThere::Files(already_there(&asked.files).await),
            };
            CheckedAnswer::Save { asked, found }
        }
    }
}

async fn is_folder(path: &Path) -> bool {
    tokio::fs::metadata(path)
        .await
        .is_ok_and(|metadata| metadata.is_dir())
}

/// 里面哪些已经有了；有一个存不进去（没有那个文件夹、名字太长、进不去）就说为什么：交出去的话只有别的程序知道写不成。
async fn already_there(targets: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut taken = Vec::new();
    for target in targets {
        match tokio::fs::metadata(target).await {
            Ok(_) => taken.push(target.clone()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => match target.parent() {
                Some(folder) if !is_folder(folder).await => {
                    return Err(tr!("There is no folder “%1”", folder.display()));
                }
                Some(_) | None => {}
            },
            Err(error) => return Err(tr!("Cannot save here: %1", error)),
        }
    }
    Ok(taken)
}

impl PickerSession {
    /// 选文件夹时什么都没选 = 选当前所在的（多栏 = 焦点栏）。回收站不是文件夹；读不了的（地址打错了）不能选。
    pub(super) fn folder_itself(&self) -> Option<&Path> {
        match self.column_source(self.scope_index()) {
            DirectoryListing::Failed(_) => None,
            DirectoryListing::Pending | DirectoryListing::Ready(_) => self.target_directory(),
        }
    }

    pub(crate) fn confirm(&mut self) -> SessionEffect {
        if self.conversion_running() {
            return SessionEffect::None;
        }
        if let Some(SaveHold {
            targets,
            reason: SaveHoldReason::Overwrites(_),
        }) = self.save_hold.take()
        {
            return self.reply_confirmed(targets);
        }
        match &self.kind {
            PickerKind::OpenFile { directory, .. } => {
                let paths = self.selected_paths();
                if paths.is_empty() {
                    return match self.folder_itself().filter(|_| *directory) {
                        Some(folder) => SessionEffect::CheckAnswer(UncheckedAnswer::Folder(
                            folder.to_path_buf(),
                        )),
                        None => SessionEffect::None,
                    };
                }
                // 格式不合调用方规则的先转换，转完再交回（见 conversion 子模块）。
                if let Some(conversion) = self.begin_conversion(&paths) {
                    return conversion;
                }
                self.reply_confirmed(paths)
            }
            PickerKind::SaveFile { .. } | PickerKind::SaveFiles { .. } => {
                let asked = self.asked_targets();
                // 没地方存（回收站、空名字）：按钮已经禁用，这里拦住名字框里的回车。
                if asked.typed.is_none() && asked.files.is_empty() {
                    return SessionEffect::None;
                }
                SessionEffect::CheckAnswer(UncheckedAnswer::Save(asked))
            }
        }
    }

    /// 等的时候改了名字、换了文件夹、又选了别的，就不是现在要交的了，回信不算。
    pub(super) fn accept_checked_answer(&mut self, checked: CheckedAnswer) -> SessionEffect {
        match checked {
            CheckedAnswer::Folder { folder, exists } => {
                let still_asked = self.selected_paths().is_empty()
                    && self.folder_itself() == Some(folder.as_path());
                match exists && still_asked {
                    true => self.reply_confirmed(vec![folder]),
                    false => SessionEffect::None,
                }
            }
            CheckedAnswer::Save { asked, .. } if asked != self.asked_targets() => {
                SessionEffect::None
            }
            // 进去、名字框清空，不是要覆盖它。
            CheckedAnswer::Save {
                found: FoundThere::TypedFolder(folder),
                ..
            } => {
                self.name_input.clear();
                self.begin_navigation(PickerLocation::Directory(folder))
            }
            CheckedAnswer::Save {
                asked: SaveTargets { files: targets, .. },
                found: FoundThere::Files(found),
            } => {
                let reason = match found {
                    Ok(taken) if taken.is_empty() && !targets.is_empty() => {
                        return self.reply_confirmed(targets)
                    }
                    Ok(taken) if taken.is_empty() => return SessionEffect::None,
                    Ok(taken) => SaveHoldReason::Overwrites(taken),
                    Err(problem) => SaveHoldReason::Impossible(problem),
                };
                self.save_hold = Some(SaveHold { targets, reason });
                SessionEffect::None
            }
        }
    }

    fn asked_targets(&self) -> SaveTargets {
        SaveTargets {
            typed: self.typed_target(),
            files: self.save_targets(),
        }
    }

    /// 名字框里写的地方：可以带路径（`~/…`、`子文件夹/名字`、绝对路径），和地址栏同样解析。
    fn typed_target(&self) -> Option<PathBuf> {
        match self.kind {
            PickerKind::SaveFile { .. } => {
                typed_path(&self.name_input, self.target_directory(), &self.home_dir)
            }
            PickerKind::SaveFiles { .. } | PickerKind::OpenFile { .. } => None,
        }
    }

    /// 现在点保存会存到哪：名字补上格式的扩展名；调用方给的一串名字照原样放进眼前的文件夹。
    fn save_targets(&self) -> Vec<PathBuf> {
        match (&self.kind, self.target_directory()) {
            (PickerKind::OpenFile { .. }, _) | (_, None) => Vec::new(),
            (PickerKind::SaveFile { .. }, Some(_)) => self
                .typed_target()
                .and_then(|typed| {
                    let name = typed.file_name()?.to_string_lossy();
                    let completed = complete_extension(&name, self.active_filter.active_rule());
                    Some(typed.with_file_name(completed))
                })
                .into_iter()
                .collect(),
            (PickerKind::SaveFiles { default_names }, Some(directory)) => default_names
                .iter()
                .map(|name| directory.join(name))
                .collect(),
        }
    }

    /// 问的、说的都是那几个地方：名字、文件夹、格式随便哪样变了，存的就不是那里，不能还当用户答应过。
    pub(super) fn drop_outdated_save_hold(&mut self) {
        if self
            .save_hold
            .as_ref()
            .is_some_and(|hold| hold.targets != self.save_targets())
        {
            self.save_hold = None;
        }
    }

    pub(super) fn reply_confirmed(&mut self, paths: Vec<PathBuf>) -> SessionEffect {
        if let Some(reply) = self.reply.take() {
            let payload = ResolutionPayload {
                paths: paths.clone(),
                choices: self.selected_choices_for_reply(),
                current_filter: self.active_filter.active_rule().cloned(),
            };
            let _ = reply.send(PickerResolution::Confirmed(payload));
        }
        SessionEffect::Confirmed(paths)
    }

    pub(crate) fn finish_cancelled(&mut self) -> SessionEffect {
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(PickerResolution::Cancelled);
        }
        SessionEffect::Dismissed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(patterns: Vec<FilePattern>) -> FilterRule {
        FilterRule {
            name: "测试".to_string(),
            patterns,
        }
    }

    #[test]
    fn no_rule_or_mime_or_wildcard_ext_left_untouched() {
        // 无过滤规则：不补。
        assert_eq!(complete_extension("照片", None), "照片");
        // MIME 模式不映射扩展名。
        let mime = rule(vec![FilePattern::Mime("image/png".to_string())]);
        assert_eq!(complete_extension("照片", Some(&mime)), "照片");
        // `*.*` / 带通配符的 ext 无法确定唯一扩展名，不补。
        let wildcards = rule(vec![
            FilePattern::Glob("*.*".to_string()),
            FilePattern::Glob("*.p*g".to_string()),
            FilePattern::Glob("*.p[n]g".to_string()),
        ]);
        assert_eq!(complete_extension("照片", Some(&wildcards)), "照片");
        // MIME 在前也跳过，继续找后面的 glob。
        let mixed = rule(vec![
            FilePattern::Mime("image/png".to_string()),
            FilePattern::Glob("*.png".to_string()),
        ]);
        assert_eq!(complete_extension("照片", Some(&mixed)), "照片.png");
    }

    #[test]
    fn existing_extension_is_respected() {
        let png = rule(vec![FilePattern::Glob("*.png".to_string())]);
        assert_eq!(complete_extension("照片.bmp", Some(&png)), "照片.bmp");
        // "photo." 的空扩展名按已有处理（接受此边角）。
        assert_eq!(complete_extension("照片.", Some(&png)), "照片.");
    }

    #[test]
    fn first_parseable_glob_wins_including_multi_dot() {
        // 多模式取第一个可解析扩展名的 glob。
        let multi = rule(vec![
            FilePattern::Glob("*.jpe?g".to_string()),
            FilePattern::Glob("*.png".to_string()),
        ]);
        assert_eq!(complete_extension("照片", Some(&multi)), "照片.png");
        // `*.tar.gz`：ext "tar.gz" 直接追加。
        let tar = rule(vec![FilePattern::Glob("*.tar.gz".to_string())]);
        assert_eq!(complete_extension("包", Some(&tar)), "包.tar.gz");
        assert_eq!(complete_extension("包.tar", Some(&tar)), "包.tar");
    }
}
