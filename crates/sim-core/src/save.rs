use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use crate::{
    DesignationKind, Dims, Identity, Idle, ItemKind, Job, JobState, LightKind, Pos, Profession,
    Tile,
};

/// `sim-core`'s complete deterministic state. File I/O belongs to `simd`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveState {
    pub seed: u64,
    pub tick: u64,
    pub dims: Dims,
    pub tiles: Vec<Tile>,
    pub wander_rng: ChaCha8Rng,
    pub next_id: u32,
    pub camp_origin: Pos,
    pub dwarves: Vec<SavedDwarf>,
    pub designations: Vec<(Pos, DesignationKind)>,
    pub zones: Vec<Pos>,
    pub jobs: Vec<Job>,
    pub next_job_id: u32,
    // NOTE: deliberately no `#[serde(default)]` on the kind: a pre-12.7 save fails to decode and
    // simd refuses it.
    // 13.9 Amendment 1: the fourth element is the item's count (1 unless berries), and a 3-element
    // item fails to decode, so a pre-amendment save is refused.
    pub items: Vec<(u32, Pos, ItemKind, u32)>,
    pub emitters: Vec<(u32, Pos, LightKind)>,
    // NOTE: deliberately no `#[serde(default)]`, like `items`: a pre-12.12 save fails to decode and
    // simd refuses it. The count is of `GOALS` done, in order; simd refuses one beyond the chain.
    pub goals_completed: u32,
    // NOTE: deliberately no `#[serde(default)]`, like `goals_completed`: a pre-13.8 save fails to
    // decode and simd refuses it. Arrivals are a world setting, saved with the world.
    pub arrivals: bool,
    // NOTE: deliberately no `#[serde(default)]`, like `arrivals` (13.9): a pre-13.9 save fails to
    // decode and simd refuses it. Each plant's cell and the tick it is ripe from.
    pub plants: Vec<(Pos, u64)>,
    // NOTE: deliberately no `#[serde(default)]`, like `arrivals` (13.10): a pre-13.10 save fails to
    // decode and simd refuses it. The world's hunger setting.
    pub hunger: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedDwarf {
    pub id: u32,
    pub pos: Pos,
    pub state: JobState,
    pub home: Pos,
    pub cooldown: u32,
    pub current_job: Option<u32>,
    pub work_progress: u32,
    pub carrying: Option<u32>,
    // NOTE: deliberately no `#[serde(default)]`: a save from before identities existed fails to
    // decode, and simd logs and refuses the load. There is no migration.
    pub identity: Identity,
    // NOTE: deliberately no `#[serde(default)]`, like `identity`: a save from before professions
    // existed fails to decode, and simd logs and refuses the load. There is no migration.
    pub profession: Profession,
    // NOTE: deliberately no `#[serde(default)]`, like `identity`: a pre-12.9 save fails to decode
    // and simd logs and refuses the load. There is no migration. Every dwarf's path is saved, an
    // idle dwarf's exit path included, so a detour or back-off survives a load.
    pub path: Vec<Pos>,
    // NOTE: REQUIRED, with no migration (Wolf, 12.11 review run 1): a pre-12.11 save fails to
    // decode and simd logs and refuses the load. serde reads a missing `Option` field as `None`
    // even without `#[serde(default)]`; `deserialize_with` turns that off. Without the field a
    // load restarted a lift or set-down and lost the kept landing.
    #[serde(deserialize_with = "Option::deserialize")]
    pub clearing: Option<SavedClearing>,
    // NOTE: a plain `Option`, unlike `clearing` (Wolf, 13.4 Task 0 Q3): serde reads a missing
    // field as `None`, and a pre-13.4 save cannot hold a stand-off timer, so `None` is exact. A
    // pre-13.4 save loads, with no stand-off under way.
    pub squeeze: Option<SavedSqueeze>,
    // NOTE: REQUIRED, like `clearing` (13.8): a pre-13.8 save fails to decode and simd refuses it.
    // `deserialize_with` turns off serde's missing-`Option`-is-`None`. The cell an arriving dwarf
    // is walking to and its wait count; `None` once its walk-in is over.
    #[serde(deserialize_with = "Option::deserialize")]
    pub arriving: Option<SavedArriving>,
    // NOTE: deliberately no `#[serde(default)]`, like `profession` (13.10): a pre-13.10 save fails
    // to decode and simd refuses it. Ticks since the dwarf last ate; 0 with the setting off.
    pub hunger: u32,
    // NOTE: deliberately no `#[serde(default)]`, like `hunger` (13.11): a pre-13.11 save fails to
    // decode and simd refuses it. What the dwarf does with no job (wander, the fire, a nap).
    pub idle: Idle,
}

/// An arrival's walk-in (13.8): the cell it walks to, and how many ticks it has waited on an
/// occupied tile (`ARRIVAL_PATIENCE_TICKS` ends the walk).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedArriving {
    pub to: Pos,
    pub waited: u32,
}

/// A holder's stand-off behind one blocker (13.4): who holds him, since which tick, and the tick
/// of his latest look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSqueeze {
    pub blocker: u32,
    pub since: u64,
    pub last: u64,
}

/// A miner carrying a stone out of his own way (12.11 D6): the stone, and where he sets it down
/// from where, once chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedClearing {
    pub item: u32,
    pub landing: Option<Pos>,
    pub drop_from: Option<Pos>,
}
