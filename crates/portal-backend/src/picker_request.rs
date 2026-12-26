//! FileChooser 请求规格：从 D-Bus `a{sv}` options 解析出选择窗口所需的
//! 全部决策参数。解析失败的单个 option 按协议前向兼容原则忽略，不使整个
//! 请求失败。

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use zbus::zvariant::Value;

/// 调用方给出的文件名过滤规则中的一条匹配模式。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FilePattern {
    /// type 0：glob 通配（如 `*.png`），按文件名匹配。
    Glob(String),
    /// type 1：MIME 类型（如 `image/png`、`image/*`）。
    Mime(String),
}

/// 一组具名过滤规则（如"图片"= *.png;*.jpg）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FilterRule {
    pub(crate) name: String,
    pub(crate) patterns: Vec<FilePattern>,
}

/// 请求决定的选择模式。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PickerKind {
    OpenFile {
        multiple: bool,
        directory: bool,
    },
    SaveFile {
        default_name: Option<String>,
    },
    /// 批量保存：调用方经 `files`（`aay`，文件名的原始字节，不一定是 UTF-8）传入文件名列表，
    /// 用户只选目标目录。名字列表是调用方资产，本端永不修改；列表为空时确认按钮禁用（与
    /// SaveFile 空输入一致）。
    SaveFiles {
        default_names: Vec<OsString>,
    },
}

impl PickerKind {
    /// 窗口标题缺省值：调用方未提供 title（空串/纯空白归一化为 None）时的兜底。
    pub(crate) fn default_title(&self) -> String {
        match self {
            PickerKind::OpenFile {
                directory: true, ..
            } => bennu_localization::tr!("Choose a Folder"),
            PickerKind::OpenFile { .. } => bennu_localization::tr!("Choose a File"),
            PickerKind::SaveFile { .. } | PickerKind::SaveFiles { .. } => {
                bennu_localization::tr!("Save As")
            }
        }
    }
}

/// 一次 FileChooser 请求解析出的完整规格。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickerRequestSpec {
    pub(crate) kind: PickerKind,
    pub(crate) accept_label: Option<String>,
    /// 调用方 title 入参；协议里空串等价未提供，归一化为 None 走默认
    /// 标题；纯空白串视同空串处理。仅作窗口标题显示，不参与选择语义。
    pub(crate) title: Option<String>,
    pub(crate) filters: Vec<FilterRule>,
    pub(crate) active_filter: Option<usize>,
    /// 调用方通过 `current_folder` 指定的起始目录。
    pub(crate) start_folder: Option<PathBuf>,
    /// 调用方 `choices` 选项（下拉/复选）；三种模式都解析，选中值由
    /// 会话簿记，确认时按请求顺序回传。
    pub(crate) choices: Vec<PickerChoice>,
}

/// 调用方经 `choices`（协议 `a(ssa(ss)s)`）传入的单个选项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickerChoice {
    pub(crate) id: String,
    pub(crate) label: String,
    /// (value, label)；空 = 协议 boolean 形态（复选框，值恒为
    /// "true"/"false"）。
    pub(crate) options: Vec<(String, String)>,
    /// 选中值：初值 = 调用方 current_value；不在 options 里仍保留，
    /// 原样回传由调用方裁决。
    pub(crate) selected: String,
}

impl PickerRequestSpec {
    /// 从 D-Bus options 容器解析。`kind_seed` 由调用来源（OpenFile/SaveFile）
    /// 决定；options 只补充该来源允许的标志。`title` 来自方法入参而非
    /// options（协议的 title 是独立位置参数）。
    pub(crate) fn from_options(
        kind_seed: PickerKind,
        title: &str,
        options: &HashMap<String, Value<'_>>,
    ) -> Self {
        let mut spec = PickerRequestSpec {
            kind: kind_seed,
            accept_label: None,
            title: (!title.trim().is_empty()).then(|| title.to_string()),
            filters: Vec::new(),
            active_filter: None,
            start_folder: None,
            choices: Vec::new(),
        };

        for (key, value) in options {
            match key.as_str() {
                "accept_label" => {
                    spec.accept_label = value_as_str(value).map(|label| without_mnemonic(&label));
                }
                "handle_token" => {}
                "modal" => {}
                _ => {}
            }
        }

        match &mut spec.kind {
            PickerKind::OpenFile {
                multiple,
                directory,
            } => {
                for (key, value) in options {
                    match key.as_str() {
                        "multiple" => {
                            if let Some(flag) = value_as_bool(value) {
                                *multiple = flag;
                            }
                        }
                        "directory" => {
                            if let Some(flag) = value_as_bool(value) {
                                *directory = flag;
                            }
                        }
                        _ => {}
                    }
                }
            }
            PickerKind::SaveFile { default_name } => {
                if let Some(name) = options
                    .get("current_name")
                    .and_then(value_as_str)
                    .and_then(|name| suggested_file_name(&name))
                {
                    *default_name = Some(name);
                }
            }
            PickerKind::SaveFiles { default_names } => {
                if let Some(value) = options.get("files") {
                    *default_names = file_names_from_value(value);
                }
            }
        }

        // 顺序敏感：current_filter 的索引解析依赖 filters 先就位，
        // 因此这两项不能跟随 HashMap 的随机迭代顺序。
        if let Some(value) = options.get("filters") {
            spec.filters = parse_filters(value);
        }
        if let Some(value) = options.get("current_filter") {
            spec.active_filter = parse_filters(value)
                .first()
                .and_then(|first| spec.filters.iter().position(|rule| rule == first));
        }
        if let Some(value) = options.get("current_folder") {
            spec.start_folder = value_as_path(value);
        }
        // “另存已有文件”：起始文件夹和名字都取自它，压过 current_folder 与 current_name。
        if let PickerKind::SaveFile { default_name } = &mut spec.kind {
            let existing = options.get("current_file").and_then(value_as_path);
            if let Some((folder, name)) = existing
                .as_deref()
                .and_then(|file| Some((file.parent()?, file.file_name()?)))
            {
                spec.start_folder = Some(folder.to_path_buf());
                *default_name = Some(name.to_string_lossy().into_owned());
            }
        }
        if let Some(value) = options.get("choices") {
            spec.choices = parse_choices(value);
        }

        spec
    }
}

/// 按钮文字里标快捷键的 `_`（`_Open`、`打开(_O)`，协议允许带）不显示；`__` 是字面的一个。
fn without_mnemonic(label: &str) -> String {
    let mut shown = String::with_capacity(label.len());
    let mut rest = label;
    while let Some(at) = rest.find('_') {
        let (before, marked) = rest.split_at(at);
        let mut after = marked["_".len()..].chars();
        let key = after.next();
        // 汉字按钮把快捷键另写在括号里，整个括号都不要。
        match before.strip_suffix('(') {
            Some(before) if after.next() == Some(')') => {
                shown.push_str(before);
                rest = after.as_str();
            }
            Some(_) | None => {
                shown.push_str(before);
                shown.extend(key);
                rest = &marked["_".len() + key.map_or(0, char::len_utf8)..];
            }
        }
    }
    shown + rest
}

/// `s` 型 option 取值；其他类型忽略。
fn value_as_str(value: &Value<'_>) -> Option<String> {
    match value {
        Value::Str(text) => Some(text.to_string()),
        _ => None,
    }
}

/// `b` 型 option 取值；其他类型忽略。
fn value_as_bool(value: &Value<'_>) -> Option<bool> {
    match value {
        Value::Bool(flag) => Some(*flag),
        _ => None,
    }
}

/// SaveFiles 的 `files`（`aay`，每个以 `\0` 结尾）：逐条只取最后一段、丢掉空的（同
/// [`suggested_file_name`]）。协议里这一项叫 `files`；原来读的是不存在的 `current_names`（as），
/// 永远拿不到名字，一次保存多个文件时点保存没反应（2026-12-07）。按字节转，不要求 UTF-8。
fn file_names_from_value(value: &Value<'_>) -> Vec<OsString> {
    let Value::Array(array) = unwrap_variant(value) else {
        return Vec::new();
    };
    array
        .iter()
        .filter_map(value_as_os_string)
        .filter_map(|name| {
            Path::new(&name)
                .file_name()
                .filter(|base| !base.is_empty())
                .map(OsString::from)
        })
        .collect()
}

/// 调用方建议的文件名只取最后一段：协议说它是文件名，带上 `../` 就能让保存位置跑出界面上
/// 显示的文件夹。用户自己在名字框里输的路径不经过这里，照样能用。
fn suggested_file_name(name: &str) -> Option<String> {
    let base = Path::new(name).file_name()?.to_string_lossy().into_owned();
    (!base.is_empty()).then_some(base)
}

/// 路径型 option：只认绝对路径，防止把杂项字符串误当目录。
fn value_as_path(value: &Value<'_>) -> Option<PathBuf> {
    let path = PathBuf::from(value_as_os_string(value)?);
    path.is_absolute().then_some(path)
}

/// 路径、文件名：协议给 `ay`，是以 `\0` 结尾的原始字节（GTK、ashpd 都带这个 `\0`），按字节转，
/// 不要求是 UTF-8；`s` 也接受。
fn value_as_os_string(value: &Value<'_>) -> Option<OsString> {
    use std::os::unix::ffi::OsStringExt;
    match unwrap_variant(value) {
        Value::Str(text) => Some(OsString::from(text.as_str())),
        Value::Array(array) => {
            let mut bytes = array
                .iter()
                .map(|item| match item {
                    Value::U8(byte) => Some(*byte),
                    _ => None,
                })
                .collect::<Option<Vec<u8>>>()?;
            if bytes.last() == Some(&0) {
                bytes.pop();
            }
            Some(OsString::from_vec(bytes))
        }
        _ => None,
    }
}

/// 解析 `choices`（`a(ssa(ss)s)`）。畸形条目跳过（与 filters 同策略：
/// 单个解析失败不使整个请求失败）。
fn parse_choices(value: &Value<'_>) -> Vec<PickerChoice> {
    let Value::Array(array) = unwrap_variant(value) else {
        return Vec::new();
    };
    array
        .iter()
        .filter_map(|item| match unwrap_variant(item) {
            Value::Structure(structure) => picker_choice_from_structure(structure),
            _ => None,
        })
        .collect()
}

fn picker_choice_from_structure(structure: &zbus::zvariant::Structure<'_>) -> Option<PickerChoice> {
    let fields = structure.fields();
    if fields.len() != 4 {
        return None;
    }
    let id = value_as_str(unwrap_variant(&fields[0]))?;
    if id.is_empty() {
        return None;
    }
    let label = value_as_str(unwrap_variant(&fields[1]))?;
    let Value::Array(options_array) = unwrap_variant(&fields[2]) else {
        return None;
    };
    let options = options_array
        .iter()
        .filter_map(|option| match unwrap_variant(option) {
            Value::Structure(option_structure) => {
                let option_fields = option_structure.fields();
                if option_fields.len() != 2 {
                    return None;
                }
                Some((
                    value_as_str(unwrap_variant(&option_fields[0]))?,
                    value_as_str(unwrap_variant(&option_fields[1]))?,
                ))
            }
            _ => None,
        })
        .collect();
    let selected = value_as_str(unwrap_variant(&fields[3]))?;
    Some(PickerChoice {
        id,
        label,
        options,
        selected,
    })
}

/// 解析 `a(sa(us))` 形态的过滤器列表；`current_filter` 是其单元素退化
/// `(sa(us))`，同一解析器复用：非数组包裹即视为单条。结构不符时返回空，
/// 由调用方按"无过滤"处理。
/// `a{sv}` 取值与 av 数组都可能把真实值包在 variant 里；解包后再匹配。
fn unwrap_variant<'a>(value: &'a Value<'_>) -> &'a Value<'a> {
    match value {
        Value::Value(inner) => unwrap_variant(inner),
        other => other,
    }
}

fn parse_filters(value: &Value<'_>) -> Vec<FilterRule> {
    match unwrap_variant(value) {
        Value::Array(array) => array
            .iter()
            .filter_map(|item| match unwrap_variant(item) {
                Value::Structure(structure) => filter_rule_from_structure(structure),
                _ => None,
            })
            .collect::<Vec<_>>(),
        Value::Structure(structure) => filter_rule_from_structure(structure).into_iter().collect(),
        _ => Vec::new(),
    }
}

fn filter_rule_from_structure(structure: &zbus::zvariant::Structure<'_>) -> Option<FilterRule> {
    let fields = structure.fields();
    if fields.len() != 2 {
        return None;
    }
    let name = value_as_str(unwrap_variant(&fields[0]))?;
    let Value::Array(patterns) = unwrap_variant(&fields[1]) else {
        return None;
    };
    let mut parsed = Vec::new();
    for pattern in patterns.iter() {
        let Value::Structure(pattern_structure) = unwrap_variant(pattern) else {
            continue;
        };
        let pattern_fields = pattern_structure.fields();
        if pattern_fields.len() != 2 {
            continue;
        }
        // 协议的模式类型码是 `u`（u32）：真实调用方按 (sa(us)) 发送，
        // zvariant 反序列化为 Value::U32；之前的 Value::U8 分支对应 D-Bus
        // `y`，只会匹配协议外的字节型载荷，导致真实过滤器被整条丢弃。
        let kind = match unwrap_variant(&pattern_fields[0]) {
            Value::U32(0) => FilePattern::Glob,
            Value::U32(1) => FilePattern::Mime,
            _ => continue,
        };
        let Some(text) = value_as_str(unwrap_variant(&pattern_fields[1])) else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        parsed.push(kind(text));
    }
    if parsed.is_empty() {
        return None;
    }
    Some(FilterRule {
        name,
        patterns: parsed,
    })
}

#[cfg(test)]
#[path = "picker_request/tests.rs"]
mod tests;
