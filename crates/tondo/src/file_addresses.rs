use std::fmt;
use std::ops::Deref;
use std::sync::{Arc, LazyLock};

type WriteAddresses = Box<dyn FnOnce() -> Vec<String> + Send>;

/// 拖着、放下的一批文件的地址（`file://` 开头）。几万个的要写一阵：有几个先说好，地址到有人要时才写（可能在
/// 别的线程上）。
#[derive(Clone)]
pub struct FileAddresses {
    count: usize,
    written: Arc<LazyLock<Vec<String>, WriteAddresses>>,
}

impl FileAddresses {
    /// 给人看是 `count` 个，地址由 `write` 写。
    pub fn written_by(count: usize, write: impl FnOnce() -> Vec<String> + Send + 'static) -> Self {
        Self {
            count,
            written: Arc::new(LazyLock::new(Box::new(write))),
        }
    }

    pub fn count(&self) -> usize {
        self.count
    }
}

impl From<Vec<String>> for FileAddresses {
    fn from(addresses: Vec<String>) -> Self {
        Self::written_by(addresses.len(), move || addresses)
    }
}

impl Deref for FileAddresses {
    type Target = [String];

    fn deref(&self) -> &[String] {
        &self.written
    }
}

/// 只说有几个：写出地址来要一阵。
impl fmt::Debug for FileAddresses {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_tuple("FileAddresses")
            .field(&self.count)
            .finish()
    }
}

impl PartialEq for FileAddresses {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.written, &other.written) || **self == **other
    }
}

impl Eq for FileAddresses {}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[test]
    fn addresses_are_written_only_when_somebody_reads_them() {
        let written = Arc::new(AtomicBool::new(false));
        let writing = Arc::clone(&written);
        let addresses = FileAddresses::written_by(1, move || {
            writing.store(true, Ordering::Relaxed);
            vec!["file:///a".to_owned()]
        });
        let dragged = addresses.clone();
        assert_eq!((dragged.count(), dragged == addresses), (1, true));
        assert_eq!(format!("{dragged:?}"), "FileAddresses(1)");
        assert!(!written.load(Ordering::Relaxed));

        assert_eq!(dragged, FileAddresses::from(vec!["file:///a".to_owned()]));
        assert!(written.load(Ordering::Relaxed));
    }
}
