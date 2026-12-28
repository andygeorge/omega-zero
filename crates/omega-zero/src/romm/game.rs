//! A game as the sync names it, and how Grout is told to read its save.

use std::path::{Path, PathBuf};

use omega_store::{core_for_platform, Core, Platform};
use serde_json::{json, Value};

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Game {
    /// The system's folder on the card, `GBA`.
    pub folder: &'static str,
    /// The ROM's file name in it.
    pub file: String,
}

impl Game {
    pub fn new(platform: Platform, rom: &Path) -> Option<Game> {
        Some(Game {
            folder: platform.dir_name(),
            file: rom.file_name()?.to_str()?.to_string(),
        })
    }

    /// The game a ROM straight in one of the card's system folders is.
    pub fn at(root: &Path, rom: &Path) -> Option<Game> {
        let platform = Platform::ALL
            .into_iter()
            .find(|p| rom.parent() == Some(&games_dir(root, *p)))?;
        platform.accepts(rom).then(|| Game::new(platform, rom))?
    }

    /// Reads back what `key` wrote.
    pub fn parse(key: &str) -> Option<Game> {
        let (folder, file) = key.split_once('/')?;
        let platform = Platform::ALL.into_iter().find(|p| p.dir_name() == folder)?;
        let plain = !file.is_empty() && !file.contains('/');
        plain.then(|| Game {
            folder: platform.dir_name(),
            file: file.to_string(),
        })
    }

    pub fn key(&self) -> String {
        format!("{}/{}", self.folder, self.file)
    }

    pub fn platform(&self) -> Platform {
        Platform::ALL
            .into_iter()
            .find(|p| p.dir_name() == self.folder)
            .unwrap_or_default()
    }

    pub fn stem(&self) -> &str {
        Path::new(&self.file)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&self.file)
    }

    pub fn rom(&self, root: &Path) -> PathBuf {
        games_dir(root, self.platform()).join(&self.file)
    }

    /// What Grout is told runs the game, which is how it finds the save: `None` for a game whose
    /// save it would look for under another name than omega-zero keeps it by.
    pub fn runtime(&self, root: &Path) -> Option<Value> {
        let platform = self.platform();
        match core_for_platform(root, self.stem(), platform) {
            // as a libretro core mGBA's save is `.srm` to Grout, and on its own `.sav`
            Core::Mgba => Some(json!({ "emulator": "mgba_standalone" })),
            // told of no core, Grout takes the save for the `.sav` it is: with Genesis Plus GX
            // named as the `core` it would look for an `.srm`
            Core::Snes9x | Core::Supafaust | Core::PceFast | Core::Fceumm | Core::GenesisPlusGx => {
                Some(json!({}))
            }
            Core::Gpsp | Core::PcsxRearmed => None,
        }
    }
}

fn games_dir(root: &Path, platform: Platform) -> PathBuf {
    root.join("Games").join(platform.dir_name())
}
