//! Saves kept in step with a RomM server, and the games it sends to this console. Grout's
//! library, `System/libgrout.so`, does the talking; this decides when, keeps what a save from
//! another device replaces from coming back, and says whether a game's ROM may be deleted yet.

pub mod conf;
pub mod game;
pub mod grout;
pub mod jobs;
pub mod pending;
pub mod pull;
pub mod saves;

pub use conf::{Protocol, RommConf, ROMM_CONF};
pub use game::Game;
pub use grout::{Engine, GroutError, Reply};
pub use jobs::{
    romm_jobs, Issue, Keep, Needed, NoRomm, PairFail, Pulled, RommEvent, RommJob, RommJobs,
    Trouble, Unsynced,
};
pub use saves::Saves;
