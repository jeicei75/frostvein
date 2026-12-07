#![forbid(unsafe_code)]

//! Protocol v0 wire types: [`Snapshot`], [`Delta`], and [`Command`].

use serde::{Deserialize, Serialize};

/// The port every binary defaults to: `simd` binds it, `tui` and `gui` connect to it.
///
/// Changed 7373 -> 7451 on 2026-09-07 (Wolf) so the default matches the port actually used here.
/// 7451 was already the habitual one in practice — `scripts/task6-designate.py` defaults to it and
/// the gui tests use it throughout — so the constant was the odd one out, and a default nobody
/// uses is a default that sends a fresh session to the wrong socket.
pub const DEFAULT_PORT: u16 = 7451;

/// Wire message discriminator. `Delta` joins in Story 2.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageType {
    Snapshot,
    Delta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tile {
    Empty,
    Solid(Material),
    Ramp(Material),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    Dwarf,
    Torch,
    Campfire,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LightKind {
    Torch,
    Campfire,
    Lantern,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DwarfColour {
    Red,
    Gold,
    Green,
    Blue,
    Purple,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub name: DwarfName,
    pub epithet: Epithet,
    pub colour: DwarfColour,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profession {
    Miner,
    Hauler,
    Woodcutter,
}

/// The job a dwarf holds, in `walk` and `work` alike. Haul carries no target: the sim's haul
/// target is the stone's position at creation and goes stale at pick-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DwarfJob {
    Dig {
        target: [i32; 3],
    },
    Channel {
        target: [i32; 3],
    },
    Cut {
        target: [i32; 3],
    },
    Forage {
        target: [i32; 3],
    },
    Haul,
    /// 13.10: a meal: `target` is the berries item's cell or the bush's cell.
    Eat {
        target: [i32; 3],
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Idle,
    Walk,
    Work,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speed {
    Paused,
    Normal,
    Fast,
    /// Twice `Fast` (Wolf, 11.3 sitting: a day at `Fast` takes 8 minutes).
    Fast2x,
    /// Four times `Fast`: a day in about 2 minutes.
    Fast4x,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignationKind {
    Dig,
    Channel,
    Cut,
    Forage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub min: [i32; 3],
    pub max: [i32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Refusal {
    PlaceStockpile {
        rect: Rect,
    },
    /// The only cause is an unknown dwarf id.
    SetProfession {
        dwarf: u32,
    },
    /// A dig, channel, cut or forage rect that marked nothing.
    Designate {
        kind: DesignationKind,
        rect: Rect,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    SetSpeed {
        speed: Speed,
        /// The tick to apply `speed` at, or `None` to apply it as soon as the daemon reads it.
        ///
        /// A bare `SetSpeed` lands wherever the round trip puts it, and that is latency-bound:
        /// measured on an idle devpod a `--static-world` pause landed at tick 39-40, under CPU
        /// load at tick 80, and against a daemon given a 15 s head start at tick 225. Two captures
        /// meant to differ only by an effect therefore froze two DIFFERENT worlds -- different
        /// dwarf positions, different lantern placement -- and the difference was read as an
        /// instrument noise floor (issue #111). Naming the tick makes the freeze point a decision
        /// instead of a race outcome.
        ///
        /// The daemon cannot rewind, so a tick already past applies immediately and says so on
        /// stderr rather than freezing somewhere else in silence.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_tick: Option<u64>,
    },
    Save,
    Load,
    Quit,
    Designate {
        kind: DesignationKind,
        rect: Rect,
    },
    CancelDesignation {
        rect: Rect,
    },
    /// One player drag. A drag over uneven ground is several rects, and the daemon refuses it only
    /// when none of them holds a valid cell; one rect per command refused the lone campfire cell
    /// of a drag that zoned everything around it.
    PlaceStockpile {
        rects: Vec<Rect>,
    },
    RemoveStockpile {
        rect: Rect,
    },
    SetProfession {
        dwarf: u32,
        profession: Profession,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dims {
    pub x: u32,
    pub y: u32,
    pub z: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entity {
    pub id: u32,
    pub kind: EntityKind,
    pub pos: [i32; 3],
    pub state: JobState,
    pub light: Option<LightKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<Identity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profession: Option<Profession>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<DwarfJob>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carrying: Option<u32>,
    /// 13.10: a dwarf's need, read by the sim: hungry from `EAT_AT`, miserable from `MISERABLE_AT`.
    /// Every dwarf carries `Some` on a hunger-on world; a hunger-off world's dwarves, a torch and the
    /// campfire carry neither.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hungry: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub miserable: Option<bool>,
    /// 13.11: what a dwarf with no job is doing, when it is not wandering. `None` for a wanderer,
    /// a job holder, a torch and the campfire. A gatherer walking to the fire reads `state: walk`,
    /// one standing by it `state: idle`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle: Option<IdleKind>,
}

/// 13.11 (FR66): an idle dwarf's activity on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdleKind {
    /// Walking to the campfire, or standing by it.
    Gather,
    /// Napping where it stands.
    Nap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileChange {
    pub pos: [i32; 3],
    pub tile: Tile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Designation {
    pub pos: [i32; 3],
    pub kind: DesignationKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Zone {
    pub pos: [i32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: u32,
    pub pos: [i32; 3],
    pub kind: ItemKind,
    /// How many the item stands for: 1 for everything but a forager's load of berries.
    pub count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Stone,
    Wood,
    Tetrahedrite,
    Bloodstone,
    Berries,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlantState {
    Ripe,
    Growing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plant {
    pub pos: [i32; 3],
    pub state: PlantState,
}

/// `state: None` means the plant is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlantChange {
    pub pos: [i32; 3],
    pub state: Option<PlantState>,
}

/// One step of the goal chain (12.12). All four are sent on every message, in chain order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goal {
    pub kind: ItemKind,
    pub target: u32,
    pub progress: u32,
    pub completed: bool,
}

/// Full world state, sent on connect (AD-3). Field order is wire order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    #[serde(rename = "type")]
    pub msg_type: MessageType,
    pub dims: Dims,
    /// Flat row-major: index = x + y*dims.x + z*dims.x*dims.y
    pub tiles: Vec<Tile>,
    pub entities: Vec<Entity>,
    pub designations: Vec<Designation>,
    pub zones: Vec<Zone>,
    pub plants: Vec<Plant>,
    pub items: Vec<Item>,
    pub speed: Speed,
    pub tick: u64,
    pub goals: Vec<Goal>,
}

/// One per loop iteration (AD-8). `tiles` is the dirty set; everything else is a
/// full authoritative resend — absence is deletion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Delta {
    #[serde(rename = "type")]
    pub msg_type: MessageType,
    pub tick: u64,
    pub tiles: Vec<TileChange>,
    pub entities: Vec<Entity>,
    pub designations: Vec<Designation>,
    pub zones: Vec<Zone>,
    /// Only the plants that changed since the last delta, like `tiles`.
    pub plants: Vec<PlantChange>,
    pub items: Vec<Item>,
    pub speed: Speed,
    pub goals: Vec<Goal>,
    /// NOTE: every attached client sees every refusal in the broadcast delta.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refusals: Vec<Refusal>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wire format as an external client sees it, written out by hand.
    ///
    /// This is the point of the test: encoding and decoding with our own types
    /// agrees with itself even if every name changes together, so a symmetric
    /// rename (dropping `rename = "type"`, or `snake_case`) would pass a
    /// round-trip test while breaking every client. A literal cannot.
    const WIRE: &str = r#"{
        "type": "snapshot",
        "dims": {"x": 2, "y": 1, "z": 1},
        "tiles": ["empty", {"solid": "stone"}],
        "entities": [{"id": 7, "kind": "dwarf", "pos": [4, 5, 6], "state": "idle", "light": null}],
        "designations": [{"pos": [1, 2, 3], "kind": "dig"}],
        "zones": [{"pos": [1, 2, 4]}],
        "plants": [{"pos": [1, 2, 5], "state": "ripe"}, {"pos": [3, 2, 5], "state": "growing"}],
        "items": [{"id": 12, "pos": [1, 2, 3], "kind": "stone", "count": 1}],
        "speed": "normal",
        "tick": 9,
        "goals": [{"kind": "wood", "target": 10, "progress": 12, "completed": true}, {"kind": "tetrahedrite", "target": 10, "progress": 3, "completed": false}, {"kind": "bloodstone", "target": 1, "progress": 0, "completed": false}]
    }"#;

    const DELTA_WIRE: &str = r#"{
        "type": "delta",
        "tick": 10,
        "tiles": [{"pos": [1, 2, 3], "tile": {"solid": "ice"}}],
        "entities": [{"id": 7, "kind": "dwarf", "pos": [4, 5, 6], "state": "walk", "light": null}],
        "designations": [{"pos": [1, 2, 3], "kind": "dig"}],
        "zones": [{"pos": [1, 2, 4]}],
        "plants": [{"pos": [1, 2, 5], "state": "growing"}, {"pos": [3, 2, 5], "state": null}, {"pos": [4, 2, 5], "state": "ripe"}],
        "items": [{"id": 12, "pos": [1, 2, 3], "kind": "stone", "count": 1}],
        "speed": "fast",
        "goals": [{"kind": "wood", "target": 10, "progress": 12, "completed": true}, {"kind": "tetrahedrite", "target": 10, "progress": 3, "completed": false}, {"kind": "bloodstone", "target": 1, "progress": 0, "completed": false}]
    }"#;

    #[test]
    fn refusal_wire_is_literal_and_empty_delta_wire_is_unchanged() {
        let literal = r#"{"command":"place_stockpile","rect":{"min":[64,64,8],"max":[64,64,8]}}"#;
        let refusal: Refusal = serde_json::from_str(literal).unwrap();
        assert_eq!(
            refusal,
            Refusal::PlaceStockpile {
                rect: Rect {
                    min: [64, 64, 8],
                    max: [64, 64, 8]
                }
            }
        );
        assert_eq!(serde_json::to_string(&refusal).unwrap(), literal);
        let designate =
            r#"{"command":"designate","kind":"cut","rect":{"min":[73,59,12],"max":[73,59,12]}}"#;
        let refusal_cut: Refusal = serde_json::from_str(designate).unwrap();
        assert_eq!(
            refusal_cut,
            Refusal::Designate {
                kind: DesignationKind::Cut,
                rect: Rect {
                    min: [73, 59, 12],
                    max: [73, 59, 12]
                }
            }
        );
        assert_eq!(serde_json::to_string(&refusal_cut).unwrap(), designate);
        let forage_literal =
            r#"{"command":"designate","kind":"forage","rect":{"min":[64,64,8],"max":[66,66,8]}}"#;
        let forage_refusal: Refusal = serde_json::from_str(forage_literal).unwrap();
        assert_eq!(
            forage_refusal,
            Refusal::Designate {
                kind: DesignationKind::Forage,
                rect: Rect {
                    min: [64, 64, 8],
                    max: [66, 66, 8]
                }
            }
        );
        assert_eq!(
            serde_json::to_string(&forage_refusal).unwrap(),
            forage_literal
        );
        let mut plain: Delta = serde_json::from_str(DELTA_WIRE).unwrap();
        assert!(plain.refusals.is_empty());
        let plain_value: serde_json::Value = serde_json::from_str(DELTA_WIRE).unwrap();
        assert_eq!(serde_json::to_value(&plain).unwrap(), plain_value);
        assert_eq!(
            serde_json::to_string(&plain).unwrap(),
            r#"{"type":"delta","tick":10,"tiles":[{"pos":[1,2,3],"tile":{"solid":"ice"}}],"entities":[{"id":7,"kind":"dwarf","pos":[4,5,6],"state":"walk","light":null}],"designations":[{"pos":[1,2,3],"kind":"dig"}],"zones":[{"pos":[1,2,4]}],"plants":[{"pos":[1,2,5],"state":"growing"},{"pos":[3,2,5],"state":null},{"pos":[4,2,5],"state":"ripe"}],"items":[{"id":12,"pos":[1,2,3],"kind":"stone","count":1}],"speed":"fast","goals":[{"kind":"wood","target":10,"progress":12,"completed":true},{"kind":"tetrahedrite","target":10,"progress":3,"completed":false},{"kind":"bloodstone","target":1,"progress":0,"completed":false}]}"#
        );
        plain.refusals.push(refusal);
        let encoded = serde_json::to_string(&plain).unwrap();
        assert!(encoded.contains(&format!(r#""refusals":[{literal}]"#)));
        assert!(
            encoded.find(r#""goals""#) < encoded.find(r#""refusals""#),
            "goals sit after speed and before refusals"
        );
        assert_eq!(serde_json::from_str::<Delta>(&encoded).unwrap(), plain);
    }

    #[test]
    fn a_goal_is_literal_on_the_wire() {
        let literal = r#"{"kind":"tetrahedrite","target":10,"progress":3,"completed":false}"#;
        let goal: Goal = serde_json::from_str(literal).unwrap();
        assert_eq!(
            goal,
            Goal {
                kind: ItemKind::Tetrahedrite,
                target: 10,
                progress: 3,
                completed: false
            }
        );
        assert_eq!(serde_json::to_string(&goal).unwrap(), literal);
    }

    const COMMAND_WIRE: &str = r#"{"type":"set_speed","speed":"paused"}"#;

    fn decoded() -> Snapshot {
        serde_json::from_str(WIRE).expect("the documented wire format must decode")
    }

    #[test]
    fn an_identified_dwarf_round_trips_and_other_entities_stay_byte_identical() {
        let wire = r#"{"id":7,"kind":"dwarf","pos":[4,5,6],"state":"idle","light":null,"identity":{"name":"durin","epithet":"ironhand","colour":"red"},"profession":"miner"}"#;
        let entity: Entity = serde_json::from_str(wire).unwrap();
        assert_eq!(entity.profession, Some(Profession::Miner));
        assert_eq!(
            entity.identity,
            Some(Identity {
                name: DwarfName::Durin,
                epithet: Epithet::Ironhand,
                colour: DwarfColour::Red,
            })
        );
        assert_eq!(serde_json::to_string(&entity).unwrap(), wire);
        let bare = Entity {
            identity: None,
            profession: None,
            ..entity
        };
        assert_eq!(
            serde_json::to_string(&bare).unwrap(),
            r#"{"id":7,"kind":"dwarf","pos":[4,5,6],"state":"idle","light":null}"#
        );
    }

    /// 13.10: a dwarf's needs are named `hungry` and `miserable` on the wire.
    #[test]
    fn a_dwarfs_needs_are_literal_on_the_wire() {
        let wire = r#"{"id":7,"kind":"dwarf","pos":[4,5,6],"state":"idle","light":null,"hungry":true,"miserable":false}"#;
        let entity: Entity = serde_json::from_str(wire).unwrap();
        assert_eq!((entity.hungry, entity.miserable), (Some(true), Some(false)));
        assert_eq!(serde_json::to_string(&entity).unwrap(), wire);
    }

    /// 13.11: an idle dwarf's activity is named `idle`, `gather` or `nap`, on the wire.
    #[test]
    fn a_dwarfs_idle_activity_is_literal_on_the_wire() {
        for (word, kind) in [("nap", IdleKind::Nap), ("gather", IdleKind::Gather)] {
            let wire = format!(
                r#"{{"id":7,"kind":"dwarf","pos":[4,5,6],"state":"idle","light":null,"idle":"{word}"}}"#
            );
            let entity: Entity = serde_json::from_str(&wire).unwrap();
            assert_eq!(entity.idle, Some(kind));
            assert_eq!(serde_json::to_string(&entity).unwrap(), wire);
        }
    }

    #[test]
    fn a_working_dwarf_round_trips_each_job_and_the_stone_he_carries() {
        let head = r#"{"id":7,"kind":"dwarf","pos":[4,5,6],"state":"work","light":null,"identity":{"name":"durin","epithet":"ironhand","colour":"red"},"profession":"miner""#;
        for (tail, job, carrying) in [
            (
                r#","job":{"dig":{"target":[5,5,6]}}}"#,
                Some(DwarfJob::Dig { target: [5, 5, 6] }),
                None,
            ),
            (
                r#","job":{"channel":{"target":[4,5,6]}}}"#,
                Some(DwarfJob::Channel { target: [4, 5, 6] }),
                None,
            ),
            (
                r#","job":"haul","carrying":12}"#,
                Some(DwarfJob::Haul),
                Some(12),
            ),
            (r#","carrying":12}"#, None, Some(12)),
        ] {
            let wire = format!("{head}{tail}");
            let entity: Entity = serde_json::from_str(&wire).unwrap();
            assert_eq!(entity.job, job);
            assert_eq!(entity.carrying, carrying);
            assert_eq!(serde_json::to_string(&entity).unwrap(), wire);
        }
    }

    #[test]
    fn decodes_the_documented_wire_format() {
        let snapshot = decoded();

        assert_eq!(snapshot.msg_type, MessageType::Snapshot);
        assert_eq!(snapshot.dims, Dims { x: 2, y: 1, z: 1 });
        assert_eq!(
            snapshot.tiles,
            vec![Tile::Empty, Tile::Solid(Material::Stone)]
        );
        assert_eq!(
            snapshot.entities,
            vec![Entity {
                id: 7,
                kind: EntityKind::Dwarf,
                pos: [4, 5, 6],
                state: JobState::Idle,
                light: None,
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            }]
        );
        assert_eq!(
            serde_json::to_string(&snapshot.entities[0]).unwrap(),
            r#"{"id":7,"kind":"dwarf","pos":[4,5,6],"state":"idle","light":null}"#
        );
        assert_eq!(
            snapshot.designations,
            vec![Designation {
                pos: [1, 2, 3],
                kind: DesignationKind::Dig,
            }]
        );
        assert_eq!(snapshot.zones, vec![Zone { pos: [1, 2, 4] }]);
        assert_eq!(
            snapshot.plants,
            vec![
                Plant {
                    pos: [1, 2, 5],
                    state: PlantState::Ripe
                },
                Plant {
                    pos: [3, 2, 5],
                    state: PlantState::Growing
                }
            ]
        );
        assert_eq!(
            snapshot.items,
            vec![Item {
                id: 12,
                pos: [1, 2, 3],
                kind: ItemKind::Stone,
                count: 1
            }]
        );
        assert_eq!(
            serde_json::to_string(&snapshot.items[0]).unwrap(),
            r#"{"id":12,"pos":[1,2,3],"kind":"stone","count":1}"#
        );
        assert_eq!(snapshot.speed, Speed::Normal);
        assert_eq!(snapshot.tick, 9);
    }

    #[test]
    fn re_encodes_to_the_documented_wire_format() {
        let expected: serde_json::Value = serde_json::from_str(WIRE).unwrap();

        assert_eq!(serde_json::to_value(decoded()).unwrap(), expected);
    }

    #[test]
    fn decodes_the_documented_delta_wire_format() {
        let delta: Delta =
            serde_json::from_str(DELTA_WIRE).expect("the documented delta wire format must decode");

        assert_eq!(delta.msg_type, MessageType::Delta);
        assert_eq!(delta.tick, 10);
        assert_eq!(
            delta.tiles,
            vec![TileChange {
                pos: [1, 2, 3],
                tile: Tile::Solid(Material::Ice),
            }]
        );
        assert_eq!(
            delta.entities,
            vec![Entity {
                id: 7,
                kind: EntityKind::Dwarf,
                pos: [4, 5, 6],
                state: JobState::Walk,
                light: None,
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            }]
        );
        assert_eq!(
            delta.designations,
            vec![Designation {
                pos: [1, 2, 3],
                kind: DesignationKind::Dig,
            }]
        );
        assert_eq!(delta.zones, vec![Zone { pos: [1, 2, 4] }]);
        assert_eq!(
            delta.plants,
            vec![
                PlantChange {
                    pos: [1, 2, 5],
                    state: Some(PlantState::Growing)
                },
                PlantChange {
                    pos: [3, 2, 5],
                    state: None
                },
                PlantChange {
                    pos: [4, 2, 5],
                    state: Some(PlantState::Ripe)
                }
            ]
        );
        assert_eq!(
            delta.items,
            vec![Item {
                id: 12,
                pos: [1, 2, 3],
                kind: ItemKind::Stone,
                count: 1
            }]
        );
        assert_eq!(delta.speed, Speed::Fast);
    }

    #[test]
    fn decodes_and_reencodes_the_documented_command_wire_format() {
        for (wire, expected) in [
            (
                COMMAND_WIRE,
                Command::SetSpeed {
                    speed: Speed::Paused,
                    at_tick: None,
                },
            ),
            (r#"{"type":"save"}"#, Command::Save),
            (r#"{"type":"load"}"#, Command::Load),
            (r#"{"type":"quit"}"#, Command::Quit),
            (
                r#"{"type":"designate","kind":"dig","rect":{"min":[1,2,3],"max":[4,5,3]}}"#,
                Command::Designate {
                    kind: DesignationKind::Dig,
                    rect: Rect {
                        min: [1, 2, 3],
                        max: [4, 5, 3],
                    },
                },
            ),
            (
                r#"{"type":"designate","kind":"cut","rect":{"min":[73,59,12],"max":[73,59,12]}}"#,
                Command::Designate {
                    kind: DesignationKind::Cut,
                    rect: Rect {
                        min: [73, 59, 12],
                        max: [73, 59, 12],
                    },
                },
            ),
            (
                r#"{"type":"cancel_designation","rect":{"min":[1,2,3],"max":[4,5,3]}}"#,
                Command::CancelDesignation {
                    rect: Rect {
                        min: [1, 2, 3],
                        max: [4, 5, 3],
                    },
                },
            ),
            (
                r#"{"type":"place_stockpile","rects":[{"min":[1,2,3],"max":[4,5,3]}]}"#,
                Command::PlaceStockpile {
                    rects: vec![Rect {
                        min: [1, 2, 3],
                        max: [4, 5, 3],
                    }],
                },
            ),
            (
                r#"{"type":"designate","kind":"forage","rect":{"min":[1,2,3],"max":[4,5,3]}}"#,
                Command::Designate {
                    kind: DesignationKind::Forage,
                    rect: Rect {
                        min: [1, 2, 3],
                        max: [4, 5, 3],
                    },
                },
            ),
        ] {
            let command: Command =
                serde_json::from_str(wire).expect("the documented command wire format must decode");
            assert_eq!(command, expected);
            assert_eq!(
                serde_json::to_value(command).unwrap(),
                serde_json::from_str::<serde_json::Value>(wire).unwrap()
            );
        }
        assert!(
            serde_json::from_str::<Command>(r#"{"type":"set_rate","speed":"paused"}"#).is_err()
        );
        assert!(serde_json::from_str::<Command>(r#"{"type":"store"}"#).is_err());
        assert!(
            serde_json::from_str::<Command>(
                r#"{"type":"designate","kind":"mine","rect":{"min":[0,0,0],"max":[0,0,0]}}"#
            )
            .is_err()
        );
    }

    #[test]
    fn every_material_and_tile_variant_has_a_pinned_wire_name() {
        for (value, wire) in [
            (Material::Stone, "\"stone\""),
            (Material::Soil, "\"soil\""),
            (Material::Ice, "\"ice\""),
            (Material::Snow, "\"snow\""),
            (Material::TreeTrunk, "\"tree_trunk\""),
            (Material::TreeFoliage, "\"tree_foliage\""),
            (Material::Tetrahedrite, "\"tetrahedrite\""),
            (Material::Bloodstone, "\"bloodstone\""),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), wire);
        }
        for (value, wire) in [
            (Tile::Empty, "\"empty\""),
            (Tile::Solid(Material::Ice), "{\"solid\":\"ice\"}"),
            (Tile::Ramp(Material::Snow), "{\"ramp\":\"snow\"}"),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), wire);
        }
        for (value, wire) in [
            (Speed::Paused, "\"paused\""),
            (Speed::Normal, "\"normal\""),
            (Speed::Fast, "\"fast\""),
            (Speed::Fast2x, "\"fast2x\""),
            (Speed::Fast4x, "\"fast4x\""),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), wire);
        }
        for (value, wire) in [
            (JobState::Idle, "\"idle\""),
            (JobState::Walk, "\"walk\""),
            (JobState::Work, "\"work\""),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), wire);
        }
        for (value, wire) in [
            (EntityKind::Dwarf, "\"dwarf\""),
            (EntityKind::Torch, "\"torch\""),
            (EntityKind::Campfire, "\"campfire\""),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), wire);
        }
        for (value, wire) in [
            (LightKind::Torch, "\"torch\""),
            (LightKind::Campfire, "\"campfire\""),
            (LightKind::Lantern, "\"lantern\""),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), wire);
        }
        for (value, wire) in [
            (Profession::Miner, "\"miner\""),
            (Profession::Hauler, "\"hauler\""),
            (Profession::Woodcutter, "\"woodcutter\""),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), wire);
        }
        for (value, wire) in [
            (
                DwarfJob::Dig { target: [1, -2, 3] },
                r#"{"dig":{"target":[1,-2,3]}}"#,
            ),
            (
                DwarfJob::Channel { target: [4, 5, 6] },
                r#"{"channel":{"target":[4,5,6]}}"#,
            ),
            (
                DwarfJob::Cut {
                    target: [73, 59, 12],
                },
                r#"{"cut":{"target":[73,59,12]}}"#,
            ),
            (
                DwarfJob::Forage { target: [7, 8, 9] },
                r#"{"forage":{"target":[7,8,9]}}"#,
            ),
            (DwarfJob::Haul, "\"haul\""),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), wire);
            assert_eq!(serde_json::from_str::<DwarfJob>(wire).unwrap(), value);
        }
        for (value, wire) in [
            (DwarfName::Durin, "\"durin\""),
            (DwarfName::Dvalin, "\"dvalin\""),
            (DwarfName::Nori, "\"nori\""),
            (DwarfName::Ori, "\"ori\""),
            (DwarfName::Dori, "\"dori\""),
            (DwarfName::Bifur, "\"bifur\""),
            (DwarfName::Bofur, "\"bofur\""),
            (DwarfName::Gloin, "\"gloin\""),
            (DwarfName::Nain, "\"nain\""),
            (DwarfName::Thrain, "\"thrain\""),
            (DwarfName::Frar, "\"frar\""),
            (DwarfName::Loni, "\"loni\""),
            (DwarfName::Regin, "\"regin\""),
            (DwarfName::Alf, "\"alf\""),
            (DwarfName::Fjalar, "\"fjalar\""),
            (DwarfName::Frosti, "\"frosti\""),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), wire);
        }
        for (value, wire) in [
            (DwarfColour::Red, "\"red\""),
            (DwarfColour::Gold, "\"gold\""),
            (DwarfColour::Green, "\"green\""),
            (DwarfColour::Blue, "\"blue\""),
            (DwarfColour::Purple, "\"purple\""),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), wire);
        }
        for (value, wire) in [
            (DesignationKind::Dig, "\"dig\""),
            (DesignationKind::Channel, "\"channel\""),
            (DesignationKind::Cut, "\"cut\""),
            (DesignationKind::Forage, "\"forage\""),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), wire);
        }
        for (value, wire) in [
            (PlantState::Ripe, "\"ripe\""),
            (PlantState::Growing, "\"growing\""),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), wire);
        }
        for (value, wire) in [
            (
                PlantChange {
                    pos: [1, 2, 3],
                    state: None,
                },
                r#"{"pos":[1,2,3],"state":null}"#,
            ),
            (
                PlantChange {
                    pos: [1, 2, 3],
                    state: Some(PlantState::Ripe),
                },
                r#"{"pos":[1,2,3],"state":"ripe"}"#,
            ),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), wire);
            assert_eq!(serde_json::from_str::<PlantChange>(wire).unwrap(), value);
        }
        for (item_wire, item) in [
            (
                r#"{"id":12,"pos":[1,2,3],"kind":"stone","count":1}"#,
                Item {
                    id: 12,
                    pos: [1, 2, 3],
                    kind: ItemKind::Stone,
                    count: 1,
                },
            ),
            (
                r#"{"id":13,"pos":[73,59,12],"kind":"wood","count":1}"#,
                Item {
                    id: 13,
                    pos: [73, 59, 12],
                    kind: ItemKind::Wood,
                    count: 1,
                },
            ),
            (
                r#"{"id":14,"pos":[62,77,12],"kind":"tetrahedrite","count":1}"#,
                Item {
                    id: 14,
                    pos: [62, 77, 12],
                    kind: ItemKind::Tetrahedrite,
                    count: 1,
                },
            ),
            (
                r#"{"id":15,"pos":[1,2,3],"kind":"bloodstone","count":1}"#,
                Item {
                    id: 15,
                    pos: [1, 2, 3],
                    kind: ItemKind::Bloodstone,
                    count: 1,
                },
            ),
            (
                r#"{"id":16,"pos":[1,2,3],"kind":"berries","count":3}"#,
                Item {
                    id: 16,
                    pos: [1, 2, 3],
                    kind: ItemKind::Berries,
                    count: 3,
                },
            ),
        ] {
            assert_eq!(serde_json::from_str::<Item>(item_wire).unwrap(), item);
            assert_eq!(serde_json::to_string(&item).unwrap(), item_wire);
        }
        assert_eq!(
            serde_json::to_value(Command::SetSpeed {
                speed: Speed::Paused,
                at_tick: None
            })
            .unwrap()["type"],
            "set_speed"
        );
        for (value, wire) in [
            (Command::Save, "save"),
            (Command::Load, "load"),
            (Command::Quit, "quit"),
        ] {
            assert_eq!(serde_json::to_value(value).unwrap()["type"], wire);
        }
        for (value, wire) in [
            (
                Command::Designate {
                    kind: DesignationKind::Dig,
                    rect: Rect {
                        min: [0, 0, 0],
                        max: [0, 0, 0],
                    },
                },
                "designate",
            ),
            (
                Command::CancelDesignation {
                    rect: Rect {
                        min: [0, 0, 0],
                        max: [0, 0, 0],
                    },
                },
                "cancel_designation",
            ),
            (
                Command::PlaceStockpile {
                    rects: vec![Rect {
                        min: [0, 0, 0],
                        max: [0, 0, 0],
                    }],
                },
                "place_stockpile",
            ),
            (
                Command::RemoveStockpile {
                    rect: Rect {
                        min: [0, 0, 0],
                        max: [0, 0, 0],
                    },
                },
                "remove_stockpile",
            ),
        ] {
            assert_eq!(serde_json::to_value(value).unwrap()["type"], wire);
        }
    }

    #[test]
    fn set_profession_command_wire_is_literal() {
        let literal = r#"{"type":"set_profession","dwarf":2,"profession":"hauler"}"#;
        let command: Command = serde_json::from_str(literal).unwrap();
        assert_eq!(
            command,
            Command::SetProfession {
                dwarf: 2,
                profession: Profession::Hauler
            }
        );
        assert_eq!(serde_json::to_string(&command).unwrap(), literal);
    }

    #[test]
    fn set_profession_refusal_wire_is_literal() {
        let literal = r#"{"command":"set_profession","dwarf":999}"#;
        let refusal: Refusal = serde_json::from_str(literal).unwrap();
        assert_eq!(refusal, Refusal::SetProfession { dwarf: 999 });
        assert_eq!(serde_json::to_string(&refusal).unwrap(), literal);
    }
}
