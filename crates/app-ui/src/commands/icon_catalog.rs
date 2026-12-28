//! 列出能给文件夹挑的图标，在后台。

use std::sync::Arc;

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
