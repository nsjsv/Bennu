use std::path::Path;

use super::location_text;

#[test]
fn location_shortens_the_home_folder() {
    let home = Path::new("/home/user");
    assert_eq!(location_text(Path::new("/home/user/a.txt"), home), "~");
    assert_eq!(
        location_text(Path::new("/home/user/docs/notes/a.txt"), home),
        "~/docs/notes"
    );
    assert_eq!(
        location_text(Path::new("/srv/data/a.txt"), home),
        "/srv/data"
    );
}

#[test]
fn location_keeps_full_paths_when_home_is_the_root() {
    assert_eq!(
        location_text(Path::new("/srv/data/a.txt"), Path::new("/")),
        "/srv/data"
    );
}
