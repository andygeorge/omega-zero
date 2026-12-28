//! Keeps a save brought down from RomM from losing to the resume state it replaced. A game is
//! opened from its resume state when it has one, so once its save has changed underneath it that
//! state has to be out of the way. The save as it was is noted on the card before Grout may
//! write one, so that a console switched off in between still finds out at its next start.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use omega_store::{atomic_write, stamp_now, Core, Platform, StateRing};

use super::game::Game;
use crate::persist;

/// Holds a note for each game, `GBA/<file>`: one whose state cannot be moved must not stand in
/// the way of the rest.
const NOTES: &str = "Config/.grout-pull";

/// What Grout takes for a save by its extension.
const SAVE_EXTS: [&str; 11] = [
    "srm", "sav", "dsv", "mcr", "mcd", "brm", "eep", "sra", "fla", "mpk", "nv",
];

/// A save's length and FNV-1a hash, or `none` when there is no save.
fn print_of(root: &Path, platform: Platform, stem: &str) -> String {
    let Some(sav) = persist::read_sav(root, platform, stem) else {
        return "none".to_string();
    };
    let hash = sav.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{}-{hash:016x}", sav.len())
}

fn note_of(root: &Path, game: &Game) -> PathBuf {
    root.join(NOTES).join(game.folder).join(&game.file)
}

/// Gives a save kept only as `.srm`, which omega-zero reads and Grout is not told of, the `.sav`
/// it goes by. Without one Grout would take the game for unsaved and bring RomM's save down.
///
/// Where Grout reads saves as the core writes them, `native`, it names every save in a folder
/// after the first it finds there, so each `.srm` is then renamed `.srm.old`.
pub fn name_sav(root: &Path, game: &Game, native: bool) -> io::Result<()> {
    let platform = game.platform();
    give_sav(root, platform, game.stem())?;
    let dir = persist::sav_path(root, platform, game.stem());
    let Some(Ok(files)) = dir.parent().filter(|_| native).map(std::fs::read_dir) else {
        return Ok(());
    };
    for srm in files.flatten().map(|f| f.path()) {
        let named = srm
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("srm"));
        let Some(stem) = srm.file_stem().and_then(|s| s.to_str()).filter(|_| named) else {
            continue;
        };
        give_sav(root, platform, stem)?;
        let old = (1u32..)
            .map(|n| match n {
                1 => srm.with_extension("srm.old"),
                _ => srm.with_extension(format!("srm.old-{n}")),
            })
            .find(|p| !p.exists());
        if let Some(old) = old {
            std::fs::rename(&srm, &old)?;
        }
    }
    if named_sav(dir.parent().unwrap_or(root), &game.file)? {
        return Ok(());
    }
    Err(io::Error::other(
        "another file in the saves folder has Grout name saves some other way",
    ))
}

/// Whether Grout, by its own rule, would keep `rom`'s save in `dir` as `<stem>.sav`: it goes by
/// the first save there, and by any named after a whole ROM file, as `Game.sfc.sav` is.
fn named_sav(dir: &Path, rom: &str) -> io::Result<bool> {
    let ext = |name: &str| name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    let mut names: Vec<String> = Vec::new();
    for file in std::fs::read_dir(dir)?.flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let save = ext(&name).is_some_and(|e| SAVE_EXTS.contains(&e.as_str()));
        if save && !file.path().is_dir() {
            names.push(name);
        }
    }
    names.sort_unstable();
    let whole = names.iter().any(|n| {
        let stem = n.rsplit_once('.').map_or("", |(stem, _)| stem);
        ext(stem).is_some() && ext(stem) == ext(rom)
    });
    let first = names.first().and_then(|n| ext(n));
    Ok(!whole && first.is_none_or(|e| e == "sav"))
}

fn give_sav(root: &Path, platform: Platform, stem: &str) -> io::Result<()> {
    let path = persist::sav_path(root, platform, stem);
    if path.exists() {
        return Ok(());
    }
    match persist::read_sav(root, platform, stem) {
        Some(sav) => atomic_write(&path, &sav),
        None => Ok(()),
    }
}

/// Notes `game`'s save as it is, before a call that may replace it.
pub fn begin(root: &Path, game: &Game) -> io::Result<()> {
    settle(root, game)?;
    let note = note_of(root, game);
    if let Some(dir) = note.parent().filter(|d| !d.exists()) {
        std::fs::create_dir_all(dir)?;
        // the folders have to outlive a power cut as the note in them does
        for made in dir.ancestors().skip(1).take(2) {
            File::open(made)?.sync_all()?;
        }
    }
    let print = print_of(root, game.platform(), game.stem());
    atomic_write(&note, print.as_bytes())
}

/// Moves `game`'s resume states aside, every core's, if its save has changed since it was noted,
/// and says whether it had. On an error a state could not be moved: the game must not be opened
/// from it, and the note stays for another try. Not for a call still under way: before the game
/// opens, and once a call has returned.
pub fn settle(root: &Path, game: &Game) -> io::Result<bool> {
    let note = note_of(root, game);
    let before = match std::fs::read_to_string(&note) {
        Ok(before) if !before.is_empty() => before,
        _ => return Ok(false),
    };
    let (platform, stem) = (game.platform(), game.stem());
    let changed = print_of(root, platform, stem) != before;
    if changed {
        // Grout does not see to this for every kind of save, and the resume state must not be
        // gone for good before what replaces it is on the card
        let sav = persist::sav_path(root, platform, stem);
        if sav.exists() {
            File::open(&sav)?.sync_all()?;
        }
        if let Some(dir) = sav.parent().filter(|d| d.exists()) {
            File::open(dir)?.sync_all()?;
        }
        for core in Core::for_platform(platform) {
            let ring = StateRing::new(root, platform, *core, stem);
            if let Some(to) = ring.retire_resume(&stamp_now())? {
                eprintln!(
                    "omega-zero: romm: {stem} has a newer save, moved its resume state to {}",
                    to.display()
                );
            }
        }
    }
    // emptied before it is removed, for the write is on the card when it returns and a removal
    // is not: a note that came back after the game was played would cost it a good resume state
    let emptied = atomic_write(&note, b"");
    if let Err(e) = std::fs::remove_file(&note).and(emptied) {
        eprintln!("omega-zero: romm: could not clear the note of a pull: {e}");
    }
    Ok(changed)
}
