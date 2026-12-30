//! KRunner（Plasma 的搜索框、应用菜单）来问的接口。

use std::collections::HashMap;
use std::sync::Arc;

use bennu_localization::tr;
use zbus::zvariant::Value;

use crate::index::{Found, Index};
use crate::opening::{id_of, Opening};
use crate::{folder_text, Asked};

const SHOW_IN_FOLDER: &str = "show-in-folder";
/// 它排各家结果先后的几档：30 是「可能是」，10 是「凑合」。
const POSSIBLE_MATCH: i32 = 30;
const LOOSE_MATCH: i32 = 10;

pub(crate) struct Runner {
    asked: Asked,
    index: Arc<Index>,
    opening: Arc<Opening>,
}

/// 编号、名字、图标名、哪一档、这一档里多相关（0 到 1）、别的。
type Match = (
    String,
    String,
    String,
    i32,
    f64,
    HashMap<&'static str, Value<'static>>,
);

impl Runner {
    pub(crate) fn new(asked: Asked, index: Arc<Index>, opening: Arc<Opening>) -> Self {
        Self {
            asked,
            index,
            opening,
        }
    }
}

#[zbus::interface(name = "org.kde.krunner1")]
impl Runner {
    #[zbus(name = "Match")]
    async fn matches(&self, query: String) -> zbus::fdo::Result<Vec<Match>> {
        self.asked.now();
        let found = self.index.find(&query).await.map_err(crate::failed)?;
        let count = found.len() as f64;
        Ok(found
            .into_iter()
            .enumerate()
            .map(|(place, found)| as_match(found, 1.0 - place as f64 / count))
            .collect())
    }

    fn actions(&self) -> Vec<(String, String, String)> {
        self.asked.now();
        vec![(
            SHOW_IN_FOLDER.to_owned(),
            tr!("Show in folder"),
            "document-open-folder".to_owned(),
        )]
    }

    async fn run(&self, match_id: String, action_id: String) -> zbus::fdo::Result<()> {
        self.asked.now();
        match action_id.as_str() {
            "" => self.opening.open(&match_id).await,
            SHOW_IN_FOLDER => self.opening.show_in_folder(&match_id).await,
            other => Err(zbus::fdo::Error::InvalidArgs(format!(
                "no such action: {other:?}"
            ))),
        }
    }

    fn set_activation_token(&self, token: String) {
        self.asked.now();
        self.opening.use_token(token);
    }

    /// 一次搜索结束；这里没留着什么要清的。
    fn teardown(&self) {}
}

fn as_match(found: Found, relevance: f64) -> Match {
    let rank = match found.by_name {
        true => POSSIBLE_MATCH,
        false => LOOSE_MATCH,
    };
    let id = id_of(found.path.clone());
    let more = HashMap::from([
        ("subtext", Value::from(folder_text(&found.path))),
        ("urls", Value::from(vec![id.clone()])),
    ]);
    (id, found.name, found.icon, rank, relevance, more)
}
