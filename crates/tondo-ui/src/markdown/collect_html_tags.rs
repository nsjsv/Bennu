//! 一段 HTML 切成标签和字：每个标签是什么（[`Role`]）、字里的空白和实体怎么显示、在原文里的哪里（[`Excerpt`]）。

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use html5gum::{DefaultEmitter, HtmlString, Spanned, Token, Tokenizer};

use super::super::super::document::{InlinePicture, Side};
use super::super::Format;
use crate::units::Align;

/// 一格最多横跨几列：再多也排不下，写错的数字不当真。
const MOST_COLUMNS: usize = 64;
/// 实体（`&hellip;`）最长多少字节：再往后没有分号的 `&` 就是一个字。
const LONGEST_ENTITY: usize = 40;

type Attributes = BTreeMap<HtmlString, Spanned<HtmlString>>;

/// 一个标签是什么。
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Role {
    Format(Format),
    Break,
    Picture(InlinePicture),
    Rule,
    /// 另起一段。
    Division,
    Heading(u8),
    Quote,
    /// 有序的是从几开始。
    List(Option<u64>),
    Item,
    /// `<pre>`：代码块，和标注的语言。
    Code(Option<String>),
    /// `<details>`：开没开，标题已经排出来了没有。
    Fold {
        open: bool,
        titled: bool,
    },
    FoldTitle,
    Table,
    Row,
    Cell {
        header: bool,
        columns: usize,
        rows: usize,
    },
    /// 连里面的字都不显示。
    Hidden,
    /// 当没写。
    Unknown,
}

pub(super) struct Tag {
    pub(super) name: String,
    pub(super) role: Role,
    pub(super) align: Option<Align>,
    /// 链接通到哪。
    pub(super) address: Option<String>,
    /// `class="language-…"`：`<pre>` 里的 `<code>` 标的语言。
    pub(super) language: Option<String>,
}

pub(super) enum Markup {
    Open(Tag),
    Close(String),
    Text,
    /// 注释、声明：不显示。
    Aside,
}

/// 把 `text` 切成标签和字，各自在 `text` 里的范围。没写完的标签没有。
pub(super) fn markup(text: &str) -> Vec<(Range<usize>, Markup)> {
    let mut emitter = DefaultEmitter::<usize>::new_with_span();
    // 脚本、样式表里的 `<` 不是标签。
    emitter.naively_switch_states(true);
    let tokens = Tokenizer::new_with_emitter(text, emitter).filter_map(|token| {
        let Ok(token) = token;
        let (span, markup) = match token {
            Token::StartTag(tag) => {
                let name = lossy(&tag.name);
                (tag.span, Markup::Open(Tag::of(name, &tag.attributes)))
            }
            Token::EndTag(tag) => (tag.span, Markup::Close(lossy(&tag.name))),
            Token::String(string) => (string.span, Markup::Text),
            Token::Comment(comment) => (comment.span, Markup::Aside),
            Token::Doctype(doctype) => (doctype.span, Markup::Aside),
            Token::ProcessingInstruction(instruction) => (instruction.span, Markup::Aside),
            // 只是说哪里写得不规范，东西照样切出来了。
            Token::Error(_) => return None,
        };
        Some((span.start..span.end, markup))
    });
    tokens.collect()
}

fn lossy(text: &HtmlString) -> String {
    String::from_utf8_lossy(text).into_owned()
}

fn attribute(attributes: &Attributes, name: &str) -> Option<String> {
    Some(lossy(&attributes.get(name.as_bytes())?.value))
}

impl Tag {
    fn of(name: String, attributes: &Attributes) -> Self {
        let get = |name| attribute(attributes, name);
        let styled = |property: &str| {
            let style = get("style")?;
            let value = style.split(';').find_map(|rule| {
                let (name, value) = rule.split_once(':')?;
                (name.trim().eq_ignore_ascii_case(property)).then(|| value.trim().to_owned())
            });
            value
        };
        let align = match name.as_str() {
            "center" => Some(Align::Center),
            _ => styled("text-align")
                .or_else(|| get("align"))
                .and_then(|value| align(&value)),
        };
        let language = (get("class").unwrap_or_default())
            .split_whitespace()
            .find_map(|class| class.strip_prefix("language-"))
            .map(str::to_owned);
        Self {
            address: (name == "a").then(|| get("href")).flatten(),
            role: Role::of(&name, attributes),
            align,
            language,
            name,
        }
    }
}

impl Role {
    /// 关上的标签没有属性。
    pub(super) fn named(name: &str) -> Self {
        Self::of(name, &Attributes::new())
    }

    fn of(name: &str, attributes: &Attributes) -> Self {
        let get = |name| attribute(attributes, name);
        match name {
            "b" | "strong" => Role::Format(Format::Bold),
            "i" | "em" | "cite" | "var" | "dfn" => Role::Format(Format::Italic),
            "s" | "del" | "strike" => Role::Format(Format::Strike),
            "code" | "tt" | "samp" => Role::Format(Format::Code),
            "kbd" => Role::Format(Format::Key),
            "sup" => Role::Format(Format::Above),
            "sub" => Role::Format(Format::Below),
            // 没有地址的是给别处跳过来的记号，不是链接。
            "a" if get("href").is_some() => Role::Format(Format::Link),
            "br" => Role::Break,
            "img" => match get("src").filter(|src| !src.trim().is_empty()) {
                Some(link) => Role::Picture(InlinePicture {
                    at: 0,
                    link: Arc::from(link.trim()),
                    alt: get("alt").unwrap_or_default(),
                    width: get("width").and_then(|width| side(&width)),
                    height: get("height").and_then(|height| side(&height)),
                }),
                None => Role::Unknown,
            },
            "hr" => Role::Rule,
            "p" | "div" | "center" | "section" | "article" | "header" | "footer" | "main"
            | "nav" | "aside" | "address" | "figure" | "figcaption" | "dl" | "dt" | "dd"
            | "form" | "fieldset" | "legend" | "caption" | "hgroup" => Role::Division,
            "h1" => Role::Heading(1),
            "h2" => Role::Heading(2),
            "h3" => Role::Heading(3),
            "h4" => Role::Heading(4),
            "h5" => Role::Heading(5),
            "h6" => Role::Heading(6),
            "blockquote" => Role::Quote,
            "ul" | "menu" => Role::List(None),
            "ol" => {
                let start = get("start").and_then(|start| start.trim().parse::<u32>().ok());
                Role::List(Some(start.unwrap_or(1).into()))
            }
            "li" => Role::Item,
            "pre" => Role::Code(get("lang")),
            "details" => Role::Fold {
                open: get("open").is_some(),
                titled: false,
            },
            "summary" => Role::FoldTitle,
            "table" => Role::Table,
            "tr" => Role::Row,
            "td" | "th" => {
                let span = |name| {
                    let span = get(name).and_then(|span| span.trim().parse().ok());
                    span.unwrap_or(1).clamp(1, MOST_COLUMNS)
                };
                Role::Cell {
                    header: name == "th",
                    columns: span("colspan"),
                    rows: span("rowspan"),
                }
            }
            "script" | "style" | "template" | "title" | "svg" | "video" | "audio" | "iframe"
            | "object" | "canvas" => Role::Hidden,
            _ => Role::Unknown,
        }
    }

    /// 这个标签前后都另起一段。
    pub(super) fn breaks(&self) -> bool {
        match self {
            Role::Rule
            | Role::Division
            | Role::Heading(_)
            | Role::Quote
            | Role::List(_)
            | Role::Item
            | Role::Code(_)
            | Role::Fold { .. }
            | Role::FoldTitle
            | Role::Table
            | Role::Row
            | Role::Cell { .. } => true,
            Role::Format(_) | Role::Break | Role::Picture(_) | Role::Hidden | Role::Unknown => {
                false
            }
        }
    }
}

fn align(value: &str) -> Option<Align> {
    match value.trim().to_ascii_lowercase().as_str() {
        "left" | "start" | "justify" => Some(Align::Start),
        "center" | "middle" => Some(Align::Center),
        "right" | "end" => Some(Align::End),
        _ => None,
    }
}

/// 图的一边：`200`、`200px`、`50%`。
fn side(value: &str) -> Option<Side> {
    let value = value.trim();
    let (number, share) = match value.strip_suffix('%') {
        Some(number) => (number, true),
        None => (value.strip_suffix("px").unwrap_or(value), false),
    };
    let number: f32 = number.trim().parse().ok()?;
    (number.is_finite() && number > 0.0).then_some(match share {
        true => Side::Share(number / 100.0),
        false => Side::Pixels(number),
    })
}

/// 一段 HTML 的字，和每一截在原文里从哪开始。
pub(super) struct Excerpt {
    pub(super) text: String,
    /// （在 `text` 里的起点，在原文里的起点）。
    starts: Vec<(usize, usize)>,
}

impl Excerpt {
    pub(super) fn of(source: &str, parts: &[Range<usize>]) -> Self {
        let mut excerpt = Self {
            text: String::new(),
            starts: Vec::with_capacity(parts.len()),
        };
        for part in parts {
            excerpt.starts.push((excerpt.text.len(), part.start));
            excerpt.text.push_str(&source[part.clone()]);
        }
        excerpt
    }

    /// `text` 里的 `range`（不空）在原文的哪里。
    pub(super) fn source(&self, range: Range<usize>) -> Range<usize> {
        let at = |at: usize, part: usize| {
            let (start, source) = self.starts[part - 1];
            source + (at - start)
        };
        let first = (self.starts).partition_point(|(start, _)| *start <= range.start);
        let last = (self.starts).partition_point(|(start, _)| *start < range.end);
        at(range.start, first)..at(range.end, last)
    }
}

pub(super) fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}')
}

/// 切成照原文显示的一截截和不一样的：一串空白是一个空格，实体是它代表的字。
pub(super) fn words(text: &str) -> Vec<(Range<usize>, Cow<'_, str>)> {
    let mut words = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let blank = rest.len() - rest.trim_start_matches(is_blank).len();
        let (len, word) = match (blank, entity(rest)) {
            (1.., _) => (blank, Cow::Borrowed(" ")),
            (0, Some((len, meant))) => (len, Cow::Owned(meant)),
            (0, None) => {
                // 单个空格隔着的几个词是一截。
                let ends = |(at, c): &(usize, char)| {
                    let next = rest[at + c.len_utf8()..].chars().next();
                    let joins = *c == ' ' && next.is_some_and(|c| !is_blank(c) && c != '&');
                    *c == '&' || (is_blank(*c) && !joins)
                };
                let end = rest.char_indices().skip(1).find(ends);
                let end = end.map_or(rest.len(), |(end, _)| end);
                (end, Cow::Borrowed(&rest[..end]))
            }
        };
        words.push((at..at + len, word));
        at += len;
    }
    words
}

/// 同 [`words`]，空白原样留着（`<pre>` 里）：一行一截。
pub(super) fn verbatim(text: &str) -> Vec<(Range<usize>, Cow<'_, str>)> {
    let mut parts = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let (len, part) = match entity(rest) {
            Some((len, meant)) => (len, Cow::Owned(meant)),
            None if rest.starts_with("\r\n") => (2, Cow::Borrowed("\n")),
            None if rest.starts_with('\n') => (1, Cow::Borrowed("\n")),
            None => {
                let end = (rest.char_indices().skip(1))
                    .find(|(_, c)| matches!(c, '&' | '\n' | '\r'))
                    .map_or(rest.len(), |(end, _)| end);
                (end, Cow::Borrowed(&rest[..end]))
            }
        };
        parts.push((at..at + len, part));
        at += len;
    }
    parts
}

/// `text` 开头是一个实体的话，它多长、是什么字。
fn entity(text: &str) -> Option<(usize, String)> {
    let name = text.strip_prefix('&')?;
    let name = &name.as_bytes()[..name.len().min(LONGEST_ENTITY)];
    let len = name.iter().position(|byte| *byte == b';')? + 2;
    let written = text.get(..len)?;
    let mut tokens = Tokenizer::new(written).filter_map(|token| {
        let Ok(token) = token;
        match token {
            Token::String(string) => Some(lossy(&string)),
            _ => None,
        }
    });
    let meant = tokens.next()?;
    (meant != written).then_some((len, meant))
}
