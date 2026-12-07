pub fn snapshot(world: &sim_core::World, speed: protocol::Speed) -> protocol::Snapshot {
    let dims = world.dims();
    // The wire contract tells clients to index tiles as x + y*dims.x + z*dims.x*dims.y
    // (protocol::Snapshot::tiles). If the two accessors ever disagree that formula
    // reads out of bounds in the client, so tie them together here.
    debug_assert_eq!(
        world.tiles().len(),
        dims.x as usize * dims.y as usize * dims.z as usize,
        "tile count must match the dims the wire advertises"
    );
    protocol::Snapshot {
        msg_type: protocol::MessageType::Snapshot,
        dims: protocol::Dims {
            x: dims.x,
            y: dims.y,
            z: dims.z,
        },
        tiles: world.tiles().iter().copied().map(tile).collect(),
        entities: dwarf_entities(world)
            .chain(world.emitters().into_iter().map(emitter_entity))
            .collect(),
        designations: world
            .designations()
            .into_iter()
            .map(|(pos, kind)| protocol::Designation {
                pos: pos_out(pos),
                kind: designation_kind_out(kind),
            })
            .collect(),
        zones: world
            .zones()
            .into_iter()
            .map(|pos| protocol::Zone { pos: pos_out(pos) })
            .collect(),
        plants: world
            .plants()
            .into_iter()
            .map(|(pos, ripe)| protocol::Plant {
                pos: pos_out(pos),
                state: plant_state_out(ripe),
            })
            .collect(),
        items: items_out(world),
        speed,
        tick: world.tick(),
        goals: goals_out(world),
    }
}

/// NOTE: destructive and NOT idempotent — it drains the dirty set as a side effect of
/// encoding. Calling it twice for the same tick silently yields an empty `tiles` the
/// second time and loses those changes for good. Safe today because the tick loop
/// encodes once and shares the resulting `Arc<String>`; Story 2.2 is the first to have
/// a real producer of dirty tiles, so keep the single-call discipline.
pub fn delta(
    world: &mut sim_core::World,
    speed: protocol::Speed,
    refusals: Vec<protocol::Refusal>,
) -> protocol::Delta {
    protocol::Delta {
        msg_type: protocol::MessageType::Delta,
        tick: world.tick(),
        tiles: world
            .drain_dirty()
            .into_iter()
            .map(|(pos, tile_value)| protocol::TileChange {
                pos: [pos.x, pos.y, pos.z],
                tile: tile(tile_value),
            })
            .collect(),
        entities: dwarf_entities(world)
            .chain(world.emitters().into_iter().map(emitter_entity))
            .collect(),
        // NOTE: AD-8 full-resends every mark in every delta, but sim-core bounds the
        // authoritative set at MAX_DESIGNATIONS, so amplification is finite.
        designations: world
            .designations()
            .into_iter()
            .map(|(pos, kind)| protocol::Designation {
                pos: pos_out(pos),
                kind: designation_kind_out(kind),
            })
            .collect(),
        zones: world
            .zones()
            .into_iter()
            .map(|pos| protocol::Zone { pos: pos_out(pos) })
            .collect(),
        plants: world
            .drain_plant_changes()
            .into_iter()
            .map(|(pos, ripe)| protocol::PlantChange {
                pos: pos_out(pos),
                state: ripe.map(plant_state_out),
            })
            .collect(),
        items: items_out(world),
        speed,
        goals: goals_out(world),
        refusals,
    }
}

fn plant_state_out(ripe: bool) -> protocol::PlantState {
    if ripe {
        protocol::PlantState::Ripe
    } else {
        protocol::PlantState::Growing
    }
}

fn goals_out(world: &sim_core::World) -> Vec<protocol::Goal> {
    world
        .goals()
        .into_iter()
        .map(|goal| protocol::Goal {
            kind: item_kind_out(goal.kind),
            target: goal.target,
            progress: goal.progress,
            completed: goal.completed,
        })
        .collect()
}

fn items_out(world: &sim_core::World) -> Vec<protocol::Item> {
    join_items(world.items(), world.item_kinds(), world.item_counts())
}

/// Joined by id, not by position: `items()` drops an item with no `Pos`, `item_kinds()` keeps it,
/// so a zip would hand every later item its neighbour's kind. Both read `Item` + `Id`, so every
/// id in `items` has a kind and a count.
fn join_items(
    items: Vec<(sim_core::Id, sim_core::Pos)>,
    kinds: Vec<(sim_core::Id, sim_core::ItemKind)>,
    counts: Vec<(sim_core::Id, u32)>,
) -> Vec<protocol::Item> {
    let kinds: std::collections::BTreeMap<_, _> = kinds.into_iter().collect();
    let counts: std::collections::BTreeMap<_, _> = counts.into_iter().collect();
    items
        .into_iter()
        .map(|(id, pos)| protocol::Item {
            id: id.0,
            pos: pos_out(pos),
            kind: item_kind_out(kinds[&id]),
            count: counts[&id],
        })
        .collect()
}

fn item_kind_out(kind: sim_core::ItemKind) -> protocol::ItemKind {
    match kind {
        sim_core::ItemKind::Stone => protocol::ItemKind::Stone,
        sim_core::ItemKind::Wood => protocol::ItemKind::Wood,
        sim_core::ItemKind::Tetrahedrite => protocol::ItemKind::Tetrahedrite,
        sim_core::ItemKind::Bloodstone => protocol::ItemKind::Bloodstone,
        sim_core::ItemKind::Berries => protocol::ItemKind::Berries,
    }
}

fn tile(tile: sim_core::Tile) -> protocol::Tile {
    match tile {
        sim_core::Tile::Empty => protocol::Tile::Empty,
        sim_core::Tile::Solid(material_value) => protocol::Tile::Solid(material(material_value)),
        sim_core::Tile::Ramp(material_value) => protocol::Tile::Ramp(material(material_value)),
    }
}

fn material(material: sim_core::Material) -> protocol::Material {
    match material {
        sim_core::Material::Stone => protocol::Material::Stone,
        sim_core::Material::Soil => protocol::Material::Soil,
        sim_core::Material::Ice => protocol::Material::Ice,
        sim_core::Material::Snow => protocol::Material::Snow,
        sim_core::Material::TreeTrunk => protocol::Material::TreeTrunk,
        sim_core::Material::TreeFoliage => protocol::Material::TreeFoliage,
        sim_core::Material::Tetrahedrite => protocol::Material::Tetrahedrite,
        sim_core::Material::Bloodstone => protocol::Material::Bloodstone,
    }
}

fn emitter_entity(
    (id, pos, light): (sim_core::Id, sim_core::Pos, sim_core::LightKind),
) -> protocol::Entity {
    protocol::Entity {
        id: id.0,
        kind: entity_kind(light),
        pos: [pos.x, pos.y, pos.z],
        state: protocol::JobState::Idle,
        light: Some(light_kind(light)),
        identity: None,
        profession: None,
        job: None,
        carrying: None,
        hungry: None,
        miserable: None,
        idle: None,
    }
}

fn dwarf_entities(world: &sim_core::World) -> impl Iterator<Item = protocol::Entity> {
    let identities = world.identities();
    let professions = world.professions();
    let claims = world.claims();
    let jobs = world.jobs();
    let carrying = world.carrying();
    let clearing = world.clearing();
    // 13.10 review round 2: a hunger-off world reports no needs, so a client can tell it from a
    // fed crew.
    let (hungry, miserable) = if world.hunger_on() {
        (world.hungry(), world.miserable())
    } else {
        (Vec::new(), Vec::new())
    };
    let idle = world.idle();
    world
        .dwarves()
        .into_iter()
        .map(move |(id, pos, state, light)| protocol::Entity {
            id: id.0,
            kind: protocol::EntityKind::Dwarf,
            pos: [pos.x, pos.y, pos.z],
            state: job_state(state),
            light: Some(light_kind(light)),
            identity: identities
                .iter()
                .find(|(identity_id, _)| *identity_id == id)
                .map(|(_, identity)| protocol::Identity {
                    name: dwarf_name(identity.name),
                    epithet: epithet(identity.epithet),
                    colour: dwarf_colour(identity.colour),
                }),
            profession: professions
                .iter()
                .find(|(profession_id, _)| *profession_id == id)
                .map(|(_, profession)| profession_out(*profession)),
            job: if clearing.iter().any(|(miner, _)| *miner == id) {
                Some(protocol::DwarfJob::Haul)
            } else {
                claims
                    .iter()
                    .find(|(claim_id, _)| *claim_id == id)
                    .and_then(|(_, claim)| *claim)
                    .and_then(|job_id| jobs.iter().find(|job| job.id == job_id))
                    .map(|job| dwarf_job(*job))
            },
            carrying: carrying
                .iter()
                .find(|(carrier_id, _)| *carrier_id == id)
                .and_then(|(_, stone)| *stone),
            // 13.10: both read from the sim's rule (ADR 4): no client holds a threshold.
            hungry: hungry
                .iter()
                .find(|(dwarf, _)| *dwarf == id)
                .map(|(_, hungry)| *hungry),
            miserable: miserable
                .iter()
                .find(|(dwarf, _)| *dwarf == id)
                .map(|(_, miserable)| *miserable),
            // 13.11: only while he holds no job (a clearing miner holds his own way's stone).
            idle: if clearing.iter().any(|(miner, _)| *miner == id)
                || claims
                    .iter()
                    .any(|(claim_id, claim)| *claim_id == id && claim.is_some())
            {
                None
            } else {
                idle.iter()
                    .find(|(dwarf, _)| *dwarf == id)
                    .and_then(|(_, idle)| idle_kind(*idle))
            },
        })
}

/// 13.11: a wanderer sends nothing; a walk to the fire and a stand by it are both `gather`.
/// Amendment 1: a walk home and a stroll are a wanderer's too.
fn idle_kind(idle: sim_core::Idle) -> Option<protocol::IdleKind> {
    match idle {
        sim_core::Idle::Wander { .. }
        | sim_core::Idle::ToHome { .. }
        | sim_core::Idle::Stroll { .. } => None,
        sim_core::Idle::ToFire { .. } | sim_core::Idle::AtFire { .. } => {
            Some(protocol::IdleKind::Gather)
        }
        sim_core::Idle::Nap { .. } => Some(protocol::IdleKind::Nap),
    }
}

fn dwarf_job(job: sim_core::Job) -> protocol::DwarfJob {
    let target = [job.target.x, job.target.y, job.target.z];
    match job.kind {
        sim_core::JobKind::Dig => protocol::DwarfJob::Dig { target },
        sim_core::JobKind::Channel => protocol::DwarfJob::Channel { target },
        sim_core::JobKind::Cut => protocol::DwarfJob::Cut { target },
        sim_core::JobKind::Forage => protocol::DwarfJob::Forage { target },
        // NOTE: a haul's `target` is the stone's position at creation and goes stale at pick-up,
        // so it is not on the wire.
        sim_core::JobKind::Haul { .. } => protocol::DwarfJob::Haul,
        sim_core::JobKind::Eat { .. } | sim_core::JobKind::EatPlant => {
            protocol::DwarfJob::Eat { target }
        }
    }
}

fn entity_kind(light: sim_core::LightKind) -> protocol::EntityKind {
    match light {
        sim_core::LightKind::Torch => protocol::EntityKind::Torch,
        sim_core::LightKind::Campfire => protocol::EntityKind::Campfire,
        sim_core::LightKind::Lantern => unreachable!("lanterns are not live emitters"),
    }
}

fn light_kind(light: sim_core::LightKind) -> protocol::LightKind {
    match light {
        sim_core::LightKind::Torch => protocol::LightKind::Torch,
        sim_core::LightKind::Campfire => protocol::LightKind::Campfire,
        sim_core::LightKind::Lantern => protocol::LightKind::Lantern,
    }
}

fn dwarf_name(v: sim_core::DwarfName) -> protocol::DwarfName {
    match v {
        sim_core::DwarfName::Durin => protocol::DwarfName::Durin,
        sim_core::DwarfName::Dvalin => protocol::DwarfName::Dvalin,
        sim_core::DwarfName::Nori => protocol::DwarfName::Nori,
        sim_core::DwarfName::Ori => protocol::DwarfName::Ori,
        sim_core::DwarfName::Dori => protocol::DwarfName::Dori,
        sim_core::DwarfName::Bifur => protocol::DwarfName::Bifur,
        sim_core::DwarfName::Bofur => protocol::DwarfName::Bofur,
        sim_core::DwarfName::Gloin => protocol::DwarfName::Gloin,
        sim_core::DwarfName::Nain => protocol::DwarfName::Nain,
        sim_core::DwarfName::Thrain => protocol::DwarfName::Thrain,
        sim_core::DwarfName::Frar => protocol::DwarfName::Frar,
        sim_core::DwarfName::Loni => protocol::DwarfName::Loni,
        sim_core::DwarfName::Regin => protocol::DwarfName::Regin,
        sim_core::DwarfName::Alf => protocol::DwarfName::Alf,
        sim_core::DwarfName::Fjalar => protocol::DwarfName::Fjalar,
        sim_core::DwarfName::Frosti => protocol::DwarfName::Frosti,
    }
}

fn epithet(v: sim_core::Epithet) -> protocol::Epithet {
    match v {
        sim_core::Epithet::Ironhand => protocol::Epithet::Ironhand,
        sim_core::Epithet::Stonefoot => protocol::Epithet::Stonefoot,
        sim_core::Epithet::Frostbeard => protocol::Epithet::Frostbeard,
        sim_core::Epithet::Coldforge => protocol::Epithet::Coldforge,
        sim_core::Epithet::Deepdelver => protocol::Epithet::Deepdelver,
        sim_core::Epithet::Greyhelm => protocol::Epithet::Greyhelm,
        sim_core::Epithet::Ashbrow => protocol::Epithet::Ashbrow,
        sim_core::Epithet::Flintback => protocol::Epithet::Flintback,
        sim_core::Epithet::Rimecloak => protocol::Epithet::Rimecloak,
        sim_core::Epithet::Hammerfall => protocol::Epithet::Hammerfall,
        sim_core::Epithet::Copperbeard => protocol::Epithet::Copperbeard,
        sim_core::Epithet::Icevein => protocol::Epithet::Icevein,
        sim_core::Epithet::Stoutheart => protocol::Epithet::Stoutheart,
        sim_core::Epithet::Blackanvil => protocol::Epithet::Blackanvil,
        sim_core::Epithet::Emberkeep => protocol::Epithet::Emberkeep,
        sim_core::Epithet::Snowmantle => protocol::Epithet::Snowmantle,
    }
}

fn dwarf_colour(v: sim_core::DwarfColour) -> protocol::DwarfColour {
    match v {
        sim_core::DwarfColour::Red => protocol::DwarfColour::Red,
        sim_core::DwarfColour::Gold => protocol::DwarfColour::Gold,
        sim_core::DwarfColour::Green => protocol::DwarfColour::Green,
        sim_core::DwarfColour::Blue => protocol::DwarfColour::Blue,
        sim_core::DwarfColour::Purple => protocol::DwarfColour::Purple,
    }
}

fn profession_out(v: sim_core::Profession) -> protocol::Profession {
    match v {
        sim_core::Profession::Miner => protocol::Profession::Miner,
        sim_core::Profession::Hauler => protocol::Profession::Hauler,
        sim_core::Profession::Woodcutter => protocol::Profession::Woodcutter,
    }
}

pub(crate) fn profession_in(v: protocol::Profession) -> sim_core::Profession {
    match v {
        protocol::Profession::Miner => sim_core::Profession::Miner,
        protocol::Profession::Hauler => sim_core::Profession::Hauler,
        protocol::Profession::Woodcutter => sim_core::Profession::Woodcutter,
    }
}

fn job_state(state: sim_core::JobState) -> protocol::JobState {
    match state {
        sim_core::JobState::Idle => protocol::JobState::Idle,
        sim_core::JobState::Walk => protocol::JobState::Walk,
        sim_core::JobState::Work => protocol::JobState::Work,
    }
}

pub(crate) fn designation_kind_in(kind: protocol::DesignationKind) -> sim_core::DesignationKind {
    match kind {
        protocol::DesignationKind::Dig => sim_core::DesignationKind::Dig,
        protocol::DesignationKind::Channel => sim_core::DesignationKind::Channel,
        protocol::DesignationKind::Cut => sim_core::DesignationKind::Cut,
        protocol::DesignationKind::Forage => sim_core::DesignationKind::Forage,
    }
}

fn designation_kind_out(kind: sim_core::DesignationKind) -> protocol::DesignationKind {
    match kind {
        sim_core::DesignationKind::Dig => protocol::DesignationKind::Dig,
        sim_core::DesignationKind::Channel => protocol::DesignationKind::Channel,
        sim_core::DesignationKind::Cut => protocol::DesignationKind::Cut,
        sim_core::DesignationKind::Forage => protocol::DesignationKind::Forage,
    }
}

pub(crate) fn rect_in(rect: protocol::Rect) -> sim_core::Rect {
    sim_core::Rect {
        min: pos_in(rect.min),
        max: pos_in(rect.max),
    }
}

fn rect_out(rect: sim_core::Rect) -> protocol::Rect {
    protocol::Rect {
        min: pos_out(rect.min),
        max: pos_out(rect.max),
    }
}

pub(crate) fn refusal_out(refusal: sim_core::Refusal) -> protocol::Refusal {
    match refusal {
        sim_core::Refusal::PlaceStockpile { rect } => protocol::Refusal::PlaceStockpile {
            rect: rect_out(rect),
        },
        sim_core::Refusal::SetProfession { dwarf } => {
            protocol::Refusal::SetProfession { dwarf: dwarf.0 }
        }
        sim_core::Refusal::Designate { kind, rect } => protocol::Refusal::Designate {
            kind: designation_kind_out(kind),
            rect: rect_out(rect),
        },
    }
}

fn pos_in(pos: [i32; 3]) -> sim_core::Pos {
    sim_core::Pos {
        x: pos[0],
        y: pos[1],
        z: pos[2],
    }
}

fn pos_out(pos: sim_core::Pos) -> [i32; 3] {
    [pos.x, pos.y, pos.z]
}

#[cfg(test)]
mod tests {
    use super::{delta, designation_kind_in, join_items, snapshot};

    /// 13.6: the fresh game's connect snapshot must fit the 64 MiB client cap (`MAX_SNAPSHOT_BYTES`).
    #[test]
    fn the_fresh_256_snapshot_fits_the_client_cap() {
        let world =
            sim_core::World::generate_with_crew(sim_core::DEFAULT_SEED, sim_core::Dims::FRESH, 5);
        let bytes = serde_json::to_vec(&snapshot(&world, protocol::Speed::Normal))
            .unwrap()
            .len();
        println!("256x256x32 snapshot: {bytes} bytes");
        assert!(bytes < 64 * 1024 * 1024, "{bytes} bytes");
    }

    /// The wire mapping, restated independently of the code under test.
    ///
    /// Deliberately NOT `super::tile`: asserting `snap.tiles[i] == tile(world.tile(p))`
    /// runs both sides through the function being tested, so it proves ordering but
    /// never the mapping — swapping two variants stays green. This table is the oracle.
    fn expected_tile(value: sim_core::Tile) -> protocol::Tile {
        match value {
            sim_core::Tile::Empty => protocol::Tile::Empty,
            sim_core::Tile::Solid(m) => protocol::Tile::Solid(expected_material(m)),
            sim_core::Tile::Ramp(m) => protocol::Tile::Ramp(expected_material(m)),
        }
    }

    fn expected_material(value: sim_core::Material) -> protocol::Material {
        match value {
            sim_core::Material::Stone => protocol::Material::Stone,
            sim_core::Material::Soil => protocol::Material::Soil,
            sim_core::Material::Ice => protocol::Material::Ice,
            sim_core::Material::Snow => protocol::Material::Snow,
            sim_core::Material::TreeTrunk => protocol::Material::TreeTrunk,
            sim_core::Material::TreeFoliage => protocol::Material::TreeFoliage,
            sim_core::Material::Tetrahedrite => protocol::Material::Tetrahedrite,
            sim_core::Material::Bloodstone => protocol::Material::Bloodstone,
        }
    }

    /// AD-6's independent oracle. It restates each sim state's hand-written wire NAME and
    /// decodes that, rather than repeating the production match — a second copy of the same
    /// arms would pass even when the author got a mapping wrong and copied it.
    fn expected_job_state(value: sim_core::JobState) -> protocol::JobState {
        let wire = match value {
            sim_core::JobState::Idle => r#""idle""#,
            sim_core::JobState::Walk => r#""walk""#,
            sim_core::JobState::Work => r#""work""#,
        };
        serde_json::from_str(wire).expect("hand-written wire name must decode")
    }

    /// 12.10: the ore pair crosses the bridge under its hand-written wire name, as a material and
    /// as an item kind (12.7 left `item_kind_out` unpinned; this pins every kind).
    #[test]
    fn every_material_and_item_kind_maps_to_its_named_wire_name() {
        for (value, wire) in [
            (sim_core::Material::Stone, r#""stone""#),
            (sim_core::Material::Tetrahedrite, r#""tetrahedrite""#),
            (sim_core::Material::Bloodstone, r#""bloodstone""#),
        ] {
            assert_eq!(
                serde_json::to_string(&super::material(value)).unwrap(),
                wire,
                "{value:?} crossed the bridge as the wrong material"
            );
        }
        for (value, wire) in [
            (sim_core::ItemKind::Stone, r#""stone""#),
            (sim_core::ItemKind::Wood, r#""wood""#),
            (sim_core::ItemKind::Tetrahedrite, r#""tetrahedrite""#),
            (sim_core::ItemKind::Bloodstone, r#""bloodstone""#),
            (sim_core::ItemKind::Berries, r#""berries""#),
        ] {
            assert_eq!(
                serde_json::to_string(&super::item_kind_out(value)).unwrap(),
                wire,
                "{value:?} crossed the bridge as the wrong item kind"
            );
        }
    }

    #[test]
    fn every_job_state_maps_to_its_named_wire_variant() {
        for (value, wire) in [
            (sim_core::JobState::Idle, r#""idle""#),
            (sim_core::JobState::Walk, r#""walk""#),
            (sim_core::JobState::Work, r#""work""#),
        ] {
            assert_eq!(
                serde_json::to_string(&super::job_state(value)).unwrap(),
                wire,
                "{value:?} crossed the bridge as the wrong wire state"
            );
        }
    }

    #[test]
    fn every_designation_kind_maps_to_its_named_wire_variant() {
        for (value, wire) in [
            (sim_core::DesignationKind::Dig, r#""dig""#),
            (sim_core::DesignationKind::Channel, r#""channel""#),
            (sim_core::DesignationKind::Cut, r#""cut""#),
            (sim_core::DesignationKind::Forage, r#""forage""#),
        ] {
            assert_eq!(
                serde_json::to_string(&super::designation_kind_out(value)).unwrap(),
                wire
            );
            let protocol_kind: protocol::DesignationKind =
                serde_json::from_str(wire).expect("hand-written wire name must decode");
            assert_eq!(designation_kind_in(protocol_kind), value);
        }
    }

    /// Found G: the plant states and the job names cross the bridge under hand-written names.
    #[test]
    fn plant_states_and_jobs_map_to_their_named_wire_names() {
        for (ripe, wire) in [(true, r#""ripe""#), (false, r#""growing""#)] {
            assert_eq!(
                serde_json::to_string(&super::plant_state_out(ripe)).unwrap(),
                wire
            );
        }
        let target = sim_core::Pos { x: 1, y: 2, z: 3 };
        for (kind, wire) in [
            (sim_core::JobKind::Cut, r#"{"cut":{"target":[1,2,3]}}"#),
            (
                sim_core::JobKind::Forage,
                r#"{"forage":{"target":[1,2,3]}}"#,
            ),
            (
                sim_core::JobKind::Eat { item: 5 },
                r#"{"eat":{"target":[1,2,3]}}"#,
            ),
            (sim_core::JobKind::EatPlant, r#"{"eat":{"target":[1,2,3]}}"#),
        ] {
            let job = sim_core::Job {
                id: sim_core::JobId(1),
                kind,
                target,
                created_tick: 0,
                retry_after: 0,
            };
            assert_eq!(serde_json::to_string(&super::dwarf_job(job)).unwrap(), wire);
        }
    }

    /// 13.10 AC 7: each dwarf carries its own `hungry` and `miserable`, read from the sim; a torch
    /// or the campfire carries neither.
    #[test]
    fn each_dwarf_carries_his_own_needs_and_an_emitter_none() {
        let mut save = sim_core::World::generate(42, sim_core::Dims::DEFAULT)
            .with_hunger()
            .to_save();
        for dwarf in &mut save.dwarves {
            dwarf.hunger = match dwarf.id {
                0 => sim_core::MISERABLE_AT,
                1 => sim_core::EAT_AT,
                _ => 0,
            };
        }
        let world = sim_core::World::from_save(save);
        let snap = snapshot(&world, protocol::Speed::Normal);
        let needs: Vec<(u32, Option<bool>, Option<bool>)> = snap
            .entities
            .iter()
            .filter(|entity| entity.kind == protocol::EntityKind::Dwarf)
            .map(|entity| (entity.id, entity.hungry, entity.miserable))
            .collect();
        assert_eq!(
            needs,
            vec![
                (0, Some(true), Some(true)),
                (1, Some(true), Some(false)),
                (2, Some(false), Some(false)),
                (3, Some(false), Some(false)),
                (4, Some(false), Some(false)),
            ]
        );
        assert!(
            snap.entities
                .iter()
                .filter(|entity| entity.kind != protocol::EntityKind::Dwarf)
                .all(|entity| entity.hungry.is_none() && entity.miserable.is_none())
        );
    }

    /// 13.11 AC 8: each idle activity on the wire, read from the sim. A wanderer sends `None`, a
    /// walk to the fire and a stand by it `gather`, a napper `nap`; a job holder sends `None`
    /// whatever his idle state says, and a torch or the campfire carries none.
    #[test]
    fn each_dwarf_carries_his_idle_activity_and_a_job_holder_none() {
        let mut world = sim_core::World::generate(42, sim_core::Dims::DEFAULT).with_hunger();
        let mut save = world.to_save();
        save.dwarves[4].hunger = sim_core::EAT_AT;
        world = sim_core::World::from_save(save);
        while world.claims()[4].1.is_none() {
            assert!(world.tick() < 100, "dwarf 4 took no meal");
            world.step();
        }
        let fire = world
            .emitters()
            .into_iter()
            .find(|(_, _, kind)| *kind == sim_core::LightKind::Campfire)
            .unwrap()
            .1;
        let mut save = world.to_save();
        for dwarf in &mut save.dwarves {
            dwarf.idle = match dwarf.id {
                1 => sim_core::Idle::ToFire { fire, waited: 0 },
                2 => sim_core::Idle::AtFire { until: u64::MAX },
                3 | 4 => sim_core::Idle::Nap { until: u64::MAX },
                _ => sim_core::Idle::Wander { until: u64::MAX },
            };
        }
        let world = sim_core::World::from_save(save);
        let snap = snapshot(&world, protocol::Speed::Normal);
        let idle: Vec<(u32, Option<protocol::IdleKind>)> = snap
            .entities
            .iter()
            .filter(|entity| entity.kind == protocol::EntityKind::Dwarf)
            .map(|entity| (entity.id, entity.idle))
            .collect();
        assert_eq!(
            idle,
            vec![
                (0, None),
                (1, Some(protocol::IdleKind::Gather)),
                (2, Some(protocol::IdleKind::Gather)),
                (3, Some(protocol::IdleKind::Nap)),
                (4, None),
            ]
        );
        assert!(
            snap.entities
                .iter()
                .filter(|entity| entity.kind != protocol::EntityKind::Dwarf)
                .all(|entity| entity.idle.is_none())
        );
    }

    /// 13.10 review round 2: a hunger-off world reports no needs, so a client can tell it from a
    /// fed crew (the tui then shows no counts). The same save with hunger on reports them.
    #[test]
    fn a_hunger_off_world_reports_neither_need() {
        let save = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
        assert!(!save.hunger);
        let needs = |world: &sim_core::World| -> Vec<(Option<bool>, Option<bool>)> {
            snapshot(world, protocol::Speed::Normal)
                .entities
                .iter()
                .filter(|entity| entity.kind == protocol::EntityKind::Dwarf)
                .map(|entity| (entity.hungry, entity.miserable))
                .collect()
        };
        let off = sim_core::World::from_save(save.clone());
        assert_eq!(needs(&off), vec![(None, None); 5]);
        let on = sim_core::World::from_save(sim_core::SaveState {
            hunger: true,
            ..save
        });
        assert_eq!(needs(&on), vec![(Some(false), Some(false)); 5]);
    }

    #[test]
    fn snapshot_carries_every_plant_in_its_state() {
        let world = sim_core::World::generate(42, sim_core::Dims::DEFAULT);
        let snap = snapshot(&world, protocol::Speed::Normal);
        let plants = world.plants();

        assert!(!plants.is_empty(), "seed 42 grows plants");
        assert_eq!(snap.plants.len(), plants.len());
        // All plants are ripe at tick 0; a mapping that sends everything one way is caught.
        assert!(
            snap.plants
                .iter()
                .all(|plant| plant.state == protocol::PlantState::Ripe)
        );
    }

    #[test]
    fn every_tile_maps_to_its_named_wire_variant() {
        let world = sim_core::World::generate(42, sim_core::Dims::DEFAULT);
        let snap = snapshot(&world, protocol::Speed::Normal);

        assert_eq!(snap.tiles.len(), world.tiles().len());
        for (index, world_tile) in world.tiles().iter().enumerate() {
            assert_eq!(
                snap.tiles[index],
                expected_tile(*world_tile),
                "tile {index} ({world_tile:?}) crossed the bridge as the wrong variant"
            );
        }
    }

    #[test]
    fn snapshot_mirrors_world_grid() {
        let world = sim_core::World::generate(42, sim_core::Dims::DEFAULT);
        let snap = snapshot(&world, protocol::Speed::Normal);
        let mut empty = None;
        let mut solid = None;
        let mut ramp = None;

        for (index, world_tile) in world.tiles().iter().enumerate() {
            match world_tile {
                sim_core::Tile::Empty if empty.is_none() => empty = Some(index),
                sim_core::Tile::Solid(_) if solid.is_none() => solid = Some(index),
                sim_core::Tile::Ramp(_) if ramp.is_none() => ramp = Some(index),
                _ => {}
            }
            if empty.is_some() && solid.is_some() && ramp.is_some() {
                break;
            }
        }

        let probes = [
            empty.expect("generated world must contain an empty tile"),
            solid.expect("generated world must contain a solid tile"),
            ramp.expect("generated world must contain a ramp tile"),
        ];
        let dims = world.dims();
        let width = dims.x as usize;
        let layer_size = width * dims.y as usize;

        for index in probes {
            let z = index / layer_size;
            let within_layer = index % layer_size;
            let y = within_layer / width;
            let x = within_layer % width;
            let pos = sim_core::Pos {
                x: x as i32,
                y: y as i32,
                z: z as i32,
            };

            assert_eq!(snap.tiles[index], expected_tile(world.tile(pos).unwrap()));
        }

        // Dims::DEFAULT is square and the probes above cluster at low x/y, so a
        // transposed index formula would survive them. These have x != y.
        for (x, y, z) in [(1usize, 2usize, 0usize), (5, 9, 3), (17, 64, 20)] {
            let index = x + y * width + z * layer_size;
            let pos = sim_core::Pos {
                x: x as i32,
                y: y as i32,
                z: z as i32,
            };

            assert_eq!(
                snap.tiles[index],
                expected_tile(world.tile(pos).unwrap()),
                "row-major index disagrees with world.tile at ({x}, {y}, {z})"
            );
        }
    }

    #[test]
    fn entities_mirror_dwarves() {
        let mut world = sim_core::World::generate(42, sim_core::Dims::DEFAULT);
        world.step();
        let snap = snapshot(&world, protocol::Speed::Normal);
        let dwarves = world.dwarves();

        assert_eq!(snap.entities.len(), 10);
        let dwarf_entities = &snap.entities[..dwarves.len()];
        assert_eq!(
            dwarf_entities
                .iter()
                .map(|entity| entity.id)
                .collect::<Vec<_>>(),
            vec![0, 1, 2, 3, 4]
        );
        assert_eq!(
            dwarf_entities
                .iter()
                .map(|entity| entity.pos)
                .collect::<Vec<_>>(),
            dwarves
                .iter()
                .map(|(_, pos, _, _)| [pos.x, pos.y, pos.z])
                .collect::<Vec<_>>()
        );
        assert!(
            dwarf_entities
                .iter()
                .all(|entity| entity.kind == protocol::EntityKind::Dwarf)
        );
        assert_eq!(
            dwarf_entities
                .iter()
                .map(|entity| entity.state)
                .collect::<Vec<_>>(),
            dwarves
                .iter()
                .map(|(_, _, state, _)| expected_job_state(*state))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn every_dwarf_carries_a_lantern_in_snapshot_and_delta_without_duplication() {
        let mut world = sim_core::World::generate(42, sim_core::Dims::DEFAULT);
        let snapshot = snapshot(&world, protocol::Speed::Normal);
        let delta = delta(&mut world, protocol::Speed::Normal, Vec::new());

        for (name, entities) in [("snapshot", snapshot.entities), ("delta", delta.entities)] {
            let dwarves: Vec<_> = entities
                .iter()
                .filter(|entity| entity.kind == protocol::EntityKind::Dwarf)
                .collect();
            assert_eq!(dwarves.len(), 5, "{name} duplicated or lost a dwarf");
            assert!(
                dwarves
                    .iter()
                    .all(|entity| entity.light == Some(protocol::LightKind::Lantern)),
                "every {name} dwarf must carry the lantern wire value"
            );
        }
    }

    #[test]
    fn dwarf_lanterns_never_enter_the_static_emitter_path() {
        let world = sim_core::World::generate(42, sim_core::Dims::DEFAULT);

        assert_eq!(
            world.emitters().len(),
            5,
            "the camp has only static emitters"
        );
        assert!(world.emitters().iter().all(|(_, _, light)| {
            matches!(
                light,
                sim_core::LightKind::Torch | sim_core::LightKind::Campfire
            )
        }));

        let snapshot = snapshot(&world, protocol::Speed::Normal);
        assert_eq!(
            snapshot.entities.len(),
            10,
            "dwarves must not be emitted twice"
        );
        assert!(snapshot.entities[..5].iter().all(|entity| {
            entity.kind == protocol::EntityKind::Dwarf
                && entity.light == Some(protocol::LightKind::Lantern)
        }));
    }

    #[test]
    #[should_panic(expected = "lanterns are not live emitters")]
    fn static_lantern_emitters_remain_rejected_by_the_bridge_guard() {
        super::emitter_entity((
            sim_core::Id(99),
            sim_core::Pos { x: 1, y: 2, z: 3 },
            sim_core::LightKind::Lantern,
        ));
    }

    #[test]
    fn snapshot_and_delta_carry_the_same_emitters() {
        let mut world = sim_core::World::generate(42, sim_core::Dims::DEFAULT);
        let expected: Vec<_> = world
            .emitters()
            .into_iter()
            .map(|(id, pos, light)| protocol::Entity {
                id: id.0,
                kind: match light {
                    sim_core::LightKind::Torch => protocol::EntityKind::Torch,
                    sim_core::LightKind::Campfire => protocol::EntityKind::Campfire,
                    sim_core::LightKind::Lantern => unreachable!("lanterns are not spawned"),
                },
                pos: [pos.x, pos.y, pos.z],
                state: protocol::JobState::Idle,
                light: Some(match light {
                    sim_core::LightKind::Torch => protocol::LightKind::Torch,
                    sim_core::LightKind::Campfire => protocol::LightKind::Campfire,
                    sim_core::LightKind::Lantern => unreachable!("lanterns are not spawned"),
                }),
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            })
            .collect();

        let snap = snapshot(&world, protocol::Speed::Normal);
        let update = delta(&mut world, protocol::Speed::Normal, Vec::new());
        assert_eq!(&snap.entities[5..], expected);
        assert_eq!(&update.entities[5..], expected);
        assert!(
            snap.entities[..5]
                .iter()
                .all(|entity| entity.light == Some(protocol::LightKind::Lantern))
        );
        assert!(
            update.entities[..5]
                .iter()
                .all(|entity| entity.light == Some(protocol::LightKind::Lantern))
        );
    }

    #[test]
    fn snapshot_json_obeys_wire_conventions() {
        let world = sim_core::World::generate(42, sim_core::Dims::DEFAULT);
        let value = serde_json::to_value(snapshot(&world, protocol::Speed::Normal)).unwrap();

        assert_eq!(value["type"], "snapshot");
        assert_eq!(value["speed"], "normal");
        assert_eq!(value["tick"], 0);
        assert_eq!(value["designations"], serde_json::json!([]));
        assert_eq!(value["zones"], serde_json::json!([]));
        assert_eq!(
            value["dims"],
            serde_json::json!({"x": 128, "y": 128, "z": 32})
        );
        assert_eq!(value["entities"][0]["kind"], "dwarf");

        let pos = value["entities"][0]["pos"]
            .as_array()
            .expect("entity position must be an array");
        assert_eq!(pos.len(), 3);
        assert!(pos.iter().all(serde_json::Value::is_number));

        let tiles = value["tiles"].as_array().expect("tiles must be an array");
        assert!(tiles.iter().any(|tile| tile == "empty"));

        // Every solid/ramp payload must be one of the eight named materials — "some
        // lowercase string" would accept a renamed or swapped variant.
        let named = [
            "stone",
            "soil",
            "ice",
            "snow",
            "tree_trunk",
            "tree_foliage",
            "tetrahedrite",
            "bloodstone",
        ];
        let mut saw_solid = false;
        for tile in tiles {
            for key in ["solid", "ramp"] {
                if let Some(material) = tile.get(key) {
                    let material = material
                        .as_str()
                        .unwrap_or_else(|| panic!("{key} payload must be a string"));
                    assert!(
                        named.contains(&material),
                        "{key} carried unknown material {material:?}"
                    );
                    saw_solid |= key == "solid";
                }
            }
        }
        assert!(saw_solid, "world must contain at least one solid tile");
    }

    #[test]
    fn snapshot_and_delta_carry_the_goal_chain_as_hand_written_wire_values() {
        // Wood done and stocked, one tetrahedrite stored: progress and completion both differ
        // from a fresh world's zeros, so neither can be hardwired.
        let mut save = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
        for x in 0..11 {
            let pos = sim_core::Pos { x, y: 0, z: 1 };
            let kind = if x < 10 {
                sim_core::ItemKind::Wood
            } else {
                sim_core::ItemKind::Tetrahedrite
            };
            save.zones.push(pos);
            save.items.push((save.next_id, pos, kind, 1));
            save.next_id += 1;
        }
        save.goals_completed = 1;
        let mut world = sim_core::World::from_save(save);
        let goal = |kind, target, progress, completed| protocol::Goal {
            kind,
            target,
            progress,
            completed,
        };
        let expected = vec![
            goal(protocol::ItemKind::Wood, 10, 10, true),
            goal(protocol::ItemKind::Tetrahedrite, 10, 1, false),
            goal(protocol::ItemKind::Bloodstone, 1, 0, false),
            goal(protocol::ItemKind::Berries, 20, 0, false),
        ];
        assert_eq!(snapshot(&world, protocol::Speed::Normal).goals, expected);
        assert_eq!(
            delta(&mut world, protocol::Speed::Normal, Vec::new()).goals,
            expected
        );
    }

    #[test]
    fn snapshot_uses_the_current_world_tick() {
        let mut world = sim_core::World::generate(42, sim_core::Dims::DEFAULT);
        world.step();
        world.step();

        assert_eq!(snapshot(&world, protocol::Speed::Normal).tick, 2);
    }

    #[test]
    fn delta_carries_dirty_tiles_and_full_authoritative_state() {
        let mut world = sim_core::World::generate(42, sim_core::Dims::DEFAULT);
        let pos = sim_core::Pos { x: 1, y: 2, z: 3 };
        assert!(world.set_tile(pos, sim_core::Tile::Solid(sim_core::Material::Ice)));
        world.step();

        let update = delta(&mut world, protocol::Speed::Fast, Vec::new());
        assert_eq!(update.msg_type, protocol::MessageType::Delta);
        assert_eq!(update.tick, 1);
        assert_eq!(
            update.tiles,
            vec![protocol::TileChange {
                pos: [1, 2, 3],
                tile: protocol::Tile::Solid(protocol::Material::Ice),
            }]
        );
        assert_eq!(update.entities.len(), 10);
        assert_eq!(
            update.entities[..world.dwarves().len()]
                .iter()
                .map(|entity| entity.state)
                .collect::<Vec<_>>(),
            world
                .dwarves()
                .iter()
                .map(|(_, _, state, _)| expected_job_state(*state))
                .collect::<Vec<_>>()
        );
        assert!(update.designations.is_empty());
        assert!(update.zones.is_empty());
        assert_eq!(update.speed, protocol::Speed::Fast);

        world.step();
        assert!(
            delta(&mut world, protocol::Speed::Fast, Vec::new())
                .tiles
                .is_empty()
        );
    }

    #[test]
    fn snapshot_and_delta_carry_the_worlds_real_marks() {
        let mut world = sim_core::World::generate(42, sim_core::Dims::DEFAULT);
        let zone_pos = world.dwarves()[0].1;
        let designation_pos = zone_pos;
        world.apply_command(sim_core::SimCommand::Designate {
            kind: sim_core::DesignationKind::Channel,
            rect: sim_core::Rect {
                min: designation_pos,
                max: designation_pos,
            },
        });
        world.apply_command(sim_core::SimCommand::PlaceStockpile {
            rect: sim_core::Rect {
                min: zone_pos,
                max: zone_pos,
            },
        });
        let expected_designations = vec![protocol::Designation {
            pos: [designation_pos.x, designation_pos.y, designation_pos.z],
            kind: protocol::DesignationKind::Channel,
        }];
        let expected_zones = vec![protocol::Zone {
            pos: [zone_pos.x, zone_pos.y, zone_pos.z],
        }];

        let snap = snapshot(&world, protocol::Speed::Normal);
        assert_eq!(snap.designations, expected_designations);
        assert_eq!(snap.zones, expected_zones);

        let update = delta(&mut world, protocol::Speed::Normal, Vec::new());
        assert_eq!(update.designations, expected_designations);
        assert_eq!(update.zones, expected_zones);
    }

    /// 12.5 AC1: a dig job goes on the wire as `dig`, with its target. The live tests designate
    /// only channels, so this is the one place the `Dig` arm is judged -- sent as a channel, or
    /// with its target lost, it would pass all of them. The oracle is the hand-written wire line.
    #[test]
    fn a_dig_job_goes_on_the_wire_as_dig_with_its_target() {
        let job = |kind| sim_core::Job {
            id: sim_core::JobId(7),
            kind,
            target: sim_core::Pos { x: 3, y: 41, z: 9 },
            created_tick: 0,
            retry_after: 0,
        };
        let wire = |line: &str| -> protocol::DwarfJob {
            serde_json::from_str(line).expect("hand-written wire job must decode")
        };
        assert_eq!(
            super::dwarf_job(job(sim_core::JobKind::Dig)),
            wire(r#"{"dig":{"target":[3,41,9]}}"#)
        );
        assert_eq!(
            super::dwarf_job(job(sim_core::JobKind::Channel)),
            wire(r#"{"channel":{"target":[3,41,9]}}"#)
        );
    }

    /// `items()` keeps an item only if it has a `Pos`; `item_kinds()` keeps every `Item`. The
    /// fixture is that pre-existing gap: item 2 has a kind but no position, so it is absent from
    /// `items`. Item 3 must still carry its OWN kind, not item 2's.
    #[test]
    fn an_item_without_a_position_does_not_shift_later_kinds() {
        let at = |x| sim_core::Pos { x, y: 0, z: 0 };
        let items = vec![(sim_core::Id(1), at(1)), (sim_core::Id(3), at(3))];
        let kinds = vec![
            (sim_core::Id(1), sim_core::ItemKind::Stone),
            (sim_core::Id(2), sim_core::ItemKind::Wood),
            (sim_core::Id(3), sim_core::ItemKind::Stone),
        ];
        let counts = vec![
            (sim_core::Id(1), 1),
            (sim_core::Id(2), 5),
            (sim_core::Id(3), 4),
        ];

        let out = join_items(items, kinds, counts);

        let got: Vec<_> = out
            .iter()
            .map(|item| (item.id, item.pos, item.kind, item.count))
            .collect();
        assert_eq!(
            got,
            [
                (1, [1, 0, 0], protocol::ItemKind::Stone, 1),
                (3, [3, 0, 0], protocol::ItemKind::Stone, 4),
            ]
        );
    }
}
