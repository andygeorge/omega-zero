//! Taking a game off the card: its ROM goes, and nothing else does.

use crate::common;

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use common::tmp_root;
use omega_store::{remove_rom, scan, Platform};

fn write(root: &Path, rel: &str) -> PathBuf {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().expect("a folder to write in")).expect("create dir");
    std::fs::write(&path, rel.as_bytes()).expect("write file");
    path
}

/// Every file under `root`, with what it holds.
fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("read dir").flatten() {
            let path = entry.path();
            match entry.file_type().expect("file type").is_dir() {
                true => dirs.push(path),
                false => {
                    let held = std::fs::read(&path).unwrap_or_default();
                    found.insert(path.strip_prefix(root).unwrap().to_path_buf(), held);
                }
            }
        }
    }
    found
}

#[test]
fn the_rom_goes_and_everything_else_of_the_game_stays() {
    let d = tmp_root();
    let rom = write(d.path(), "Games/GBA/Emerald.gba");
    for kept in [
        "Games/GBA/Fusion.gba",
        "Games/GBA/Emerald.txt",
        "Games/GB/Emerald.gb",
        "Saves/GBA/Emerald.sav",
        "Saves/GBA/Emerald.srm.old",
        "States/GBA/mgba/Emerald/resume.state",
        "States/GBA/mgba/Emerald/1.state",
        "Labels/GBA/Emerald.png",
        "Labels/GBA/.cut/Emerald.png",
        "Config/selected_core.ini",
        "Config/grout-pending",
    ] {
        write(d.path(), kept);
    }
    let mut before = files(d.path());
    remove_rom(d.path(), Platform::Gba, &rom).expect("the ROM is taken off the card");
    assert!(
        before.remove(Path::new("Games/GBA/Emerald.gba")).is_some(),
        "the ROM was never there"
    );
    assert_eq!(files(d.path()), before, "more than the ROM changed");
    let left: Vec<String> = scan(d.path())
        .unwrap()
        .into_iter()
        .map(|c| c.stem)
        .collect();
    assert_eq!(
        left,
        ["Fusion", "Emerald"],
        "GBA's Fusion, then GB's Emerald"
    );
}

#[test]
fn a_rom_that_is_gone_already_is_no_error() {
    let d = tmp_root();
    let rom = d.path().join("Games/GBA/Emerald.gba");
    remove_rom(d.path(), Platform::Gba, &rom).expect("nothing to do");
}

#[test]
fn only_a_file_a_scan_makes_a_cart_of_is_taken() {
    let d = tmp_root();
    for (platform, rel) in [
        // not in a games folder at all
        (Platform::Gba, "Saves/GBA/Emerald.sav"),
        (Platform::Gba, "Saves/GBA/Emerald.gba"),
        (Platform::Gba, "Emerald.gba"),
        // in another system's folder than the one named
        (Platform::Gba, "Games/GB/Emerald.gba"),
        (Platform::Gb, "Games/GBA/Emerald.gb"),
        // deeper than a scan looks
        (Platform::Gba, "Games/GBA/More/Emerald.gba"),
        // nothing the system reads
        (Platform::Gba, "Games/GBA/Emerald.sav"),
        (Platform::Gba, "Games/GBA/notes.txt"),
        (Platform::Gba, "Games/GBA/Emerald"),
        // a download of Grout's under way
        (Platform::Gba, "Games/GBA/.grout-1f-Emerald.gba"),
        // a PlayStation game may be a set of files, and no file of one is taken
        (Platform::Ps1, "Games/PS1/Wipeout.chd"),
        (Platform::Ps1, "Games/PS1/Wipeout.cue"),
    ] {
        let path = write(d.path(), rel);
        let before = files(d.path());
        let refused = remove_rom(d.path(), platform, &path).expect_err(rel);
        assert_eq!(refused.kind(), ErrorKind::InvalidInput, "{rel}");
        assert_eq!(files(d.path()), before, "{rel} was touched");
    }
}

#[test]
fn a_path_that_climbs_out_of_the_games_folder_is_not_followed() {
    let d = tmp_root();
    let save = write(d.path(), "Saves/GBA/Emerald.gba");
    let climbing = d.path().join("Games/GBA/../../Saves/GBA/Emerald.gba");
    assert!(climbing.is_file(), "the path does lead to the file");
    let refused = remove_rom(d.path(), Platform::Gba, &climbing).expect_err("climbed out");
    assert_eq!(refused.kind(), ErrorKind::InvalidInput);
    assert!(save.is_file());
}

#[test]
fn a_folder_named_as_a_rom_is_left_with_all_it_holds() {
    let d = tmp_root();
    let inside = write(d.path(), "Games/GBA/Folder.gba/Emerald.gba");
    let folder = d.path().join("Games/GBA/Folder.gba");
    assert!(remove_rom(d.path(), Platform::Gba, &folder).is_err());
    assert!(inside.is_file());
}

#[cfg(unix)]
#[test]
fn a_link_is_taken_and_the_file_it_leads_to_is_not() {
    let d = tmp_root();
    let real = write(d.path(), "Elsewhere/Emerald.gba");
    let link = d.path().join("Games/GBA/Emerald.gba");
    std::os::unix::fs::symlink(&real, &link).expect("link");
    remove_rom(d.path(), Platform::Gba, &link).expect("the link is taken");
    assert!(link.symlink_metadata().is_err(), "the link is still there");
    assert!(real.is_file(), "the file the link led to went with it");
}

#[test]
fn a_rom_named_in_capitals_is_one_the_system_reads() {
    let d = tmp_root();
    let rom = write(d.path(), "Games/SNES/Zelda.SFC");
    remove_rom(d.path(), Platform::Snes, &rom).expect("taken");
    assert!(!rom.exists());
}
