use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BreadcrumbSegmentKind {
    Home,
    Root,
    Name(OsString),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreadcrumbSegment {
    pub target: PathBuf,
    pub kind: BreadcrumbSegmentKind,
    pub is_current: bool,
}

impl BreadcrumbSegment {
    pub fn display_text(&self) -> String {
        match &self.kind {
            BreadcrumbSegmentKind::Home => String::new(),
            BreadcrumbSegmentKind::Root => std::path::MAIN_SEPARATOR.to_string(),
            BreadcrumbSegmentKind::Name(name) => name.to_string_lossy().into_owned(),
        }
    }
}

pub fn breadcrumb_segments(current_dir: &Path, home_dir: &Path) -> Vec<BreadcrumbSegment> {
    let mut segments = if let Ok(relative_path) = current_dir.strip_prefix(home_dir) {
        let mut home_segments = vec![BreadcrumbSegment {
            target: home_dir.to_path_buf(),
            kind: BreadcrumbSegmentKind::Home,
            is_current: false,
        }];
        append_relative_segments(&mut home_segments, home_dir.to_path_buf(), relative_path);
        home_segments
    } else {
        absolute_breadcrumb_segments(current_dir)
    };

    if let Some(current_segment) = segments.last_mut() {
        current_segment.is_current = true;
    }
    segments
}

fn absolute_breadcrumb_segments(current_dir: &Path) -> Vec<BreadcrumbSegment> {
    let mut segments = Vec::new();
    let mut cumulative_target = PathBuf::new();

    for component in current_dir.components() {
        match component {
            Component::Prefix(prefix) => cumulative_target.push(prefix.as_os_str()),
            Component::RootDir => {
                cumulative_target.push(component.as_os_str());
                segments.push(BreadcrumbSegment {
                    target: cumulative_target.clone(),
                    kind: BreadcrumbSegmentKind::Root,
                    is_current: false,
                });
            }
            Component::Normal(name) => {
                cumulative_target.push(name);
                segments.push(BreadcrumbSegment {
                    target: cumulative_target.clone(),
                    kind: BreadcrumbSegmentKind::Name(name.to_os_string()),
                    is_current: false,
                });
            }
            Component::CurDir | Component::ParentDir => {
                cumulative_target.push(component.as_os_str());
                segments.push(BreadcrumbSegment {
                    target: cumulative_target.clone(),
                    kind: BreadcrumbSegmentKind::Name(component.as_os_str().to_os_string()),
                    is_current: false,
                });
            }
        }
    }

    segments
}

fn append_relative_segments(
    segments: &mut Vec<BreadcrumbSegment>,
    mut cumulative_target: PathBuf,
    relative_path: &Path,
) {
    for component in relative_path.components() {
        cumulative_target.push(component.as_os_str());
        let kind = match component {
            Component::Normal(name) => BreadcrumbSegmentKind::Name(name.to_os_string()),
            Component::CurDir | Component::ParentDir => {
                BreadcrumbSegmentKind::Name(component.as_os_str().to_os_string())
            }
            Component::Prefix(_) | Component::RootDir => continue,
        };
        segments.push(BreadcrumbSegment {
            target: cumulative_target.clone(),
            kind,
            is_current: false,
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AddressEditingSessionId(pub u64);

/// 路径补全请求的防陈旧凭据：只携带会话身份/草稿/基准目录/代数。
/// 窗格归属是多窗格前端（主程序）的外部关注点，portal 无此概念，故不进共享层。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressSuggestionRequest {
    pub session_id: AddressEditingSessionId,
    pub draft: String,
    pub current_dir: PathBuf,
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressEditingSession {
    pub session_id: AddressEditingSessionId,
    pub draft: String,
    pub suggestions: Vec<PathBuf>,
    pub suggestion_selection: Option<usize>,
    pub generation: u64,
}

impl AddressEditingSession {
    pub fn new(session_id: AddressEditingSessionId, current_dir: &Path) -> Self {
        Self {
            session_id,
            draft: current_dir.to_string_lossy().into_owned(),
            suggestions: Vec::new(),
            suggestion_selection: None,
            generation: 0,
        }
    }

    /// 换草稿（打字、补全写回）：旧建议是按旧草稿读的，一起作废；返回按新草稿读建议的请求。
    pub fn replace_draft(&mut self, draft: String, current_dir: &Path) -> AddressSuggestionRequest {
        self.draft = draft;
        self.suggestions.clear();
        self.suggestion_selection = None;
        self.next_suggestion_request(current_dir)
    }

    pub fn next_suggestion_request(&mut self, current_dir: &Path) -> AddressSuggestionRequest {
        self.generation = self.generation.wrapping_add(1);
        AddressSuggestionRequest {
            session_id: self.session_id,
            draft: self.draft.clone(),
            current_dir: current_dir.to_path_buf(),
            generation: self.generation,
        }
    }

    pub fn matches_suggestion_request(
        &self,
        request: &AddressSuggestionRequest,
        current_dir: &Path,
    ) -> bool {
        self.session_id == request.session_id
            && self.draft == request.draft
            && current_dir == request.current_dir
            && self.generation == request.generation
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    #[test]
    fn home_path_segments_keep_cumulative_targets() {
        let segments = breadcrumb_segments(
            Path::new("/home/user/Documents/Project"),
            Path::new("/home/user"),
        );

        assert_eq!(segments.len(), 3);
        assert_eq!(segments[0].kind, BreadcrumbSegmentKind::Home);
        assert_eq!(segments[0].target, PathBuf::from("/home/user"));
        assert_eq!(segments[1].target, PathBuf::from("/home/user/Documents"));
        assert_eq!(
            segments[2].target,
            PathBuf::from("/home/user/Documents/Project")
        );
        assert!(segments[2].is_current);
    }

    #[test]
    fn path_outside_home_starts_at_filesystem_root() {
        let segments = breadcrumb_segments(Path::new("/opt/data"), Path::new("/home/user"));

        assert_eq!(segments[0].kind, BreadcrumbSegmentKind::Root);
        assert_eq!(segments[0].target, PathBuf::from("/"));
        assert_eq!(segments[1].target, PathBuf::from("/opt"));
        assert_eq!(segments[2].target, PathBuf::from("/opt/data"));
    }

    #[test]
    fn filesystem_root_is_a_single_current_segment() {
        let segments = breadcrumb_segments(Path::new("/"), Path::new("/home/user"));

        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].kind, BreadcrumbSegmentKind::Root);
        assert!(segments[0].is_current);
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_name_keeps_original_path_target() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};

        let raw_name = OsString::from_vec(vec![b'n', b'a', 0x80, b'm', b'e']);
        let current_dir = PathBuf::from("/tmp").join(&raw_name);
        let segments = breadcrumb_segments(&current_dir, Path::new("/home/user"));
        let final_segment = segments.last().expect("non UTF-8 segment");

        assert_eq!(
            final_segment.target.as_os_str().as_bytes(),
            current_dir.as_os_str().as_bytes()
        );
        assert_eq!(
            match &final_segment.kind {
                BreadcrumbSegmentKind::Name(name) => name.as_os_str(),
                _ => OsStr::new(""),
            }
            .as_bytes(),
            raw_name.as_os_str().as_bytes()
        );
    }

    #[test]
    fn session_identity_and_generation_reject_stale_requests() {
        let mut session = AddressEditingSession::new(AddressEditingSessionId(7), Path::new("/tmp"));
        session.draft = "docs".to_owned();
        let stale_request = session.next_suggestion_request(Path::new("/tmp"));
        let current_request = session.next_suggestion_request(Path::new("/tmp"));

        assert!(!session.matches_suggestion_request(&stale_request, Path::new("/tmp")));
        assert!(session.matches_suggestion_request(&current_request, Path::new("/tmp")));

        let replacement = AddressEditingSession::new(AddressEditingSessionId(8), Path::new("/tmp"));
        assert!(!replacement.matches_suggestion_request(&current_request, Path::new("/tmp")));
    }
}
