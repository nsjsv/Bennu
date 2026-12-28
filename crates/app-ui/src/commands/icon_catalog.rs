//! 「选择图标」要的：列出能挑的图标，从文件里挑一张图片。

use std::path::PathBuf;
use std::sync::Arc;

use bennu_tondo::system_icons::chosen_picture;
use desktop_linux::{installed_applications, IconTheme};

use crate::icon_catalog::IconCatalog;

pub(crate) async fn list_icons(theme: Arc<IconTheme>) -> Result<Arc<IconCatalog>, String> {
    let languages = bennu_localization::current_language().locale_tags();
    let applications = installed_applications(languages)
        .await
        .map_err(|error| error.to_string())?;
    let catalog =
        tokio::task::spawn_blocking(move || IconCatalog::new(applications, theme.icons()))
            .await
            .expect("列图标的线程不会崩");
    Ok(Arc::new(catalog))
}

/// 试解的大小：最小一档缩略图，画按钮、列表时正好用上。
const TRIAL_PIXELS: u16 = 128;

/// 选一张图片，读得了的才要；取消返回 `Ok(None)`。
pub(crate) async fn choose_icon_picture() -> Result<Option<PathBuf>, String> {
    let Some(picture) = super::choose_picture(tr!("Choose a Picture")).await? else {
        return Ok(None);
    };
    match chosen_picture(&picture, TRIAL_PIXELS).await {
        Some(_) => Ok(Some(picture)),
        None => Err(tr!("This picture can't be used as an icon.")),
    }
}
