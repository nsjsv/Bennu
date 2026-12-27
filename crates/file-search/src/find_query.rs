//! 带筛选的搜索写法（超级框的文件模式 `f:`、智能文件夹）：字分成要找的词和筛选。筛选的选项就是
//! 搜索页下拉框里那些，读出来的就是搜索页用的那个 `SearchFilterPresetState`；真正的查询条件由它的
//! `query_filters_at` 算，和搜索页一套，写错的大小也在那里报。主程序和文件选择窗口读同一份，存下的
//! 智能文件夹在两边找到的一样。

use bennu_localization::tr;
use chrono::Local;

use crate::filter_presets::{
    SearchDatePreset, SearchEntryTypePreset, SearchFilterPresetState, SearchSizePreset,
};
use crate::SearchFilters;

#[derive(Debug, Clone, PartialEq)]
pub struct FindQuery {
    pub terms: String,
    /// 交给搜索页的筛选。
    pub filters: SearchFilterPresetState,
    /// 拿去查索引的条件（读的时候用“现在”算好）。
    pub search_filters: SearchFilters,
}

impl FindQuery {
    /// 搜索模式顺带查的：整段字都是名字，不读筛选。
    pub fn names(text: &str) -> Self {
        Self {
            terms: text.to_owned(),
            filters: SearchFilterPresetState::default(),
            search_filters: SearchFilters::default(),
        }
    }

    /// 能拿去查索引：有词，或者筛选自己就能搜（`标签:工作`）。只读条件的地方（自动规则逐个
    /// 比对文件）不问这个，只有筛选也照样用。
    pub fn finds_something(&self) -> bool {
        !self.terms.is_empty() || self.filters.searches_without_terms()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FilterKey {
    Type,
    Time,
    Size,
    Tag,
}

impl FilterKey {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "类型" | "type" => Self::Type,
            "时间" | "time" | "date" => Self::Time,
            "大小" | "size" => Self::Size,
            "标签" | "tag" | "tags" => Self::Tag,
            _ => return None,
        })
    }
}

/// 英文和中文的写法，界面是什么语言都认（键也是两种都认）；当前语言的说法是 `label()`。
fn type_keywords(preset: SearchEntryTypePreset) -> &'static [&'static str] {
    match preset {
        SearchEntryTypePreset::Spreadsheets => &["spreadsheets", "表格"],
        SearchEntryTypePreset::Video => &["video", "视频"],
        SearchEntryTypePreset::Images => &["images", "图片"],
        SearchEntryTypePreset::Text => &["text", "文本"],
        SearchEntryTypePreset::Documents => &["documents", "文档"],
        SearchEntryTypePreset::Folders => &["folders", "文件夹"],
        SearchEntryTypePreset::Audio => &["audio", "音频"],
        SearchEntryTypePreset::Pdf => &["pdf"],
        SearchEntryTypePreset::Files => &["files", "文件"],
        SearchEntryTypePreset::Archives => &["archives", "压缩包"],
        SearchEntryTypePreset::Links => &["links", "链接"],
    }
}

/// 英文和中文的短写法，界面是什么语言都认；当前语言的完整说法是 `label()`。
fn date_keywords(preset: SearchDatePreset) -> &'static [&'static str] {
    match preset {
        SearchDatePreset::Any => &[],
        SearchDatePreset::Today => &["today", "今天"],
        SearchDatePreset::Yesterday => &["yesterday", "昨天"],
        SearchDatePreset::PastSevenDays => &["7d", "7天", "week"],
        SearchDatePreset::PastThirtyDays => &["30d", "30天", "month"],
        SearchDatePreset::PastYear => &["1y", "一年", "year"],
    }
}

/// 比较用：折叠大小写和全角，去掉空格（“近 7 天”和“近7天”一样）。
fn squeezed(text: &str) -> String {
    fold(text)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect()
}

/// `键:值`，键是认得的筛选名时才算筛选，其余的字（比如 `C:`）都是要找的词。
fn split_filter(word: &str) -> Option<(FilterKey, &str)> {
    let (at, colon) = word
        .char_indices()
        .find(|(_, character)| matches!(character, ':' | '：'))?;
    let key = FilterKey::named(&fold(&word[..at]))?;
    Some((key, &word[at + colon.len_utf8()..]))
}

pub fn read_find_query(text: &str) -> Result<FindQuery, String> {
    let mut terms = Vec::new();
    let mut filters = SearchFilterPresetState::default();
    for word in text.split_whitespace() {
        let Some((key, value)) = split_filter(word) else {
            terms.push(word);
            continue;
        };
        match key {
            FilterKey::Type => {
                for part in value.split([',', '，']).filter(|part| !part.is_empty()) {
                    let preset = type_preset(part)?;
                    if !filters.entry_type_is_selected(preset) {
                        filters.toggle_entry_type(preset);
                    }
                }
            }
            FilterKey::Time => filters.date_preset = date_preset(value)?,
            // 几个标签都要有：`标签:工作,发票`。
            FilterKey::Tag => {
                for part in value.split([',', '，']).filter(|part| !part.is_empty()) {
                    let name = file_core::TagName::parse(part).map_err(tag_name_error_text)?;
                    // 只写了名字：哪种颜色的都算。
                    let tag = crate::TagFilter {
                        name: name.as_str().to_owned(),
                        color: None,
                    };
                    filters.tags.want(tag);
                }
            }
            FilterKey::Size => {
                let (min, max) = size_bounds(value)?;
                filters.select_size_preset(SearchSizePreset::Custom);
                filters.custom_size_min = min.to_owned();
                filters.custom_size_max = max.to_owned();
            }
        }
    }
    let search_filters = filters.query_filters_at(Local::now())?;
    Ok(FindQuery {
        terms: terms.join(" "),
        filters,
        search_filters,
    })
}

/// 写法里 `标签:` 后面的名字，`renamed` 给了新名字的换掉，别的字原样。有空白的名字这种写法写不出来，那一个照旧。
pub fn rename_query_tags(
    text: &str,
    renamed: impl Fn(&file_core::TagName) -> Option<file_core::TagName>,
) -> String {
    let renamed_part = |part: &str| {
        let name = file_core::TagName::parse(part).ok()?;
        renamed(&name).filter(|new| !new.as_str().contains(char::is_whitespace))
    };
    text.split_inclusive(char::is_whitespace)
        .map(|word| {
            let Some((FilterKey::Tag, value)) = split_filter(word.trim_end()) else {
                return word.to_owned();
            };
            let key = &word[..word.trim_end().len() - value.len()];
            let parts: String = value
                .split_inclusive([',', '，'])
                .map(|part| {
                    let written = part.trim_end_matches([',', '，']);
                    match renamed_part(written) {
                        Some(new) => format!("{}{}", new.as_str(), &part[written.len()..]),
                        None => part.to_owned(),
                    }
                })
                .collect();
            format!("{key}{parts}{}", &word[word.trim_end().len()..])
        })
        .collect()
}

fn type_preset(value: &str) -> Result<SearchEntryTypePreset, String> {
    let wanted = squeezed(value);
    SearchEntryTypePreset::ALL
        .into_iter()
        .find(|preset| {
            squeezed(&preset.label()) == wanted || type_keywords(*preset).contains(&wanted.as_str())
        })
        .ok_or_else(|| {
            let choices = SearchEntryTypePreset::ALL
                .into_iter()
                .map(SearchEntryTypePreset::label)
                .collect::<Vec<_>>()
                .join(" ");
            tr!("Unknown type “%1”. You can use: %2", value, choices)
        })
}

fn date_preset(value: &str) -> Result<SearchDatePreset, String> {
    let wanted = squeezed(value);
    SearchDatePreset::ALL
        .into_iter()
        .filter(|preset| *preset != SearchDatePreset::Any)
        .find(|preset| {
            squeezed(&preset.label()) == wanted || date_keywords(*preset).contains(&wanted.as_str())
        })
        .ok_or_else(|| {
            tr!(
                "Unknown time “%1”. You can use: %2",
                value,
                "today yesterday 7d 30d 1y"
            )
        })
}

/// `>10m` 至少、`<1g` 不到、`10m-1g` 之间。单位由搜索页的大小读法认。
fn size_bounds(value: &str) -> Result<(&str, &str), String> {
    if let Some(min) = value.strip_prefix('>') {
        return Ok((min, ""));
    }
    if let Some(max) = value.strip_prefix('<') {
        return Ok(("", max));
    }
    value
        .split_once('-')
        .filter(|(min, max)| !min.is_empty() && !max.is_empty())
        .ok_or_else(|| tr!("Write sizes like >10m, <1g or 10m-1g"))
}

/// 比较用的写法：小写，全角的 ASCII 字符和全角空格换成半角，中文输入法下打出来的也能匹配。
pub fn fold(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            '\u{3000}' => ' ',
            '\u{ff01}'..='\u{ff5e}' => {
                char::from_u32(character as u32 - 0xfee0).unwrap_or(character)
            }
            other => other,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// 标签名写得不对时给人看的说明（编辑标签、`标签:` 筛选共用）。
pub fn tag_name_error_text(error: file_core::TagNameError) -> String {
    match error {
        file_core::TagNameError::Empty => tr!("Type a tag name"),
        file_core::TagNameError::ContainsComma => tr!("A tag name can't contain a comma"),
        file_core::TagNameError::ContainsControl => {
            tr!("A tag name can't contain line breaks or control characters")
        }
        file_core::TagNameError::TooLong => tr!("This tag name is too long"),
    }
}

#[cfg(test)]
mod tests {
    use file_core::TagName;

    use super::rename_query_tags;

    /// 只换标签的名字，别的字、逗号、空白都原样；换成带空白的名字写不出来，照旧。
    #[test]
    fn renaming_a_tag_in_a_search_leaves_the_rest_as_typed() {
        let to = |new: &'static str| {
            move |name: &TagName| (name.key() == "工作").then(|| TagName::parse(new).unwrap())
        };
        let query = "工作  报告 标签:工作，发票 tag:工作,旅行";
        assert_eq!(
            rename_query_tags(query, to("公司/项目")),
            "工作  报告 标签:公司/项目，发票 tag:公司/项目,旅行"
        );
        assert_eq!(rename_query_tags(query, to("新 公司")), query);
    }
}
