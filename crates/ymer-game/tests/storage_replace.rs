//! P2 (3DS): SD-kortets filsystem vägrar byta namn på en fil till ett namn som redan finns.
//! `FileStorage` måste ändå kunna skriva över, och en avbruten överskrivning får inte tappa värdet.

use std::io::{Error, ErrorKind};
use std::path::Path;

use ymer_game::storage::{FileStorage, Storage};

/// Som libctru:s `rename` på `sdmc:/`.
fn no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        return Err(Error::from(ErrorKind::AlreadyExists));
    }
    std::fs::rename(from, to)
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    v.sort();
    v
}

#[test]
fn a_save_can_be_overwritten_where_rename_does_not_replace() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = FileStorage::for_game(dir.path(), "Askr")
        .unwrap()
        .with_rename(no_replace);
    for value in [&b"ett"[..], b"tva", b"tre"] {
        s.write("progress.json", value).unwrap();
        // En ny lagring på samma katalog: som nästa start.
        let next = FileStorage::for_game(dir.path(), "Askr").unwrap();
        assert_eq!(next.read("progress.json").unwrap().as_deref(), Some(value));
    }
    assert_eq!(names(s.root()), ["progress.json"], "inget skräp kvar");
    assert!(s.remove("progress.json").unwrap());
    assert_eq!(s.read("progress.json").unwrap(), None);
}

#[test]
fn an_interrupted_overwrite_keeps_the_old_value() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = FileStorage::new(dir.path())
        .unwrap()
        .with_rename(no_replace);
    s.write("k", b"gammal").unwrap();
    // Strömmen gick mellan de två namnbytena: det gamla värdet är undanlagt, det nya inte på plats.
    std::fs::rename(dir.path().join("k"), dir.path().join(".old-k")).unwrap();
    std::fs::write(dir.path().join(".tmp-k"), b"ha").unwrap();
    assert_eq!(s.read("k").unwrap().as_deref(), Some(&b"gammal"[..]));
    s.write("k", b"ny").unwrap();
    assert_eq!(s.read("k").unwrap().as_deref(), Some(&b"ny"[..]));
    assert!(s.remove("k").unwrap());
    assert_eq!(
        s.read("k").unwrap(),
        None,
        "det undanlagda värdet kommer inte tillbaka"
    );
}
