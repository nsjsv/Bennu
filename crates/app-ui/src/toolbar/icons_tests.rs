use std::collections::HashSet;

use super::*;
use crate::actions::ActionId;
use crate::shortcuts::{ShortcutAction, ShortcutTarget};

#[test]
fn toolbar_icons_only_take_actions_and_favorite_devices() {
    let mut icons = ToolbarIcons::default();
    let action = ToolbarItem::Button(ShortcutTarget::Action(ActionId::from_file_stem("deploy")));
    let phone = ToolbarItem::LocalSendDevice("PHONE".to_owned());
    let star = ToolbarIcon::Symbol(IconSymbol::Star);

    assert!(icons.set(action.clone(), star.clone()));
    assert!(icons.set(
        phone.clone(),
        ToolbarIcon::Picture(PathBuf::from("/p/cat.png"))
    ));
    assert!(!icons.set(
        ToolbarItem::Button(ShortcutTarget::Builtin(ShortcutAction::Delete)),
        star.clone()
    ));
    assert!(!icons.set(ToolbarItem::LocalSend, star.clone()));
    assert_eq!(icons.get(&action), Some(&star));
    assert_eq!(
        icons.pictures().collect::<Vec<_>>(),
        [Path::new("/p/cat.png")]
    );

    // 换第二次是替换，不是多一条。
    assert!(icons.set(action.clone(), ToolbarIcon::Symbol(IconSymbol::Zap)));
    assert_eq!(icons.entries().count(), 2);
    icons.reset(&action);
    assert_eq!(icons.get(&action), None);
}

#[test]
fn pickable_symbol_names_are_distinct_and_read_back() {
    let names: HashSet<&str> = PICKABLE_SYMBOLS.iter().map(|(_, name)| *name).collect();
    assert_eq!(names.len(), PICKABLE_SYMBOLS.len());
    for (symbol, name) in PICKABLE_SYMBOLS {
        assert_eq!(symbol_from_name(name), Some(symbol));
        assert_eq!(symbol_name(symbol), Some(name));
    }
}
