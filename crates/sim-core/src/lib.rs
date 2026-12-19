#![forbid(unsafe_code)]

mod save;
mod worldgen;

pub use save::{SaveState, SavedArriving, SavedClearing, SavedDwarf, SavedSqueeze};

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap, VecDeque},
    sync::Mutex,
};

use bevy_ecs::{
    component::Component,
    entity::Entity,
    query::{With, Without},
    resource::Resource,
    schedule::{IntoScheduleConfigs, Schedule},
    system::{Commands, Query, Res, ResMut},
    world::World as EcsWorld,
};
use rand::{
    RngExt, SeedableRng,
    seq::{IndexedRandom, SliceRandom},
};
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

pub const DEFAULT_SEED: u64 = 0xF005_7E1A;
const STREAM_WORLDGEN: u64 = 0x4652_4f53_5456_4549;
const STREAM_SPAWN: u64 = 0x5350_4157_4e5f_5f5f;
const STREAM_WANDER: u64 = 0x5741_4e44_4552_5f5f;
const STREAM_TREES: u64 = 0x5452_4545_535f_5f5f;
const STREAM_IDENTITY: u64 = 0x4944_454e_5449_5459; // "IDENTITY"
const STREAM_PROFESSION: u64 = 0x5052_4f46_4553_534e; // "PROFESSN"
const STREAM_ORE: u64 = 0x4f52_455f_5f5f_5f5f; // "ORE_____"
const STREAM_ARRIVAL: u64 = 0x4152_5249_5641_4c53; // "ARRIVALS"
const STREAM_PLANTS: u64 = 0x504c_414e_5453_5f5f; // "PLANTS__"
const WANDER_RADIUS: i32 = 3;
/// 13.11 Amendment 1 (A3): how far on x and y an idle dwarf wanders from his home. Split from
/// `WANDER_RADIUS`, which stays the size of the walk-in and fire goal boxes.
const WANDER_LEASH: i32 = 8;
/// 13.11 Amendment 1 (A2): each dwarf's home spot lies this many cells (on x or y) from the camp.
const HOME_RING: std::ops::RangeInclusive<i32> = 10..=40;
/// 13.11 Amendment 1 (A4): at most this many dwarves walk to the fire, and (seat run 5) at most
/// this many more stand by it.
// NOTE: one count over every campfire; there is only the camp's until a second fire exists.
const FIRE_CAP: usize = 8;
const STREAM_HOME: u64 = 0x484f_4d45_5350_4f54; // "HOMESPOT"
/// 13.8: ticks between arriving groups (100 s at 1x). The first group appears at this tick.
pub const ARRIVAL_PERIOD: u64 = 1_000;
/// 13.8: a group's size, drawn uniformly, then capped at what `CREW_CAP` leaves.
const ARRIVAL_GROUP: std::ops::RangeInclusive<usize> = 5..=20;
/// 13.8: arrivals stop here. 16 names x 16 epithets = 256 full names, so 200 always fit.
pub const CREW_CAP: usize = 200;
/// 13.8: the trade of an arrival, miner : hauler : woodcutter = 2 : 2 : 1 (the embark mix).
const ARRIVAL_PROFESSIONS: [(Profession, u32); 3] = [
    (Profession::Miner, 2),
    (Profession::Hauler, 2),
    (Profession::Woodcutter, 1),
];
const WANDER_REST_TICKS: u32 = 10;
/// 13.11 Amendment 1 (Wolf at the seat: "they walk maybe 4s stop and continue and stop again .. so
/// it doesn't look natural"): a wanderer strolls this many cells in one go, at the walking pace.
/// Run 3 ("walking and stopping takes always as long time for all dwarves ... especially for
/// walking sometimes much longer"): drawn `skewed`, so about one in five is 2 cells and one in
/// four is 15 or more.
const STROLL_STEPS: std::ops::RangeInclusive<u64> = 2..=25;
/// 13.11 Amendment 1: then lingers a seeded while in this range (1-40 s at Normal), different for
/// each dwarf and each stroll, so no two keep one rhythm. Drawn `skewed` (run 3): about a third
/// under 6 s, one in five over 25 s; the mean (about 14 s) stays at run 3's even 2-25 s draw.
const LINGER_TICKS: std::ops::RangeInclusive<u64> = 10..=400;
/// 13.11 run 3: the resolution of a `skewed` draw.
const SKEW_STEPS: u64 = 1_000;
/// 13.11 (FR66): how long a wander spell lasts before the dwarf chooses again (30 s at 1x).
const IDLE_SPELL_TICKS: u64 = 300;
/// 13.11: how long a gatherer holds by the fire once its walk ends. Seat run 5 (Wolf, 2026-12-19,
/// the ring "too few"): 300 -> 600 (60 s at 1x), so the ring fills (6.6 standers on average at
/// crew 200, was 2.75) without more dwarves on the road.
const GATHER_HOLD_TICKS: u64 = 600;
/// 13.11: how long a nap lasts.
const NAP_TICKS: u64 = 300;
/// 13.11: a gatherer goes only to a campfire within this many cells on x and y.
const GATHER_RANGE: i32 = 48;
/// 13.8: ticks an arrival waits on an occupied next tile before its walk ends where it stands.
/// #227's crowd jams the camp, and a follower otherwise waits forever behind dwarves that are
/// not leaving; on 256^2 that queued 68 arrivals for good. Saved with the dwarf (`waited`), so a
/// load does not hand out a fresh patience.
pub const ARRIVAL_PATIENCE_TICKS: u32 = 100;
/// Ticks a dwarf rests between steps while WORKING, so a job-walk is paced like a wander.
///
/// Without it a pathing dwarf took one cell per tick. A cell is 1.6 m and a tick is 100 ms, so
/// he crossed the valley at 16 m/s -- for a 1.2 m figure, about 23 m/s at human scale. Nothing
/// downstream could survive that: the walk cycle it drives is 0.4926 m per stride, which is 32.5
/// gait cycles a second, under two frames per cycle at 60 fps. The legs aliased into a blur and
/// the figure read as sliding.
const STEP_REST_TICKS: u32 = WANDER_REST_TICKS;
/// 13.4 squeeze-past: how many ticks a holder has been stuck behind one IDLE blocker before the
/// two swap. One step period: the holder's second look at the same blocker (a blocked dwarf looks
/// once per `STEP_REST_TICKS`). Two head-on job-holders do not wait; they swap on the first look
/// (13.8b).
const SQUEEZE_WAIT_TICKS: u64 = STEP_REST_TICKS as u64;
// NOTE: 13.6's 256² crew-200 scenario holds 1,800 marks, under this cap. Past it a designate
// drops cells silently (#170). Forage marks (13.9) count here like any mark.
pub const MAX_DESIGNATIONS: usize = 4096;
// NOTE: bounds `astar()`, `route_to_nearest` and `stranded` only; `claim_jobs` and the
// `execute_jobs` re-plan size their budget to the world (13.7; the re-plan AMENDED 2026-11-02 by
// review decision 1, because a capped re-plan of a far claim looped claim/release forever). 13.7
// found every 256² exhaustion at the capped sites to be an unreachable goal, so capping gives the
// same `None`, cheaper. A reachable reroute past it (`resolve_blocked_step`) gives up and waits,
// keeping the claim.
const MAX_ASTAR_NODES: usize = 50_000;
/// 13.8b Task 17: the most cells `goal_pocket` floods before it gives up. On seat-like after the
/// big dig nearly every failed claim search and blocked re-route had its goals shut in at most 64
/// cells; a few dozen per 1,000 ticks had up to 512.
const POCKET_CELLS: usize = 64;
/// Ticks of work a hauler spends picking a stone up, and again putting it down.
pub const WORK_TICKS: u32 = 5;
/// Ticks of work one dig or channel takes: 10 swings of the pick at the client's 5 ticks per swing
/// (Wolf at the 12.5 seat, 2026-10-03: "maybe it could dig longer one cell.. now it's just one
/// hit", then "10 swings"). 5 s at Normal. Hauls keep `WORK_TICKS`.
pub const DIG_WORK_TICKS: u32 = 50;
// NOTE: tuned with 12.8's clip.
pub const CUT_WORK_TICKS: u32 = 50;
/// 13.9: one berry bush per this many eligible columns.
pub(crate) const PLANT_ONE_IN: u32 = 16;
/// Ticks of work one forage takes.
pub const FORAGE_WORK_TICKS: u32 = 30;
/// Ticks from a forage until the bush is ripe again: 5 min at 1x, 75 s at fast4x.
pub const REGROW_TICKS: u64 = 3_000;
/// 13.9 Amendment 1 (Q10): a forage trip gathers at most this many bushes into one berries item.
pub const FORAGE_TRIP_BUSHES: u32 = 5;
/// 13.9 Amendment 1 (Q10): a trip goes on only to bushes within this many cells (Manhattan, 3D) of
/// where the hauler stands.
pub const FORAGE_TRIP_RADIUS: u32 = 10;
/// 13.10: a dwarf is hungry from this hunger on: 20 min at 1x, 60 s at fast4x.
pub const EAT_AT: u32 = 12_000;
/// 13.10: and miserable from this on, 10 min later at 1x (30 s at fast4x).
pub const MISERABLE_AT: u32 = 18_000;
/// 13.10: ticks of work one meal takes.
pub const EAT_WORK_TICKS: u32 = 20;
const RETRY_COOLDOWN: u64 = 20;

/// The first-session goal chain (12.12, FR47), in order: store this many of each kind.
/// 13.9 review (Wolf): berries, the first food, go LAST, so a saved `goals_completed` keeps its
/// meaning.
pub const GOALS: [(ItemKind, u32); 4] = [
    (ItemKind::Wood, 10),
    (ItemKind::Tetrahedrite, 10),
    (ItemKind::Bloodstone, 1),
    (ItemKind::Berries, 20),
];

/// One goal as the wire reads it. `progress` is the STORED count of `kind` (3.3's rule), live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Goal {
    pub kind: ItemKind,
    pub target: u32,
    pub progress: u32,
    pub completed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Material {
    Stone,
    Soil,
    Ice,
    Snow,
    TreeTrunk,
    TreeFoliage,
    Tetrahedrite,
    Bloodstone,
}

/// A voxel. `Empty` is air; `Solid` is wall/floor; `Ramp` is a walkable slope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tile {
    Empty,
    Solid(Material),
    Ramp(Material),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Component, Serialize, Deserialize)]
pub struct Pos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DesignationKind {
    Dig,
    Channel,
    Cut,
    /// 13.9: the mark sits on a ripe bush's own cell.
    Forage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub min: Pos,
    pub max: Pos,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimCommand {
    Designate { kind: DesignationKind, rect: Rect },
    CancelDesignation { rect: Rect },
    PlaceStockpile { rect: Rect },
    RemoveStockpile { rect: Rect },
    SetProfession { dwarf: Id, profession: Profession },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    PlaceStockpile { rect: Rect },
    SetProfession { dwarf: Id },
    Designate { kind: DesignationKind, rect: Rect },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dims {
    pub x: u32,
    pub y: u32,
    pub z: u32,
}

impl Dims {
    /// The 128² world every pinned test and committed scenario runs on.
    pub const DEFAULT: Dims = Dims {
        x: 128,
        y: 128,
        z: 32,
    };
    /// The fresh game's world (13.6): 256².
    pub const FRESH: Dims = Dims {
        x: 256,
        y: 256,
        z: 32,
    };
}

/// Sim-assigned stable entity id (AD-9). One allocator for every entity kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Component)]
pub struct Id(pub u32);

#[derive(Component)]
pub struct Dwarf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ItemKind {
    Stone,
    Wood,
    Tetrahedrite,
    Bloodstone,
    Berries,
}

#[derive(Component)]
struct Item(ItemKind);

/// 13.9 Amendment 1 (Q11): how many of its kind an item stands for. Absent means 1: only a berries
/// load from a forage trip holds more (up to `FORAGE_TRIP_BUSHES`).
#[derive(Component)]
struct ItemCount(u32);

/// What digging a cell of `material` yields: ore its own kind, everything else stone (12.10).
fn yield_of(material: Material) -> ItemKind {
    match material {
        Material::Tetrahedrite => ItemKind::Tetrahedrite,
        Material::Bloodstone => ItemKind::Bloodstone,
        // Exhaustive on purpose: a new material must choose its yield, not inherit stone.
        Material::Stone
        | Material::Soil
        | Material::Ice
        | Material::Snow
        | Material::TreeTrunk
        | Material::TreeFoliage => ItemKind::Stone,
    }
}

#[derive(Component)]
struct Emitter(LightKind);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LightKind {
    Torch,
    Campfire,
    Lantern,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DwarfName {
    Durin,
    Dvalin,
    Nori,
    Ori,
    Dori,
    Bifur,
    Bofur,
    Gloin,
    Nain,
    Thrain,
    Frar,
    Loni,
    Regin,
    Alf,
    Fjalar,
    Frosti,
}

impl DwarfName {
    pub const ALL: [Self; 16] = [
        Self::Durin,
        Self::Dvalin,
        Self::Nori,
        Self::Ori,
        Self::Dori,
        Self::Bifur,
        Self::Bofur,
        Self::Gloin,
        Self::Nain,
        Self::Thrain,
        Self::Frar,
        Self::Loni,
        Self::Regin,
        Self::Alf,
        Self::Fjalar,
        Self::Frosti,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Epithet {
    Ironhand,
    Stonefoot,
    Frostbeard,
    Coldforge,
    Deepdelver,
    Greyhelm,
    Ashbrow,
    Flintback,
    Rimecloak,
    Hammerfall,
    Copperbeard,
    Icevein,
    Stoutheart,
    Blackanvil,
    Emberkeep,
    Snowmantle,
}

impl Epithet {
    pub const ALL: [Self; 16] = [
        Self::Ironhand,
        Self::Stonefoot,
        Self::Frostbeard,
        Self::Coldforge,
        Self::Deepdelver,
        Self::Greyhelm,
        Self::Ashbrow,
        Self::Flintback,
        Self::Rimecloak,
        Self::Hammerfall,
        Self::Copperbeard,
        Self::Icevein,
        Self::Stoutheart,
        Self::Blackanvil,
        Self::Emberkeep,
        Self::Snowmantle,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DwarfColour {
    Red,
    Gold,
    Green,
    Blue,
    Purple,
}

impl DwarfColour {
    pub const ALL: [Self; 5] = [Self::Red, Self::Gold, Self::Green, Self::Blue, Self::Purple];
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub name: DwarfName,
    pub epithet: Epithet,
    pub colour: DwarfColour,
}

/// A dwarf's trade. Its own component, not part of `Identity`, because 12.6 makes it mutable.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Profession {
    Miner,
    Hauler,
    Woodcutter,
}

/// Every dwarf carries the same permanent lantern.
// NOTE: this becomes saved per-dwarf state only when a future story lets a lantern be dropped.
pub const DWARF_LIGHT: LightKind = LightKind::Lantern;

#[derive(Resource)]
struct Camp(Pos);

/// 13.11 (FR66): what a dwarf with no job does. Every dwarf holds one; a job holder's is a fresh
/// `Wander` spell, so he wanders again when the job is gone. Saved whole (`SavedDwarf.idle`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component, Serialize, Deserialize)]
pub enum Idle {
    /// Random steps until `until`, then a new choice.
    Wander { until: u64 },
    /// Walking to the campfire at `fire`; `waited` counts ticks on an occupied next tile.
    ToFire { fire: Pos, waited: u32 },
    /// Standing by the fire until `until`.
    AtFire { until: u64 },
    /// Napping on its tile until `until`.
    Nap { until: u64 },
    /// 13.11 Amendment 1 (A1): walking back to his own home from beyond `WANDER_LEASH` (after a
    /// stand by the fire, say); `waited` counts ticks on an occupied next tile, as `ToFire` does.
    ToHome { waited: u32 },
    /// 13.11 Amendment 1: a stroll of `STROLL_STEPS` cells inside his leash, in the wander spell
    /// that ends at `until`; then he lingers. It never waits: a taken next cell ends it.
    Stroll { until: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Component, Serialize, Deserialize)]
pub enum JobState {
    Idle,
    Walk,
    Work,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct JobId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobKind {
    Dig,
    Channel,
    Cut,
    /// 13.9: `target` is the bush's cell, marked by a `DesignationKind::Forage` designation.
    Forage,
    // NOTE: `item` is the identity. `Job.target` for a Haul is only the stone's position at
    // creation, kept so load validation can bounds-check every job the same way. Claiming and
    // execution read the stone's live `Pos` — never `target`, which is stale the moment the
    // stone is picked up.
    Haul {
        item: u32,
    },
    /// 13.10: a meal of one berry from a stored berries item. Handed straight to one hungry dwarf
    /// and never in the claim market (`trade` is `None`). `target` is the item's cell when the
    /// job was made, like a Haul's; execution reads the item's live `Pos`.
    Eat {
        item: u32,
    },
    /// 13.10: a meal at a ripe bush no job or mark names; `target` is the bush's cell. Personal,
    /// like `Eat`.
    EatPlant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub id: JobId,
    pub kind: JobKind,
    pub target: Pos,
    pub created_tick: u64,
    pub retry_after: u64,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct CurrentJob(Option<JobId>);

/// Present on every dwarf from spawn, exactly like `CurrentJob`, and `Option` rather than an
/// optional component: `to_save`'s `filter_map` silently skips a dwarf missing any component it
/// reads, so an optional `Carrying` would drop every non-carrying dwarf from the save with
/// nothing failing. A query asking for `&Carrying` would skip them too.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct Carrying(Option<u32>);

/// 13.10: ticks since the dwarf last ate. Present on every dwarf from spawn, like `Carrying`, and
/// 0 for good while the world's hunger setting is off. Misery is read from it (`miserable`), never
/// stored.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct Hunger(u32);

#[derive(Component)]
struct Clearing {
    item: u32,
    landing: Option<Pos>,
    drop_from: Option<Pos>,
}

/// 13.4 squeeze-past: a holder's current stand-off with an idle blocker. `blocker` has held his
/// next tile since tick `since`; `last` is the tick of his latest look at it. Set by the first
/// blocked look, kept while the same blocker holds him within `2 * STEP_REST_TICKS` of `last`,
/// removed by the swap. A head-on job-holder sets none: the two swap on the first look (13.8b).
#[derive(Component)]
struct Squeeze {
    blocker: Id,
    since: u64,
    last: u64,
}

#[derive(Component)]
struct Path(Vec<Pos>);

#[derive(Component)]
struct WorkProgress(u32);

/// The map and every uniqueness index move together through `insert` and `remove`.
/// Tile jobs are unique by `target`; haul jobs are unique by the stone they name, because a
/// stone may well sit on the tile a dig was designated for. Meals of an item are unique by the
/// item (13.10), and a bush's meal shares `targets`, so no eater takes a bush any job names.
#[derive(Resource, Default)]
struct Jobs {
    by_id: BTreeMap<JobId, Job>,
    targets: BTreeSet<Pos>,
    haul_items: BTreeSet<u32>,
    eat_items: BTreeSet<u32>,
    next_id: u32,
}

impl Jobs {
    fn insert(&mut self, job: Job) -> bool {
        if self.by_id.contains_key(&job.id) {
            return false;
        }
        match job.kind {
            JobKind::Dig
            | JobKind::Channel
            | JobKind::Cut
            | JobKind::Forage
            | JobKind::EatPlant => {
                if self.targets.contains(&job.target) {
                    return false;
                }
                self.targets.insert(job.target);
            }
            JobKind::Haul { item } => {
                if self.haul_items.contains(&item) {
                    return false;
                }
                self.haul_items.insert(item);
            }
            JobKind::Eat { item } => {
                if self.eat_items.contains(&item) {
                    return false;
                }
                self.eat_items.insert(item);
            }
        }
        self.by_id.insert(job.id, job);
        true
    }

    fn remove(&mut self, id: JobId) -> Option<Job> {
        let job = self.by_id.remove(&id)?;
        match job.kind {
            JobKind::Dig
            | JobKind::Channel
            | JobKind::Cut
            | JobKind::Forage
            | JobKind::EatPlant => {
                self.targets.remove(&job.target);
            }
            JobKind::Haul { item } => {
                self.haul_items.remove(&item);
            }
            JobKind::Eat { item } => {
                self.eat_items.remove(&item);
            }
        }
        Some(job)
    }

    /// The one job-id allocator (AD-9), shared by both creation systems. Saturating rather
    /// than wrapping: `insert` only rejects ids of *live* jobs, so a wrapped id could silently
    /// reuse a long-completed one.
    fn next_job_id(&mut self) -> JobId {
        let id = JobId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    fn get_mut(&mut self, id: JobId) -> Option<&mut Job> {
        self.by_id.get_mut(&id)
    }

    fn iter(&self) -> impl Iterator<Item = &Job> {
        self.by_id.values()
    }
}

fn create_jobs(tick: Res<Tick>, designations: Res<Designations>, mut jobs: ResMut<Jobs>) {
    for (&target, &designation) in &designations.0 {
        if jobs.targets.contains(&target) {
            continue;
        }
        let id = jobs.next_job_id();
        let kind = match designation {
            DesignationKind::Dig => JobKind::Dig,
            DesignationKind::Channel => JobKind::Channel,
            DesignationKind::Cut => JobKind::Cut,
            DesignationKind::Forage => JobKind::Forage,
        };
        let inserted = jobs.insert(Job {
            id,
            kind,
            target,
            created_tick: tick.0,
            retry_after: 0,
        });
        debug_assert!(inserted, "target and id were checked before insertion");
    }
}

/// 3.3's rule, in ONE place (the goals count by it too): an item is STORED iff it is not carried,
/// stands on a stockpile tile, AND is the LOWEST-ID uncarried item on that tile. Everything else
/// uncarried is LOOSE, with its position. Amended at 3.3's review (Wolf's call).
///
/// The lowest-id clause still recognizes extra stones in an older save as loose. New retry drops
/// avoid making a stack; the pick-up leg waits for a free stockpile tile. `uncarried_stones` is
/// ascending by item id, so "first seen per tile" IS "lowest id".
fn split_stored(ecs: &EcsWorld) -> (BTreeSet<u32>, Vec<(u32, Pos)>) {
    let zones = &ecs.resource::<Zones>().0;
    let mut occupied: BTreeSet<Pos> = BTreeSet::new();
    let mut stored: BTreeSet<u32> = BTreeSet::new();
    let mut loose = Vec::new();
    for (id, pos) in uncarried_stones(ecs) {
        if zones.contains(&pos) && occupied.insert(pos) {
            stored.insert(id);
        } else {
            loose.push((id, pos));
        }
    }
    (stored, loose)
}

/// How many goals of `GOALS` are done, in order. Never goes down.
#[derive(Resource)]
struct GoalsCompleted(u32);

/// The stored count (`split_stored`) of every item kind. Each stored item counts its `ItemCount`
/// (13.9 review: a berries load of 5 is 5 food; every other item is 1).
fn stored_by_kind(ecs: &EcsWorld) -> BTreeMap<ItemKind, u32> {
    let (stored, _) = split_stored(ecs);
    let mut counts = BTreeMap::new();
    for entity in ecs.iter_entities() {
        if let (Some(item), Some(id)) = (entity.get::<Item>(), entity.get::<Id>())
            && stored.contains(&id.0)
        {
            *counts.entry(item.0).or_insert(0) +=
                entity.get::<ItemCount>().map_or(1, |count| count.0);
        }
    }
    counts
}

/// Completes the next goal while its stored count meets its target, so a chain whose later stock
/// is already there finishes in one tick (12.12 D2). A completed goal stays completed.
fn advance_goals(ecs: &mut EcsWorld) {
    let stored = stored_by_kind(ecs);
    let mut done = ecs.resource::<GoalsCompleted>().0;
    while let Some(&(kind, target)) = GOALS.get(done as usize) {
        if stored.get(&kind).copied().unwrap_or(0) < target {
            break;
        }
        done += 1;
    }
    ecs.resource_mut::<GoalsCompleted>().0 = done;
}

/// 13.9: a plant whose ground is gone is gone, and a plant that ripens this tick is announced.
/// A lost plant takes its forage mark and job with it, and the job's holder lets go (dropping any
/// load where he stands). Chained after `execute_jobs`, so a channel's tile change is seen the same
/// tick. Exclusive, because retiring a claimed job calls `release_claim`.
// NOTE: a full scan of the plants per tick (about 3k at 256²); fine at that count, AC 12 measures it.
fn tend_plants(ecs: &mut EcsWorld) {
    let tick = ecs.resource::<Tick>().0;
    let lost: Vec<Pos> = {
        let terrain = ecs.resource::<Terrain>();
        ecs.resource::<Plants>()
            .by_pos
            .keys()
            .filter(|pos| !terrain.is_standable(**pos))
            .copied()
            .collect()
    };
    for pos in lost {
        {
            let mut plants = ecs.resource_mut::<Plants>();
            plants.by_pos.remove(&pos);
            plants.changed.insert(pos);
        }
        remove_forage_mark(ecs, pos);
        let job_ids: Vec<JobId> = ecs
            .resource::<Jobs>()
            .iter()
            .filter(|job| job.kind == JobKind::Forage && job.target == pos)
            .map(|job| job.id)
            .collect();
        for job_id in job_ids {
            ecs.resource_mut::<Jobs>().remove(job_id);
            let holders: Vec<_> = ecs
                .iter_entities()
                .filter(|entity| {
                    entity.get::<CurrentJob>().and_then(|current| current.0) == Some(job_id)
                })
                .map(|entity| entity.id())
                .collect();
            for holder in holders {
                release_claim(ecs, holder);
            }
        }
    }
    let plants = &mut *ecs.resource_mut::<Plants>();
    for (pos, plant) in &plants.by_pos {
        if plant.ripe_at == tick {
            plants.changed.insert(*pos);
        }
    }
}

/// Removes the forage mark at `pos`, and only a forage mark: a channel marked over a bush stays.
fn remove_forage_mark(ecs: &mut EcsWorld, pos: Pos) {
    let mut designations = ecs.resource_mut::<Designations>();
    if designations.0.get(&pos) == Some(&DesignationKind::Forage) {
        designations.0.remove(&pos);
    }
}

/// Exclusive, because retiring a claimed job calls `release_claim`. It sits inside the chained
/// schedule, so a paused daemon takes new stockpiles and designations but derives no work from
/// them — 3.2's line, extended to stones unchanged.
fn create_haul_jobs(ecs: &mut EcsWorld) {
    let (stored, loose) = split_stored(ecs);
    let any_zone = !ecs.resource::<Zones>().0.is_empty();

    // Retire first. The only way a stored stone still has a job is a stockpile placed over a
    // loose stone while a dwarf walks to it — so its holder is by definition not yet carrying
    // and nothing is dropped, but it must still be released rather than left holding a ghost.
    let retired: Vec<_> = ecs
        .resource::<Jobs>()
        .iter()
        .filter(|job| matches!(job.kind, JobKind::Haul { item } if stored.contains(&item)))
        .map(|job| job.id)
        .collect();
    for job_id in retired {
        ecs.resource_mut::<Jobs>().remove(job_id);
        let holders: Vec<_> = ecs
            .iter_entities()
            .filter(|entity| {
                entity.get::<CurrentJob>().and_then(|current| current.0) == Some(job_id)
            })
            .map(|entity| entity.id())
            .collect();
        for holder in holders {
            release_claim(ecs, holder);
        }
    }

    if !any_zone {
        return;
    }
    let tick = ecs.resource::<Tick>().0;
    for (item, pos) in loose {
        // 13.10 seat amendment: an item a meal names is being eaten where it lies, not hauled.
        let jobs = ecs.resource::<Jobs>();
        if jobs.haul_items.contains(&item) || jobs.eat_items.contains(&item) {
            continue;
        }
        let id = ecs.resource_mut::<Jobs>().next_job_id();
        let inserted = ecs.resource_mut::<Jobs>().insert(Job {
            id,
            kind: JobKind::Haul { item },
            target: pos,
            created_tick: tick,
            retry_after: 0,
        });
        debug_assert!(inserted, "item and id were checked before insertion");
    }
}

/// FR5 / AD-7: fixed named FNV-1a, independent of RNG streams and process state.
fn reaction_delay(seed: u64, dwarf: Id, job: JobId) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in seed.to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    for byte in dwarf.0.to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    for byte in job.0.to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    5 + hash % 26
}

/// The trade a job needs. Exhaustive on purpose: a new `JobKind` must name its trade. `None` is a
/// personal job (13.10's meals): handed to one dwarf, never claimed, never let go by a trade change.
fn trade(kind: JobKind) -> Option<Profession> {
    match kind {
        JobKind::Dig | JobKind::Channel => Some(Profession::Miner),
        JobKind::Cut => Some(Profession::Woodcutter),
        // 13.9 Amendment 1 (Q7): haulers forage, carrying what they gather to the pile themselves.
        JobKind::Forage => Some(Profession::Hauler),
        JobKind::Haul { .. } => Some(Profession::Hauler),
        JobKind::Eat { .. } | JobKind::EatPlant => None,
    }
}

/// 13.11: a dwarf's seeded idle number for `tick`, fixed named FNV-1a like `start_hunger`: it draws
/// on no RNG stream, so no other draw shifts. The choice reads `% 100` and the linger reads
/// `/ 100`, different digits of one hash, so the two do not move together.
fn idle_choice(seed: u64, dwarf: Id, tick: u64) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in seed
        .to_le_bytes()
        .into_iter()
        .chain(dwarf.0.to_le_bytes())
        .chain(tick.to_le_bytes())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// 13.10: the hunger a dwarf starts with, staggered so a crew does not turn hungry on one tick.
/// Fixed named FNV-1a like `reaction_delay`: it draws on no RNG stream, so no other draw shifts.
fn start_hunger(seed: u64, dwarf: Id) -> u32 {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in seed.to_le_bytes().into_iter().chain(dwarf.0.to_le_bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    (hash % u64::from(EAT_AT)) as u32
}

/// 13.10: the one misery rule. A miserable dwarf holds and claims no trade job.
// NOTE: cold (13.13) and tiredness (13.14) join this function. There is no needs framework.
fn miserable(hunger: u32) -> bool {
    hunger >= MISERABLE_AT
}

/// 13.10: where a hungry dwarf at `from` eats: a stored berries item no meal names, else a ripe
/// bush no job or mark names (Wolf, Task 0 Q4/Q7). Each is ONE search to the union of its
/// candidates' work cells, the forage turn's shape; the path's end picks the candidate, lowest
/// item id or cell on a tie. A failed search's flood is kept in `failed` for the rest of the call:
/// every later search from inside it for goals outside it fails the same way.
///
/// Seat amendment (Wolf, 2026-12-06): a `desperate` (miserable) dwarf that finds neither then
/// looks for a loose berries item no dwarf holds a haul of, then a forage-marked ripe bush whose
/// forage job nobody holds. `tend_hunger` spends that haul job, or that mark and its job.
// NOTE: two floods per hungry dwarf per look when no food is reachable. AC 9 measures the cost.
fn find_meal(
    ecs: &EcsWorld,
    blocked: &BTreeSet<Pos>,
    from: Pos,
    desperate: bool,
    failed: &mut Vec<BTreeSet<Pos>>,
) -> Option<(JobKind, Pos, Vec<Pos>)> {
    let tick = ecs.resource::<Tick>().0;
    let terrain = ecs.resource::<Terrain>();
    let zones = &ecs.resource::<Zones>().0;
    let jobs = ecs.resource::<Jobs>();
    let items = uncarried_stones(ecs);
    let stored = split_stored(ecs).0;
    let cells_of = |kind: JobKind, target: Pos| {
        let job = Job {
            id: JobId(0),
            kind,
            target,
            created_tick: tick,
            retry_after: 0,
        };
        work_positions_with(terrain, blocked, zones, &items, job, None, &mut None)
    };
    // The hauls and forage jobs some dwarf holds: a desperate dwarf leaves their food alone.
    let held = || -> Vec<Job> {
        ecs.iter_entities()
            .filter_map(|entity| entity.get::<CurrentJob>()?.0)
            .filter_map(|id| jobs.by_id.get(&id).copied())
            .collect()
    };
    let berries = |loose: bool| -> Vec<(JobKind, Pos, BTreeSet<Pos>)> {
        let held = if loose { held() } else { Vec::new() };
        items
            .iter()
            .filter(|(item, _)| stored.contains(item) != loose && !jobs.eat_items.contains(item))
            .filter(|(item, _)| {
                !held
                    .iter()
                    .any(|job| job.kind == JobKind::Haul { item: **item })
            })
            .filter(|(item, _)| {
                item_entity(ecs, **item)
                    .and_then(|entity| ecs.get::<Item>(entity))
                    .is_some_and(|kind| kind.0 == ItemKind::Berries)
            })
            .map(|(item, pos)| {
                let kind = JobKind::Eat { item: *item };
                (kind, *pos, cells_of(kind, *pos))
            })
            .collect()
    };
    let designations = &ecs.resource::<Designations>().0;
    let bushes = |marked: bool| -> Vec<(JobKind, Pos, BTreeSet<Pos>)> {
        let held = if marked { held() } else { Vec::new() };
        ecs.resource::<Plants>()
            .by_pos
            .iter()
            .filter(|(pos, plant)| {
                tick >= plant.ripe_at
                    && if marked {
                        // Only a forage mark: a channel over a bush is a dig.
                        designations.get(*pos) == Some(&DesignationKind::Forage)
                            && !held.iter().any(|job| job.target == **pos)
                    } else {
                        !jobs.targets.contains(*pos) && !designations.contains_key(*pos)
                    }
            })
            .map(|(pos, _)| (JobKind::EatPlant, *pos, cells_of(JobKind::EatPlant, *pos)))
            .collect()
    };
    let mut nearest = |candidates: Vec<(JobKind, Pos, BTreeSet<Pos>)>| {
        let goals: BTreeSet<Pos> = candidates
            .iter()
            .flat_map(|(_, _, cells)| cells.iter().copied())
            .collect();
        if goals.is_empty()
            || failed
                .iter()
                .any(|component| component.contains(&from) && goals.is_disjoint(component))
        {
            return None;
        }
        let mut nodes = terrain.tiles.len();
        match astar_with_budget(terrain, blocked, from, &goals, &mut nodes) {
            (Some(path), false, _) => {
                let end = path.last().copied().unwrap_or(from);
                candidates
                    .into_iter()
                    .find(|(_, _, cells)| cells.contains(&end))
                    .map(|(kind, target, _)| (kind, target, path))
            }
            (None, false, explored) => {
                if !explored.is_empty() {
                    failed.push(explored);
                }
                None
            }
            (_, true, _) => unreachable!("a meal search sized to the world cannot run out"),
        }
    };
    nearest(berries(false))
        .or_else(|| nearest(bushes(false)))
        .or_else(|| desperate.then(|| nearest(berries(true))).flatten())
        .or_else(|| desperate.then(|| nearest(bushes(true))).flatten())
}

/// 13.10: hunger rises, and a hungry dwarf with empty hands sets out to eat. Chained after
/// `advance_tick`, and nothing at all while the world's setting is off. Exclusive, because taking
/// a dwarf off his trade job calls `release_claim`.
///
/// Each dwarf, ascending `Id`, that is hungry, holds no meal and carries nothing looks for one
/// on its look tick (`(tick + id) % RETRY_COOLDOWN == 0`, stateless). Found, it lets go of its
/// trade job (which stays queued) and is handed the meal job with its path, as a forage trip's
/// Haul is handed to its hauler. A miserable dwarf lets go of its trade job anyway.
fn tend_hunger(ecs: &mut EcsWorld) {
    if !ecs.resource::<HungerOn>().0 {
        return;
    }
    let tick = ecs.resource::<Tick>().0;
    let mut dwarves: Vec<(Id, Entity)> = ecs
        .iter_entities()
        .filter(|entity| entity.contains::<Dwarf>())
        .filter_map(|entity| Some((*entity.get::<Id>()?, entity.id())))
        .collect();
    dwarves.sort_by_key(|(id, _)| *id);
    for (_, entity) in &dwarves {
        let mut hunger = ecs
            .get_mut::<Hunger>(*entity)
            .expect("every dwarf has a hunger");
        hunger.0 = hunger.0.saturating_add(1);
    }
    // Nobody here carries anything or drops anything, so the blocked cells hold for the call.
    let blocked = world_blocked(ecs);
    let mut failed = Vec::new();
    for (id, entity) in dwarves {
        let hunger = ecs
            .get::<Hunger>(entity)
            .expect("every dwarf has a hunger")
            .0;
        if hunger < EAT_AT {
            continue;
        }
        // 13.10 review (Wolf, D1 (a)): an arrival looks for no meal until its walk-in ends, as
        // `release_claim` would end the walk-in where he ate. His hunger still rises.
        if ecs.entity(entity).contains::<Arriving>() {
            continue;
        }
        let held = ecs
            .get::<CurrentJob>(entity)
            .and_then(|current| current.0)
            .and_then(|job| ecs.resource::<Jobs>().by_id.get(&job).copied());
        if held.is_some_and(|job| trade(job.kind).is_none()) {
            continue;
        }
        // NOTE: a carrier is not interrupted until his hands are empty, so hunger drops no stone
        // or load on the ground: a delivery, a clearing set-down or a forage trip ends first.
        if ecs
            .get::<Carrying>(entity)
            .is_some_and(|carrying| carrying.0.is_some())
        {
            continue;
        }
        if (tick + u64::from(id.0)).is_multiple_of(RETRY_COOLDOWN) {
            let pos = *ecs.get::<Pos>(entity).expect("every dwarf has a position");
            let desperate = miserable(hunger);
            if let Some((kind, target, path)) =
                find_meal(ecs, &blocked, pos, desperate, &mut failed)
            {
                release_claim(ecs, entity);
                if desperate {
                    // Seat amendment: a loose item's haul job and a marked bush's mark and forage
                    // job are spent (nobody holds them: `find_meal`). Neither exists otherwise.
                    if kind == JobKind::EatPlant {
                        remove_forage_mark(ecs, target);
                    }
                    let spent: Vec<JobId> = ecs
                        .resource::<Jobs>()
                        .iter()
                        .filter(|job| match kind {
                            JobKind::Eat { item } => job.kind == JobKind::Haul { item },
                            _ => job.kind == JobKind::Forage && job.target == target,
                        })
                        .map(|job| job.id)
                        .collect();
                    for job in spent {
                        ecs.resource_mut::<Jobs>().remove(job);
                    }
                }
                let mut jobs = ecs.resource_mut::<Jobs>();
                let job_id = jobs.next_job_id();
                let inserted = jobs.insert(Job {
                    id: job_id,
                    kind,
                    target,
                    created_tick: tick,
                    retry_after: 0,
                });
                debug_assert!(inserted, "find_meal offers only food no job names");
                ecs.get_mut::<CurrentJob>(entity)
                    .expect("every dwarf has a current job")
                    .0 = Some(job_id);
                ecs.entity_mut(entity).insert((Path(path), WorkProgress(0)));
                continue;
            }
        }
        if miserable(hunger) && held.is_some() {
            release_claim(ecs, entity);
        }
    }
}

/// 13.10: a meal job ends with its meal, or here: when nobody holds it, or its food is gone (an
/// item no longer a stored berries item, or for a miserable eater an uncarried one; a bush lost,
/// not ripe or marked). Its holder lets go. Last
/// in the tick, and after every rect command (a removed stockpile, a mark), so a save never holds a
/// meal job without its eater or its food (simd's load refusals).
fn retire_meals(ecs: &mut EcsWorld) {
    // 13.10 review: no meal stands with hunger off (simd refuses one in a save), so skip the scan.
    if !ecs.resource::<HungerOn>().0 {
        return;
    }
    let meals: Vec<Job> = ecs
        .resource::<Jobs>()
        .iter()
        .filter(|job| trade(job.kind).is_none())
        .copied()
        .collect();
    if meals.is_empty() {
        return;
    }
    let tick = ecs.resource::<Tick>().0;
    let holders: BTreeMap<JobId, Entity> = ecs
        .iter_entities()
        .filter(|entity| entity.contains::<Dwarf>())
        .filter_map(|entity| Some((entity.get::<CurrentJob>()?.0?, entity.id())))
        .collect();
    let uncarried = uncarried_stones(ecs);
    let stored = split_stored(ecs).0;
    for job in meals {
        let holder = holders.get(&job.id).copied();
        let food = match job.kind {
            JobKind::Eat { item } => {
                // Seat amendment: only a miserable dwarf eats berries off the pile.
                let desperate = holder
                    .and_then(|holder| ecs.get::<Hunger>(holder))
                    .is_some_and(|hunger| miserable(hunger.0));
                (stored.contains(&item) || desperate && uncarried.contains_key(&item))
                    && item_entity(ecs, item)
                        .and_then(|entity| ecs.get::<Item>(entity))
                        .is_some_and(|kind| kind.0 == ItemKind::Berries)
            }
            // 13.10 review: a bush marked after its eater set out is the player's, not food.
            _ => {
                ecs.resource::<Plants>()
                    .by_pos
                    .get(&job.target)
                    .is_some_and(|plant| tick >= plant.ripe_at)
                    && !ecs.resource::<Designations>().0.contains_key(&job.target)
            }
        };
        if food && holder.is_some() {
            continue;
        }
        ecs.resource_mut::<Jobs>().remove(job.id);
        if let Some(holder) = holder {
            release_claim(ecs, holder);
        }
    }
}

// AD-12: one claiming system. It filters by trade (a dwarf is considered only for jobs whose
// `trade` is his profession), then FIFO by `JobId`, ascending dwarf `Id`, reaction delay and
// `retry_after`. Every search gets a fresh budget of the world's cell count (#159).
#[allow(clippy::too_many_arguments)]
fn claim_jobs(
    mut commands: Commands,
    seed: Res<Seed>,
    tick: Res<Tick>,
    terrain: Res<Terrain>,
    zones: Res<Zones>,
    mut jobs: ResMut<Jobs>,
    stones: Query<(&Id, &Pos), With<Item>>,
    emitters: Query<&Pos, With<Emitter>>,
    hunger_on: Res<HungerOn>,
    hungers: Query<(&Id, &Hunger)>,
    mut dwarves: Query<(Entity, &Id, &Pos, &mut CurrentJob, &Carrying, &Profession)>,
) {
    // 13.10: a miserable dwarf claims no trade job. Not built while the hunger setting is off.
    let wretched: BTreeSet<Id> = if hunger_on.0 {
        hungers
            .iter()
            .filter(|(_, hunger)| miserable(hunger.0))
            .map(|(id, _)| *id)
            .collect()
    } else {
        BTreeSet::new()
    };
    let mut dwarves: Vec<_> = dwarves.iter_mut().collect();
    dwarves.sort_by_key(|(_, id, _, _, _, _)| **id);
    let mut claimed: BTreeSet<_> = dwarves
        .iter()
        .filter_map(|(_, _, _, current, _, _)| current.0)
        .collect();
    let carried: BTreeSet<u32> = dwarves
        .iter()
        .filter_map(|(_, _, _, _, carrying, _)| carrying.0)
        .collect();
    let items: BTreeMap<u32, Pos> = stones
        .iter()
        .filter(|(id, _)| !carried.contains(&id.0))
        .map(|(id, pos)| (id.0, *pos))
        .collect();
    // Emitters plus every uncarried item (#162): items block claim-time reachability like fires.
    let blocked = blocked_cells(emitters.iter().chain(items.values()));
    // Walkable components that a COMPLETED failed search has already flooded (#132), kept from the
    // last call (13.8b) while they still hold: `set_tile` drops them, and so does a cell that was
    // in the last call's `blocked` and is not in this one (a lifted stone). A cell entering
    // `blocked` keeps them: closing a cell cannot make anything reachable.
    // NOTE: a search expands each cell at most once (the heuristic is consistent), so a budget of
    // the world's cell count cannot run out. An unreachable job costs one flood of its component,
    // cached here until the ground opens.
    let mut components: Vec<BTreeSet<Pos>> = Vec::new();
    {
        let (was_blocked, kept) = std::mem::take(
            &mut *terrain
                .kept_failures
                .lock()
                .expect("nothing panics holding the kept failures"),
        );
        if was_blocked.is_subset(&blocked) {
            components = kept;
        }
    }
    #[cfg(test)]
    let kept_components = components.len();

    // The one test of whether a dwarf tries a job this tick: his trade, no job, past his reaction
    // delay. It gates both the early skip below and `attempted`, so the two cannot drift.
    let can_try = |job: &Job, id: Id, profession: Profession, free: bool| {
        trade(job.kind) == Some(profession)
            && free
            && !wretched.contains(&id)
            && tick.0
                >= job
                    .created_tick
                    .saturating_add(reaction_delay(seed.0, id, job.id))
    };
    let jobs_in_order: Vec<_> = jobs.iter().copied().collect();
    // The pile's free cells read only terrain, `blocked` and zones, all fixed for this call: found
    // by the first haul job, shared by every other.
    let mut pile = None;
    let mut forage_turn_done = false;
    for job in jobs_in_order {
        if claimed.contains(&job.id) || tick.0 < job.retry_after {
            continue;
        }
        // No dwarf can try it: building its goal sets would be wasted, and no cooldown is stamped.
        if !dwarves.iter().any(|(_, id, _, current, _, profession)| {
            can_try(&job, **id, **profession, current.0.is_none())
        }) {
            continue;
        }
        // 13.9 Amendment 1 (Q9): forage is the one kind that is not oldest-first. At its first
        // forage job's turn, each free hauler searches ONCE to the union of the work cells of every
        // forage job he may try, and claims the job whose cells the path ends in (lowest `JobId`
        // on a tie): the nearest bush by path, not the oldest mark. That turn serves every forage
        // job, so later ones are skipped. A job gets a cooldown only when a search failed for it
        // and no hauler's search succeeded with it among his goals.
        if job.kind == JobKind::Forage {
            if forage_turn_done {
                continue;
            }
            forage_turn_done = true;
            let forage: Vec<(Job, BTreeSet<Pos>)> = jobs
                .iter()
                .filter(|other| {
                    other.kind == JobKind::Forage
                        && !claimed.contains(&other.id)
                        && tick.0 >= other.retry_after
                })
                .map(|other| {
                    #[cfg(test)]
                    CLAIM_SET_BUILDS.with(|n| n.set(n.get() + 1));
                    let cells = work_positions_with(
                        &terrain, &blocked, &zones.0, &items, *other, None, &mut pile,
                    );
                    (*other, cells)
                })
                .collect();
            let mut failed = BTreeSet::new();
            let mut reached = BTreeSet::new();
            for (entity, id, pos, current, load, profession) in dwarves.iter_mut() {
                debug_assert!(
                    current.0.is_some() || load.0.is_none(),
                    "a dwarf holding no job must be carrying nothing"
                );
                if current.0.is_some() {
                    continue;
                }
                let tryable: Vec<&(Job, BTreeSet<Pos>)> = forage
                    .iter()
                    .filter(|(other, _)| {
                        !claimed.contains(&other.id) && can_try(other, **id, **profession, true)
                    })
                    .collect();
                if tryable.is_empty() {
                    continue;
                }
                let goals: BTreeSet<Pos> = tryable
                    .iter()
                    .flat_map(|(_, cells)| cells.iter().copied())
                    .collect();
                if components
                    .iter()
                    .any(|component| component.contains(*pos) && goals.is_disjoint(component))
                {
                    failed.extend(tryable.iter().map(|(other, _)| other.id));
                    continue;
                }
                let mut nodes = terrain.tiles.len();
                let path = match astar_with_budget(&terrain, &blocked, **pos, &goals, &mut nodes) {
                    (Some(path), false, _) => path,
                    (None, false, explored) => {
                        components.push(explored);
                        failed.extend(tryable.iter().map(|(other, _)| other.id));
                        continue;
                    }
                    (_, true, _) => {
                        unreachable!("a forage search sized to the world cannot run out")
                    }
                };
                let end = path.last().copied().unwrap_or(**pos);
                let chosen = tryable
                    .iter()
                    .find(|(_, cells)| cells.contains(&end))
                    .expect("the path ends in one of the goals")
                    .0
                    .id;
                reached.extend(tryable.iter().map(|(other, _)| other.id));
                current.0 = Some(chosen);
                commands
                    .entity(*entity)
                    .insert((Path(path), WorkProgress(0)));
                claimed.insert(chosen);
            }
            let cooldown_until = tick.0.saturating_add(RETRY_COOLDOWN);
            for (other, _) in &forage {
                if failed.contains(&other.id)
                    && !reached.contains(&other.id)
                    && !claimed.contains(&other.id)
                {
                    jobs.get_mut(other.id)
                        .expect("iterated job still exists")
                        .retry_after = cooldown_until;
                }
            }
            continue;
        }
        // A claimable dwarf holds no job, and by AC10 therefore carries nothing — so one goal
        // set serves every candidate.
        let goals = work_positions_with(&terrain, &blocked, &zones.0, &items, job, None, &mut pile);
        #[cfg(test)]
        CLAIM_SET_BUILDS.with(|n| n.set(n.get() + 1));
        // A haul's delivery leg: the stone must also have somewhere reachable to go (#132).
        let delivery = match job.kind {
            JobKind::Haul { item } => {
                #[cfg(test)]
                CLAIM_SET_BUILDS.with(|n| n.set(n.get() + 1));
                Some(work_positions_with(
                    &terrain,
                    &blocked,
                    &zones.0,
                    &items,
                    job,
                    Some(item),
                    &mut pile,
                ))
            }
            _ => None,
        };
        let mut attempted = false;
        let mut assigned = false;
        for (entity, id, pos, current, carrying, profession) in dwarves.iter_mut() {
            // NOTE: a trade with no dwarf leaves its jobs unclaimed and silent, by Wolf's ruling
            // (12.6 Task 0.2); the roster is the player's signal.
            // Before `attempted`: a dwarf of another trade must not stamp a cooldown on this job.
            debug_assert!(
                current.0.is_some() || carrying.0.is_none(),
                "a dwarf holding no job must be carrying nothing"
            );
            if can_try(&job, **id, **profession, current.0.is_none()) {
                attempted = true;
                // A component belongs to its start: it proves nothing for a dwarf outside it.
                if components.iter().any(|component| {
                    component.contains(*pos)
                        && (goals.is_disjoint(component)
                            || delivery.as_ref().is_some_and(|d| d.is_disjoint(component)))
                }) {
                    continue;
                }
                if let Some(delivery) = &delivery {
                    let mut budget = terrain.tiles.len();
                    match astar_with_budget(&terrain, &blocked, **pos, delivery, &mut budget) {
                        (Some(_), false, _) => {}
                        (None, false, explored) => {
                            components.push(explored);
                            continue;
                        }
                        (_, true, _) => {
                            unreachable!("a search sized to the world cannot run out")
                        }
                    }
                }
                let mut budget = terrain.tiles.len();
                let path = match astar_with_budget(&terrain, &blocked, **pos, &goals, &mut budget) {
                    (Some(path), false, _) => path,
                    (None, false, explored) => {
                        components.push(explored);
                        continue;
                    }
                    (_, true, _) => unreachable!("a search sized to the world cannot run out"),
                };
                current.0 = Some(job.id);
                commands
                    .entity(*entity)
                    .insert((Path(path), WorkProgress(0)));
                claimed.insert(job.id);
                assigned = true;
                break;
            }
        }
        if attempted && !assigned {
            jobs.get_mut(job.id)
                .expect("iterated job still exists")
                .retry_after = tick.0.saturating_add(RETRY_COOLDOWN);
        }
    }
    #[cfg(test)]
    CLAIM_FAILED_FLOODED.with(|n| {
        n.set(
            n.get()
                + components[kept_components..]
                    .iter()
                    .map(BTreeSet::len)
                    .sum::<usize>(),
        )
    });
    // An empty set (no goals to search for) skips nobody, and is never kept.
    components.retain(|component| !component.is_empty());
    *terrain
        .kept_failures
        .lock()
        .expect("nothing panics holding the kept failures") = (blocked, components);
}

#[derive(Component)]
struct Wander {
    home: Pos,
    cooldown: u32,
}

/// 13.8: a dwarf walking in from the valley edge to `to`, a free cell near the camp. `wander`
/// plans (and, after a `clear_paths`, re-plans) the walk. It ends within `WANDER_RADIUS` of `to`,
/// when a job takes the dwarf (`release_claim`), when no route exists, or where the dwarf stands
/// once it has waited `ARRIVAL_PATIENCE_TICKS` on an occupied tile (`waited`, reset by a step).
#[derive(Component)]
struct Arriving {
    to: Pos,
    waited: u32,
}

/// 13.8: the world setting that lets groups arrive. Off for every `generate_with_crew` world and
/// every old scenario; saved with the world (`SaveState.arrivals`).
#[derive(Resource)]
struct Arrivals(bool);

/// 13.10: the world setting that makes dwarves hungry. Off for every `generate*` world and every
/// old scenario; on in the fresh game. Saved with the world (`SaveState.hunger`).
#[derive(Resource)]
struct HungerOn(bool);

#[derive(Resource)]
struct WanderRng(ChaCha8Rng);

#[derive(Resource)]
struct Tick(pub u64);

#[derive(Resource)]
struct Seed(u64);

#[derive(Resource, Default)]
struct Designations(BTreeMap<Pos, DesignationKind>);

#[derive(Resource, Default)]
struct Zones(BTreeSet<Pos>);

/// 13.9: a berry bush. Ripe means `tick >= ripe_at`; nothing ticks per plant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plant {
    pub ripe_at: u64,
}

/// Plants are sim state of their own, keyed by the standable cell they stand on: not tiles, not
/// entities, no `Id`. `changed` is what the wire has not heard yet (`Terrain.dirty`'s twin).
#[derive(Resource, Default)]
struct Plants {
    by_pos: BTreeMap<Pos, Plant>,
    changed: BTreeSet<Pos>,
}

/// The tile grid lives in the ECS so systems can read it; `World` delegates.
#[derive(Resource)]
struct Terrain {
    dims: Dims,
    tiles: Vec<Tile>,
    dirty: BTreeSet<Pos>,
    pile_ground: Mutex<PileGround>,
    /// 13.8b: what `claim_jobs` keeps between calls: the `blocked` set of its last call and the
    /// walkable components its completed failed searches flooded then. Derived, never saved.
    /// `set_tile` drops it; a call keeps it only while every cell of that `blocked` is still in
    /// its own (a cell entering `blocked` cannot make anything reachable, one leaving can).
    kept_failures: Mutex<(BTreeSet<Pos>, Vec<BTreeSet<Pos>>)>,
}

/// What `pile_targets` keeps, for the zones it was found for. `open`: the ground its entrance
/// floods have classified, true when a flood found open ground; the floods read terrain and zones
/// only, so the answers hold until one changes. `memo`: the last depth map, with its key, the
/// `blocked` cells among `near` (the zone cells and their side neighbours, the only cells whose
/// `blocked` the map reads). An equal key means the same answer. `set_tile` drops `open` and
/// `memo`; a zones change resets everything.
#[derive(Default)]
struct PileGround {
    zones: BTreeSet<Pos>,
    open: BTreeMap<Pos, bool>,
    near: BTreeSet<Pos>,
    memo: Option<(BTreeSet<Pos>, BTreeMap<Pos, u32>)>,
}

impl Terrain {
    fn tile(&self, p: Pos) -> Option<Tile> {
        if p.x < 0
            || p.y < 0
            || p.z < 0
            || p.x >= self.dims.x as i32
            || p.y >= self.dims.y as i32
            || p.z >= self.dims.z as i32
        {
            return None;
        }

        Some(self.tiles[worldgen::index(self.dims, p.x as u32, p.y as u32, p.z as u32)])
    }

    fn set_tile(&mut self, p: Pos, tile: Tile) -> bool {
        if self.tile(p).is_none() {
            return false;
        }

        let index = worldgen::index(self.dims, p.x as u32, p.y as u32, p.z as u32);
        self.tiles[index] = tile;
        self.dirty.insert(p);
        let kept = self
            .pile_ground
            .get_mut()
            .expect("nothing panics holding the pile ground");
        kept.open.clear();
        kept.memo = None;
        self.kept_failures
            .get_mut()
            .expect("nothing panics holding the kept failures")
            .1
            .clear();
        true
    }

    fn drain_dirty(&mut self) -> Vec<(Pos, Tile)> {
        std::mem::take(&mut self.dirty)
            .into_iter()
            .map(|pos| {
                let tile = self
                    .tile(pos)
                    .expect("dirty positions must have passed set_tile bounds checking");
                (pos, tile)
            })
            .collect()
    }

    fn is_standable(&self, p: Pos) -> bool {
        matches!(self.tile(p), Some(Tile::Empty))
            && matches!(
                self.tile(Pos { z: p.z - 1, ..p }),
                Some(Tile::Solid(_) | Tile::Ramp(_))
            )
    }
}

/// Can a dwarf stand here — the ONE rule both movement paths ask.
///
/// Standable terrain, and not a cell a fire occupies. Both halves matter and they are deliberately
/// in one function: job routing (`astar_neighbours`) and idle movement (`wander`) previously each
/// carried their own `is_standable` check, and a rule added to one of them would have been a rule
/// the other quietly ignored. A dwarf that cannot be routed through a fire but can wander into one
/// is not fixed. See issue #74.
fn is_walkable(terrain: &Terrain, blocked: &BTreeSet<Pos>, candidate: Pos) -> bool {
    terrain.is_standable(candidate) && !blocked.contains(&candidate)
}

/// The cells a dwarf must not enter: every emitter's own tile and every UNCARRIED item's tile.
///
/// Items (#162, 12.9): a stone or log lying on a tile blocks it for walking, like a fire does. A
/// carried item occupies no tile, so callers pass only `uncarried_stones`. Dwarves are NOT here:
/// they move within a system call (see `dwarf_tiles`).
///
/// `spawn_dwarves` already refuses to PLACE a dwarf on one; nothing stopped a dwarf walking through
/// afterwards, which is what Wolf saw from the seat — dwarves crossing the campfire, their shadows
/// swinging through a large angle as they passed the point light's own position.
///
/// NOTE: emitters are static after worldgen (`spawn_emitters` is the only producer), but this is
/// derived from the live query rather than cached in a resource, so an emitter added later is
/// blocked without anyone remembering to invalidate anything.
fn blocked_cells<'a>(positions: impl Iterator<Item = &'a Pos>) -> BTreeSet<Pos> {
    positions.copied().collect()
}

/// `blocked_cells` read from the live world, for the callers that hold no per-call set of their own.
fn world_blocked(ecs: &mut EcsWorld) -> BTreeSet<Pos> {
    let emitters: Vec<Pos> = ecs
        .query_filtered::<&Pos, With<Emitter>>()
        .iter(ecs)
        .copied()
        .collect();
    let stones = uncarried_stones(ecs);
    blocked_cells(emitters.iter().chain(stones.values()))
}

fn side_neighbours(p: Pos) -> [Pos; 4] {
    [(-1, 0), (1, 0), (0, -1), (0, 1)].map(|(dx, dy)| Pos {
        x: p.x + dx,
        y: p.y + dy,
        z: p.z,
    })
}

#[cfg(test)]
thread_local! {
    /// Cells `pile_targets`' entrance floods have taken off the queue: the cost test's count.
    static FLOODED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// `pile_targets` calls answered from the memo: the hit test's count.
    static MEMO_HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Goal and delivery sets `claim_jobs` has built: the skip test's count.
    static CLAIM_SET_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Cells flooded by `claim_jobs`' failed searches: the kept-failure test's count.
    static CLAIM_FAILED_FLOODED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// `pile_targets` calls: the once-per-claim test's count.
    static PILE_TARGETS_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Stone maps `execute_jobs` has built: the once-per-call test's count.
    static STONE_MAP_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Cells flooded by `execute_jobs`' failed re-plans: the once-per-component test's count.
    static REPLAN_FAILED_FLOODED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Pile cells `work_positions_with` has found to fill its `pile`: the shared-pile test's count.
    static PILE_FILLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Every free stockpile cell and how deep it lies: the breadth-first layer from the walkable
/// non-pile cells around the zone (a cell touching one is depth 1). Deep cells fill first, so a
/// pile fills from the inside out. The layers run through FREE cells only (#184): a free cell
/// walled in by taken ones (an item lies on them) is no target, so it cannot hold the deepest
/// layer and stop every delivery to the cells a hauler can still reach.
///
/// A walkable non-pile neighbour is a way in only if it reaches ground outside the pile (12.12 Q3):
/// a pile ringing the campfire surrounds the fire's neighbours, and counting those as ways in let
/// the middle of the band fill first and seal the free cells off from every hauler.
///
/// NOTE: a pile cell this never reaches (no walkable non-pile ground around its part of the zone)
/// is not a target; such a zone takes no deliveries. Cells are joined by same-z 4-neighbours only.
/// "Outside" is a flood over non-pile walkable ground, ramps included (`astar_neighbours`). One that
/// runs dry is a pocket, whatever borders it (pile, rock, a drop or the map edge). One that reaches
/// a cell outside the x/y box round every pile cell on the map, or 4 x the zone size + 16 cells
/// (every pile counts), is open ground. Enclosed ground still reads as open, and a band two or more
/// deep round it can seal as before, when:
/// - it reaches past the box: the box ignores z, so a ramp down from the hole to a closed cellar
///   that runs out of it does it, and so does a pile-and-rock pocket running past it;
/// - it is bigger than the cap: a lone square band two deep and 39 cells on a side (hole 35: cap
///   1,200 < 1,225 cells; at 38 the hole is a pocket). A lone one-wide ring reads open past the
///   cap too, from 20 on a side, but fills: each of its cells touches the outside.
///
/// The box exit is the cheap one: flooding to the cap on every haul claim and delivery cost 17x
/// the tick (12.12 Task 2b). Ground between spread piles lies inside the box, so its floods still
/// run to the cap; the answers are kept in `Terrain::pile_ground` until a tile or the zones change
/// (review run 2), so they run again after each dig, not on each claim.
///
/// The depth map itself is kept too, keyed by the `blocked` cells among the zone cells and their
/// side neighbours: nothing else in `blocked` is read. A call with an equal key returns the last
/// answer; a `set_tile` or a zones change drops it.
///
/// NOTE: a hit still builds its key and clones the map (13.2: pile_targets is still 42–46% of a
/// pile scenario's tick after the memo); not optimised further.
fn pile_targets(
    terrain: &Terrain,
    blocked: &BTreeSet<Pos>,
    zones: &BTreeSet<Pos>,
) -> BTreeMap<Pos, u32> {
    #[cfg(test)]
    PILE_TARGETS_CALLS.with(|n| n.set(n.get() + 1));
    let cap = 4 * zones.len() + 16;
    // The zones' x/y bounding box (empty with no zones).
    let xs = || zones.iter().map(|p| p.x);
    let ys = || zones.iter().map(|p| p.y);
    let (box_x, box_y) = (xs().min()..=xs().max(), ys().min()..=ys().max());
    let in_box = |p: Pos| box_x.contains(&Some(p.x)) && box_y.contains(&Some(p.y));
    // Loose stones and haulers move, so they do not fence ground off: only terrain does.
    let no_items = BTreeSet::new();
    let mut kept = terrain
        .pile_ground
        .lock()
        .expect("nothing panics holding the pile ground");
    if kept.zones != *zones {
        *kept = PileGround {
            zones: zones.clone(),
            open: BTreeMap::new(),
            near: zones
                .iter()
                .flat_map(|&cell| side_neighbours(cell).into_iter().chain([cell]))
                .collect(),
            memo: None,
        };
    }
    let key: BTreeSet<Pos> = blocked
        .iter()
        .copied()
        .filter(|p| kept.near.contains(p))
        .collect();
    if let Some((memo_key, memo)) = &kept.memo
        && *memo_key == key
    {
        #[cfg(test)]
        MEMO_HITS.with(|n| n.set(n.get() + 1));
        return memo.clone();
    }
    let ground = &mut kept.open;
    let mut open_ground = |start: Pos| -> bool {
        if let Some(&open) = ground.get(&start) {
            return open;
        }
        let mut seen = BTreeSet::from([start]);
        let mut flood = VecDeque::from([start]);
        let mut open = false;
        while let Some(cell) = flood.pop_front() {
            #[cfg(test)]
            FLOODED.with(|n| n.set(n.get() + 1));
            if let Some(&known) = ground.get(&cell) {
                open = known;
                break;
            }
            if seen.len() >= cap || !in_box(cell) {
                open = true;
                break;
            }
            for n in astar_neighbours(terrain, &no_items, cell) {
                if !zones.contains(&n) && seen.insert(n) {
                    flood.push_back(n);
                }
            }
        }
        for cell in seen {
            ground.insert(cell, open);
        }
        open
    };
    let mut depth: BTreeMap<Pos, u32> = BTreeMap::new();
    let mut queue = VecDeque::new();
    for &cell in zones {
        if is_walkable(terrain, blocked, cell)
            && side_neighbours(cell)
                .iter()
                .any(|n| !zones.contains(n) && is_walkable(terrain, blocked, *n) && open_ground(*n))
        {
            depth.insert(cell, 1);
            queue.push_back(cell);
        }
    }
    while let Some(cell) = queue.pop_front() {
        let deeper = depth[&cell] + 1;
        for n in side_neighbours(cell) {
            if zones.contains(&n) && is_walkable(terrain, blocked, n) && !depth.contains_key(&n) {
                depth.insert(n, deeper);
                queue.push_back(n);
            }
        }
    }
    kept.memo = Some((key, depth.clone()));
    depth
}

/// The ONE rule for where a delivery lands: the deepest free pile cell 4-adjacent to `from`,
/// lowest `Pos` on a tie. `work_positions` sends a hauler to the neighbours of the deepest free
/// cells and the drop reads this, so they cannot disagree. A cell `refused` takes (a dwarf stands
/// on it, or filling it walls a dwarf in; #182) is skipped, and the next deepest one is used.
/// `refused` is asked about pile cells only: it can flood the map.
fn drop_cell(
    targets: &BTreeMap<Pos, u32>,
    from: Pos,
    refused: impl Fn(Pos) -> bool,
) -> Option<Pos> {
    side_neighbours(from)
        .into_iter()
        .filter_map(|cell| Some((*targets.get(&cell)?, Reverse(cell))))
        .filter(|(_, Reverse(cell))| !refused(*cell))
        .max()
        .map(|(_, Reverse(cell))| cell)
}

/// Filling `cell` walls a dwarf in (#182): closing it cuts its walkable neighbours into pieces,
/// and a dwarf (the one filling it included) stands in a piece smaller than the largest. Sealing
/// off a pocket nobody stands in is allowed.
///
/// #201 (Wolf, 12.10b seat): only a dwarf the fill strands NEWLY counts. One already in a smaller
/// piece with `cell` open is caged already, and refusing every fill beside him refused his rescue
/// dig forever. NOTE: so a fill may split an already-caged dwarf's pocket smaller.
///
/// NOTE: a piece is measured up to `MAX_ASTAR_NODES` tiles, so two pieces past that both read as
/// the world and neither walls anybody in. No caller fills a cell a dwarf stands on (every drop
/// refuses a dwarf's tile, and a channel counts its occupant where it falls in both its cut and
/// its landing check, #195/#197), except the walled-in carrier's last-resort drop in
/// `release_claim`.
fn walls_in_a_dwarf(
    terrain: &Terrain,
    blocked: &BTreeSet<Pos>,
    dwarves: &BTreeSet<Pos>,
    cell: Pos,
) -> bool {
    let sides = sides_of(terrain, blocked, cell);
    let mut closed = blocked.clone();
    closed.insert(cell);
    let after = stranded(terrain, &closed, dwarves, sides.clone());
    // The second flood runs only when the first strands somebody.
    !after.is_empty() && !after.is_subset(&stranded(terrain, blocked, dwarves, sides))
}

/// A moved item must not close an idle dwarf's last same-level wander exit (#186).
fn closes_last_level_exit(
    terrain: &Terrain,
    blocked: &BTreeSet<Pos>,
    dwarves: &BTreeSet<Pos>,
    cell: Pos,
) -> bool {
    terrain.is_standable(cell)
        && dwarves.iter().any(|dwarf| {
            side_neighbours(*dwarf).contains(&cell)
                && side_neighbours(*dwarf)
                    .into_iter()
                    .filter(|side| terrain.is_standable(*side) && !blocked.contains(side))
                    .count()
                    == 1
        })
}

/// The tiles a dwarf can step to from `cell`, with `cell` itself closed: where the floods of
/// `walls_in_a_dwarf` start.
fn sides_of(terrain: &Terrain, blocked: &BTreeSet<Pos>, cell: Pos) -> Vec<Pos> {
    let mut closed = blocked.clone();
    closed.insert(cell);
    astar_neighbours(terrain, &closed, cell)
}

/// `walls_in_a_dwarf` with the floods started from `sides`, which a channel takes from the terrain
/// BEFORE its cut (#193): after it, the target has no step up and the rim is no side of it.
/// NOTE: it keeps #182's rule, any stranded dwarf: called on the cut terrain, it has no before.
fn walls_in_a_dwarf_from(
    terrain: &Terrain,
    blocked: &BTreeSet<Pos>,
    dwarves: &BTreeSet<Pos>,
    cell: Pos,
    sides: Vec<Pos>,
) -> bool {
    let mut closed = blocked.clone();
    closed.insert(cell);
    !stranded(terrain, &closed, dwarves, sides).is_empty()
}

/// The dwarves standing in a piece smaller than the largest, flooding from `sides` around `closed`.
fn stranded(
    terrain: &Terrain,
    closed: &BTreeSet<Pos>,
    dwarves: &BTreeSet<Pos>,
    sides: Vec<Pos>,
) -> BTreeSet<Pos> {
    // One breadth-first flood per side of `cell`, run in lockstep and merged where two meet. A
    // flood that runs dry is a whole piece; the search stops once one flood is left running and it
    // is larger than every finished piece. So a check costs about the size of the pockets, not of
    // the world (12.9 review run 2: flooding the world per call made it the tick's main cost).
    let mut floods: Vec<(BTreeSet<Pos>, VecDeque<Pos>)> = sides
        .into_iter()
        .map(|side| (BTreeSet::from([side]), VecDeque::from([side])))
        .collect();
    let mut pieces: Vec<BTreeSet<Pos>> = Vec::new();
    loop {
        let largest_piece = pieces.iter().map(BTreeSet::len).max().unwrap_or(0);
        let running = floods
            .iter()
            .filter(|(seen, _)| seen.len() < MAX_ASTAR_NODES)
            .count();
        if running == 0 || (floods.len() == 1 && floods[0].0.len() > largest_piece) {
            break;
        }
        let mut i = 0;
        while i < floods.len() {
            if floods[i].0.len() >= MAX_ASTAR_NODES {
                i += 1;
                continue;
            }
            let Some(tile) = floods[i].1.pop_front() else {
                pieces.push(floods.remove(i).0);
                continue;
            };
            for next in astar_neighbours(terrain, closed, tile) {
                match floods.iter().position(|(seen, _)| seen.contains(&next)) {
                    Some(j) if j != i => {
                        let (seen, queue) = floods.remove(j);
                        if j < i {
                            i -= 1;
                        }
                        floods[i].0.extend(seen);
                        floods[i].1.extend(queue);
                    }
                    Some(_) => {}
                    None => {
                        floods[i].0.insert(next);
                        floods[i].1.push_back(next);
                    }
                }
            }
            i += 1;
        }
    }
    let largest = floods
        .iter()
        .map(|(seen, _)| seen.len())
        .chain(pieces.iter().map(BTreeSet::len))
        .max()
        .unwrap_or(0);
    pieces
        .iter()
        .filter(|piece| piece.len() < largest)
        .flat_map(|piece| dwarves.iter().filter(|dwarf| piece.contains(dwarf)))
        .copied()
        .collect()
}

fn astar_neighbours(terrain: &Terrain, blocked: &BTreeSet<Pos>, from: Pos) -> Vec<Pos> {
    const DIRECTIONS: [(i32, i32); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];
    let mut neighbours = Vec::with_capacity(12);
    for (dx, dy) in DIRECTIONS {
        let candidate = Pos {
            x: from.x + dx,
            y: from.y + dy,
            z: from.z,
        };
        if is_walkable(terrain, blocked, candidate) {
            neighbours.push(candidate);
        }
    }
    for dz in [-1, 1] {
        for (dx, dy) in DIRECTIONS {
            let candidate = Pos {
                x: from.x + dx,
                y: from.y + dy,
                z: from.z + dz,
            };
            let lower = if candidate.z < from.z {
                candidate
            } else {
                from
            };
            if is_walkable(terrain, blocked, candidate)
                && matches!(
                    terrain.tile(Pos {
                        z: lower.z - 1,
                        ..lower
                    }),
                    Some(Tile::Ramp(_))
                )
            {
                neighbours.push(candidate);
            }
        }
    }
    neighbours
}

fn astar_heuristic(from: Pos, goals: &BTreeSet<Pos>) -> u32 {
    goals
        .iter()
        .map(|goal| {
            let horizontal = from.x.abs_diff(goal.x) + from.y.abs_diff(goal.y);
            horizontal.max(from.z.abs_diff(goal.z))
        })
        .min()
        .unwrap_or(0)
}

/// The walkable cells joined to the walkable `goals` under `blocked`, if there are at most
/// `POCKET_CELLS` of them. A move needs its destination walkable and, across a level, a ramp under
/// the lower of the two cells, so every move can be walked back: a search can end on a goal only by
/// stepping into this set.
fn goal_pocket(
    terrain: &Terrain,
    blocked: &BTreeSet<Pos>,
    goals: &BTreeSet<Pos>,
) -> Option<BTreeSet<Pos>> {
    let mut pocket: BTreeSet<Pos> = goals
        .iter()
        .copied()
        .filter(|goal| is_walkable(terrain, blocked, *goal))
        .collect();
    if pocket.len() > POCKET_CELLS {
        return None;
    }
    let mut queue: VecDeque<Pos> = pocket.iter().copied().collect();
    while let Some(cell) = queue.pop_front() {
        for next in astar_neighbours(terrain, blocked, cell) {
            if pocket.insert(next) {
                if pocket.len() > POCKET_CELLS {
                    return None;
                }
                queue.push_back(next);
            }
        }
    }
    Some(pocket)
}

/// 13.8b Task 17: goals shut in a small pocket that `from` cannot step into are out of reach, and
/// the answer is the search's own `None` without the flood of `from`'s side that found it (on
/// seat-like after the big dig, 11 ms a tick of blocked re-routes and 6 ms of claim searches). It
/// spends no budget and gives back no component, so nothing is kept for it: a later search pays
/// the pocket again, never the flood.
fn astar_with_budget(
    terrain: &Terrain,
    blocked: &BTreeSet<Pos>,
    from: Pos,
    goals: &BTreeSet<Pos>,
    nodes_remaining: &mut usize,
) -> (Option<Vec<Pos>>, bool, BTreeSet<Pos>) {
    if goals.is_empty() {
        return (None, false, BTreeSet::new());
    }
    if !goals.contains(&from)
        && goal_pocket(terrain, blocked, goals).is_some_and(|pocket| {
            astar_neighbours(terrain, blocked, from)
                .iter()
                .all(|cell| !pocket.contains(cell))
        })
    {
        debug_assert!(
            astar_search(terrain, blocked, from, goals, &mut terrain.tiles.len())
                .0
                .is_none(),
            "a start that cannot step into the goals' pocket never reaches them"
        );
        return (None, false, BTreeSet::new());
    }
    astar_search(terrain, blocked, from, goals, nodes_remaining)
}

fn astar_search(
    terrain: &Terrain,
    blocked: &BTreeSet<Pos>,
    from: Pos,
    goals: &BTreeSet<Pos>,
    nodes_remaining: &mut usize,
) -> (Option<Vec<Pos>>, bool, BTreeSet<Pos>) {
    let mut open = BinaryHeap::from([Reverse((astar_heuristic(from, goals), from))]);
    let mut came_from = BTreeMap::new();
    let mut costs = BTreeMap::from([(from, 0_u32)]);

    while let Some(Reverse((queued_f, current))) = open.pop() {
        let current_cost = costs[&current];
        if queued_f != current_cost + astar_heuristic(current, goals) {
            continue;
        }
        if *nodes_remaining == 0 {
            return (None, true, BTreeSet::new());
        }
        *nodes_remaining -= 1;
        if goals.contains(&current) {
            let mut path = Vec::new();
            let mut cursor = current;
            while cursor != from {
                path.push(cursor);
                cursor = came_from[&cursor];
            }
            path.reverse();
            return (Some(path), false, BTreeSet::new());
        }

        for neighbour in astar_neighbours(terrain, blocked, current) {
            let next_cost = current_cost + 1;
            if next_cost < costs.get(&neighbour).copied().unwrap_or(u32::MAX) {
                costs.insert(neighbour, next_cost);
                came_from.insert(neighbour, current);
                open.push(Reverse((
                    next_cost + astar_heuristic(neighbour, goals),
                    neighbour,
                )));
            }
        }
    }
    // A completed failure has flooded `from`'s whole walkable component: hand it back.
    (None, false, costs.into_keys().collect())
}

fn astar(
    terrain: &Terrain,
    blocked: &BTreeSet<Pos>,
    from: Pos,
    goals: &BTreeSet<Pos>,
) -> Option<Vec<Pos>> {
    let mut nodes_remaining = MAX_ASTAR_NODES;
    astar_with_budget(terrain, blocked, from, goals, &mut nodes_remaining).0
}

/// The tiles live dwarves stand on. FR49: one dwarf per tile. Each writer of a dwarf's `Pos`
/// (`execute_jobs`, `settle`, `wander`) builds this once per system and keeps it current as its
/// own dwarves move, so "is this tile free of other dwarves" is one `contains`. Dwarves are NOT
/// part of `blocked_cells`/`is_walkable`: those are static terrain-and-fire rules that A* and
/// claim-time reachability both read, and a dwarf moves within a system call.
fn dwarf_tiles<'a>(positions: impl Iterator<Item = &'a Pos>) -> BTreeSet<Pos> {
    positions.cloned().collect()
}

/// Breadth-first from `from` (not itself a candidate) over the tiles `astar_neighbours` allows
/// with `blocked` closed, to the nearest tile `accept` takes. Returns the route, `from` excluded.
/// Bounded by `MAX_ASTAR_NODES` expansions, like every other search.
fn route_to_nearest(
    terrain: &Terrain,
    blocked: &BTreeSet<Pos>,
    from: Pos,
    accept: impl Fn(Pos) -> bool,
) -> Option<Vec<Pos>> {
    let mut parents = BTreeMap::new();
    let mut queue = VecDeque::from([from]);
    let mut nodes_remaining = MAX_ASTAR_NODES;
    while let Some(cell) = queue.pop_front() {
        if nodes_remaining == 0 {
            return None;
        }
        nodes_remaining -= 1;
        for next in astar_neighbours(terrain, blocked, cell) {
            if next == from || parents.contains_key(&next) {
                continue;
            }
            parents.insert(next, cell);
            if accept(next) {
                let mut route = vec![next];
                while let Some(&parent) = parents.get(route.last().expect("route is non-empty")) {
                    route.push(parent);
                }
                route.pop(); // `from`: the first cell with no parent
                route.reverse();
                return Some(route);
            }
            queue.push_back(next);
        }
    }
    None
}

/// The one tree rule: a tree is its trunk column plus the `TreeFoliage` in the 3x3 column around
/// it, from the base to one above the top trunk cell. Returns the base (the lowest contiguous
/// trunk cell) and every tile. `None` for anything that is not a tree tile.
// NOTE: relies on `place_trees` keeping trunks at least 3 apart (Chebyshev), so no other tree's
// tile lies in the 3x3 box; crowns can still touch, which is why this is a box and not a flood
// fill. The gui's `incremental_tree_cover` uses the same box. Foliage with no trunk in reach is
// no tree.
fn tree_of(terrain: &Terrain, pos: Pos) -> Option<(Pos, Vec<Pos>)> {
    let is_trunk = |p: Pos| terrain.tile(p) == Some(Tile::Solid(Material::TreeTrunk));
    let column = match terrain.tile(pos)? {
        Tile::Solid(Material::TreeTrunk) => (pos.x, pos.y),
        Tile::Solid(Material::TreeFoliage) => {
            let beside = (-1..=1)
                .flat_map(|dy| (-1..=1).map(move |dx| (pos.x + dx, pos.y + dy)))
                .find(|&(x, y)| is_trunk(Pos { x, y, z: pos.z }));
            beside.or_else(|| {
                let below = Pos {
                    z: pos.z - 1,
                    ..pos
                };
                is_trunk(below).then_some((pos.x, pos.y))
            })?
        }
        _ => return None,
    };
    let (x, y) = column;
    // The trunk cell of this column the search stands on: the one at `pos.z`, else the one under it.
    let mut anchor = pos.z;
    while !is_trunk(Pos { x, y, z: anchor }) {
        anchor -= 1;
    }
    let mut base = anchor;
    while is_trunk(Pos { x, y, z: base - 1 }) {
        base -= 1;
    }
    let mut top = anchor;
    while is_trunk(Pos { x, y, z: top + 1 }) {
        top += 1;
    }
    let mut tiles: Vec<Pos> = (base..=top).map(|z| Pos { x, y, z }).collect();
    for z in base..=top + 1 {
        for fy in y - 1..=y + 1 {
            for fx in x - 1..=x + 1 {
                let p = Pos { x: fx, y: fy, z };
                if terrain.tile(p) == Some(Tile::Solid(Material::TreeFoliage)) {
                    tiles.push(p);
                }
            }
        }
    }
    Some((Pos { x, y, z: base }, tiles))
}

fn fell_tree(ecs: &mut EcsWorld, at: Pos) {
    let Some((base, tiles)) = tree_of(ecs.resource::<Terrain>(), at) else {
        return;
    };
    let mut trunk_cells = 0;
    for tile in tiles {
        if ecs.resource::<Terrain>().tile(tile) == Some(Tile::Solid(Material::TreeTrunk)) {
            trunk_cells += 1;
        }
        let changed = ecs.resource_mut::<Terrain>().set_tile(tile, Tile::Empty);
        debug_assert!(changed, "tree tiles are in bounds");
    }
    clear_paths(ecs);
    // One log per trunk cell, all at the base (Wolf, 12.7 Task 0.2).
    for _ in 0..trunk_cells {
        let item_id = ecs.resource_mut::<IdAllocator>().allocate();
        ecs.spawn((Item(ItemKind::Wood), item_id, base));
    }
}

/// `items` holds UNCARRIED stones only — a stone in transit occupies no tile, so a carrier
/// crossing the pile never blocks a tile for anyone else. `blocked` holds those same tiles
/// (`blocked_cells`), so an item is never a work position and never stood on (#162): a dwarf works
/// from the next tile.
/// NOTE: the sim's callers share a `pile` (`work_positions_with`); this one-shot form is the tests'.
#[cfg(test)]
fn work_positions(
    terrain: &Terrain,
    blocked: &BTreeSet<Pos>,
    zones: &BTreeSet<Pos>,
    items: &BTreeMap<u32, Pos>,
    job: Job,
    carrying: Option<u32>,
) -> BTreeSet<Pos> {
    work_positions_with(terrain, blocked, zones, items, job, carrying, &mut None)
}

/// `work_positions` with the pile's free cells shared: a haul job fills `pile` on first need, so a
/// caller whose `blocked` and zones hold still (one `claim_jobs` call) finds them once.
fn work_positions_with(
    terrain: &Terrain,
    blocked: &BTreeSet<Pos>,
    zones: &BTreeSet<Pos>,
    items: &BTreeMap<u32, Pos>,
    job: Job,
    carrying: Option<u32>,
    pile: &mut Option<BTreeMap<Pos, u32>>,
) -> BTreeSet<Pos> {
    match job.kind {
        JobKind::Dig | JobKind::Cut | JobKind::Forage | JobKind::EatPlant => {
            let goals: BTreeSet<_> = side_neighbours(job.target)
                .into_iter()
                .filter(|candidate| is_walkable(terrain, blocked, *candidate))
                .collect();
            // NOTE: a miner with no open dig face may approach an item blocking a face to lift it.
            if goals.is_empty() && job.kind == JobKind::Dig {
                side_neighbours(job.target)
                    .into_iter()
                    .filter(|candidate| items.values().any(|pos| pos == candidate))
                    .flat_map(|item| astar_neighbours(terrain, blocked, item))
                    .collect()
            } else {
                goals
            }
        }
        // A channel works from any tile a dwarf could step onto the target from, a ramp step
        // included (12.10b: the staircase's next level is worked from the level above or below),
        // never from the target itself. A target that is not standable has no work position and its
        // job retries.
        // NOTE: once the pile is full, a mark whose every neighbour holds an unhauled stone (its
        // neighbours' own stones) has no work position and waits: the ruled #180 / FR8 never-drop
        // shape (12.9 review, #182 mode ii). It cages no dwarf.
        JobKind::Channel => {
            if terrain.is_standable(job.target) {
                let goals: BTreeSet<_> = astar_neighbours(terrain, blocked, job.target)
                    .into_iter()
                    .collect();
                if goals.is_empty() {
                    astar_neighbours(terrain, &BTreeSet::new(), job.target)
                        .into_iter()
                        .filter(|candidate| items.values().any(|pos| pos == candidate))
                        .flat_map(|item| astar_neighbours(terrain, blocked, item))
                        .collect()
                } else {
                    goals
                }
            } else {
                BTreeSet::new()
            }
        }
        JobKind::Haul { item } => {
            debug_assert!(
                carrying.is_none_or(|carried| carried == item),
                "a dwarf only ever carries the stone of the haul job it holds"
            );
            // Recompute the free pile cells every tick. If two carriers converge on the last
            // free cell, the second can arrive after it fills; its delivery then finds no cell
            // and `release_claim` drops it off the pile.
            // NOTE: `claim_jobs` checks delivery reachability at claim time, so a sealed cell never
            // starts a pick-up; one sealed off mid-walk can still cost a pick-up/drop per retry (#132).
            let targets = &*pile.get_or_insert_with(|| {
                #[cfg(test)]
                PILE_FILLS.with(|n| n.set(n.get() + 1));
                pile_targets(terrain, blocked, zones)
            });
            if carrying.is_some() {
                // The neighbours of the DEEPEST free cells; `drop_cell` then lands on one of them.
                let deepest = targets.values().copied().max();
                return targets
                    .iter()
                    .filter(|(_, depth)| Some(**depth) == deepest)
                    .flat_map(|(cell, _)| side_neighbours(*cell))
                    .filter(|candidate| is_walkable(terrain, blocked, *candidate))
                    .collect();
            }
            // Both legs read the same free-cell set. With nowhere to deliver the pick-up leg is
            // empty too, so the job is never claimed rather than claimed into a
            // pick-up-and-drop cycle. The stone's own tile is still standable ground, but it is
            // blocked: the hauler lifts it from a walkable 4-neighbour.
            // NOTE: this gate now covers only a fall with no free landing (D2); gravity normally
            // moves the stone to standable ground before its haul is attempted again.
            match items.get(&item) {
                // 12.10b: lifted from any tile a dwarf could step onto the stone from, a ramp step
                // included: the blocks a staircase digs lie on the level the miner stood on.
                Some(pos) if !targets.is_empty() && terrain.is_standable(*pos) => {
                    astar_neighbours(terrain, blocked, *pos)
                        .into_iter()
                        .collect()
                }
                _ => BTreeSet::new(),
            }
        }
        // 13.10: eaten where it lies, from where a hauler would lift it, on the pile or (a miserable
        // dwarf's meal) loose. A carried one has no cell here, and `retire_meals` ends the meal.
        JobKind::Eat { item } => match items.get(&item) {
            Some(pos) if terrain.is_standable(*pos) => astar_neighbours(terrain, blocked, *pos)
                .into_iter()
                .collect(),
            _ => BTreeSet::new(),
        },
    }
}

/// Stone positions by id, ascending, EXCLUDING stones in transit: a carried stone occupies no
/// tile. Recomputed rather than cached because a pick-up or a drop changes it mid-system.
fn uncarried_stones(ecs: &EcsWorld) -> BTreeMap<u32, Pos> {
    let carried: BTreeSet<u32> = ecs
        .iter_entities()
        .filter(|entity| entity.contains::<Dwarf>())
        .filter_map(|entity| entity.get::<Carrying>()?.0)
        .collect();
    ecs.iter_entities()
        .filter(|entity| entity.contains::<Item>())
        .filter_map(|entity| {
            let id = entity.get::<Id>()?.0;
            (!carried.contains(&id)).then_some((id, *entity.get::<Pos>()?))
        })
        .collect()
}

/// Stones are few, so a scan beats a reverse index that has to stay in sync. Only a meal despawns
/// one (13.10, a berries item eaten down to 0).
fn item_entity(ecs: &EcsWorld, item: u32) -> Option<Entity> {
    ecs.iter_entities()
        .find(|entity| entity.contains::<Item>() && entity.get::<Id>() == Some(&Id(item)))
        .map(|entity| entity.id())
}

/// The nearest tile to `from` that a dwarf can walk to and `refused` does not refuse, breadth-first
/// over `astar_neighbours`, so a drop is never behind a wall or on a level nobody can reach. `from`
/// itself is searched first. `None` when every reachable tile is refused.
fn nearest_free_cell(
    terrain: &Terrain,
    blocked: &BTreeSet<Pos>,
    from: Pos,
    refused: impl Fn(Pos) -> bool,
) -> Option<Pos> {
    let mut seen = BTreeSet::from([from]);
    let mut frontier = BTreeSet::from([from]);
    while !frontier.is_empty() {
        let mut next = BTreeSet::new();
        for cell in frontier {
            if !refused(cell) {
                return Some(cell);
            }
            for candidate in astar_neighbours(terrain, blocked, cell) {
                if seen.insert(candidate) {
                    next.insert(candidate);
                }
            }
        }
        frontier = next;
    }
    None
}

/// Where a fall down this column first meets a floor. A blocked landing is handled separately.
fn first_standable_down_column(terrain: &Terrain, mut cell: Pos) -> Pos {
    while !terrain.is_standable(cell)
        && matches!(
            terrain.tile(Pos {
                z: cell.z - 1,
                ..cell
            }),
            Some(Tile::Empty)
        )
    {
        cell.z -= 1;
    }
    cell
}

/// How many of its kind item `item` stands for: 1 unless it holds an `ItemCount`.
fn item_count(ecs: &EcsWorld, item: u32) -> u32 {
    item_entity(ecs, item)
        .and_then(|entity| ecs.get::<ItemCount>(entity))
        .map_or(1, |count| count.0)
}

/// 13.9 Q10: where a forage trip goes next: the nearest marked, ripe bush within
/// `FORAGE_TRIP_RADIUS` (Manhattan, 3D) of `from` whose job nobody holds and that the hauler can
/// reach, ties to the lowest `JobId`. Its job is returned, still unclaimed.
fn next_trip_job(ecs: &EcsWorld, blocked: &BTreeSet<Pos>, from: Pos) -> Option<JobId> {
    let tick = ecs.resource::<Tick>().0;
    let held: BTreeSet<JobId> = ecs
        .iter_entities()
        .filter(|entity| entity.contains::<Dwarf>())
        .filter_map(|entity| entity.get::<CurrentJob>()?.0)
        .collect();
    let plants = &ecs.resource::<Plants>().by_pos;
    let distance =
        |cell: Pos| from.x.abs_diff(cell.x) + from.y.abs_diff(cell.y) + from.z.abs_diff(cell.z);
    let mut candidates: Vec<(u32, Job)> = ecs
        .resource::<Jobs>()
        .iter()
        .filter(|job| job.kind == JobKind::Forage)
        .filter(|job| !held.contains(&job.id) && tick >= job.retry_after)
        .filter(|job| {
            plants
                .get(&job.target)
                .is_some_and(|plant| tick >= plant.ripe_at)
        })
        .map(|job| (distance(job.target), *job))
        .filter(|(away, _)| *away <= FORAGE_TRIP_RADIUS)
        .collect();
    candidates.sort_by_key(|(away, job)| (*away, job.id));
    let terrain = ecs.resource::<Terrain>();
    let zones = &ecs.resource::<Zones>().0;
    candidates.into_iter().find_map(|(_, job)| {
        let goals = work_positions_with(
            terrain,
            blocked,
            zones,
            &BTreeMap::new(),
            job,
            None,
            &mut None,
        );
        let mut nodes = terrain.tiles.len();
        let (path, _, _) = astar_with_budget(terrain, blocked, from, &goals, &mut nodes);
        path.map(|_| job.id)
    })
}

fn release_claim(ecs: &mut EcsWorld, entity: Entity) {
    // A dwarf that stops holding a job stops carrying its stone, and drops it on the nearest tile
    // it can walk to that is not a taken stockpile cell, holds no dwarf (the carrier included) and
    // walls no dwarf in (#182; 12.9 review run 2, Wolf: never under any dwarf). A normal delivery
    // never gets here with the stone still in hand: `execute_jobs` lands it on the pile cell
    // beside the hauler first, or lets go when every one is refused.
    // Doing it here is what keeps every abnormal exit — a vanished job, a retry, a cancel, a
    // retire — from welding a stone to an idle dwarf.
    if let Some(item) = ecs.get::<Carrying>(entity).and_then(|carrying| carrying.0) {
        let dropped_at = ecs.get::<Pos>(entity).copied();
        // A cancel or a vanished job removes the job before this runs: the clearing miner's own
        // rules hang on `Clearing`, and only the target's refusals need the job.
        let clearing = ecs.get::<Clearing>(entity).is_some();
        let clearing_job = ecs.get::<Clearing>(entity).and_then(|_| {
            let id = ecs.get::<CurrentJob>(entity)?.0?;
            ecs.resource::<Jobs>().by_id.get(&id).copied()
        });
        if let (Some(pos), Some(stone)) = (dropped_at, item_entity(ecs, item)) {
            let zones = &ecs.resource::<Zones>().0;
            let occupied: BTreeSet<Pos> = uncarried_stones(ecs)
                .values()
                .copied()
                .filter(|cell| zones.contains(cell))
                .collect();
            let blocked = world_blocked(ecs);
            let dwarves = dwarf_tiles(ecs.query_filtered::<&Pos, With<Dwarf>>().iter(ecs));
            let terrain = ecs.resource::<Terrain>();
            let forbidden: BTreeSet<Pos> = match clearing_job.map(|job| job.kind) {
                Some(JobKind::Dig) => side_neighbours(clearing_job.expect("job").target)
                    .into_iter()
                    .collect(),
                Some(JobKind::Channel) => {
                    astar_neighbours(terrain, &BTreeSet::new(), clearing_job.expect("job").target)
                        .into_iter()
                        .collect()
                }
                _ => BTreeSet::new(),
            };
            let refused = |cell: Pos| {
                occupied.contains(&cell)
                    || dwarves.contains(&cell)
                    || walls_in_a_dwarf(terrain, &blocked, &dwarves, cell)
                    || closes_last_level_exit(terrain, &blocked, &dwarves, cell)
                    || (clearing && cell.z < pos.z)
                    || clearing_job.is_some_and(|job| {
                        (cell.x, cell.y) == (job.target.x, job.target.y)
                            || forbidden.contains(&cell)
                    })
            };
            // NOTE: a clearing miner lets go only beside himself (Wolf, 12.11 seat): searched at any
            // distance, his refusals pushed the stone up to five cells off, onto the pit rim.
            let nearest = if clearing {
                astar_neighbours(terrain, &blocked, pos)
                    .into_iter()
                    .find(|cell| !refused(*cell))
            } else {
                nearest_free_cell(terrain, &blocked, pos, refused)
            };
            // NOTE: the one exception to "never under a dwarf" (Wolf, 12.9 review run 2): a
            // carrier whose whole reachable ground is refused keeps the stone on its own tile
            // rather than stop the sim, since an idle dwarf carries nothing (AC10).
            let drop_pos = nearest.unwrap_or(pos);
            *ecs.get_mut::<Pos>(stone)
                .expect("every stone has a position") = drop_pos;
        }
        if let Some(mut carrying) = ecs.get_mut::<Carrying>(entity) {
            carrying.0 = None;
        }
    }
    if let Some(mut current) = ecs.get_mut::<CurrentJob>(entity) {
        current.0 = None;
    }
    ecs.entity_mut(entity).remove::<Clearing>();
    if let Some(mut state) = ecs.get_mut::<JobState>(entity) {
        *state = JobState::Idle;
    }
    // The dwarf now lives where it finished. `wander` only accepts tiles within
    // WANDER_RADIUS of `home` and A* has no such limit, so without this a dwarf that walked
    // to a distant job is motionless FOREVER: from 5+ tiles out every neighbour is still
    // outside the radius, so the candidate set is empty on every future tick. Distance 4 is
    // the boundary — from there one step inward reaches 3 and it recovers on its own, which
    // is why only genuinely distant jobs strand a dwarf.
    //
    // This is the ONE place that has to do it: every path where a dwarf stops holding a job
    // funnels here — completion, a no-op completion, a vanished job, a retry, and cancel.
    // NOTE: a dwarf therefore never returns to its spawn; it settles wherever work took it.
    let released_at = ecs.get::<Pos>(entity).copied();
    if let (Some(pos), Some(mut wander)) = (released_at, ecs.get_mut::<Wander>(entity)) {
        wander.home = pos;
    }
    let mut entity = ecs.entity_mut(entity);
    entity.remove::<Path>();
    entity.remove::<WorkProgress>();
    // 13.8: a job took the arrival, so it has joined the work and its walk-in is over.
    entity.remove::<Arriving>();
}

fn retry_claim(ecs: &mut EcsWorld, entity: Entity, job_id: JobId) {
    let retry_after = ecs.resource::<Tick>().0.saturating_add(RETRY_COOLDOWN);
    if let Some(job) = ecs.resource_mut::<Jobs>().get_mut(job_id) {
        job.retry_after = retry_after;
    }
    release_claim(ecs, entity);
}

fn clear_paths(ecs: &mut EcsWorld) {
    let entities: Vec<_> = ecs
        .iter_entities()
        .filter(|entity| entity.contains::<Path>())
        .map(|entity| entity.id())
        .collect();
    for entity in entities {
        ecs.entity_mut(entity).remove::<Path>();
    }
}

/// Moves the dwarf on `from` one tile, to `aside`. A wanderer calls `aside` home (13.11 review D2:
/// a napper or a gatherer keeps his). It rests a step period, so `wander` neither drags it back nor
/// moves it a second cell this tick, and any `Path` is dropped.
fn step_aside(
    ecs: &mut EcsWorld,
    occupied: &mut BTreeSet<Pos>,
    dwarf: Entity,
    from: Pos,
    aside: Pos,
) {
    *ecs.get_mut::<Pos>(dwarf)
        .expect("every dwarf has a position") = aside;
    let wanders = matches!(ecs.get::<Idle>(dwarf), Some(Idle::Wander { .. }));
    let mut wander = ecs.get_mut::<Wander>(dwarf).expect("every dwarf wanders");
    if wanders {
        wander.home = aside;
    }
    wander.cooldown = STEP_REST_TICKS;
    ecs.entity_mut(dwarf).remove::<Path>();
    occupied.remove(&from);
    occupied.insert(aside);
}

/// The static blocked set (fires and items) plus every dwarf tile except `except`: what a search treats as closed when the
/// dwarves in `except` are the ones it is planning for.
fn closed_to_dwarves(
    blocked: &BTreeSet<Pos>,
    occupied: &BTreeSet<Pos>,
    except: &[Pos],
) -> BTreeSet<Pos> {
    let mut closed = blocked.clone();
    closed.extend(occupied.iter().filter(|tile| !except.contains(tile)));
    closed
}

/// 13.4 squeeze-past. The ladder in `resolve_blocked_step` found no way for the holder to pass, and
/// the blocker is idle or head-on (its path starts on the holder's tile). An idle blocker swaps
/// after `SQUEEZE_WAIT_TICKS` of the same stand-off; a head-on job-holder (`idle` false) on the
/// holder's first look (13.8b). The two trade tiles in this one call (the squeeze), so no tick
/// boundary has two on a tile. Both rest a step period, as after any step. Returns `true` when it
/// swapped: the holder's `path` is already advanced and its `Pos` set, so the caller must report
/// "wait" (`false`), which stores the path and the rest period and leaves `occupied` as it is (the
/// same two tiles stay taken).
fn try_squeeze(
    ecs: &mut EcsWorld,
    (holder_id, pos): (Id, Pos),
    path: &mut Vec<Pos>,
    (blocker_id, blocker): (Id, Entity),
    idle: bool,
    blocker_path: &[Pos],
) -> bool {
    let next = path[0];
    let now = ecs.resource::<Tick>().0;
    let holder = ecs
        .iter_entities()
        .find(|entity| entity.get::<Id>() == Some(&holder_id))
        .map(|entity| entity.id())
        .expect("the holder is a dwarf");
    let since = match ecs.get::<Squeeze>(holder) {
        Some(squeeze)
            if squeeze.blocker == blocker_id
                && now - squeeze.last <= 2 * u64::from(STEP_REST_TICKS) =>
        {
            squeeze.since
        }
        _ => now,
    };
    if idle && now - since < SQUEEZE_WAIT_TICKS {
        ecs.entity_mut(holder).insert(Squeeze {
            blocker: blocker_id,
            since,
            last: now,
        });
        return false;
    }
    ecs.entity_mut(holder).remove::<Squeeze>();
    *ecs.get_mut::<Pos>(holder)
        .expect("every dwarf has a position") = next;
    *ecs.get_mut::<Pos>(blocker)
        .expect("every dwarf has a position") = pos;
    path.remove(0);
    // 13.11 review D2: only a wanderer's home moves when he is pushed.
    let wanders = matches!(ecs.get::<Idle>(blocker), Some(Idle::Wander { .. }));
    let mut wander = ecs.get_mut::<Wander>(blocker).expect("every dwarf wanders");
    wander.cooldown = STEP_REST_TICKS;
    if idle && wanders {
        wander.home = pos;
    }
    if idle || blocker_path.len() <= 1 {
        ecs.entity_mut(blocker).remove::<Path>();
    } else {
        ecs.entity_mut(blocker)
            .insert(Path(blocker_path[1..].to_vec()));
    }
    true
}

/// #185: the idle blocker on the holder's path has no way out because idle dwarves are lined up
/// behind it in a one-wide passage. Searches through the idle dwarves (never the holder, never a
/// dwarf with a job) for the nearest free tile off the holder's path, and sends the idle dwarf
/// nearest that tile out on the rest of the route. The line shifts a dwarf at a time and the
/// holder waits meanwhile. Nobody changes places here (the squeeze is `try_squeeze`'s).
fn make_room_down_the_idle_chain(
    ecs: &mut EcsWorld,
    blocked: &BTreeSet<Pos>,
    occupied: &BTreeSet<Pos>,
    (pos, next): (Pos, Pos),
    holder_tiles: &BTreeSet<Pos>,
) {
    let idle: BTreeMap<Pos, Entity> = ecs
        .iter_entities()
        .filter(|entity| entity.contains::<Dwarf>())
        .filter(|entity| {
            entity
                .get::<CurrentJob>()
                .is_some_and(|current| current.0.is_none())
        })
        .filter_map(|entity| Some((*entity.get::<Pos>()?, entity.id())))
        .collect();
    let mut except: Vec<Pos> = idle.keys().copied().collect();
    except.push(pos);
    let closed = closed_to_dwarves(blocked, occupied, &except);
    let Some(route) = route_to_nearest(ecs.resource::<Terrain>(), &closed, next, |tile| {
        !occupied.contains(&tile) && !holder_tiles.contains(&tile)
    }) else {
        return;
    };
    // The last idle dwarf on the route has the free tile ahead of it; the others follow it later.
    if let Some((at, rest)) = route
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, tile)| idle.get(tile).map(|_| (i, &route[i + 1..])))
    {
        ecs.entity_mut(idle[&route[at]]).insert(Path(rest.to_vec()));
    }
}

/// 13.8b: case 2 of `resolve_blocked_step` found no way round a job-holding blocker. Follows the
/// chain: the blocker, the dwarf on the blocker's next tile, and on. Every link must hold a job,
/// be walking (`JobState::Walk`) and have a `Path` whose first tile is still a legal step from
/// where he stands. A chain that comes back to the holder's tile is a ring: every dwarf in it, the
/// holder included, steps onto the next one's tile in this one call, as the squeeze swap does for
/// two. Each link's path is advanced (an emptied one removed) and each rests a step period, one
/// that has already had his turn this tick included, as the swap's blocker does; the holder's
/// `path` is advanced and his `Pos` set, so the caller reports "wait" and `occupied` stays as it is
/// (the same tiles stay taken). A chain that ends anywhere else (a free tile, an idle dwarf, one
/// working in place, no path) or loops without reaching the holder moves nobody.
/// NOTE: each link is a dwarf not seen before in the chain, so it is never longer than the crew.
/// The smallest ring is four: every step changes x + y by one, so a ring is even, and a ring of
/// two is head-on (case 3).
fn step_the_ring(
    ecs: &mut EcsWorld,
    blocked: &BTreeSet<Pos>,
    pos: Pos,
    path: &mut Vec<Pos>,
    blocker: Entity,
) {
    let at: BTreeMap<Pos, Entity> = ecs
        .iter_entities()
        .filter(|entity| entity.contains::<Dwarf>())
        .filter_map(|entity| Some((*entity.get::<Pos>()?, entity.id())))
        .collect();
    let terrain = ecs.resource::<Terrain>();
    let legal = |from: Pos, to: Pos| astar_neighbours(terrain, blocked, from).contains(&to);
    if !legal(pos, path[0]) {
        return;
    }
    let mut ring: Vec<(Entity, Vec<Pos>)> = Vec::new();
    let mut link = blocker;
    loop {
        if ring.iter().any(|(member, _)| *member == link) {
            return;
        }
        let from = *ecs.get::<Pos>(link).expect("every dwarf has a position");
        let steps = ecs
            .get::<Path>(link)
            .map(|path| path.0.clone())
            .unwrap_or_default();
        if ecs
            .get::<CurrentJob>(link)
            .is_none_or(|current| current.0.is_none())
            || ecs.get::<JobState>(link) != Some(&JobState::Walk)
            || steps.first().is_none_or(|next| !legal(from, *next))
        {
            return;
        }
        let next = steps[0];
        ring.push((link, steps));
        if next == pos {
            break;
        }
        let Some(&following) = at.get(&next) else {
            return;
        };
        link = following;
    }
    for (member, mut steps) in ring {
        *ecs.get_mut::<Pos>(member)
            .expect("every dwarf has a position") = steps.remove(0);
        ecs.get_mut::<Wander>(member)
            .expect("every dwarf wanders")
            .cooldown = STEP_REST_TICKS;
        if steps.is_empty() {
            ecs.entity_mut(member).remove::<Path>();
        } else {
            ecs.entity_mut(member).insert(Path(steps));
        }
    }
    *ecs.get_mut::<Pos>(at[&pos])
        .expect("every dwarf has a position") = path.remove(0);
}

/// The next tile of a holder's `path` holds another dwarf (FR49). Returns `true` when `path` now
/// starts on a free tile and the holder should step, `false` when it waits. May move the blocker
/// (it steps aside, or yields) or replace `path` (a re-route, or the holder yields).
///
/// 1. The blocker is idle: it steps to a free neighbour off the holder's path. With none, it gets
///    an exit `Path` to the nearest free tile off the holder's path. One that starts on the
///    holder's tile makes this case 3; one that runs ahead along the holder's path leaves the
///    holder waiting, and the two swap once the holder has waited on this blocker for
///    `SQUEEZE_WAIT_TICKS` (13.4). The wait is counted per blocker, whatever way the two met
///    (#220). With no
///    exit past the other dwarves either, the idle dwarves in the way shift (#185) and the holder
///    waits; after the same wait the two swap. #194's exit back up the line is gone: the squeeze
///    does that work. 13.8b (#189's loop): neither the step aside nor the exit ends on a free pile
///    cell, where he would stand on a hauler's next delivery and call it home. NOTE: case 3's
///    escape, #185's shift and the swap can still leave an idle dwarf on one.
/// 2. The blocker holds a job and is not coming the other way: re-route around every dwarf. With
///    no way round, a ring of waiting job-holders (each one's next tile held by the next, back
///    to the holder) steps at once, the holder with it (`step_the_ring`, 13.8b); otherwise wait.
/// 3. Head-on (the blocker's path starts on the holder's tile): each side's ESCAPE is the nearest
///    tile, reached without passing the other dwarf, that is off the other's remaining path. The
///    lower id yields if it has one, else the other does. The yield IS the yielder's `Path`.
///    A per-step "back off if you can" rule livelocks in a dead end (see the story); an escape
///    gets nearer as the yielder retreats and never appears for the dwarf that advances.
///    13.4: where the blocker holds a job (two head-on job-holders) the escape is not used: the
///    two swap, on the holder's first look (13.8b; 13.4 made them wait first). #194/#196's
///    back-out is gone; the swap resolves a line of head-on dwarves in a one-wide way a pair at a
///    time.
/// 4. Otherwise wait.
///
/// NOTE: the swap (13.4, Wolf's Ruling 1) takes a holder and a head-on job-holder at once (13.8b),
/// or an idle blocker, exit or not, that has held him for `SQUEEZE_WAIT_TICKS` (his `home` becomes
/// the holder's old tile and any exit `Path` is dropped; an exit running ahead along the holder's
/// path would no longer start next to him). The wait is counted per blocker while the holder looks
/// again within `2 * STEP_REST_TICKS`, whatever way the two meet: a timer carried across a change
/// of case is kept (#220). A job-holder who is not coming the other way is never swapped; he
/// re-routes. Two dwarves sealed in one pocket both wait, undetected. A ring of job-holders each
/// waiting on the next steps round at once (case 2); a ring with an idle or working dwarf in it
/// waits.
fn resolve_blocked_step(
    ecs: &mut EcsWorld,
    blocked: &BTreeSet<Pos>,
    occupied: &mut BTreeSet<Pos>,
    (holder_id, pos): (Id, Pos),
    path: &mut Vec<Pos>,
    goals: &BTreeSet<Pos>,
) -> bool {
    let next = path[0];
    let (blocker_id, blocker) = ecs
        .iter_entities()
        .filter(|entity| entity.contains::<Dwarf>())
        .find(|entity| entity.get::<Pos>() == Some(&next))
        .map(|entity| {
            (
                *entity.get::<Id>().expect("every dwarf has an id"),
                entity.id(),
            )
        })
        .expect("an occupied tile has a dwarf on it");
    let idle = ecs
        .get::<CurrentJob>(blocker)
        .is_some_and(|current| current.0.is_none());
    let mut blocker_path: Vec<Pos> = ecs
        .get::<Path>(blocker)
        .map(|path| path.0.clone())
        .unwrap_or_default();
    let holder_tiles: BTreeSet<Pos> = path.iter().copied().collect();
    let head_on = |blocker_path: &[Pos]| blocker_path.first() == Some(&pos);

    if idle && !head_on(&blocker_path) {
        let terrain = ecs.resource::<Terrain>();
        // 13.8b: never onto a free pile cell, where he would stand on a hauler's next delivery.
        let piles = &ecs.resource::<Zones>().0;
        let aside = astar_neighbours(terrain, blocked, next)
            .into_iter()
            .find(|tile| {
                !occupied.contains(tile) && !holder_tiles.contains(tile) && !piles.contains(tile)
            });
        if let Some(aside) = aside {
            step_aside(ecs, occupied, blocker, next, aside);
            return true;
        }
        // No way aside: leave by the nearest free tile off the holder's path. The holder's own
        // tile is passable for the search (it is the way out) but not a destination.
        let closed = closed_to_dwarves(blocked, occupied, &[pos, next]);
        let exit = route_to_nearest(terrain, &closed, next, |tile| {
            tile != pos && !holder_tiles.contains(&tile) && !piles.contains(&tile)
        });
        let Some(route) = exit else {
            // #185: the idle dwarves in the way shift if they can. Either way the holder waits, and
            // with no way out for the idle blocker the two squeeze past after the wait (13.4).
            make_room_down_the_idle_chain(ecs, blocked, occupied, (pos, next), &holder_tiles);
            try_squeeze(
                ecs,
                (holder_id, pos),
                path,
                (blocker_id, blocker),
                true,
                &blocker_path,
            );
            return false;
        };
        blocker_path = route.clone();
        ecs.entity_mut(blocker).insert(Path(route));
    }
    if !head_on(&blocker_path) {
        if idle {
            try_squeeze(
                ecs,
                (holder_id, pos),
                path,
                (blocker_id, blocker),
                true,
                &blocker_path,
            );
            return false;
        }
        let closed = closed_to_dwarves(blocked, occupied, &[pos]);
        let Some(rerouted) = astar(ecs.resource::<Terrain>(), &closed, pos, goals) else {
            // A ring steps at once, the holder with it; either way he reports "wait", as after a
            // swap.
            step_the_ring(ecs, blocked, pos, path, blocker);
            return false;
        };
        *path = rerouted;
        return true;
    }

    // 13.4: two head-on movers (the blocker holds a job) trade tiles, at once (13.8b), instead of
    // one of them escaping down the line.
    if !idle {
        try_squeeze(
            ecs,
            (holder_id, pos),
            path,
            (blocker_id, blocker),
            false,
            &blocker_path,
        );
        return false;
    }
    let blocker_tiles: BTreeSet<Pos> = blocker_path.iter().copied().collect();
    let (holder_escape, blocker_escape) = {
        let terrain = ecs.resource::<Terrain>();
        (
            route_to_nearest(
                terrain,
                &closed_to_dwarves(blocked, occupied, &[pos]),
                pos,
                |tile| !blocker_tiles.contains(&tile),
            ),
            route_to_nearest(
                terrain,
                &closed_to_dwarves(blocked, occupied, &[next]),
                next,
                |tile| !holder_tiles.contains(&tile),
            ),
        )
    };
    let holder_yields = match (&holder_escape, &blocker_escape) {
        (Some(_), Some(_)) => holder_id < blocker_id,
        (Some(_), None) => true,
        (None, Some(_)) => false,
        // Both wait, unless the wait has run and they swap. An idle blocker's exit `Path` is dropped (#183):
        // it was derived when the holder stood elsewhere and can lead back through the holder, so
        // keeping it would hold the idle dwarf still forever. The next blocked step derives a
        // fresh one.
        (None, None) => {
            // 13.4: head-on, neither can step off: squeeze past after the wait, instead of the
            // holder backing out.
            if try_squeeze(
                ecs,
                (holder_id, pos),
                path,
                (blocker_id, blocker),
                idle,
                &blocker_path,
            ) {
                return false;
            }
            // The wait stands in for the back-out. #183: an idle blocker's exit `Path` is dropped.
            if idle {
                ecs.entity_mut(blocker).remove::<Path>();
            }
            return false;
        }
    };
    if holder_yields {
        *path = holder_escape.expect("checked above");
        return true;
    }
    let route = blocker_escape.expect("checked above");
    let (step, rest) = route.split_first().expect("an escape route is not empty");
    *ecs.get_mut::<Pos>(blocker)
        .expect("every dwarf has a position") = *step;
    occupied.remove(&next);
    occupied.insert(*step);
    // 13.11 review D2: only a wanderer's home moves when he is pushed.
    let wanders = matches!(ecs.get::<Idle>(blocker), Some(Idle::Wander { .. }));
    let mut wander = ecs.get_mut::<Wander>(blocker).expect("every dwarf wanders");
    wander.cooldown = STEP_REST_TICKS;
    if rest.is_empty() && idle && wanders {
        wander.home = *step;
    }
    *ecs.get_mut::<JobState>(blocker)
        .expect("every dwarf has a job state") = JobState::Walk;
    if rest.is_empty() {
        ecs.entity_mut(blocker).remove::<Path>();
    } else {
        ecs.entity_mut(blocker).insert(Path(rest.to_vec()));
    }
    true
}

/// The stone that alone shuts a miner on `pos` in a small pocket: the lowest id whose removal opens
/// the pocket out. Wolf's 12.11 seat save: a miner caged by one stone, the pile full so no hauler
/// came, swung at a refused channel forever.
/// NOTE: a pocket larger than `CAGE_CELLS`, or one shut by two stones, is not seen.
fn caging_stone(
    terrain: &Terrain,
    blocked: &BTreeSet<Pos>,
    stones: &BTreeMap<u32, Pos>,
    pos: Pos,
) -> Option<u32> {
    const CAGE_CELLS: usize = 64;
    // The cells reachable from `pos`, or `None` once there are more than `CAGE_CELLS`.
    let pocket = |closed: &BTreeSet<Pos>| {
        let mut seen = BTreeSet::from([pos]);
        let mut queue = VecDeque::from([pos]);
        while let Some(cell) = queue.pop_front() {
            for next in astar_neighbours(terrain, closed, cell) {
                if seen.insert(next) {
                    if seen.len() > CAGE_CELLS {
                        return None;
                    }
                    queue.push_back(next);
                }
            }
        }
        Some(seen)
    };
    let inside = pocket(blocked)?;
    let beside: BTreeSet<Pos> = inside
        .iter()
        .flat_map(|cell| astar_neighbours(terrain, &BTreeSet::new(), *cell))
        .collect();
    stones
        .iter()
        .filter(|(_, cell)| beside.contains(cell))
        .find(|(_, cell)| {
            let mut opened = blocked.clone();
            opened.remove(cell);
            pocket(&opened).is_none()
        })
        .map(|(id, _)| *id)
}

/// Where a clearing miner on `pos` sets his stone down, and the side of it he does that from: the
/// nearest free cell he may leave it on, and the nearest walkable side of it he can reach. Kept from
/// the last tick while it still holds. `None` when there is no such pair.
fn clearing_set_down(
    ecs: &EcsWorld,
    entity: Entity,
    job: Job,
    pos: Pos,
    blocked: &BTreeSet<Pos>,
    occupied: &BTreeSet<Pos>,
) -> Option<(Pos, Pos)> {
    let terrain = ecs.resource::<Terrain>();
    let old_landing = ecs.get::<Clearing>(entity).and_then(|clear| clear.landing);
    let old_drop_from = ecs
        .get::<Clearing>(entity)
        .and_then(|clear| clear.drop_from);
    let job_positions: BTreeSet<_> = match job.kind {
        JobKind::Dig => side_neighbours(job.target).into_iter().collect(),
        JobKind::Channel => astar_neighbours(terrain, &BTreeSet::new(), job.target)
            .into_iter()
            .collect(),
        _ => unreachable!(),
    };
    let has_drop_side = |cell: Pos| {
        side_neighbours(cell).into_iter().any(|side| {
            is_walkable(terrain, blocked, side) && (side == pos || !occupied.contains(&side))
        })
    };
    // NOTE: a marked cell is refused too (the own target included): a stone set down on a
    // mark is lifted again or drops into its step, and without this the cage sweep
    // freezes eight runs, not five.
    let refused = |cell: Pos| {
        (cell.x, cell.y) == (job.target.x, job.target.y)
            || cell.z < pos.z
            || blocked.contains(&cell)
            || occupied.contains(&cell)
            || job_positions.contains(&cell)
            || ecs.resource::<Designations>().0.contains_key(&cell)
            || !terrain.is_standable(cell)
            || walls_in_a_dwarf(terrain, blocked, occupied, cell)
            || closes_last_level_exit(terrain, blocked, occupied, cell)
            || !has_drop_side(cell)
    };
    // The side he sets `landing` down from: the nearest walkable side of it he can reach.
    // NOTE: the route runs through the other dwarves, as every job walk does (they step aside or
    // yield on the way). Closed to them, a miner in a crowded pit found no way to any set-down
    // side, and with no stone thrown out for him (12.11 seat) the two-wide staircase stalled.
    let side = |landing: Pos, kept: Option<Pos>| {
        let neighbours: BTreeSet<_> = side_neighbours(landing)
            .into_iter()
            .filter(|cell| is_walkable(terrain, blocked, *cell))
            .collect();
        kept.filter(|cell| {
            neighbours.contains(cell)
                && (*cell == pos
                    || (!occupied.contains(cell)
                        && astar(terrain, blocked, pos, &BTreeSet::from([*cell])).is_some()))
        })
        .or_else(|| {
            route_to_nearest(terrain, blocked, pos, |cell| {
                neighbours.contains(&cell) && !occupied.contains(&cell)
            })
            .and_then(|route| route.last().copied())
        })
        .or_else(|| neighbours.contains(&pos).then_some(pos))
    };
    // NOTE: a kept landing he can no longer reach is searched again: kept, it held a miner with
    // his stone still for good once a stone closed its only side (cage sweep, seed 13).
    old_landing
        .filter(|cell| {
            !blocked.contains(cell)
                // NOTE: the route to the set-down side may cross the landing itself.
                && (*cell == pos || !occupied.contains(cell))
                && terrain.is_standable(*cell)
                && has_drop_side(*cell)
                && !closes_last_level_exit(terrain, blocked, occupied, *cell)
        })
        .and_then(|landing| Some((landing, side(landing, old_drop_from)?)))
        .or_else(|| {
            let landing = nearest_free_cell(terrain, blocked, pos, refused)?;
            Some((landing, side(landing, None)?))
        })
}

/// Exclusive so terrain mutation and stone spawning are visible in the same tick.
/// `execute_jobs`' stone positions and the `blocked` set they make with the emitters.
type StoneMap = (BTreeMap<u32, Pos>, BTreeSet<Pos>);

fn stone_map(ecs: &EcsWorld, emitters: &[Pos]) -> StoneMap {
    #[cfg(test)]
    STONE_MAP_BUILDS.with(|n| n.set(n.get() + 1));
    let stones = uncarried_stones(ecs);
    let blocked = blocked_cells(emitters.iter().chain(stones.values()));
    (stones, blocked)
}

/// A dwarf that carries a stone sets it down when its claim is released: the kept stone map is
/// stale after one.
fn forget_if_carrying(ecs: &EcsWorld, entity: Entity, stale: &mut bool) {
    if ecs
        .get::<Carrying>(entity)
        .is_some_and(|carrying| carrying.0.is_some())
    {
        *stale = true;
    }
}

// NOTE: `stones` and `blocked` are borrows of `kept` now; the `&blocked` / `&stones` below are the
// old owned-value spelling, which older mutation rows anchor on.
#[allow(clippy::needless_borrow)]
fn execute_jobs(ecs: &mut EcsWorld) {
    // Emitters are static; the items are not (a lift, a set-down, a pick-up, a delivery, a spawn
    // or a released carrier changes them mid-loop). `kept` is the stone map of the last dwarf's
    // turn; `stale` marks every such change (a flag, because `kept` stays borrowed for the rest
    // of the turn that made it) and the next turn drops `kept`, building it again if it needs it.
    let mut kept: Option<StoneMap> = None;
    let mut stale = false;
    // The walkable components this call's completed failed re-plans flooded, under `kept`'s
    // `blocked` and today's tiles. Dropped with `kept`: every tile set in this loop sets `stale` too
    // (a refused channel cut restores its tiles before anyone searches).
    let mut failed: Vec<BTreeSet<Pos>> = Vec::new();
    // The pile's free cells under `kept`'s `blocked` and today's tiles (zones do not change here),
    // found by the first haul turn that needs them and dropped with `kept` (13.8b Task 17: found
    // again on every haul turn they were about 3 ms a tick after seat-like's big dig).
    let mut pile: Option<BTreeMap<Pos, u32>> = None;
    let emitters: Vec<Pos> = ecs
        .query_filtered::<&Pos, With<Emitter>>()
        .iter(ecs)
        .copied()
        .collect();
    let mut occupied = dwarf_tiles(ecs.query_filtered::<&Pos, With<Dwarf>>().iter(ecs));
    let mut dwarves: Vec<_> = ecs
        .iter_entities()
        .filter(|entity| entity.contains::<Dwarf>())
        .filter_map(|entity| Some((*entity.get::<Id>()?, entity.id())))
        .collect();
    dwarves.sort_by_key(|(id, _)| *id);

    for (holder_id, entity) in dwarves {
        if std::mem::take(&mut stale) {
            kept = None;
            failed.clear();
            pile = None;
        }
        let Some(job_id) = ecs.get::<CurrentJob>(entity).and_then(|current| current.0) else {
            continue;
        };
        let Some(job) = ecs.resource::<Jobs>().by_id.get(&job_id).copied() else {
            forget_if_carrying(ecs, entity, &mut stale);
            release_claim(ecs, entity);
            continue;
        };
        let pos = *ecs.get::<Pos>(entity).expect("every dwarf has a position");
        if !ecs.resource::<Terrain>().is_standable(pos) {
            *ecs.get_mut::<JobState>(entity)
                .expect("every dwarf has a job state") = JobState::Walk;
            continue;
        }
        let carrying = ecs.get::<Carrying>(entity).and_then(|carrying| carrying.0);
        if let Some((kept_stones, kept_blocked)) = &kept {
            debug_assert_eq!(
                *kept_stones,
                uncarried_stones(ecs),
                "the kept stone map is current"
            );
            debug_assert_eq!(
                *kept_blocked,
                blocked_cells(emitters.iter().chain(uncarried_stones(ecs).values())),
                "the kept blocked set is current"
            );
            if let Some(cells) = &pile {
                debug_assert_eq!(
                    *cells,
                    pile_targets(
                        ecs.resource::<Terrain>(),
                        kept_blocked,
                        &ecs.resource::<Zones>().0
                    ),
                    "the kept pile cells are current"
                );
            }
        }
        let (stones, blocked) = &*kept.get_or_insert_with(|| stone_map(ecs, &emitters));
        // NOTE: a miner's clearing trigger lives here, before the ordinary work run. The
        // designation and claim stay his own job through lift, carry and set-down.
        let clearing_item = if matches!(job.kind, JobKind::Dig | JobKind::Channel) {
            carrying.or_else(|| {
                let terrain = ecs.resource::<Terrain>();
                let blocked_faces = match job.kind {
                    JobKind::Channel => {
                        stones.values().any(|cell| *cell == job.target)
                            || astar_neighbours(terrain, &blocked, job.target).is_empty()
                    }
                    JobKind::Dig => side_neighbours(job.target)
                        .into_iter()
                        .all(|cell| !is_walkable(terrain, &blocked, cell)),
                    _ => false,
                };
                if !blocked_faces {
                    return caging_stone(terrain, &blocked, &stones, pos);
                }
                let near_target = |cell: &Pos| {
                    if job.kind == JobKind::Channel {
                        *cell == job.target
                            || astar_neighbours(terrain, &BTreeSet::new(), job.target)
                                .contains(cell)
                    } else {
                        side_neighbours(job.target).contains(cell)
                    }
                };
                // NOTE: he keeps the stone he set out for. Re-picking the nearest each tick made a
                // miner between two equidistant stones turn back at every step.
                if let Some(kept) = ecs
                    .get::<Clearing>(entity)
                    .map(|clearing| clearing.item)
                    .filter(|item| stones.get(item).is_some_and(near_target))
                {
                    return Some(kept);
                }
                stones
                    .iter()
                    .filter(|(_, cell)| near_target(cell))
                    .min_by_key(|(id, cell)| {
                        (
                            pos.x.abs_diff(cell.x)
                                + pos.y.abs_diff(cell.y)
                                + pos.z.abs_diff(cell.z),
                            **id,
                        )
                    })
                    .map(|(id, _)| *id)
            })
        } else {
            None
        };
        if let Some(item) = clearing_item {
            if ecs
                .get::<Clearing>(entity)
                .is_none_or(|clearing| clearing.item != item)
            {
                ecs.entity_mut(entity).insert((
                    Clearing {
                        item,
                        landing: None,
                        drop_from: None,
                    },
                    WorkProgress(0),
                ));
                ecs.entity_mut(entity).remove::<Path>();
            }
        } else if ecs.get::<Clearing>(entity).is_some() {
            ecs.entity_mut(entity).remove::<Clearing>();
            ecs.entity_mut(entity).insert(WorkProgress(0));
        }
        let mut set_down = None;
        let work_positions = if let Some(item) = clearing_item {
            let terrain = ecs.resource::<Terrain>();
            if carrying.is_some() {
                set_down = clearing_set_down(ecs, entity, job, pos, &blocked, &occupied);
                set_down
                    .map(|(_, from)| BTreeSet::from([from]))
                    .unwrap_or_default()
            } else {
                let at = stones[&item];
                astar_neighbours(terrain, &blocked, at)
                    .into_iter()
                    .collect()
            }
        } else {
            work_positions_with(
                ecs.resource::<Terrain>(),
                &blocked,
                &ecs.resource::<Zones>().0,
                &stones,
                job,
                carrying,
                &mut pile,
            )
        };
        if let Some((landing, from)) = set_down {
            let mut clear = ecs.get_mut::<Clearing>(entity).expect("clearing miner");
            clear.landing = Some(landing);
            clear.drop_from = Some(from);
        }

        if clearing_item.is_some() && work_positions.is_empty() {
            // NOTE: one already holding the stone waits and looks again next tick: he lifted it
            // with a set-down, so a dwarf has just stepped onto it or its only route. Letting go
            // here dropped it under him, where it could wall a dwarf in (12.9's rule).
            if carrying.is_some() {
                *ecs.get_mut::<JobState>(entity)
                    .expect("every dwarf has a job state") = JobState::Walk;
                continue;
            }
            forget_if_carrying(ecs, entity, &mut stale);
            retry_claim(ecs, entity, job.id);
            continue;
        }

        if !work_positions.contains(&pos) {
            let mut path = ecs
                .get::<Path>(entity)
                .map(|path| path.0.clone())
                .unwrap_or_default();
            // A stored path can lead onto an item that landed after it was computed (a delivery
            // changes no terrain, so `clear_paths` never ran): plan again rather than step in.
            if path.is_empty() || blocked.contains(&path[0]) {
                let terrain = ecs.resource::<Terrain>();
                // The world's cell count, as at claim time (13.7 review, decision 1): every dig or
                // cut clears every path, and a re-plan capped at `MAX_ASTAR_NODES` released a far
                // claim that `claim_jobs` then re-claimed, in a loop that never reached the job.
                // A start in a component a failed re-plan flooded, holding none of his goals,
                // fails the same way: one flood per component, however many fail in it.
                let computed = if failed.iter().any(|component| {
                    component.contains(&pos) && work_positions.is_disjoint(component)
                }) {
                    None
                } else {
                    let (computed, _, explored) = astar_with_budget(
                        terrain,
                        &blocked,
                        pos,
                        &work_positions,
                        &mut terrain.tiles.len(),
                    );
                    #[cfg(test)]
                    REPLAN_FAILED_FLOODED.with(|n| n.set(n.get() + explored.len()));
                    // Empty after a success or for no goals: nothing was flooded.
                    if !explored.is_empty() {
                        failed.push(explored);
                    }
                    computed
                };
                if computed.is_none() {
                    forget_if_carrying(ecs, entity, &mut stale);
                }
                let Some(computed) = computed else {
                    retry_claim(ecs, entity, job.id);
                    continue;
                };
                path = computed;
            }
            // Pace the step. `wander` skips any dwarf holding a job before it touches this
            // cooldown, so the two never decrement it in the same tick and one field can pace
            // both kinds of walking.
            let resting = ecs
                .get::<Wander>(entity)
                .map(|wander| wander.cooldown)
                .unwrap_or(0);
            if resting > 0 {
                if let Some(mut wander) = ecs.get_mut::<Wander>(entity) {
                    // 13.11 Amendment 1: an idle linger is not a job's pace. A dwarf who takes
                    // work mid-linger walks to it at the step pace.
                    wander.cooldown = wander.cooldown.min(STEP_REST_TICKS) - 1;
                }
                *ecs.get_mut::<JobState>(entity)
                    .expect("every dwarf has a job state") = JobState::Walk;
                ecs.entity_mut(entity).insert(Path(path));
                continue;
            }
            if occupied.contains(&path[0])
                && !resolve_blocked_step(
                    ecs,
                    &blocked,
                    &mut occupied,
                    (holder_id, pos),
                    &mut path,
                    &work_positions,
                )
            {
                // Wait one step period and look again, so a blocked dwarf searches once per
                // period and not every tick.
                if let Some(mut wander) = ecs.get_mut::<Wander>(entity) {
                    wander.cooldown = STEP_REST_TICKS;
                }
                *ecs.get_mut::<JobState>(entity)
                    .expect("every dwarf has a job state") = JobState::Walk;
                ecs.entity_mut(entity).insert(Path(path));
                continue;
            }
            let next = path.remove(0);
            *ecs.get_mut::<Pos>(entity)
                .expect("every dwarf has a position") = next;
            occupied.remove(&pos);
            occupied.insert(next);
            if let Some(mut wander) = ecs.get_mut::<Wander>(entity) {
                wander.cooldown = STEP_REST_TICKS;
            }
            *ecs.get_mut::<JobState>(entity)
                .expect("every dwarf has a job state") = JobState::Walk;
            ecs.entity_mut(entity).insert(Path(path));
            continue;
        }

        let progress = ecs
            .get::<WorkProgress>(entity)
            .map(|progress| progress.0)
            .unwrap_or(0);
        let needed = if clearing_item.is_some() {
            WORK_TICKS
        } else {
            match job.kind {
                JobKind::Dig | JobKind::Channel => DIG_WORK_TICKS,
                JobKind::Cut => CUT_WORK_TICKS,
                JobKind::Forage => FORAGE_WORK_TICKS,
                JobKind::Haul { .. } => WORK_TICKS,
                JobKind::Eat { .. } | JobKind::EatPlant => EAT_WORK_TICKS,
            }
        };
        if progress < needed {
            *ecs.get_mut::<JobState>(entity)
                .expect("every dwarf has a job state") = JobState::Work;
            ecs.entity_mut(entity).insert(WorkProgress(progress + 1));
            continue;
        }

        if let Some(item) = clearing_item {
            if carrying.is_none() {
                // He lifts only a stone he has somewhere to set down (Wolf at the seat, 12.11:
                // "throwing stones quite wildly"). One lifted with nowhere to go left him on the next
                // tick through `release_claim`, which dropped it up to five cells off on the pit rim.
                let mut lifted = blocked.clone();
                lifted.remove(&stones[&item]);
                if clearing_set_down(ecs, entity, job, pos, &lifted, &occupied).is_none() {
                    forget_if_carrying(ecs, entity, &mut stale);
                    retry_claim(ecs, entity, job.id);
                    continue;
                }
                // The lift, and any hauler losing custody below, change the stones.
                stale = true;
                // A hauler may hold the item's haul claim; the miner takes custody at lift.
                let haulers: Vec<_> = ecs
                    .iter_entities()
                    .filter(|other| other.contains::<Dwarf>())
                    .filter(|other| other.id() != entity)
                    .filter(|other| {
                        other
                            .get::<CurrentJob>()
                            .and_then(|current| current.0)
                            .and_then(|id| ecs.resource::<Jobs>().by_id.get(&id))
                            .is_some_and(|held| held.kind == JobKind::Haul { item })
                    })
                    .map(|other| other.id())
                    .collect();
                for hauler in haulers {
                    release_claim(ecs, hauler);
                }
                ecs.get_mut::<Carrying>(entity).expect("carrying slot").0 = Some(item);
                ecs.entity_mut(entity).insert(WorkProgress(0));
                ecs.entity_mut(entity).remove::<Path>();
            } else if let (Some((landing, _)), Some(stone)) = (set_down, item_entity(ecs, item)) {
                *ecs.get_mut::<Pos>(stone).expect("item position") = landing;
                stale = true;
                ecs.get_mut::<Carrying>(entity).expect("carrying slot").0 = None;
                ecs.entity_mut(entity).remove::<Clearing>();
                // Walking, as after a haul's pick-up: left in `Work`, the next delta read his own
                // job + work, one frame of the dig swing (AC 15).
                *ecs.get_mut::<JobState>(entity)
                    .expect("every dwarf has a job state") = JobState::Walk;
                ecs.entity_mut(entity).insert(WorkProgress(0));
                ecs.entity_mut(entity).remove::<Path>();
            }
            continue;
        }

        // 13.10: a meal. One berry from an uncarried berries item (gone at 0), or a ripe bush, which
        // regrows as a forage does. Food gone while he ate: no meal, and he looks again later.
        if let JobKind::Eat { item } = job.kind {
            let stone = item_entity(ecs, item).filter(|stone| {
                uncarried_stones(ecs).contains_key(&item)
                    && ecs
                        .get::<Item>(*stone)
                        .is_some_and(|kind| kind.0 == ItemKind::Berries)
            });
            if let Some(stone) = stone {
                let mut count = ecs
                    .get_mut::<ItemCount>(stone)
                    .expect("a berries item has a count");
                count.0 = count.0.saturating_sub(1);
                if count.0 == 0 {
                    ecs.despawn(stone);
                    stale = true;
                }
                ecs.get_mut::<Hunger>(entity)
                    .expect("every dwarf has a hunger")
                    .0 = 0;
            }
            ecs.resource_mut::<Jobs>().remove(job.id);
            release_claim(ecs, entity);
            continue;
        }
        if job.kind == JobKind::EatPlant {
            let tick = ecs.resource::<Tick>().0;
            // 13.10 review round 2: a marked bush is the player's, as in `retire_meals`, so a save
            // loaded at a marked bush meal's last work tick does not eat it.
            let marked = ecs.resource::<Designations>().0.contains_key(&job.target);
            let ate = !marked && {
                let mut plants = ecs.resource_mut::<Plants>();
                let ripe = plants
                    .by_pos
                    .get_mut(&job.target)
                    .filter(|plant| tick >= plant.ripe_at)
                    .map(|plant| plant.ripe_at = tick + REGROW_TICKS)
                    .is_some();
                if ripe {
                    plants.changed.insert(job.target);
                }
                ripe
            };
            if ate {
                ecs.get_mut::<Hunger>(entity)
                    .expect("every dwarf has a hunger")
                    .0 = 0;
            }
            ecs.resource_mut::<Jobs>().remove(job.id);
            release_claim(ecs, entity);
            continue;
        }

        // Dispatch on kind BEFORE the terrain change below: a haul mutates no tile, and above
        // all must never reach the no-op-completion arm, which removes the designation at
        // `job.target` — where a real, unrelated order may legitimately sit.
        if let JobKind::Haul { item } = job.kind {
            match carrying {
                // Pick up. The job stays claimed and the same dwarf now walks to the pile, so
                // the work counter restarts and the path to the stone is spent.
                None => {
                    stale = true;
                    ecs.get_mut::<Carrying>(entity)
                        .expect("every dwarf has a carrying slot")
                        .0 = Some(item);
                    *ecs.get_mut::<JobState>(entity)
                        .expect("every dwarf has a job state") = JobState::Walk;
                    ecs.entity_mut(entity).insert(WorkProgress(0));
                    ecs.entity_mut(entity).remove::<Path>();
                }
                // Deliver. The stone lands on the deepest free pile cell beside the hauler
                // (`drop_cell`, the rule `work_positions` sent it here by); `release_claim` then
                // clears the slot, the same funnel every abnormal exit uses.
                Some(item) => {
                    let terrain = ecs.resource::<Terrain>();
                    let targets = pile_targets(terrain, &blocked, &ecs.resource::<Zones>().0);
                    let landing = drop_cell(&targets, pos, |cell| {
                        occupied.contains(&cell)
                            || walls_in_a_dwarf(terrain, &blocked, &occupied, cell)
                            || closes_last_level_exit(terrain, &blocked, &occupied, cell)
                    });
                    // Delivered, retried or dropped below, the stone ends up somewhere else.
                    stale = true;
                    // Every pile cell beside the hauler is refused (#182): it lets go and the job
                    // retries after the cooldown, as a refused channel does. Holding deadlocked
                    // when the hauler stood on the occupant's only way out. No claim-time change
                    // (AD-12).
                    if landing.is_none()
                        && side_neighbours(pos)
                            .iter()
                            .any(|cell| targets.contains_key(cell))
                    {
                        retry_claim(ecs, entity, job.id);
                        continue;
                    }
                    // NOTE: `None` means the pile filled under the hauler after the goal set was
                    // computed; the stone then takes `release_claim`'s abnormal-exit drop.
                    if let (Some(landing), Some(stone)) = (landing, item_entity(ecs, item)) {
                        *ecs.get_mut::<Pos>(stone)
                            .expect("every stone has a position") = landing;
                        ecs.get_mut::<Carrying>(entity)
                            .expect("every dwarf has a carrying slot")
                            .0 = None;
                    }
                    ecs.resource_mut::<Jobs>().remove(job.id);
                    release_claim(ecs, entity);
                }
            }
            continue;
        }

        if job.kind == JobKind::Forage {
            // The bush is picked: it regrows, its mark and job are used up, and the hauler's one
            // berries item gains one (a new item when he carries nothing yet).
            let tick = ecs.resource::<Tick>().0;
            // A plant lost or unripe while he worked: nothing to gather, the job is spent.
            let ripe = ecs
                .resource::<Plants>()
                .by_pos
                .get(&job.target)
                .is_some_and(|plant| tick >= plant.ripe_at);
            if ripe {
                let mut plants = ecs.resource_mut::<Plants>();
                plants
                    .by_pos
                    .get_mut(&job.target)
                    .expect("ripe was read from this plant")
                    .ripe_at = tick + REGROW_TICKS;
                plants.changed.insert(job.target);
            }
            ecs.resource_mut::<Jobs>().remove(job.id);
            remove_forage_mark(ecs, job.target);
            if ripe {
                match carrying {
                    None => {
                        let item_id = ecs.resource_mut::<IdAllocator>().allocate();
                        ecs.spawn((Item(ItemKind::Berries), ItemCount(1), item_id, pos));
                        ecs.get_mut::<Carrying>(entity)
                            .expect("every dwarf has a carrying slot")
                            .0 = Some(item_id.0);
                    }
                    Some(item) => {
                        ecs.get_mut::<ItemCount>(
                            item_entity(ecs, item).expect("a carried item"),
                        )
                        .expect("a carried berries load has a count")
                        .0 += 1;
                    }
                }
            }
            let Some(item) = ecs.get::<Carrying>(entity).and_then(|carrying| carrying.0) else {
                release_claim(ecs, entity);
                continue;
            };
            let next = (item_count(ecs, item) < FORAGE_TRIP_BUSHES)
                .then(|| next_trip_job(ecs, &blocked, pos))
                .flatten();
            let next = match next {
                // The trip goes on: the claim moves to the next bush and the path is re-planned.
                Some(next) => next,
                // The trip is over: a haul job for the load, held by the one carrying it, walks it
                // to the pile through the haul machinery (`release_claim` drops it where he stands
                // when no pile can be reached).
                None => {
                    let mut jobs = ecs.resource_mut::<Jobs>();
                    let id = jobs.next_job_id();
                    let inserted = jobs.insert(Job {
                        id,
                        kind: JobKind::Haul { item },
                        target: pos,
                        created_tick: tick,
                        retry_after: 0,
                    });
                    debug_assert!(inserted, "a carried load has no haul job yet");
                    id
                }
            };
            ecs.get_mut::<CurrentJob>(entity)
                .expect("every dwarf has a current job")
                .0 = Some(next);
            ecs.entity_mut(entity).insert(WorkProgress(0));
            ecs.entity_mut(entity).remove::<Path>();
            *ecs.get_mut::<JobState>(entity)
                .expect("every dwarf has a job state") = JobState::Walk;
            continue;
        }

        if job.kind == JobKind::Cut {
            stale = true;
            fell_tree(ecs, job.target);
            ecs.resource_mut::<Jobs>().remove(job.id);
            ecs.resource_mut::<Designations>().0.remove(&job.target);
            forget_if_carrying(ecs, entity, &mut stale);
            release_claim(ecs, entity);
            continue;
        }

        let change = {
            let terrain = ecs.resource::<Terrain>();
            match job.kind {
                // NOTE: designation never marks tree tiles (12.7), so a dig or channel target is
                // never a tree material by the time it completes.
                JobKind::Dig => match terrain.tile(job.target) {
                    Some(Tile::Solid(material) | Tile::Ramp(material)) => {
                        Some((job.target, Tile::Empty, yield_of(material)))
                    }
                    _ => None,
                },
                // 12.10b: a channel opens a step down. The cell under the target is dug out
                // (whatever it is made of, ramp included) and yields its material; the cell under
                // THAT becomes a ramp (below).
                JobKind::Channel => {
                    let below = Pos {
                        z: job.target.z - 1,
                        ..job.target
                    };
                    match terrain.tile(below) {
                        Some(Tile::Solid(material) | Tile::Ramp(material)) => {
                            Some((below, Tile::Empty, yield_of(material)))
                        }
                        _ => None,
                    }
                }
                JobKind::Cut
                | JobKind::Forage
                | JobKind::Haul { .. }
                | JobKind::Eat { .. }
                | JobKind::EatPlant => {
                    unreachable!("cut, forage, haul and meal jobs are dispatched above")
                }
            }
        };
        let Some((changed_pos, tile, yielded)) = change else {
            ecs.resource_mut::<Jobs>().remove(job.id);
            ecs.resource_mut::<Designations>().0.remove(&job.target);
            forget_if_carrying(ecs, entity, &mut stale);
            release_claim(ecs, entity);
            continue;
        };
        // A dig's stone spawns on its target. If it would wall a dwarf in, the worker lets go and
        // the job retries after the cooldown.
        if job.kind != JobKind::Channel
            && walls_in_a_dwarf(ecs.resource::<Terrain>(), &blocked, &occupied, job.target)
        {
            forget_if_carrying(ecs, entity, &mut stale);
            retry_claim(ecs, entity, job.id);
            continue;
        }
        // #193: a channel's target loses its step up when the cut opens the cell under it, so its
        // sides are read now, while the rim is still one of them.
        let target_sides = sides_of(ecs.resource::<Terrain>(), &blocked, job.target);
        let mut undo = vec![(changed_pos, ecs.resource::<Terrain>().tile(changed_pos))];
        let changed = ecs.resource_mut::<Terrain>().set_tile(changed_pos, tile);
        debug_assert!(
            changed,
            "job targets were bounds-checked at designation time"
        );
        let mut landing = job.target;
        if job.kind == JobKind::Channel {
            // D2: a solid base becomes a ramp of its own material (ore included, D1); a ramp
            // stays one and an empty cell stays empty (a hole into the space below).
            let base = Pos {
                z: job.target.z - 2,
                ..job.target
            };
            if let Some(Tile::Solid(material)) = ecs.resource::<Terrain>().tile(base) {
                undo.push((base, Some(Tile::Solid(material))));
                ecs.resource_mut::<Terrain>()
                    .set_tile(base, Tile::Ramp(material));
            }
            // The block lands up top, on the nearest free tile from the worker (the 12.9 drop
            // rule), never on the target or in the pit under it, and never below the worker's
            // own level (Wolf, 12.10b dev: down a ramp step is into an earlier level's pit).
            // NOTE: the worker's own level only is too strict: the staircase sweep stalls at
            // level 3 for 8 of 24 delays when a pit worker may not land his block up the ramp.
            // If the opened step would wall a dwarf in, or no tile is free, the terrain change is
            // undone, the worker lets go and the job retries after the cooldown.
            // NOTE: the wall-in check floods the terrain AFTER the step is cut, from the target's
            // sides BEFORE it (#193). Flooded before the cut, it refused forever a worker standing
            // in the pit of the level above, whose way up the cut itself opens. Started from the
            // sides after the cut, it never saw the rim, and a cut that took a pit's last step up
            // caged the dwarves inside. A refused cut stays as the step.
            // #195, #197: a dwarf on the target is counted where `settle` drops it, down the opened
            // column to the first cell it can stand on, by both the cut check and the landing
            // check. NOTE: `settle` lands it beside that cell when another dwarf or an item is
            // there; both checks read the cell itself.
            let terrain = ecs.resource::<Terrain>();
            let mut dwarves = occupied.clone();
            if dwarves.remove(&job.target) {
                let fall = first_standable_down_column(terrain, job.target);
                dwarves.insert(fall);
            }
            let column = |cell: Pos| (cell.x, cell.y) == (job.target.x, job.target.y);
            let found =
                if walls_in_a_dwarf_from(terrain, &blocked, &dwarves, job.target, target_sides) {
                    None
                } else {
                    nearest_free_cell(terrain, &blocked, pos, |cell| {
                        column(cell)
                            || cell.z < pos.z
                            || occupied.contains(&cell)
                            || walls_in_a_dwarf(terrain, &blocked, &dwarves, cell)
                    })
                };
            let Some(found) = found else {
                for (cell, old) in undo {
                    let old = old.expect("a changed cell was in bounds");
                    ecs.resource_mut::<Terrain>().set_tile(cell, old);
                }
                forget_if_carrying(ecs, entity, &mut stale);
                retry_claim(ecs, entity, job.id);
                continue;
            };
            landing = found;
        }
        stale = true;
        clear_paths(ecs);
        if job.kind == JobKind::Dig {
            let above = Pos {
                z: job.target.z + 1,
                ..job.target
            };
            if ecs.resource::<Terrain>().tile(above) == Some(Tile::Solid(Material::TreeTrunk)) {
                fell_tree(ecs, above);
            }
        }
        let item_id = ecs.resource_mut::<IdAllocator>().allocate();
        ecs.spawn((Item(yielded), item_id, landing));
        ecs.resource_mut::<Jobs>().remove(job.id);
        ecs.resource_mut::<Designations>().0.remove(&job.target);
        forget_if_carrying(ecs, entity, &mut stale);
        release_claim(ecs, entity);
    }
}

fn settle(ecs: &mut EcsWorld) {
    // Dwarves move first; their new positions must refuse item landings this tick.
    let blocked = world_blocked(ecs);
    let mut occupied = dwarf_tiles(ecs.query_filtered::<&Pos, With<Dwarf>>().iter(ecs));
    let mut dwarves: Vec<_> = ecs
        .iter_entities()
        .filter(|entity| entity.contains::<Dwarf>())
        .filter_map(|entity| Some((*entity.get::<Id>()?, entity.id())))
        .collect();
    dwarves.sort_by_key(|(id, _)| *id);

    for (_, entity) in dwarves {
        let pos = *ecs.get::<Pos>(entity).expect("every dwarf has a position");
        let below = Pos {
            z: pos.z - 1,
            ..pos
        };
        let should_settle = {
            let terrain = ecs.resource::<Terrain>();
            !terrain.is_standable(pos) && matches!(terrain.tile(below), Some(Tile::Empty))
        };
        if should_settle {
            // A dwarf already on `below`, or an item lying there, is not landed on: the faller
            // rests on the nearest free walkable tile instead.
            let landing = if occupied.contains(&below) || blocked.contains(&below) {
                route_to_nearest(ecs.resource::<Terrain>(), &blocked, below, |cell| {
                    !occupied.contains(&cell)
                })
                .and_then(|route| route.last().copied())
            } else {
                Some(below)
            };
            // NOTE: with no free tile the dwarf stays put this tick and tries again.
            let Some(landing) = landing else { continue };
            *ecs.get_mut::<Pos>(entity)
                .expect("every dwarf has a position") = landing;
            occupied.remove(&pos);
            occupied.insert(landing);
            ecs.entity_mut(entity).remove::<Path>();
        }
    }
    // Items fall by id, after dwarves, so each landing sees earlier item moves.
    for (item, from) in uncarried_stones(ecs) {
        let falling = {
            let terrain = ecs.resource::<Terrain>();
            !terrain.is_standable(from)
                && matches!(
                    terrain.tile(Pos {
                        z: from.z - 1,
                        ..from
                    }),
                    Some(Tile::Empty)
                )
        };
        if !falling {
            continue;
        }
        let mut blocked = world_blocked(ecs);
        blocked.remove(&from);
        let dwarves = dwarf_tiles(ecs.query_filtered::<&Pos, With<Dwarf>>().iter(ecs));
        let terrain = ecs.resource::<Terrain>();
        let start = first_standable_down_column(terrain, from);
        let landing = nearest_free_cell(terrain, &blocked, start, |cell| {
            cell.z > from.z
                || blocked.contains(&cell)
                || dwarves.contains(&cell)
                || !terrain.is_standable(cell)
                || walls_in_a_dwarf(terrain, &blocked, &dwarves, cell)
                || closes_last_level_exit(terrain, &blocked, &dwarves, cell)
        });
        // NOTE: a fall with no reachable free landing stays at its old cell and retries next tick.
        if let (Some(landing), Some(entity)) = (landing, item_entity(ecs, item)) {
            *ecs.get_mut::<Pos>(entity)
                .expect("every item has a position") = landing;
        }
    }
    // NOTE: dwarf gravity is one level per tick; an item takes its whole open column in one tick.
}

/// Exclusive and LAST of the movers, not merely after `settle`: a carried stone sits on its
/// carrier's tile at the end of every tick no matter which system moved the carrier. Only
/// `advance_goals` follows it, because it must judge final positions.
fn carry_items(ecs: &mut EcsWorld) {
    let mut carriers: Vec<_> = ecs
        .iter_entities()
        .filter(|entity| entity.contains::<Dwarf>())
        .filter_map(|entity| {
            Some((
                *entity.get::<Id>()?,
                entity.get::<Carrying>()?.0?,
                *entity.get::<Pos>()?,
            ))
        })
        .collect();
    carriers.sort_by_key(|(id, ..)| *id);

    for (_, item, pos) in carriers {
        if let Some(stone) = item_entity(ecs, item) {
            *ecs.get_mut::<Pos>(stone)
                .expect("every stone has a position") = pos;
        }
    }
}

fn advance_tick(mut tick: ResMut<Tick>) {
    tick.0 += 1;
}

// One query over the whole dwarf row; splitting it only to satisfy the lint would split a row
// that is read together.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn wander(
    mut commands: Commands,
    mut rng: ResMut<WanderRng>,
    terrain: Res<Terrain>,
    hunger_on: Res<HungerOn>,
    seed: Res<Seed>,
    tick: Res<Tick>,
    emitters: Query<(&Pos, &Emitter)>,
    items: Query<(&Id, &Pos), With<Item>>,
    // `Without<Emitter>` and `Without<Item>` are what make this disjoint from the two queries
    // above: this one takes `&mut Pos` and those take `&Pos`, and bevy_ecs rejects the pair
    // (B0001) unless a filter proves no entity can be in both. Nothing is ever both a dwarf and
    // a fire or a stone, so it costs nothing to say so.
    mut dwarves: Query<
        (
            Entity,
            &Id,
            &mut Pos,
            &mut Wander,
            &mut JobState,
            &CurrentJob,
            Option<&mut Path>,
            &Carrying,
            Option<&mut Arriving>,
            &Hunger,
            &mut Idle,
        ),
        (Without<Emitter>, Without<Item>),
    >,
) {
    let tick = tick.0;
    // AD-7: query iteration is archetype order, not Id order, and all dwarves draw from
    // one stream. Draw order is a sim outcome, so sort before touching the RNG.
    let mut dwarves: Vec<_> = dwarves.iter_mut().collect();
    dwarves.sort_by_key(|(_, id, ..)| **id);
    let mut occupied = dwarf_tiles(dwarves.iter().map(|(_, _, pos, ..)| &**pos));
    // Emitters plus every uncarried item (#162). A carried item's `Pos` is its carrier's tile from
    // before this tick's move, so it is left out; items do not move in this system.
    let carried: BTreeSet<u32> = dwarves
        .iter()
        .filter_map(|(.., carrying, _, _, _)| carrying.0)
        .collect();
    let blocked = blocked_cells(
        emitters.iter().map(|(pos, _)| pos).chain(
            items
                .iter()
                .filter(|(id, _)| !carried.contains(&id.0))
                .map(|(_, pos)| pos),
        ),
    );
    // NOTE: every campfire is lit until 13.12 gives fires fuel, so every one is a place to gather.
    let fires: Vec<Pos> = emitters
        .iter()
        .filter(|(_, emitter)| emitter.0 == LightKind::Campfire)
        .map(|(pos, _)| *pos)
        .collect();
    // 13.11 seat run 5 (Wolf, "too few"): who walks to the fire and who stands by it, each against
    // `FIRE_CAP`. One count over both (A4) held the ring to about 2.75 standers: most places went
    // to dwarves still walking there from homes 10-40 cells out.
    let mut walking_to_fire = dwarves
        .iter()
        .filter(|(.., idle)| matches!(**idle, Idle::ToFire { .. }))
        .count();
    let mut standing_at_fire = dwarves
        .iter()
        .filter(|(.., idle)| matches!(**idle, Idle::AtFire { .. }))
        .count();

    for (
        entity,
        id,
        mut pos,
        mut wander,
        mut state,
        current_job,
        path,
        _,
        mut arriving,
        hunger,
        mut idle,
    ) in dwarves
    {
        let mut path = path;
        let fresh_spell = Idle::Wander {
            until: tick + IDLE_SPELL_TICKS,
        };
        // 13.11: any job ends the idle activity, and a full wander spell starts when it is gone.
        if current_job.0.is_some() {
            *idle = fresh_spell;
            continue;
        }
        // 13.11 (Q2): an arrival walking in and a miserable dwarf have no idle life.
        let is_miserable = hunger_on.0 && miserable(hunger.0);
        if arriving.is_some() || is_miserable {
            // 13.11 review P2: an idle walk ends where he stands. Followed on as a wanderer's
            // path, its end (by the fire, say) would become his home.
            if idle_walk_state(*idle) == JobState::Walk {
                commands.entity(entity).remove::<Path>();
                path = None;
            }
            *idle = fresh_spell;
        }
        // NOTE: `settle` handles terrain mutated under a dwarf before wandering runs.
        if wander.cooldown > 0 {
            wander.cooldown -= 1;
            // 13.11 (Q4): a gatherer reads as walking between its steps, so a client can tell the
            // walk to the fire (`walk`) from the stand by it (`idle`).
            *state = idle_walk_state(*idle);
            continue;
        }

        let here = *pos;
        // An idle dwarf with a `Path` is leaving someone's way (`resolve_blocked_step`), walking
        // in, or walking to the fire: it follows the path at the step pace, waits while the next
        // tile is occupied, draws no random number, and on arrival calls the tile it reached home.
        // 13.11 Amendment 1 (A1): only a wanderer's path (an exit path, or his walk-in) moves his
        // home. A walk to the fire or back home never does, nor a stander or napper asked out of
        // someone's way: a dwarf beyond his leash walks home on his own.
        let keeps_home = !matches!(*idle, Idle::Wander { .. });
        if let Some(mut path) = path {
            // 13.11 review P1: a walker waiting on a taken cell still reads as walking.
            *state = idle_walk_state(*idle);
            if let Some(&next) = path.0.first() {
                // An item landed on the route after it was planned: give the route up and stay.
                // A walk home plans again next tick, round the item.
                if blocked.contains(&next) {
                    if !keeps_home {
                        wander.home = here;
                    }
                    commands.entity(entity).remove::<Path>();
                    end_gather_walk(&mut idle, tick, &mut standing_at_fire, fresh_spell);
                    *state = idle_walk_state(*idle);
                    continue;
                }
                // 13.11 Amendment 1: a stroll is casual. Its next cell taken, it is over and he
                // looks for another soon, never standing in someone's way waiting.
                if let Idle::Stroll { until } = *idle
                    && occupied.contains(&next)
                {
                    *idle = Idle::Wander { until };
                    commands.entity(entity).remove::<Path>();
                    wander.cooldown = WANDER_REST_TICKS;
                    continue;
                }
                if occupied.contains(&next) {
                    // 13.8: a blocked follower sets no cooldown, so it re-checks every tick and
                    // one wait is one tick. Out of patience, an arrival's walk ends here; 13.11: so
                    // does a gatherer's, which is how a crowd spreads round the fire.
                    let waited = if let Some(arriving) = arriving.as_deref_mut() {
                        Some(&mut arriving.waited)
                    } else if let Idle::ToFire { waited, .. } | Idle::ToHome { waited } = &mut *idle
                    {
                        Some(waited)
                    } else {
                        None
                    };
                    if let Some(waited) = waited {
                        *waited += 1;
                        if *waited >= ARRIVAL_PATIENCE_TICKS {
                            *waited = 0;
                            commands.entity(entity).remove::<Path>();
                            match *idle {
                                // 13.11 review D1 (P11): a gatherer first plans round the dwarves
                                // in his way, as an arrival does; with no way round he holds by
                                // the fire where he got to, keeping his home.
                                Idle::ToFire { fire, .. } => {
                                    let goals = goal_box(&terrain, &blocked, fire);
                                    match astar(
                                        &terrain,
                                        &round_the_crowd(&blocked, &occupied, here),
                                        here,
                                        &goals,
                                    ) {
                                        Some(route) if !route.is_empty() => {
                                            commands.entity(entity).insert(Path(route));
                                        }
                                        _ => {
                                            end_gather_walk(
                                                &mut idle,
                                                tick,
                                                &mut standing_at_fire,
                                                fresh_spell,
                                            );
                                            *state = JobState::Idle;
                                        }
                                    }
                                }
                                // A walk home keeps his home and plans again next tick, round the
                                // dwarves in the way (the `ToHome` arm below).
                                Idle::ToHome { .. } => {}
                                // 13.11 Amendment 1: an arrival first tries a way round the dwarves
                                // standing in his way (a lingerer, a napper); with none, his walk
                                // ends here and he lives here now (13.8).
                                _ => {
                                    let round = arriving.as_deref().and_then(|arriving| {
                                        let goals = goal_box(&terrain, &blocked, arriving.to);
                                        astar(
                                            &terrain,
                                            &round_the_crowd(&blocked, &occupied, here),
                                            here,
                                            &goals,
                                        )
                                    });
                                    match round {
                                        Some(route) if !route.is_empty() => {
                                            commands.entity(entity).insert(Path(route));
                                        }
                                        _ => {
                                            wander.home = here;
                                            commands.entity(entity).remove::<Arriving>();
                                        }
                                    }
                                }
                            }
                        }
                    }
                    continue;
                }
                if let Some(arriving) = arriving.as_deref_mut() {
                    arriving.waited = 0;
                }
                if let Idle::ToFire { waited, .. } | Idle::ToHome { waited } = &mut *idle {
                    *waited = 0;
                }
                path.0.remove(0);
                occupied.remove(&here);
                occupied.insert(next);
                *pos = next;
                wander.cooldown = STEP_REST_TICKS;
                *state = JobState::Walk;
            }
            if path.0.is_empty() {
                if !keeps_home {
                    wander.home = *pos;
                }
                if matches!(*idle, Idle::ToHome { .. }) {
                    *idle = fresh_spell;
                }
                // The stroll is walked: he lingers where it ended.
                if let Idle::Stroll { until } = *idle {
                    *idle = Idle::Wander { until };
                    wander.cooldown += linger(seed.0, *id, tick);
                }
                commands.entity(entity).remove::<Path>();
                // 13.8: this branch also walks exit paths (`resolve_blocked_step`, `step_aside`),
                // which end anywhere. An arrival's walk is over only if it now stands near `to`;
                // otherwise it keeps `Arriving` and re-plans.
                if arriving
                    .as_deref()
                    .is_some_and(|arriving| near_arrival_target(arriving.to, *pos))
                {
                    commands.entity(entity).remove::<Arriving>();
                }
                // NOTE: a gatherer pushed onto an exit path also holds where that path ends.
                end_gather_walk(&mut idle, tick, &mut standing_at_fire, fresh_spell);
            }
            continue;
        }
        // 13.8: an idle arrival with no path plans its walk-in (a `clear_paths` wipes every
        // `Path`, so this is also the re-plan). It draws no wander number. The budget is the
        // world's: an edge-to-camp search can pass `MAX_ASTAR_NODES` on a large map (13.7).
        if let Some(arriving) = arriving.as_deref() {
            if near_arrival_target(arriving.to, here) {
                wander.home = here;
                commands.entity(entity).remove::<Arriving>();
                continue;
            }
            let goals = goal_box(&terrain, &blocked, arriving.to);
            let mut walk_budget = terrain.tiles.len();
            match astar_with_budget(&terrain, &blocked, here, &goals, &mut walk_budget).0 {
                Some(route) => {
                    commands.entity(entity).insert(Path(route));
                }
                // No way to the camp: the walk ends where it stands, never walking forever.
                None => {
                    wander.home = here;
                    commands.entity(entity).remove::<Arriving>();
                }
            }
            continue;
        }
        // 13.10 seat amendment (Wolf, 2026-12-06): a miserable dwarf with no job stands where he
        // is and draws no wander number. He still left someone's way and walked in, above.
        if is_miserable {
            *state = JobState::Idle;
            continue;
        }
        // 13.11 (FR66, Q2): the idle activities. A rest (by the fire, or a nap) is always followed
        // by a wander spell, so two rests never chain on one tile.
        match *idle {
            Idle::Nap { until } | Idle::AtFire { until } => {
                *state = JobState::Idle;
                if tick >= until {
                    *idle = fresh_spell;
                }
                continue;
            }
            // Its walk's `Path` was taken (`clear_paths`): plan it again.
            Idle::ToFire { fire, .. } => {
                match astar(
                    &terrain,
                    &blocked,
                    here,
                    &goal_box(&terrain, &blocked, fire),
                ) {
                    Some(route) if !route.is_empty() => {
                        commands.entity(entity).insert(Path(route));
                    }
                    Some(_) => end_gather_walk(&mut idle, tick, &mut standing_at_fire, fresh_spell),
                    None => *idle = fresh_spell,
                }
                // 13.11 review P1: the re-plan's tick reads as the walk or the stand it starts.
                *state = idle_walk_state(*idle);
                continue;
            }
            // Its walk home's `Path` was taken (`clear_paths`, an item on the route, a dwarf in the
            // way past the patience): plan it again, round the dwarves standing now if it can.
            Idle::ToHome { .. } => {
                let goals = goal_box(&terrain, &blocked, wander.home);
                match astar(
                    &terrain,
                    &round_the_crowd(&blocked, &occupied, here),
                    here,
                    &goals,
                )
                .or_else(|| astar(&terrain, &blocked, here, &goals))
                {
                    Some(route) if !route.is_empty() => {
                        commands.entity(entity).insert(Path(route));
                    }
                    Some(_) => *idle = fresh_spell,
                    // No way back: he lives where he is now.
                    None => {
                        wander.home = here;
                        *idle = fresh_spell;
                    }
                }
                continue;
            }
            // Its stroll's `Path` was taken: the stroll is over.
            Idle::Stroll { until } => {
                *idle = Idle::Wander { until };
                continue;
            }
            Idle::Wander { until } if tick >= until => {
                let roll = idle_choice(seed.0, *id, tick) % 100;
                if roll >= 85 {
                    *idle = Idle::Nap {
                        until: tick + NAP_TICKS,
                    };
                    *state = JobState::Idle;
                    continue;
                }
                // A4: a full walk to the fire turns a gatherer into a wanderer.
                if roll >= 60 && walking_to_fire < FIRE_CAP {
                    let nearest = fires
                        .iter()
                        .filter(|fire| {
                            (fire.x - here.x).abs() <= GATHER_RANGE
                                && (fire.y - here.y).abs() <= GATHER_RANGE
                        })
                        .min_by_key(|fire| {
                            ((fire.x - here.x).abs() + (fire.y - here.y).abs(), **fire)
                        });
                    if let Some(&fire) = nearest {
                        match astar(
                            &terrain,
                            &blocked,
                            here,
                            &goal_box(&terrain, &blocked, fire),
                        ) {
                            Some(route) if route.is_empty() => {
                                *idle = Idle::ToFire { fire, waited: 0 };
                                end_gather_walk(
                                    &mut idle,
                                    tick,
                                    &mut standing_at_fire,
                                    fresh_spell,
                                );
                                *state = JobState::Idle;
                                continue;
                            }
                            Some(route) => {
                                walking_to_fire += 1;
                                commands.entity(entity).insert(Path(route));
                                *idle = Idle::ToFire { fire, waited: 0 };
                                // 13.11 review P1: the walk reads as one from its choice tick.
                                *state = JobState::Walk;
                                continue;
                            }
                            // No route inside the node budget: wander instead.
                            None => {}
                        }
                    }
                }
                *idle = fresh_spell;
            }
            Idle::Wander { .. } => {}
        }
        // 13.11 Amendment 1 (A1): beyond his leash (back from the fire, or a home spot he has not
        // reached yet) a wanderer walks home first; no wander step could take him there.
        let home = wander.home;
        if (here.x - home.x).abs() > WANDER_LEASH || (here.y - home.y).abs() > WANDER_LEASH {
            match astar(
                &terrain,
                &blocked,
                here,
                &goal_box(&terrain, &blocked, home),
            ) {
                Some(route) if !route.is_empty() => {
                    commands.entity(entity).insert(Path(route));
                    *idle = Idle::ToHome { waited: 0 };
                    continue;
                }
                // No way back (or none inside the node budget): he lives where he is now.
                _ => wander.home = here,
            }
        }
        // 13.11 Amendment 1: a stroll, a random walk of `STROLL_STEPS` cells drawn now, never
        // stepping straight back or onto a cell it already holds. (#186) Each cell's candidates are
        // A*'s own neighbours, so it takes a ramp up or down like any walk. The leash to `home` is
        // on x and y only. The order is A*'s, and the draw indexes into it, so it is a sim outcome:
        // do not reorder it.
        let steps = skewed(STROLL_STEPS, rng.0.random_range(0..=SKEW_STEPS));
        let mut route: Vec<Pos> = Vec::new();
        let mut at = here;
        for _ in 0..steps {
            let candidates: Vec<Pos> = astar_neighbours(&terrain, &blocked, at)
                .into_iter()
                // FR49: one dwarf per tile, so a tile another dwarf stands on is not a candidate.
                .filter(|p| {
                    (p.x - wander.home.x).abs() <= WANDER_LEASH
                        && (p.y - wander.home.y).abs() <= WANDER_LEASH
                        && !occupied.contains(p)
                        && *p != here
                        && !route.contains(p)
                })
                .collect();
            if candidates.is_empty() {
                break;
            }
            at = candidates[rng.0.random_range(0..candidates.len())];
            route.push(at);
        }
        // Nowhere to go: he looks again at the step pace, so one asked out of a worker's way
        // moves as soon as there is room.
        let Some((&first, rest)) = route.split_first() else {
            wander.cooldown = WANDER_REST_TICKS;
            *state = JobState::Idle;
            continue;
        };
        // The first step is taken now, so a stroll starts on the tick it is drawn.
        occupied.remove(&here);
        *pos = first;
        occupied.insert(first);
        *state = JobState::Walk;
        wander.cooldown = STEP_REST_TICKS;
        if rest.is_empty() {
            wander.cooldown += linger(seed.0, *id, tick);
        } else {
            commands.entity(entity).insert(Path(rest.to_vec()));
            if let Idle::Wander { until } = *idle {
                *idle = Idle::Stroll { until };
            }
        }
    }
}

/// 13.11 (Q4): a dwarf on an idle walk (to the fire, home, a stroll) reads as walking, between
/// its steps and while he waits on a taken cell, so a client tells the walk to the fire (`walk`)
/// from the stand by it (`idle`). Any other idle dwarf reads idle.
fn idle_walk_state(idle: Idle) -> JobState {
    if matches!(
        idle,
        Idle::ToFire { .. } | Idle::ToHome { .. } | Idle::Stroll { .. }
    ) {
        JobState::Walk
    } else {
        JobState::Idle
    }
}

/// 13.11 Amendment 1: `blocked` with every dwarf's tile but `here` closed, for a walk that plans
/// round the dwarves standing in its way.
fn round_the_crowd(blocked: &BTreeSet<Pos>, occupied: &BTreeSet<Pos>, here: Pos) -> BTreeSet<Pos> {
    let mut closed = blocked.clone();
    closed.extend(occupied.iter().copied().filter(|cell| *cell != here));
    closed
}

/// 13.11 Amendment 1: how long a dwarf lingers after a stroll ending on `tick`, in `LINGER_TICKS`.
fn linger(seed: u64, dwarf: Id, tick: u64) -> u32 {
    skewed(
        LINGER_TICKS,
        idle_choice(seed, dwarf, tick) / 100 % (SKEW_STEPS + 1),
    ) as u32
}

/// 13.11 run 3: a value in `range` from a draw `x` in `0..=SKEW_STEPS`, squared so most land near
/// the start and some far out (median at a quarter of the span). Cubed (tried first) put 35% of a
/// crowd's strolls at the 2-cell floor. Integer maths, so a sim outcome is the same on every
/// machine.
fn skewed(range: std::ops::RangeInclusive<u64>, x: u64) -> u64 {
    let span = range.end() - range.start();
    range.start() + span * x * x / (SKEW_STEPS * SKEW_STEPS)
}

/// 13.11: a gatherer's walk is over (its path ended, was given up, or it ran out of patience): it
/// holds by the fire where it stands. Seat run 5: with `FIRE_CAP` already standing there, the ring
/// is full and it starts `fresh_spell` instead. Any other activity is left as it is.
fn end_gather_walk(idle: &mut Idle, tick: u64, standing_at_fire: &mut usize, fresh_spell: Idle) {
    if matches!(idle, Idle::ToFire { .. }) {
        *idle = if *standing_at_fire < FIRE_CAP {
            *standing_at_fire += 1;
            Idle::AtFire {
                until: tick + GATHER_HOLD_TICKS,
            }
        } else {
            fresh_spell
        };
    }
}

/// The walkable cells within `WANDER_RADIUS` of `to` on its level: where an arrival's walk-in
/// (13.8) and a gatherer's walk to the fire (13.11) may end.
fn goal_box(terrain: &Terrain, blocked: &BTreeSet<Pos>, to: Pos) -> BTreeSet<Pos> {
    let mut goals = BTreeSet::new();
    for y in to.y - WANDER_RADIUS..=to.y + WANDER_RADIUS {
        for x in to.x - WANDER_RADIUS..=to.x + WANDER_RADIUS {
            let cell = Pos { x, y, z: to.z };
            if is_walkable(terrain, blocked, cell) {
                goals.insert(cell);
            }
        }
    }
    goals
}

/// Is `at` within `WANDER_RADIUS` of an arrival's `to` on its level: the walk-in is over there.
fn near_arrival_target(to: Pos, at: Pos) -> bool {
    at.z == to.z && (at.x - to.x).abs() <= WANDER_RADIUS && (at.y - to.y).abs() <= WANDER_RADIUS
}

#[derive(Resource, Default)]
struct IdAllocator {
    next: u32,
}

impl IdAllocator {
    fn allocate(&mut self) -> Id {
        let id = Id(self.next);
        self.next += 1;
        id
    }
}

pub struct World {
    ecs: EcsWorld,
    schedule: Schedule,
}

// The one assembly site intentionally receives every deterministic state component so generate
// and load cannot diverge; wrapping them solely to satisfy the argument-count lint adds no model.
#[allow(clippy::too_many_arguments)]
fn assemble(
    seed: u64,
    dims: Dims,
    tiles: Vec<Tile>,
    tick: u64,
    wander_rng: ChaCha8Rng,
    ids: IdAllocator,
    camp_origin: Pos,
    jobs: Jobs,
    designations: BTreeMap<Pos, DesignationKind>,
    zones: BTreeSet<Pos>,
    goals_completed: u32,
    arrivals: bool,
    hunger: bool,
    plants: BTreeMap<Pos, Plant>,
) -> World {
    let mut ecs = EcsWorld::new();
    ecs.insert_resource(Tick(tick));
    ecs.insert_resource(Seed(seed));
    ecs.insert_resource(WanderRng(wander_rng));
    ecs.insert_resource(ids);
    ecs.insert_resource(Camp(camp_origin));
    ecs.insert_resource(Designations(designations));
    ecs.insert_resource(Zones(zones));
    ecs.insert_resource(Plants {
        by_pos: plants,
        changed: BTreeSet::new(),
    });
    ecs.insert_resource(GoalsCompleted(goals_completed));
    ecs.insert_resource(Arrivals(arrivals));
    ecs.insert_resource(HungerOn(hunger));
    ecs.insert_resource(jobs);
    ecs.insert_resource(Terrain {
        dims,
        tiles,
        dirty: BTreeSet::new(),
        pile_ground: Mutex::default(),
        kept_failures: Mutex::default(),
    });
    let mut schedule = Schedule::default();
    schedule.add_systems(
        (
            advance_tick,
            tend_hunger,
            create_jobs,
            create_haul_jobs,
            claim_jobs,
            execute_jobs,
            tend_plants,
            settle,
            wander,
            carry_items,
            advance_goals,
            retire_meals,
            // Last, so no other system sees a half-spawned group mid-tick.
            arrive,
        )
            .chain(),
    );
    World { ecs, schedule }
}

impl World {
    /// # Panics
    ///
    /// Only worlds from `Dims::DEFAULT` to `Dims::FRESH` scale are supported. Smaller worlds panic:
    /// `dims.z <= 4` inverts the height clamp, and a footprint yielding fewer than
    /// five flat columns exhausts the spawn candidate list.
    // NOTE: worldgen supports z >= 6 and a footprint with at least 5 flat columns.
    // z == 5 collapses the height range to a single level: no variation, no ramps.
    // Small-world support arrives when a scenario test actually needs one.
    pub fn generate(seed: u64, dims: Dims) -> World {
        World::generate_with_crew(seed, dims, 5)
    }

    /// `generate` with `crew` dwarves (5 draws exactly as `generate` always has).
    ///
    /// # Panics
    ///
    /// When the camp has no walkable ground for `crew` dwarves, plus `generate`'s panics.
    pub fn generate_with_crew(seed: u64, dims: Dims, crew: usize) -> World {
        debug_assert!(dims.z >= 6, "worldgen needs dims.z >= 6, got {}", dims.z);
        debug_assert!(
            dims.x >= 3 && dims.y >= 3,
            "worldgen needs at least 5 flat columns, got {}x{}",
            dims.x,
            dims.y
        );
        let mut rng = ChaCha8Rng::seed_from_u64(seed ^ STREAM_WORLDGEN);
        let mut heights = worldgen::height_field(dims, &mut rng);
        worldgen::apply_lake(dims, &mut heights);
        worldgen::apply_ridges(dims, &mut heights);
        let mut tiles = worldgen::layered_terrain(dims, &heights);
        worldgen::place_ramps(dims, &heights, &mut tiles);
        let mut ore_rng = ChaCha8Rng::seed_from_u64(seed ^ STREAM_ORE);
        worldgen::place_ore(dims, &heights, &mut tiles, &mut ore_rng);
        let camp_origin = worldgen::camp_origin(dims, &heights);
        let mut tree_rng = ChaCha8Rng::seed_from_u64(seed ^ STREAM_TREES);
        worldgen::place_trees(dims, &heights, &mut tiles, camp_origin, &mut tree_rng);
        let mut plant_rng = ChaCha8Rng::seed_from_u64(seed ^ STREAM_PLANTS);
        let plants = worldgen::place_plants(dims, &tiles, camp_origin, &mut plant_rng);
        let mut spawn_rng = ChaCha8Rng::seed_from_u64(seed ^ STREAM_SPAWN);

        let mut world = assemble(
            seed,
            dims,
            tiles,
            0,
            ChaCha8Rng::seed_from_u64(seed ^ STREAM_WANDER),
            IdAllocator::default(),
            camp_origin,
            Jobs::default(),
            BTreeMap::new(),
            BTreeSet::new(),
            0,
            false,
            false,
            plants,
        );
        // Identity has its own stream so it never shifts a spawn position.
        let mut identity_rng = ChaCha8Rng::seed_from_u64(seed ^ STREAM_IDENTITY);
        let mut names = DwarfName::ALL;
        let mut colours = DwarfColour::ALL;
        names.shuffle(&mut identity_rng);
        colours.shuffle(&mut identity_rng);
        // NOTE: past 16 names a base name repeats, and past 5 colours a colour does; colours stay
        // free. The epithet makes the FULL name unique: each dwarf draws uniformly from the
        // epithets not yet used with its base name, after the shuffles so crew-5 draws never move.
        // 16 x 16 = 256 full names, so a crew past that would run out (the cap is 200).
        let names: Vec<DwarfName> = names.into_iter().cycle().take(crew).collect();
        let colours: Vec<DwarfColour> = colours.into_iter().cycle().take(crew).collect();
        let mut used: BTreeSet<(DwarfName, Epithet)> = BTreeSet::new();
        let identities: Vec<Identity> = (0..crew)
            .map(|i| {
                let free: Vec<Epithet> = Epithet::ALL
                    .into_iter()
                    .filter(|&epithet| !used.contains(&(names[i], epithet)))
                    .collect();
                let epithet = *free
                    .choose(&mut identity_rng)
                    .expect("a crew past 256 runs out of full names");
                used.insert((names[i], epithet));
                Identity {
                    name: names[i],
                    epithet,
                    colour: colours[i],
                }
            })
            .collect();
        // Professions have their own stream too, so they never shift a spawn or an identity.
        let mut profession_rng = ChaCha8Rng::seed_from_u64(seed ^ STREAM_PROFESSION);
        let mut professions: Vec<Profession> = [
            Profession::Miner,
            Profession::Miner,
            Profession::Hauler,
            Profession::Hauler,
            Profession::Woodcutter,
        ]
        .into_iter()
        .cycle()
        .take(crew)
        .collect();
        // NOTE: a crew of 3 or 4 takes the first of [M, H, W, M] so every trade is held (FR56); a
        // crew below 3 cannot hold all three and keeps the 5-cycle (simd refuses it).
        if (3..5).contains(&crew) {
            professions = [
                Profession::Miner,
                Profession::Hauler,
                Profession::Woodcutter,
                Profession::Miner,
            ][..crew]
                .to_vec();
        }
        professions.shuffle(&mut profession_rng);
        world.spawn_dwarves(camp_origin, &mut spawn_rng, identities, professions);
        world.spawn_emitters(camp_origin);
        world
    }

    /// `generate_with_crew` with arrivals on (13.8): a group of 5-20 walks in from the valley edge
    /// every `ARRIVAL_PERIOD` ticks until the crew reaches `CREW_CAP`.
    pub fn generate_with_arrivals(seed: u64, dims: Dims, crew: usize) -> World {
        let mut world = World::generate_with_crew(seed, dims, crew);
        world.ecs.resource_mut::<Arrivals>().0 = true;
        world
    }

    /// This world with hunger on (13.10): each dwarf starts at its staggered `start_hunger`, and
    /// every later arrival does too.
    pub fn with_hunger(mut self) -> World {
        self.ecs.resource_mut::<HungerOn>().0 = true;
        let seed = self.seed();
        let dwarves: Vec<(Entity, Id)> = self
            .ecs
            .iter_entities()
            .filter(|entity| entity.contains::<Dwarf>())
            .filter_map(|entity| Some((entity.id(), *entity.get::<Id>()?)))
            .collect();
        for (entity, id) in dwarves {
            self.ecs
                .entity_mut(entity)
                .insert(Hunger(start_hunger(seed, id)));
        }
        self
    }

    /// Dwarves still walking in from the edge (13.8).
    pub fn arriving_count(&self) -> usize {
        self.ecs
            .iter_entities()
            .filter(|entity| entity.contains::<Arriving>())
            .count()
    }

    pub fn to_save(&self) -> SaveState {
        let terrain = self.ecs.resource::<Terrain>();
        let mut dwarves: Vec<_> = self
            .ecs
            .iter_entities()
            .filter(|entity| entity.contains::<Dwarf>())
            // NOTE: a `Dwarf` missing any of these components is skipped rather than reported, so
            // it would vanish from the save silently. All three construction sites (`spawn_dwarf`,
            // which the embark spawn and `arrive` share, and `from_save`) attach the whole set
            // together, so that cannot happen today; a story that spawns dwarves a fourth way must
            // keep the set intact.
            .filter_map(|entity| {
                let wander = entity.get::<Wander>()?;
                let current_job = entity.get::<CurrentJob>()?;
                let carrying = entity.get::<Carrying>()?;
                let hunger = entity.get::<Hunger>()?;
                let idle = entity.get::<Idle>()?;
                Some(SavedDwarf {
                    id: entity.get::<Id>()?.0,
                    pos: *entity.get::<Pos>()?,
                    state: *entity.get::<JobState>()?,
                    home: wander.home,
                    cooldown: wander.cooldown,
                    current_job: current_job.0.map(|job| job.0),
                    work_progress: entity
                        .get::<WorkProgress>()
                        .map(|progress| progress.0)
                        .unwrap_or(0),
                    carrying: carrying.0,
                    identity: *entity.get::<Identity>()?,
                    profession: *entity.get::<Profession>()?,
                    path: entity
                        .get::<Path>()
                        .map(|path| path.0.clone())
                        .unwrap_or_default(),
                    clearing: entity.get::<Clearing>().map(|clear| SavedClearing {
                        item: clear.item,
                        landing: clear.landing,
                        drop_from: clear.drop_from,
                    }),
                    squeeze: entity.get::<Squeeze>().map(|squeeze| SavedSqueeze {
                        blocker: squeeze.blocker.0,
                        since: squeeze.since,
                        last: squeeze.last,
                    }),
                    arriving: entity.get::<Arriving>().map(|arriving| SavedArriving {
                        to: arriving.to,
                        waited: arriving.waited,
                    }),
                    hunger: hunger.0,
                    idle: *idle,
                })
            })
            .collect();
        dwarves.sort_by_key(|dwarf| dwarf.id);
        let jobs = self.jobs();
        let job_resource = self.ecs.resource::<Jobs>();
        let kinds: BTreeMap<Id, ItemKind> = self.item_kinds().into_iter().collect();
        let counts: BTreeMap<Id, u32> = self.item_counts().into_iter().collect();
        let items = self
            .items()
            .into_iter()
            .map(|(id, pos)| (id.0, pos, kinds[&id], counts[&id]))
            .collect();
        let emitters = self
            .emitters()
            // NOTE: like dwarves, an emitter missing Id or Pos is silently skipped by this
            // filter_map. Both construction sites attach Emitter, Id and Pos together.
            .into_iter()
            .map(|(id, pos, light)| (id.0, pos, light))
            .collect();

        SaveState {
            seed: self.seed(),
            tick: self.tick(),
            dims: terrain.dims,
            tiles: terrain.tiles.clone(),
            wander_rng: self.ecs.resource::<WanderRng>().0.clone(),
            next_id: self.ecs.resource::<IdAllocator>().next,
            camp_origin: self.camp_origin(),
            dwarves,
            designations: self.designations(),
            zones: self.zones(),
            jobs,
            next_job_id: job_resource.next_id,
            items,
            emitters,
            goals_completed: self.ecs.resource::<GoalsCompleted>().0,
            arrivals: self.ecs.resource::<Arrivals>().0,
            hunger: self.ecs.resource::<HungerOn>().0,
            plants: self
                .ecs
                .resource::<Plants>()
                .by_pos
                .iter()
                .map(|(pos, plant)| (*pos, plant.ripe_at))
                .collect(),
        }
    }

    pub fn from_save(save: SaveState) -> World {
        let SaveState {
            seed,
            tick,
            dims,
            tiles,
            wander_rng,
            next_id,
            camp_origin,
            dwarves,
            designations,
            zones,
            jobs,
            next_job_id,
            items,
            emitters,
            goals_completed,
            arrivals,
            hunger,
            plants,
        } = save;
        let mut job_resource = Jobs {
            next_id: next_job_id,
            ..Jobs::default()
        };
        for job in jobs {
            let inserted = job_resource.insert(job);
            debug_assert!(
                inserted,
                "validated saves have unique job ids, unique tile targets and unique haul items"
            );
        }
        let mut world = assemble(
            seed,
            dims,
            tiles,
            tick,
            wander_rng,
            IdAllocator { next: next_id },
            camp_origin,
            job_resource,
            designations.into_iter().collect(),
            zones.into_iter().collect(),
            goals_completed,
            arrivals,
            hunger,
            plants
                .into_iter()
                .map(|(pos, ripe_at)| (pos, Plant { ripe_at }))
                .collect(),
        );
        for dwarf in dwarves {
            let current_job = dwarf.current_job.map(JobId);
            let entity = world
                .ecs
                .spawn((
                    Dwarf,
                    Id(dwarf.id),
                    dwarf.pos,
                    dwarf.state,
                    Wander {
                        home: dwarf.home,
                        cooldown: dwarf.cooldown,
                    },
                    CurrentJob(current_job),
                    Carrying(dwarf.carrying),
                    Hunger(dwarf.hunger),
                    dwarf.idle,
                    dwarf.identity,
                    dwarf.profession,
                ))
                .id();
            if current_job.is_some() {
                world
                    .ecs
                    .entity_mut(entity)
                    .insert(WorkProgress(dwarf.work_progress));
            }
            if !dwarf.path.is_empty() {
                world.ecs.entity_mut(entity).insert(Path(dwarf.path));
            }
            if let Some(clear) = dwarf.clearing {
                world.ecs.entity_mut(entity).insert(Clearing {
                    item: clear.item,
                    landing: clear.landing,
                    drop_from: clear.drop_from,
                });
            }
            if let Some(squeeze) = dwarf.squeeze {
                world.ecs.entity_mut(entity).insert(Squeeze {
                    blocker: Id(squeeze.blocker),
                    since: squeeze.since,
                    last: squeeze.last,
                });
            }
            if let Some(saved) = dwarf.arriving {
                world.ecs.entity_mut(entity).insert(Arriving {
                    to: saved.to,
                    waited: saved.waited,
                });
            }
        }
        for (id, pos, kind, count) in items {
            world.ecs.spawn((Item(kind), ItemCount(count), Id(id), pos));
        }
        for (id, pos, light) in emitters {
            world.ecs.spawn((Emitter(light), Id(id), pos));
        }
        world
    }

    pub fn dims(&self) -> Dims {
        self.ecs.resource::<Terrain>().dims
    }

    pub fn seed(&self) -> u64 {
        self.ecs.resource::<Seed>().0
    }

    pub fn tick(&self) -> u64 {
        self.ecs.resource::<Tick>().0
    }

    pub fn camp_origin(&self) -> Pos {
        self.ecs.resource::<Camp>().0
    }

    pub fn step(&mut self) {
        self.schedule.run(&mut self.ecs);
        debug_assert!(
            {
                let mut stood_on = BTreeSet::new();
                self.ecs
                    .iter_entities()
                    .filter(|entity| entity.contains::<Dwarf>())
                    .filter_map(|entity| entity.get::<Pos>().copied())
                    .all(|pos| stood_on.insert(pos))
            },
            "two dwarves share a tile after tick {}",
            self.tick()
        );
    }

    /// Flat row-major: index = x + y*dims.x + z*dims.x*dims.y
    pub fn tiles(&self) -> &[Tile] {
        &self.ecs.resource::<Terrain>().tiles
    }

    pub fn tile(&self, p: Pos) -> Option<Tile> {
        self.ecs.resource::<Terrain>().tile(p)
    }

    pub fn set_tile(&mut self, p: Pos, tile: Tile) -> bool {
        let changed = self.ecs.resource_mut::<Terrain>().set_tile(p, tile);
        if changed {
            clear_paths(&mut self.ecs);
        }
        changed
    }

    pub fn drain_dirty(&mut self) -> Vec<(Pos, Tile)> {
        self.ecs.resource_mut::<Terrain>().drain_dirty()
    }

    /// Every plant with whether it is ripe now, ascending by `Pos`.
    pub fn plants(&self) -> Vec<(Pos, bool)> {
        let tick = self.tick();
        self.ecs
            .resource::<Plants>()
            .by_pos
            .iter()
            .map(|(pos, plant)| (*pos, tick >= plant.ripe_at))
            .collect()
    }

    /// The plants that changed since the last call, ascending by `Pos`: `Some(ripe)`, or `None`
    /// when the plant is gone. The twin of `drain_dirty`.
    pub fn drain_plant_changes(&mut self) -> Vec<(Pos, Option<bool>)> {
        let tick = self.tick();
        let plants = &mut *self.ecs.resource_mut::<Plants>();
        std::mem::take(&mut plants.changed)
            .into_iter()
            .map(|pos| {
                (
                    pos,
                    plants.by_pos.get(&pos).map(|plant| tick >= plant.ripe_at),
                )
            })
            .collect()
    }

    /// One player's stockpile drag, which is several rects over uneven ground. It is refused only
    /// when no rect in it holds a valid cell: a drag that zones the ring around the campfire has
    /// not been refused just because the fire's own cell was left alone in one of its rects.
    ///
    /// NOTE: the refusal names the drag's bounding box, which can span levels; nothing reads the
    /// rect beyond the command it names.
    pub fn place_stockpile(&mut self, rects: &[Rect]) -> Option<Refusal> {
        let mut refused = 0;
        for rect in rects {
            if self
                .apply_command(SimCommand::PlaceStockpile { rect: *rect })
                .is_some()
            {
                refused += 1;
            }
        }
        let first = rects.first()?;
        (refused == rects.len()).then(|| Refusal::PlaceStockpile {
            rect: rects.iter().fold(*first, |bounds, rect| Rect {
                min: Pos {
                    x: bounds.min.x.min(rect.min.x.min(rect.max.x)),
                    y: bounds.min.y.min(rect.min.y.min(rect.max.y)),
                    z: bounds.min.z.min(rect.min.z.min(rect.max.z)),
                },
                max: Pos {
                    x: bounds.max.x.max(rect.min.x.max(rect.max.x)),
                    y: bounds.max.y.max(rect.min.y.max(rect.max.y)),
                    z: bounds.max.z.max(rect.min.z.max(rect.max.z)),
                },
            }),
        })
    }

    /// AD-10: `simd` calls this at loop-iteration start, in arrival order, including while
    /// paused. Designation intake changes marks only; it is not world advancement.
    // NOTE: command ordering is explicit at the call site rather than enforced by `.chain()`.
    pub fn apply_command(&mut self, command: SimCommand) -> Option<Refusal> {
        // Before the rect prelude: this command carries no rect.
        if let SimCommand::SetProfession { dwarf, profession } = command {
            return self.set_profession(dwarf, profession);
        }
        let dims = self.dims();
        let rect = match command {
            SimCommand::Designate { rect, .. }
            | SimCommand::CancelDesignation { rect }
            | SimCommand::PlaceStockpile { rect }
            | SimCommand::RemoveStockpile { rect } => rect,
            SimCommand::SetProfession { .. } => {
                unreachable!("dispatched before the rect prelude")
            }
        };
        let min = Pos {
            x: rect.min.x.min(rect.max.x),
            y: rect.min.y.min(rect.max.y),
            z: rect.min.z.min(rect.max.z),
        };
        let max = Pos {
            x: rect.min.x.max(rect.max.x),
            y: rect.min.y.max(rect.max.y),
            z: rect.min.z.max(rect.max.z),
        };
        if max.x < 0
            || max.y < 0
            || max.z < 0
            || min.x >= dims.x as i32
            || min.y >= dims.y as i32
            || min.z >= dims.z as i32
        {
            return match command {
                SimCommand::PlaceStockpile { rect } => Some(Refusal::PlaceStockpile { rect }),
                _ => None,
            };
        }
        let min = Pos {
            x: min.x.max(0),
            y: min.y.max(0),
            z: min.z.max(0),
        };
        let max = Pos {
            x: max.x.min(dims.x as i32 - 1),
            y: max.y.min(dims.y as i32 - 1),
            z: max.z.min(dims.z as i32 - 1),
        };

        let positions = || {
            (min.z..=max.z).flat_map(move |z| {
                (min.y..=max.y).flat_map(move |y| (min.x..=max.x).map(move |x| Pos { x, y, z }))
            })
        };
        match command {
            SimCommand::Designate { kind, rect } => {
                let emitter_tiles: BTreeSet<Pos> =
                    self.emitters().into_iter().map(|(_, pos, _)| pos).collect();
                let workable: Vec<_> = {
                    let terrain = self.ecs.resource::<Terrain>();
                    let is_tree = |pos: Pos| {
                        matches!(
                            terrain.tile(pos),
                            Some(Tile::Solid(Material::TreeTrunk | Material::TreeFoliage))
                        )
                    };
                    match kind {
                        // 13.9 Q12: a ripe bush whose cell is in the rect or directly above a cell
                        // of it (a drag on the ground reaches the bush on it), marked on its own
                        // cell. A growing bush and bare ground take no mark.
                        DesignationKind::Forage => {
                            let tick = self.tick();
                            let plants = &self.ecs.resource::<Plants>().by_pos;
                            let designations = &self.ecs.resource::<Designations>().0;
                            let ripe = |cell: &Pos| {
                                plants.get(cell).is_some_and(|plant| tick >= plant.ripe_at)
                            };
                            positions()
                                .flat_map(|pos| {
                                    [
                                        pos,
                                        Pos {
                                            z: pos.z + 1,
                                            ..pos
                                        },
                                    ]
                                })
                                .filter(ripe)
                                // A channel already marked on the cell keeps it.
                                .filter(|cell| {
                                    designations
                                        .get(cell)
                                        .is_none_or(|kind| *kind == DesignationKind::Forage)
                                })
                                .collect::<BTreeSet<_>>()
                                .into_iter()
                                .collect()
                        }
                        // One mark per distinct tree base, in ascending order.
                        DesignationKind::Cut => positions()
                            .filter_map(|pos| tree_of(terrain, pos).map(|(base, _)| base))
                            .collect::<BTreeSet<_>>()
                            .into_iter()
                            .collect(),
                        _ => positions()
                            .filter(|pos| match kind {
                                DesignationKind::Dig => {
                                    matches!(
                                        terrain.tile(*pos),
                                        Some(Tile::Solid(_) | Tile::Ramp(_))
                                    ) && !is_tree(*pos)
                                        && !emitter_tiles.contains(&Pos {
                                            z: pos.z + 1,
                                            ..*pos
                                        })
                                }
                                DesignationKind::Channel => {
                                    terrain.is_standable(*pos)
                                        && !is_tree(Pos {
                                            z: pos.z - 1,
                                            ..*pos
                                        })
                                }
                                DesignationKind::Cut | DesignationKind::Forage => {
                                    unreachable!("handled above")
                                }
                            })
                            // 12.10b: a channel's step opens two cells down (D2: none at z < 2) and
                            // never under a fire (D3, #188).
                            .filter(|pos| {
                                kind != DesignationKind::Channel
                                    || (pos.z >= 2 && !emitter_tiles.contains(pos))
                            })
                            .collect(),
                    }
                };
                let mut designations = self.ecs.resource_mut::<Designations>();
                let mut applied = 0;
                for pos in workable {
                    if designations.0.len() >= MAX_DESIGNATIONS
                        && !designations.0.contains_key(&pos)
                    {
                        continue;
                    }
                    designations.0.insert(pos, kind);
                    applied += 1;
                }
                if applied == 0 {
                    return Some(Refusal::Designate { kind, rect });
                }
            }
            SimCommand::CancelDesignation { .. } => {
                let targets: BTreeSet<_> = positions().collect();
                {
                    let mut designations = self.ecs.resource_mut::<Designations>();
                    for pos in &targets {
                        designations.0.remove(pos);
                    }
                }
                // A cut mark sits at its tree's base, which a surface-following clear drag never
                // reaches: the rect also cancels a mark whose tree has any tile in it.
                let cut_bases: Vec<Pos> = {
                    let terrain = self.ecs.resource::<Terrain>();
                    self.ecs
                        .resource::<Designations>()
                        .0
                        .iter()
                        .filter(|(_, kind)| **kind == DesignationKind::Cut)
                        .filter(|(base, _)| {
                            tree_of(terrain, **base).is_some_and(|(_, tiles)| {
                                tiles.iter().any(|tile| targets.contains(tile))
                            })
                        })
                        .map(|(base, _)| *base)
                        .collect()
                };
                // 13.9: a forage mark sits on its bush's own cell, which a clear drag on the
                // ground below never reaches: the rect also cancels a mark directly above it.
                let forage_marks: Vec<Pos> = self
                    .ecs
                    .resource::<Designations>()
                    .0
                    .iter()
                    .filter(|(_, kind)| **kind == DesignationKind::Forage)
                    .filter(|(mark, _)| {
                        targets.contains(&Pos {
                            z: mark.z - 1,
                            ..**mark
                        })
                    })
                    .map(|(mark, _)| *mark)
                    .collect();
                let cut_bases: Vec<Pos> = cut_bases.into_iter().chain(forage_marks).collect();
                let mut targets = targets;
                {
                    let mut designations = self.ecs.resource_mut::<Designations>();
                    for base in cut_bases {
                        designations.0.remove(&base);
                        targets.insert(base);
                    }
                }
                // Tile jobs only. A haul job's `target` is the stone's position when the job was
                // created and is stale the moment it is picked up, so matching cancel rects
                // against it would drop a haul the player never cancelled — and haul jobs are
                // never dropped (FR8, AC6).
                let job_ids: BTreeSet<_> = self
                    .ecs
                    .resource::<Jobs>()
                    .iter()
                    .filter(|job| {
                        matches!(
                            job.kind,
                            JobKind::Dig | JobKind::Channel | JobKind::Cut | JobKind::Forage
                        )
                    })
                    .filter(|job| targets.contains(&job.target))
                    .map(|job| job.id)
                    .collect();
                {
                    let mut jobs = self.ecs.resource_mut::<Jobs>();
                    for job_id in &job_ids {
                        jobs.remove(*job_id);
                    }
                }
                let holders: Vec<_> = self
                    .ecs
                    .iter_entities()
                    .filter(|entity| {
                        entity
                            .get::<CurrentJob>()
                            .and_then(|current| current.0)
                            .is_some_and(|job_id| job_ids.contains(&job_id))
                    })
                    .map(|entity| entity.id())
                    .collect();
                for entity in holders {
                    release_claim(&mut self.ecs, entity);
                }
            }
            SimCommand::PlaceStockpile { .. } => {
                let blocked = blocked_cells(self.emitters().iter().map(|(_, pos, _)| pos));
                let standable: Vec<_> = {
                    let terrain = self.ecs.resource::<Terrain>();
                    positions()
                        .filter(|pos| is_walkable(terrain, &blocked, *pos))
                        .collect()
                };
                if standable.is_empty() {
                    return Some(Refusal::PlaceStockpile { rect });
                }
                let mut zones = self.ecs.resource_mut::<Zones>();
                zones.0.extend(standable);
            }
            SimCommand::RemoveStockpile { .. } => {
                let mut zones = self.ecs.resource_mut::<Zones>();
                for pos in positions() {
                    zones.0.remove(&pos);
                }
            }
            SimCommand::SetProfession { .. } => {
                unreachable!("dispatched before the rect prelude")
            }
        }
        // 13.10: berries a removed stockpile leaves, or a bush just marked, are no meal, and a
        // save taken now must not hold one. Nothing to do without a meal under way.
        retire_meals(&mut self.ecs);
        None
    }

    fn set_profession(&mut self, dwarf: Id, profession: Profession) -> Option<Refusal> {
        let Some(entity) = self
            .ecs
            .iter_entities()
            .find(|entity| entity.contains::<Dwarf>() && entity.get::<Id>() == Some(&dwarf))
            .map(|entity| entity.id())
        else {
            return Some(Refusal::SetProfession { dwarf });
        };
        if self.ecs.get::<Profession>(entity) == Some(&profession) {
            return None;
        }
        // NOTE: an emptied trade is allowed (12.6 Task 0.2); no last-of-trade refusal.
        self.ecs.entity_mut(entity).insert(profession);
        let held = self
            .ecs
            .get::<CurrentJob>(entity)
            .and_then(|current| current.0)
            .and_then(|job_id| {
                self.ecs
                    .resource::<Jobs>()
                    .iter()
                    .find(|job| job.id == job_id)
            })
            .copied();
        // A held job is always of the old trade, so a changed trade lets go of it. Not
        // `retry_claim`: the job did not fail, and a cooldown would delay the right-trade claim.
        // NOTE: the released job's `WorkProgress` is lost; the next miner starts the dig from 0.
        // A meal names no trade (`None`), so a trade change never takes a dwarf off his meal.
        if held.is_some_and(|job| trade(job.kind).is_some_and(|needed| needed != profession)) {
            release_claim(&mut self.ecs, entity);
        }
        None
    }

    /// Sorted ascending by `Pos`.
    pub fn designations(&self) -> Vec<(Pos, DesignationKind)> {
        self.ecs
            .resource::<Designations>()
            .0
            .iter()
            .map(|(&pos, &kind)| (pos, kind))
            .collect()
    }

    /// The goal chain, in order, with progress read live: the STORED count of each goal's kind
    /// (3.3's rule). `completed` is decided at the end of each tick (`advance_goals`) and is sticky.
    // NOTE: while the daemon is paused nothing ticks, so a pile placed over enough logs reads
    // `10/10` here and stays uncompleted until the next tick (12.12 D1).
    pub fn goals(&self) -> Vec<Goal> {
        let stored = stored_by_kind(&self.ecs);
        let done = self.ecs.resource::<GoalsCompleted>().0 as usize;
        GOALS
            .iter()
            .enumerate()
            .map(|(i, &(kind, target))| Goal {
                kind,
                target,
                progress: stored.get(&kind).copied().unwrap_or(0),
                completed: i < done,
            })
            .collect()
    }

    /// How many items are STORED by 3.3's rule (`split_stored`, the goals' rule): uncarried, on a
    /// stockpile tile, one per tile.
    pub fn stored_count(&self) -> usize {
        split_stored(&self.ecs).0.len()
    }

    /// The berries in the stored items (`stored_count`'s rule), each item counting its `count`:
    /// the bench's `food=`.
    pub fn stored_berries_count(&self) -> usize {
        let stored = split_stored(&self.ecs).0;
        let counts: BTreeMap<Id, u32> = self.item_counts().into_iter().collect();
        self.item_kinds()
            .into_iter()
            .filter(|(id, kind)| *kind == ItemKind::Berries && stored.contains(&id.0))
            .map(|(id, _)| counts[&id] as usize)
            .sum()
    }

    /// Sorted ascending by `Pos`.
    pub fn zones(&self) -> Vec<Pos> {
        self.ecs.resource::<Zones>().0.iter().copied().collect()
    }

    /// Sorted ascending by `JobId`.
    pub fn jobs(&self) -> Vec<Job> {
        self.ecs.resource::<Jobs>().iter().copied().collect()
    }

    /// Sorted ascending by dwarf `Id`.
    pub fn claims(&self) -> Vec<(Id, Option<JobId>)> {
        let mut claims: Vec<_> = self
            .ecs
            .iter_entities()
            .filter(|entity| entity.contains::<Dwarf>())
            .filter_map(|entity| Some((*entity.get::<Id>()?, entity.get::<CurrentJob>()?.0)))
            .collect();
        claims.sort_by_key(|(id, _)| *id);
        claims
    }

    /// Sorted ascending by dwarf `Id`. A sibling reader to `claims()` and `items()`, so carried
    /// state stays out of `dwarves()` and the clients need no new arm. (`dwarves()` itself is a
    /// four-tuple since 6.2 added the uniform lantern; the split this comment describes is about
    /// what belongs in a sibling reader, not about that tuple's width.)
    pub fn carrying(&self) -> Vec<(Id, Option<u32>)> {
        let mut carrying: Vec<_> = self
            .ecs
            .iter_entities()
            .filter(|entity| entity.contains::<Dwarf>())
            .filter_map(|entity| Some((*entity.get::<Id>()?, entity.get::<Carrying>()?.0)))
            .collect();
        carrying.sort_by_key(|(id, _)| *id);
        carrying
    }

    /// Miners currently clearing an item while retaining their dig or channel claim: from the start
    /// of the lift run to the set-down (D7). Not while he walks to the stone empty-handed.
    pub fn clearing(&self) -> Vec<(Id, u32)> {
        let mut clearing: Vec<_> = self
            .ecs
            .iter_entities()
            .filter(|entity| entity.contains::<Dwarf>())
            .filter_map(|entity| {
                let item = entity.get::<Clearing>()?.item;
                let lifting = *entity.get::<JobState>()? == JobState::Work;
                let carrying = entity.get::<Carrying>()?.0 == Some(item);
                (lifting || carrying).then_some((*entity.get::<Id>()?, item))
            })
            .collect();
        clearing.sort_by_key(|(id, _)| *id);
        clearing
    }

    /// Sorted ascending by dwarf `Id`. A sibling reader like `carrying()`; `dwarves()` stays as is.
    pub fn identities(&self) -> Vec<(Id, Identity)> {
        let mut identities: Vec<_> = self
            .ecs
            .iter_entities()
            .filter(|entity| entity.contains::<Dwarf>())
            .filter_map(|entity| Some((*entity.get::<Id>()?, *entity.get::<Identity>()?)))
            .collect();
        identities.sort_by_key(|(id, _)| *id);
        identities
    }

    /// Sorted ascending by dwarf `Id`. A sibling reader like `identities()`.
    pub fn professions(&self) -> Vec<(Id, Profession)> {
        let mut professions: Vec<_> = self
            .ecs
            .iter_entities()
            .filter(|entity| entity.contains::<Dwarf>())
            .filter_map(|entity| Some((*entity.get::<Id>()?, *entity.get::<Profession>()?)))
            .collect();
        professions.sort_by_key(|(id, _)| *id);
        professions
    }

    /// Sorted ascending by dwarf `Id` (13.10): ticks since each dwarf last ate. 0 for good while
    /// the setting is off.
    pub fn hunger(&self) -> Vec<(Id, u32)> {
        let mut hunger: Vec<_> = self
            .ecs
            .iter_entities()
            .filter(|entity| entity.contains::<Dwarf>())
            .filter_map(|entity| Some((*entity.get::<Id>()?, entity.get::<Hunger>()?.0)))
            .collect();
        hunger.sort_by_key(|(id, _)| *id);
        hunger
    }

    /// Sorted ascending by dwarf `Id`: hunger at or past `EAT_AT`.
    pub fn hungry(&self) -> Vec<(Id, bool)> {
        self.hunger()
            .into_iter()
            .map(|(id, hunger)| (id, hunger >= EAT_AT))
            .collect()
    }

    /// Sorted ascending by dwarf `Id`: the misery rule (`miserable`), the one the claim reads.
    pub fn miserable(&self) -> Vec<(Id, bool)> {
        self.hunger()
            .into_iter()
            .map(|(id, hunger)| (id, miserable(hunger)))
            .collect()
    }

    /// 13.11: every dwarf's idle activity, sorted by `Id` like `hungry()`. A job holder's is a
    /// fresh `Wander` spell.
    pub fn idle(&self) -> Vec<(Id, Idle)> {
        let mut idle: Vec<(Id, Idle)> = self
            .ecs
            .iter_entities()
            .filter(|entity| entity.contains::<Dwarf>())
            .filter_map(|entity| Some((*entity.get::<Id>()?, *entity.get::<Idle>()?)))
            .collect();
        idle.sort_by_key(|(id, _)| *id);
        idle
    }

    /// The world's hunger setting (13.10).
    pub fn hunger_on(&self) -> bool {
        self.ecs.resource::<HungerOn>().0
    }

    /// Sorted ascending by `Id`.
    pub fn items(&self) -> Vec<(Id, Pos)> {
        let mut items: Vec<_> = self
            .ecs
            .iter_entities()
            .filter(|entity| entity.contains::<Item>())
            .filter_map(|entity| Some((*entity.get::<Id>()?, *entity.get::<Pos>()?)))
            .collect();
        items.sort_by_key(|(id, _)| *id);
        items
    }

    /// Sorted ascending by `Id`. A sibling reader to `items()`, which keeps its signature.
    pub fn item_kinds(&self) -> Vec<(Id, ItemKind)> {
        let mut kinds: Vec<_> = self
            .ecs
            .iter_entities()
            .filter(|entity| entity.contains::<Item>())
            .filter_map(|entity| Some((*entity.get::<Id>()?, entity.get::<Item>()?.0)))
            .collect();
        kinds.sort_by_key(|(id, _)| *id);
        kinds
    }

    /// Sorted ascending by `Id`. Every item has a count: 1, unless it is a berries load.
    pub fn item_counts(&self) -> Vec<(Id, u32)> {
        let mut counts: Vec<_> = self
            .ecs
            .iter_entities()
            .filter(|entity| entity.contains::<Item>())
            .filter_map(|entity| {
                let count = entity.get::<ItemCount>().map_or(1, |count| count.0);
                Some((*entity.get::<Id>()?, count))
            })
            .collect();
        counts.sort_by_key(|(id, _)| *id);
        counts
    }

    /// Sorted ascending by `Id`.
    pub fn emitters(&self) -> Vec<(Id, Pos, LightKind)> {
        let mut emitters: Vec<_> = self
            .ecs
            .iter_entities()
            .filter_map(|entity| {
                let emitter = entity.get::<Emitter>()?;
                Some((*entity.get::<Id>()?, *entity.get::<Pos>()?, emitter.0))
            })
            .collect();
        emitters.sort_by_key(|(id, ..)| *id);
        emitters
    }

    /// Sorted ascending by `Id` — stable order is required by AD-7.
    // NOTE: `DWARF_LIGHT` is a uniform property, not saved per-dwarf state, until lanterns can be
    // dropped. `carrying()` remains the sibling reader for the one mutable dwarf property.
    pub fn dwarves(&self) -> Vec<(Id, Pos, JobState, LightKind)> {
        let mut dwarves: Vec<_> = self
            .ecs
            .iter_entities()
            .filter(|entity| entity.contains::<Dwarf>())
            .filter_map(|entity| {
                Some((
                    *entity.get::<Id>()?,
                    *entity.get::<Pos>()?,
                    *entity.get::<JobState>()?,
                    DWARF_LIGHT,
                ))
            })
            .collect();
        dwarves.sort_by_key(|(id, ..)| *id);
        dwarves
    }

    fn spawn_dwarves(
        &mut self,
        camp: Pos,
        rng: &mut ChaCha8Rng,
        identities: Vec<Identity>,
        professions: Vec<Profession>,
    ) {
        let crew = identities.len();
        let emitter_positions: BTreeSet<_> = camp_emitters(camp)
            .into_iter()
            .map(|(pos, _)| pos)
            .collect();
        let mut candidates = {
            let terrain = self.ecs.resource::<Terrain>();
            let mut candidates = Vec::new();
            let radius = worldgen::CAMP_RADIUS as i32;
            for y in camp.y - radius..=camp.y + radius {
                for x in camp.x - radius..=camp.x + radius {
                    let pos = Pos { x, y, z: camp.z };
                    if terrain.is_standable(pos) && !emitter_positions.contains(&pos) {
                        candidates.push(pos);
                    }
                }
            }
            // A crew the ring cannot hold takes the first `crew` cells of a breadth-first walk
            // from the camp, so the ring widens over the camp's own ground, ramps included.
            if candidates.len() < crew {
                candidates.clear();
                let mut seen = BTreeSet::from([camp]);
                let mut queue = VecDeque::from([camp]);
                'walk: while let Some(cell) = queue.pop_front() {
                    for next in astar_neighbours(terrain, &emitter_positions, cell) {
                        if seen.insert(next) {
                            candidates.push(next);
                            queue.push_back(next);
                            if candidates.len() == crew {
                                break 'walk;
                            }
                        }
                    }
                }
                assert!(
                    candidates.len() >= crew,
                    "no walkable ground near the camp for {crew} dwarves"
                );
            }
            candidates
        };

        // 13.11 review D4 (P13): the embark crew gets its own home spots round the camp, as
        // arrivals do (A2 as drafted). The emitters are spawned after the crew, so their cells
        // are closed here by hand.
        let from_camp = reach_from(
            self.ecs.resource::<Terrain>(),
            &blocked_cells(emitter_positions.iter()),
            camp,
        );
        let seed = self.ecs.resource::<Seed>().0;
        for (identity, profession) in identities.into_iter().zip(professions) {
            let candidate = rng.random_range(0..candidates.len());
            let pos = candidates.swap_remove(candidate);
            // 13.11 (#227): the spawn cell is home where the world has no room for the ring.
            // Homed on the camp, a spill spawn outside WANDER_RADIUS had no legal step, and from
            // crew 100 up no idle dwarf moved.
            let dwarf = spawn_dwarf(&mut self.ecs, pos, pos, identity, profession);
            let id = *self.ecs.get::<Id>(dwarf).expect("every dwarf has an id");
            if let Some(home) = home_spot(seed, id, camp, &from_camp) {
                self.ecs
                    .get_mut::<Wander>(dwarf)
                    .expect("every dwarf wanders")
                    .home = home;
            }
        }
    }

    fn spawn_emitters(&mut self, camp: Pos) {
        for (pos, light) in camp_emitters(camp) {
            let id = self.ecs.resource_mut::<IdAllocator>().allocate();
            self.ecs.spawn((Emitter(light), id, pos));
        }
    }
}

/// The one dwarf bundle, for the embark spawn and for `arrive`.
fn spawn_dwarf(
    ecs: &mut EcsWorld,
    pos: Pos,
    home: Pos,
    identity: Identity,
    profession: Profession,
) -> Entity {
    let id = ecs.resource_mut::<IdAllocator>().allocate();
    // 13.10: an arrival into a hungry world starts staggered, like the embark crew.
    let hunger = if ecs.resource::<HungerOn>().0 {
        start_hunger(ecs.resource::<Seed>().0, id)
    } else {
        0
    };
    ecs.spawn((
        Dwarf,
        id,
        pos,
        JobState::Idle,
        Wander {
            home,
            // Staggers the first step without spending an RNG draw. 13.11: after it, every
            // stroll ends in a seeded linger (`LINGER_TICKS`), so the 20 dwarves that
            // share a spawn phase do not keep stepping together.
            cooldown: id.0 % WANDER_REST_TICKS,
        },
        CurrentJob(None),
        Carrying(None),
        Hunger(hunger),
        // 13.11: the first spell ends on a seeded tick, so a crew does not choose on one tick.
        Idle::Wander {
            until: idle_choice(ecs.resource::<Seed>().0, id, 0) % IDLE_SPELL_TICKS,
        },
        identity,
        profession,
    ))
    .id()
}

/// Cells reachable from `start` over `astar_neighbours`, in breadth-first order, `start` first.
/// 13.11 Amendment 1 (A2): a dwarf's own home spot, picked by a fixed seeded hash of the seed and
/// his id (no RNG stream, so no other draw shifts) among `from_camp`'s cells that lie `HOME_RING`
/// cells from the camp on x or y. `None` on a world too small for the ring: he keeps the old home.
fn home_spot(seed: u64, dwarf: Id, camp: Pos, from_camp: &[Pos]) -> Option<Pos> {
    let ring: Vec<Pos> = from_camp
        .iter()
        .copied()
        .filter(|cell| HOME_RING.contains(&(cell.x - camp.x).abs().max((cell.y - camp.y).abs())))
        .collect();
    if ring.is_empty() {
        return None;
    }
    Some(ring[(idle_choice(seed ^ STREAM_HOME, dwarf, 0) % ring.len() as u64) as usize])
}

fn reach_from(terrain: &Terrain, blocked: &BTreeSet<Pos>, start: Pos) -> Vec<Pos> {
    let mut seen = BTreeSet::from([start]);
    let mut order = vec![start];
    let mut next = 0;
    while next < order.len() {
        for cell in astar_neighbours(terrain, blocked, order[next]) {
            if seen.insert(cell) {
                order.push(cell);
            }
        }
        next += 1;
    }
    order
}

/// 13.8: every `ARRIVAL_PERIOD` ticks a group appears at one free edge cell of the camp's walkable
/// component, one dwarf per tile, and each starts walking to a free cell near the camp (`wander`).
///
/// No RNG state is saved: this tick's streams are re-seeded from the world seed and the tick.
/// Stream 0 draws the place and size, stream 1 each dwarf's name, colour and trade, so neither
/// shifts the other and none touches the worldgen, spawn, identity, profession or wander streams.
fn arrive(ecs: &mut EcsWorld) {
    let tick = ecs.resource::<Tick>().0;
    if !ecs.resource::<Arrivals>().0 || !tick.is_multiple_of(ARRIVAL_PERIOD) {
        return;
    }
    let dwarves: BTreeMap<Id, (Pos, Identity)> = ecs
        .query_filtered::<(&Id, &Pos, &Identity), With<Dwarf>>()
        .iter(ecs)
        .map(|(id, pos, identity)| (*id, (*pos, *identity)))
        .collect();
    let room = CREW_CAP.saturating_sub(dwarves.len());
    if room == 0 {
        return;
    }
    let seed = ecs.resource::<Seed>().0;
    let mut place_rng = ChaCha8Rng::seed_from_u64(seed ^ STREAM_ARRIVAL ^ tick);
    place_rng.set_stream(0);
    let mut identity_rng = ChaCha8Rng::seed_from_u64(seed ^ STREAM_ARRIVAL ^ tick);
    identity_rng.set_stream(1);

    let blocked = world_blocked(ecs);
    let mut occupied: BTreeSet<Pos> = dwarves.values().map(|(pos, _)| *pos).collect();
    let camp = ecs.resource::<Camp>().0;
    let terrain = ecs.resource::<Terrain>();
    let dims = terrain.dims;
    let free = |cell: &Pos, occupied: &BTreeSet<Pos>| !occupied.contains(cell);
    let from_camp = reach_from(terrain, &blocked, camp);
    let edge = |cell: &Pos| {
        cell.x == 0 || cell.y == 0 || cell.x == dims.x as i32 - 1 || cell.y == dims.y as i32 - 1
    };
    // `from_camp` is breadth-first order, which is deterministic; the camp cell itself is a fire.
    let edges: Vec<Pos> = from_camp
        .iter()
        .copied()
        .filter(|cell| edge(cell) && free(cell, &occupied) && !blocked.contains(cell))
        .collect();
    // NOTE: no free edge cell in the camp's component (a walled-in camp): skip this arrival. The
    // next period tries again.
    if edges.is_empty() {
        return;
    }
    let entry = edges[place_rng.random_range(0..edges.len())];
    let size = place_rng.random_range(ARRIVAL_GROUP).min(room);
    // The group takes the first free cells of a walk from the entry cell, the entry cell first.
    let cells: Vec<Pos> = reach_from(terrain, &blocked, entry)
        .into_iter()
        .filter(|cell| free(cell, &occupied) && !blocked.contains(cell))
        .take(size)
        .collect();
    occupied.extend(cells.iter().copied());
    // Where each walks to: the nearest free cells to the camp, none given twice.
    let targets: Vec<Pos> = from_camp
        .iter()
        .copied()
        .filter(|cell| free(cell, &occupied) && !blocked.contains(cell))
        .take(cells.len())
        .collect();

    let mut unused: Vec<(DwarfName, Epithet)> = DwarfName::ALL
        .into_iter()
        .flat_map(|name| Epithet::ALL.into_iter().map(move |epithet| (name, epithet)))
        .filter(|(name, epithet)| {
            !dwarves
                .values()
                .any(|(_, identity)| identity.name == *name && identity.epithet == *epithet)
        })
        .collect();
    let weight_total: u32 = ARRIVAL_PROFESSIONS.iter().map(|(_, weight)| weight).sum();
    for (pos, to) in cells.into_iter().zip(targets) {
        let (name, epithet) = unused.remove(identity_rng.random_range(0..unused.len()));
        let colour = DwarfColour::ALL[identity_rng.random_range(0..DwarfColour::ALL.len())];
        let mut roll = identity_rng.random_range(0..weight_total);
        let profession = ARRIVAL_PROFESSIONS
            .iter()
            .find(|(_, weight)| {
                let hit = roll < *weight;
                roll = roll.saturating_sub(*weight);
                hit
            })
            .expect("the roll is under the weight total")
            .0;
        let identity = Identity {
            name,
            epithet,
            colour,
        };
        // Home is the entry cell; `wander` plans the walk-in before it would ever wander from it.
        let dwarf = spawn_dwarf(ecs, pos, pos, identity, profession);
        // 13.11 Amendment 1 (A2): he walks in to his own home spot round the camp, not to the
        // camp; the cell near the camp only where the world has no room for the ring.
        let id = *ecs.get::<Id>(dwarf).expect("every dwarf has an id");
        let to = home_spot(seed, id, camp, &from_camp).unwrap_or(to);
        ecs.entity_mut(dwarf).insert(Arriving { to, waited: 0 });
    }
}

/// At F's lighting, moving the torch ring from ±2 to ±8 cells reduced near-white from 1.2713%
/// to 0.7235% and raised the ground median from 69 to 82; dimming lowered both instead.
const TORCH_RING_OFFSET: i32 = 8;

fn camp_emitters(camp: Pos) -> [(Pos, LightKind); 5] {
    [
        (camp, LightKind::Campfire),
        (
            Pos {
                x: camp.x - TORCH_RING_OFFSET,
                y: camp.y - TORCH_RING_OFFSET,
                ..camp
            },
            LightKind::Torch,
        ),
        (
            Pos {
                x: camp.x + TORCH_RING_OFFSET,
                y: camp.y - TORCH_RING_OFFSET,
                ..camp
            },
            LightKind::Torch,
        ),
        (
            Pos {
                x: camp.x - TORCH_RING_OFFSET,
                y: camp.y + TORCH_RING_OFFSET,
                ..camp
            },
            LightKind::Torch,
        ),
        (
            Pos {
                x: camp.x + TORCH_RING_OFFSET,
                y: camp.y + TORCH_RING_OFFSET,
                ..camp
            },
            LightKind::Torch,
        ),
    ]
}

#[cfg(test)]
mod tests {
    /// No fire on the map — the pathing tests below are about terrain, not about issue #74's rule.
    /// Named rather than an inline empty set so a test that MEANS to place a fire reads differently
    /// from one that never considered it.
    static NO_FIRE: std::sync::LazyLock<BTreeSet<Pos>> = std::sync::LazyLock::new(BTreeSet::new);

    use std::{
        collections::{BTreeMap, BTreeSet},
        time::Instant,
    };

    use super::{
        ARRIVAL_PERIOD, DEFAULT_SEED, DesignationKind, Dims, EAT_AT, Id, Job, JobId, JobKind,
        JobState, Jobs, MISERABLE_AT, Material, Pos, Profession, SimCommand, Terrain, Tile, World,
    };

    /// Tests insert the trade directly: there is no public setter until 12.6 adds the command.
    fn set_profession(world: &mut World, id: u32, profession: super::Profession) {
        let entity = world
            .ecs
            .iter_entities()
            .find(|entity| {
                entity.contains::<super::Dwarf>()
                    && entity.get::<super::Id>().is_some_and(|i| i.0 == id)
            })
            .expect("dwarf exists")
            .id();
        world.ecs.entity_mut(entity).insert(profession);
    }

    fn flat_terrain(x: u32, y: u32) -> Terrain {
        let dims = Dims { x, y, z: 2 };
        let mut tiles = vec![Tile::Empty; (x * y * 2) as usize];
        for floor_y in 0..y {
            for floor_x in 0..x {
                tiles[super::worldgen::index(dims, floor_x, floor_y, 0)] =
                    Tile::Solid(Material::Stone);
            }
        }
        Terrain {
            dims,
            tiles,
            dirty: BTreeSet::new(),
            pile_ground: Default::default(),
            kept_failures: Default::default(),
        }
    }

    #[test]
    fn terrain_identifies_standable_tiles() {
        let terrain = Terrain {
            dims: Dims { x: 2, y: 1, z: 2 },
            tiles: vec![
                Tile::Solid(Material::Stone),
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
            ],
            dirty: BTreeSet::new(),
            pile_ground: Default::default(),
            kept_failures: Default::default(),
        };

        assert!(terrain.is_standable(Pos { x: 0, y: 0, z: 1 }));
        assert!(!terrain.is_standable(Pos { x: 1, y: 0, z: 1 }));
    }

    /// 13.10 Q1: with the setting off (every `generate*` world), hunger never rises.
    #[test]
    fn hunger_stays_zero_with_the_setting_off() {
        let mut world = World::generate(DEFAULT_SEED, Dims::DEFAULT);
        assert!(!world.hunger_on());
        for _ in 0..50 {
            world.step();
        }
        assert!(world.hunger().iter().all(|(_, hunger)| *hunger == 0));
        assert_eq!(world.hunger().len(), 5);
    }

    /// 13.10 Q2: the embark crew and every arrival start staggered below `EAT_AT`, by a hash of
    /// the seed and id, and hunger then rises 1 a tick.
    #[test]
    fn hunger_starts_staggered_for_the_crew_and_each_arrival_and_rises_one_a_tick() {
        let seed = DEFAULT_SEED;
        let starts: BTreeSet<u32> = (0..200)
            .map(|id| super::start_hunger(seed, Id(id)))
            .collect();
        assert!(starts.iter().all(|start| *start < EAT_AT));
        assert!(
            starts.len() > 190,
            "staggered: {} distinct of 200",
            starts.len()
        );
        let mut world = World::generate_with_arrivals(seed, Dims::DEFAULT, 5).with_hunger();
        assert!(world.hunger_on());
        for (id, hunger) in world.hunger() {
            assert_eq!(hunger, super::start_hunger(seed, id));
        }
        world.step();
        for (id, hunger) in world.hunger() {
            assert_eq!(hunger, super::start_hunger(seed, id) + 1);
        }
        while world.tick() < ARRIVAL_PERIOD {
            world.step();
        }
        let arrivals: Vec<(Id, u32)> = world
            .hunger()
            .into_iter()
            .filter(|(id, _)| id.0 >= 10)
            .collect();
        assert!(!arrivals.is_empty(), "a group arrived");
        for (id, hunger) in arrivals {
            assert_eq!(hunger, super::start_hunger(seed, id), "arrival {id:?}");
        }
    }

    /// 13.10 Q4: a meal names no trade, so the claim market never sees one.
    #[test]
    fn a_meal_has_no_trade() {
        assert_eq!(super::trade(JobKind::Eat { item: 7 }), None);
        assert_eq!(super::trade(JobKind::EatPlant), None);
        assert_eq!(super::trade(JobKind::Forage), Some(Profession::Hauler));
        assert!(!super::miserable(MISERABLE_AT - 1));
        assert!(super::miserable(MISERABLE_AT));
    }

    #[test]
    fn generated_world_starts_at_tick_zero() {
        let world = World::generate(42, Dims::DEFAULT);

        assert_eq!(world.tick(), 0);
    }

    #[test]
    fn generated_world_has_sorted_camp_emitters() {
        let world = World::generate(42, Dims::DEFAULT);
        let camp = world.camp_origin();

        assert_eq!(
            world.emitters(),
            vec![
                (super::Id(5), camp, super::LightKind::Campfire),
                (
                    super::Id(6),
                    Pos {
                        x: camp.x - 8,
                        y: camp.y - 8,
                        ..camp
                    },
                    super::LightKind::Torch,
                ),
                (
                    super::Id(7),
                    Pos {
                        x: camp.x + 8,
                        y: camp.y - 8,
                        ..camp
                    },
                    super::LightKind::Torch,
                ),
                (
                    super::Id(8),
                    Pos {
                        x: camp.x - 8,
                        y: camp.y + 8,
                        ..camp
                    },
                    super::LightKind::Torch,
                ),
                (
                    super::Id(9),
                    Pos {
                        x: camp.x + 8,
                        y: camp.y + 8,
                        ..camp
                    },
                    super::LightKind::Torch,
                ),
            ]
        );
        assert_eq!(world.to_save().emitters.len(), 5);
    }

    #[test]
    fn allocator_lives_in_the_ecs() {
        let world = World::generate(42, Dims::DEFAULT);

        assert_eq!(world.ecs.resource::<super::IdAllocator>().next, 10);
    }

    #[test]
    fn jobs_keep_the_target_index_paired_with_the_map() {
        let mut jobs = Jobs::default();
        let target = Pos { x: 3, y: 4, z: 5 };
        let job = Job {
            id: JobId(7),
            kind: JobKind::Dig,
            target,
            created_tick: 9,
            retry_after: 0,
        };

        assert!(jobs.insert(job));
        assert!(jobs.targets.contains(&target));
        assert_eq!(jobs.iter().copied().collect::<Vec<_>>(), vec![job]);
        assert_eq!(jobs.remove(JobId(7)), Some(job));
        assert!(!jobs.targets.contains(&target));
    }

    #[test]
    fn jobs_index_haul_jobs_by_item_and_never_by_target() {
        let mut jobs = Jobs::default();
        let target = Pos { x: 3, y: 4, z: 5 };
        let dig = Job {
            id: JobId(0),
            kind: JobKind::Dig,
            target,
            created_tick: 0,
            retry_after: 0,
        };
        let haul = Job {
            id: JobId(1),
            kind: JobKind::Haul { item: 7 },
            target,
            created_tick: 0,
            retry_after: 0,
        };

        assert!(jobs.insert(dig));
        // A stone can sit on the tile a dig was designated for, and vice versa. Indexing a
        // haul job by `target` would make one of the two silently refused.
        assert!(jobs.insert(haul));
        assert!(jobs.haul_items.contains(&7));
        assert!(!jobs.insert(Job {
            id: JobId(2),
            kind: JobKind::Haul { item: 7 },
            target: Pos { x: 9, y: 9, z: 9 },
            created_tick: 0,
            retry_after: 0,
        }));

        assert_eq!(jobs.remove(JobId(1)), Some(haul));
        assert!(!jobs.haul_items.contains(&7));
        assert!(
            jobs.targets.contains(&target),
            "removing a haul job must not release a tile job's target"
        );
    }

    #[test]
    fn next_job_id_counts_up_and_saturates_at_the_maximum() {
        let mut jobs = Jobs::default();

        assert_eq!(jobs.next_job_id(), JobId(0));
        assert_eq!(jobs.next_job_id(), JobId(1));

        jobs.next_id = u32::MAX;
        assert_eq!(jobs.next_job_id(), JobId(u32::MAX));
        assert_eq!(
            jobs.next_job_id(),
            JobId(u32::MAX),
            "a saturated allocator must repeat its last id, never wrap onto a reusable one"
        );
    }

    #[test]
    fn generated_world_has_empty_job_and_claim_readers() {
        let world = World::generate(42, Dims::DEFAULT);

        assert!(world.jobs().is_empty());
        assert_eq!(
            world.claims(),
            vec![
                (super::Id(0), None),
                (super::Id(1), None),
                (super::Id(2), None),
                (super::Id(3), None),
                (super::Id(4), None),
            ]
        );
    }

    #[test]
    fn item_reader_filters_and_sorts_stones() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let later = Pos { x: 9, y: 8, z: 7 };
        let earlier = Pos { x: 1, y: 2, z: 3 };
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(12), later));
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(11), earlier));

        assert_eq!(
            world.items(),
            vec![(super::Id(11), earlier), (super::Id(12), later)]
        );
        assert_eq!(world.dwarves().len(), 5);
    }

    fn place_stockpile(world: &mut World, pos: Pos) {
        world.apply_command(super::SimCommand::PlaceStockpile {
            rect: super::Rect { min: pos, max: pos },
        });
    }

    fn dwarf_entity(world: &World, id: u32) -> super::Entity {
        world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(id)))
            .expect("dwarf exists")
            .id()
    }

    #[test]
    fn create_haul_jobs_makes_one_job_per_loose_stone_in_ascending_item_order() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let pile = world.dwarves()[0].1;
        place_stockpile(&mut world, pile);
        assert_eq!(world.zones(), vec![pile]);
        // Spawned in descending id order on purpose: the job order must follow the item id,
        // not the order the ECS happens to hand the stones back.
        let loose = [
            (12, Pos { x: 20, y: 20, z: 8 }),
            (11, Pos { x: 21, y: 20, z: 8 }),
            (10, Pos { x: 22, y: 20, z: 8 }),
        ];
        for (id, pos) in loose {
            world
                .ecs
                .spawn((super::Item(super::ItemKind::Stone), super::Id(id), pos));
        }
        world.ecs.resource_mut::<super::Tick>().0 = 7;

        super::create_haul_jobs(&mut world.ecs);

        assert_eq!(
            world.jobs(),
            vec![
                Job {
                    id: JobId(0),
                    kind: JobKind::Haul { item: 10 },
                    target: Pos { x: 22, y: 20, z: 8 },
                    created_tick: 7,
                    retry_after: 0,
                },
                Job {
                    id: JobId(1),
                    kind: JobKind::Haul { item: 11 },
                    target: Pos { x: 21, y: 20, z: 8 },
                    created_tick: 7,
                    retry_after: 0,
                },
                Job {
                    id: JobId(2),
                    kind: JobKind::Haul { item: 12 },
                    target: Pos { x: 20, y: 20, z: 8 },
                    created_tick: 7,
                    retry_after: 0,
                },
            ]
        );

        super::create_haul_jobs(&mut world.ecs);

        assert_eq!(
            world.jobs().len(),
            3,
            "an unchanged world grew a second job for a stone that already has one"
        );
    }

    #[test]
    fn no_stockpile_means_no_haul_job_at_all() {
        let mut world = World::generate(42, Dims::DEFAULT);
        world.ecs.spawn((
            super::Item(super::ItemKind::Stone),
            super::Id(12),
            Pos { x: 20, y: 20, z: 8 },
        ));

        super::create_haul_jobs(&mut world.ecs);
        assert!(world.jobs().is_empty());

        for _ in 0..20 {
            world.step();
        }

        assert!(
            world.jobs().is_empty(),
            "a stone became work with nowhere to put it"
        );
        assert!(world.carrying().iter().all(|(_, item)| item.is_none()));
    }

    #[test]
    fn a_stockpile_placed_over_a_loose_stone_retires_its_job_and_idles_the_claimant() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let stone = world.dwarves()[1].1;
        let pile = world.dwarves()[0].1;
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(12), stone));
        place_stockpile(&mut world, pile);
        super::create_haul_jobs(&mut world.ecs);
        let job = world.jobs()[0];
        assert_eq!(job.kind, JobKind::Haul { item: 12 });
        // A dwarf holds the job but has not reached the stone, so it carries nothing — the only
        // way a stone can become stored while its job is claimed.
        let entity = dwarf_entity(&world, 3);
        world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(job.id);
        world
            .ecs
            .entity_mut(entity)
            .insert((super::Path(Vec::new()), super::WorkProgress(0)));

        place_stockpile(&mut world, stone);
        super::create_haul_jobs(&mut world.ecs);

        assert!(world.jobs().is_empty(), "a stored stone kept its haul job");
        assert_eq!(world.claims()[3].1, None);
        assert_eq!(world.dwarves()[3].2, JobState::Idle);
        assert_eq!(world.carrying()[3], (super::Id(3), None));
        assert_eq!(world.items(), vec![(super::Id(12), stone)]);
        assert!(!world.ecs.entity(entity).contains::<super::Path>());
    }

    fn make_standable(world: &mut World, pos: Pos) {
        assert!(world.set_tile(
            Pos {
                z: pos.z - 1,
                ..pos
            },
            Tile::Solid(Material::Stone),
        ));
        assert!(world.set_tile(pos, Tile::Empty));
    }

    /// A four-cell standable run east (or west, at the map edge) of dwarf zero.
    fn corridor(world: &mut World) -> impl Fn(i32) -> Pos + 'static {
        let start = world.dwarves()[0].1;
        let dx = if start.x + 4 < world.dims().x as i32 {
            1
        } else {
            -1
        };
        let cell = move |steps: i32| Pos {
            x: start.x + dx * steps,
            ..start
        };
        for steps in 1..=4 {
            make_standable(world, cell(steps));
        }
        cell
    }

    // 13.11 Amendment 1, re-pinned in the review patch pass: a dwarf who takes work mid-linger walks
    // to it at the step pace. Mutation row 35 lived on `a_full_stockpile_parks_...`'s hauler being
    // mid-linger by chance; once the crew starts out walking to home spots (review P13) he was
    // not, and the row survived. Here dwarf 0 holds a haul 400 ticks into a linger.
    #[test]
    fn a_job_taken_mid_linger_walks_at_the_step_pace() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let cell = corridor(&mut world);
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(12), cell(3)));
        place_stockpile(&mut world, cell(4));
        super::create_haul_jobs(&mut world.ecs);
        let job = world.jobs()[0];
        let entity = dwarf_entity(&world, 0);
        let start = cell(0);
        world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(job.id);
        world.ecs.get_mut::<super::Wander>(entity).unwrap().cooldown = 400;
        let moved_on = (1..=40).find(|_| {
            world.step();
            world.dwarves()[0].1 != start
        });
        // Read 11: the tick that plans his walk, then a step's rest. The linger would be 400.
        assert!(
            moved_on.is_some_and(|tick| tick <= u64::from(super::STEP_REST_TICKS) + 1),
            "his first step to the work came on tick {moved_on:?}, not within a step's rest"
        );
    }

    // 3.2, re-pinned in the 13.11 review patch pass: `wander` skips a dwarf holding a job, so only
    // `execute_jobs` counts down his step rest and the walk to work takes one step per
    // `STEP_REST_TICKS`. The row "wander moves a dwarf holding a job" lived on
    // `claim_jobs_waits_for_the_reaction_delay`, whose dwarf is now resting between steps of his
    // walk out to his home spot on the claim tick (P13), so it survived; unskipped, the rest is
    // counted down twice a tick and the steps come twice as fast.
    #[test]
    fn a_walk_to_work_takes_one_step_per_step_rest() {
        let mut world = World::generate(42, Dims::DEFAULT);
        // Dwarf 0 is the one miner, and nobody starts with a walk out to a home spot.
        for id in 0..5 {
            let trade = if id == 0 {
                super::Profession::Miner
            } else {
                super::Profession::Woodcutter
            };
            set_profession(&mut world, id, trade);
        }
        home_where_they_stand(&mut world);
        let cell = corridor(&mut world);
        assert!(world.set_tile(cell(5), Tile::Solid(Material::Stone)));
        world.apply_command(super::SimCommand::Designate {
            kind: super::DesignationKind::Dig,
            rect: super::Rect {
                min: cell(5),
                max: cell(5),
            },
        });
        let mut steps = Vec::new();
        let mut at = world.dwarves()[0].1;
        while world.tile(cell(5)) != Some(Tile::Empty) {
            assert!(world.tick() < 400, "the dig was never done");
            world.step();
            let now = world.dwarves()[0].1;
            if now != at && world.claims()[0].1.is_some() {
                steps.push(world.tick());
            }
            at = now;
        }
        // Positive: he walked to the work, several steps.
        assert!(steps.len() >= 3, "steps to the work on ticks {steps:?}");
        // Read [34, 45, 56, 67, 78]: the rest, then the tick he steps on.
        for gap in steps.windows(2).map(|pair| pair[1] - pair[0]) {
            assert_eq!(
                gap,
                u64::from(super::STEP_REST_TICKS) + 1,
                "steps to the work on ticks {steps:?}"
            );
        }
    }

    #[test]
    fn a_haul_walks_picks_up_walks_and_drops_in_two_work_runs() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let cell = corridor(&mut world);
        let stone = cell(2);
        let pile = cell(4);
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(12), stone));
        place_stockpile(&mut world, pile);
        // A real, unrelated order at the stone's tile. The dig path removes the designation at
        // `job.target`; a haul must not, or it deletes an order the player gave.
        world.apply_command(super::SimCommand::Designate {
            kind: super::DesignationKind::Channel,
            rect: super::Rect {
                min: stone,
                max: stone,
            },
        });
        super::create_haul_jobs(&mut world.ecs);
        let job = world.jobs()[0];
        assert_eq!(job.kind, JobKind::Haul { item: 12 });
        let entity = dwarf_entity(&world, 0);
        world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(job.id);
        world
            .ecs
            .entity_mut(entity)
            .insert((super::Path(Vec::new()), super::WorkProgress(0)));
        world.drain_dirty();

        let mut states = Vec::new();
        for _ in 0..80 {
            super::execute_jobs(&mut world.ecs);
            states.push(world.dwarves()[0].2);
            if world.jobs().is_empty() {
                break;
            }
        }

        use JobState::{Idle, Walk, Work};
        // Run-length encoded, because the literal sequence this used to assert was really two
        // numbers -- the length of each walk -- buried in a list that had to be rewritten by hand
        // whenever the pacing moved. Stating them as `walk_ticks(steps)` keeps the cadence pinned
        // to `STEP_REST_TICKS` instead of to a magic list, so a pacing regression still fails here
        // while a deliberate pacing CHANGE does not need the expectation rewritten.
        fn walk_ticks(steps: usize) -> usize {
            1 + (steps - 1) * (1 + super::STEP_REST_TICKS as usize)
        }
        // 12.9 Task 10 (#162): an item blocks its tile, so the hauler lifts the stone from the
        // next tile: the first walk is ONE step (cell 0 -> cell 1, beside the stone at cell 2),
        // not two. The delivery walk (cell 1 -> cell 3, beside the pile at cell 4) is unchanged
        // in length. Intended change from the old rule, which sent the hauler onto the stone.
        let mut runs: Vec<(JobState, usize)> = Vec::new();
        for state in &states {
            match runs.last_mut() {
                Some((last, count)) if last == state => *count += 1,
                _ => runs.push((*state, 1)),
            }
        }
        assert_eq!(
            runs,
            vec![
                (Walk, walk_ticks(1)),
                (Work, super::WORK_TICKS as usize),
                (Walk, walk_ticks(3)),
                (Work, super::WORK_TICKS as usize),
                (Idle, 1),
            ],
            "two walks, paced by STEP_REST_TICKS, and exactly WORK_TICKS of work in each leg"
        );
        assert_eq!(world.items(), vec![(super::Id(12), pile)]);
        assert_eq!(world.carrying()[0], (super::Id(0), None));
        assert!(world.claims().iter().all(|(_, job)| job.is_none()));
        assert!(world.jobs().is_empty());
        assert_eq!(
            world.designations(),
            vec![(stone, super::DesignationKind::Channel)],
            "a haul completion removed a designation at its stale target"
        );
        assert!(
            world.drain_dirty().is_empty(),
            "a haul completion mutated a tile"
        );
    }

    #[test]
    fn a_stone_on_unstandable_ground_falls_while_its_haul_job_remains() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let cell = corridor(&mut world);
        place_stockpile(&mut world, cell(4));
        // A stone whose floor was dug away falls while its haul job follows its id.
        let stranded = Pos {
            x: 20,
            y: 20,
            z: 20,
        };
        assert!(world.set_tile(stranded, Tile::Empty));
        assert!(world.set_tile(
            Pos {
                z: stranded.z - 1,
                ..stranded
            },
            Tile::Empty,
        ));
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(12), stranded));

        for _ in 0..60 {
            world.step();
        }

        assert_eq!(world.jobs().len(), 1, "the unreachable job was dropped");
        assert_eq!(world.jobs()[0].kind, JobKind::Haul { item: 12 });
        assert!(world.items()[0].1.z < stranded.z, "the stone did not fall");
    }

    #[test]
    fn a_full_stockpile_parks_the_haul_job_until_a_free_tile_appears() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let cell = corridor(&mut world);
        let loose = cell(2);
        let pile = cell(4);
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(11), pile));
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(12), loose));
        place_stockpile(&mut world, pile);

        for _ in 0..60 {
            world.step();
        }

        assert_eq!(
            world.jobs().len(),
            1,
            "one job for the loose stone, none for the stored one: {:?}",
            world.jobs()
        );
        assert_eq!(world.jobs()[0].kind, JobKind::Haul { item: 12 });
        assert!(
            world.jobs()[0].retry_after > 0,
            "a job with nowhere to deliver was never retried"
        );
        assert!(
            world.claims().iter().all(|(_, job)| job.is_none()),
            "a job with nowhere to deliver was claimed into a pick-up-and-drop cycle"
        );
        assert!(world.carrying().iter().all(|(_, item)| item.is_none()));
        assert_eq!(
            world.items(),
            vec![(super::Id(11), pile), (super::Id(12), loose)]
        );

        // One stone per stockpile tile: a second tile is all it takes to revive the job.
        place_stockpile(&mut world, cell(3));
        for _ in 0..300 {
            world.step();
            if world.jobs().is_empty() {
                break;
            }
        }

        assert!(world.jobs().is_empty(), "the revived job never completed");
        assert_eq!(
            world.items(),
            vec![(super::Id(11), pile), (super::Id(12), cell(3))]
        );
        assert!(world.carrying().iter().all(|(_, item)| item.is_none()));
    }

    /// `Job.target` for a haul is only the stone's position when the job was created. Claiming
    /// and execution must read the stone's live `Pos`, so a job whose target has gone stale still
    /// sends a dwarf to the stone — and the stone never jumps to meet the dwarf instead.
    /// AC8's pick-up effect, clause by clause, asserted on the components rather than through a
    /// scenario. The path handed in is deliberately NON-empty: in production the walk always
    /// exhausts it before arrival, which is why review found this clause pinned by nothing.
    #[test]
    fn pickup_sets_carrying_resets_the_work_counter_and_spends_the_path() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let cell = corridor(&mut world);
        let stone = cell(2);
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(12), stone));
        place_stockpile(&mut world, cell(4));
        super::create_haul_jobs(&mut world.ecs);
        let job = world.jobs()[0];
        assert_eq!(job.kind, JobKind::Haul { item: 12 });
        let entity = dwarf_entity(&world, 0);
        // Standing beside the stone already (12.9 Task 10: a dwarf never stands on an item, it
        // lifts from the next tile), so the very next WORK_TICKS runs end in the pick-up.
        *world.ecs.get_mut::<Pos>(entity).unwrap() = cell(1);
        world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(job.id);
        world
            .ecs
            .entity_mut(entity)
            .insert((super::Path(vec![cell(3)]), super::WorkProgress(0)));

        for _ in 0..super::WORK_TICKS {
            super::execute_jobs(&mut world.ecs);
        }
        assert_eq!(world.carrying()[0], (super::Id(0), None), "picked up early");

        super::execute_jobs(&mut world.ecs);

        assert_eq!(world.carrying()[0], (super::Id(0), Some(12)));
        assert_eq!(
            world.claims()[0].1,
            Some(job.id),
            "a pick-up must not complete the job"
        );
        assert!(world.jobs().iter().any(|queued| queued.id == job.id));
        assert_eq!(
            world.ecs.get::<super::WorkProgress>(entity).map(|p| p.0),
            Some(0),
            "the second leg's work counter must start from zero"
        );
        assert!(
            !world.ecs.entity(entity).contains::<super::Path>(),
            "the path to the stone must be spent, not carried into the delivery leg"
        );
    }

    /// The haul goal sets, called directly — the only way to see the pick-up leg's standability
    /// rule, since an unreachable stone is unclaimable with or without it.
    ///
    /// 12.9 Task 10 (#162) changed this test's rule, intentionally: an item blocks its tile, so
    /// the pick-up leg is the stone's walkable 4-neighbours (it was the stone's own tile), and the
    /// delivery leg is the walkable 4-neighbours of the free pile cell (it was the cell itself).
    /// As in production, `blocked` carries the uncarried items' tiles.
    #[test]
    fn haul_work_positions_gate_both_legs_on_a_free_standable_pile_tile() {
        let terrain = flat_terrain(5, 1);
        let pile = Pos { x: 0, y: 0, z: 1 };
        let zones = BTreeSet::from([pile]);
        let standing = Pos { x: 2, y: 0, z: 1 };
        // z == 0 is the solid floor, so a stone there is on no standable tile.
        let sunken = Pos { x: 2, y: 0, z: 0 };
        let job = Job {
            id: JobId(0),
            kind: JobKind::Haul { item: 12 },
            target: standing,
            created_tick: 0,
            retry_after: 0,
        };
        let work = |items: &BTreeMap<u32, Pos>, carrying| {
            let blocked: BTreeSet<Pos> = items.values().copied().collect();
            super::work_positions(&terrain, &blocked, &zones, items, job, carrying)
        };

        let reachable = BTreeMap::from([(12, standing)]);
        assert_eq!(
            work(&reachable, None),
            BTreeSet::from([Pos { x: 1, y: 0, z: 1 }, Pos { x: 3, y: 0, z: 1 }]),
            "a standable stone with a free pile tile is lifted from its walkable neighbours"
        );
        assert_eq!(
            work(&reachable, Some(12)),
            BTreeSet::from([Pos { x: 1, y: 0, z: 1 }]),
            "a carrying dwarf is sent to the walkable neighbour of the free pile tile"
        );

        let unstandable = BTreeMap::from([(12, sunken)]);
        assert!(
            work(&unstandable, None).is_empty(),
            "a stone on unstandable ground has no work position"
        );

        // 12.9: the stone's NEIGHBOURS are now the work positions, so a stone whose own floor is
        // gone while its neighbours' floors stand is the case only the pick-up leg's own standable
        // gate can refuse (the `sunken` stone above has no walkable neighbour either way).
        let mut holed = flat_terrain(5, 1);
        assert!(holed.set_tile(
            Pos {
                z: standing.z - 1,
                ..standing
            },
            Tile::Empty
        ));
        let holed_blocked: BTreeSet<Pos> = reachable.values().copied().collect();
        assert!(
            super::work_positions(&holed, &holed_blocked, &zones, &reachable, job, None).is_empty(),
            "a stone whose floor is gone has no work position even beside standable ground"
        );

        // The pile itself holding a stored stone leaves both legs empty.
        let occupied = BTreeMap::from([(12, standing), (13, pile)]);
        assert!(
            work(&occupied, None).is_empty(),
            "the pick-up leg must be gated on a free tile existing"
        );
        assert!(
            work(&occupied, Some(12)).is_empty(),
            "a full pile is no delivery target"
        );
    }

    /// 12.10b AC 6: a stone is lifted from any tile a dwarf could step onto it from, a ramp step
    /// included. Here the stone lies at the rim (x 1, z 2) and its only such tile is the pit cell
    /// beside it, one level down on a ramp (x 2, z 1); nothing on its own level stands.
    #[test]
    fn a_stone_at_a_pit_rim_is_lifted_from_the_ramp_below() {
        let dims = Dims { x: 4, y: 1, z: 3 };
        let mut tiles = vec![Tile::Empty; 12];
        let at = |x: u32, z: u32| super::worldgen::index(dims, x, 0, z);
        for x in [0, 1, 3] {
            tiles[at(x, 0)] = Tile::Solid(Material::Stone);
        }
        tiles[at(2, 0)] = Tile::Ramp(Material::Stone);
        tiles[at(1, 1)] = Tile::Solid(Material::Stone);
        let terrain = Terrain {
            dims,
            tiles,
            dirty: BTreeSet::new(),
            pile_ground: Default::default(),
            kept_failures: Default::default(),
        };
        let stone = Pos { x: 1, y: 0, z: 2 };
        let pit = Pos { x: 2, y: 0, z: 1 };
        let zones = BTreeSet::from([Pos { x: 3, y: 0, z: 1 }]);
        let items = BTreeMap::from([(12, stone)]);
        let blocked = BTreeSet::from([stone]);
        let job = Job {
            id: JobId(0),
            kind: JobKind::Haul { item: 12 },
            target: stone,
            created_tick: 0,
            retry_after: 0,
        };
        assert_eq!(
            super::work_positions(&terrain, &blocked, &zones, &items, job, None),
            BTreeSet::from([pit]),
            "the stone is lifted from the pit cell, one ramp step below it"
        );
    }

    #[test]
    fn an_old_save_zone_on_an_emitter_is_no_haul_goal() {
        let terrain = flat_terrain(5, 1);
        let fire = Pos { x: 0, y: 0, z: 1 };
        let stone = Pos { x: 2, y: 0, z: 1 };
        let blocked = BTreeSet::from([fire]);
        let zones = BTreeSet::from([fire]);
        let items = BTreeMap::from([(12, stone)]);
        let job = Job {
            id: JobId(0),
            kind: JobKind::Haul { item: 12 },
            target: stone,
            created_tick: 0,
            retry_after: 0,
        };
        assert!(super::work_positions(&terrain, &blocked, &zones, &items, job, None).is_empty());
        assert!(
            super::work_positions(&terrain, &blocked, &zones, &items, job, Some(12)).is_empty()
        );
    }

    #[test]
    fn a_drag_is_refused_only_when_none_of_its_rects_has_a_valid_cell() {
        let mut world = World::generate(super::DEFAULT_SEED, Dims::DEFAULT);
        let fire = world.camp_origin();
        let cell = |dy: i32| super::Rect {
            min: Pos {
                y: fire.y + dy,
                ..fire
            },
            max: Pos {
                y: fire.y + dy,
                ..fire
            },
        };
        // The gui's column drag through the fire: one rect per cell, the fire's alone.
        let column: Vec<_> = (-2..=2).map(cell).collect();
        assert_eq!(world.place_stockpile(&column), None);
        assert_eq!(world.zones().len(), 4);

        let rock = super::Rect {
            min: Pos {
                z: fire.z - 1,
                ..fire
            },
            max: Pos {
                z: fire.z - 1,
                ..fire
            },
        };
        assert_eq!(
            world.place_stockpile(&[cell(0), rock]),
            Some(super::Refusal::PlaceStockpile {
                rect: super::Rect {
                    min: rock.min,
                    max: fire,
                },
            })
        );
        assert_eq!(world.zones().len(), 4);
    }

    #[test]
    fn stockpile_refuses_only_when_every_cell_is_invalid() {
        let mut world = World::generate(super::DEFAULT_SEED, Dims::DEFAULT);
        let fire = world.camp_origin();
        let fire_rect = super::Rect {
            min: fire,
            max: fire,
        };
        assert_eq!(
            world.apply_command(SimCommand::PlaceStockpile { rect: fire_rect }),
            Some(super::Refusal::PlaceStockpile { rect: fire_rect })
        );
        assert!(world.zones().is_empty());

        let rock = Pos {
            z: fire.z - 1,
            ..fire
        };
        let rock_rect = super::Rect {
            min: rock,
            max: rock,
        };
        assert_eq!(
            world.apply_command(SimCommand::PlaceStockpile { rect: rock_rect }),
            Some(super::Refusal::PlaceStockpile { rect: rock_rect })
        );
        let off = Pos {
            x: -1,
            y: -1,
            z: -1,
        };
        let off_rect = super::Rect { min: off, max: off };
        assert_eq!(
            world.apply_command(SimCommand::PlaceStockpile { rect: off_rect }),
            Some(super::Refusal::PlaceStockpile { rect: off_rect })
        );
        assert!(world.zones().is_empty());

        let around = super::Rect {
            min: Pos {
                x: fire.x - 1,
                y: fire.y - 1,
                ..fire
            },
            max: Pos {
                x: fire.x + 1,
                y: fire.y + 1,
                ..fire
            },
        };
        assert_eq!(
            world.apply_command(SimCommand::PlaceStockpile { rect: around }),
            None
        );
        assert_eq!(world.zones().len(), 8);
        assert!(!world.zones().contains(&fire));

        // The ground below the fire is no longer diggable; use adjacent rock for the unrelated
        // designate/cancel check.
        let dig_rock = Pos {
            x: rock.x + 1,
            ..rock
        };
        assert!(world.set_tile(dig_rock, Tile::Solid(Material::Stone)));
        let dig_rect = super::Rect {
            min: dig_rock,
            max: dig_rock,
        };
        assert_eq!(
            world.apply_command(SimCommand::Designate {
                kind: DesignationKind::Dig,
                rect: dig_rect
            }),
            None
        );
        assert_eq!(
            world.apply_command(SimCommand::CancelDesignation { rect: dig_rect }),
            None
        );
        assert_eq!(
            world.apply_command(SimCommand::RemoveStockpile { rect: around }),
            None
        );
    }

    #[test]
    fn haul_execution_reads_the_stones_live_position_not_the_jobs_target() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let cell = corridor(&mut world);
        let stone = cell(1);
        // 12.9: the work positions are the stone's NEIGHBOURS, so a stale target two tiles from the
        // stone (cell 3) still shared a neighbour with it (cell 2) and a pick-up from the target's
        // neighbours looked right. Cell 4 shares none: a hauler sent there lifts the stone from
        // two or more tiles away and the stone jumps.
        let pile = cell(4);
        let stale = pile;
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(12), stone));
        place_stockpile(&mut world, pile);
        assert!(world.ecs.resource_mut::<Jobs>().insert(Job {
            id: JobId(0),
            kind: JobKind::Haul { item: 12 },
            target: stale,
            created_tick: 0,
            retry_after: 0,
        }));

        for _ in 0..200 {
            let before = world.items();
            world.step();
            for (id, pos) in world.items() {
                let was = before
                    .iter()
                    .find(|(old, _)| *old == id)
                    .expect("stones are never despawned")
                    .1;
                let step = (pos.x - was.x)
                    .abs()
                    .max((pos.y - was.y).abs())
                    .max((pos.z - was.z).abs());
                assert!(step <= 1, "stone {id:?} jumped from {was:?} to {pos:?}");
            }
            if world.jobs().is_empty() {
                break;
            }
        }

        assert!(world.jobs().is_empty(), "the haul never completed");
        assert_eq!(world.items(), vec![(super::Id(12), pile)]);
        assert!(world.carrying().iter().all(|(_, item)| item.is_none()));
    }

    #[test]
    fn a_stockpile_tile_whose_floor_is_gone_is_never_a_delivery_target() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let cell = corridor(&mut world);
        let loose = cell(2);
        let pile = cell(4);
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(12), loose));
        place_stockpile(&mut world, pile);
        // Zone tiles are validated standable when the command lands and never re-checked, so a
        // pile can lose its floor to a later dig.
        assert!(world.set_tile(
            Pos {
                z: pile.z - 1,
                ..pile
            },
            Tile::Empty,
        ));

        for _ in 0..80 {
            world.step();
            // AC6's shape: with no free tile the goal set is empty at BOTH legs, so the job is
            // never claimed — not claimed and then abandoned halfway to a pile nobody can
            // stand on.
            assert!(
                world.claims().iter().all(|(_, job)| job.is_none()),
                "a job whose only pile tile lost its floor was claimed: {:?}",
                world.claims()
            );
            assert!(
                world.carrying().iter().all(|(_, item)| item.is_none()),
                "a stone was picked up for a pile tile nobody can stand on"
            );
        }

        assert_eq!(world.jobs().len(), 1);
        assert_eq!(world.jobs()[0].kind, JobKind::Haul { item: 12 });
        assert_eq!(world.items(), vec![(super::Id(12), loose)]);
        assert!(world.zones().contains(&pile));
    }

    #[test]
    fn carrying_reader_lists_every_dwarf_ascending_by_id() {
        let mut world = World::generate(42, Dims::DEFAULT);

        assert_eq!(
            world.carrying(),
            vec![
                (super::Id(0), None),
                (super::Id(1), None),
                (super::Id(2), None),
                (super::Id(3), None),
                (super::Id(4), None),
            ],
            "every dwarf carries nothing at spawn, and none is missing from the reader"
        );

        let entity = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(3)))
            .expect("dwarf three exists")
            .id();
        world.ecs.get_mut::<super::Carrying>(entity).unwrap().0 = Some(12);

        assert_eq!(world.carrying()[3], (super::Id(3), Some(12)));
    }

    #[test]
    fn a_carried_stone_tracks_its_carrier_every_tick_including_a_settle_fall() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let start = world.dwarves()[0].1;
        let stone = Pos { x: 0, y: 0, z: 1 };
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(12), stone));
        let entity = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(0)))
            .expect("dwarf zero exists")
            .id();
        world.ecs.get_mut::<super::Carrying>(entity).unwrap().0 = Some(12);

        // Wandering moves the carrier; the stone must be under it at the end of every tick.
        for _ in 0..12 {
            world.step();
            assert_eq!(
                world.items(),
                vec![(super::Id(12), world.dwarves()[0].1)],
                "a carried stone lagged behind its carrier"
            );
        }

        // Now the ground under the carrier is dug away and `settle` — not `wander` — moves it.
        let standing = world.dwarves()[0].1;
        let below = Pos {
            z: standing.z - 1,
            ..standing
        };
        assert!(world.set_tile(below, Tile::Empty));
        assert!(world.set_tile(
            Pos {
                z: standing.z - 2,
                ..standing
            },
            Tile::Solid(Material::Stone),
        ));

        world.step();

        assert_eq!(world.dwarves()[0].1, below, "the carrier did not fall");
        assert_eq!(
            world.items(),
            vec![(super::Id(12), below)],
            "the stone stayed on the level its carrier fell from"
        );
        assert_ne!(start, below);
    }

    // 12.9 review run 2 (Wolf, option 2): a let-go never drops under any dwarf, the carrier
    // included. Re-pinned from "at the dwarf's tile": the stone now lands on a neighbour.
    #[test]
    fn release_claim_drops_the_carried_stone_beside_the_dwarf() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let dwarf_pos = world.dwarves()[0].1;
        let far_away = Pos { x: 0, y: 0, z: 1 };
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(12), far_away));
        let job = Job {
            id: JobId(0),
            kind: JobKind::Haul { item: 12 },
            target: far_away,
            created_tick: 0,
            retry_after: 0,
        };
        assert!(world.ecs.resource_mut::<Jobs>().insert(job));
        let entity = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(0)))
            .expect("dwarf zero exists")
            .id();
        world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(job.id);
        world.ecs.get_mut::<super::Carrying>(entity).unwrap().0 = Some(12);

        super::release_claim(&mut world.ecs, entity);

        let dropped = world.items()[0].1;
        assert_eq!(
            world.items().len(),
            1,
            "an abnormal exit must leave one loose stone"
        );
        assert_ne!(dropped, dwarf_pos, "a let-go never drops under the carrier");
        assert_eq!(
            dwarf_pos.x.abs_diff(dropped.x) + dwarf_pos.y.abs_diff(dropped.y),
            1,
            "the stone lands on the nearest tile, a neighbour, on the carrier's level"
        );
        assert_eq!(dropped.z, dwarf_pos.z);
        assert_eq!(world.carrying()[0], (super::Id(0), None));
        assert_eq!(world.claims()[0].1, None);
        assert_eq!(world.dwarves()[0].2, JobState::Idle);
    }

    #[test]
    fn release_claim_avoids_an_occupied_stockpile_cell() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let dwarf_pos = world.dwarves()[0].1;
        let far_away = Pos { x: 0, y: 0, z: 1 };
        world.ecs.resource_mut::<super::Zones>().0.insert(dwarf_pos);
        world.ecs.spawn((
            super::Item(super::ItemKind::Stone),
            super::Id(11),
            dwarf_pos,
        ));
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(12), far_away));
        let entity = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(0)))
            .expect("dwarf zero exists")
            .id();
        world.ecs.get_mut::<super::Carrying>(entity).unwrap().0 = Some(12);

        super::release_claim(&mut world.ecs, entity);

        let items = world.items();
        assert!(items.contains(&(super::Id(11), dwarf_pos)));
        let dropped = items.iter().find(|(id, _)| *id == super::Id(12)).unwrap().1;
        assert_ne!(dropped, dwarf_pos);
        assert!(!world.zones().contains(&dropped));
        assert_eq!(
            dwarf_pos.x.abs_diff(dropped.x)
                + dwarf_pos.y.abs_diff(dropped.y)
                + dwarf_pos.z.abs_diff(dropped.z),
            1,
            "the nearest open tile is a neighbour"
        );
        assert_eq!(world.carrying()[0], (super::Id(0), None));
    }

    #[test]
    fn release_claim_drops_where_the_carrier_can_walk() {
        // A walled pocket three cells long: the carrier on a full pile cell, then free cells. By
        // grid distance the top of a wall is as near as the free cell and sorts first, but no
        // dwarf can reach it without a ramp.
        //
        // 12.9 Task 10 (#162), intended change: items block, so a second full pile cell now
        // WALLS the pocket (the old test searched through it). That left pocket[1] the only
        // answer, which a search through rock finds too, so pocket[1] now holds a loose stone and
        // the carrier is sealed in; the intent -- the drop is where the carrier can walk -- is unchanged.
        let mut world = World::generate(42, Dims::DEFAULT);
        let p = world.dwarves()[0].1;
        let pocket = [p, Pos { y: p.y + 1, ..p }, Pos { y: p.y + 2, ..p }];
        for x in p.x - 1..=p.x + 1 {
            for y in p.y - 1..=p.y + 3 {
                let cell = Pos { x, y, ..p };
                let below = Pos { z: p.z - 1, ..cell };
                if pocket.contains(&cell) {
                    world.set_tile(cell, Tile::Empty);
                    world.set_tile(below, Tile::Solid(Material::Stone));
                } else {
                    world.set_tile(cell, Tile::Solid(Material::Stone));
                }
            }
        }
        world
            .ecs
            .resource_mut::<super::Zones>()
            .0
            .extend([pocket[0]]);
        world.ecs.spawn((
            super::Item(super::ItemKind::Stone),
            super::Id(12),
            Pos { x: 0, y: 0, z: 1 },
        ));
        world.ecs.spawn((
            super::Item(super::ItemKind::Stone),
            super::Id(13),
            pocket[0],
        ));
        // 12.9: a loose stone on the pocket's second cell walls the carrier in (items block), so
        // nothing is reachable. A search that walks through rock would still find the wall tops
        // and the cells behind the rock; the right answer is to keep the stack on its own tile.
        world.ecs.spawn((
            super::Item(super::ItemKind::Stone),
            super::Id(14),
            pocket[1],
        ));
        let entity = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(0)))
            .expect("dwarf zero exists")
            .id();
        world.ecs.get_mut::<super::Carrying>(entity).unwrap().0 = Some(12);

        super::release_claim(&mut world.ecs, entity);

        let dropped = world
            .items()
            .into_iter()
            .find(|(id, _)| *id == super::Id(12))
            .unwrap()
            .1;
        assert_eq!(
            dropped, pocket[0],
            "walled in, the stack stays on the carrier's own tile and never leaves the pocket"
        );
    }

    // 12.9 review #182: an abnormal drop never walls a dwarf in. A one-wide corridor in rock, six
    // cells long: an idle dwarf at the dead end, the carrier beside it. A stone on the carrier's
    // own tile would seal the idle dwarf in; c0 holds a dwarf; a stone on c2 would leave both
    // dwarves in the smaller piece. c3 is the nearest tile that does none of those.
    #[test]
    fn release_claim_never_drops_where_the_stone_walls_a_dwarf_in() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let p = world.dwarves()[0].1;
        let corridor = [0, 1, 2, 3, 4, 5].map(|dx| Pos { x: p.x + dx, ..p });
        for x in p.x - 1..=p.x + 6 {
            for y in p.y - 1..=p.y + 1 {
                let cell = Pos { x, y, ..p };
                let below = Pos { z: p.z - 1, ..cell };
                if corridor.contains(&cell) {
                    world.set_tile(cell, Tile::Empty);
                    world.set_tile(below, Tile::Solid(Material::Stone));
                } else {
                    world.set_tile(cell, Tile::Solid(Material::Stone));
                }
            }
        }
        let carrier = dwarf_entity(&world, 0);
        *world.ecs.get_mut::<Pos>(carrier).unwrap() = corridor[1];
        *world.ecs.get_mut::<Pos>(dwarf_entity(&world, 1)).unwrap() = corridor[0];
        world.ecs.spawn((
            super::Item(super::ItemKind::Stone),
            super::Id(12),
            Pos { x: 0, y: 0, z: 1 },
        ));
        world.ecs.get_mut::<super::Carrying>(carrier).unwrap().0 = Some(12);

        super::release_claim(&mut world.ecs, carrier);

        let dropped = world
            .items()
            .into_iter()
            .find(|(id, _)| *id == super::Id(12))
            .unwrap()
            .1;
        assert_eq!(
            dropped, corridor[3],
            "the stone lands on the nearest tile that walls nobody in"
        );
        assert_eq!(world.carrying()[0], (super::Id(0), None));
    }

    #[test]
    fn reaction_delay_table_is_pinned() {
        let expected = [
            [28, 19, 26],
            [17, 10, 15],
            [6, 13, 8],
            [21, 14, 23],
            [10, 17, 8],
        ];

        for dwarf in 0..=4 {
            for job in 0..=2 {
                assert_eq!(
                    super::reaction_delay(42, super::Id(dwarf), JobId(job)),
                    expected[dwarf as usize][job as usize],
                    "seed 42, dwarf {dwarf}, job {job}"
                );
            }
        }
    }

    #[test]
    fn claim_jobs_waits_for_the_reaction_delay() {
        let mut world = World::generate(42, Dims::DEFAULT);
        set_profession(&mut world, 2, super::Profession::Miner);
        let worker = world.dwarves()[2].1;
        let target = Pos {
            x: if worker.x + 1 < world.dims().x as i32 {
                worker.x + 1
            } else {
                worker.x - 1
            },
            ..worker
        };
        assert!(world.set_tile(target, Tile::Solid(Material::Stone)));
        world.apply_command(super::SimCommand::Designate {
            kind: super::DesignationKind::Dig,
            rect: super::Rect {
                min: target,
                max: target,
            },
        });

        for _ in 0..6 {
            world.step();
            assert!(world.claims().iter().all(|(_, job)| job.is_none()));
        }
        // Read his cell on the tick BEFORE the claim rather than reusing the one captured at
        // spawn: he is jobless until here, so he has been wandering, and how far a wander has
        // carried him is a function of the movement pacing rather than of anything this test is
        // about. What it is about is that the claim tick claims and does NOT also step.
        let before_claim = world.dwarves()[2].1;
        world.step();
        assert_eq!(world.claims()[2], (super::Id(2), Some(JobId(0))));
        assert_eq!(world.dwarves()[2].1, before_claim);
        assert_eq!(world.dwarves()[2].2, JobState::Walk);
        let worker = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(2)))
            .expect("dwarf two exists");
        assert!(worker.contains::<super::Path>());
        assert!(worker.contains::<super::WorkProgress>());
    }

    #[test]
    fn claim_jobs_takes_fifo_and_skips_busy_dwarves_and_claimed_jobs() {
        let mut world = World::generate(42, Dims::DEFAULT);
        set_profession(&mut world, 0, super::Profession::Miner);
        let worker = world.dwarves()[0].1;
        let first_target = Pos {
            x: worker.x + 1,
            ..worker
        };
        let second_target = Pos {
            y: worker.y + 1,
            ..worker
        };
        assert!(world.set_tile(first_target, Tile::Solid(Material::Stone)));
        assert!(world.set_tile(second_target, Tile::Solid(Material::Stone)));
        {
            let mut query = world.ecs.query::<(&super::Id, &mut super::CurrentJob)>();
            for (id, mut current) in query.iter_mut(&mut world.ecs) {
                if id.0 > 0 {
                    current.0 = Some(JobId(100 + id.0));
                }
            }
        }
        {
            let mut jobs = world.ecs.resource_mut::<Jobs>();
            assert!(jobs.insert(Job {
                id: JobId(0),
                kind: JobKind::Dig,
                target: first_target,
                created_tick: 0,
                retry_after: 0,
            }));
            assert!(jobs.insert(Job {
                id: JobId(1),
                kind: JobKind::Dig,
                target: second_target,
                created_tick: 0,
                retry_after: 0,
            }));
        }
        world.ecs.resource_mut::<super::Tick>().0 = 100;
        world.step();
        assert_eq!(world.claims()[0], (super::Id(0), Some(JobId(0))));

        let mut claimed = World::generate(42, Dims::DEFAULT);
        set_profession(&mut claimed, 0, super::Profession::Miner);
        let claimed_worker = claimed.dwarves()[0].1;
        let claimed_first_target = Pos {
            x: claimed_worker.x + 1,
            ..claimed_worker
        };
        let claimed_second_target = Pos {
            y: claimed_worker.y + 1,
            ..claimed_worker
        };
        assert!(claimed.set_tile(claimed_first_target, Tile::Solid(Material::Stone)));
        assert!(claimed.set_tile(claimed_second_target, Tile::Solid(Material::Stone)));
        {
            let mut query = claimed.ecs.query::<(&super::Id, &mut super::CurrentJob)>();
            for (id, mut current) in query.iter_mut(&mut claimed.ecs) {
                current.0 = if id.0 == 1 {
                    Some(JobId(0))
                } else if id.0 > 1 {
                    Some(JobId(100 + id.0))
                } else {
                    None
                };
            }
        }
        {
            let mut jobs = claimed.ecs.resource_mut::<Jobs>();
            assert!(jobs.insert(Job {
                id: JobId(0),
                kind: JobKind::Dig,
                target: claimed_first_target,
                created_tick: 0,
                retry_after: 0,
            }));
            assert!(jobs.insert(Job {
                id: JobId(1),
                kind: JobKind::Dig,
                target: claimed_second_target,
                created_tick: 0,
                retry_after: 0,
            }));
        }
        claimed.ecs.resource_mut::<super::Tick>().0 = 100;
        claimed.step();
        assert_eq!(claimed.claims()[0], (super::Id(0), Some(JobId(1))));
    }

    #[test]
    fn claim_jobs_prefers_the_lowest_free_dwarf_id() {
        let mut world = World::generate(42, Dims::DEFAULT);
        for id in 0..5 {
            set_profession(&mut world, id, super::Profession::Miner);
        }
        world.ecs.resource_mut::<super::Tick>().0 = 100;
        let worker = world.dwarves()[0].1;
        let target = Pos {
            x: worker.x + 1,
            ..worker
        };
        assert!(world.set_tile(target, Tile::Solid(Material::Stone)));
        assert!(world.ecs.resource_mut::<Jobs>().insert(Job {
            id: JobId(0),
            kind: JobKind::Dig,
            target,
            created_tick: 0,
            retry_after: 0,
        }));
        let mut schedule = bevy_ecs::schedule::Schedule::default();
        schedule.add_systems(super::claim_jobs);

        schedule.run(&mut world.ecs);

        assert_eq!(world.claims()[0], (super::Id(0), Some(JobId(0))));
        assert!(
            world.claims()[1..]
                .iter()
                .all(|(_, current)| current.is_none())
        );
    }

    #[test]
    fn an_unreachable_lower_id_does_not_starve_a_reachable_dwarf() {
        let mut world = World::generate(42, Dims::DEFAULT);
        set_profession(&mut world, 0, super::Profession::Miner);
        set_profession(&mut world, 1, super::Profession::Miner);
        let unreachable = Pos { x: 10, y: 10, z: 1 };
        let reachable = Pos { x: 20, y: 20, z: 1 };
        let target = Pos { x: 21, y: 20, z: 1 };
        for (pos, tile) in [
            (
                Pos {
                    z: 0,
                    ..unreachable
                },
                Tile::Solid(Material::Stone),
            ),
            (unreachable, Tile::Empty),
            (Pos { z: 0, ..reachable }, Tile::Solid(Material::Stone)),
            (reachable, Tile::Empty),
            (Pos { z: 0, ..target }, Tile::Solid(Material::Stone)),
            (target, Tile::Solid(Material::Stone)),
        ] {
            assert!(world.set_tile(pos, tile));
        }
        for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
            assert!(world.set_tile(
                Pos {
                    x: unreachable.x + dx,
                    y: unreachable.y + dy,
                    z: unreachable.z,
                },
                Tile::Solid(Material::Stone),
            ));
        }
        let entities: Vec<_> = world
            .ecs
            .iter_entities()
            .filter_map(|entity| Some((*entity.get::<super::Id>()?, entity.id())))
            .collect();
        for (id, entity) in entities {
            match id.0 {
                0 => *world.ecs.get_mut::<Pos>(entity).unwrap() = unreachable,
                1 => *world.ecs.get_mut::<Pos>(entity).unwrap() = reachable,
                _ => {
                    world.ecs.despawn(entity);
                }
            }
        }
        assert!(world.ecs.resource_mut::<Jobs>().insert(Job {
            id: JobId(0),
            kind: JobKind::Dig,
            target,
            created_tick: 0,
            retry_after: 0,
        }));
        world
            .ecs
            .resource_mut::<super::Designations>()
            .0
            .insert(target, super::DesignationKind::Dig);
        world.ecs.resource_mut::<super::Tick>().0 = 100;

        for _ in 0..100 {
            world.step();
            if !world.items().is_empty() {
                break;
            }
        }

        assert_eq!(world.items(), vec![(super::Id(10), target)]);
        assert_eq!(
            world.item_kinds(),
            vec![(super::Id(10), super::ItemKind::Stone)]
        );
        assert!(world.jobs().is_empty());
    }

    /// A standable cell next to a dwarf's spawn cell, off every emitter and every listed cell.
    fn free_cell_beside(world: &World, near: Pos, taken: &[Pos]) -> Pos {
        let emitters: Vec<Pos> = world
            .emitters()
            .into_iter()
            .map(|(_, pos, _)| pos)
            .collect();
        let terrain = world.ecs.resource::<Terrain>();
        [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (2, 0),
            (-2, 0),
            (0, 2),
            (0, -2),
        ]
        .into_iter()
        .map(|(dx, dy)| Pos {
            x: near.x + dx,
            y: near.y + dy,
            ..near
        })
        .find(|cell| {
            terrain.is_standable(*cell) && !emitters.contains(cell) && !taken.contains(cell)
        })
        .expect("the camp has a free standable cell beside every dwarf")
    }

    fn dwarf_of(world: &World, profession: super::Profession, nth: usize) -> (super::Id, Pos) {
        let id = world
            .professions()
            .into_iter()
            .filter(|(_, p)| *p == profession)
            .nth(nth)
            .expect("seed 42 has this many of the trade")
            .0;
        let pos = world
            .dwarves()
            .into_iter()
            .find(|(i, ..)| *i == id)
            .unwrap()
            .1;
        (id, pos)
    }

    #[test]
    fn claim_jobs_takes_fifo_within_a_trade() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let (miner, miner_pos) = dwarf_of(&world, super::Profession::Miner, 0);
        let (hauler, hauler_pos) = dwarf_of(&world, super::Profession::Hauler, 0);
        let dig_target = Pos {
            x: miner_pos.x + 1,
            ..miner_pos
        };
        let stone = free_cell_beside(&world, hauler_pos, &[dig_target, miner_pos]);
        let pile = free_cell_beside(&world, stone, &[dig_target, miner_pos, stone]);
        assert!(world.set_tile(dig_target, Tile::Solid(Material::Stone)));
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(50), stone));
        world.ecs.resource_mut::<super::Zones>().0.insert(pile);
        {
            let mut jobs = world.ecs.resource_mut::<Jobs>();
            // The haul is queued FIRST, so a trade-blind FIFO would hand it to the lowest free id.
            assert!(jobs.insert(Job {
                id: JobId(0),
                kind: JobKind::Haul { item: 50 },
                target: stone,
                created_tick: 0,
                retry_after: 0,
            }));
            assert!(jobs.insert(Job {
                id: JobId(1),
                kind: JobKind::Dig,
                target: dig_target,
                created_tick: 0,
                retry_after: 0,
            }));
        }
        world.ecs.resource_mut::<super::Tick>().0 = 100;
        let mut schedule = bevy_ecs::schedule::Schedule::default();
        schedule.add_systems(super::claim_jobs);

        schedule.run(&mut world.ecs);

        for (id, job) in world.claims() {
            let expected = if id == miner {
                Some(JobId(1))
            } else if id == hauler {
                Some(JobId(0))
            } else {
                None
            };
            assert_eq!(job, expected, "dwarf {id:?}");
        }
    }

    #[test]
    fn a_job_with_no_free_dwarf_of_its_trade_gets_no_retry_stamp() {
        let mut world = World::generate(42, Dims::DEFAULT);
        for id in 0..5 {
            set_profession(&mut world, id, super::Profession::Miner);
        }
        let (_, near) = dwarf_of(&world, super::Profession::Miner, 0);
        let stone = free_cell_beside(&world, near, &[]);
        let pile = free_cell_beside(&world, stone, &[stone]);
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(50), stone));
        world.ecs.resource_mut::<super::Zones>().0.insert(pile);
        assert!(world.ecs.resource_mut::<Jobs>().insert(Job {
            id: JobId(0),
            kind: JobKind::Haul { item: 50 },
            target: stone,
            created_tick: 0,
            retry_after: 0,
        }));
        world.ecs.resource_mut::<super::Tick>().0 = 100;
        let mut schedule = bevy_ecs::schedule::Schedule::default();
        schedule.add_systems(super::claim_jobs);

        schedule.run(&mut world.ecs);

        assert_eq!(world.jobs()[0].retry_after, 0, "no miner may stamp a haul");
        assert!(world.claims().iter().all(|(_, job)| job.is_none()));

        // Control: with one hauler free, the same job is claimed rather than ignored.
        set_profession(&mut world, 3, super::Profession::Hauler);
        schedule.run(&mut world.ecs);
        assert_eq!(world.claims()[3], (super::Id(3), Some(JobId(0))));
    }

    /// Three unclaimed haul jobs, five haulers, and one `claim_jobs` run: how many goal and
    /// delivery sets it built. Every hauler holds a job except `free_hauler`.
    fn claim_set_builds(world: &mut World, free_hauler: Option<u32>) -> usize {
        for id in 0..5 {
            set_profession(world, id, super::Profession::Hauler);
        }
        let (_, near) = dwarf_of(world, super::Profession::Hauler, 3);
        let mut taken = vec![];
        let pile = free_cell_beside(world, near, &taken);
        taken.push(pile);
        world.ecs.resource_mut::<super::Zones>().0.insert(pile);
        for item in 50..53 {
            let stone = free_cell_beside(world, near, &taken);
            taken.push(stone);
            world
                .ecs
                .spawn((super::Item(super::ItemKind::Stone), super::Id(item), stone));
            assert!(world.ecs.resource_mut::<Jobs>().insert(Job {
                id: JobId(item - 50),
                kind: JobKind::Haul { item },
                target: stone,
                created_tick: 0,
                retry_after: 0,
            }));
        }
        {
            let mut query = world.ecs.query::<(&super::Id, &mut super::CurrentJob)>();
            for (id, mut current) in query.iter_mut(&mut world.ecs) {
                current.0 = (Some(id.0) != free_hauler).then_some(JobId(100 + id.0));
            }
        }
        world.ecs.resource_mut::<super::Tick>().0 = 100;
        let mut schedule = bevy_ecs::schedule::Schedule::default();
        // The counter is thread-local: a multi-threaded executor (workspace feature unification)
        // would run the system on another thread and the test would read 0 whatever it built.
        schedule.set_executor(bevy_ecs::schedule::SingleThreadedExecutor::new());
        schedule.add_systems(super::claim_jobs);
        super::CLAIM_SET_BUILDS.with(|n| n.set(0));
        schedule.run(&mut world.ecs);
        super::CLAIM_SET_BUILDS.with(|n| n.get())
    }

    #[test]
    fn claim_jobs_builds_no_goal_sets_when_every_hauler_is_busy() {
        let mut world = World::generate(42, Dims::DEFAULT);
        assert_eq!(claim_set_builds(&mut world, None), 0);
        assert_eq!(world.jobs().len(), 3);
        assert!(world.jobs().iter().all(|job| job.retry_after == 0));
    }

    #[test]
    fn claim_jobs_still_builds_sets_and_claims_when_one_hauler_is_free() {
        let mut world = World::generate(42, Dims::DEFAULT);
        assert!(claim_set_builds(&mut world, Some(3)) > 0);
        assert_eq!(world.claims()[3], (super::Id(3), Some(JobId(0))));
    }

    /// A 20 x 20 plate at z = 1 in solid stone, five miners on it, and one dig no miner can reach:
    /// its only open side is a one-cell pocket at x = 21, walled off from the plate by the cell at
    /// `(20, 10, 1)`, which is returned as `wall` (solid, or open when `corridor`). The dig is
    /// queued by one step. Returns the world, a plate cell, and `wall`.
    fn pocket_world(corridor: bool) -> (World, Pos, Pos) {
        let mut world = World::generate(42, Dims::DEFAULT);
        let dims = world.dims();
        let at = |x: i32, y: i32| Pos { x, y, z: 1 };
        let mut tiles = vec![Tile::Solid(Material::Stone); world.tiles().len()];
        let idx = |p: Pos| super::worldgen::index(dims, p.x as u32, p.y as u32, p.z as u32);
        for y in 0..20 {
            for x in 0..20 {
                tiles[idx(at(x, y))] = Tile::Empty;
            }
        }
        let wall = at(20, 10);
        if corridor {
            tiles[idx(wall)] = Tile::Empty;
        }
        tiles[idx(at(21, 10))] = Tile::Empty;
        world.ecs.resource_mut::<Terrain>().tiles = tiles;
        stand_miners_at(&mut world, std::array::from_fn(|i| at(2 + 2 * i as i32, 2)));
        world.apply_command(super::SimCommand::Designate {
            kind: super::DesignationKind::Dig,
            rect: super::Rect {
                min: at(22, 10),
                max: at(22, 10),
            },
        });
        world.step();
        assert_eq!(world.jobs().len(), 1, "the dig is queued");
        (world, at(2, 2), wall)
    }

    /// 13.8b Task 17: opens a room of 81 cells onto the sealed pocket, from (21, 1) to (29, 9), so the
    /// dig's faces lie in a pocket past `POCKET_CELLS` and a search for them from the plate floods
    /// the plate as before. Without it `astar_with_budget` answers from the one-cell pocket and the
    /// kept failures these tests pin are never made.
    fn open_a_room_behind_the_pocket(world: &mut World) {
        for y in 1..=9 {
            for x in 21..=29 {
                assert!(
                    world
                        .ecs
                        .resource_mut::<Terrain>()
                        .set_tile(Pos { x, y, z: 1 }, Tile::Empty)
                );
            }
        }
    }

    /// Failed floods `claim_jobs` has kept on the terrain.
    fn kept_floods(world: &World) -> usize {
        world
            .ecs
            .resource::<Terrain>()
            .kept_failures
            .lock()
            .unwrap()
            .1
            .len()
    }

    fn anyone_holds_a_job(world: &World) -> bool {
        world.claims().iter().any(|(_, job)| job.is_some())
    }

    // 13.8b AC 2. One dig no miner can reach, nothing else changing: its cooldown comes round
    // every 20 ticks, and each time the miners' component (the plate) was flooded again on `main`.
    // `claim_jobs` alone runs in a single-threaded executor: the counter is thread-local.
    #[test]
    fn an_unreachable_dig_is_flooded_once_not_once_per_cooldown() {
        let (mut world, spot, _) = pocket_world(false);
        open_a_room_behind_the_pocket(&mut world);
        let plate = walkable_area(&world, spot).len();
        assert_eq!(plate, 400, "the plate is the miners' whole component");
        let mut schedule = bevy_ecs::schedule::Schedule::default();
        schedule.set_executor(bevy_ecs::schedule::SingleThreadedExecutor::new());
        schedule.add_systems(super::claim_jobs);
        super::CLAIM_FAILED_FLOODED.with(|n| n.set(0));
        let start = world.tick();
        for tick in start..=start + 60 {
            world.ecs.resource_mut::<super::Tick>().0 = tick;
            schedule.run(&mut world.ecs);
        }
        let flooded = super::CLAIM_FAILED_FLOODED.with(|n| n.get());
        assert!(
            world.jobs()[0].retry_after > 0,
            "the dig was tried (and failed) at least once"
        );
        assert!(!anyone_holds_a_job(&world), "no miner can reach the dig");
        assert_eq!(
            flooded, plate,
            "one flood of the plate, however many cooldowns"
        );
    }

    // 13.8b AC 3 (i). A tile change that opens the route drops the kept failure: the dig is
    // claimed within a cooldown plus the longest reaction delay.
    #[test]
    fn a_tile_that_opens_the_route_drops_the_kept_failure() {
        let (mut world, _, wall) = pocket_world(false);
        open_a_room_behind_the_pocket(&mut world);
        for _ in 0..61 {
            world.step();
        }
        assert!(!anyone_holds_a_job(&world), "the dig is unreachable");
        assert!(kept_floods(&world) > 0, "a failed flood is kept");
        assert!(
            world
                .ecs
                .resource_mut::<Terrain>()
                .set_tile(wall, Tile::Empty)
        );
        let mut claimed = false;
        for _ in 0..50 {
            world.step();
            claimed |= anyone_holds_a_job(&world) || world.jobs().is_empty();
        }
        assert!(claimed, "the opened route must be claimed within 50 ticks");
    }

    // 13.8b AC 3 (ii). A stone alone walls the corridor; a hauler carries it away through the
    // sim's own haul job, which takes it out of `blocked` and drops the kept failure.
    #[test]
    fn a_stone_hauled_off_the_only_route_drops_the_kept_failure() {
        let (mut world, _, wall) = pocket_world(true);
        open_a_room_behind_the_pocket(&mut world);
        set_profession(&mut world, 4, super::Profession::Hauler);
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(50), wall));
        for _ in 0..61 {
            world.step();
        }
        assert!(!anyone_holds_a_job(&world), "the stone walls the corridor");
        assert!(kept_floods(&world) > 0, "a failed flood is kept");
        world
            .ecs
            .resource_mut::<super::Zones>()
            .0
            .insert(Pos { x: 10, y: 15, z: 1 });
        let stone_gone = |world: &mut World| {
            let mut carrying = world.ecs.query::<&super::Carrying>();
            carrying.iter(&world.ecs).any(|c| c.0 == Some(50))
                || world
                    .ecs
                    .query::<(&super::Id, &Pos)>()
                    .iter(&world.ecs)
                    .any(|(id, pos)| id.0 == 50 && *pos != wall)
        };
        let mut waited = 0;
        while !stone_gone(&mut world) {
            assert!(waited < 400, "the hauler never took the stone");
            assert!(
                !anyone_holds_a_job(&world) || world.claims()[4].1.is_some(),
                "only the hauler holds a job while the stone walls the corridor"
            );
            world.step();
            waited += 1;
        }
        let mut claimed = false;
        for _ in 0..50 {
            world.step();
            claimed |= world.claims()[..4].iter().any(|(_, job)| job.is_some())
                || world.jobs().iter().all(|job| job.kind != JobKind::Dig);
        }
        assert!(
            claimed,
            "the dig must be claimed within 50 ticks of the stone leaving"
        );
    }

    // 13.8b AC 6. Three haul jobs no hauler can start (their stones are walled into a pocket) and
    // one free hauler: each job builds a goal set and a delivery set, and the pile's free cells
    // are the same for all six. One `claim_jobs` call finds them once.
    #[test]
    fn claim_jobs_finds_the_pile_cells_once_per_call() {
        let (mut world, _, _) = pocket_world(false);
        set_profession(&mut world, 4, super::Profession::Hauler);
        world
            .ecs
            .resource_mut::<super::Zones>()
            .0
            .insert(Pos { x: 10, y: 15, z: 1 });
        for (item, y) in [(50, 9), (51, 10), (52, 11)] {
            let stone = Pos { x: 21, y, z: 1 };
            assert!(
                world
                    .ecs
                    .resource_mut::<Terrain>()
                    .set_tile(stone, Tile::Empty)
            );
            world
                .ecs
                .spawn((super::Item(super::ItemKind::Stone), super::Id(item), stone));
            assert!(world.ecs.resource_mut::<Jobs>().insert(Job {
                id: JobId(item),
                kind: JobKind::Haul { item },
                target: stone,
                created_tick: 0,
                retry_after: 0,
            }));
        }
        world.ecs.resource_mut::<super::Tick>().0 = 100;
        let mut schedule = bevy_ecs::schedule::Schedule::default();
        schedule.set_executor(bevy_ecs::schedule::SingleThreadedExecutor::new());
        schedule.add_systems(super::claim_jobs);
        super::PILE_TARGETS_CALLS.with(|n| n.set(0));
        super::CLAIM_SET_BUILDS.with(|n| n.set(0));
        schedule.run(&mut world.ecs);
        assert_eq!(
            super::CLAIM_SET_BUILDS.with(|n| n.get()),
            7,
            "three hauls build a goal set and a delivery set each, and the dig one goal set"
        );
        assert_eq!(super::PILE_TARGETS_CALLS.with(|n| n.get()), 1);
    }

    // 13.8b AC 5. Three miners hold digs and walk toward them: no stone is lifted, set down,
    // dropped or spawned, so `execute_jobs` builds the stone map once, not once per miner.
    #[test]
    fn execute_jobs_builds_the_stone_map_once_when_no_stone_moves() {
        let (mut world, _, _) = pocket_world(false);
        let dwarves: Vec<_> = world
            .ecs
            .query_filtered::<(bevy_ecs::entity::Entity, &super::Id), bevy_ecs::query::With<super::Dwarf>>()
            .iter(&world.ecs)
            .map(|(entity, id)| (id.0, entity))
            .collect();
        for (n, y) in [3, 5, 7].into_iter().enumerate() {
            let job = Job {
                id: JobId(20 + n as u32),
                kind: JobKind::Dig,
                target: Pos { x: 20, y, z: 1 },
                created_tick: 0,
                retry_after: 0,
            };
            assert!(world.ecs.resource_mut::<Jobs>().insert(job));
            let (_, entity) = dwarves.iter().find(|(id, _)| *id == n as u32).unwrap();
            world.ecs.get_mut::<super::CurrentJob>(*entity).unwrap().0 = Some(job.id);
        }
        super::STONE_MAP_BUILDS.with(|n| n.set(0));
        super::execute_jobs(&mut world.ecs);
        assert_eq!(super::STONE_MAP_BUILDS.with(|n| n.get()), 1);
    }

    // 13.8b Task 17 (AC 20). The dig's only face is the one-cell pocket behind the wall: a search
    // from the plate cannot reach it, and on `646fa2c0` it flooded the whole plate (400 cells) to
    // say so. Seat-like after the big dig: 11 ms a tick of blocked re-routes and 6 ms of claim
    // searches did this, nearly all for goals shut in under 64 cells.
    #[test]
    fn a_search_for_goals_shut_in_a_small_pocket_floods_nothing() {
        let (world, spot, wall) = pocket_world(false);
        let blocked = super::blocked_cells(world.emitters().iter().map(|(_, pos, _)| pos));
        let terrain = world.ecs.resource::<Terrain>();
        let goals = BTreeSet::from([Pos {
            x: wall.x + 1,
            ..wall
        }]);
        let budget = terrain.tiles.len();
        let mut left = budget;
        let (path, ran_out, explored) =
            super::astar_with_budget(terrain, &blocked, spot, &goals, &mut left);
        assert_eq!((path, ran_out), (None, false), "the pocket is out of reach");
        assert!(explored.is_empty(), "nothing flooded, so nothing to keep");
        assert_eq!(left, budget, "no cell was expanded");
    }

    // 13.8b Task 17. The pocket test asks whether the start can STEP into the pocket, not whether it
    // stands in it: a dwarf on a stone's cell (not walkable) beside the pocket still reaches it.
    #[test]
    fn a_start_on_a_blocked_cell_beside_a_small_pocket_still_reaches_it() {
        let (world, _, wall) = pocket_world(true);
        let blocked = BTreeSet::from([wall]);
        let terrain = world.ecs.resource::<Terrain>();
        let goal = Pos {
            x: wall.x + 1,
            ..wall
        };
        assert_eq!(
            super::astar(terrain, &blocked, wall, &BTreeSet::from([goal])),
            Some(vec![goal])
        );
    }

    // 13.8b Task 17. A start on its own goal is there, even where that cell is not walkable and so
    // in no pocket.
    #[test]
    fn a_start_on_its_own_blocked_goal_is_already_there() {
        let (world, _, wall) = pocket_world(true);
        let blocked = BTreeSet::from([wall]);
        let terrain = world.ecs.resource::<Terrain>();
        assert_eq!(
            super::astar(terrain, &blocked, wall, &BTreeSet::from([wall])),
            Some(Vec::new())
        );
    }

    // 13.8b Task 17 (AC 20). Three haulers walk to three loose stones: no stone is lifted, set
    // down, dropped or spawned, so `execute_jobs` finds the pile's free cells once, not once per
    // hauler (on `646fa2c0`: three times, about 3 ms a tick on seat-like after the big dig).
    #[test]
    fn execute_jobs_finds_the_pile_cells_once_when_no_stone_moves() {
        let (mut world, _, _) = pocket_world(false);
        world
            .ecs
            .resource_mut::<super::Zones>()
            .0
            .insert(Pos { x: 10, y: 15, z: 1 });
        let mut haulers = Vec::new();
        for (id, x) in [(0, 12), (1, 14), (2, 16)] {
            set_profession(&mut world, id, super::Profession::Hauler);
            let item = 50 + id;
            world.ecs.spawn((
                super::Item(super::ItemKind::Stone),
                super::Id(item),
                Pos { x, y: 8, z: 1 },
            ));
            assert!(world.ecs.resource_mut::<Jobs>().insert(Job {
                id: JobId(item),
                kind: JobKind::Haul { item },
                target: Pos { x, y: 8, z: 1 },
                created_tick: 0,
                retry_after: 0,
            }));
            haulers.push(hold_job(&mut world, id, JobId(item)));
        }
        super::PILE_FILLS.with(|n| n.set(0));
        super::execute_jobs(&mut world.ecs);
        for entity in haulers {
            assert!(
                world.ecs.get::<super::Path>(entity).is_some(),
                "every hauler has planned his walk to his stone"
            );
        }
        assert_eq!(super::PILE_FILLS.with(|n| n.get()), 1);
    }

    /// Gives dwarf `id` the job `job` with no path, as after a `clear_paths`.
    fn hold_job(world: &mut World, id: u32, job: JobId) -> super::Entity {
        let entity = dwarf_entity(world, id);
        world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(job);
        world.ecs.entity_mut(entity).remove::<super::Path>();
        entity
    }

    // 13.8b Task 11 (AC 14). Two miners on the plate hold digs whose only face is the sealed
    // pocket, with no path: both re-plans fail in one `execute_jobs` call. The plate is flooded
    // once, not once per miner (on `55cc430b`: 800 cells, two floods).
    #[test]
    fn failed_re_plans_in_one_component_flood_it_once() {
        let (mut world, spot, _) = pocket_world(false);
        open_a_room_behind_the_pocket(&mut world);
        let plate = walkable_area(&world, spot).len();
        assert_eq!(plate, 400, "the plate is the miners' whole component");
        let pocket_dig = world.jobs()[0].id;
        insert_dig(&mut world, 900, Pos { x: 21, y: 11, z: 1 });
        let first = hold_job(&mut world, 0, pocket_dig);
        let second = hold_job(&mut world, 1, JobId(900));
        super::REPLAN_FAILED_FLOODED.with(|n| n.set(0));
        super::execute_jobs(&mut world.ecs);
        for entity in [first, second] {
            assert_eq!(
                world.ecs.get::<super::CurrentJob>(entity).unwrap().0,
                None,
                "an unreachable re-plan lets the job go"
            );
        }
        assert_eq!(
            super::REPLAN_FAILED_FLOODED.with(|n| n.get()),
            plate,
            "one flood of the plate for both failed re-plans"
        );
    }

    // 13.8b Task 11. A failure remembered in one call is not used once `blocked` loses a cell in
    // it: miner 0's re-plan fails while a stone walls the corridor, hauler 1 then lifts the stone,
    // and miner 2's re-plan through the corridor must still find its path.
    #[test]
    fn a_stone_lifted_mid_call_lets_a_later_re_plan_through() {
        let (mut world, _, wall) = pocket_world(true);
        open_a_room_behind_the_pocket(&mut world);
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(50), wall));
        world
            .ecs
            .resource_mut::<super::Zones>()
            .0
            .insert(Pos { x: 10, y: 15, z: 1 });
        let pocket_dig = world.jobs()[0].id;
        insert_dig(&mut world, 900, Pos { x: 21, y: 11, z: 1 });
        assert!(world.ecs.resource_mut::<Jobs>().insert(Job {
            id: JobId(901),
            kind: JobKind::Haul { item: 50 },
            target: wall,
            created_tick: 0,
            retry_after: 0,
        }));
        let failing = hold_job(&mut world, 0, pocket_dig);
        let hauler = hold_job(&mut world, 1, JobId(901));
        *world.ecs.get_mut::<Pos>(hauler).unwrap() = Pos { x: 19, y: 10, z: 1 };
        world
            .ecs
            .entity_mut(hauler)
            .insert(super::WorkProgress(super::WORK_TICKS));
        let later = hold_job(&mut world, 2, JobId(900));
        super::execute_jobs(&mut world.ecs);
        assert_eq!(
            world.ecs.get::<super::CurrentJob>(failing).unwrap().0,
            None,
            "miner 0 re-planned while the stone walled the corridor"
        );
        assert_eq!(
            world.ecs.get::<super::Carrying>(hauler).unwrap().0,
            Some(50),
            "the hauler lifted the stone"
        );
        assert_eq!(
            world.ecs.get::<super::CurrentJob>(later).unwrap().0,
            Some(JobId(900)),
            "miner 2 still holds his dig"
        );
        assert_eq!(
            world
                .ecs
                .get::<super::Path>(later)
                .and_then(|path| path.0.last().copied()),
            Some(Pos { x: 21, y: 10, z: 1 }),
            "miner 2's re-plan reaches the pocket through the opened corridor"
        );
    }

    // 13.8b Task 13. A failed re-plan's flood is skipped only for a start whose goals are not in
    // it: miner 0's re-plan to the sealed pocket fails and floods the plate, and miner 1, on the
    // same plate, re-plans to a dig whose face is on the plate and must still find his path.
    #[test]
    fn a_failed_re_plan_leaves_a_reachable_dig_in_its_component_to_the_next_miner() {
        let (mut world, _, _) = pocket_world(false);
        open_a_room_behind_the_pocket(&mut world);
        let pocket_dig = world.jobs()[0].id;
        insert_dig(&mut world, 900, Pos { x: 20, y: 5, z: 1 });
        let failing = hold_job(&mut world, 0, pocket_dig);
        let later = hold_job(&mut world, 1, JobId(900));
        super::execute_jobs(&mut world.ecs);
        assert_eq!(
            world.ecs.get::<super::CurrentJob>(failing).unwrap().0,
            None,
            "miner 0's re-plan to the pocket failed first"
        );
        assert_eq!(
            world.ecs.get::<super::CurrentJob>(later).unwrap().0,
            Some(JobId(900)),
            "miner 1 still holds his dig"
        );
        assert_eq!(
            world
                .ecs
                .get::<super::Path>(later)
                .and_then(|path| path.0.last().copied()),
            Some(Pos { x: 19, y: 5, z: 1 }),
            "miner 1's re-plan reaches the dig's face on the plate"
        );
    }

    /// All five dwarves are miners, one per entry of `spots`, in ascending id order.
    fn stand_miners_at(world: &mut World, spots: [Pos; 5]) {
        for (id, spot) in spots.into_iter().enumerate() {
            set_profession(world, id as u32, super::Profession::Miner);
            let entity = world
                .ecs
                .iter_entities()
                .find(|entity| {
                    entity.contains::<super::Dwarf>()
                        && entity.get::<super::Id>().is_some_and(|i| i.0 == id as u32)
                })
                .unwrap()
                .id();
            *world.ecs.get_mut::<Pos>(entity).unwrap() = spot;
        }
    }

    /// The walkable area holding `from`: a flood over `astar_neighbours`, emitters closed.
    fn walkable_area(world: &World, from: Pos) -> BTreeSet<Pos> {
        let blocked = super::blocked_cells(world.emitters().iter().map(|(_, pos, _)| pos));
        let terrain = world.ecs.resource::<Terrain>();
        let mut area = BTreeSet::from([from]);
        let mut frontier = vec![from];
        while let Some(cell) = frontier.pop() {
            for next in super::astar_neighbours(terrain, &blocked, cell) {
                if area.insert(next) {
                    frontier.push(next);
                }
            }
        }
        area
    }

    fn insert_dig(world: &mut World, id: u32, target: Pos) {
        assert!(world.ecs.resource_mut::<Jobs>().insert(Job {
            id: JobId(id),
            kind: JobKind::Dig,
            target,
            created_tick: 0,
            retry_after: 0,
        }));
    }

    // #159 (13.7, AC1). On the real 256^2 valley the camp is one walkable area over
    // `MAX_ASTAR_NODES`. 25 one-cell sealed pockets each hold an unreachable dig (more than
    // `RETRY_COOLDOWN`), and the reachable dig is designated only after they have cycled for 100
    // ticks: designated together, the miners' reaction delays let it slip in ahead of them.
    // Prints one line for a human under `--nocapture`.
    #[test]
    fn a_reachable_dig_behind_unreachable_ones_is_dug_on_the_256_valley() {
        let mut world = World::generate_with_crew(super::DEFAULT_SEED, Dims::FRESH, 5);
        let dims = world.dims();
        let idx = |p: Pos| super::worldgen::index(dims, p.x as u32, p.y as u32, p.z as u32);
        let spots: [Pos; 5] = std::array::from_fn(|i| world.dwarves()[i].1);
        let mut tiles = world.tiles().to_vec();
        let mut pockets = Vec::new();
        let mut targets = Vec::new();
        for k in 0..25_i32 {
            let pocket = Pos {
                x: 20 + 4 * k,
                y: 20,
                z: 1,
            };
            let target = Pos {
                x: pocket.x + 1,
                ..pocket
            };
            // Precondition: the pocket is sealed, so its dig can never be reached.
            for cell in [
                target,
                Pos {
                    x: pocket.x - 1,
                    ..pocket
                },
                Pos {
                    y: pocket.y - 1,
                    ..pocket
                },
                Pos {
                    y: pocket.y + 1,
                    ..pocket
                },
                Pos {
                    z: pocket.z - 1,
                    ..pocket
                },
                Pos {
                    z: pocket.z + 1,
                    ..pocket
                },
            ] {
                assert!(
                    matches!(tiles[idx(cell)], Tile::Solid(_)),
                    "{cell:?} around pocket {pocket:?} must be Solid"
                );
            }
            tiles[idx(pocket)] = Tile::Empty;
            pockets.push(pocket);
            targets.push(target);
        }
        let near = Pos {
            x: spots[0].x + 3,
            ..spots[0]
        };
        tiles[idx(near)] = Tile::Solid(Material::Stone);
        world.ecs.resource_mut::<Terrain>().tiles = tiles;
        stand_miners_at(&mut world, spots);
        // Precondition: dwarf 0's walkable area is over the node budget and holds no pocket.
        let camp = walkable_area(&world, spots[0]);
        assert!(
            camp.len() > super::MAX_ASTAR_NODES,
            "the camp area ({} cells) must exceed the node budget",
            camp.len()
        );
        assert!(
            pockets.iter().all(|pocket| !camp.contains(pocket)),
            "no pocket may be part of the camp area"
        );

        for target in &targets {
            world.apply_command(super::SimCommand::Designate {
                kind: super::DesignationKind::Dig,
                rect: super::Rect {
                    min: *target,
                    max: *target,
                },
            });
        }
        for _ in 0..100 {
            world.step();
        }
        // Without this a designate filter that dropped the pocket digs would pass on `main`'s budget.
        assert_eq!(world.jobs().len(), 25, "the 25 pocket digs are queued");
        let designated = world.tick();
        world.apply_command(super::SimCommand::Designate {
            kind: super::DesignationKind::Dig,
            rect: super::Rect {
                min: near,
                max: near,
            },
        });

        let mut claimed_at = None;
        while world.tick() < designated + 60 {
            world.step();
            if let Some(job) = world.claims().iter().find_map(|(_, job)| *job) {
                claimed_at = Some((world.tick(), job));
                break;
            }
        }
        let Some((claimed, job)) = claimed_at else {
            println!("never claimed by tick {}", world.tick());
            panic!(
                "the reachable dig must be claimed within 60 ticks of its designation (tick {designated})"
            );
        };
        let late = world
            .jobs()
            .into_iter()
            .find(|queued| queued.target == near)
            .expect("the late dig is queued")
            .id;
        assert_eq!(job, late, "the claim must be the late, reachable dig");
        let mut dug_at = None;
        while world.tick() < designated + 300 {
            world.step();
            if world.tiles()[idx(near)] == Tile::Empty {
                dug_at = Some(world.tick());
                break;
            }
        }
        match dug_at {
            Some(dug) => println!("claimed at tick {claimed}, dug at tick {dug}"),
            None => println!(
                "claimed at tick {claimed}, never dug by tick {}",
                world.tick()
            ),
        }
        assert!(
            dug_at.is_some(),
            "the reachable dig must be dug within 300 ticks of its designation"
        );
    }

    // #159 (12.4, AC11). Each dwarf stands on his own 11,000-cell plate (a separate component).
    // 25 unreachable digs (more than RETRY_COOLDOWN, so stamp-and-stop cannot pass) are queued
    // ahead of one reachable dig on plate 4. Replaces
    // `claim_jobs_bounds_aggregate_astar_expansions_per_tick`, whose first assert pinned this very
    // starvation. Since 13.7 no budget runs out; the five floods cost 55,000 nodes in sum, which
    // is what a per-tick budget of `MAX_ASTAR_NODES` could not afford.
    #[test]
    fn a_reachable_job_behind_unreachable_ones_is_claimed_when_areas_sum_past_the_budget() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let dims = world.dims();
        let mut tiles = vec![Tile::Solid(Material::Stone); world.tiles().len()];
        // Plate k is the floor at z = 1 + 2k, stone above and below, so no plate touches another.
        for plate in 0..5_u32 {
            for y in 0..100 {
                for x in 0..110 {
                    tiles[super::worldgen::index(dims, x, y, 1 + 2 * plate)] = Tile::Empty;
                }
            }
        }
        for job in 0..25_u32 {
            let work = Pos {
                x: 3 + 2 * job as i32,
                y: 2,
                z: 20,
            };
            tiles[super::worldgen::index(dims, work.x as u32, work.y as u32, work.z as u32)] =
                Tile::Empty;
        }
        let reachable = Pos { x: 50, y: 50, z: 9 };
        tiles[super::worldgen::index(dims, 50, 50, 9)] = Tile::Solid(Material::Stone);
        world.ecs.resource_mut::<Terrain>().tiles = tiles;
        stand_miners_at(
            &mut world,
            std::array::from_fn(|plate| Pos {
                x: 0,
                y: 0,
                z: 1 + 2 * plate as i32,
            }),
        );
        for job in 0..25_u32 {
            insert_dig(
                &mut world,
                job,
                Pos {
                    x: 2 + 2 * job as i32,
                    y: 2,
                    z: 20,
                },
            );
        }
        insert_dig(&mut world, 25, reachable);
        world.ecs.resource_mut::<super::Tick>().0 = 100;
        let mut schedule = bevy_ecs::schedule::Schedule::default();
        schedule.add_systems(super::claim_jobs);

        schedule.run(&mut world.ecs);

        assert_eq!(
            world.claims()[4],
            (super::Id(4), Some(JobId(25))),
            "the plate-4 miner must claim the reachable dig on the first claim tick"
        );
    }

    /// Solid stone except one 55,003-cell walkable area (five plates joined by ramp staircases),
    /// from (0, 0, 1). It floods past `MAX_ASTAR_NODES`, the size at which `main`'s claim budget ran out.
    fn joined_plates(world: &World) -> Vec<Tile> {
        let dims = world.dims();
        let idx =
            |x: i32, y: i32, z: i32| super::worldgen::index(dims, x as u32, y as u32, z as u32);
        let mut tiles = vec![Tile::Solid(Material::Stone); world.tiles().len()];
        for plate in 0..5_i32 {
            for y in 0..100 {
                for x in 0..110 {
                    tiles[idx(x, y, 1 + 2 * plate)] = Tile::Empty;
                }
            }
        }
        // A ramp staircase at row y = 99 joins plate z to plate z + 2. A move up needs a Ramp under
        // the LOWER cell.
        for k in 0..4_i32 {
            let z = 1 + 2 * k;
            tiles[idx(108, 99, z - 1)] = Tile::Ramp(Material::Stone);
            tiles[idx(109, 99, z + 1)] = Tile::Empty;
            tiles[idx(109, 99, z)] = Tile::Ramp(Material::Stone);
            tiles[idx(110, 99, z + 2)] = Tile::Empty;
        }
        tiles
    }

    // #159 (13.7, AC3). One miner in a 55,003-cell area (five plates joined by ramp staircases,
    // over `MAX_ASTAR_NODES`), four in sealed one-cell pockets, 10 unreachable digs, then one
    // reachable dig in his area. Each unreachable dig is answered with one flood and stamped on the
    // first claim tick, and the reachable dig is claimed on that same tick; twenty ticks later the
    // 10 are attempted again and re-stamped, and they are still queued.
    #[test]
    fn unreachable_digs_are_stamped_in_one_flood_and_retried_after_the_cooldown() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let dims = world.dims();
        let idx =
            |x: i32, y: i32, z: i32| super::worldgen::index(dims, x as u32, y as u32, z as u32);
        let mut tiles = joined_plates(&world);
        let pockets = [120, 122, 124, 126].map(|x| Pos { x, y: 120, z: 20 });
        for pocket in pockets {
            tiles[idx(pocket.x, pocket.y, pocket.z)] = Tile::Empty;
        }
        for job in 0..10_i32 {
            tiles[idx(3 + 2 * job, 2, 20)] = Tile::Empty;
        }
        tiles[idx(5, 5, 1)] = Tile::Solid(Material::Stone);
        world.ecs.resource_mut::<Terrain>().tiles = tiles;
        stand_miners_at(
            &mut world,
            [
                Pos { x: 0, y: 0, z: 1 },
                pockets[0],
                pockets[1],
                pockets[2],
                pockets[3],
            ],
        );
        // Precondition: miner 0's area is over the node budget, or `main`'s budget passes too.
        let area = walkable_area(&world, Pos { x: 0, y: 0, z: 1 }).len();
        assert!(
            area > super::MAX_ASTAR_NODES,
            "the joined plates ({area} cells) must exceed the node budget"
        );
        for job in 0..10_u32 {
            insert_dig(
                &mut world,
                job,
                Pos {
                    x: 2 + 2 * job as i32,
                    y: 2,
                    z: 20,
                },
            );
        }
        insert_dig(&mut world, 10, Pos { x: 5, y: 5, z: 1 });
        let mut schedule = bevy_ecs::schedule::Schedule::default();
        schedule.add_systems(super::claim_jobs);

        world.ecs.resource_mut::<super::Tick>().0 = 100;
        schedule.run(&mut world.ecs);
        let stamps: Vec<u64> = world.jobs().iter().map(|job| job.retry_after).collect();
        let mut expected = vec![0; 11];
        expected[..10].fill(120);
        assert_eq!(
            stamps, expected,
            "all 10 unreachable digs are stamped on the first claim tick; the reachable one is not"
        );
        assert_eq!(
            world.claims()[0].1,
            Some(JobId(10)),
            "miner 0 claims the reachable dig on the first claim tick"
        );

        let queued = world.jobs().len();
        for tick in 101..=120_u64 {
            world.ecs.resource_mut::<super::Tick>().0 = tick;
            schedule.run(&mut world.ecs);
            let stamps: Vec<u64> = world.jobs().iter().map(|job| job.retry_after).collect();
            expected[..10].fill(if tick < 120 { 120 } else { 140 });
            assert_eq!(
                stamps, expected,
                "tick {tick}: the 10 are re-stamped only when the cooldown ends at 120"
            );
        }
        assert_eq!(
            world.jobs().len(),
            queued,
            "the unreachable digs stay queued"
        );
    }

    // #159 (13.7 review, decision 1). Miner 0 stands on a 50,800-cell plate. His dig sits at the end
    // of a sealed corridor one level up, reached only by a ramp at the plate's far corner, so the
    // heuristic points almost straight at it and every search from the plate floods the whole
    // plate first: past `MAX_ASTAR_NODES`. Any tile change anywhere clears every path
    // (`clear_paths`), so a walker re-plans from where he stands. A re-plan capped at
    // `MAX_ASTAR_NODES` gave up, released the claim to a 20-tick cooldown and re-claimed it, over
    // and over, and the dig was never reached. Here a far tile changes every 8 ticks: the
    // two-hundred bench's rate (324 digs and cuts in 2,500 ticks).
    #[test]
    fn a_far_claim_is_kept_through_terrain_churn_past_the_node_cap() {
        let mut world = World::generate_with_crew(super::DEFAULT_SEED, Dims::FRESH, 5);
        let dims = world.dims();
        let idx = |p: Pos| super::worldgen::index(dims, p.x as u32, p.y as u32, p.z as u32);
        let mut tiles = vec![Tile::Solid(Material::Stone); world.tiles().len()];
        let open = |tiles: &mut [Tile], x: i32, y: i32, z: i32| {
            tiles[idx(Pos { x, y, z })] = Tile::Empty;
        };
        for y in 0..200 {
            for x in 0..254 {
                open(&mut tiles, x, y, 1);
            }
        }
        // The ramp up at the far corner, joined_plates' staircase shape.
        tiles[idx(Pos {
            x: 252,
            y: 199,
            z: 0,
        })] = Tile::Ramp(Material::Stone);
        tiles[idx(Pos {
            x: 253,
            y: 199,
            z: 1,
        })] = Tile::Ramp(Material::Stone);
        open(&mut tiles, 253, 199, 2);
        // The corridor at z = 3, over solid z = 2: north, west, then south to the dig at (1, 0, 3).
        for y in 199..=250 {
            open(&mut tiles, 254, y, 3);
        }
        for x in 1..254 {
            open(&mut tiles, x, 250, 3);
        }
        for y in 1..250 {
            open(&mut tiles, 1, y, 3);
        }
        let pockets = [120, 122, 124, 126].map(|x| Pos { x, y: 120, z: 20 });
        for pocket in pockets {
            open(&mut tiles, pocket.x, pocket.y, pocket.z);
        }
        let start = Pos { x: 0, y: 0, z: 1 };
        let target = Pos { x: 1, y: 0, z: 3 };
        world.ecs.resource_mut::<Terrain>().tiles = tiles;
        stand_miners_at(
            &mut world,
            [start, pockets[0], pockets[1], pockets[2], pockets[3]],
        );
        // Precondition: the dig is reachable, and a search capped at the node budget gives up on it.
        let blocked = super::blocked_cells(world.emitters().iter().map(|(_, pos, _)| pos));
        let terrain = world.ecs.resource::<Terrain>();
        let goals: BTreeSet<Pos> = super::side_neighbours(target)
            .into_iter()
            .filter(|cell| super::is_walkable(terrain, &blocked, *cell))
            .collect();
        assert!(
            super::astar(terrain, &blocked, start, &goals).is_none(),
            "the walk must flood past MAX_ASTAR_NODES"
        );
        assert!(
            super::astar_with_budget(terrain, &blocked, start, &goals, &mut terrain.tiles.len())
                .0
                .is_some(),
            "the dig must be reachable"
        );

        world.apply_command(super::SimCommand::Designate {
            kind: super::DesignationKind::Dig,
            rect: super::Rect {
                min: target,
                max: target,
            },
        });
        world.step();
        assert_eq!(world.jobs().len(), 1, "the dig is queued");
        let dig = world.jobs()[0].id;
        let far = Pos {
            x: 255,
            y: 255,
            z: 30,
        };
        let (mut claims, mut releases, mut held) = (0, 0, false);
        let end = world.tick() + 200;
        while world.tick() < end {
            if world.tick().is_multiple_of(8) {
                let tile = if world.tile(far) == Some(Tile::Solid(Material::Stone)) {
                    Tile::Solid(Material::Soil)
                } else {
                    Tile::Solid(Material::Stone)
                };
                assert!(world.set_tile(far, tile));
            }
            world.step();
            let holds = world.claims()[0].1 == Some(dig);
            claims += usize::from(holds && !held);
            releases += usize::from(held && !holds);
            held = holds;
        }
        println!(
            "claims={claims} releases={releases} by tick {}",
            world.tick()
        );
        assert_eq!(
            (claims, releases),
            (1, 0),
            "miner 0 must claim the far dig once and keep it through the churn"
        );
        assert_ne!(world.dwarves()[0].1, start, "miner 0 walks toward the dig");
    }

    // #159 (13.7). Miner 0 in the joined plates cannot reach dig 0, which sits beside miner 1's
    // sealed pocket: his failed flood is cached, and miner 1 must claim it on the same tick (no
    // stamp-and-stop, no leaving the dwarf loop). Haul 1 follows, unreachable for hauler 2 in his
    // own pocket: it is stamped, because the trade filter comes before `attempted`, so miner 0
    // neither stamps nor blocks it. Dig 2 comes after both, beside miner 3's pocket: miner 0's
    // cached flood skips it, and miner 3 must still claim it.
    #[test]
    fn a_job_miner_zero_cannot_reach_goes_to_the_next_of_his_trade_and_others_still_stamp() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let dims = world.dims();
        let idx = |p: Pos| super::worldgen::index(dims, p.x as u32, p.y as u32, p.z as u32);
        let mut tiles = joined_plates(&world);
        let pocket = |x, y| Pos { x, y, z: 20 };
        let (stone, pile) = (pocket(124, 124), pocket(126, 124));
        let spots = [
            Pos { x: 0, y: 0, z: 1 },
            pocket(120, 120),
            pocket(124, 120),
            pocket(126, 120),
            pocket(120, 124),
        ];
        for cell in spots[1..].iter().chain([&stone, &pile]) {
            tiles[idx(*cell)] = Tile::Empty;
        }
        world.ecs.resource_mut::<Terrain>().tiles = tiles;
        stand_miners_at(&mut world, spots);
        set_profession(&mut world, 2, super::Profession::Hauler);
        // Dig 0's only work position is miner 1's pocket.
        insert_dig(&mut world, 0, pocket(121, 120));
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(50), stone));
        world.ecs.resource_mut::<super::Zones>().0.insert(pile);
        assert!(world.ecs.resource_mut::<Jobs>().insert(Job {
            id: JobId(1),
            kind: JobKind::Haul { item: 50 },
            target: stone,
            created_tick: 0,
            retry_after: 0,
        }));
        // Dig 2's only work position is miner 3's pocket.
        insert_dig(&mut world, 2, pocket(127, 120));
        world.ecs.resource_mut::<super::Tick>().0 = 100;
        let mut schedule = bevy_ecs::schedule::Schedule::default();
        schedule.add_systems(super::claim_jobs);

        schedule.run(&mut world.ecs);

        assert_eq!(
            world.claims()[1],
            (super::Id(1), Some(JobId(0))),
            "miner 1 claims the dig miner 0 cannot reach, on the same tick"
        );
        assert!(world.claims()[0].1.is_none());
        assert_eq!(
            world.claims()[3],
            (super::Id(3), Some(JobId(2))),
            "miner 3 claims dig 2 on the same tick, past miner 0's cached flood"
        );
        let stamps: Vec<u64> = world.jobs().iter().map(|job| job.retry_after).collect();
        assert_eq!(
            stamps,
            [0, 120, 0],
            "the claimed dig is unstamped; the unreachable haul is stamped"
        );
    }

    #[test]
    fn retry_claim_keeps_the_job_and_sets_twenty_tick_cooldown() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let job = Job {
            id: JobId(0),
            kind: JobKind::Dig,
            target: Pos { x: 20, y: 20, z: 8 },
            created_tick: 0,
            retry_after: 0,
        };
        assert!(world.ecs.resource_mut::<Jobs>().insert(job));
        world.ecs.resource_mut::<super::Tick>().0 = 7;
        let entity = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(0)))
            .expect("dwarf zero exists")
            .id();
        world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(job.id);
        world
            .ecs
            .entity_mut(entity)
            .insert((super::Path(Vec::new()), super::WorkProgress(2)));

        super::retry_claim(&mut world.ecs, entity, job.id);

        assert_eq!(world.jobs()[0].retry_after, 27);
        assert_eq!(world.claims()[0].1, None);
        assert!(!world.ecs.entity(entity).contains::<super::Path>());
        assert!(!world.ecs.entity(entity).contains::<super::WorkProgress>());
    }

    #[test]
    fn astar_finds_the_literal_shortest_corridor_path_repeatably() {
        let terrain = flat_terrain(5, 1);
        let from = Pos { x: 0, y: 0, z: 1 };
        let goal = Pos { x: 4, y: 0, z: 1 };
        let goals = BTreeSet::from([goal]);
        let expected = vec![
            Pos { x: 1, y: 0, z: 1 },
            Pos { x: 2, y: 0, z: 1 },
            Pos { x: 3, y: 0, z: 1 },
            Pos { x: 4, y: 0, z: 1 },
        ];

        assert_eq!(
            super::astar(&terrain, &NO_FIRE, from, &goals),
            Some(expected.clone())
        );
        assert_eq!(
            super::astar(&terrain, &NO_FIRE, from, &goals),
            Some(expected)
        );
    }

    /// Manual resolution instrument for story 10.6.  It uses the existing private A* directly,
    /// without making pathfinding a public benchmark API or changing its behaviour.
    #[test]
    #[ignore = "manual resolution-bench measurement; run with --ignored --nocapture"]
    fn resolution_bench_times_existing_astar_on_subdivided_flat_grids() {
        for (k, edge, expected_found) in [(1, 128, true), (2, 256, false), (4, 512, false)] {
            let terrain = flat_terrain(edge, edge);
            let from = Pos { x: 0, y: 0, z: 1 };
            let goal = Pos {
                x: edge as i32 - 1,
                y: edge as i32 - 1,
                z: 1,
            };
            let started = Instant::now();
            let path = super::astar(&terrain, &NO_FIRE, from, &BTreeSet::from([goal]));
            println!(
                "resolution-astar sim_k={k} edge={edge} path_found={} elapsed_seconds={:.6}",
                path.is_some(),
                started.elapsed().as_secs_f64(),
            );
            // The simulated dwarf's existing aggregate node budget stops this diagonal query at
            // k=2 and k=4; that is the cost finding, not a reason to weaken the benchmark grid.
            assert_eq!(
                path.is_some(),
                expected_found,
                "sim_k={k} node-budget result drifted"
            );
        }
    }

    #[test]
    fn astar_routes_a_dwarf_around_a_tree_trunk() {
        let mut terrain = flat_terrain(5, 3);
        let trunk = Pos { x: 2, y: 1, z: 1 };
        terrain.tiles[super::worldgen::index(terrain.dims, 2, 1, 1)] =
            Tile::Solid(Material::TreeTrunk);
        let from = Pos { x: 0, y: 1, z: 1 };
        let goal = Pos { x: 4, y: 1, z: 1 };

        let path = super::astar(&terrain, &NO_FIRE, from, &BTreeSet::from([goal]))
            .expect("dwarf can walk around a tree");

        assert_eq!(path.last(), Some(&goal));
        assert!(!path.contains(&trunk));
        assert_eq!(path.len(), 6, "tree must force a two-step detour");
    }

    #[test]
    fn astar_ties_break_on_position_not_insertion_order() {
        let terrain = flat_terrain(3, 3);
        let from = Pos { x: 0, y: 0, z: 1 };
        let goal = Pos { x: 2, y: 2, z: 1 };

        assert_eq!(
            super::astar(&terrain, &NO_FIRE, from, &BTreeSet::from([goal])),
            Some(vec![
                Pos { x: 0, y: 1, z: 1 },
                Pos { x: 0, y: 2, z: 1 },
                Pos { x: 1, y: 2, z: 1 },
                Pos { x: 2, y: 2, z: 1 },
            ])
        );
    }

    #[test]
    fn astar_crosses_only_a_ramp_backed_level_change() {
        let dims = Dims { x: 2, y: 1, z: 3 };
        let mut terrain = Terrain {
            dims,
            tiles: vec![Tile::Empty; 6],
            dirty: BTreeSet::new(),
            pile_ground: Default::default(),
            kept_failures: Default::default(),
        };
        terrain.tiles[super::worldgen::index(dims, 0, 0, 0)] = Tile::Solid(Material::Stone);
        terrain.tiles[super::worldgen::index(dims, 1, 0, 1)] = Tile::Solid(Material::Stone);
        super::worldgen::place_ramps(dims, &[0, 1], &mut terrain.tiles);
        let lower = Pos { x: 0, y: 0, z: 1 };
        let higher = Pos { x: 1, y: 0, z: 2 };

        assert_eq!(
            super::astar(&terrain, &NO_FIRE, lower, &BTreeSet::from([higher])),
            Some(vec![higher])
        );
        terrain.tiles[super::worldgen::index(dims, 0, 0, 0)] = Tile::Solid(Material::Stone);
        assert_eq!(
            super::astar(&terrain, &NO_FIRE, lower, &BTreeSet::from([higher])),
            None
        );
    }

    #[test]
    fn astar_prefers_the_shorter_ramp_route_over_a_flat_detour() {
        let dims = Dims { x: 4, y: 3, z: 5 };
        let mut terrain = Terrain {
            dims,
            tiles: vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize],
            dirty: BTreeSet::new(),
            pile_ground: Default::default(),
            kept_failures: Default::default(),
        };
        let heights = [
            ((0, 0), 3),
            ((0, 1), 3),
            ((0, 2), 3),
            ((1, 0), 3),
            ((1, 1), 1),
            ((1, 2), 2),
            ((2, 0), 3),
            ((2, 1), 2),
            ((2, 2), 1),
            ((3, 0), 2),
            ((3, 1), 1),
            ((3, 2), 3),
        ];
        let ramps = BTreeSet::from([
            (0, 0),
            (0, 2),
            (1, 0),
            (1, 2),
            (2, 0),
            (2, 1),
            (2, 2),
            (3, 0),
            (3, 1),
            (3, 2),
        ]);
        for ((x, y), z) in heights {
            terrain.tiles[super::worldgen::index(dims, x, y, z - 1)] = if ramps.contains(&(x, y)) {
                Tile::Ramp(Material::Stone)
            } else {
                Tile::Solid(Material::Stone)
            };
        }
        let goal = Pos { x: 2, y: 0, z: 3 };

        assert_eq!(
            super::astar(
                &terrain,
                &NO_FIRE,
                Pos { x: 1, y: 2, z: 2 },
                &BTreeSet::from([goal]),
            ),
            Some(vec![
                Pos { x: 2, y: 2, z: 1 },
                Pos { x: 2, y: 1, z: 2 },
                goal,
            ])
        );
    }

    #[test]
    fn astar_returns_none_for_a_walled_off_goal() {
        let mut terrain = flat_terrain(3, 1);
        let wall = Pos { x: 1, y: 0, z: 1 };
        terrain.set_tile(wall, Tile::Solid(Material::Stone));

        assert_eq!(
            super::astar(
                &terrain,
                &NO_FIRE,
                Pos { x: 0, y: 0, z: 1 },
                &BTreeSet::from([Pos { x: 2, y: 0, z: 1 }]),
            ),
            None
        );
    }

    #[test]
    fn astar_horizontal_neighbour_order_is_pinned() {
        let terrain = flat_terrain(3, 3);
        let center = Pos { x: 1, y: 1, z: 1 };

        assert_eq!(
            super::astar_neighbours(&terrain, &NO_FIRE, center),
            vec![
                Pos { x: 0, y: 1, z: 1 },
                Pos { x: 2, y: 1, z: 1 },
                Pos { x: 1, y: 0, z: 1 },
                Pos { x: 1, y: 2, z: 1 },
            ]
        );
    }

    #[test]
    fn astar_stops_at_the_node_cap() {
        // 224x224 = 50,176 standable positions against the 50,000 cap. The margin is TIGHT ON
        // PURPOSE and must stay that way: it has to sit BETWEEN the real cap and the smallest
        // widening the mutation set probes (`MAX_ASTAR_NODES is widened`, 50_000 -> 60_000). At
        // 50,176 a widened cap swallows the whole grid, the search succeeds, and this assertion
        // fails — which is how that mutation is killed. Widening the grid to "make the margin
        // safer" (tried at 3.2's review, 320x320) exhausts the budget under BOTH the real and the
        // widened cap, so the test passes either way and the mutation SURVIVES. Downward movement
        // of the constant is pinned by `astar_finds_a_path_well_inside_the_node_cap` below and by
        // `claim_jobs_bounds_aggregate_astar_expansions_per_tick`, not by this test.
        let terrain = flat_terrain(224, 224);

        assert_eq!(
            super::astar(
                &terrain,
                &NO_FIRE,
                Pos { x: 0, y: 0, z: 1 },
                &BTreeSet::from([Pos {
                    x: 223,
                    y: 223,
                    z: 1,
                }]),
            ),
            None
        );
    }

    #[test]
    fn astar_finds_a_path_well_inside_the_node_cap() {
        // The other direction, which the cap test alone cannot give: a search that SHOULD
        // succeed still does. Without this, lowering MAX_ASTAR_NODES to 1 leaves the cap test
        // green — it only ever asserts `None`.
        let terrain = flat_terrain(40, 40);

        let path = super::astar(
            &terrain,
            &NO_FIRE,
            Pos { x: 0, y: 0, z: 1 },
            &BTreeSet::from([Pos { x: 5, y: 5, z: 1 }]),
        )
        .expect("a 10-step goal on open ground is far inside the 50,000-node budget");
        assert_eq!(path.len(), 10, "shortest path is |dx| + |dy|");
    }

    #[test]
    fn execute_jobs_walks_then_digs_for_exactly_dig_work_ticks() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let start = world.dwarves()[0].1;
        let dx = if start.x + 2 < world.dims().x as i32 {
            1
        } else {
            -1
        };
        let work = Pos {
            x: start.x + dx,
            ..start
        };
        let target = Pos {
            x: start.x + 2 * dx,
            ..start
        };
        assert!(world.set_tile(
            Pos {
                z: work.z - 1,
                ..work
            },
            Tile::Solid(Material::Stone),
        ));
        assert!(world.set_tile(work, Tile::Empty));
        assert!(world.set_tile(target, Tile::Solid(Material::Stone)));
        world.drain_dirty();
        let job = Job {
            id: JobId(0),
            kind: JobKind::Dig,
            target,
            created_tick: 0,
            retry_after: 0,
        };
        assert!(world.ecs.resource_mut::<Jobs>().insert(job));
        world
            .ecs
            .resource_mut::<super::Designations>()
            .0
            .insert(target, super::DesignationKind::Dig);
        let entity = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(0)))
            .expect("dwarf zero exists")
            .id();
        world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(job.id);
        world
            .ecs
            .entity_mut(entity)
            .insert((super::Path(Vec::new()), super::WorkProgress(0)));

        super::execute_jobs(&mut world.ecs);
        assert_eq!(world.dwarves()[0].1, work);
        assert_eq!(world.dwarves()[0].2, JobState::Walk);
        // A literal, not `DIG_WORK_TICKS`: Wolf ruled ten swings at the client's five ticks each
        // (12.5 seat), and a loop bound by the constant would follow any change to it.
        for _ in 0..50 {
            super::execute_jobs(&mut world.ecs);
            assert_eq!(world.dwarves()[0].2, JobState::Work);
            assert_eq!(world.claims()[0].1, Some(JobId(0)));
        }
        super::execute_jobs(&mut world.ecs);

        assert_eq!(world.dwarves()[0].2, JobState::Idle);
        assert_eq!(world.claims()[0].1, None);
        assert!(world.jobs().is_empty());
        assert!(world.designations().is_empty());
        assert_eq!(world.tile(target), Some(Tile::Empty));
        assert_eq!(world.items(), vec![(super::Id(10), target)]);
        assert_eq!(world.drain_dirty(), vec![(target, Tile::Empty)]);
    }

    #[test]
    fn a_dig_mark_never_lands_on_a_tree_tile() {
        for material in [Material::TreeTrunk, Material::TreeFoliage] {
            let mut world = World::generate(42, Dims::DEFAULT);
            let work = world.dwarves()[0].1;
            let target = Pos {
                x: work.x + 1,
                ..work
            };
            assert!(world.set_tile(target, Tile::Solid(material)));
            let rect = super::Rect {
                min: target,
                max: target,
            };
            let kind = super::DesignationKind::Dig;
            assert_eq!(
                world.apply_command(super::SimCommand::Designate { kind, rect }),
                Some(super::Refusal::Designate { kind, rect }),
                "dig over {material:?}"
            );
            assert!(world.designations().is_empty(), "dig over {material:?}");
            // Stone beside it still takes the mark.
            assert!(world.set_tile(target, Tile::Solid(Material::Stone)));
            assert_eq!(
                world.apply_command(super::SimCommand::Designate { kind, rect }),
                None
            );
            assert_eq!(world.designations(), vec![(target, kind)]);
        }
    }

    #[test]
    fn a_channel_mark_never_lands_on_a_cell_standing_on_a_tree_tile() {
        for material in [Material::TreeTrunk, Material::TreeFoliage] {
            let mut world = World::generate(42, Dims::DEFAULT);
            let target = world.dwarves()[0].1;
            let below = Pos {
                z: target.z - 1,
                ..target
            };
            assert!(world.set_tile(below, Tile::Solid(material)));
            assert!(world.set_tile(target, Tile::Empty));
            let rect = super::Rect {
                min: target,
                max: target,
            };
            let kind = super::DesignationKind::Channel;
            assert_eq!(
                world.apply_command(super::SimCommand::Designate { kind, rect }),
                Some(super::Refusal::Designate { kind, rect }),
                "channel over {material:?}"
            );
            assert!(world.designations().is_empty(), "channel over {material:?}");
            assert!(world.set_tile(below, Tile::Solid(Material::Stone)));
            assert_eq!(
                world.apply_command(super::SimCommand::Designate { kind, rect }),
                None
            );
            assert_eq!(world.designations(), vec![(target, kind)]);
        }
    }

    // 12.10b D3 (#188): a channel under a fire would leave it hanging over a hole.
    #[test]
    fn a_channel_mark_is_refused_on_an_emitters_tile_only() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let (_, fire, _) = world.emitters()[0];
        let beside = Pos {
            x: fire.x + 1,
            ..fire
        };
        for cell in [fire, beside] {
            assert!(world.ecs.resource::<super::Terrain>().is_standable(cell));
        }
        let kind = super::DesignationKind::Channel;
        let rect = super::Rect {
            min: fire,
            max: fire,
        };
        assert_eq!(
            world.apply_command(super::SimCommand::Designate { kind, rect }),
            Some(super::Refusal::Designate { kind, rect })
        );
        assert!(world.designations().is_empty());
        // A rect over both keeps the cell beside the fire and drops the fire's.
        let rect = super::Rect {
            min: fire,
            max: beside,
        };
        assert_eq!(
            world.apply_command(super::SimCommand::Designate { kind, rect }),
            None
        );
        assert_eq!(world.designations(), vec![(beside, kind)]);
    }

    #[test]
    fn a_dig_mark_is_refused_beneath_an_emitter_only() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let (_, fire, _) = world.emitters()[0];
        let under = Pos {
            z: fire.z - 1,
            ..fire
        };
        let beside = Pos {
            x: under.x + 1,
            ..under
        };
        for cell in [under, beside] {
            assert!(world.set_tile(cell, Tile::Solid(Material::Stone)));
        }
        let kind = super::DesignationKind::Dig;
        let rect = super::Rect {
            min: under,
            max: under,
        };
        assert_eq!(
            world.apply_command(super::SimCommand::Designate { kind, rect }),
            Some(super::Refusal::Designate { kind, rect })
        );
        let rect = super::Rect {
            min: under,
            max: beside,
        };
        assert_eq!(
            world.apply_command(super::SimCommand::Designate { kind, rect }),
            None
        );
        assert_eq!(world.designations(), vec![(beside, kind)]);
    }

    // 12.10b D2: the cell two under the target must exist for the step to open into.
    #[test]
    fn a_channel_mark_is_refused_where_z_is_below_two() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let kind = super::DesignationKind::Channel;
        for (z, kept) in [(1, false), (2, true)] {
            let target = at(30, 30, z);
            assert!(world.set_tile(target, Tile::Empty));
            assert!(world.set_tile(at(30, 30, z - 1), Tile::Solid(Material::Stone)));
            assert!(world.ecs.resource::<super::Terrain>().is_standable(target));
            let rect = super::Rect {
                min: target,
                max: target,
            };
            let expected = (!kept).then_some(super::Refusal::Designate { kind, rect });
            assert_eq!(
                world.apply_command(super::SimCommand::Designate { kind, rect }),
                expected,
                "channel at z {z}"
            );
        }
        assert_eq!(world.designations(), vec![(at(30, 30, 2), kind)]);
    }

    #[test]
    fn execute_jobs_opens_a_step_down_and_lands_the_stone_up_top() {
        let mut world = World::generate(42, Dims::DEFAULT);
        // 12.9 AC13: the miner works from the next tile, so the target is the cell beside him.
        let stand = world.dwarves()[0].1;
        let target = Pos {
            x: stand.x + 1,
            ..stand
        };
        let below = Pos {
            z: target.z - 1,
            ..target
        };
        // 12.10b re-pin (was: `below` became `Ramp(Soil)` and the stone spawned on the target):
        // a channel digs `below` out, ramps the solid under it, and lands the stone beside the
        // worker.
        let base = Pos {
            z: target.z - 2,
            ..target
        };
        assert!(world.set_tile(below, Tile::Solid(Material::Soil)));
        assert!(world.set_tile(base, Tile::Solid(Material::Snow)));
        assert!(world.set_tile(target, Tile::Empty));
        world.drain_dirty();
        let job = Job {
            id: JobId(0),
            kind: JobKind::Channel,
            target,
            created_tick: 0,
            retry_after: 0,
        };
        assert!(world.ecs.resource_mut::<Jobs>().insert(job));
        let entity = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(0)))
            .expect("dwarf zero exists")
            .id();
        world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(job.id);
        world
            .ecs
            .entity_mut(entity)
            .insert((super::Path(Vec::new()), super::WorkProgress(0)));

        for _ in 0..super::DIG_WORK_TICKS {
            super::execute_jobs(&mut world.ecs);
            assert_eq!(world.dwarves()[0].2, JobState::Work);
            assert_eq!(world.claims()[0].1, Some(JobId(0)));
        }
        super::execute_jobs(&mut world.ecs);

        assert_eq!(world.tile(below), Some(Tile::Empty));
        assert_eq!(world.tile(base), Some(Tile::Ramp(Material::Snow)));
        let items = world.items();
        assert_eq!(items.len(), 1);
        let landed = items[0].1;
        let stand = world.dwarves()[0].1;
        assert_eq!(landed.z, stand.z, "the stone lands on the worker's level");
        assert_ne!(landed, stand, "never under a dwarf");
        assert!(
            (landed.x, landed.y) != (target.x, target.y),
            "never on the target or in its column, got {landed:?}"
        );
        assert_eq!(
            world.drain_dirty(),
            vec![(base, Tile::Ramp(Material::Snow)), (below, Tile::Empty)]
        );
    }

    #[test]
    fn a_channel_never_lands_its_stone_below_the_worker() {
        // 12.10b AC 4 (Wolf, at dev): the stone lands up top, never down in a pit. Here the
        // worker's nearest walkable tile is one ramp step DOWN, into an open pit cell west of him;
        // north and south are walled off, east is the target. The next free tile on his own level
        // is past the pit, two steps away.
        let mut world = World::generate(42, Dims::DEFAULT);
        let stand = world.dwarves()[0].1;
        let at = |dx: i32, dy: i32, dz: i32| Pos {
            x: stand.x + dx,
            y: stand.y + dy,
            z: stand.z + dz,
        };
        let target = at(1, 0, 0);
        assert!(world.set_tile(at(1, 0, -1), Tile::Solid(Material::Soil)));
        assert!(world.set_tile(at(1, 0, -2), Tile::Solid(Material::Snow)));
        assert!(world.set_tile(target, Tile::Empty));
        assert!(world.set_tile(at(0, 1, 0), Tile::Solid(Material::Stone)));
        assert!(world.set_tile(at(0, -1, 0), Tile::Solid(Material::Stone)));
        assert!(world.set_tile(at(-1, 0, 0), Tile::Empty));
        assert!(world.set_tile(at(-1, 0, -1), Tile::Empty));
        assert!(world.set_tile(at(-1, 0, -2), Tile::Ramp(Material::Stone)));
        assert!(world.set_tile(at(-2, 0, 0), Tile::Empty));
        assert!(world.set_tile(at(-2, 0, -1), Tile::Solid(Material::Stone)));
        let job = Job {
            id: JobId(0),
            kind: JobKind::Channel,
            target,
            created_tick: 0,
            retry_after: 0,
        };
        assert!(world.ecs.resource_mut::<Jobs>().insert(job));
        let entity = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(0)))
            .expect("dwarf zero exists")
            .id();
        world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(job.id);
        world
            .ecs
            .entity_mut(entity)
            .insert((super::Path(Vec::new()), super::WorkProgress(0)));

        for _ in 0..=super::DIG_WORK_TICKS {
            super::execute_jobs(&mut world.ecs);
        }

        assert_eq!(
            world.tile(at(1, 0, -1)),
            Some(Tile::Empty),
            "the channel was worked"
        );
        let items = world.items();
        assert_eq!(items.len(), 1);
        let landed = items[0].1;
        assert!(
            landed.z >= stand.z,
            "the stone lands at the worker's level or above, never in the pit: worker {stand:?}, \
             stone {landed:?}"
        );
    }

    #[test]
    fn a_channel_never_lands_its_stone_where_it_walls_a_dwarf_in() {
        // 12.10b (#182's rule kept for the new landing): the worker stands at the mouth of a
        // one-wide dead end, west of him, with a second dwarf at its far end. The mouth is the
        // first tile the landing search tries; a stone there would seal that dwarf in, so it lands
        // on open ground instead.
        let mut world = World::generate(42, Dims::DEFAULT);
        let stand = world.dwarves()[0].1;
        let at = |dx: i32, dy: i32, dz: i32| Pos {
            x: stand.x + dx,
            y: stand.y + dy,
            z: stand.z + dz,
        };
        let target = at(1, 0, 0);
        assert!(world.set_tile(at(1, 0, -1), Tile::Solid(Material::Soil)));
        assert!(world.set_tile(at(1, 0, -2), Tile::Solid(Material::Snow)));
        assert!(world.set_tile(target, Tile::Empty));
        let (mouth, end, open) = (at(-1, 0, 0), at(-2, 0, 0), at(0, -1, 0));
        for cell in [mouth, end, open] {
            assert!(world.set_tile(cell, Tile::Empty));
            assert!(world.set_tile(
                Pos {
                    z: cell.z - 1,
                    ..cell
                },
                Tile::Solid(Material::Stone)
            ));
        }
        for wall in [
            at(0, 1, 0),
            at(-1, 1, 0),
            at(-1, -1, 0),
            at(-2, 1, 0),
            at(-2, -1, 0),
            at(-3, 0, 0),
        ] {
            assert!(world.set_tile(wall, Tile::Solid(Material::Stone)));
        }
        // Every other dwarf out of the way, and dwarf one at the dead end.
        let others: Vec<_> = world
            .ecs
            .iter_entities()
            .filter(|entity| entity.contains::<super::Dwarf>())
            .filter(|entity| entity.get::<super::Id>() != Some(&super::Id(0)))
            .map(|entity| (entity.id(), *entity.get::<super::Id>().unwrap()))
            .collect();
        for (n, (entity, id)) in others.into_iter().enumerate() {
            let away = if id == super::Id(1) {
                end
            } else {
                at(0, -6 - n as i32, 0)
            };
            *world.ecs.get_mut::<Pos>(entity).unwrap() = away;
        }
        let job = Job {
            id: JobId(0),
            kind: JobKind::Channel,
            target,
            created_tick: 0,
            retry_after: 0,
        };
        assert!(world.ecs.resource_mut::<Jobs>().insert(job));
        let entity = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(0)))
            .expect("dwarf zero exists")
            .id();
        world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(job.id);
        world
            .ecs
            .entity_mut(entity)
            .insert((super::Path(Vec::new()), super::WorkProgress(0)));

        for _ in 0..=super::DIG_WORK_TICKS {
            super::execute_jobs(&mut world.ecs);
        }

        assert_eq!(
            world.tile(at(1, 0, -1)),
            Some(Tile::Empty),
            "the channel was worked"
        );
        let items = world.items();
        assert_eq!(items.len(), 1);
        assert_ne!(
            items[0].1, mouth,
            "a stone at the mouth walls the dwarf at the dead end in"
        );
        assert_eq!(
            items[0].1, open,
            "the stone lands on the open tile beside the worker"
        );
    }

    /// #193 (12.10b review): a rim room at `FIX_Z`; the channel target `(11, FIX_Y, FIX_Z - 1)`
    /// stands on a ramp, a step down from the rim and a step up from a two-cell pit at
    /// `FIX_Z - 2` where dwarf 1 stands. Dwarf 0 works the channel from the rim. With
    /// `second_link`, the row beside it is a second step from the rim into the pit. With
    /// `on_target` (#195), dwarf 1 stands on the target instead, and the pit is empty. With
    /// `bystanders` (#197), dwarves 2 and 3 stand on the worker's two nearest free rim tiles, so
    /// the block's nearest free tile is the second step's rim, `(10, FIX_Y + 1, FIX_Z)`.
    fn severing_pit(second_link: bool, on_target: bool, bystanders: bool) -> (World, Pos) {
        let mut world = solid_world();
        let room = (6..=10).flat_map(|x| (FIX_Y - 1..=FIX_Y + 1).map(move |y| at(x, y, FIX_Z)));
        carve(&mut world, room);
        let target = at(11, FIX_Y, FIX_Z - 1);
        let pit = at(12, FIX_Y, FIX_Z - 2);
        carve(&mut world, [target, pit, at(13, FIX_Y, FIX_Z - 2)]);
        assert!(world.set_tile(at(11, FIX_Y, FIX_Z - 2), Tile::Ramp(Material::Stone)));
        assert!(world.set_tile(at(12, FIX_Y, FIX_Z - 3), Tile::Ramp(Material::Stone)));
        if second_link {
            carve(
                &mut world,
                [at(11, FIX_Y + 1, FIX_Z - 1), at(12, FIX_Y + 1, FIX_Z - 2)],
            );
            assert!(world.set_tile(at(11, FIX_Y + 1, FIX_Z - 2), Tile::Ramp(Material::Stone)));
            assert!(world.set_tile(at(12, FIX_Y + 1, FIX_Z - 3), Tile::Ramp(Material::Stone)));
        }
        let dwarf_1 = if on_target { target } else { pit };
        crew_at(&mut world, at(10, FIX_Y, FIX_Z), dwarf_1, &[0]);
        if bystanders {
            for (id, spot) in [(2, at(9, FIX_Y, FIX_Z)), (3, at(10, FIX_Y - 1, FIX_Z))] {
                let entity = dwarf_entity(&world, id);
                *world.ecs.get_mut::<Pos>(entity).unwrap() = spot;
            }
        }
        let job = Job {
            id: JobId(0),
            kind: JobKind::Channel,
            target,
            created_tick: 0,
            retry_after: 0,
        };
        assert!(world.ecs.resource_mut::<Jobs>().insert(job));
        let entity = dwarf_entity(&world, 0);
        world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(job.id);
        world
            .ecs
            .entity_mut(entity)
            .insert((super::Path(Vec::new()), super::WorkProgress(0)));
        for _ in 0..=super::DIG_WORK_TICKS {
            super::execute_jobs(&mut world.ecs);
        }
        (world, target)
    }

    #[test]
    fn a_channel_that_would_cut_a_pit_off_from_its_rim_is_refused() {
        // #193: the target is the pit's last link to the rim. Opening it leaves dwarf 1 in a pit
        // with no step up, so the cut is undone and the target stays as the step.
        let (world, target) = severing_pit(false, false, false);
        assert_eq!(
            world.tile(at(11, FIX_Y, FIX_Z - 2)),
            Some(Tile::Ramp(Material::Stone)),
            "the target's ramp stays: cutting it cages the dwarf in the pit"
        );
        assert_eq!(
            world.tile(at(11, FIX_Y, FIX_Z - 3)),
            Some(Tile::Solid(Material::Stone))
        );
        assert!(world.items().is_empty(), "a refused cut yields nothing");
        let job = world.jobs().into_iter().find(|job| job.target == target);
        assert!(
            job.is_some_and(|job| job.retry_after > 0),
            "the channel waits for a retry"
        );
    }

    #[test]
    fn a_channel_beside_a_second_way_out_of_the_pit_is_worked() {
        // #193's other side: with another step from the rim into the pit, losing the target cuts
        // nobody off, so the channel opens.
        let (world, _) = severing_pit(true, false, false);
        assert_eq!(
            world.tile(at(11, FIX_Y, FIX_Z - 2)),
            Some(Tile::Empty),
            "the channel was worked"
        );
        assert_eq!(world.items().len(), 1);
    }

    #[test]
    fn a_channel_that_would_drop_the_dwarf_on_its_target_into_a_cut_off_pit_is_refused() {
        // #195: dwarf 1 stands ON the target. The cut drops it into the pit the cut severs from
        // the rim, so it counts where it will land, and the cut is refused.
        let (mut world, target) = severing_pit(false, true, false);
        assert_eq!(
            world.tile(at(11, FIX_Y, FIX_Z - 2)),
            Some(Tile::Ramp(Material::Stone)),
            "the target's ramp stays: cutting it drops the dwarf into a caged pit"
        );
        assert!(world.items().is_empty(), "a refused cut yields nothing");
        super::settle(&mut world.ecs);
        assert_eq!(
            world.dwarves()[1].1,
            target,
            "the dwarf still stands on the target"
        );
    }

    #[test]
    fn a_channel_under_a_dwarf_beside_a_second_way_out_is_worked() {
        // #195's other side: the dwarf on the target drops into a pit that keeps a second step
        // to the rim, so the cut cages nobody and opens.
        let (mut world, _) = severing_pit(true, true, false);
        assert_eq!(
            world.tile(at(11, FIX_Y, FIX_Z - 2)),
            Some(Tile::Empty),
            "the channel was worked"
        );
        assert_eq!(world.items().len(), 1);
        super::settle(&mut world.ecs);
        assert_eq!(
            world.dwarves()[1].1,
            at(11, FIX_Y, FIX_Z - 2),
            "the dwarf dropped into the pit"
        );
        assert!(climbs_to_the_rim(&mut world, 1), "and it can climb out");
    }

    #[test]
    fn a_channel_under_a_dwarf_does_not_land_its_block_on_the_pits_other_way_out() {
        // #197: the block's nearest free tile is the second step's rim. The dwarf on the target
        // falls into the pit, so the landing check counts it where it falls, and the block goes
        // elsewhere.
        let (mut world, _) = severing_pit(true, true, true);
        assert_eq!(
            world.tile(at(11, FIX_Y, FIX_Z - 2)),
            Some(Tile::Empty),
            "the channel was worked"
        );
        let items = world.items();
        assert_eq!(items.len(), 1);
        assert_ne!(
            items[0].1,
            at(10, FIX_Y + 1, FIX_Z),
            "a block on the second step's rim cages the dwarf that fell"
        );
        super::settle(&mut world.ecs);
        assert_eq!(world.dwarves()[1].1, at(11, FIX_Y, FIX_Z - 2));
        assert!(climbs_to_the_rim(&mut world, 1), "the dwarf can climb out");
    }

    #[test]
    fn a_dig_that_opens_a_caged_dwarfs_pocket_is_worked() {
        // #201 (the 12.10b seat save): dwarf 1 is caged in a one-cell pocket whose only way out is
        // the block dwarf 0 digs. Its stone lands on the target, which cages him no worse than the
        // block did, so the dig is worked and a hauler can then clear the way.
        let mut world = solid_world();
        let room = (6..=10).flat_map(|x| (FIX_Y - 1..=FIX_Y + 1).map(move |y| at(x, y, FIX_Z)));
        carve(&mut world, room);
        let target = at(11, FIX_Y, FIX_Z);
        let pocket = at(12, FIX_Y, FIX_Z);
        carve(&mut world, [pocket]);
        crew_at(&mut world, at(10, FIX_Y, FIX_Z), pocket, &[0]);
        let job = Job {
            id: JobId(0),
            kind: JobKind::Dig,
            target,
            created_tick: 0,
            retry_after: 0,
        };
        assert!(world.ecs.resource_mut::<Jobs>().insert(job));
        let entity = dwarf_entity(&world, 0);
        world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(job.id);
        world
            .ecs
            .entity_mut(entity)
            .insert((super::Path(Vec::new()), super::WorkProgress(0)));
        for _ in 0..=super::DIG_WORK_TICKS {
            super::execute_jobs(&mut world.ecs);
        }
        assert_eq!(world.tile(target), Some(Tile::Empty), "the dig was worked");
        let items = world.items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].1, target, "its stone lands on the target");
        let terrain = world.ecs.resource::<Terrain>();
        let goals = BTreeSet::from([at(10, FIX_Y, FIX_Z)]);
        assert!(
            super::astar(terrain, &BTreeSet::new(), pocket, &goals).is_some(),
            "with the stone hauled, the caged dwarf walks out"
        );
    }

    /// Whether dwarf `id` has a route to the rim room of `severing_pit`, around every stone.
    fn climbs_to_the_rim(world: &mut World, id: usize) -> bool {
        let from = world.dwarves()[id].1;
        let rim = (6..=10)
            .flat_map(|x| (FIX_Y - 1..=FIX_Y + 1).map(move |y| at(x, y, FIX_Z)))
            .collect();
        let blocked = super::world_blocked(&mut world.ecs);
        super::astar(world.ecs.resource::<Terrain>(), &blocked, from, &rim).is_some()
    }

    #[test]
    fn execute_jobs_opens_a_channel_whose_support_is_already_a_ramp() {
        let mut world = World::generate(42, Dims::DEFAULT);
        // 12.9 AC13: the miner works from the next tile, so the target is the cell beside him.
        let stand = world.dwarves()[0].1;
        let target = Pos {
            x: stand.x + 1,
            ..stand
        };
        let below = Pos {
            z: target.z - 1,
            ..target
        };
        let base = Pos {
            z: target.z - 2,
            ..target
        };
        assert!(world.set_tile(base, Tile::Ramp(Material::Stone)));
        assert!(world.set_tile(below, Tile::Ramp(Material::Soil)));
        assert!(world.set_tile(target, Tile::Empty));
        world.drain_dirty();
        let job = Job {
            id: JobId(0),
            kind: JobKind::Channel,
            target,
            created_tick: 0,
            retry_after: 0,
        };
        assert!(world.ecs.resource_mut::<Jobs>().insert(job));
        world
            .ecs
            .resource_mut::<super::Designations>()
            .0
            .insert(target, super::DesignationKind::Channel);
        let entity = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(0)))
            .expect("dwarf zero exists")
            .id();
        world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(job.id);
        world.ecs.entity_mut(entity).insert((
            super::Path(Vec::new()),
            super::WorkProgress(super::DIG_WORK_TICKS),
        ));

        super::execute_jobs(&mut world.ecs);

        assert!(world.jobs().is_empty());
        assert!(world.designations().is_empty());
        assert_eq!(world.claims()[0].1, None);
        assert_eq!(world.dwarves()[0].2, JobState::Idle);
        // 12.10b re-pin (was: a channel over a ramp was a no-op that removed its job and yielded
        // nothing): the ramp is dug out like any other cell, yields its material, and the cell
        // under it is left as it was.
        assert_eq!(world.tile(below), Some(Tile::Empty));
        assert_eq!(world.tile(base), Some(Tile::Ramp(Material::Stone)));
        assert_eq!(world.items().len(), 1);
    }

    #[test]
    fn settle_moves_one_level_down_and_discards_the_path() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let start = world.dwarves()[0].1;
        let below = Pos {
            z: start.z - 1,
            ..start
        };
        assert!(world.set_tile(start, Tile::Empty));
        assert!(world.set_tile(below, Tile::Empty));
        assert!(world.set_tile(
            Pos {
                z: start.z - 2,
                ..start
            },
            Tile::Solid(Material::Stone),
        ));
        let entity = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(0)))
            .expect("dwarf zero exists")
            .id();
        world
            .ecs
            .entity_mut(entity)
            .insert(super::Path(vec![start]));

        super::settle(&mut world.ecs);

        assert_eq!(world.dwarves()[0].1, below);
        assert!(!world.ecs.entity(entity).contains::<super::Path>());
    }

    #[test]
    fn settle_descends_one_level_per_tick_through_a_deep_empty_shaft() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let start = world.dwarves()[0].1;
        let first = Pos {
            z: start.z - 1,
            ..start
        };
        let second = Pos {
            z: start.z - 2,
            ..start
        };
        let floor = Pos {
            z: start.z - 3,
            ..start
        };
        for pos in [start, first, second] {
            assert!(world.set_tile(pos, Tile::Empty));
        }
        assert!(world.set_tile(floor, Tile::Solid(Material::Stone)));

        super::settle(&mut world.ecs);
        assert_eq!(world.dwarves()[0].1, first);
        super::settle(&mut world.ecs);
        assert_eq!(world.dwarves()[0].1, second);
        super::settle(&mut world.ecs);
        assert_eq!(world.dwarves()[0].1, second);
    }

    #[test]
    fn claimed_dwarf_settles_before_moving_from_newly_unsupported_ground() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let worker = Pos { x: 10, y: 10, z: 1 };
        let dug_floor = Pos { x: 11, y: 10, z: 1 };
        let victim = Pos { x: 11, y: 10, z: 2 };
        let escape = Pos { x: 11, y: 11, z: 2 };
        let second_target = Pos { x: 12, y: 10, z: 2 };
        // 12.9 Task 10 (#162): the dig's stone spawns in `dug_floor` and an item is not landed on,
        // so the faller rests on the nearest free tile instead. This one is beside `dug_floor`.
        let landing = Pos { x: 11, y: 9, z: 1 };
        for (pos, tile) in [
            (Pos { z: 0, ..landing }, Tile::Solid(Material::Stone)),
            (landing, Tile::Empty),
            (Pos { z: 0, ..worker }, Tile::Solid(Material::Stone)),
            (worker, Tile::Empty),
            (Pos { z: 0, ..dug_floor }, Tile::Solid(Material::Stone)),
            (dug_floor, Tile::Solid(Material::Stone)),
            (victim, Tile::Empty),
            (Pos { z: 1, ..escape }, Tile::Solid(Material::Stone)),
            (escape, Tile::Empty),
            (second_target, Tile::Solid(Material::Stone)),
        ] {
            assert!(world.set_tile(pos, tile));
        }
        let worker_entity = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(0)))
            .expect("worker exists")
            .id();
        let victim_entity = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(1)))
            .expect("victim exists")
            .id();
        *world.ecs.get_mut::<Pos>(worker_entity).unwrap() = worker;
        *world.ecs.get_mut::<Pos>(victim_entity).unwrap() = victim;
        let first_job = Job {
            id: JobId(0),
            kind: JobKind::Dig,
            target: dug_floor,
            created_tick: 0,
            retry_after: 0,
        };
        let second_job = Job {
            id: JobId(1),
            kind: JobKind::Dig,
            target: second_target,
            created_tick: 0,
            retry_after: 0,
        };
        assert!(world.ecs.resource_mut::<Jobs>().insert(first_job));
        assert!(world.ecs.resource_mut::<Jobs>().insert(second_job));
        world
            .ecs
            .get_mut::<super::CurrentJob>(worker_entity)
            .unwrap()
            .0 = Some(first_job.id);
        world
            .ecs
            .get_mut::<super::CurrentJob>(victim_entity)
            .unwrap()
            .0 = Some(second_job.id);
        world.ecs.entity_mut(worker_entity).insert((
            super::Path(Vec::new()),
            super::WorkProgress(super::DIG_WORK_TICKS),
        ));
        world
            .ecs
            .entity_mut(victim_entity)
            .insert((super::Path(vec![escape]), super::WorkProgress(0)));

        super::execute_jobs(&mut world.ecs);
        super::settle(&mut world.ecs);

        assert_eq!(*world.ecs.get::<Pos>(victim_entity).unwrap(), landing);
        assert_eq!(
            *world.ecs.get::<JobState>(victim_entity).unwrap(),
            JobState::Walk,
            "a dwarf holding a job is never reported idle while falling"
        );
        assert!(!world.ecs.entity(victim_entity).contains::<super::Path>());
        assert_eq!(world.claims()[1].1, Some(JobId(1)));
    }

    #[test]
    fn a_holder_whose_every_work_position_is_walled_off_mid_walk_lets_go_in_one_step() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let target = Pos { x: 15, y: 10, z: 1 };
        let only_work_position = Pos { x: 14, y: 10, z: 1 };
        for x in 10..=14 {
            for (pos, tile) in [
                (Pos { x, y: 10, z: 0 }, Tile::Solid(Material::Stone)),
                (Pos { x, y: 10, z: 1 }, Tile::Empty),
            ] {
                assert!(world.set_tile(pos, tile));
            }
        }
        assert!(world.set_tile(Pos { z: 0, ..target }, Tile::Solid(Material::Stone)));
        assert!(world.set_tile(target, Tile::Solid(Material::Stone)));
        for (dx, dy) in [(1, 0), (0, -1), (0, 1)] {
            assert!(world.set_tile(
                Pos {
                    x: target.x + dx,
                    y: target.y + dy,
                    z: target.z,
                },
                Tile::Solid(Material::Stone),
            ));
        }
        let holder = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(0)))
            .expect("holder exists")
            .id();
        *world.ecs.get_mut::<Pos>(holder).unwrap() = Pos { x: 11, y: 10, z: 1 };
        let job = Job {
            id: JobId(0),
            kind: JobKind::Dig,
            target,
            created_tick: 0,
            retry_after: 0,
        };
        assert!(world.ecs.resource_mut::<Jobs>().insert(job));
        world
            .ecs
            .resource_mut::<super::Designations>()
            .0
            .insert(target, super::DesignationKind::Dig);
        world.ecs.get_mut::<super::CurrentJob>(holder).unwrap().0 = Some(job.id);
        world.ecs.entity_mut(holder).insert((
            super::Path(vec![
                Pos { x: 12, y: 10, z: 1 },
                Pos { x: 13, y: 10, z: 1 },
                only_work_position,
            ]),
            super::WorkProgress(0),
        ));

        // The terrain change and the path wipe `execute_jobs` does after any sim dig.
        assert!(
            world
                .ecs
                .resource_mut::<Terrain>()
                .set_tile(only_work_position, Tile::Solid(Material::Stone))
        );
        super::clear_paths(&mut world.ecs);
        world.step();

        assert_eq!(world.claims()[0].1, None);
        let jobs = world.jobs();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].retry_after, world.tick() + 20);
        assert_eq!(
            world.designations(),
            vec![(target, super::DesignationKind::Dig)]
        );
    }

    #[test]
    fn stepping_advances_the_world_tick_once() {
        let mut world = World::generate(42, Dims::DEFAULT);

        world.step();
        assert_eq!(world.tick(), 1);

        world.step();
        assert_eq!(world.tick(), 2);
    }

    #[test]
    fn dwarves_spawn_idle_and_wander_in_staggered_id_order() {
        let mut world = World::generate(42, Dims::DEFAULT);
        // 13.11 Amendment 1 re-pin: homed on their spawn tiles, as before, so tick 1 is a wander
        // step and not the plan of the walk out to each home spot.
        home_where_they_stand(&mut world);
        let before = world.dwarves();

        assert!(
            before
                .iter()
                .all(|(_, _, state, _)| *state == JobState::Idle)
        );
        world.step();
        let after = world.dwarves();

        assert_ne!(after[0].1, before[0].1);
        assert_eq!(after[0].2, JobState::Walk);
        for index in 1..5 {
            assert_eq!(after[index].1, before[index].1);
            assert_eq!(after[index].2, JobState::Idle);
        }
    }

    /// Issue #74. A dwarf must never stand in a fire — the OBSERVABLE outcome, checked against the
    /// running sim rather than against either movement path's internals.
    ///
    /// WHY IT RUNS THE WORLD AND NOT `astar_neighbours`. There are two writers of a dwarf's
    /// position — job routing and `wander` — and a unit test of either would pass while the other
    /// walked dwarves through the campfire. That is the shape this project shipped before, where a
    /// draw offset applied at the spawn was rewritten by the blend on the very next frame. Only
    /// ticking the world exercises both.
    ///
    /// It also pins the SPAWN, because `spawn_dwarves` excluding emitters was already true and is
    /// the half that would silently carry the assertion if movement regressed on tick one.
    #[test]
    fn a_dwarf_never_stands_in_a_fire() {
        let mut world = World::generate(42, Dims::DEFAULT);
        // 13.11 review P13 re-pin: the crew homed on its spawn ring round the fires. Walking out to
        // home spots 30-odd cells off, nobody strayed near a fire in 200 ticks (#74's row survived).
        home_where_they_stand(&mut world);
        let fires: BTreeSet<Pos> = world
            .emitters()
            .into_iter()
            .map(|(_, pos, _)| pos)
            .collect();
        assert!(
            fires.len() >= 5,
            "the camp must actually have emitters, or this test asserts nothing: {fires:?}"
        );

        for (_, pos, _, _) in world.dwarves() {
            assert!(
                !fires.contains(&pos),
                "a dwarf SPAWNED in a fire at {pos:?}"
            );
        }

        for tick in 0..200 {
            world.step();
            for (id, pos, _, _) in world.dwarves() {
                assert!(
                    !fires.contains(&pos),
                    "dwarf {id:?} walked into a fire at {pos:?} on tick {tick}"
                );
            }
        }
    }

    /// WANDER_RADIUS had NO guard at all. The test that pinned it was deleted at some point and
    /// nothing replaced it, so widening the radius would have changed how the fortress behaves
    /// with every suite still green. Found 2026-08-22 by the mutation-table audit: the row
    /// "wander radius widens from three to six" named a test that no longer existed, and
    /// `mutate.sh` reports a missing test as SURVIVED rather than as an error — so the hole read
    /// as a weak test rather than as an absent one.
    #[test]
    fn dwarves_stay_standable_and_near_home() {
        let mut world = World::generate(42, Dims::DEFAULT);
        // 13.11 re-pin: the invariant is about a WANDER STEP: a dwarf that wanders with no path
        // never steps to a tile outside the leash of its home on x and y. Every dwarf is held in one
        // wander spell, and the run is long enough (about 130 steps each) that a missing leash on
        // either axis is crossed: at 200 ticks the y leash went unseen (mutation row 3).
        // Amendment 1: the leash is `WANDER_LEASH` (8), and each dwarf is homed where he stands,
        // so no walk out to his home spot ends the held spell.
        home_where_they_stand(&mut world);
        for id in 0..5 {
            let entity = dwarf_entity(&world, id);
            *world.ecs.get_mut::<super::Idle>(entity).unwrap() =
                super::Idle::Wander { until: u64::MAX };
        }
        let mut stepped = 0;
        for _ in 0..2_000 {
            let before: Vec<(Pos, Pos, bool)> = (0..5)
                .map(|id| {
                    let entity = dwarf_entity(&world, id);
                    (
                        *world.ecs.get::<Pos>(entity).unwrap(),
                        world.ecs.get::<super::Wander>(entity).unwrap().home,
                        // A stroll's later cells are walked as a `Path`: they are wander steps
                        // too (rows 2 and 3 survived while only a stroll's first step counted).
                        match world.ecs.get::<super::Idle>(entity).unwrap() {
                            super::Idle::Stroll { .. } => true,
                            super::Idle::Wander { .. } => {
                                world.ecs.get::<super::Path>(entity).is_none()
                            }
                            _ => false,
                        },
                    )
                })
                .collect();
            world.step();
            for ((_, pos, _, _), (start, home, wandering)) in
                world.dwarves().into_iter().zip(before)
            {
                if wandering && pos != start {
                    stepped += 1;
                    // The ruled leash (A3) written out, not `WANDER_LEASH`, so widening the
                    // constant fails here too.
                    assert!(
                        (pos.x - home.x).abs() <= 8 && (pos.y - home.y).abs() <= 8,
                        "dwarf wandered from {start:?} to {pos:?}, outside 8 cells of home {home:?}"
                    );
                }
                assert_eq!(
                    world.tile(pos),
                    Some(Tile::Empty),
                    "a dwarf must stand in an empty tile, not inside terrain"
                );
                let below = Pos {
                    z: pos.z - 1,
                    ..pos
                };
                // 13.11: wander takes ramps now, so a ramp under him is ground too (`is_standable`).
                assert!(
                    matches!(world.tile(below), Some(Tile::Solid(_) | Tile::Ramp(_))),
                    "a dwarf at {pos:?} must have solid ground beneath it, found {:?}",
                    world.tile(below)
                );
            }
        }
        assert!(
            stepped > 0,
            "no dwarf took a wander step, so nothing was checked"
        );
    }

    // ---- 12.9 fixtures: a solid world with a room, a one-wide tunnel and a cave carved into it ----

    /// The walking level of the 12.9 fixtures. The floor at `FIX_Z - 1` is solid everywhere.
    const FIX_Z: i32 = 5;
    /// The tunnel row.
    const FIX_Y: i32 = 20;

    fn at(x: i32, y: i32, z: i32) -> Pos {
        Pos { x, y, z }
    }

    /// All stone, nothing carved: the caller digs the fixture out of it.
    fn solid_world() -> World {
        let mut world = World::generate(42, Dims::DEFAULT);
        let len = world.tiles().len();
        world.ecs.resource_mut::<Terrain>().tiles = vec![Tile::Solid(Material::Stone); len];
        world
    }

    fn carve(world: &mut World, cells: impl IntoIterator<Item = Pos>) {
        for cell in cells {
            assert!(
                world.set_tile(cell, Tile::Empty),
                "{cell:?} was already empty"
            );
        }
    }

    /// Dwarves 0 and 1 stand on `a` and `b`; dwarves 2..5 are parked in sealed one-cell closets
    /// far from home, so they never wander (outside WANDER_RADIUS) and never reach a job. Only
    /// `miners` are miners; everyone else is a woodcutter, so they claim nothing here.
    /// 13.11 Amendment 1: every dwarf's home on the tile he stands on, so a test of the wander
    /// step itself is not first a walk out to his home spot (`HOME_RING`).
    fn home_where_they_stand(world: &mut World) {
        for id in 0..world.dwarves().len() as u32 {
            let entity = dwarf_entity(world, id);
            let pos = *world.ecs.get::<Pos>(entity).unwrap();
            world.ecs.get_mut::<super::Wander>(entity).unwrap().home = pos;
        }
    }

    fn crew_at(world: &mut World, a: Pos, b: Pos, miners: &[u32]) {
        let closets = [at(40, 40, FIX_Z), at(42, 40, FIX_Z), at(44, 40, FIX_Z)];
        carve(world, closets);
        stand_miners_at(world, [a, b, closets[0], closets[1], closets[2]]);
        for id in 0..5 {
            if !miners.contains(&id) {
                set_profession(world, id, super::Profession::Woodcutter);
            }
        }
    }

    /// Room x 6..=10, y 17..=23; tunnel x 11..=16 on the tunnel row, one wide; rock at x 17.
    fn room_and_tunnel() -> World {
        let mut world = solid_world();
        let room = (6..=10).flat_map(|x| (FIX_Y - 3..=FIX_Y + 3).map(move |y| at(x, y, FIX_Z)));
        carve(&mut world, room);
        carve(&mut world, (11..=16).map(|x| at(x, FIX_Y, FIX_Z)));
        world
    }

    /// A dig whose only work position is the tunnel's last cell.
    const EAST_END: Pos = Pos {
        x: 17,
        y: FIX_Y,
        z: FIX_Z,
    };
    /// A dig whose only work position is in the room, (8, 23).
    const ROOM_WALL: Pos = Pos {
        x: 8,
        y: FIX_Y + 4,
        z: FIX_Z,
    };

    /// Steps until `done` or `limit` ticks, panicking on the tick two dwarves share a tile. A swap
    /// is legal (13.4): it trades two tiles in one write, so no tick boundary has two on one.
    /// Calls `each_tick` after every step. Returns every tick's positions by id.
    fn watch(
        world: &mut World,
        limit: u64,
        mut each_tick: impl FnMut(&World),
        done: impl Fn(&World) -> bool,
    ) -> Vec<Vec<Pos>> {
        let positions = |world: &World| -> Vec<Pos> {
            world.dwarves().iter().map(|(_, pos, ..)| *pos).collect()
        };
        let mut trace = vec![positions(world)];
        while !done(world) {
            assert!(world.tick() < limit, "not done by tick {limit}");
            world.step();
            let now = positions(world);
            let tick = world.tick();
            assert_eq!(
                now.iter().collect::<BTreeSet<_>>().len(),
                now.len(),
                "two dwarves share a tile at tick {tick}: {now:?}"
            );
            each_tick(world);
            trace.push(now);
        }
        trace
    }

    /// Both jobs stay claimed by their own miner until they complete, and neither is ever stamped
    /// with a retry: nobody was released.
    fn assert_nobody_released(world: &World) {
        for job in world.jobs() {
            assert_eq!(job.retry_after, 0, "job {:?} was released", job.id);
            let holder = world.claims()[job.id.0 as usize].1;
            assert_eq!(holder, Some(job.id), "dwarf {} lost its job", job.id.0);
        }
    }

    /// Whether dwarves 0 and 1 traded tiles between two consecutive rows of `trace`.
    fn traded_places(trace: &[Vec<Pos>]) -> bool {
        trace.windows(2).any(|rows| {
            rows[1][0] == rows[0][1] && rows[1][1] == rows[0][0] && rows[0][0] != rows[0][1]
        })
    }

    /// How many times, over `trace`, two dwarves traded tiles between consecutive rows.
    fn tile_trades(trace: &[Vec<Pos>]) -> usize {
        trace
            .windows(2)
            .map(|rows| {
                (0..rows[0].len())
                    .flat_map(|i| (i + 1..rows[0].len()).map(move |j| (i, j)))
                    .filter(|&(i, j)| {
                        rows[0][i] != rows[0][j]
                            && rows[1][i] == rows[0][j]
                            && rows[1][j] == rows[0][i]
                    })
                    .count()
            })
            .sum()
    }

    /// Two miners meet head-on in the tunnel: the first (id 0) to `first_target`, the second
    /// (id 1) to `second_target`, each starting on its own cell.
    fn head_on(first: (Pos, Pos), second: (Pos, Pos)) -> (World, Vec<Vec<Pos>>) {
        let mut world = room_and_tunnel();
        crew_at(&mut world, first.0, second.0, &[0, 1]);
        insert_dig(&mut world, 0, first.1);
        insert_dig(&mut world, 1, second.1);
        // Past every reaction delay, so both claim on the first step.
        world.ecs.resource_mut::<super::Tick>().0 = 100;
        let trace = watch(&mut world, 1_000, assert_nobody_released, |world| {
            world.jobs().is_empty()
        });
        (world, trace)
    }

    // 12.9 AC3(a), 13.4 rule: the LOWER id is nearer the open end and has an escape (the room), but
    // two head-on job-holders no longer use it: they trade tiles (13.8b: at once), and both dig.
    #[test]
    fn head_on_in_a_tunnel_resolves_when_the_lower_id_is_nearer_the_open_end() {
        let (world, trace) = head_on(
            (at(12, FIX_Y, FIX_Z), EAST_END),
            (at(14, FIX_Y, FIX_Z), ROOM_WALL),
        );
        assert_eq!(world.tile(EAST_END), Some(Tile::Empty));
        assert_eq!(world.tile(ROOM_WALL), Some(Tile::Empty));
        // Positive: the two swapped (nobody was released, both jobs done).
        assert!(traded_places(&trace), "dwarves 0 and 1 never swapped");
    }

    // 12.9 AC3(b), 13.4 rule: the LOWER id is nearer the dead end and the higher id's work position
    // is the tunnel's last cell. The lower has no escape; the two trade tiles (13.8b: at once). A
    // per-step flip rule livelocks here (the story's hand trace); this must resolve.
    #[test]
    fn head_on_in_a_tunnel_resolves_when_the_lower_id_is_nearer_the_dead_end() {
        let (world, trace) = head_on(
            (at(14, FIX_Y, FIX_Z), ROOM_WALL),
            (at(12, FIX_Y, FIX_Z), EAST_END),
        );
        assert_eq!(world.tile(EAST_END), Some(Tile::Empty));
        assert_eq!(world.tile(ROOM_WALL), Some(Tile::Empty));
        // Positive: the two swapped (nobody was released, both jobs done).
        assert!(traded_places(&trace), "dwarves 0 and 1 never swapped");
    }

    // 12.9 AC3(b), 13.4 rule: the escape/yield match is reached only for an IDLE head-on blocker
    // (two job-holders swap before it). An idle dwarf (id 0) stands on the only work position at the
    // tunnel's dead end; the miner (id 1, the HIGHER id) walks to it. The idle dwarf's exit runs
    // back through the miner's tile, so they meet head-on; only the miner has an escape (the room),
    // so the higher id must yield, and the idle dwarf follows it out. Nobody trades tiles: the
    // yield acts before the squeeze's wait.
    #[test]
    fn a_higher_id_miner_yields_to_an_idle_dwarf_at_the_dead_end_when_only_it_has_an_escape() {
        let mut world = room_and_tunnel();
        crew_at(&mut world, at(16, FIX_Y, FIX_Z), at(13, FIX_Y, FIX_Z), &[1]);
        insert_dig(&mut world, 1, EAST_END);
        world.ecs.resource_mut::<super::Tick>().0 = 100;
        let trace = watch(&mut world, 1_000, assert_nobody_released, |world| {
            world.jobs().is_empty()
        });
        assert_eq!(world.tile(EAST_END), Some(Tile::Empty));
        // Positive: the higher id backed out west of where it started, and no one swapped.
        assert!(trace.iter().any(|positions| positions[1].x < 13));
        assert_eq!(
            tile_trades(&trace),
            0,
            "dwarves traded tiles instead of the yield"
        );
    }

    // 12.9 review #183: a head-on where neither side has an escape. The idle blocker's exit `Path`
    // still starts on the holder's tile, so it would keep the head-on forever. Both wait, and the
    // blocker's stale `Path` is dropped so the next blocked step derives a fresh one.
    // NOTE: the review's five-dwarf chain fixture still livelocks with this fix (filed apart).
    #[test]
    fn a_head_on_with_no_escape_drops_the_idle_blockers_stale_path() {
        let mut world = room_and_tunnel();
        let spots = [16, 15, 14, 13, 12].map(|x| at(x, FIX_Y, FIX_Z));
        stand_miners_at(&mut world, spots);
        set_profession(&mut world, 1, super::Profession::Woodcutter);
        let (holder, blocker) = (spots[0], spots[1]);
        let entity = dwarf_entity(&world, 1);
        assert_eq!(world.ecs.get::<super::CurrentJob>(entity).unwrap().0, None);
        world
            .ecs
            .entity_mut(entity)
            .insert(super::Path(vec![holder]));
        let mut occupied: BTreeSet<Pos> = spots.into_iter().collect();
        let mut path = vec![blocker];

        let step = super::resolve_blocked_step(
            &mut world.ecs,
            &BTreeSet::new(),
            &mut occupied,
            (super::Id(0), holder),
            &mut path,
            &BTreeSet::new(),
        );

        // Both wait: nobody moved and the holder kept its path.
        assert!(!step);
        assert_eq!(path, vec![blocker]);
        assert_eq!(occupied, spots.into_iter().collect());
        assert_eq!(*world.ecs.get::<Pos>(entity).unwrap(), blocker);
        assert!(
            world.ecs.get::<super::Path>(entity).is_none(),
            "the idle blocker kept its stale exit path"
        );
    }

    // 13.8b AC 12: two job-holders who meet head-on trade tiles on the holder's first look, in one
    // write; neither waits `SQUEEZE_WAIT_TICKS`.
    #[test]
    fn two_job_holders_head_on_trade_tiles_on_the_first_look() {
        // Dwarf 0 at x 13 walking east, dwarf 1 at x 14 walking west, a line of dwarves behind.
        let mut world = room_and_tunnel();
        let spots = [13, 14, 12, 11, 10].map(|x| at(x, FIX_Y, FIX_Z));
        stand_miners_at(&mut world, spots);
        world.ecs.resource_mut::<super::Tick>().0 = 100;
        let (holder, blocker) = (spots[0], spots[1]);
        let entity = dwarf_entity(&world, 1);
        world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(super::JobId(1));
        world
            .ecs
            .entity_mut(entity)
            .insert(super::Path(vec![holder, spots[2], spots[3]]));
        let mut occupied: BTreeSet<Pos> = spots.into_iter().collect();
        let mut path = vec![blocker, at(15, FIX_Y, FIX_Z)];

        let step = super::resolve_blocked_step(
            &mut world.ecs,
            &BTreeSet::new(),
            &mut occupied,
            (super::Id(0), holder),
            &mut path,
            &BTreeSet::new(),
        );

        // The first look: the two have traded tiles, the holder's path is advanced, and so is the
        // blocker's. The call still reports "wait" (the caller stores the path and the rest).
        assert!(!step);
        assert_eq!(world.dwarves()[0].1, blocker);
        assert_eq!(world.dwarves()[1].1, holder);
        assert_eq!(path, vec![at(15, FIX_Y, FIX_Z)]);
        assert_eq!(occupied, spots.into_iter().collect());
        assert_eq!(
            world.ecs.get::<super::Path>(entity).unwrap().0,
            vec![spots[2], spots[3]]
        );
        assert_eq!(
            world.ecs.get::<super::Wander>(entity).unwrap().cooldown,
            super::STEP_REST_TICKS
        );
        assert!(
            world
                .ecs
                .get::<super::Squeeze>(dwarf_entity(&world, 0))
                .is_none(),
            "the swap left a stand-off timer"
        );
    }

    /// A world of solid stone with one enclosed 2 x 2 room at z = 1 (cells `a`, `b`, `c`, `d`,
    /// round the block in order) and a one-cell pocket for the fifth dwarf. Dwarves 0-3 stand on
    /// `a`, `b`, `c`, `d`, each holding a job and walking, each `Path` starting on the next one's
    /// tile; dwarf 3's `Path` is that one step. Returns the world and the four cells.
    fn ring_room() -> (World, [Pos; 4]) {
        let mut world = World::generate(42, Dims::DEFAULT);
        let dims = world.dims();
        let at = |x: i32, y: i32| Pos { x, y, z: 1 };
        let idx = |p: Pos| super::worldgen::index(dims, p.x as u32, p.y as u32, p.z as u32);
        let mut tiles = vec![Tile::Solid(Material::Stone); world.tiles().len()];
        let room = [at(5, 5), at(6, 5), at(6, 6), at(5, 6)];
        for cell in room.into_iter().chain([at(10, 10)]) {
            tiles[idx(cell)] = Tile::Empty;
        }
        world.ecs.resource_mut::<Terrain>().tiles = tiles;
        stand_miners_at(&mut world, [room[0], room[1], room[2], room[3], at(10, 10)]);
        for (i, cell) in room.into_iter().enumerate() {
            let entity = dwarf_entity(&world, i as u32);
            let path = if i == 3 {
                vec![room[0]]
            } else {
                vec![room[(i + 1) % 4], room[(i + 2) % 4]]
            };
            assert_eq!(*world.ecs.get::<Pos>(entity).unwrap(), cell);
            world.ecs.get_mut::<super::CurrentJob>(entity).unwrap().0 = Some(JobId(900 + i as u32));
            *world.ecs.get_mut::<super::JobState>(entity).unwrap() = super::JobState::Walk;
            world.ecs.entity_mut(entity).insert(super::Path(path));
        }
        (world, room)
    }

    /// Dwarf 0's blocked look on `b`, as `execute_jobs` makes it. Returns its answer and his path.
    fn holder_looks(world: &mut World, room: [Pos; 4]) -> (bool, Vec<Pos>) {
        let blocked = super::world_blocked(&mut world.ecs);
        let mut occupied = super::dwarf_tiles(
            world
                .ecs
                .query_filtered::<&Pos, bevy_ecs::query::With<super::Dwarf>>()
                .iter(&world.ecs),
        );
        let before = occupied.clone();
        let mut path = vec![room[1], room[2]];
        let step = super::resolve_blocked_step(
            &mut world.ecs,
            &blocked,
            &mut occupied,
            (super::Id(0), room[0]),
            &mut path,
            &BTreeSet::from([room[2]]),
        );
        assert_eq!(occupied, before, "the same tiles stay taken");
        (step, path)
    }

    fn path_of(world: &World, id: u32) -> Option<Vec<Pos>> {
        world
            .ecs
            .get::<super::Path>(dwarf_entity(world, id))
            .map(|path| path.0.clone())
    }

    fn pos_of(world: &World, id: u32) -> Pos {
        *world.ecs.get::<Pos>(dwarf_entity(world, id)).unwrap()
    }

    // 13.8b Task 11. Four job-holders round a 2 x 2 block, each one's next tile held by the next,
    // none head-on, no way round: the holder's blocked look steps all four at once (on change A's
    // commit nobody moves and all wait).
    #[test]
    fn a_ring_of_waiting_job_holders_steps_at_once() {
        let (mut world, room) = ring_room();
        let (step, path) = holder_looks(&mut world, room);
        assert!(!step, "the holder reports a wait, as after a swap");
        assert_eq!(pos_of(&world, 0), room[1], "the holder stepped onto b");
        assert_eq!(path, vec![room[2]], "the holder's path is advanced");
        for (id, (at, rest)) in [
            (1, (room[2], Some(vec![room[3]]))),
            (2, (room[3], Some(vec![room[0]]))),
            (3, (room[0], None)),
        ] {
            assert_eq!(pos_of(&world, id), at, "dwarf {id} stepped round the ring");
            assert_eq!(path_of(&world, id), rest, "dwarf {id}'s path is advanced");
            assert_eq!(
                world
                    .ecs
                    .get::<super::Wander>(dwarf_entity(&world, id))
                    .unwrap()
                    .cooldown,
                super::STEP_REST_TICKS,
                "dwarf {id} rests a step period"
            );
        }
    }

    // 13.8b Task 11. The same chain, but the last link works in place (his stale `Path` still
    // points at the holder's tile): the chain does not close and nobody moves.
    #[test]
    fn a_chain_ending_on_a_dwarf_working_in_place_moves_nobody() {
        let (mut world, room) = ring_room();
        *world
            .ecs
            .get_mut::<super::JobState>(dwarf_entity(&world, 3))
            .unwrap() = super::JobState::Work;
        let (step, path) = holder_looks(&mut world, room);
        assert!(!step, "the holder waits");
        assert_eq!(
            path,
            vec![room[1], room[2]],
            "the holder's path is unchanged"
        );
        for id in 0..4 {
            assert_eq!(
                pos_of(&world, id),
                room[id as usize],
                "dwarf {id} did not move"
            );
        }
        assert_eq!(path_of(&world, 1), Some(vec![room[2], room[3]]));
        assert_eq!(path_of(&world, 3), Some(vec![room[0]]));
    }

    // 13.8b Task 13. The same ring, but dwarf 2 holds no job: an idle dwarf walking his exit
    // `Path` (a blocker's escape leaves him in `Walk`). The chain is not all job-holders, so
    // nobody moves.
    #[test]
    fn a_chain_through_an_idle_dwarf_with_an_exit_moves_nobody() {
        let (mut world, room) = ring_room();
        let idle = dwarf_entity(&world, 2);
        world.ecs.get_mut::<super::CurrentJob>(idle).unwrap().0 = None;
        let (step, path) = holder_looks(&mut world, room);
        assert!(!step, "the holder waits");
        for id in 0..4 {
            assert_eq!(
                pos_of(&world, id),
                room[id as usize],
                "dwarf {id} did not move"
            );
        }
        assert_eq!(
            path,
            vec![room[1], room[2]],
            "the holder's path is unchanged"
        );
        assert_eq!(path_of(&world, 2), Some(vec![room[3], room[0]]));
    }

    // 13.8b Task 13. Dwarf 1's next tile is `d`, across the block's diagonal from `b`: not a step
    // `astar_neighbours` allows. The chain a -> b -> d -> a would close as a ring of three, but a
    // link with an illegal next step ends it, so nobody moves.
    #[test]
    fn a_chain_with_a_step_that_is_not_a_legal_move_moves_nobody() {
        let (mut world, room) = ring_room();
        world
            .ecs
            .entity_mut(dwarf_entity(&world, 1))
            .insert(super::Path(vec![room[3]]));
        let (step, path) = holder_looks(&mut world, room);
        assert!(!step, "the holder waits");
        for id in 0..4 {
            assert_eq!(
                pos_of(&world, id),
                room[id as usize],
                "dwarf {id} did not move"
            );
        }
        assert_eq!(
            path,
            vec![room[1], room[2]],
            "the holder's path is unchanged"
        );
        assert_eq!(path_of(&world, 1), Some(vec![room[3]]));
    }

    // 13.4 AC3: the wait is real. A holder stuck behind the same IDLE blocker does not swap on his
    // first look; once `SQUEEZE_WAIT_TICKS` have passed the two trade tiles in one write. 13.8b:
    // two head-on job-holders no longer wait
    // (`two_job_holders_head_on_trade_tiles_on_the_first_look`).
    #[test]
    fn a_held_dwarf_swaps_only_after_the_wait() {
        let tick_on = |world: &mut World, ticks: u64| {
            world.ecs.resource_mut::<super::Tick>().0 += ticks;
        };
        // An idle blocker with no way out, at a dead end behind a line of dwarves: the wait, then
        // the swap, and his `home` is the holder's old tile.
        let mut world = room_and_tunnel();
        let spots = [16, 15, 14, 13, 12].map(|x| at(x, FIX_Y, FIX_Z));
        stand_miners_at(&mut world, spots);
        set_profession(&mut world, 1, super::Profession::Woodcutter);
        world.ecs.resource_mut::<super::Tick>().0 = 100;
        let (holder, blocker) = (spots[0], spots[1]);
        let entity = dwarf_entity(&world, 1);
        assert_eq!(world.ecs.get::<super::CurrentJob>(entity).unwrap().0, None);
        world
            .ecs
            .entity_mut(entity)
            .insert(super::Path(vec![holder]));
        let mut occupied: BTreeSet<Pos> = spots.into_iter().collect();
        let mut path = vec![blocker];
        let mut look = |world: &mut World, path: &mut Vec<Pos>| {
            super::resolve_blocked_step(
                &mut world.ecs,
                &BTreeSet::new(),
                &mut occupied,
                (super::Id(0), holder),
                path,
                &BTreeSet::new(),
            )
        };
        // First look: the holder waits and nobody moves.
        assert!(!look(&mut world, &mut path));
        assert_eq!(path, vec![blocker]);
        assert_eq!(world.dwarves()[0].1, holder);
        assert_eq!(world.dwarves()[1].1, blocker);
        // One tick short of the wait: still no swap.
        tick_on(&mut world, super::SQUEEZE_WAIT_TICKS - 1);
        assert!(!look(&mut world, &mut path));
        assert_eq!(world.dwarves()[0].1, holder);
        assert_eq!(world.dwarves()[1].1, blocker);
        // The wait has run: the two trade tiles and the holder's path is advanced. The call still
        // reports "wait" (the caller stores the path and the rest).
        tick_on(&mut world, 1);
        assert!(!look(&mut world, &mut path));
        assert_eq!(world.dwarves()[0].1, blocker);
        assert_eq!(world.dwarves()[1].1, holder);
        assert!(path.is_empty());
        assert_eq!(occupied, spots.into_iter().collect());
        assert_eq!(world.ecs.get::<super::Wander>(entity).unwrap().home, holder);
        assert_eq!(
            world.ecs.get::<super::Wander>(entity).unwrap().cooldown,
            super::STEP_REST_TICKS
        );
        assert!(
            world.ecs.get::<super::Path>(entity).is_none(),
            "the idle blocker kept his exit path"
        );
        assert!(
            world
                .ecs
                .get::<super::Squeeze>(dwarf_entity(&world, 0))
                .is_none(),
            "the swap did not end the stand-off"
        );
    }

    // 13.4 review decision 1 (a): an idle blocker whose exit runs ahead along the holder's path (not
    // through the holder) is swapped too, once he has not moved off for the wait. His exit `Path` is
    // dropped: after the trade it would start two tiles from him.
    #[test]
    fn an_idle_blocker_with_an_exit_ahead_swaps_after_the_wait() {
        // The holder (dwarf 0) at x 13 walks east to x 15; the idle blocker (dwarf 1) at x 14 has
        // no tile aside, and his nearest way off the holder's path is the dead end x 16, past x 15.
        let mut world = room_and_tunnel();
        let spots = [13, 14, 12, 11, 10].map(|x| at(x, FIX_Y, FIX_Z));
        stand_miners_at(&mut world, spots);
        set_profession(&mut world, 1, super::Profession::Woodcutter);
        world.ecs.resource_mut::<super::Tick>().0 = 100;
        let (holder, blocker) = (spots[0], spots[1]);
        let (ahead, dead_end) = (at(15, FIX_Y, FIX_Z), at(16, FIX_Y, FIX_Z));
        let entity = dwarf_entity(&world, 1);
        assert_eq!(world.ecs.get::<super::CurrentJob>(entity).unwrap().0, None);
        let mut occupied: BTreeSet<Pos> = spots.into_iter().collect();
        let mut path = vec![blocker, ahead];
        let mut look = |world: &mut World, path: &mut Vec<Pos>| {
            super::resolve_blocked_step(
                &mut world.ecs,
                &BTreeSet::new(),
                &mut occupied,
                (super::Id(0), holder),
                path,
                &BTreeSet::new(),
            )
        };

        // First look: the blocker gets a two-tile exit that does not start on the holder's tile,
        // and the holder waits.
        assert!(!look(&mut world, &mut path));
        assert_eq!(
            world.ecs.get::<super::Path>(entity).unwrap().0,
            vec![ahead, dead_end]
        );
        assert_eq!(world.dwarves()[0].1, holder);
        assert_eq!(world.dwarves()[1].1, blocker);
        // He has not walked it when the wait has run: the two trade tiles.
        world.ecs.resource_mut::<super::Tick>().0 += super::SQUEEZE_WAIT_TICKS;
        assert!(!look(&mut world, &mut path));
        assert_eq!(world.dwarves()[0].1, blocker);
        assert_eq!(world.dwarves()[1].1, holder);
        assert_eq!(path, vec![ahead]);
        assert_eq!(world.ecs.get::<super::Wander>(entity).unwrap().home, holder);
        assert!(
            world.ecs.get::<super::Path>(entity).is_none(),
            "the swapped idle blocker kept his exit path"
        );
    }

    // 13.11 (#186, AC 2): an idle dwarf on a one-level island. Every same-level side of his cell is
    // rock; his only way off is a ramp step down to a small room one level below. Same-level-only
    // wander stood him there for good.
    #[test]
    fn an_idle_dwarf_on_a_one_level_island_leaves_it_by_the_ramp() {
        let mut world = solid_world();
        let island = at(20, FIX_Y, FIX_Z);
        let step_down = at(21, FIX_Y, FIX_Z - 1);
        carve(&mut world, [island, step_down]);
        assert!(world.set_tile(at(21, FIX_Y, FIX_Z - 2), Tile::Ramp(Material::Stone)));
        carve(&mut world, (22..=23).map(|x| at(x, FIX_Y, FIX_Z - 1)));
        let parked = at(46, 40, FIX_Z);
        carve(&mut world, [parked]);
        crew_at(&mut world, parked, island, &[]);
        let entity = dwarf_entity(&world, 1);
        world.ecs.get_mut::<super::Wander>(entity).unwrap().home = island;

        let trace = watch(
            &mut world,
            200,
            |_| {},
            |world| world.dwarves()[1].1 != island,
        );
        let left_to = world.dwarves()[1].1;
        assert_eq!(
            left_to, step_down,
            "he left the island, but not by the ramp"
        );
        assert!(trace.len() > 1, "he started off the island");
    }

    // 13.8b (#189's loop, seen again on the campfire scenario): an idle dwarf moved out of a
    // holder's way is never sent onto a free pile cell. Stepped aside onto the last free cell
    // beside a hauler's work cell, he called it home, kept wandering back to it, and every delivery
    // to it was refused for the dwarf standing on it.
    #[test]
    fn an_idle_dwarf_moved_out_of_the_way_never_lands_on_a_free_pile_cell() {
        let (holder, blocker) = (at(8, FIX_Y, FIX_Z), at(9, FIX_Y, FIX_Z));
        let (north, south) = (at(9, FIX_Y - 1, FIX_Z), at(9, FIX_Y + 1, FIX_Z));
        let fixture = |piles: &[Pos]| {
            let mut world = room_and_tunnel();
            // Dwarf 0 holds a job and walks east through idle dwarf 1, in the room.
            crew_at(&mut world, holder, blocker, &[0]);
            world.ecs.resource_mut::<super::Zones>().0.extend(piles);
            world
        };
        let look = |world: &mut World| {
            let mut occupied: BTreeSet<Pos> = world.dwarves().iter().map(|d| d.1).collect();
            super::resolve_blocked_step(
                &mut world.ecs,
                &BTreeSet::new(),
                &mut occupied,
                (super::Id(0), holder),
                &mut vec![blocker, at(10, FIX_Y, FIX_Z)],
                &BTreeSet::new(),
            )
        };

        // The first free side (north) is a pile cell: he steps aside to the south one instead.
        let mut world = fixture(&[north]);
        assert!(look(&mut world));
        let entity = dwarf_entity(&world, 1);
        assert_eq!(world.dwarves()[1].1, south);
        assert_eq!(world.ecs.get::<super::Wander>(entity).unwrap().home, south);

        // Both free sides are pile cells: no step aside, and his exit leads off the pile (here back
        // through the holder's tile, so the two are head-on and the holder yields).
        let mut world = fixture(&[north, south]);
        look(&mut world);
        let entity = dwarf_entity(&world, 1);
        assert_eq!(world.dwarves()[1].1, blocker);
        let exit = &world.ecs.get::<super::Path>(entity).expect("an exit").0;
        let end = *exit.last().expect("a non-empty exit");
        assert!(
            ![north, south].contains(&end) && world.tile(end) == Some(Tile::Empty),
            "the exit ends on {end:?}"
        );
    }

    // 13.11 review D2 (P12): a push moves the home of a wandering dwarf only. A napper, or one by the
    // fire, pushed out of a holder's way keeps the home he had, at each of the three places a push
    // happens: the step aside, a one-cell escape, and the squeeze after the wait. A wanderer's home
    // still moves to where the push left him.
    #[test]
    fn a_push_moves_only_a_wanderers_home() {
        let far = at(40, 40, FIX_Z);
        let resting = [
            super::Idle::Nap { until: u64::MAX },
            super::Idle::AtFire { until: u64::MAX },
        ];
        let wanders = super::Idle::Wander { until: u64::MAX };
        let set_idle = |world: &mut World, id: u32, idle: super::Idle| {
            let entity = dwarf_entity(world, id);
            *world.ecs.get_mut::<super::Idle>(entity).unwrap() = idle;
            world.ecs.get_mut::<super::Wander>(entity).unwrap().home = far;
        };
        let home = |world: &World, id: u32| {
            world
                .ecs
                .get::<super::Wander>(dwarf_entity(world, id))
                .unwrap()
                .home
        };

        // The step aside: holder 0 walks east through dwarf 1 in the room; 1 steps to the north.
        let (holder, blocker) = (at(8, FIX_Y, FIX_Z), at(9, FIX_Y, FIX_Z));
        for idle in resting.into_iter().chain([wanders]) {
            let mut world = room_and_tunnel();
            crew_at(&mut world, holder, blocker, &[0]);
            set_idle(&mut world, 1, idle);
            let mut occupied: BTreeSet<Pos> = world.dwarves().iter().map(|d| d.1).collect();
            assert!(super::resolve_blocked_step(
                &mut world.ecs,
                &BTreeSet::new(),
                &mut occupied,
                (super::Id(0), holder),
                &mut vec![blocker, at(10, FIX_Y, FIX_Z)],
                &BTreeSet::new(),
            ));
            let aside = world.dwarves()[1].1;
            assert_ne!(aside, blocker, "{idle:?}: he did not step aside");
            let want = if idle == wanders { aside } else { far };
            assert_eq!(home(&world, 1), want, "{idle:?}: step aside");
        }

        // A one-cell escape: idle dwarf 0 is head-on with holder 1 (his path starts on the holder's
        // tile), both have a way off, and the lower id leaves, one cell off the holder's path.
        for idle in resting.into_iter().chain([wanders]) {
            let mut world = room_and_tunnel();
            crew_at(&mut world, blocker, holder, &[]);
            set_idle(&mut world, 0, idle);
            let entity = dwarf_entity(&world, 0);
            world
                .ecs
                .entity_mut(entity)
                .insert(super::Path(vec![holder]));
            let mut occupied: BTreeSet<Pos> = world.dwarves().iter().map(|d| d.1).collect();
            assert!(super::resolve_blocked_step(
                &mut world.ecs,
                &BTreeSet::new(),
                &mut occupied,
                (super::Id(1), holder),
                &mut vec![blocker, at(10, FIX_Y, FIX_Z)],
                &BTreeSet::new(),
            ));
            let escaped = world.dwarves()[0].1;
            assert_ne!(escaped, blocker, "{idle:?}: he did not leave");
            assert!(
                world.ecs.get::<super::Path>(entity).is_none(),
                "{idle:?}: a one-cell escape leaves no path"
            );
            let want = if idle == wanders { escaped } else { far };
            assert_eq!(home(&world, 0), want, "{idle:?}: one-cell escape");
        }

        // The squeeze: the fixture of `an_idle_blocker_with_an_exit_ahead_swaps_after_the_wait`.
        for idle in resting.into_iter().chain([wanders]) {
            let mut world = room_and_tunnel();
            let spots = [13, 14, 12, 11, 10].map(|x| at(x, FIX_Y, FIX_Z));
            stand_miners_at(&mut world, spots);
            set_profession(&mut world, 1, super::Profession::Woodcutter);
            set_idle(&mut world, 1, idle);
            world.ecs.resource_mut::<super::Tick>().0 = 100;
            let (holder, blocker) = (spots[0], spots[1]);
            let mut occupied: BTreeSet<Pos> = spots.into_iter().collect();
            let mut path = vec![blocker, at(15, FIX_Y, FIX_Z)];
            for _ in 0..2 {
                assert!(!super::resolve_blocked_step(
                    &mut world.ecs,
                    &BTreeSet::new(),
                    &mut occupied,
                    (super::Id(0), holder),
                    &mut path,
                    &BTreeSet::new(),
                ));
                world.ecs.resource_mut::<super::Tick>().0 += super::SQUEEZE_WAIT_TICKS;
            }
            assert_eq!(world.dwarves()[1].1, holder, "{idle:?}: no squeeze");
            let want = if idle == wanders { holder } else { far };
            assert_eq!(home(&world, 1), want, "{idle:?}: squeeze");
        }
    }

    // ---- 13.11 review: a walk to the fire, blocked ----

    /// The campfire the walks in these tests go to, at the west end of a carved room; the
    /// gatherer's walk reads its fire from his `Idle::ToFire`, so no emitter is needed there.
    const ROOM_FIRE: Pos = Pos {
        x: 7,
        y: FIX_Y,
        z: FIX_Z,
    };

    /// Dwarf 0 holds `blocker` for good (a cooldown no run reaches the end of); dwarf 1 stands on
    /// `start`, walking to `ROOM_FIRE` with a one-cell path onto the blocker's tile, his home far
    /// off. Dwarves 2..5 are parked in closets.
    fn gatherer_behind_a_fixed_blocker(world: &mut World, blocker: Pos, start: Pos) {
        crew_at(world, blocker, start, &[]);
        let held = dwarf_entity(world, 0);
        world.ecs.get_mut::<super::Wander>(held).unwrap().cooldown = u32::MAX;
        let gatherer = dwarf_entity(world, 1);
        let mut gatherer = world.ecs.entity_mut(gatherer);
        *gatherer.get_mut::<super::Idle>().unwrap() = super::Idle::ToFire {
            fire: ROOM_FIRE,
            waited: 0,
        };
        let mut wander = gatherer.get_mut::<super::Wander>().unwrap();
        wander.home = at(40, 40, FIX_Z);
        wander.cooldown = 0;
        gatherer.insert(super::Path(vec![blocker]));
    }

    /// Steps until dwarf 1's walk to the fire is over; panics past `limit`. Asserts on every tick
    /// of the walk that he reads as walking (P1, Q4). Returns where he stands when it ends.
    fn walk_to_the_fire_ends(world: &mut World, limit: u64) -> Pos {
        loop {
            assert!(world.tick() < limit, "still walking to the fire at {limit}");
            world.step();
            let idle = world.idle()[1].1;
            let (_, at, state, _) = world.dwarves()[1];
            match idle {
                super::Idle::ToFire { .. } => assert_eq!(
                    state,
                    super::JobState::Walk,
                    "tick {}: walking to the fire at {at:?} reads {state:?}",
                    world.tick()
                ),
                super::Idle::AtFire { .. } => return at,
                other => panic!("the walk to the fire became {other:?}"),
            }
        }
    }

    // 13.11 review D4 (P13), the other side: no worldgen world is small enough to lack the ring
    // (a 7x7 camp clearing needs more than 15 cells across), so the spawn cell's fallback is pinned
    // here. A reach with no cell `HOME_RING` from the camp gives no spot; one with gives a ring cell.
    #[test]
    fn a_home_spot_needs_a_cell_on_the_ring() {
        let camp = at(50, 50, FIX_Z);
        let near: Vec<Pos> = (41..=59)
            .flat_map(|x| (41..=59).map(move |y| at(x, y, FIX_Z)))
            .collect();
        for id in 0..20 {
            assert_eq!(super::home_spot(7, super::Id(id), camp, &near), None);
        }
        let mut reach = near.clone();
        reach.push(at(62, 50, FIX_Z));
        assert_eq!(
            super::home_spot(7, super::Id(3), camp, &reach),
            Some(at(62, 50, FIX_Z))
        );
    }

    // 13.11 review D1 (P11): out of patience behind a dwarf who never moves, a gatherer with a way
    // round walks it to the fire, as an arrival does; he no longer holds "by the fire" seven cells
    // from it. With no way round (a one-wide tunnel) he still holds where he stands.
    // P1: on every tick of either walk, the waits included, he reads as walking.
    #[test]
    fn a_blocked_gatherer_walks_round_to_the_fire_or_holds_with_no_way_round() {
        let near_fire =
            |at: Pos| (at.x - ROOM_FIRE.x).abs() <= super::WANDER_RADIUS && at.z == ROOM_FIRE.z;

        // A way round: an open room x 6..=20, y FIX_Y-3..=FIX_Y+3.
        let mut world = solid_world();
        carve(
            &mut world,
            (6..=20).flat_map(|x| (FIX_Y - 3..=FIX_Y + 3).map(move |y| at(x, y, FIX_Z))),
        );
        let (blocker, start) = (at(13, FIX_Y, FIX_Z), at(14, FIX_Y, FIX_Z));
        assert!(!near_fire(start), "the start is by the fire");
        gatherer_behind_a_fixed_blocker(&mut world, blocker, start);
        let ended = walk_to_the_fire_ends(&mut world, 1_000);
        assert!(
            near_fire(ended) && (ended.y - ROOM_FIRE.y).abs() <= super::WANDER_RADIUS,
            "he holds at {ended:?}, short of the fire {ROOM_FIRE:?}"
        );

        // No way round: the tunnel of `room_and_tunnel`, the fire in its room.
        let mut world = room_and_tunnel();
        let (blocker, start) = (at(13, FIX_Y, FIX_Z), at(14, FIX_Y, FIX_Z));
        gatherer_behind_a_fixed_blocker(&mut world, blocker, start);
        let ended = walk_to_the_fire_ends(&mut world, 1_000);
        assert_eq!(ended, start, "with no way round he holds where he stands");
        assert_eq!(
            world.tick(),
            u64::from(super::ARRIVAL_PATIENCE_TICKS),
            "he held on the tick his patience ran out"
        );
    }

    // 13.11 review P1: a walk to the fire whose `Path` was taken (`clear_paths` wipes every one)
    // plans again, and on that tick reads as the walk it is, not the state it had.
    #[test]
    fn a_re_planned_walk_to_the_fire_reads_walking() {
        let mut world = solid_world();
        carve(
            &mut world,
            (6..=20).flat_map(|x| (FIX_Y - 3..=FIX_Y + 3).map(move |y| at(x, y, FIX_Z))),
        );
        crew_at(
            &mut world,
            at(20, FIX_Y + 3, FIX_Z),
            at(16, FIX_Y, FIX_Z),
            &[],
        );
        let entity = dwarf_entity(&world, 1);
        let mut dwarf = world.ecs.entity_mut(entity);
        *dwarf.get_mut::<super::Idle>().unwrap() = super::Idle::ToFire {
            fire: ROOM_FIRE,
            waited: 0,
        };
        *dwarf.get_mut::<JobState>().unwrap() = JobState::Idle;
        dwarf.get_mut::<super::Wander>().unwrap().cooldown = 0;
        assert!(!dwarf.contains::<super::Path>());
        world.step();
        assert!(
            matches!(world.idle()[1].1, super::Idle::ToFire { .. }),
            "{:?}",
            world.idle()[1].1
        );
        assert!(
            world.ecs.entity(entity).contains::<super::Path>(),
            "no re-plan"
        );
        assert_eq!(world.dwarves()[1].2, JobState::Walk);
    }

    // 13.11 review P2: a gatherer who turns miserable mid-walk stands where he is (13.10) and keeps
    // his home; the walk's path ending at the fire made its end his home. A miserable wanderer
    // still walks an exit path out of someone's way, and calls its end home (13.8).
    #[test]
    fn a_walk_to_the_fire_ends_where_misery_finds_him() {
        let far = at(40, 40, FIX_Z);
        let walk = vec![
            at(12, FIX_Y, FIX_Z),
            at(11, FIX_Y, FIX_Z),
            at(10, FIX_Y, FIX_Z),
        ];
        let start = at(13, FIX_Y, FIX_Z);
        for idle in [
            super::Idle::ToFire {
                fire: ROOM_FIRE,
                waited: 0,
            },
            super::Idle::Wander { until: u64::MAX },
        ] {
            let mut world = room_and_tunnel();
            crew_at(&mut world, at(16, FIX_Y, FIX_Z), start, &[]);
            world.ecs.resource_mut::<super::HungerOn>().0 = true;
            let entity = dwarf_entity(&world, 1);
            let mut dwarf = world.ecs.entity_mut(entity);
            *dwarf.get_mut::<super::Idle>().unwrap() = idle;
            dwarf.get_mut::<super::Hunger>().unwrap().0 = super::MISERABLE_AT;
            let mut wander = dwarf.get_mut::<super::Wander>().unwrap();
            wander.home = far;
            wander.cooldown = 0;
            dwarf.insert(super::Path(walk.clone()));
            for _ in 0..40 {
                world.step();
            }
            let (at_end, home) = (
                world.dwarves()[1].1,
                world.ecs.get::<super::Wander>(entity).unwrap().home,
            );
            if let super::Idle::ToFire { .. } = idle {
                assert_eq!(at_end, start, "the miserable gatherer walked on");
                assert_eq!(home, far, "his walk's end became his home");
            } else {
                assert_eq!(at_end, walk[2], "the miserable wanderer left the exit path");
                assert_eq!(home, walk[2], "the exit's end is not his home");
            }
        }
    }

    // #185 (12.10b AC 8): the review's five-dwarf chain. The miner (id 0) is at the dead end of the
    // one-wide tunnel behind four idle woodcutters whose homes are tunnel tiles; its dig is in the
    // room. The mirrored layout finishes at tick 370; this one was still undone at 40,100.
    #[test]
    fn a_dead_end_miner_behind_idle_woodcutters_finishes_its_dig() {
        let mut world = room_and_tunnel();
        stand_miners_at(
            &mut world,
            [16, 15, 14, 13, 12].map(|x| at(x, FIX_Y, FIX_Z)),
        );
        for id in 1..5 {
            set_profession(&mut world, id, super::Profession::Woodcutter);
            // 13.11 Amendment 1 re-pin: the woodcutters are held in a nap. They stood still only
            // because their homes were far off (no legal wander step); now they settle in the
            // tunnel and stroll, and this test is about the chain shift for the miner.
            let entity = dwarf_entity(&world, id);
            *world.ecs.get_mut::<super::Idle>(entity).unwrap() =
                super::Idle::Nap { until: u64::MAX };
        }
        insert_dig(&mut world, 0, ROOM_WALL);
        world.ecs.resource_mut::<super::Tick>().0 = 100;

        // Done by about tick 400 (the mirrored layout: 370); the bound is 2.5x that, not a tuned fit.
        let trace = watch(&mut world, 1_000, |_| {}, |world| world.jobs().is_empty());
        assert_eq!(world.tile(ROOM_WALL), Some(Tile::Empty));
        // 13.4: the squeeze backstops the chain shift, so completion alone cannot tell the shift
        // ran: without it the miner trades tiles with three of the four woodcutters (3), with it
        // with two (2), the shifted line having made room for the rest.
        assert!(
            tile_trades(&trace) <= 2,
            "{} tile trades: the idle chain did not shift",
            tile_trades(&trace)
        );
    }

    // 12.9 AC4: a dwarf falls onto a tile another dwarf stands on (an overhang dug over a cave).
    // It comes to rest on a free standable tile within 3 ticks of the support's removal.
    #[test]
    fn a_dwarf_that_falls_onto_another_comes_to_rest_on_a_free_tile() {
        let mut world = solid_world();
        let (cave, support, ledge) = (at(10, 10, 2), at(10, 10, 3), at(10, 10, 4));
        carve(&mut world, [at(9, 10, 2), cave, at(11, 10, 2), ledge]);
        crew_at(&mut world, ledge, cave, &[]);
        // 13.11 Amendment 1 re-pin: the dwarf in the cave is held in a nap. He stood still only
        // because his home was far off (no legal wander step); with no way back he now settles in
        // the cave and wanders, and the test is about the faller, not him.
        let held = dwarf_entity(&world, 1);
        *world.ecs.get_mut::<super::Idle>(held).unwrap() = super::Idle::Nap { until: u64::MAX };
        assert!(world.ecs.resource::<Terrain>().is_standable(ledge));
        assert!(world.set_tile(support, Tile::Empty));
        let removed_at = world.tick();

        let trace = watch(
            &mut world,
            removed_at + 3,
            |_| {},
            |world| world.dwarves()[0].1.z == 2,
        );
        let landed = world.dwarves()[0].1;
        assert!(world.tick() <= removed_at + 3);
        assert_ne!(landed, cave, "the faller landed on the dwarf under it");
        assert!(world.ecs.resource::<Terrain>().is_standable(landed));
        assert_eq!(
            world.dwarves()[1].1,
            cave,
            "the dwarf in the cave was moved"
        );
        // Positive: it did fall, through the hole, rather than being left hanging.
        assert!(trace.iter().any(|positions| positions[0] == support));
    }

    // 12.9 AC5 (amended, Task 0 Q1b): an idle dwarf stands on the only work position of a dig at
    // the end of the tunnel; the miner is in the tunnel between it and the open end. NO swap: the
    // miner backs out, the idle dwarf follows it out on an exit path, and the dig completes.
    #[test]
    fn an_idle_dwarf_on_the_dig_face_follows_the_miner_out_and_the_dig_completes() {
        let mut world = room_and_tunnel();
        let (miner_start, idle_start) = (at(13, FIX_Y, FIX_Z), at(16, FIX_Y, FIX_Z));
        crew_at(&mut world, miner_start, idle_start, &[0]);
        insert_dig(&mut world, 0, EAST_END);
        world.ecs.resource_mut::<super::Tick>().0 = 100;
        let idle = dwarf_entity(&world, 1);

        let miner = dwarf_entity(&world, 0);
        let mut had_path = false;
        let mut last_home = at(-1, -1, -1);
        // Each time the idle dwarf is given a new home: where it stood, whether it still had a
        // `Path`, and the tiles the miner still had to walk through.
        let mut relocations = Vec::new();
        let trace = watch(
            &mut world,
            1_200,
            |world| {
                had_path |= world.ecs.get::<super::Path>(idle).is_some();
                let home = world.ecs.get::<super::Wander>(idle).unwrap().home;
                if home != last_home {
                    last_home = home;
                    let mut route: Vec<Pos> = world
                        .ecs
                        .get::<super::Path>(miner)
                        .map(|path| path.0.clone())
                        .unwrap_or_default();
                    route.push(world.dwarves()[0].1);
                    let still_walking = world.ecs.get::<super::Path>(idle).is_some();
                    relocations.push((world.dwarves()[1].1, home, still_walking, route));
                }
                assert_nobody_released(world);
            },
            |world| world.jobs().is_empty(),
        );
        assert_eq!(world.tile(EAST_END), Some(Tile::Empty));
        // Positive: the idle dwarf was given an exit path and walked it.
        assert!(had_path, "the idle dwarf never got an exit path");
        // Its last move left it on a tile it calls home, with no path, outside the tunnel and off
        // the miner's remaining route. (It wanders again afterwards, within WANDER_RADIUS of home.)
        let (tile, home, still_walking, route) = relocations.last().cloned().unwrap();
        assert_eq!(tile, home);
        assert!(!still_walking, "the exit path was not removed on arrival");
        assert!(
            tile.x <= 10,
            "the idle dwarf stopped inside the tunnel at {tile:?}"
        );
        assert!(
            !route.contains(&tile),
            "{tile:?} is on the miner's route {route:?}"
        );
        // Positive: the miner backed out west of where it started.
        assert!(trace.iter().any(|positions| positions[0].x < miner_start.x));
    }

    // 12.9 AC6: occupancy is a step-time rule, never a claim-time one. An idle dwarf stands in the
    // only passage (the one-wide tunnel) to a reachable dig. The miner still claims it once its
    // reaction delay has passed, the job is never stamped with a retry, and it completes.
    #[test]
    fn a_dwarf_in_the_only_passage_does_not_make_a_reachable_job_unreachable_at_claim_time() {
        let mut world = room_and_tunnel();
        let (miner_start, idle_start) = (at(9, FIX_Y, FIX_Z), at(13, FIX_Y, FIX_Z));
        crew_at(&mut world, miner_start, idle_start, &[0]);
        insert_dig(&mut world, 0, EAST_END);
        // Starts at tick 0, so the claim waits out the reaction delay, and the idle dwarf's wander
        // rest outlasts it: it is still in the passage when the claim is made.
        let idle = dwarf_entity(&world, 1);
        world.ecs.get_mut::<super::Wander>(idle).unwrap().cooldown = 40;

        let mut claimed_at = None;
        let mut stamped = false;
        watch(
            &mut world,
            1_000,
            |world| {
                stamped |= world.jobs().iter().any(|job| job.retry_after != 0);
                if claimed_at.is_none() && world.claims()[0].1.is_some() {
                    claimed_at = Some((world.tick(), world.dwarves()[1].1));
                }
            },
            |world| world.jobs().is_empty(),
        );
        assert!(!stamped, "the job was stamped with a retry");
        let (tick, blocker) = claimed_at.expect("the miner never claimed the dig");
        assert!(
            tick > 1,
            "claimed at tick {tick}, before any reaction delay"
        );
        assert!(
            (11..=16).contains(&blocker.x) && blocker.y == FIX_Y,
            "the idle dwarf left the passage before the claim: {blocker:?}"
        );
        assert_eq!(world.tile(EAST_END), Some(Tile::Empty));
    }

    // ---- 12.9 Task 10 (#162): every uncarried item blocks ----

    fn spawn_stone(world: &mut World, id: u32, pos: Pos) {
        world
            .ecs
            .spawn((super::Item(super::ItemKind::Stone), super::Id(id), pos));
    }

    /// Uncarried item tiles as the wire shows them: `items()` minus whatever `carrying()` holds.
    fn loose_item_tiles(world: &World) -> BTreeMap<u32, Pos> {
        let carried: BTreeSet<u32> = world
            .carrying()
            .into_iter()
            .filter_map(|(_, c)| c)
            .collect();
        world
            .items()
            .into_iter()
            .filter(|(id, _)| !carried.contains(&id.0))
            .map(|(id, pos)| (id.0, pos))
            .collect()
    }

    // 12.9 AC10 (corridor): one stone in a one-wide corridor that has a way round (a parallel
    // row joined at both ends). The miner's goal lies past the stone: it takes the way round and
    // never enters the stone's cell.
    #[test]
    fn a_dwarf_with_a_goal_past_a_stone_in_a_corridor_goes_round_it() {
        let mut world = solid_world();
        let corridor = (11..=17).map(|x| at(x, FIX_Y, FIX_Z));
        let bypass = (11..=17).map(|x| at(x, FIX_Y - 2, FIX_Z));
        carve(&mut world, corridor.chain(bypass));
        carve(
            &mut world,
            [at(11, FIX_Y - 1, FIX_Z), at(17, FIX_Y - 1, FIX_Z)],
        );
        let (start, stone, face) = (
            at(11, FIX_Y, FIX_Z),
            at(14, FIX_Y, FIX_Z),
            at(18, FIX_Y, FIX_Z),
        );
        let parked = at(30, 30, FIX_Z);
        carve(&mut world, [parked]);
        crew_at(&mut world, start, parked, &[0]);
        spawn_stone(&mut world, 100, stone);
        insert_dig(&mut world, 0, face);
        world.ecs.resource_mut::<super::Tick>().0 = 100;

        let mut entered = Vec::new();
        let mut used_bypass = false;
        let trace = watch(
            &mut world,
            1_000,
            |world| {
                let at_now = world.dwarves()[0].1;
                if at_now == stone {
                    entered.push(world.tick());
                }
                used_bypass |= at_now.y == FIX_Y - 2;
            },
            |world| world.jobs().is_empty(),
        );
        assert_eq!(world.tile(face), Some(Tile::Empty), "the dig completed");
        assert!(
            entered.is_empty(),
            "the miner stood in the stone's cell at ticks {entered:?}"
        );
        assert!(trace.iter().all(|positions| positions[0] != stone));
        // Positive: the miner really went the long way round.
        assert!(used_bypass, "the miner never used the bypass row");
    }

    /// A flat room (x 6..=24, y 14..=26, z `FIX_Z`) for the haul fixtures: dwarves 0 and 1 are
    /// haulers, the rest are parked in closets.
    fn haul_room(hauler: Pos) -> World {
        let mut world = solid_world();
        let room = (6..=24).flat_map(|x| (14..=26).map(move |y| at(x, y, FIX_Z)));
        carve(&mut world, room);
        crew_at(&mut world, hauler, at(6, 14, FIX_Z), &[]);
        set_profession(&mut world, 0, super::Profession::Hauler);
        set_profession(&mut world, 1, super::Profession::Hauler);
        world.ecs.resource_mut::<super::Tick>().0 = 100;
        world
    }

    fn manhattan_one_same_z(a: Pos, b: Pos) -> bool {
        a.z == b.z && a.x.abs_diff(b.x) + a.y.abs_diff(b.y) == 1
    }

    // 12.9 AC11: the hauler picks up from a 4-neighbour of the stone and delivers from a
    // 4-neighbour of the cell the stone lands on; it is never on either cell.
    #[test]
    fn a_hauler_picks_up_and_drops_from_the_next_tile() {
        let mut world = haul_room(at(8, 20, FIX_Z));
        let (stone, landing) = (at(10, 20, FIX_Z), at(18, 20, FIX_Z));
        spawn_stone(&mut world, 100, stone);
        world.ecs.resource_mut::<super::Zones>().0.insert(landing);

        let mut picked_up = None;
        let mut dropped = None;
        let mut was_carrying = [false; 5];
        watch(
            &mut world,
            2_000,
            |world| {
                for (i, (_, held)) in world.carrying().into_iter().enumerate() {
                    let hauler = world.dwarves()[i].1;
                    if held.is_some() && !was_carrying[i] {
                        picked_up = Some((world.tick(), hauler));
                    }
                    if held.is_none() && was_carrying[i] {
                        dropped = Some((world.tick(), hauler, loose_item_tiles(world)[&100]));
                    }
                    was_carrying[i] = held.is_some();
                }
            },
            // The haul job is made on the first step, so wait for it to exist and then finish.
            |world| world.tick() > 100 && world.jobs().is_empty(),
        );
        let (tick, hauler) = picked_up.expect("the stone was never picked up");
        assert!(
            manhattan_one_same_z(hauler, stone),
            "tick {tick}: the hauler picked up from {hauler:?}, not a 4-neighbour of {stone:?}"
        );
        let (tick, hauler, landed) = dropped.expect("the stone was never delivered");
        assert_eq!(landed, landing, "the stone must land on the pile cell");
        assert!(
            manhattan_one_same_z(hauler, landing),
            "tick {tick}: the hauler dropped from {hauler:?}, not a 4-neighbour of {landing:?}"
        );
    }

    // 12.9 AC12: a 3x3 pile with more than nine reachable loose stones fills all nine cells, and
    // the centre is filled before every edge cell (the pile fills from the inside out).
    #[test]
    fn a_3x3_pile_fills_from_the_inside_out() {
        // Measured: all nine cells full by tick 1,257 (the clock starts at 100). The bound is 1.6x.
        const FILL_BOUND: u64 = 2_000;
        let mut world = haul_room(at(8, 20, FIX_Z));
        let pile: BTreeSet<Pos> = (17..=19)
            .flat_map(|x| (19..=21).map(move |y| at(x, y, FIX_Z)))
            .collect();
        world
            .ecs
            .resource_mut::<super::Zones>()
            .0
            .extend(pile.iter().copied());
        for (k, y) in (15..=25).enumerate() {
            spawn_stone(&mut world, 100 + k as u32, at(8 + (k as i32 % 2), y, FIX_Z));
        }
        // Eleven stones for nine cells; the hauler at (8, 20) stands beside one of them.

        let mut filled_at: BTreeMap<Pos, u64> = BTreeMap::new();
        watch(
            &mut world,
            FILL_BOUND,
            |world| {
                for pos in loose_item_tiles(world).into_values() {
                    if pile.contains(&pos) {
                        filled_at.entry(pos).or_insert(world.tick());
                    }
                }
            },
            |world| {
                loose_item_tiles(world)
                    .into_values()
                    .filter(|pos| pile.contains(pos))
                    .collect::<BTreeSet<_>>()
                    .len()
                    == 9
            },
        );
        assert_eq!(filled_at.len(), 9, "all nine cells filled: {filled_at:?}");
        let centre = at(18, 20, FIX_Z);
        for (cell, tick) in &filled_at {
            assert!(
                *cell == centre || filled_at[&centre] < *tick,
                "centre filled at {} but edge {cell:?} at {tick}",
                filled_at[&centre]
            );
        }
    }

    // 12.9 review #184: stones already lie on the four edge-middles of a 3x3 pile (a pile placed
    // over loose stones, or `release_claim`'s abnormal drop), so the free centre is walled in and
    // only the four corners can be reached. The pile still takes the next stone, on a corner.
    #[test]
    fn a_walled_in_free_cell_does_not_stop_the_pile() {
        // Measured: the corner delivery lands at tick 312 (the clock starts at 100).
        const DELIVERY_BOUND: u64 = 1_000;
        let mut world = haul_room(at(8, 20, FIX_Z));
        let pile: BTreeSet<Pos> = (17..=19)
            .flat_map(|x| (19..=21).map(move |y| at(x, y, FIX_Z)))
            .collect();
        world
            .ecs
            .resource_mut::<super::Zones>()
            .0
            .extend(pile.iter().copied());
        let edges = [
            at(17, 20, FIX_Z),
            at(19, 20, FIX_Z),
            at(18, 19, FIX_Z),
            at(18, 21, FIX_Z),
        ];
        for (k, edge) in edges.into_iter().enumerate() {
            spawn_stone(&mut world, 200 + k as u32, edge);
        }
        spawn_stone(&mut world, 100, at(10, 20, FIX_Z));

        watch(
            &mut world,
            DELIVERY_BOUND,
            |_| {},
            |world| {
                loose_item_tiles(world)
                    .get(&100)
                    .is_some_and(|pos| pile.contains(pos))
            },
        );
        let landed = loose_item_tiles(&world)[&100];
        let corners = [
            at(17, 19, FIX_Z),
            at(19, 19, FIX_Z),
            at(17, 21, FIX_Z),
            at(19, 21, FIX_Z),
        ];
        assert!(
            corners.contains(&landed),
            "the stone landed on {landed:?}, not a reachable corner"
        );
    }

    // 12.12 review run 2, Decision 1 (b): the entrance floods ran on every haul claim and delivery,
    // and between spread piles each ran to the cap (4x the tick). Their answers are now kept until
    // the terrain or the zones change. A 5x5 pile holds a hole at (7,7) whose fourth side is a rock
    // spur out to the pile's edge, so the hole is a pocket until the spur is dug or the pile cells
    // north of the hole leave the zone.
    #[test]
    fn the_entrance_floods_are_kept_until_the_terrain_or_the_zones_change() {
        let at1 = |x, y| Pos { x, y, z: 1 };
        let (hole, spur) = (at1(7, 7), [at1(7, 8), at1(7, 9)]);
        let fixture = || {
            let mut terrain = flat_terrain(16, 16);
            for cell in spur {
                terrain.set_tile(cell, Tile::Solid(Material::Stone));
            }
            let zones: BTreeSet<Pos> = (5..=9)
                .flat_map(|x| (5..=9).map(move |y| at1(x, y)))
                .filter(|cell| *cell != hole && !spur.contains(cell))
                .collect();
            (terrain, zones)
        };
        let targets = |terrain: &Terrain, zones: &BTreeSet<Pos>| {
            super::FLOODED.with(|n| n.set(0));
            let targets = super::pile_targets(terrain, &BTreeSet::new(), zones);
            (targets, super::FLOODED.with(|n| n.get()))
        };

        let (mut terrain, zones) = fixture();
        let (first, flooded) = targets(&terrain, &zones);
        assert_eq!(first[&at1(7, 6)], 2, "the hole is a pocket");
        assert!(flooded > 0);
        let (again, flooded) = targets(&terrain, &zones);
        assert_eq!(again, first);
        assert_eq!(flooded, 0, "unchanged terrain and zones flood nothing");
        for cell in spur {
            terrain.set_tile(cell, Tile::Empty);
        }
        assert_eq!(
            targets(&terrain, &zones).0[&at1(7, 6)],
            1,
            "the dug spur opens the hole"
        );

        let (terrain, mut zones) = fixture();
        assert_eq!(targets(&terrain, &zones).0[&at1(6, 7)], 2);
        zones.remove(&at1(7, 5));
        zones.remove(&at1(7, 6));
        assert_eq!(
            targets(&terrain, &zones).0[&at1(6, 7)],
            1,
            "the hole opens north once those cells leave the zone"
        );
    }

    // 13.3: `pile_targets` keeps its last answer, keyed by the `blocked` cells among the zone cells
    // and their side neighbours. A cell `c` with rock on three sides is entered by its fourth, the
    // door; blocking the door (a neighbour OUTSIDE the zone) must give the fresh answer, and so must
    // blocking a zone cell. The oracle is the same fixture rebuilt, whose `pile_ground` is empty.
    #[test]
    fn a_blocked_cell_beside_the_pile_gives_the_fresh_answer() {
        let at1 = |x, y| Pos { x, y, z: 1 };
        let rock = |terrain: &mut Terrain, cells: &[Pos]| {
            for &cell in cells {
                terrain.set_tile(cell, Tile::Solid(Material::Stone));
            }
        };
        let one_cell = || {
            let mut terrain = flat_terrain(12, 12);
            rock(&mut terrain, &[at1(6, 5), at1(5, 4), at1(5, 6)]);
            (terrain, BTreeSet::from([at1(5, 5)]))
        };
        // Case (iv): the far cell of a two-cell zone is blocked; the near one is the way in.
        let two_cells = || {
            let mut terrain = flat_terrain(12, 12);
            rock(
                &mut terrain,
                &[at1(5, 4), at1(5, 6), at1(6, 4), at1(6, 6), at1(7, 5)],
            );
            (terrain, BTreeSet::from([at1(5, 5), at1(6, 5)]))
        };
        let none = BTreeSet::new();
        let check = |fixture: &dyn Fn() -> (Terrain, BTreeSet<Pos>),
                     blocked_cell: Pos,
                     open: BTreeMap<Pos, u32>| {
            let (terrain, zones) = fixture();
            let blocked = BTreeSet::from([blocked_cell]);
            assert_eq!(super::pile_targets(&terrain, &none, &zones), open, "(i)");
            let (fresh_terrain, fresh_zones) = fixture();
            let fresh = super::pile_targets(&fresh_terrain, &blocked, &fresh_zones);
            assert_ne!(fresh, open, "the fixture's blocked cell must matter");
            assert_eq!(
                super::pile_targets(&terrain, &blocked, &zones),
                fresh,
                "(ii) a blocked {blocked_cell:?} gives the fresh answer"
            );
            assert_eq!(super::pile_targets(&terrain, &none, &zones), open, "(iii)");
        };
        check(&one_cell, at1(4, 5), BTreeMap::from([(at1(5, 5), 1)]));
        check(
            &two_cells,
            at1(6, 5),
            BTreeMap::from([(at1(5, 5), 1), (at1(6, 5), 2)]),
        );
    }

    // 13.3: the same inputs twice are one computation; a tile or the zones changing drops the memo.
    #[test]
    fn the_pile_answer_is_kept_until_a_tile_or_the_zones_change() {
        let at1 = |x, y| Pos { x, y, z: 1 };
        let hits = || super::MEMO_HITS.with(|n| n.get());
        let mut terrain = flat_terrain(12, 12);
        let mut zones = BTreeSet::from([at1(5, 5), at1(6, 5)]);
        let blocked = BTreeSet::new();

        let first = super::pile_targets(&terrain, &blocked, &zones);
        let before = hits();
        let again = super::pile_targets(&terrain, &blocked, &zones);
        assert_eq!(hits(), before + 1, "unchanged inputs are a hit");
        assert_eq!(again, first);

        terrain.set_tile(at1(0, 0), Tile::Solid(Material::Stone));
        let before = hits();
        super::pile_targets(&terrain, &blocked, &zones);
        assert_eq!(hits(), before, "a set_tile drops the memo");

        let before = hits();
        super::pile_targets(&terrain, &blocked, &zones);
        assert_eq!(hits(), before + 1, "and the answer is kept again");

        zones.remove(&at1(6, 5));
        let before = hits();
        super::pile_targets(&terrain, &blocked, &zones);
        assert_eq!(hits(), before, "a zones change drops the memo");
    }

    // 12.12 review run 3: four bars, two deep, ring a 3x3 hole at (8,8), with rock at the corners
    // so no bar touches another. No bar's own box holds any of the hole, so a flood that is open
    // once it leaves EVERY pile's box (`54b35bd`, the rule Wolf re-ruled away from) called the hole
    // open and every bar cell lay one deep. One box over all four holds the hole: a pocket.
    // NOTE: hauling this shape on HEAD still stalls (14 of 24, haulers stand in the hole to fill its
    // last way out, #207), so this pins the depths, not a fill.
    #[test]
    fn a_hole_outside_each_piles_own_box_is_still_a_pocket() {
        let at1 = |x, y| Pos { x, y, z: 1 };
        let mut terrain = flat_terrain(16, 16);
        for dx in [-3, -2, 2, 3] {
            for dy in [-3, -2, 2, 3] {
                terrain.set_tile(at1(8 + dx, 8 + dy), Tile::Solid(Material::Stone));
            }
        }
        // Each bar: 3 cells along its side, at Chebyshev distance 2 (inner) and 3 (outer).
        let bars = |out: i32| {
            (-1..=1).flat_map(move |a: i32| {
                [(a, -out), (a, out), (-out, a), (out, a)].map(|(dx, dy)| at1(8 + dx, 8 + dy))
            })
        };
        let zones: BTreeSet<Pos> = bars(2).chain(bars(3)).collect();
        assert_eq!(zones.len(), 24);
        let targets = super::pile_targets(&terrain, &BTreeSet::new(), &zones);
        assert_eq!(targets.len(), 24, "every bar cell is a target");
        for cell in bars(3) {
            assert_eq!(targets[&cell], 1, "{cell:?} touches open ground");
        }
        for cell in bars(2) {
            assert_eq!(
                targets[&cell], 2,
                "{cell:?} lies inside: the hole is a pocket"
            );
        }
    }

    /// 13.11 Amendment 1 re-pin (was `a_wander_step_rests_ten_ticks_plus_its_seeded_pause`; Wolf at
    /// the seat: every dwarf walked, stopped, walked on one tempo): a wanderer strolls 2-25 cells at
    /// the walking pace, one step every `STEP_REST_TICKS` + 1 ticks, then lingers 10-400 ticks
    /// more. Run 3 (every walk and every stop "as long" as the next): mostly short, some long. The
    /// oracle is the ranges and the spread, written out here, not `linger` or `skewed`. Dwarf 0's
    /// spell is held open and he is homed where he stands, so he only strolls.
    #[test]
    fn a_wanderer_strolls_a_few_cells_then_lingers_a_varied_while() {
        let mut world = World::generate(42, Dims::DEFAULT);
        home_where_they_stand(&mut world);
        let entity = dwarf_entity(&world, 0);
        *world.ecs.get_mut::<super::Idle>(entity).unwrap() =
            super::Idle::Wander { until: u64::MAX };
        let mut moves = Vec::new();
        let mut was = world.dwarves()[0].1;
        let home = was;
        let mut farthest = 0;
        let mut headings = BTreeMap::new();
        let mut last = 0;
        while moves.len() < 400 {
            world.step();
            // Checked as he goes, so a stroll that waits in someone's way fails here, not hangs.
            assert!(
                world.tick() - last <= 411,
                "he stood still from tick {last} to {}: longer than any linger (410)",
                world.tick()
            );
            let now = world.dwarves()[0].1;
            if now != was {
                last = world.tick();
                farthest = farthest.max((now.x - home.x).abs().max((now.y - home.y).abs()));
                *headings.entry((now.x - was.x, now.y - was.y)).or_insert(0) += 1;
                moves.push(world.tick());
                was = now;
            }
        }
        let (mut strolls, mut steps, mut lingers, mut cut) = (Vec::new(), 1, BTreeSet::new(), 0);
        for pair in moves.windows(2) {
            let gap = pair[1] - pair[0] - 1;
            if gap == 10 {
                steps += 1;
            } else if gap == 21 {
                // A stroll cut short, its next cell taken by another dwarf: the step's rest, then
                // he looks again at the step pace (10 + 1 + 10).
                cut += 1;
                strolls.push(steps);
                steps = 1;
            } else {
                assert!(
                    (20..=410).contains(&gap),
                    "after the step on tick {} he stood {gap} ticks: neither the walking pace (10), \
                     a cut stroll (21) nor a linger (20-410)",
                    pair[0]
                );
                lingers.insert(gap);
                strolls.push(steps);
                steps = 1;
            }
        }
        assert!(
            cut * 4 <= strolls.len(),
            "{cut} of {} strolls cut short",
            strolls.len()
        );
        // The last stroll may be cut off by the count; the others are whole.
        for stroll in &strolls {
            assert!(
                (1..=25).contains(stroll),
                "a stroll of {stroll} steps: {strolls:?}"
            );
        }
        // Positive: he strolls more than one cell at a time, and the lingers are not one rhythm.
        assert!(
            strolls.iter().filter(|stroll| **stroll >= 3).count() >= 3,
            "few strolls of three or more: {strolls:?}"
        );
        assert!(lingers.len() > 3, "the lingers were {lingers:?}");
        // Run 3: short and long both, in walks and in stops: a 2-cell stroll and one of 15 or
        // more; a linger under 2 s and one over 29 s.
        assert!(
            strolls.contains(&2) && strolls.iter().any(|s| *s >= 15),
            "strolls {strolls:?}"
        );
        assert!(
            lingers.iter().any(|g| *g < 30) && lingers.iter().any(|g| *g > 300),
            "lingers {lingers:?}"
        );
        // Amendment 1 (A3): the leash is wider than the walk-in box's 3 cells.
        assert!(farthest > 3, "he kept within {farthest} cells of home");
        // Each cell of a stroll is a random pick: every heading carries at least one step in
        // eight (measured 97-102 of 400 each; always the first candidate gave y 15 and 21).
        for heading in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let taken = headings.get(&heading).copied().unwrap_or(0);
            assert!(taken * 8 >= moves.len(), "headings {headings:?}");
        }
    }

    // ---- 12.12 goals: a world with hand-placed items on a pile ----

    /// A pile of `n` cells along y 0 at z 1 (x 0..n), zoned. Nothing is loose, so no haul job
    /// exists and the items stay where they are put.
    fn goal_pile(world: &mut World, n: i32) -> Vec<Pos> {
        let cells: Vec<Pos> = (0..n).map(|x| at(x, 0, 1)).collect();
        world
            .ecs
            .resource_mut::<super::Zones>()
            .0
            .extend(cells.iter().copied());
        cells
    }

    fn put_item(world: &mut World, id: u32, kind: super::ItemKind, pos: Pos) {
        world.ecs.spawn((super::Item(kind), super::Id(id), pos));
    }

    fn goal_progress(world: &World) -> Vec<(u32, bool)> {
        world
            .goals()
            .iter()
            .map(|goal| (goal.progress, goal.completed))
            .collect()
    }

    #[test]
    fn goal_progress_counts_stored_items_only() {
        use super::ItemKind::{Bloodstone, Stone, Tetrahedrite, Wood};
        let mut world = World::generate(42, Dims::DEFAULT);
        let pile = goal_pile(&mut world, 6);
        // Stored: wood 100 on cell 0, wood 102 on cell 1, tetrahedrite 104 on cell 4.
        put_item(&mut world, 100, Wood, pile[0]);
        put_item(&mut world, 102, Wood, pile[1]);
        put_item(&mut world, 104, Tetrahedrite, pile[4]);
        // A second item on one cell is not stored.
        put_item(&mut world, 101, Wood, pile[0]);
        // A wood above a LOWER-id stone on its cell is not stored; the stone is, but is no goal.
        put_item(&mut world, 99, Stone, pile[2]);
        put_item(&mut world, 105, Wood, pile[2]);
        // A loose item (off the zone) is not stored.
        put_item(&mut world, 103, Wood, at(20, 0, 1));
        put_item(&mut world, 106, Bloodstone, at(21, 0, 1));
        // A carried item sitting on a zone cell is not stored.
        put_item(&mut world, 107, Wood, pile[3]);
        let entity = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(0)))
            .expect("dwarf zero exists")
            .id();
        world.ecs.get_mut::<super::Carrying>(entity).unwrap().0 = Some(107);
        // The carrier stands on that cell, so the carried item lies on the pile; read before the
        // step, which may walk him off it.
        *world.ecs.get_mut::<Pos>(entity).unwrap() = pile[3];
        assert_eq!(
            goal_progress(&world),
            vec![(2, false), (1, false), (0, false), (0, false)],
            "a carried item on a pile cell is not stored"
        );

        world.step();

        assert_eq!(
            goal_progress(&world),
            vec![(2, false), (1, false), (0, false), (0, false)],
            "progress is the stored count of each kind"
        );
    }

    #[test]
    fn a_completed_goal_stays_completed_when_its_stock_leaves() {
        let mut world = World::generate(42, Dims::DEFAULT);
        let pile = goal_pile(&mut world, 10);
        for (i, cell) in pile.iter().enumerate() {
            put_item(&mut world, 100 + i as u32, super::ItemKind::Wood, *cell);
        }
        world.step();
        assert_eq!(goal_progress(&world)[0], (10, true));

        // The pile is removed: the count follows the stock down, the goal stays done.
        world.ecs.resource_mut::<super::Zones>().0.clear();
        world.step();
        assert_eq!(goal_progress(&world)[0], (0, true));

        // Re-zone, then move one item off its cell: still done, progress is what is stored.
        world
            .ecs
            .resource_mut::<super::Zones>()
            .0
            .extend(pile.iter().copied());
        let moved = world
            .ecs
            .iter_entities()
            .find(|entity| entity.get::<super::Id>() == Some(&super::Id(100)))
            .expect("item 100 exists")
            .id();
        *world.ecs.get_mut::<Pos>(moved).unwrap() = at(30, 0, 1);
        world.step();
        assert_eq!(goal_progress(&world)[0], (9, true));
    }

    #[test]
    fn a_goal_completes_only_after_the_ones_ahead_of_it() {
        use super::ItemKind::{Bloodstone, Tetrahedrite};
        let mut world = World::generate(42, Dims::DEFAULT);
        let pile = goal_pile(&mut world, 11);
        put_item(&mut world, 100, Bloodstone, pile[0]);
        for i in 0..10 {
            put_item(&mut world, 101 + i, Tetrahedrite, pile[1 + i as usize]);
        }
        world.step();
        // Bloodstone is stored and its count is met, yet nothing ahead of it is done.
        assert_eq!(
            goal_progress(&world),
            vec![(0, false), (10, false), (1, false), (0, false)],
            "bloodstone stored first must not complete"
        );
    }

    #[test]
    fn the_chain_cascades_in_one_tick() {
        use super::ItemKind::{Bloodstone, Tetrahedrite, Wood};
        let mut world = World::generate(42, Dims::DEFAULT);
        let pile = goal_pile(&mut world, 21);
        put_item(&mut world, 100, Bloodstone, pile[0]);
        for i in 0..10 {
            put_item(&mut world, 101 + i, Tetrahedrite, pile[1 + i as usize]);
        }
        // Wood is one short: nothing completes, the later stock waits.
        for i in 0..9 {
            put_item(&mut world, 120 + i, Wood, pile[11 + i as usize]);
        }
        world.step();
        assert_eq!(
            goal_progress(&world),
            vec![(9, false), (10, false), (1, false), (0, false)]
        );

        // The tenth wood lands on the last pile cell: all three complete on that one tick (D2).
        put_item(&mut world, 129, Wood, pile[20]);
        world.step();
        assert_eq!(
            goal_progress(&world),
            vec![(10, true), (10, true), (1, true), (0, false)],
            "goal 1 meeting its target completes goals 2 and 3, whose stock is already there"
        );
    }

    // ---- 13.8: arrivals walk in ----

    fn arrival_targets(world: &mut World) -> BTreeMap<super::Id, Pos> {
        world
            .ecs
            .query::<(&super::Id, &super::Arriving)>()
            .iter(&world.ecs)
            .map(|(id, arriving)| (*id, arriving.to))
            .collect()
    }

    fn dwarf_home(world: &mut World, id: super::Id) -> Pos {
        world
            .ecs
            .query::<(&super::Id, &super::Wander)>()
            .iter(&world.ecs)
            .find(|(candidate, _)| **candidate == id)
            .expect("dwarf exists")
            .1
            .home
    }

    fn step_to(world: &mut World, tick: u64) {
        while world.tick() < tick {
            world.step();
        }
    }

    fn arrival_waited(world: &mut World, id: super::Id) -> Option<u32> {
        world
            .ecs
            .query::<(&super::Id, &super::Arriving)>()
            .iter(&world.ecs)
            .find(|(candidate, _)| **candidate == id)
            .map(|(_, arriving)| arriving.waited)
    }

    /// Dwarf 1 is an arrival on a one-tile path whose next tile is held by dwarf 0, who never
    /// leaves (a `Wander.cooldown` no run reaches the end of). Returns the world and the arrival's
    /// start tile.
    fn arrival_behind_a_fixed_blocker() -> (World, Pos) {
        let mut world = World::generate(42, Dims::DEFAULT);
        let blocker_at = world.dwarves()[0].1;
        let occupied: BTreeSet<Pos> = world.dwarves().iter().map(|d| d.1).collect();
        let start = [(-1, 0), (1, 0), (0, -1), (0, 1)]
            .into_iter()
            .map(|(dx, dy)| Pos {
                x: blocker_at.x + dx,
                y: blocker_at.y + dy,
                z: blocker_at.z,
            })
            .find(|p| {
                world.ecs.resource::<super::Terrain>().is_standable(*p) && !occupied.contains(p)
            })
            .expect("a free standable tile beside dwarf 0");
        for (id, at) in [(0, blocker_at), (1, start)] {
            let entity = world
                .ecs
                .iter_entities()
                .find(|entity| entity.get::<super::Id>() == Some(&super::Id(id)))
                .expect("dwarf exists")
                .id();
            let mut entity = world.ecs.entity_mut(entity);
            entity.insert(at);
            if id == 0 {
                entity.get_mut::<super::Wander>().unwrap().cooldown = u32::MAX;
            } else {
                let mut wander = entity.get_mut::<super::Wander>().unwrap();
                wander.home = at;
                wander.cooldown = 0;
                entity.insert((
                    super::Path(vec![blocker_at]),
                    super::Arriving {
                        to: Pos {
                            x: 0,
                            y: 0,
                            z: at.z,
                        },
                        waited: 0,
                    },
                ));
            }
        }
        (world, start)
    }

    // 13.8 (Wolf's ruling on the stalled they-keep-coming): an arrival that has waited
    // `ARRIVAL_PATIENCE_TICKS` on an occupied tile ends its walk where it stands.
    #[test]
    fn an_arrival_gives_up_after_waiting_the_patience_limit_behind_a_blocker() {
        let (mut world, start) = arrival_behind_a_fixed_blocker();
        let id = super::Id(1);
        for _ in 0..super::ARRIVAL_PATIENCE_TICKS - 1 {
            world.step();
        }
        assert_eq!(arrival_waited(&mut world, id), Some(99), "still waiting");
        assert_eq!(world.dwarves()[1].1, start);
        world.step();
        assert_eq!(arrival_waited(&mut world, id), None, "the walk ended");
        assert_eq!(world.dwarves()[1].1, start);
        assert_eq!(dwarf_home(&mut world, id), start);
    }

    // 13.11 Amendment 1: out of patience behind a dwarf who never moves (a lingerer, a napper),
    // an arrival with a way round walks it to his destination instead of settling short. The
    // destination is six cells past the blocker, so where he started is not near it.
    #[test]
    fn an_arrival_blocked_past_his_patience_walks_round_to_his_destination() {
        let (mut world, start) = arrival_behind_a_fixed_blocker();
        let blocker_at = world.dwarves()[0].1;
        let to = Pos {
            x: blocker_at.x + 6 * (blocker_at.x - start.x),
            y: blocker_at.y + 6 * (blocker_at.y - start.y),
            z: start.z,
        };
        assert!(
            !super::near_arrival_target(to, start),
            "the start is near {to:?}"
        );
        let arrival = dwarf_entity(&world, 1);
        world.ecs.get_mut::<super::Arriving>(arrival).unwrap().to = to;
        let id = super::Id(1);
        while arrival_waited(&mut world, id).is_some() {
            assert!(world.tick() < 2_000, "the arrival is still walking");
            world.step();
        }
        let ended = world.dwarves()[1].1;
        assert!(
            super::near_arrival_target(to, ended),
            "his walk ended at {ended:?}, short of {to:?} (started {start:?})"
        );
    }

    // 13.8: `waited` is saved. A load that reset it would give the arrival a fresh patience.
    #[test]
    fn a_save_round_trip_keeps_the_arrival_wait_count() {
        let (mut world, _) = arrival_behind_a_fixed_blocker();
        for _ in 0..40 {
            world.step();
        }
        let id = super::Id(1);
        assert_eq!(arrival_waited(&mut world, id), Some(40));
        let json = serde_json::to_string(&world.to_save()).unwrap();
        let mut loaded = World::from_save(serde_json::from_str(&json).unwrap());
        assert_eq!(arrival_waited(&mut loaded, id), Some(40));
        for _ in 0..70 {
            world.step();
            loaded.step();
        }
        assert_eq!(arrival_waited(&mut world, id), None);
        assert_eq!(arrival_waited(&mut loaded, id), None);
        assert_eq!(
            serde_json::to_string(&world.to_save()).unwrap(),
            serde_json::to_string(&loaded.to_save()).unwrap()
        );
    }

    /// The first group appears; further groups are switched off so only its walk is watched.
    /// Returns each arrival's destination and the tile it stood on when its `Arriving` ended (it
    /// wanders about its new home afterwards, so the end of the run is not where the walk ended).
    fn first_group(churn: bool) -> (BTreeMap<super::Id, Pos>, BTreeMap<super::Id, Pos>) {
        let mut world = World::generate_with_arrivals(super::DEFAULT_SEED, Dims::DEFAULT, 5);
        step_to(&mut world, super::ARRIVAL_PERIOD);
        world.ecs.resource_mut::<super::Arrivals>().0 = false;
        let targets = arrival_targets(&mut world);
        assert!(targets.len() >= 5, "the group is {} dwarves", targets.len());
        let start = world.tick();
        let far = Pos {
            x: 127,
            y: 127,
            z: world.dims().z as i32 - 1,
        };
        let mut ended = BTreeMap::new();
        while ended.len() < targets.len() && world.tick() < start + 4_000 {
            let walking = arrival_targets(&mut world);
            for id in targets.keys().filter(|id| !walking.contains_key(id)) {
                let pos = world.dwarves().into_iter().find(|d| d.0 == *id).unwrap().1;
                ended.entry(*id).or_insert(pos);
            }
            if churn && world.tick().is_multiple_of(8) {
                let tile = if world.tile(far) == Some(Tile::Solid(Material::Stone)) {
                    Tile::Solid(Material::Soil)
                } else {
                    Tile::Solid(Material::Stone)
                };
                assert!(world.set_tile(far, tile));
            }
            world.step();
        }
        (targets, ended)
    }

    fn assert_walks_ended_near_targets(
        targets: &BTreeMap<super::Id, Pos>,
        ended: &BTreeMap<super::Id, Pos>,
    ) {
        assert_eq!(ended.len(), targets.len(), "an arrival is still walking");
        for (id, to) in targets {
            assert!(
                super::near_arrival_target(*to, ended[id]),
                "arrival {id:?} ended at {:?}, not within WANDER_RADIUS of {to:?}",
                ended[id]
            );
        }
    }

    // 13.8 AC 3 (i): with no work to take them, every arrival walks in from the edge.
    #[test]
    fn every_arrival_ends_its_walk_near_its_destination() {
        let (targets, ended) = first_group(false);
        assert_walks_ended_near_targets(&targets, &ended);
    }

    // 13.8 AC 3 (ii), Found C: a far tile changes every 8 ticks and each change clears every
    // path, so only the `Arriving` re-plan finishes the walk.
    #[test]
    fn every_arrival_ends_its_walk_through_terrain_churn() {
        let (targets, ended) = first_group(true);
        assert_walks_ended_near_targets(&targets, &ended);
    }

    // 13.10 review (Wolf, D1 (a)): an arrival hungry on its way in looks for no meal until its
    // walk-in ends, then eats. Before, a meal near the map edge ended the walk-in where he ate.
    // The fixture is the 13.8 first group as it walks in, every arrival at `EAT_AT`.
    #[test]
    fn a_hungry_arrival_walks_in_before_he_eats() {
        let mut world =
            World::generate_with_arrivals(super::DEFAULT_SEED, Dims::DEFAULT, 5).with_hunger();
        step_to(&mut world, super::ARRIVAL_PERIOD);
        world.ecs.resource_mut::<super::Arrivals>().0 = false;
        let targets = arrival_targets(&mut world);
        assert!(targets.len() >= 5, "the group is {} dwarves", targets.len());
        for (_, hunger) in world
            .ecs
            .query::<(&super::Id, &mut super::Hunger)>()
            .iter_mut(&mut world.ecs)
            .filter(|(id, _)| targets.contains_key(id))
        {
            hunger.into_inner().0 = super::EAT_AT;
        }
        let start = world.tick();
        let mut ended = BTreeMap::new();
        let mut fed = BTreeSet::new();
        while fed.len() < targets.len() && world.tick() < start + 6_000 {
            let walking = arrival_targets(&mut world);
            for id in targets.keys().filter(|id| !walking.contains_key(id)) {
                let pos = world.dwarves().into_iter().find(|d| d.0 == *id).unwrap().1;
                ended.entry(*id).or_insert(pos);
            }
            for (id, hunger) in world.hunger() {
                if targets.contains_key(&id) && hunger < super::EAT_AT {
                    fed.insert(id);
                }
            }
            world.step();
        }
        assert_walks_ended_near_targets(&targets, &ended);
        assert_eq!(fed.len(), targets.len(), "an arrival never ate once in");
    }

    // 13.8 AC 3 (iii): the embark crew cannot dig, so the dig near the camp is taken by an
    // arriving miner on its way in, which has then joined the work and holds no `Arriving`.
    #[test]
    fn an_arriving_miner_claims_a_dig_and_digs_it() {
        let mut world = World::generate_with_arrivals(super::DEFAULT_SEED, Dims::DEFAULT, 5);
        for id in 0..5 {
            set_profession(&mut world, id, super::Profession::Hauler);
        }
        let camp = world.camp_origin();
        // A walkable cell with walkable ground on all four sides, made solid: a block in open
        // ground that a miner can dig from any side.
        let target = (2..10)
            .map(|d| Pos {
                x: camp.x + d,
                y: camp.y + 2,
                ..camp
            })
            .find(|cell| {
                let terrain = world.ecs.resource::<Terrain>();
                terrain.is_standable(*cell)
                    && super::side_neighbours(*cell)
                        .iter()
                        .all(|side| terrain.is_standable(*side))
            })
            .expect("open ground east of the camp");
        assert!(world.set_tile(target, Tile::Solid(Material::Stone)));
        world.apply_command(SimCommand::Designate {
            kind: DesignationKind::Dig,
            rect: super::Rect {
                min: target,
                max: target,
            },
        });
        step_to(&mut world, super::ARRIVAL_PERIOD - 1);
        assert_eq!(
            world.tile(target),
            Some(Tile::Solid(Material::Stone)),
            "nobody can dig yet"
        );
        world.step();
        let group = arrival_targets(&mut world);
        assert!(group.len() >= 5, "the group has arrived");
        world.ecs.resource_mut::<super::Arrivals>().0 = false;
        let mut claimants = BTreeSet::new();
        let end = super::ARRIVAL_PERIOD + 4_000;
        while world.tile(target) != Some(Tile::Empty) && world.tick() < end {
            world.step();
            claimants.extend(
                world
                    .claims()
                    .into_iter()
                    .filter(|(_, job)| job.is_some())
                    .map(|(id, _)| id),
            );
        }
        assert_eq!(
            world.tile(target),
            Some(Tile::Empty),
            "the dig was never done"
        );
        assert!(!claimants.is_empty());
        let still_walking = arrival_targets(&mut world);
        for id in &claimants {
            assert!(group.contains_key(id), "an embark hauler dug: {id:?}");
            assert!(
                !still_walking.contains_key(id),
                "{id:?} took a job and kept Arriving"
            );
        }
    }

    // 13.8 AC 3: an arrival with no way to its destination ends its walk where it stands, with
    // that spot as its home, and does not walk forever. Two kinds: no walkable goal at all, and a
    // sealed pocket of goals.
    #[test]
    fn an_arrival_with_no_way_to_the_camp_ends_its_walk_where_it_stands() {
        let mut world = World::generate(super::DEFAULT_SEED, Dims::DEFAULT);
        let camp = world.camp_origin();
        let sealed = Pos { x: 40, y: 40, z: 2 };
        assert!(world.set_tile(sealed, Tile::Empty));
        let no_goals = Pos {
            x: 40,
            y: 40,
            z: world.dims().z as i32 - 2,
        };
        let mut spawned = Vec::new();
        for (i, to) in [sealed, no_goals].into_iter().enumerate() {
            let at = Pos {
                x: camp.x + 2 + i as i32,
                y: camp.y + 3,
                ..camp
            };
            assert!(world.ecs.resource::<Terrain>().is_standable(at));
            let identity = super::Identity {
                name: super::DwarfName::ALL[i],
                epithet: super::Epithet::Ironhand,
                colour: super::DwarfColour::Red,
            };
            let entity =
                super::spawn_dwarf(&mut world.ecs, at, camp, identity, super::Profession::Miner);
            world
                .ecs
                .entity_mut(entity)
                .insert(super::Arriving { to, waited: 0 });
            let id = *world.ecs.get::<super::Id>(entity).unwrap();
            spawned.push((id, at));
        }
        assert_eq!(world.arriving_count(), 2);
        let mut ended = BTreeMap::new();
        for _ in 0..30 {
            let walking = arrival_targets(&mut world);
            for (id, _) in &spawned {
                if !walking.contains_key(id) {
                    let pos = world.dwarves().into_iter().find(|d| d.0 == *id).unwrap().1;
                    ended
                        .entry(*id)
                        .or_insert((pos, dwarf_home(&mut world, *id)));
                }
            }
            world.step();
        }
        assert_eq!(ended.len(), 2, "a walk with no way in went on");
        for (id, at) in spawned {
            assert_eq!(ended[&id], (at, at), "{id:?} did not end where it stood");
        }
    }
}
