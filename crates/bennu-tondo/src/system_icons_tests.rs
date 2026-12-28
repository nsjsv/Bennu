use std::sync::Mutex;

use bennu_preview::system_icon::UserFolder;

use super::*;

const FOLDER: SystemIcon = SystemIcon::Folder(None);

/// 头一回要时把要的记下来，不真的去解。
fn following(theme: &Arc<IconTheme>) -> (SystemIcons, Arc<Mutex<Vec<WantedIcon>>>) {
    let asked: Arc<Mutex<Vec<WantedIcon>>> = Arc::default();
    let asking = Arc::clone(&asked);
    let mut icons = SystemIcons {
        fetcher: Some(Box::new(move |wanted| {
            asking.lock().expect("单线程").push(wanted);
        })),
        ..SystemIcons::default()
    };
    icons.follow(Some(theme));
    (icons, asked)
}

fn no_theme() -> Arc<IconTheme> {
    Arc::new(IconTheme::load(None))
}

fn picture() -> Option<tondo::Image> {
    let side = 4;
    let pixels = vec![255; side as usize * side as usize * 4];
    Some(tondo::Image::from_rgba(side, side, pixels).expect("像素够"))
}

fn shown(icons: &SystemIcons, icon: SystemIcon, side: f32) -> SystemIconShown {
    icons
        .drawn::<()>(icon, side, || tondo_ui::space(side, side).into())
        .1
}

#[test]
fn an_icon_is_fetched_once_for_all_the_entries_that_draw_it() {
    let (mut icons, asked) = following(&no_theme());
    for _ in 0..1000 {
        assert_eq!(shown(&icons, FOLDER, 20.0), SystemIconShown::Awaiting);
    }
    assert_eq!(asked.lock().expect("单线程").len(), 1);

    let wanted = asked.lock().expect("单线程").remove(0);
    icons.accept(FetchedIcon {
        key: wanted.key,
        image: picture(),
    });
    assert_eq!(shown(&icons, FOLDER, 20.0), SystemIconShown::Themed(1));
    assert!(asked.lock().expect("单线程").is_empty());
}

#[test]
fn an_icon_the_theme_lacks_is_drawn_with_ours() {
    let (mut icons, asked) = following(&no_theme());
    shown(&icons, FOLDER, 20.0);
    let wanted = asked.lock().expect("单线程").remove(0);
    icons.accept(FetchedIcon {
        key: wanted.key,
        image: None,
    });
    assert_eq!(shown(&icons, FOLDER, 20.0), SystemIconShown::Replaced(1));
    assert!(asked.lock().expect("单线程").is_empty());
}

#[test]
fn icons_fetched_for_the_previous_theme_are_not_shown() {
    let (mut icons, asked) = following(&no_theme());
    shown(&icons, FOLDER, 20.0);
    let old = asked.lock().expect("单线程").remove(0);

    icons.follow(None);
    icons.follow(Some(&no_theme()));
    icons.accept(FetchedIcon {
        key: old.key,
        image: picture(),
    });
    assert_eq!(shown(&icons, FOLDER, 20.0), SystemIconShown::Awaiting);
    assert_eq!(asked.lock().expect("单线程").len(), 1);
}

#[test]
fn reading_the_same_theme_again_keeps_its_icons() {
    let (mut icons, asked) = following(&no_theme());
    shown(&icons, FOLDER, 20.0);
    let wanted = asked.lock().expect("单线程").remove(0);
    icons.accept(FetchedIcon {
        key: wanted.key,
        image: picture(),
    });
    icons.follow(Some(&no_theme()));
    assert_eq!(shown(&icons, FOLDER, 20.0), SystemIconShown::Themed(1));
}

#[test]
fn a_ready_size_stands_in_while_another_one_is_fetched() {
    let (mut icons, asked) = following(&no_theme());
    shown(&icons, FOLDER, 20.0);
    let wanted = asked.lock().expect("单线程").remove(0);
    icons.accept(FetchedIcon {
        key: wanted.key,
        image: picture(),
    });
    assert_eq!(shown(&icons, FOLDER, 96.0), SystemIconShown::Themed(1));
    assert_eq!(asked.lock().expect("单线程").len(), 1);
}

#[test]
fn nothing_is_fetched_before_the_theme_is_known() {
    let (mut icons, asked) = following(&no_theme());
    icons.follow(None);
    let downloads = SystemIcon::Folder(Some(UserFolder::Download));
    assert_eq!(shown(&icons, downloads, 20.0), SystemIconShown::Awaiting);
    assert!(asked.lock().expect("单线程").is_empty());
}

fn chosen(icons: &SystemIcons, icon: &FolderIcon) -> SystemIconShown {
    icons
        .chosen::<()>(icon, 20.0, || tondo_ui::space(20.0, 20.0).into())
        .1
}

/// 按名字选的图标要主题：画到时才叫应用去读，一屏都画着也只叫一次；图片文件用不着主题。
#[test]
fn a_chosen_name_asks_for_the_theme_once_and_a_picture_never_does() {
    let (mut icons, fetched) = following(&no_theme());
    icons.follow(None);
    let asked: Arc<Mutex<usize>> = Arc::default();
    let asking = Arc::clone(&asked);
    icons.ask_for_theme = Some(Box::new(move || *asking.lock().expect("单线程") += 1));

    let picture = FolderIcon::Picture("/home/me/trip.jpg".into());
    assert_eq!(chosen(&icons, &picture), SystemIconShown::Awaiting);
    assert_eq!(fetched.lock().expect("单线程").len(), 1);
    assert_eq!(*asked.lock().expect("单线程"), 0);

    let camp = FolderIcon::Themed("org.example.Camp".into());
    for _ in 0..100 {
        assert_eq!(chosen(&icons, &camp), SystemIconShown::Awaiting);
    }
    assert_eq!(*asked.lock().expect("单线程"), 1);
    assert_eq!(fetched.lock().expect("单线程").len(), 1);

    icons.follow(Some(&no_theme()));
    chosen(&icons, &camp);
    assert_eq!(fetched.lock().expect("单线程").len(), 2);
}
