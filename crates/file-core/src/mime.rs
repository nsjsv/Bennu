//! 文件类型：读系统的 freedesktop shared-mime-info 库（`mime.cache`），按规范建议的检查顺序
//! 判断——先看名字，名字定不下来再看开头内容，最后看像不像文字。桌面和“打开方式”
//! 用的是同一个库，类型名、别名、父子关系都以它为准。
//!
//! 系统里没有这个库时一切照常运行：名字认不出任何类型，内容只分文字和其他。

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

mod cache;
mod fnmatch;

use crate::type_family::TypeVerdict;
use cache::{CasePass, MimeCache, NameMatch, WantedName};

pub const TEXT_PLAIN: &str = "text/plain";

/// “文档”：PDF、RTF 和常见的办公文档。文字类（text/plain 及其子类）不在里面，用的地方各自加上。
/// 搜索的类型筛选和动作的类别共用这张表。
pub const DOCUMENT_TYPES: &[&str] = &[
    "application/pdf",
    "application/rtf",
    "application/msword",
    "application/vnd.ms-excel",
    "application/vnd.ms-powerpoint",
    "application/vnd.oasis.opendocument.text",
    "application/vnd.oasis.opendocument.spreadsheet",
    "application/vnd.oasis.opendocument.presentation",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "application/vnd.openxmlformats-officedocument.presentationml.presentation",
];

/// “压缩包”：搜索的类型筛选和动作的类别共用这张表。
pub const ARCHIVE_TYPES: &[&str] = &[
    "application/zip",
    "application/x-7z-compressed",
    "application/vnd.rar",
    "application/x-rar-compressed",
    "application/x-tar",
    "application/gzip",
    "application/x-bzip2",
    "application/x-xz",
    "application/zstd",
    "application/x-compressed-tar",
    "application/x-bzip2-compressed-tar",
    "application/x-xz-compressed-tar",
    "application/x-zstd-compressed-tar",
    "application/x-lzma-compressed-tar",
];
pub const TEXT_MARKDOWN: &str = "text/markdown";
const OCTET_STREAM: &str = "application/octet-stream";
/// 判断“像不像文字”只看开头这么多字节（shared-mime-info 规范的建议）。
const TEXT_SNIFF_BYTES: usize = 128;
/// 隔多久检查一次库文件有没有被 `update-mime-database` 换掉。
const RECHECK_INTERVAL: Duration = Duration::from_secs(5);

/// 一种类型的规范名：每个条目都要记自己是哪种，记号码，名字全进程只存一份（总共就类型库里那上千种）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TypeName(u16);

/// 用过的类型名，第几个就是几号；零号是认不出类型的。
static TYPE_NAMES: RwLock<Vec<&'static str>> = RwLock::new(Vec::new());

impl TypeName {
    pub(crate) const UNKNOWN: Self = Self(0);

    pub(crate) fn of(mime: &str) -> Self {
        let mut names = TYPE_NAMES
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let index = names
            .iter()
            .position(|known| *known == mime)
            .unwrap_or_else(|| {
                names.push(Box::leak(mime.into()));
                names.len() - 1
            });
        Self(u16::try_from(index + 1).expect("类型库里没有六万种类型"))
    }

    /// 名字认不出类型时是 `None`。
    pub fn as_str(self) -> Option<&'static str> {
        let index = usize::from(self.0).checked_sub(1)?;
        let names = TYPE_NAMES
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Some(names[index])
    }
}

/// 只看名字得到的结论。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NameType {
    /// 名字就能确定类型，不用读文件。
    Known(String),
    /// 名字对应好几种类型（同权重），要看内容挑。
    Candidates(Vec<String>),
    /// 名字认不出，只能看内容。
    Unknown,
}

impl NameType {
    /// 不读文件时的结论：有候选就取第一个。
    pub fn without_content(self) -> Option<String> {
        match self {
            Self::Known(mime) => Some(mime),
            Self::Candidates(candidates) => candidates.into_iter().next(),
            Self::Unknown => None,
        }
    }

    pub(crate) fn candidates(&self) -> &[String] {
        match self {
            Self::Known(mime) => std::slice::from_ref(mime),
            Self::Candidates(candidates) => candidates,
            Self::Unknown => &[],
        }
    }
}

pub struct MimeDatabase {
    caches: Vec<MimeCache>,
    sources: Vec<SourceStamp>,
    /// 每页查询都要展开类型筛选（如“文本及其子类”，三百多个类型），展开一次就记住。
    inheriting: Mutex<HashMap<String, Arc<[String]>>>,
    /// 见 [`TypeVerdict`]。
    verdicts: Mutex<HashMap<NameType, TypeVerdict>>,
}

/// 库文件的身份：换文件（改名替换）或改内容都会变。
#[derive(Debug, Clone, PartialEq, Eq)]
struct SourceStamp {
    path: PathBuf,
    identity: Option<(u64, u64, i64, i64)>,
}

impl SourceStamp {
    fn read(path: PathBuf) -> Self {
        let identity = std::fs::metadata(&path).ok().map(|metadata| {
            (
                metadata.dev(),
                metadata.ino(),
                metadata.mtime(),
                metadata.mtime_nsec(),
            )
        });
        Self { path, identity }
    }
}

struct SystemDatabase {
    database: Arc<MimeDatabase>,
    checked_at: Instant,
}

static SYSTEM: Mutex<Option<SystemDatabase>> = Mutex::new(None);

impl MimeDatabase {
    /// 进程里共享的系统库；库文件被换掉后（最多晚 5 秒）换成新库。
    pub fn system() -> Arc<MimeDatabase> {
        let mut system = SYSTEM
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = Instant::now();
        match system.as_mut() {
            Some(current) if now.duration_since(current.checked_at) < RECHECK_INTERVAL => {
                Arc::clone(&current.database)
            }
            Some(current) => {
                current.checked_at = now;
                if current.database.sources_changed() {
                    current.database = Arc::new(Self::load(system_cache_paths()));
                }
                Arc::clone(&current.database)
            }
            None => {
                let database = Arc::new(Self::load(system_cache_paths()));
                *system = Some(SystemDatabase {
                    database: Arc::clone(&database),
                    checked_at: now,
                });
                database
            }
        }
    }

    /// 按优先顺序加载这些 `mime.cache`（先用户自己的，再系统的）。
    pub fn load(paths: Vec<PathBuf>) -> Self {
        let sources = paths.into_iter().map(SourceStamp::read).collect::<Vec<_>>();
        let caches = sources
            .iter()
            .filter(|source| source.identity.is_some())
            .filter_map(|source| MimeCache::open(&source.path))
            .collect::<Vec<_>>();
        if caches.is_empty() {
            tracing::warn!(
                target: "file_core::mime",
                event = "mime_database_unavailable",
                "no shared-mime-info cache was found; file types fall back to text detection"
            );
        }
        Self {
            caches,
            sources,
            inheriting: Mutex::default(),
            verdicts: Mutex::default(),
        }
    }

    #[cfg(test)]
    fn from_caches(caches: Vec<MimeCache>) -> Self {
        Self {
            caches,
            sources: Vec::new(),
            inheriting: Mutex::default(),
            verdicts: Mutex::default(),
        }
    }

    fn sources_changed(&self) -> bool {
        self.sources
            .iter()
            .any(|source| SourceStamp::read(source.path.clone()) != *source)
    }

    /// 只看名字：先整名，再后缀树，最后通配规则；每一步先按原样比分大小写的规则，没有再拿
    /// 小写名字比不分大小写的（规范要求分大小写的优先）。只留权重最高的。
    pub fn type_from_name(&self, file_name: &OsStr) -> NameType {
        let file_name = file_name.to_string_lossy();
        let folded = match file_name.bytes().any(|byte| byte.is_ascii_uppercase()) {
            true => Cow::Owned(file_name.to_ascii_lowercase()),
            false => Cow::Borrowed(&*file_name),
        };
        let passes = [
            WantedName::new(&file_name, CasePass::Exact),
            WantedName::new(&folded, CasePass::Folded),
        ];
        if let Some(mime) = passes
            .iter()
            .find_map(|name| self.caches.iter().find_map(|cache| cache.literal(name)))
        {
            return NameType::Known(mime.to_owned());
        }
        let mut matches = Vec::new();
        for name in &passes {
            for cache in &self.caches {
                cache.suffix_matches(name, &mut matches);
            }
            if !matches.is_empty() {
                break;
            }
        }
        // 后缀已经给出唯一答案时不必再跑通配规则。
        if matches.len() < 2 {
            for name in &passes {
                for cache in &self.caches {
                    cache.glob_matches(name, &mut matches);
                }
            }
        }
        name_type_from_matches(matches)
    }

    pub(crate) fn verdict(&self, name: NameType) -> TypeVerdict {
        let mut verdicts = self
            .verdicts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match verdicts.entry(name) {
            Entry::Occupied(known) => *known.get(),
            Entry::Vacant(new) => {
                let verdict = TypeVerdict::of(self, new.key());
                *new.insert(verdict)
            }
        }
    }

    /// 名字定不下来时按开头内容定类型（`head` 至少给 `magic_extent()` 字节，文件更短就给全部）。
    /// 特征命中时，若某个名字候选是它的子类，用那个候选（`.tar.gz` 的特征是 gzip）；
    /// 特征没命中就取第一个名字候选；都没有时开头像文字算 text/plain，否则不知道（None）。
    pub fn type_from_content(&self, from_name: &NameType, head: &[u8]) -> Option<String> {
        if let NameType::Known(mime) = from_name {
            return Some(mime.clone());
        }
        let candidates = from_name.candidates();
        let magic = self
            .caches
            .iter()
            .filter_map(|cache| cache.magic_match(head))
            .max_by_key(|(_, priority)| *priority);
        let mime = match magic {
            Some((sniffed, _)) => candidates
                .iter()
                .find(|candidate| self.is_subclass(candidate, sniffed))
                .cloned()
                .unwrap_or_else(|| sniffed.to_owned()),
            None => match candidates.first() {
                Some(candidate) => candidate.clone(),
                None if looks_like_text(head) => TEXT_PLAIN.to_owned(),
                None => return None,
            },
        };
        (mime != OCTET_STREAM).then_some(mime)
    }

    /// 文件的类型：名字能定就不读文件，否则看开头内容（读不了按名字猜）；都定不了算
    /// application/octet-stream。
    pub fn type_of_file(&self, path: &Path) -> String {
        let name = path
            .file_name()
            .map_or(NameType::Unknown, |name| self.type_from_name(name));
        let mime = match name {
            NameType::Known(mime) => Some(mime),
            name => match read_head(path, self.magic_extent()) {
                Some(head) => self.type_from_content(&name, &head),
                None => name.without_content(),
            },
        };
        mime.unwrap_or_else(|| OCTET_STREAM.to_owned())
    }

    /// 类型名（「PNG 图像」），取自库目录里的 `<类型>.xml`。`languages` 是
    /// `xml:lang` 标签，先具体后笼统；都没有用不带标签的那条（英文）。库里没有这个类型是 None。
    pub fn description(&self, mime: &str, languages: &[&str]) -> Option<String> {
        let file_name = format!("{}.xml", self.canonical(mime));
        self.sources.iter().find_map(|source| {
            let xml = std::fs::read_to_string(source.path.parent()?.join(&file_name)).ok()?;
            type_comment(&xml, languages)
        })
    }

    /// 类型声明的通用图标名（找不到专门图标时用），先去掉别名。
    pub fn generic_icon(&self, mime: &str) -> Option<&str> {
        let mime = self.canonical(mime);
        self.caches
            .iter()
            .find_map(|cache| cache.generic_icon(&mime))
    }

    /// 看内容时要读开头多少字节。
    pub fn magic_extent(&self) -> usize {
        self.caches
            .iter()
            .map(MimeCache::magic_extent)
            .max()
            .unwrap_or(0)
            .max(TEXT_SNIFF_BYTES)
    }

    /// 去掉别名后的规范类型名。
    pub fn canonical(&self, mime: &str) -> String {
        self.caches
            .iter()
            .find_map(|cache| cache.unalias(mime))
            .unwrap_or(mime)
            .to_owned()
    }

    /// `mime` 是不是 `base` 或它的子类（沿父类表往上找）。所有 `text/*` 都是 text/plain 的
    /// 子类，所有非 `inode/*` 类型都是 application/octet-stream 的子类（规范约定）。
    pub fn is_subclass(&self, mime: &str, base: &str) -> bool {
        let base = self.canonical(base);
        let mut pending = vec![self.canonical(mime)];
        let mut seen = HashSet::new();
        while let Some(current) = pending.pop() {
            if current == base
                || (base == TEXT_PLAIN && current.starts_with("text/"))
                || (base == OCTET_STREAM && !current.starts_with("inode/"))
            {
                return true;
            }
            if !seen.insert(current.clone()) {
                continue;
            }
            for cache in &self.caches {
                pending.extend(
                    cache
                        .parents(&current)
                        .into_iter()
                        .map(|parent| self.canonical(parent)),
                );
            }
        }
        false
    }

    /// `mime` 的规范名和它沿父类表往上的所有父类（规范名，去重，自己在最前）。不含规范约定的
    /// 两个隐含父类（text/plain、application/octet-stream），要不要算由调用方决定。一项的类型
    /// 要和很多个类型比时，先算出这一串，比的时候只查表。
    pub fn ancestors(&self, mime: &str) -> Vec<String> {
        let mut ancestors = vec![self.canonical(mime)];
        let mut next = 0;
        while let Some(current) = ancestors.get(next).cloned() {
            next += 1;
            for cache in &self.caches {
                for parent in cache.parents(&current) {
                    let parent = self.canonical(parent);
                    if !ancestors.contains(&parent) {
                        ancestors.push(parent);
                    }
                }
            }
        }
        ancestors
    }

    /// `base` 和库里所有属于它的子类的类型（规范名，去重）。
    pub fn inheriting_types(&self, base: &str) -> Arc<[String]> {
        let mut inheriting = self
            .inheriting
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(
            inheriting
                .entry(base.to_owned())
                .or_insert_with(|| self.collect_inheriting_types(base).into()),
        )
    }

    fn collect_inheriting_types(&self, base: &str) -> Vec<String> {
        let mut known = vec![base.to_owned()];
        for cache in &self.caches {
            cache.known_types(&mut known);
        }
        let mut seen = HashSet::new();
        known
            .into_iter()
            .map(|mime| self.canonical(&mime))
            .filter(|mime| seen.insert(mime.clone()))
            .filter(|mime| self.is_subclass(mime, base))
            .collect()
    }
}

/// 只留权重最高的结果，去重；只剩一个就是名字确定的类型。
fn name_type_from_matches(mut matches: Vec<NameMatch<'_>>) -> NameType {
    let Some(highest) = matches.iter().map(|found| found.weight).max() else {
        return NameType::Unknown;
    };
    matches.retain(|found| found.weight == highest);
    let mut candidates = Vec::<String>::new();
    for found in matches {
        if !candidates.iter().any(|existing| existing == found.mime) {
            candidates.push(found.mime.to_owned());
        }
    }
    match candidates.len() {
        1 => NameType::Known(candidates.remove(0)),
        _ => NameType::Candidates(candidates),
    }
}

/// `<comment xml:lang="..">` 里按 `languages` 顺序找第一条有的，最后是不带标签的。
fn type_comment(xml: &str, languages: &[&str]) -> Option<String> {
    let document = roxmltree::Document::parse(xml).ok()?;
    let comments = document
        .root_element()
        .children()
        .filter(|node| node.has_tag_name("comment"))
        .filter_map(|node| {
            Some((
                node.attribute((roxmltree::NS_XML_URI, "lang")),
                node.text()?,
            ))
        })
        .collect::<Vec<_>>();
    languages
        .iter()
        .map(|language| Some(*language))
        .chain([None])
        .find_map(|wanted| comments.iter().find(|(language, _)| *language == wanted))
        .map(|(_, text)| text.trim().to_owned())
}

/// 文件开头最多 `extent` 字节；打不开、读不了是 None。
pub(crate) fn read_head(path: &Path, extent: usize) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(extent as u64)
        .read_to_end(&mut head)
        .ok()?;
    Some(head)
}

/// 开头没有除制表、换行、回车、换页以外的控制字符。
fn looks_like_text(head: &[u8]) -> bool {
    !head.is_empty()
        && !head
            .iter()
            .take(TEXT_SNIFF_BYTES)
            .any(|byte| byte.is_ascii_control() && !matches!(byte, b'\t' | b'\n' | b'\r' | 0x0c))
}

/// 按 XDG 顺序：`$XDG_DATA_HOME/mime`，再 `$XDG_DATA_DIRS` 里各目录的 `mime`。
fn system_cache_paths() -> Vec<PathBuf> {
    crate::app_dirs::data_dirs()
        .into_iter()
        .map(|directory| directory.join("mime").join("mime.cache"))
        .collect()
}

/// 只看名字的类型，给不读文件的场合（目录回退扫描）。
pub fn type_for_name_only(database: &MimeDatabase, path: &Path) -> Option<String> {
    path.file_name()
        .and_then(|name| database.type_from_name(name).without_content())
}

#[cfg(test)]
#[path = "mime/tests.rs"]
mod tests;
