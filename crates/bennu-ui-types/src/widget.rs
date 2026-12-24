//! 输入框、滚动区这类要按名字找的控件的编号。

use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};

/// 控件编号：起了名字的（`Id::new("address")`）按名字认；[`Id::unique`] 每次都不一样。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Id(Inner);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Inner {
    Unique(usize),
    Named(Cow<'static, str>),
}

impl Id {
    pub fn new(name: impl Into<Cow<'static, str>>) -> Self {
        Self(Inner::Named(name.into()))
    }

    pub fn unique() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        Self(Inner::Unique(NEXT.fetch_add(1, Ordering::Relaxed)))
    }
}

impl From<&'static str> for Id {
    fn from(name: &'static str) -> Self {
        Self::new(name)
    }
}

impl From<String> for Id {
    fn from(name: String) -> Self {
        Self::new(name)
    }
}
