//! GNOME Shell 的概览来问的接口。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use zbus::zvariant::Value;

use crate::index::{Found, Index};
use crate::opening::{id_of, Opening};
use crate::{folder_text, Asked};

pub(crate) struct ShellProvider {
    asked: Asked,
    index: Arc<Index>,
    opening: Arc<Opening>,
    /// 最近一次找到的：它先要编号，再拿编号来问名字、图标。
    shown: Mutex<HashMap<String, Found>>,
}

impl ShellProvider {
    pub(crate) fn new(asked: Asked, index: Arc<Index>, opening: Arc<Opening>) -> Self {
        Self {
            asked,
            index,
            opening,
            shown: Mutex::default(),
        }
    }

    async fn find(&self, terms: Vec<String>) -> zbus::fdo::Result<Vec<String>> {
        self.asked.now();
        let found = self
            .index
            .find(&terms.join(" "))
            .await
            .map_err(crate::failed)?;
        let found: Vec<(String, Found)> = found
            .into_iter()
            .map(|found| (id_of(found.path.clone()), found))
            .collect();
        let ids = found.iter().map(|(id, _)| id.clone()).collect();
        *self.shown.lock().expect("拿着锁时不会崩") = found.into_iter().collect();
        Ok(ids)
    }
}

#[zbus::interface(name = "org.gnome.Shell.SearchProvider2")]
impl ShellProvider {
    async fn get_initial_result_set(&self, terms: Vec<String>) -> zbus::fdo::Result<Vec<String>> {
        self.find(terms).await
    }

    /// 上一次只拿了最前面几条，在它们里面挑会漏：重新找。
    async fn get_subsearch_result_set(
        &self,
        _previous: Vec<String>,
        terms: Vec<String>,
    ) -> zbus::fdo::Result<Vec<String>> {
        self.find(terms).await
    }

    /// 已经换了一批、对不上的那些不答，它就不画。
    fn get_result_metas(&self, ids: Vec<String>) -> Vec<HashMap<&'static str, Value<'static>>> {
        self.asked.now();
        let shown = self.shown.lock().expect("拿着锁时不会崩");
        ids.into_iter()
            .filter_map(|id| {
                let found = shown.get(&id)?;
                Some(described(id, found))
            })
            .collect()
    }

    async fn activate_result(
        &self,
        id: String,
        _terms: Vec<String>,
        _timestamp: u32,
    ) -> zbus::fdo::Result<()> {
        self.asked.now();
        self.opening.open(&id).await
    }

    async fn launch_search(&self, terms: Vec<String>, _timestamp: u32) -> zbus::fdo::Result<()> {
        self.asked.now();
        self.opening.search(&terms.join(" ")).await
    }
}

fn described(id: String, found: &Found) -> HashMap<&'static str, Value<'static>> {
    // 序列化的图标：种类和它的内容，这里是主题里的图标名。
    let icon = ("themed", Value::from(vec![found.icon.clone()]));
    HashMap::from([
        ("id", Value::from(id)),
        ("name", Value::from(found.name.clone())),
        ("description", Value::from(folder_text(&found.path))),
        ("icon", Value::from(icon)),
    ])
}
