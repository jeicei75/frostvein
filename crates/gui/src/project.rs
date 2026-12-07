use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::{Duration, Instant},
};

use bevy::prelude::{
    Added, AnimationClip, AnimationGraph, AnimationGraphHandle, AnimationNodeIndex,
    AnimationPlayer, AssetServer, Assets, ChildOf, ClearColor, Commands, Component, Cuboid,
    Entity as BevyEntity, Handle, Mesh, Mesh3d, MeshMaterial3d, Or, Plane3d, PointLight, Query,
    Res, ResMut, Resource, StandardMaterial, Transform, Vec2, Vec3, With, Without,
};
use bevy::{
    asset::RenderAssetUsages,
    image::Image,
    mesh::{Indices, PrimitiveTopology},
    world_serialization::{WorldAsset, WorldAssetRoot},
};
use client_core::Mirror;
use protocol::{DesignationKind, Dims, EntityKind, ItemKind, Material, PlantState, Tile};

use crate::{
    appearance::{
        BERRY_ITEM_DROP, BERRY_ITEM_SCALE, BERRY_ITEM_SHIFT, CARRY_OFFSET, CUT_OFFSET,
        ITEM_STACK_STEP, NAP_PITCH, RIM_LEVELS, SLUMP_PITCH, SLUMP_SINK, STONE_ITEM_DROP,
        STONE_ITEM_SCALE, WOOD_ITEM_DROP, WOOD_ITEM_SCALE, berry_item_color, bush_berry_color,
        bush_color, debris_color, designation_color, entity_appearance, flicker_scale,
        foliage_snow_color, forage_mark_color, hover_highlight_color, light_properties,
        material_color, rim_dissolved_color, rim_dissolved_color_at, snow_cap_color,
        wood_item_color, zone_color,
    },
    blend::{TickClock, blended_translation},
    designate::{DesignateMode, DragAnchor, DragMode, designation_target},
    pick::{PickedCell, PickedTile},
    slice::SliceLevel,
    transform::{world_point_to_render, world_to_render, world_vector_to_render},
};

const NEIGHBOURS: [[i32; 3]; 6] = [
    [-1, 0, 0],
    [1, 0, 0],
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
];

/// Identifies a simulation-owned render entity by its authoritative simulation id.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorldProjected(pub u32);

/// Marks camera and diagnostic entities that must never be touched by reconciliation.
#[derive(Component, Debug, Clone, Copy)]
pub struct ClientLocal;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerrainTile(pub [i32; 3]);

/// A material/rim partition of one 16-cell terrain chunk, present only for `--subdiv N` where
/// N is greater than one. The default and `--subdiv 1` retain `TerrainTile` exactly.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerrainChunk(pub [i32; 3]);

/// One presentation mesh re-derived from a contiguous trunk column in the client mirror.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeMesh(pub [i32; 3]);

/// The coarse cells one chunk's meshes actually carry geometry for.
///
/// `--subdiv N > 1` collapses tens of thousands of `TerrainTile` entities into a handful of
/// chunk meshes, and the capture's draw-set oracle counts `TerrainTile`. It therefore saw 198
/// tiles where the mirror held 11,325 and panicked on a cut it had drawn correctly. This
/// records the same observation the oracle always made — which cells reached a mesh, taken
/// from the meshing loop's own output rather than from the list it was handed — in the one
/// place the fine path can still answer it.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct TerrainChunkCells(pub Vec<[i32; 3]>);

/// An opt-in visual terrain subdivision. The client mirror remains authoritative; this only
/// changes how its terrain is drawn.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerrainSubdivision(pub u32);

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnowCap(pub [i32; 3]);

pub type TerrainQuery<'w, 's> = Query<
    'w,
    's,
    (
        BevyEntity,
        Option<&'static TerrainTile>,
        Option<&'static SnowCap>,
        Option<&'static TerrainChunk>,
    ),
    Or<(
        With<TerrainTile>,
        With<TerrainChunk>,
        With<TerrainChunkCells>,
        With<SnowCap>,
    )>,
>;

/// What `blend_entities` writes: every projected thing's transform, the dwarf's stride phase, and
/// the parent that marks an item as carried.
pub type BlendQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static WorldProjected,
        &'static mut Transform,
        Option<&'static mut WalkPhase>,
        Option<&'static ChildOf>,
        Option<&'static ItemMotion>,
    ),
    Without<TerrainTile>,
>;

pub type TreeMeshQuery<'w, 's> = Query<'w, 's, (BevyEntity, &'static TreeMesh)>;

/// Entities AD-14's partition does not reach. See `report_tree_meshes_once`.
pub type UnmarkedQuery<'w, 's> = Query<
    'w,
    's,
    BevyEntity,
    (
        With<Transform>,
        Without<WorldProjected>,
        Without<ClientLocal>,
    ),
>;

pub type DynamicProjectionQuery<'w, 's> = Query<
    'w,
    's,
    (
        BevyEntity,
        &'static WorldProjected,
        Option<&'static ProjectedLight>,
        Option<&'static ProjectedTunic>,
    ),
    (
        Without<TerrainTile>,
        Without<ProjectedDesignation>,
        Without<ProjectedZone>,
    ),
>;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectedItem(pub u32);

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectedDesignation(pub [i32; 3]);

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectedDesignationKind(pub DesignationKind);

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectedZone(pub [i32; 3]);

/// One berry bush: the cell it stands on and the state it is drawn in. The state is what the
/// reconcile compares to decide a mesh swap, so a ripe-to-growing change cannot go unseen.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectedPlant {
    pub pos: [i32; 3],
    pub state: PlantState,
    /// A forage mark stands on this bush: it wears the marked material.
    pub marked: bool,
}

/// The client-local slab drawn under the tile currently under the cursor.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoverHighlight(pub [i32; 3]);

/// Client-only slabs shown while a designation drag is held.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragPreview(pub [i32; 3]);

#[derive(Resource, Default)]
/// The cells the preview currently covers, cached so an unchanged drag does not respawn its
/// slabs every frame. Cells rather than a rect since the standable modes follow the ground and
/// their footprint is no longer a single-z box.
pub struct DragPreviewCells(Option<Vec<[i32; 3]>>);

/// Leaves a visible gutter between neighbouring mark slabs. The mesh is 1.02 wide and this scale
/// is applied on top of it, so a slab covers 1.02 x 0.94 = 0.9588 of its tile — inset ~2% per
/// side, which is the gutter, not a reach to the tile edge.
///
/// NOTE: measured at the 2026-08-21 review, one tile step spans 48.8 px of a 1280-wide frame at
/// `--distance 30`, so the gutter is ~2 px at the working zoom and ~0.65 px at the boot vista.
/// Whether that reads as separate tiles or as anti-aliasing noise is a human call, and it is on
/// the list for Wolf's live viewing.
const MARK_FOOTPRINT_SCALE: f32 = 0.94;
const TERRAIN_CHUNK_EDGE: i32 = 16;
/// The largest `--subdiv` the client will attempt. Cost is O(N²) per exposed coarse face and
/// nothing bounded it: `--subdiv 3000000000` passed CLI validation and then panicked inside the
/// mesher, and `--subdiv 8` built silently for 17 seconds. The offline bench guards the same way
/// and names which resource ran out; this is that guard on the render side.
pub const MAX_SUBDIV: u32 = 16;
const DETAIL_SEED: u32 = 0xF005_7E1A;

/// The light kind delivered for a projected emitter. Reconciliation only changes this when the
/// wire changes kind; presentation owns its animated intensity afterwards.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectedLight(pub protocol::LightKind);

/// The tunic colour a projected dwarf wears, from his wire identity. Set at spawn and re-applied
/// when a snapshot gives an existing id a different identity (a load renumbers nobody, but the
/// dwarf behind an id can change).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectedTunic(pub protocol::DwarfColour);

pub const CHIPS_PER_TILE: usize = 4;

/// A presentation-only chip from a tile removal. It deliberately has no simulation id.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DigChip(pub [i32; 3]);

pub type DigChipQuery<'w, 's> = Query<'w, 's, (BevyEntity, &'static DigChip)>;

/// The terrain surfaces that get their own material, including the two presentation-only ones.
#[derive(Debug, Clone, Copy)]
enum TerrainSlot {
    Stone,
    Tetrahedrite,
    Bloodstone,
    Soil,
    Ice,
    Snow,
    TreeTrunk,
    TreeFoliage,
    FoliageCrown,
    SnowCap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TreeVariant {
    Tree01,
    Tree02,
    Tree03,
    Tree04R,
}

const TERRAIN_SLOTS: [TerrainSlot; 10] = [
    TerrainSlot::Stone,
    TerrainSlot::Tetrahedrite,
    TerrainSlot::Bloodstone,
    TerrainSlot::Soil,
    TerrainSlot::Ice,
    TerrainSlot::Snow,
    TerrainSlot::TreeTrunk,
    TerrainSlot::TreeFoliage,
    TerrainSlot::FoliageCrown,
    TerrainSlot::SnowCap,
];

impl TerrainSlot {
    fn base_color(self) -> bevy::prelude::Color {
        match self {
            TerrainSlot::Stone => material_color(Material::Stone),
            TerrainSlot::Tetrahedrite => material_color(Material::Tetrahedrite),
            TerrainSlot::Bloodstone => material_color(Material::Bloodstone),
            TerrainSlot::Soil => material_color(Material::Soil),
            TerrainSlot::Ice => material_color(Material::Ice),
            TerrainSlot::Snow => material_color(Material::Snow),
            TerrainSlot::TreeTrunk => material_color(Material::TreeTrunk),
            TerrainSlot::TreeFoliage => material_color(Material::TreeFoliage),
            TerrainSlot::FoliageCrown => foliage_snow_color(),
            TerrainSlot::SnowCap => snow_cap_color(),
        }
    }

    fn of(material: Material) -> Self {
        match material {
            Material::Stone => TerrainSlot::Stone,
            Material::Tetrahedrite => TerrainSlot::Tetrahedrite,
            Material::Bloodstone => TerrainSlot::Bloodstone,
            Material::Soil => TerrainSlot::Soil,
            Material::Ice => TerrainSlot::Ice,
            Material::Snow => TerrainSlot::Snow,
            Material::TreeTrunk => TerrainSlot::TreeTrunk,
            Material::TreeFoliage => TerrainSlot::TreeFoliage,
        }
    }
}

#[derive(Resource)]
pub struct ProjectionAssets {
    cube: Handle<Mesh>,
    snow_cap_mesh: Handle<Mesh>,
    mark_mesh: Handle<Mesh>,
    /// One handle per (surface, rim step); see `rim_level`.
    pub(crate) terrain: [[Handle<StandardMaterial>; RIM_LEVELS]; TERRAIN_SLOTS.len()],
    dwarf: Handle<StandardMaterial>,
    torch: Handle<StandardMaterial>,
    campfire: Handle<StandardMaterial>,
    debris: Handle<StandardMaterial>,
    dig_mark: Handle<StandardMaterial>,
    channel_mark: Handle<StandardMaterial>,
    cut_mark: Handle<StandardMaterial>,
    wood_item: Handle<StandardMaterial>,
    berry_item: Handle<StandardMaterial>,
    zone_mark: Handle<StandardMaterial>,
    /// The bush material with an amber glow: every bush a forage mark stands on.
    bush_marked: Handle<StandardMaterial>,
    /// ONE material for every bush: white, so the mesh's vertex colours (leaf green, berry red)
    /// carry the look and every bush of a state batches into one draw.
    bush: Handle<StandardMaterial>,
    bush_ripe_mesh: Handle<Mesh>,
    bush_growing_mesh: Handle<Mesh>,
    hover_highlight: Handle<StandardMaterial>,
    trees: [Handle<WorldAsset>; 4],
    dwarf_scene: Handle<WorldAsset>,
    /// `None` wherever the animation plugin is absent -- every `MinimalPlugins` test.
    dwarf_walk: Option<DwarfClips>,
}

#[derive(Resource)]
pub struct LastRimSky(pub bevy::prelude::Color);

impl Default for LastRimSky {
    fn default() -> Self {
        Self(crate::appearance::night_lighting().sky)
    }
}

pub fn update_rim_for_sky(
    clear: Option<Res<ClearColor>>,
    mut last: ResMut<LastRimSky>,
    assets: Option<Res<ProjectionAssets>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let (Some(clear), Some(assets), Some(materials)) = (clear, assets, materials.as_deref_mut())
    else {
        return;
    };
    if clear.0 == last.0 {
        return;
    }
    for (slot, handles) in TERRAIN_SLOTS.iter().zip(&assets.terrain) {
        for (level, handle) in handles.iter().enumerate() {
            if let Some(mut material) = materials.get_mut(handle) {
                material.base_color = rim_dissolved_color_at(slot.base_color(), level, clear.0);
            }
        }
    }
    last.0 = clear.0;
}

/// One clip's node in the dwarf graph, and the clip itself.
#[derive(Clone)]
struct ClipNode {
    node: AnimationNodeIndex,
    /// Kept so the cycle's DURATION can be read off the clip instead of restated as a constant.
    clip: Handle<AnimationClip>,
}

/// The dwarf's clips, wrapped in the one graph Bevy needs to play anything. One node plays at a
/// time (no blending), so the graph is just a place to hang each clip.
///
/// `Walk` is required; a GLB without it builds no graph at all. `dig`, `carry` and `cut` are `None`
/// while the promoted GLB does not carry them yet, and a dwarf whose chosen clip is absent simply holds
/// `Walk` (see `DwarfClips::resolve`).
#[derive(Clone)]
struct DwarfClips {
    graph: Handle<AnimationGraph>,
    walk: ClipNode,
    dig: Option<ClipNode>,
    carry: Option<ClipNode>,
    cut: Option<ClipNode>,
}

impl DwarfClips {
    fn node(&self, clip: DwarfClip) -> Option<&ClipNode> {
        match clip {
            DwarfClip::Walk => Some(&self.walk),
            DwarfClip::Dig => self.dig.as_ref(),
            DwarfClip::Carry => self.carry.as_ref(),
            // NOTE: a GLB without a Cut clip (an older promotion) still swings Dig for a cut.
            DwarfClip::Cut => self.cut.as_ref().or(self.dig.as_ref()),
        }
    }

    /// The clip to actually play for a chosen one: the chosen clip once its asset has loaded,
    /// otherwise `Walk`. NOTE: the fallback holds `Walk`'s pose rather than animating nothing --
    /// the simplest thing that keeps a half-promoted GLB from drawing a T-pose dwarf.
    fn resolve(
        &self,
        chosen: DwarfClip,
        clips: &Assets<AnimationClip>,
    ) -> (DwarfClip, &ClipNode, f32) {
        if let Some(node) = self.node(chosen)
            && let Some(clip) = clips.get(&node.clip)
        {
            return (chosen, node, clip.duration());
        }
        let duration = clips
            .get(&self.walk.clip)
            .map_or(0.0, AnimationClip::duration);
        (DwarfClip::Walk, &self.walk, duration)
    }

    fn nodes(&self) -> impl Iterator<Item = AnimationNodeIndex> {
        [
            Some(&self.walk),
            self.dig.as_ref(),
            self.carry.as_ref(),
            self.cut.as_ref(),
        ]
        .into_iter()
        .flatten()
        .map(|clip| clip.node)
    }
}

/// How far this dwarf has walked, and where he was last drawn.
///
/// The clip is PHASE-LOCKED to distance rather than played at a speed. A speed only makes the
/// legs move at roughly the right cadence; it says nothing about WHERE in the cycle he is, so
/// each tick starts at whatever phase the last one happened to end on and the feet plant in
/// unrelated places. Driving the phase from ground covered means a foot plants at the same point
/// of every stride no matter how the tick interval jitters, which is the same reason the clip was
/// authored in place: `blended_translation` owns the travel, the clip owns only the pose.
///
/// `distance` is kept modulo one stride so it cannot lose precision over a long session, and
/// `last` is in RENDER units (cells), because that is what the transform is measured in.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub struct WalkPhase {
    distance: f32,
    last: Option<Vec3>,
}

impl WalkPhase {
    /// Where in the cycle this dwarf is, as a fraction of one stride.
    pub fn phase(&self) -> f32 {
        self.distance / DWARF_WALK_STRIDE_METRES
    }
}

/// Which of the dwarf's clips plays.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DwarfClip {
    #[default]
    Walk,
    Dig,
    Carry,
    Cut,
}

impl DwarfClip {
    /// The word the `gui dwarf {id} clip {..}` line prints.
    fn label(self) -> &'static str {
        match self {
            DwarfClip::Walk => "walk",
            DwarfClip::Dig => "dig",
            DwarfClip::Carry => "carry",
            DwarfClip::Cut => "cut",
        }
    }

    /// Whether the clip is a work swing, timed in delivered ticks rather than ground covered.
    fn swings(self) -> bool {
        matches!(self, DwarfClip::Dig | DwarfClip::Cut)
    }

    /// How many ticks one swing takes: a cut is 5 chops in its 50 ticks (12.8 Task 0.2), a dig or
    /// channel 10 swings in theirs.
    ///
    /// NOTE: this crate cannot import sim-core. 50 is a whole number of swings at both periods, so the
    /// last swing ends as the work does; a `DIG_WORK_TICKS` or `CUT_WORK_TICKS` that is not a multiple
    /// of its period would cut the last swing short.
    fn swing_ticks(self) -> u64 {
        match self {
            DwarfClip::Cut => 10,
            _ => 5,
        }
    }
}

/// The clip a dwarf's wire state chooses, and nothing else chooses it (12.5 AC3).
///
/// Dig is tested FIRST on purpose: a dwarf can be in `work` on a dig while the wire still says he
/// carries a stone, and he swings. `work` alone is not a dig, because a hauler's pick-up and drop
/// are `work` runs too -- only a dig, channel or cut job makes it a swing.
pub fn dwarf_clip(entity: &protocol::Entity) -> DwarfClip {
    let working = entity.state == protocol::JobState::Work;
    if working
        && matches!(
            entity.job,
            Some(protocol::DwarfJob::Dig { .. } | protocol::DwarfJob::Channel { .. })
        )
    {
        DwarfClip::Dig
    } else if working && matches!(entity.job, Some(protocol::DwarfJob::Cut { .. })) {
        DwarfClip::Cut
    } else if entity.carrying.is_some() {
        DwarfClip::Carry
    } else {
        DwarfClip::Walk
    }
}

/// Where in its swing a digging dwarf is, timed in DELIVERED sim ticks (12.5 AC4).
///
/// `entered` is the mirror tick of the delta on which he began this work run. `phase` is
/// `(mirror tick - entered + TickClock::factor()) / DwarfClip::swing_ticks`, wrapped to `[0, 1)`: delivered
/// ticks plus AD-15's blend factor. Never wall time and never a predicted tick, so a paused world
/// (the same tick delivered again) holds the swing, and a fast one swings fast.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub struct DigPhase {
    pub entered: u64,
    pub phase: f32,
}

/// How long a stone takes to rise from its cell to a hauler's hands, and to come down again (12.9
/// AC14, seat pass 1). Paced with the frame time the walker uses, so NOTE a paused world still
/// finishes a lift.
const LIFT_SECONDS: f32 = 0.3;

/// A stone moving between its cell and a hauler's hands. Presentation only: `from` and `to` are in
/// the stone's own space (the dwarf's local space while held, world space on the ground) and
/// `advance_item_motion` is the only writer of its translation while this is present.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct ItemMotion {
    from: Vec3,
    to: Vec3,
    elapsed: f32,
}

/// Moves every stone mid-lift or mid-set-down along its path, and drops the motion on arrival.
pub fn advance_item_motion(
    time: Res<bevy::time::Time>,
    mut commands: Commands,
    mut moving: Query<(BevyEntity, &mut Transform, &mut ItemMotion)>,
) {
    for (entity, mut transform, mut motion) in &mut moving {
        motion.elapsed += time.delta_secs();
        let progress = (motion.elapsed / LIFT_SECONDS).min(1.0);
        transform.translation = motion.from.lerp(motion.to, progress);
        if progress >= 1.0 {
            transform.translation = motion.to;
            commands.entity(entity).remove::<ItemMotion>();
        }
    }
}

/// Sets each dwarf's clip and swing phase from the mirror. Runs after the blend (it reads the
/// blend's clock factor) and before `drive_dwarf_walk`, so a delta's clip plays the frame it lands.
pub fn sync_dwarf_work(
    mirror: Res<crate::ingest::MirrorResource>,
    headings: Res<DwarfHeadings>,
    clock: Res<TickClock>,
    mut commands: Commands,
    mut dwarves: Query<(
        BevyEntity,
        &WorldProjected,
        &Transform,
        &mut DwarfClip,
        &mut DigPhase,
    )>,
    items: Query<(BevyEntity, &WorldProjected, &Transform, Option<&ChildOf>), With<ProjectedItem>>,
) {
    let mut carried = BTreeMap::new();
    // Who is holding a stone right now, as drawn -- which can outlast the wire's `carrying` by
    // the second it takes his body to reach the cell he drops it on.
    let holders = items
        .iter()
        .filter_map(|(_, _, _, parent)| parent.map(ChildOf::parent))
        .collect::<std::collections::BTreeSet<_>>();
    // Dwarves whose drawn body has not reached his wire cell yet, and where it is.
    let mut walking_in = BTreeMap::new();
    for entity in mirror.0.entities() {
        let Some((bevy_entity, _, transform, mut clip, mut dig)) = dwarves
            .iter_mut()
            .find(|(_, id, _, _, _)| id.0 == entity.id)
        else {
            continue;
        };
        if let Some(item) = entity.carrying {
            carried.insert(item, bevy_entity);
        }
        // Wolf at the seat: stop first, then dig -- and stop first, then drop. Until his drawn body
        // reaches the cell he is still walking in: he does not swing yet, and a stone the wire has
        // already put down is still in his hands.
        let arrived = drawn_at_cell(entity, transform.translation);
        if !arrived {
            walking_in.insert(bevy_entity, transform.translation);
        }
        let still_holding = !arrived && holders.contains(&bevy_entity);
        let chosen = match dwarf_clip(entity) {
            swing if swing.swings() && !arrived => {
                if entity.carrying.is_some() || still_holding {
                    DwarfClip::Carry
                } else {
                    DwarfClip::Walk
                }
            }
            DwarfClip::Walk if still_holding => DwarfClip::Carry,
            chosen => chosen,
        };
        if chosen.swings() {
            let tick = mirror.0.tick();
            let was_digging = *clip == chosen;
            dig.entered = headings
                .1
                .get(&entity.id)
                .copied()
                .unwrap_or(if was_digging { dig.entered } else { tick });
            dig.phase = ((tick.saturating_sub(dig.entered) as f32 + clock.factor())
                / chosen.swing_ticks() as f32)
                .rem_euclid(1.0);
        }
        if *clip != chosen {
            *clip = chosen;
            // NOTE: chatty by design -- 5 dwarves, one line per clip switch. This line is the
            // real-binary instrument for 12.5 AC8: nothing below the asset can prove a clip was
            // ever chosen, because the headless tests have no animation plugin.
            eprintln!("gui dwarf {} clip {}", entity.id, chosen.label());
        }
    }
    // 12.5 AC7: a carried stone is drawn held, as a child of the dwarf. Both of its translation
    // writers skip it -- the spawn in `reconcile` only runs once, and `blend_entities` skips any
    // item that has a parent -- so this system is the only thing that places it while it is held.
    for (item, marker, drawn, parent) in &items {
        match (carried.get(&marker.0), parent) {
            // Picked up only once he is drawn at the cell: the sim lifts it the tick he reaches it,
            // a second before his body does. It then rises from where it is drawn to his hands.
            (Some(&dwarf), parent)
                if parent.map(ChildOf::parent) != Some(dwarf)
                    && !walking_in.contains_key(&dwarf) =>
            {
                if let (Some(held), Ok((_, _, dwarf_at, ..))) = (
                    mirror.0.items().find(|at| at.id == marker.0),
                    dwarves.get(dwarf),
                ) {
                    // The dwarf entity is scaled by `METRES_TO_CELLS` and a child inherits it,
                    // so the item's own scale is divided by it to stay its per-kind scale
                    // DRAWN.
                    let from = dwarf_at
                        .compute_affine()
                        .inverse()
                        .transform_point3(drawn.translation);
                    commands.entity(item).insert((
                        ChildOf(dwarf),
                        Transform::from_translation(from)
                            .with_scale(item_scale(held.kind) / METRES_TO_CELLS),
                        ItemMotion {
                            from,
                            to: CARRY_OFFSET,
                            elapsed: 0.0,
                        },
                    ));
                }
            }
            (None, Some(parent)) => {
                // Let go, once he is drawn on the cell the wire put it on (not his own wire cell,
                // which a dwarf already walking on has left): unparent and set it down from his
                // hands onto the cell.
                if let Some(at) = mirror.0.items().find(|at| at.id == marker.0)
                    && walking_in.get(&parent.parent()).is_none_or(|drawn| {
                        let cell = world_to_render(at.pos);
                        Vec2::new(drawn.x - cell.x, drawn.z - cell.z).length() <= DROP_REACH_CELLS
                    })
                {
                    let to = item_translation(at.pos, at.kind, item_stacks(&mirror.0)[&at.id]);
                    let from = dwarves
                        .get(parent.parent())
                        .map_or(to, |(_, _, dwarf_at, ..)| {
                            dwarf_at.transform_point(drawn.translation)
                        });
                    commands.entity(item).remove::<ChildOf>().insert((
                        Transform::from_translation(from).with_scale(item_scale(at.kind)),
                        ItemMotion {
                            from,
                            to,
                            elapsed: 0.0,
                        },
                    ));
                }
            }
            _ => {}
        }
    }
}

/// Where every dwarf's stride is held once a `--static-world` pause has landed, as a fraction of
/// one stride.
///
/// `WalkPhase` sums the distance DRAWN per frame, so it depends on frame timing: two captures of
/// the world frozen at the same tick froze each dwarf mid-stride at a different pose, and the
/// campfire stretched that difference into long shadows across the camp window. Holding one phase
/// makes the frozen pose a decision, like the frozen tick. NOTE: a quarter stride, not zero,
/// because zero everywhere is exactly what `drive_dwarf_walk` reports as a stalled walk.
const STATIC_WORLD_WALK_PHASE: f32 = 0.25;

pub fn hold_walk_phase_in_static_world(
    pause: Option<Res<crate::command::StaticWorldPause>>,
    mut phases: Query<&mut WalkPhase>,
) {
    if !pause.is_some_and(|pause| pause.landed()) {
        return;
    }
    for mut walk in &mut phases {
        walk.distance = STATIC_WORLD_WALK_PHASE * DWARF_WALK_STRIDE_METRES;
    }
}

/// Scene paths in `TreeVariant` order, served from the `embedded://` source.
///
/// The bytes live in `ingest::TREE_ASSETS`; this is the order `tree_scene` indexes by, and
/// `ingest::tree_asset_paths_match_the_loader` pins the two together.
/// The authored dwarf's scene, served from the same `embedded://` source as the pines.
/// Bytes in `ingest::DWARF_ASSET`.
pub const DWARF_SCENE_PATH: &str = "gltf/SM_VoxelDwarf_Miner01.glb";

/// Authored assets are modelled in METRES; render space is simulation CELLS at 1.6 m each.
/// The pines carried this as a bare 0.625 at their one call site; the dwarf is the second, so it
/// gets a name. A 1.20 m dwarf therefore draws 0.75 cells tall without any per-kind scale.
pub const METRES_TO_CELLS: f32 = 0.625;

/// Metres of ground the authored `Walk` clip covers in one cycle.
///
/// MEASURED off the exported clip, not chosen. Through stance the planted sole is momentarily
/// stationary in the world, so in an in-place clip it travels backward through body space at
/// exactly the ground speed; the stride is that travel over the thirteen stance frames.
///
/// Round 18's report rounds it to 0.493. The extra decimals are kept because this is a DIVISOR:
/// tracking the pinned sole with 0.493 leaves +0.018 mm of drift per frame, which is 0.43 mm a
/// cycle and accumulates into visible skate over a long walk. 0.4926 tracks it to zero.
pub const DWARF_WALK_STRIDE_METRES: f32 = 0.4926;

/// How fast a dwarf is DRAWN crossing the ground, in cells per second.
///
/// The wire says which cell he is in and nothing about how he gets there, and the blend used to
/// spread each change across one tick -- 1.6 m in 100 ms, 16 m/s for a 1.2 m figure. That made
/// the walk cycle 32.5 gait cycles a second, under two frames each, which aliased into a blur.
///
/// `sim-core` now rests `STEP_REST_TICKS` between steps, so a step is delivered about every 1.1 s.
/// Drawing him at 0.9 cells per second covers the 1.6 m in roughly that time, which is 1.45 m/s
/// and a readable cadence. He is never drawn anywhere he has not been delivered: this only
/// governs how long he takes to cross between two delivered cells.
///
/// It is also the cadence knob. 0.9 cells per second is 1.44 m/s over a 0.4926 m stride, so the
/// clip runs at 2.92 cycles a second against the 1.000 s cycle it was authored as. Playing it
/// slower instead would skate: the phase is locked to ground covered, so the only honest ways to
/// slow the legs are this speed (with `sim-core`'s `STEP_REST_TICKS` moved to match) or a longer
/// authored stride -- never the playback rate.
pub const DWARF_WALK_CELLS_PER_SECOND: f32 = 0.9;

/// Beyond this the dwarf is not walking, he has been moved -- a respawn, a slice change, a
/// teleport in a test. Walking him there would crawl him across the map; snap instead.
pub const DWARF_WALK_SNAP_CELLS: f32 = 2.5;

/// How close his drawn body must be to the cell the wire dropped a stone on for him to let go.
// NOTE: not exact, because a dwarf already walking on never stands on that cell at a frame
// boundary; a tenth of a cell is invisible at the carry offset.
const DROP_REACH_CELLS: f32 = 0.1;

/// The drawn walker keeps pace with the sim: the tick rate over Normal's 10 Hz (`simd` periods).
// NOTE: Paused keeps 1, so a trailing walker still catches up to his wire cell.
fn walk_speed_ratio(speed: protocol::Speed) -> f32 {
    match speed {
        protocol::Speed::Paused | protocol::Speed::Normal => 1.0,
        protocol::Speed::Fast => 5.0,
        protocol::Speed::Fast2x => 10.0,
        protocol::Speed::Fast4x => 20.0,
    }
}

pub const TREE_SCENE_PATHS: [&str; 4] = [
    "trees/SM_VoxelPine_Tree01.glb",
    "trees/SM_VoxelPine_Tree02.glb",
    "trees/SM_VoxelPine_Tree03.glb",
    "trees/SM_VoxelPine_Tree04R.glb",
];

/// Where the client reads its glTF scenes from — the shipped blobs, or a directory on disk.
///
/// `Disk` is the dev-only `--assets <dir>` path, and it exists so an authored asset can be
/// iterated on without a cross-compile. It is NEVER a default: absent the flag this resource is
/// `Embedded` and the binary behaves exactly as it does with no disk support at all.
///
/// NOT a compile-time stamp, which is the distinction that matters. `GUI_WORKSPACE_ROOT` and
/// `resolve_asset_root` were deleted for baking *this machine's* absolute Linux path into a binary
/// that gets copied to Windows (`build.rs:20-25`). Here the path arrives as an argument at run
/// time, and Bevy resolves it at run time too.
#[derive(Resource, Debug, Clone, PartialEq, Eq, Default)]
pub enum SceneSource {
    #[default]
    Embedded,
    Disk(PathBuf),
}

impl SceneSource {
    /// The `asset_server.load()` scheme for this source.
    ///
    /// Embedded scenes are served by `EmbeddedAssetRegistry` behind `embedded://`. Disk scenes are
    /// resolved relative to `AssetPlugin::file_path`, which is already the `--assets` directory, so
    /// they carry no scheme at all.
    pub fn prefix(&self) -> &'static str {
        match self {
            SceneSource::Embedded => "embedded://",
            SceneSource::Disk(_) => "",
        }
    }

    /// What the startup lines print after `source=`.
    ///
    /// This replaces a HARDCODED `source=embedded` that printed the same word whatever the client
    /// had actually read. A line that cannot report the other case is not an instrument — see
    /// 10.1's constant guard, which stayed green while the bench camera was rolled 110 degrees.
    pub fn label(&self) -> String {
        match self {
            SceneSource::Embedded => "embedded".to_string(),
            SceneSource::Disk(dir) => format!("disk:{}", dir.display()),
        }
    }
}

/// A bush as ONE mesh in cell units, origin at the cell FLOOR centre, with vertex colours: a green
/// block, plus four red berry dots on a ripe one. One mesh per state, so ~3k bushes at 256^2 are
/// two batches. Plain primitives (13.9: no art rounds).
fn bush_mesh(state: PlantState) -> Mesh {
    let linear = |color: bevy::prelude::Color| {
        let c = color.to_linear();
        [c.red, c.green, c.blue, c.alpha]
    };
    let part = |centre: Vec3, size: Vec3, color: [f32; 4]| {
        let mesh = Mesh::from(Cuboid::new(size.x, size.y, size.z)).translated_by(centre);
        let count = mesh.count_vertices();
        mesh.with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![color; count])
    };
    let leaf = linear(bush_color());
    match state {
        PlantState::Growing => part(Vec3::new(0.0, 0.13, 0.0), Vec3::new(0.34, 0.26, 0.34), leaf),
        PlantState::Ripe => {
            let mut mesh = part(Vec3::new(0.0, 0.18, 0.0), Vec3::new(0.5, 0.36, 0.5), leaf);
            let berry = linear(bush_berry_color());
            for (dx, dz) in [(-0.17, -0.17), (0.17, -0.17), (-0.17, 0.17), (0.17, 0.17)] {
                mesh.merge(&part(Vec3::new(dx, 0.36, dz), Vec3::splat(0.13), berry))
                    .expect("both parts carry the same attributes");
            }
            mesh
        }
    }
}

pub fn setup_projection_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    // Same `Option<Res<..>>` shape as the AssetServer: `Assets<AnimationGraph>` only exists
    // once Bevy's animation plugin is in the app, and the headless tests build without it.
    animation_graphs: Option<ResMut<Assets<AnimationGraph>>>,
    asset_server: Option<Res<AssetServer>>,
    // Same `Option<Res<..>>` shape as the AssetServer above, and for the same reason: every
    // MinimalPlugins test builds an app without it and must still run.
    scene_source: Option<Res<SceneSource>>,
) {
    let scene_source = scene_source.as_deref().cloned().unwrap_or_default();
    let prefix = scene_source.prefix();
    let cube = meshes.add(Mesh::from(Cuboid::default()));
    let snow_cap_mesh = meshes.add(snow_cap_mesh());
    let mark_mesh = meshes.add(Mesh::from(Cuboid::new(1.02, 0.08, 1.02)));
    let bush_ripe_mesh = meshes.add(bush_mesh(PlantState::Ripe));
    let bush_growing_mesh = meshes.add(bush_mesh(PlantState::Growing));
    let terrain = TERRAIN_SLOTS.map(|slot| {
        std::array::from_fn(|level| {
            materials.add(terrain_standard_material(rim_dissolved_color(
                slot.base_color(),
                level,
            )))
        })
    });
    commands.insert_resource(ProjectionAssets {
        cube,
        snow_cap_mesh,
        mark_mesh,
        terrain,
        dwarf: materials.add(entity_standard_material(EntityKind::Dwarf)),
        torch: materials.add(entity_standard_material(EntityKind::Torch)),
        campfire: materials.add(entity_standard_material(EntityKind::Campfire)),
        debris: materials.add(terrain_standard_material(debris_color())),
        dig_mark: materials.add(terrain_standard_material(designation_color(
            DesignationKind::Dig,
        ))),
        channel_mark: materials.add(terrain_standard_material(designation_color(
            DesignationKind::Channel,
        ))),
        cut_mark: materials.add(terrain_standard_material(designation_color(
            DesignationKind::Cut,
        ))),
        wood_item: materials.add(terrain_standard_material(wood_item_color())),
        berry_item: materials.add(terrain_standard_material(berry_item_color())),
        zone_mark: materials.add(terrain_standard_material(zone_color())),
        // A marked bush: the same white material plus an amber glow, so the leaf and berry
        // vertex colours still read and every marked bush of a state batches.
        bush_marked: materials.add(StandardMaterial {
            emissive: forage_mark_color().to_linear() * 0.5,
            ..terrain_standard_material(bevy::prelude::Color::WHITE)
        }),
        bush: materials.add(terrain_standard_material(bevy::prelude::Color::WHITE)),
        bush_ripe_mesh,
        bush_growing_mesh,
        hover_highlight: materials.add(terrain_standard_material(hover_highlight_color())),
        trees: asset_server.as_ref().map_or_else(
            || std::array::from_fn(|_| Handle::default()),
            |asset_server| {
                TREE_SCENE_PATHS.map(|path| asset_server.load(format!("{prefix}{path}#Scene0")))
            },
        ),
        // Same fallback, and it is load-bearing: every MinimalPlugins test runs without an
        // AssetServer and must get Handle::default() rather than panicking.
        dwarf_scene: asset_server
            .as_ref()
            .map_or_else(Handle::default, |asset_server| {
                asset_server.load(format!("{prefix}{DWARF_SCENE_PATH}#Scene0"))
            }),
        // Clips are bound BY NAME. The exporter writes actions in name order (`Carry, Dig,
        // Walk`), so `#Animation0` is only `Walk` while Walk is the sole clip. The names come
        // from the embedded GLB's JSON chunk, in array order, and each one loads the
        // `Animation(i)` of its own index. NOTE: the names are read from the EMBEDDED bytes, so
        // `--assets <dir>` pointing at a GLB with a different clip order would bind wrongly.
        dwarf_walk: match (asset_server.as_ref(), animation_graphs) {
            (Some(asset_server), Some(mut graphs)) => {
                let names = crate::ingest::dwarf_clip_summary();
                let load = |wanted: &str| -> Option<Handle<AnimationClip>> {
                    let label = crate::ingest::dwarf_clip_label(&names, wanted)?;
                    Some(asset_server.load(format!("{prefix}{DWARF_SCENE_PATH}#{label}")))
                };
                let (walk, dig, carry, cut) =
                    (load("Walk"), load("Dig"), load("Carry"), load("Cut"));
                let present = [walk.clone(), dig.clone(), carry.clone(), cut.clone()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>();
                let (graph, nodes) = AnimationGraph::from_clips(present);
                let mut nodes = nodes.into_iter();
                let mut take = |clip: Option<Handle<AnimationClip>>| {
                    clip.map(|clip| ClipNode {
                        node: nodes.next().expect("one graph node per loaded clip"),
                        clip,
                    })
                };
                // `present` is in Walk, Dig, Carry, Cut order, so the nodes come out in that order too.
                let (walk, dig, carry, cut) = (take(walk), take(dig), take(carry), take(cut));
                walk.map(|walk| DwarfClips {
                    graph: graphs.add(graph),
                    walk,
                    dig,
                    carry,
                    cut,
                })
            }
            _ => None,
        },
    });
}

/// The draw offset an entity kind needs on top of its cell position.
///
/// Cube kinds are drawn at the cell CENTRE, which is right for a unit cube. The authored dwarf
/// conforms to the asset contract's `min Y = 0`, so its origin is its feet and it must sit on the
/// cell FLOOR instead.
///
/// This exists as a function, and not as a term at the spawn site, because the spawn is NOT the
/// only writer of a dwarf's translation: `apply_entity_blending` overwrites it on every frame
/// after. Applying the drop only at the spawn left the dwarf correctly placed for exactly one
/// frame and levitating half a cell -- two thirds of his own height -- from the next one on. Wolf
/// saw it from the seat; no test here did. `item_translation` carries the same warning for items
/// and for the same reason.
pub fn entity_draw_offset(kind: EntityKind) -> Vec3 {
    match kind {
        EntityKind::Dwarf => -Vec3::Y * 0.5,
        _ => Vec3::ZERO,
    }
}

/// The yaw an entity should be drawn at, or `None` to HOLD the rotation it already carries.
///
/// `None` is what makes "hold the last direction" free: a stationary dwarf keeps the rotation
/// already on his `Transform`, so no per-entity facing state has to exist anywhere. The Transform
/// IS the memory.
///
/// Derived from the two wire positions the blend already reads, so facing never becomes wire state
/// (AD-16). `astar_neighbours` is four-directional, so this is four yaws, not arbitrary angles.
///
/// Cube kinds always get `None`. A cube has no front, and a torch that swung to face its own
/// flicker would be a change nobody asked for.
pub fn entity_draw_rotation(
    kind: EntityKind,
    previous: Option<[i32; 3]>,
    current: [i32; 3],
) -> Option<bevy::prelude::Quat> {
    if kind != EntityKind::Dwarf {
        return None;
    }
    let delta = world_to_render(current) - world_to_render(previous?);
    // Yaw only: a dwarf walking up a ramp must not pitch forward.
    let heading = Vec3::new(delta.x, 0.0, delta.z);
    if heading.length_squared() <= f32::EPSILON {
        return None;
    }
    // The authored model faces glTF -Z, which is Bevy's forward, so `looking_to` IS the yaw.
    Some(Transform::default().looking_to(heading, Vec3::Y).rotation)
}

/// Keeps one presentation-only hover slab in lockstep with the latest camera pick.
pub fn sync_hover_highlight(
    mut commands: Commands,
    picked: Res<crate::pick::PickedTile>,
    assets: Option<Res<ProjectionAssets>>,
    highlights: Query<(BevyEntity, &HoverHighlight)>,
) {
    if let Some(cell) = picked.0 {
        let position = cell.tile;
        let normal = cell.face.normal();
        if let Some((entity, _)) = highlights.iter().next() {
            commands.entity(entity).insert((
                HoverHighlight(position),
                Transform::from_translation(world_to_render(position) + normal * 0.55)
                    .with_rotation(bevy::prelude::Quat::from_rotation_arc(Vec3::Y, normal)),
            ));
        } else if let Some(assets) = assets {
            commands.spawn((
                HoverHighlight(position),
                Transform::from_translation(world_to_render(position) + normal * 0.55)
                    .with_rotation(bevy::prelude::Quat::from_rotation_arc(Vec3::Y, normal)),
                Mesh3d(assets.mark_mesh.clone()),
                MeshMaterial3d(assets.hover_highlight.clone()),
                ClientLocal,
            ));
        }
    } else {
        for (entity, _) in highlights.iter() {
            commands.entity(entity).despawn();
        }
    }
}

/// Rebuilds the deliberately small preview set from the same single-z rect helper used on wire.
#[allow(clippy::too_many_arguments)]
pub fn sync_drag_preview(
    mut commands: Commands,
    anchor: Res<DragAnchor>,
    drag_mode: Res<DragMode>,
    picked: Res<PickedTile>,
    mirror: Res<crate::ingest::MirrorResource>,
    slice: Res<SliceLevel>,
    assets: Option<Res<ProjectionAssets>>,
    previews: Query<BevyEntity, With<DragPreview>>,
    mut preview_cells_cache: ResMut<DragPreviewCells>,
) {
    let (Some(anchor), Some(assets)) = (anchor.0, assets) else {
        if preview_cells_cache.0.take().is_some() {
            for entity in &previews {
                commands.entity(entity).despawn();
            }
        }
        return;
    };
    // A drag stays live across frames whose ray misses terrain — cursor over sky, over a gap,
    // past the world edge. Despawning the whole preview on those frames left the boss dragging
    // BLIND while the drag went on committing on release; keep the last rect standing and let the
    // next frame that hits something update it.
    let Some(release) = picked.0 else {
        return;
    };
    let mode = drag_mode.0.unwrap_or(DesignateMode::None);
    // The preview is built from THE SAME functions the release path sends, so what is on screen
    // is what goes on the wire — the property that was missing when two inert modes previewed a
    // full rect and designated nothing.
    let cells = preview_cells(&mirror.0, slice.level(), anchor, release, mode);
    if preview_cells_cache.0.as_deref() == Some(cells.as_slice()) {
        return;
    }
    for entity in &previews {
        commands.entity(entity).despawn();
    }
    for tile in &cells {
        let (transform, material) =
            preview_appearance(mode, &mirror.0, *tile, slice.level(), &assets);
        commands.spawn((
            DragPreview(*tile),
            transform,
            Mesh3d(assets.mark_mesh.clone()),
            MeshMaterial3d(material),
            ClientLocal,
        ));
    }
    preview_cells_cache.0 = Some(cells);
}

/// Exactly the cells the release will designate, for the mode that will commit.
///
/// Dig and clear keep AC4's single-z rect at the cells the ray hit; channel and stockpile follow
/// the ground. Both branches then drop whatever the sim would refuse, so the preview never
/// promises a mark that cannot appear. Cut and forage are the exception: the whole rect, so the
/// box shows.
fn preview_cells(
    mirror: &Mirror,
    level: i32,
    anchor: PickedCell,
    release: PickedCell,
    mode: DesignateMode,
) -> Vec<[i32; 3]> {
    match mode {
        // Forage follows the ground too (13.9 seat run 2), and lights the ripe bushes on it.
        DesignateMode::Channel | DesignateMode::Stockpile | DesignateMode::Forage => {
            client_core::surface_targets(
                mirror,
                level,
                designation_target(mirror, anchor, mode),
                designation_target(mirror, release, mode),
            )
            .into_iter()
            .filter(|tile| sim_will_keep(mirror, *tile, mode))
            .collect()
        }
        _ => {
            // Cut's single level is the cut-target level, the one the release sends.
            let z = match mode {
                DesignateMode::Cut => designation_target(mirror, anchor, mode)[2],
                _ => anchor.tile[2],
            };
            let rect = client_core::rect_on_level(
                (anchor.tile[0], anchor.tile[1]),
                (release.tile[0], release.tile[1]),
                z,
            );
            (rect.min[1]..=rect.max[1])
                .flat_map(|y| (rect.min[0]..=rect.max[0]).map(move |x| [x, y, rect.min[2]]))
                .filter(|tile| sim_will_keep(mirror, *tile, mode))
                .collect()
        }
    }
}

/// Whether the sim would KEEP a designation of this mode at this cell.
///
/// Mirrors the two filters in `sim-core`'s command handling: dig keeps `Tile::Solid` and
/// `Tile::Ramp` (never a tree; 12.10), channel and stockpile keep standable cells off a fire (a
/// channel not over a tree or below z 2), and both drop the remainder in silence.
fn sim_will_keep(mirror: &Mirror, tile: [i32; 3], mode: DesignateMode) -> bool {
    let on_emitter = |at| {
        mirror.entities().any(|entity| {
            matches!(entity.kind, EntityKind::Torch | EntityKind::Campfire) && entity.pos == at
        })
    };
    match mode {
        DesignateMode::Dig => {
            matches!(mirror.tile(tile), Some(Tile::Solid(_) | Tile::Ramp(_)))
                && !crate::designate::is_tree_tile(mirror, tile)
                && !on_emitter([tile[0], tile[1], tile[2] + 1])
        }
        // 12.10b: a channel is also refused on an emitter's tile and below z 2 (D2, D3), and (as
        // since 12.7) over a tree.
        DesignateMode::Channel => {
            client_core::is_standable(mirror, tile)
                && tile[2] >= 2
                && !crate::designate::is_tree_tile(mirror, [tile[0], tile[1], tile[2] - 1])
                && !on_emitter(tile)
        }
        // The sim keeps `is_walkable` cells: standable and not an emitter's tile.
        DesignateMode::Stockpile => client_core::is_standable(mirror, tile) && !on_emitter(tile),
        // Cut and forage preview the WHOLE box (12.8 §2); `preview_appearance` tells the trees
        // (bushes) they will mark from the rest. Clear removes rather than designates; there is
        // nothing for the sim to filter.
        DesignateMode::Cut | DesignateMode::Forage | DesignateMode::Clear | DesignateMode::None => {
            true
        }
    }
}

/// Where a pending drag tile will sit, and what it will look like, IN THE MODE THAT WILL COMMIT.
/// Task 4 requires the preview to sit where the committed marks will sit, so each arm mirrors the
/// matching arm of `designation_mark_transform` / `zone_mark_transform` rather than assuming dig.
/// Clear commits nothing, so it keeps the neutral hover material at the dig height.
fn preview_appearance(
    mode: DesignateMode,
    mirror: &Mirror,
    tile: [i32; 3],
    level: i32,
    assets: &ProjectionAssets,
) -> (Transform, Handle<StandardMaterial>) {
    let [x, y, _] = tile;
    match mode {
        DesignateMode::Dig => (
            slab_transform([x, y, dig_mark_level(mirror, tile, level)], 0.54),
            assets.dig_mark.clone(),
        ),
        DesignateMode::Channel => (
            channel_slab(mirror, tile, level),
            assets.channel_mark.clone(),
        ),
        DesignateMode::Stockpile => (slab_transform(tile, -0.46), assets.zone_mark.clone()),
        // The way cut lights the trees it will catch: a RIPE bush (the only kind the sim marks,
        // Q12) is lit in the berry red; a growing one and every other cell of the box wear the
        // plain hover slab, so the box's size shows over open ground.
        DesignateMode::Forage => (
            slab_transform(tile, -0.46),
            if mirror.plant(tile) == Some(PlantState::Ripe) {
                assets.berry_item.clone()
            } else {
                assets.hover_highlight.clone()
            },
        ),
        // The cut preview sits where the committed mark will: at the trunk base's floor, and it
        // lights a foliage tile at its own level too, so the whole tree it catches reads. Every
        // other cell of the box is a plain hover slab, so the box's size shows over open ground.
        DesignateMode::Cut => (
            slab_transform(tile, -0.46),
            if crate::designate::is_tree_tile(mirror, tile) {
                assets.cut_mark.clone()
            } else {
                assets.hover_highlight.clone()
            },
        ),
        DesignateMode::None | DesignateMode::Clear => (
            slab_transform([x, y, dig_mark_level(mirror, tile, level)], 0.54),
            assets.hover_highlight.clone(),
        ),
    }
}

fn terrain_standard_material(base_color: bevy::prelude::Color) -> StandardMaterial {
    StandardMaterial {
        base_color,
        perceptual_roughness: 0.9,
        ..Default::default()
    }
}

impl ProjectionAssets {
    /// The materials that carry an emissive glow, paired with the light whose colour they take.
    ///
    /// Toggling a source off must black these too. The emissive is baked at spawn from
    /// `light_properties`, so a "campfire off" frame otherwise still shows the campfire GLOWING —
    /// the residual emitter Wolf found on the vehicle with every toggle off. A point light and an
    /// emissive face are two different things the same source owns; the instrument has to switch
    /// both or it answers the wrong question.
    pub fn emissive_materials(&self) -> [(protocol::LightKind, Handle<StandardMaterial>); 2] {
        [
            (protocol::LightKind::Torch, self.torch.clone()),
            (protocol::LightKind::Campfire, self.campfire.clone()),
        ]
    }
}

fn entity_standard_material(kind: EntityKind) -> StandardMaterial {
    let mut material = StandardMaterial {
        base_color: entity_appearance(kind).color,
        perceptual_roughness: 0.75,
        ..Default::default()
    };
    if let Some(light) = entity_light_kind(kind) {
        material.emissive = light_properties(light).color.to_linear();
    }
    material
}

fn entity_light_kind(kind: EntityKind) -> Option<protocol::LightKind> {
    match kind {
        EntityKind::Dwarf => None,
        EntityKind::Torch => Some(protocol::LightKind::Torch),
        EntityKind::Campfire => Some(protocol::LightKind::Campfire),
    }
}

fn point_light(kind: protocol::LightKind) -> PointLight {
    let properties = light_properties(kind);
    PointLight {
        color: properties.color,
        intensity: properties.intensity,
        range: properties.range,
        // NOTE: only the campfire casts point-light shadows; each additional emitter costs six
        // cube-map faces, and this story's measured defect is confined to the campfire.
        shadow_maps_enabled: matches!(kind, protocol::LightKind::Campfire),
        ..Default::default()
    }
}

pub fn is_exposed(mirror: &Mirror, position: [i32; 3]) -> bool {
    // Ramps are terrain: drawn and occluding, exactly as the AC13 oracle counts them.
    if !matches!(mirror.tile(position), Some(Tile::Solid(_) | Tile::Ramp(_))) {
        return false;
    }
    NEIGHBOURS.into_iter().any(|delta| {
        let neighbour = [
            position[0] + delta[0],
            position[1] + delta[1],
            position[2] + delta[2],
        ];
        !matches!(mirror.tile(neighbour), Some(Tile::Solid(_) | Tile::Ramp(_)))
    })
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct SubdividedTerrainStats {
    entities: usize,
    chunks: usize,
    triangles: usize,
    /// Coarse cells that reached a mesh. This is the number the shipped path reports as
    /// "projected N terrain cubes", kept comparable across both paths on purpose.
    cells: usize,
    /// Fine faces before the greedy merge. Triangles are partition-dependent -- chunk and rim
    /// splits inflate them -- so they cannot answer "is this the same surface as the bench's".
    /// The face count can: it is exactly what the offline oracle counts, and any hole in the
    /// fine surface shows up here as a shortfall.
    faces: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct MeshKey {
    chunk: [i32; 3],
    slot: usize,
    rim: usize,
    axis: usize,
    sign: i32,
    plane: i32,
}

#[derive(Default)]
struct ChunkMesh {
    masks: BTreeMap<MeshKey, BTreeSet<(i32, i32)>>,
    cells: BTreeSet<[i32; 3]>,
}

/// The coarse cell a run of fine faces belongs to, resolved once rather than per face.
struct FaceOwner {
    chunk: [i32; 3],
    slot: usize,
    rim: usize,
}

impl FaceOwner {
    fn new(mirror: &Mirror, position: [i32; 3]) -> Self {
        Self {
            chunk: chunk_of(position),
            slot: terrain_slot_at(mirror, position) as usize,
            rim: rim_level(position, mirror.dims()),
        }
    }
}

/// Whether a neighbouring cell hides the face that points at it.
///
/// The subdivided mesher asked the DRAWN set this question, which is a different question: a
/// solid cell that nothing exposes is absent from the draw set, so its neighbour emitted a face
/// buried inside the rock. On the real world that was 48,952 of 110,094 submitted faces — 44%,
/// in the very path built to demonstrate that a fine surface is cheaper than whole cubes. The
/// slice half matters too: nothing above the cut is drawn, so rock above it cannot occlude.
fn occludes(mirror: &Mirror, position: [i32; 3], level: i32) -> bool {
    position[2] <= level && matches!(mirror.tile(position), Some(Tile::Solid(_) | Tile::Ramp(_)))
}

/// Visibility as the TERRAIN draw set must see it, for the same reason `occludes_terrain` exists
/// one level down.
///
/// `is_visible_at_slice` keeps a cell only if something beside it is not solid. A mesh-drawn tree
/// cell IS solid, so the ground directly under a trunk, ringed by rock, is judged hidden and never
/// reaches `build_chunk_meshes` at all -- and a cell that never enters that loop emits nothing,
/// whatever the face-emission decisions inside it say. The tree mesh draws no terrain, so the top
/// of that cell, the ground the trunk stands on, is drawn by nothing and reads as sky.
///
/// This is the SAME defect `occludes_terrain` closed, one level up in what FEEDS the mesher, which
/// is why fixing the emission decisions alone left holes behind. Measured on the real world before
/// this fix: 232 owed faces absent, and every single one on a cell missing from the draw set.
fn is_visible_to_terrain_at_slice(
    mirror: &Mirror,
    position: [i32; 3],
    level: i32,
    cover: &TreeCover,
) -> bool {
    if position[2] > level {
        return false;
    }
    if !matches!(mirror.tile(position), Some(Tile::Solid(_) | Tile::Ramp(_))) {
        return false;
    }
    if position[2] == level {
        return true;
    }
    NEIGHBOURS.into_iter().any(|delta| {
        let neighbour = [
            position[0] + delta[0],
            position[1] + delta[1],
            position[2] + delta[2],
        ];
        !matches!(mirror.tile(neighbour), Some(Tile::Solid(_) | Tile::Ramp(_)))
            || is_mesh_drawn_tree(mirror, neighbour, cover)
    })
}

/// Occlusion as the TERRAIN mesher must see it. A mesh-drawn tree cell is drawn by its own mesh
/// and is skipped outright by `build_chunk_meshes`, so it can hide nothing on the terrain's
/// behalf: counting it as an occluder drops a face that then NOTHING emits, and the camera sees
/// straight through to the sky. `occludes` alone answers only "is this cell solid", which is why
/// the hole survived -- and why it appeared only at `--subdiv > 1`, the coarse path drawing every
/// cell as a complete `Cuboid` that culls nothing.
fn occludes_terrain(mirror: &Mirror, position: [i32; 3], level: i32, cover: &TreeCover) -> bool {
    occludes(mirror, position, level) && !is_mesh_drawn_tree(mirror, position, cover)
}

/// Fine column heights inside one coarse cell, in fine voxels, or `None` for a full cube.
///
/// This is the snowfield heightfield `scripts/bench/resolution_bench.py` measures: a cell whose
/// top is drawn carries coherent relief, every other cell is solid to its ceiling. Both sides pin
/// the same `detail_depth` vector, which is what makes "one rule" a test rather than a comment.
fn column_heights(
    mirror: &Mirror,
    position: [i32; 3],
    subdiv: i32,
    level: i32,
) -> Option<Vec<i32>> {
    let above = [position[0], position[1], position[2] + 1];
    // Foliage keeps the shipped whole-cube path, so it is never carved -- and therefore never
    // uncovers a neighbour either. Carving it emitted faces on the rock behind an opaque cube,
    // and made 9 tree trunks fully enclosed by their own crown look like exposed surface.
    // DELIBERATELY plain `occludes`, not `occludes_terrain`. `None` here means "do not carve,
    // draw the full cube", which is the hole-FREE answer. Routing this decision through the
    // tree-aware occluder made cells under a mesh tree carry detail pits instead of a solid top
    // and measured 1,370 NEW interior-sky pixels at the world edges against a 2-pixel noise
    // floor -- more holes, not fewer. The tree-aware occluder belongs on the face-EMISSION
    // decisions below, where suppressing a face is what leaves nothing drawn.
    if subdiv == 1 || occludes(mirror, above, level) || is_tree_foliage(mirror, position) {
        return None;
    }
    let plane = (position[2] + 1) * subdiv;
    let material = terrain_material(mirror, position);
    let mut heights = Vec::with_capacity((subdiv * subdiv) as usize);
    for du in 0..subdiv {
        for dv in 0..subdiv {
            heights.push(
                subdiv
                    - material_detail_depth(
                        material,
                        plane,
                        position[0] * subdiv + du,
                        position[1] * subdiv + dv,
                        subdiv,
                    ),
            );
        }
    }
    Some(heights)
}

fn column_height(heights: Option<&Vec<i32>>, du: i32, dv: i32, subdiv: i32) -> i32 {
    heights.map_or(subdiv, |heights| heights[(du * subdiv + dv) as usize])
}

#[allow(clippy::too_many_arguments)]
fn push_face(
    chunks: &mut BTreeMap<[i32; 3], ChunkMesh>,
    owner: &FaceOwner,
    cell: [i32; 3],
    axis: usize,
    sign: i32,
    plane: i32,
    u: i32,
    v: i32,
    targets: Option<&BTreeSet<[i32; 3]>>,
) {
    // A cell's faces can be attributed to a NEIGHBOUR's chunk (the carve-uncovered branch), so a
    // partial rebuild has to process cells outside the chunks it is rebuilding and then discard
    // what lands elsewhere. Dropping here rather than at the call site keeps that one rule in
    // one place.
    if targets.is_some_and(|targets| !targets.contains(&owner.chunk)) {
        return;
    }
    let mesh = chunks.entry(owner.chunk).or_default();
    mesh.masks
        .entry(MeshKey {
            chunk: owner.chunk,
            slot: owner.slot,
            rim: owner.rim,
            axis,
            sign,
            plane,
        })
        .or_default()
        .insert((u, v));
    mesh.cells.insert(cell);
}

/// Builds the opt-in fine terrain from the client mirror. The coarse cells are still the only
/// authority: every fine face begins with the same visible-cell set the shipped cube path uses.
///
/// The chunks a set of changed cells can alter.
///
/// A changed cell alters its own faces and those of its six neighbours — the neighbour's face
/// toward it appears or disappears, and a change to its top exposure changes which of its
/// neighbours its pit uncovers. Nothing further away can move.
/// `the_dirty_chunk_set_covers_every_chunk_a_change_can_alter` checks that claim by diffing two
/// whole-world builds rather than by re-deriving it.
fn dirty_chunks(dirty_tiles: &[[i32; 3]]) -> BTreeSet<[i32; 3]> {
    // TWO steps, not one, and the second step is not padding. Digging a cell changes whether its
    // face NEIGHBOURS are drawn at all; a newly drawn neighbour then emits faces attributed to
    // ITS neighbours, which is two cells from the dug one. A one-step set is faithful for the
    // chunks it names (`partial_rebuild_matches_the_whole_world_build` still passed) and simply
    // misses chunks, so the rebuild leaves stale geometry behind rather than building it wrong --
    // invisible to any fixture too thin to put a chunk seam two cells from a dug cell.
    let mut cells = BTreeSet::new();
    for position in dirty_tiles {
        cells.insert(*position);
        for delta in NEIGHBOURS {
            cells.insert([
                position[0] + delta[0],
                position[1] + delta[1],
                position[2] + delta[2],
            ]);
        }
    }
    let mut targets = BTreeSet::new();
    for position in &cells {
        targets.insert(chunk_of(*position));
        for delta in NEIGHBOURS {
            targets.insert(chunk_of([
                position[0] + delta[0],
                position[1] + delta[1],
                position[2] + delta[2],
            ]));
        }
    }
    targets
}

/// Whether processing this cell could put a face in any of `targets`.
///
/// A cell emits faces owned by itself and, where its pit uncovers one, by a side neighbour. So
/// the cells that can contribute to a chunk are the ones in it plus the ones one step outside its
/// boundary — no further. This is what makes a partial rebuild produce byte-identical chunks to a
/// whole-world one, which `partial_rebuild_matches_the_whole_world_build` asserts directly.
fn touches_chunks(position: [i32; 3], targets: &BTreeSet<[i32; 3]>) -> bool {
    if targets.contains(&chunk_of(position)) {
        return true;
    }
    NEIGHBOURS.into_iter().any(|delta| {
        let neighbour = [
            position[0] + delta[0],
            position[1] + delta[1],
            position[2] + delta[2],
        ];
        targets.contains(&chunk_of(neighbour))
    })
}

fn chunk_of(position: [i32; 3]) -> [i32; 3] {
    [
        position[0] / TERRAIN_CHUNK_EDGE,
        position[1] / TERRAIN_CHUNK_EDGE,
        position[2] / TERRAIN_CHUNK_EDGE,
    ]
}

/// Emits every fine face the drawn coarse cells produce, grouped by chunk.
///
/// Split out of the spawning pass so it can be counted without a renderer: the mesher shipped
/// with no numeric oracle at all — the only test asserted entity presence and handle equality —
/// which is why the buried-face, hash and cross-cell-connector defects were all shippable.
fn build_chunk_meshes(
    mirror: &Mirror,
    positions: &[[i32; 3]],
    subdiv: i32,
    level: i32,
    targets: Option<&BTreeSet<[i32; 3]>>,
    cover: &TreeCover,
) -> BTreeMap<[i32; 3], ChunkMesh> {
    let mut chunks = BTreeMap::<[i32; 3], ChunkMesh>::new();
    for &position in positions {
        if is_mesh_drawn_tree(mirror, position, cover) {
            continue;
        }
        if targets.is_some_and(|targets| !touches_chunks(position, targets)) {
            continue;
        }
        let owner = FaceOwner::new(mirror, position);
        let own = column_heights(mirror, position, subdiv, level);

        let above = [position[0], position[1], position[2] + 1];
        if !occludes_terrain(mirror, above, level, cover) {
            // Settled snow is PAINT on the top faces here, not the shipped path's separate slab.
            // A slab is cell-scale: it sits at the coarse cell top while the fine surface is a
            // pit deeper, it covers 102% of the cell so it hides 17.9% of the very detail this
            // path exists to draw, and it is `ClientLocal`, so it is not a tile and cannot be
            // dug -- which read as big plates lying on top of everything that nothing could
            // touch. As a material on the real surface it follows every fine column exactly,
            // hides nothing, adds no geometry, and costs 8,145 fewer entities.
            let top = if has_snow_cap(mirror, position) {
                FaceOwner {
                    chunk: owner.chunk,
                    slot: TerrainSlot::SnowCap as usize,
                    rim: owner.rim,
                }
            } else {
                FaceOwner {
                    chunk: owner.chunk,
                    slot: owner.slot,
                    rim: owner.rim,
                }
            };
            for du in 0..subdiv {
                for dv in 0..subdiv {
                    let plane = position[2] * subdiv + column_height(own.as_ref(), du, dv, subdiv);
                    let (u, v) = (position[0] * subdiv + du, position[1] * subdiv + dv);
                    push_face(&mut chunks, &top, position, 2, 1, plane, u, v, targets);
                }
            }
        }
        let under = [position[0], position[1], position[2] - 1];
        if !occludes_terrain(mirror, under, level, cover) {
            let plane = position[2] * subdiv;
            for du in 0..subdiv {
                for dv in 0..subdiv {
                    let (u, v) = (position[0] * subdiv + du, position[1] * subdiv + dv);
                    push_face(&mut chunks, &owner, position, 2, -1, plane, u, v, targets);
                }
            }
        }

        for (axis, sign) in [(0usize, -1i32), (0, 1), (1, -1), (1, 1)] {
            let mut neighbour = position;
            neighbour[axis] += sign;
            let solid = occludes_terrain(mirror, neighbour, level, cover);
            let other = solid
                .then(|| column_heights(mirror, neighbour, subdiv, level))
                .flatten();
            // Only paid for when this cell's pit actually uncovers the neighbour.
            let mut neighbour_owner = None;
            let plane = (position[axis] + i32::from(sign > 0)) * subdiv;
            let near = if sign > 0 { subdiv - 1 } else { 0 };
            let far = if sign > 0 { 0 } else { subdiv - 1 };
            for step in 0..subdiv {
                let (du, dv) = if axis == 0 {
                    (near, step)
                } else {
                    (step, near)
                };
                let top = column_height(own.as_ref(), du, dv, subdiv);
                let floor = if solid {
                    let (odu, odv) = if axis == 0 { (far, step) } else { (step, far) };
                    column_height(other.as_ref(), odu, odv, subdiv)
                } else {
                    0
                };
                let (low, high, face_sign, cell) = if top > floor {
                    (floor, top, sign, position)
                } else if is_mesh_drawn_tree(mirror, neighbour, cover) {
                    // A MESHED tree cell is carried by its one mesh, never by the terrain mesher.
                    // A tree cell no mesh carries is ordinary terrain here and must not be
                    // skipped, or the fallback would be as invisible as the hole it closes.
                    continue;
                } else {
                    // The NEIGHBOUR's face, uncovered by this cell's pit. It can be buried at
                    // the coarse scale and so absent from `positions` altogether, in which case
                    // nothing else in this pass would ever emit it.
                    (top, floor, -sign, neighbour)
                };
                if low >= high {
                    continue;
                }
                let owner = if cell == position {
                    &owner
                } else {
                    neighbour_owner.get_or_insert_with(|| FaceOwner::new(mirror, neighbour))
                };
                for fine in low..high {
                    let (u, v) = if axis == 0 {
                        (position[1] * subdiv + step, position[2] * subdiv + fine)
                    } else {
                        (position[2] * subdiv + fine, position[0] * subdiv + step)
                    };
                    push_face(
                        &mut chunks,
                        owner,
                        cell,
                        axis,
                        face_sign,
                        plane,
                        u,
                        v,
                        targets,
                    );
                }
            }
        }

        if let Some(heights) = own.as_ref() {
            for du in 0..subdiv {
                for dv in 0..subdiv {
                    let top = heights[(du * subdiv + dv) as usize];
                    for (step_u, step_v, axis) in [(1, 0, 0usize), (0, 1, 1usize)] {
                        let (nu, nv) = (du + step_u, dv + step_v);
                        if nu >= subdiv || nv >= subdiv {
                            continue;
                        }
                        let other = heights[(nu * subdiv + nv) as usize];
                        if top == other {
                            continue;
                        }
                        let sign = if top > other { 1 } else { -1 };
                        let plane = if axis == 0 {
                            position[0] * subdiv + du + 1
                        } else {
                            position[1] * subdiv + dv + 1
                        };
                        for fine in top.min(other)..top.max(other) {
                            let (u, v) = if axis == 0 {
                                (position[1] * subdiv + dv, position[2] * subdiv + fine)
                            } else {
                                (position[2] * subdiv + fine, position[0] * subdiv + du)
                            };
                            push_face(
                                &mut chunks,
                                &owner,
                                position,
                                axis,
                                sign,
                                plane,
                                u,
                                v,
                                targets,
                            );
                        }
                    }
                }
            }
        }
    }

    chunks
}

/// Spawns the fine terrain, either whole or for just the chunks in `targets`.
///
/// `targets` is what keeps a dig cheap. Rebuilding the world for one changed tile is correct but
/// unbounded, and it stopped the client dead for the length of a mesh build on every dug tile --
/// which, since a dwarf digs continuously, meant every other dwarf froze for the whole job.
#[allow(clippy::too_many_arguments)]
fn spawn_subdivided_terrain(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    assets: &ProjectionAssets,
    mirror: &Mirror,
    positions: &[[i32; 3]],
    subdiv: u32,
    level: i32,
    targets: Option<&BTreeSet<[i32; 3]>>,
    cover: &TreeCover,
) -> SubdividedTerrainStats {
    let subdiv = i32::from(u16::try_from(subdiv.min(MAX_SUBDIV)).expect("--subdiv is bounded"));
    let mut stats = SubdividedTerrainStats::default();
    for (chunk, chunk_mesh) in build_chunk_meshes(mirror, positions, subdiv, level, targets, cover)
    {
        let mut material_meshes = BTreeMap::<(usize, usize), MeshBuilder>::new();
        stats.faces += chunk_mesh.masks.values().map(BTreeSet::len).sum::<usize>();
        for (key, mask) in chunk_mesh.masks {
            let builder = material_meshes.entry((key.slot, key.rim)).or_default();
            greedy_mask_into_mesh(builder, key, &mask, subdiv);
        }
        for ((slot, rim), builder) in material_meshes {
            if builder.indices.is_empty() {
                continue;
            }
            stats.triangles += builder.indices.len() / 3;
            stats.entities += 1;
            let mesh = meshes.add(builder.finish());
            commands.spawn((
                TerrainChunk(chunk),
                Mesh3d(mesh),
                MeshMaterial3d(assets.slot(TERRAIN_SLOTS[slot], rim)),
            ));
        }
        stats.cells += chunk_mesh.cells.len();
        stats.chunks += 1;
        commands.spawn((
            TerrainChunk(chunk),
            TerrainChunkCells(chunk_mesh.cells.into_iter().collect()),
        ));
    }
    stats
}

fn terrain_slot_at(mirror: &Mirror, position: [i32; 3]) -> TerrainSlot {
    if has_snow_laden_crown(mirror, position) {
        TerrainSlot::FoliageCrown
    } else {
        TerrainSlot::of(terrain_material(mirror, position))
    }
}

/// Coherent snow relief, sampled in fine world coordinates.
///
/// A noise corner spans three coarse cells at the current subdivision, so adjacent fine voxels
/// interpolate the same four values instead of each inventing a separate pit. The mesher keeps
/// the resulting long, shallow snow drifts as geometry rather than measurement noise.
/// The `subdiv 1` row's `triangles_derived=`, as arithmetic over the entity list.
///
/// Extracted from the `println!` at review so AC11's test can assert the REPORTED number rather
/// than recompute the same expression beside it. A cube is 12 triangles; a snow cap is the single
/// quad `snow_cap_mesh` builds, so 2.
pub(crate) fn derived_triangle_count(cubes: usize, snow_caps: usize) -> usize {
    cubes * 12 + snow_caps * 2
}

fn detail_depth(plane: i32, u: i32, v: i32, subdiv: i32) -> i32 {
    coherent_detail_depth(plane, u, v, subdiv, 3)
}

fn coherent_detail_depth(plane: i32, u: i32, v: i32, subdiv: i32, coarse_cells: i32) -> i32 {
    let spacing = subdiv * coarse_cells;
    let x = u.div_euclid(spacing);
    let y = v.div_euclid(spacing);
    let fx = u.rem_euclid(spacing);
    let fy = v.rem_euclid(spacing);
    let corner = |x, y| {
        let mut value = DETAIL_SEED
            ^ (plane as u32).wrapping_mul(0x9E37_79B1)
            ^ (x as u32).wrapping_mul(0x85EB_CA77)
            ^ (y as u32).wrapping_mul(0xC2B2_AE3D);
        value ^= value >> 16;
        value = value.wrapping_mul(0x7FEB_352D);
        value ^= value >> 15;
        (value & 0xff) as i32
    };
    let blend = |start, end, fraction| start * (spacing - fraction) + end * fraction;
    let top = blend(corner(x, y), corner(x + 1, y), fx);
    let bottom = blend(corner(x, y + 1), corner(x + 1, y + 1), fx);
    let value = blend(top, bottom, fy) / (spacing * spacing);
    value * (subdiv - 1) / 255
}

/// Material decides the surface character without adding terrain state: snow drifts slowly,
/// exposed rock breaks at a shorter wavelength, and lake ice remains flat.
fn material_detail_depth(material: Material, plane: i32, u: i32, v: i32, subdiv: i32) -> i32 {
    match material {
        Material::Snow => detail_depth(plane, u, v, subdiv),
        Material::Stone | Material::Tetrahedrite | Material::Bloodstone | Material::Soil => {
            coherent_detail_depth(plane, u, v, subdiv, 1)
        }
        Material::Ice | Material::TreeTrunk | Material::TreeFoliage => 0,
    }
}

#[derive(Default)]
struct MeshBuilder {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    indices: Vec<u32>,
}

impl MeshBuilder {
    fn finish(self) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
        .with_inserted_indices(Indices::U32(self.indices))
    }
}

fn greedy_mask_into_mesh(
    builder: &mut MeshBuilder,
    key: MeshKey,
    mask: &BTreeSet<(i32, i32)>,
    subdiv: i32,
) {
    let mut used = BTreeSet::new();
    // Rows before columns, matching `scripts/bench/resolution_bench.py`. Rectangle choice is
    // traversal-order dependent -- the bench measured 19,353 quads column-first against 19,264
    // row-first on the same world -- and a `BTreeSet<(u, v)>` iterates columns first. The two
    // meshers have to make the same choice or the offline number cannot predict this one.
    let mut ordered = mask.iter().copied().collect::<Vec<_>>();
    ordered.sort_by_key(|&(u, v)| (v, u));
    for (u, v) in ordered {
        if used.contains(&(u, v)) {
            continue;
        }
        let mut width = 1;
        while mask.contains(&(u + width, v)) && !used.contains(&(u + width, v)) {
            width += 1;
        }
        let mut height = 1;
        while (0..width).all(|offset| {
            mask.contains(&(u + offset, v + height)) && !used.contains(&(u + offset, v + height))
        }) {
            height += 1;
        }
        for du in 0..width {
            for dv in 0..height {
                used.insert((u + du, v + dv));
            }
        }
        append_quad(builder, key, u, v, width, height, subdiv);
    }
}

fn append_quad(
    builder: &mut MeshBuilder,
    key: MeshKey,
    u: i32,
    v: i32,
    width: i32,
    height: i32,
    subdiv: i32,
) {
    let point = |u, v| {
        let mut coordinate = [0; 3];
        coordinate[key.axis] = key.plane;
        coordinate[(key.axis + 1) % 3] = u;
        coordinate[(key.axis + 2) % 3] = v;
        world_point_to_render(Vec3::new(
            coordinate[0] as f32 / subdiv as f32 - 0.5,
            coordinate[1] as f32 / subdiv as f32 - 0.5,
            coordinate[2] as f32 / subdiv as f32 - 0.5,
        ))
    };
    let corners = [
        point(u, v),
        point(u + width, v),
        point(u + width, v + height),
        point(u, v + height),
    ];
    let normal_world = match key.axis {
        0 => Vec3::X,
        1 => Vec3::Y,
        2 => Vec3::Z,
        _ => unreachable!("mesh axes are limited to x, y, z"),
    } * key.sign as f32;
    let normal = world_vector_to_render(normal_world).to_array();
    let base = u32::try_from(builder.positions.len()).expect("terrain mesh index fits u32");
    // The two orders were the wrong way round, on every axis and both signs, since the chunk
    // mesher shipped: each quad was wound to face opposite its own normal, and the default
    // `cull_mode: Some(Face::Back)` then deleted the entire terrain surface. `--subdiv N > 1`
    // drew the world as snow caps and tree cubes floating over a void.
    let order = if key.sign > 0 {
        [0, 1, 2, 3]
    } else {
        [0, 3, 2, 1]
    };
    for index in order {
        builder.positions.push(corners[index].to_array());
        builder.normals.push(normal);
    }
    builder
        .indices
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// Reconciles the small dynamic set by simulation `Id`; terrain is rebuilt after a snapshot.
// The three query parameters are kept explicit: they are distinct ECS partitions, and bundling
// them solely to satisfy this lint would obscure the `ClientLocal` / `WorldProjected` boundary.
#[allow(clippy::too_many_arguments)]
pub fn reconcile(
    commands: &mut Commands,
    mirror: &Mirror,
    slice: SliceLevel,
    rebuild_terrain: bool,
    dirty_tiles: &[[i32; 3]],
    projected: &DynamicProjectionQuery,
    designations: &Query<(BevyEntity, &ProjectedDesignation, &ProjectedDesignationKind)>,
    zones: &Query<(BevyEntity, &ProjectedZone)>,
    plants: &Query<(BevyEntity, &ProjectedPlant)>,
    terrain: &TerrainQuery,
    trees: &TreeMeshQuery,
    chips: &DigChipQuery,
    assets: Option<&ProjectionAssets>,
    meshes: Option<&mut Assets<Mesh>>,
    subdivision: Option<&TerrainSubdivision>,
) {
    // The cover both the terrain branches and the tree branch draw against, derived ONCE. It has
    // to exist before the terrain branches: a tree that has just become unrepresentable must have
    // its cube fallback spawned in the SAME pass that despawns its mesh, or it vanishes for a
    // frame. On the incremental path this costs the dirty columns, not the world.
    let live_tree_bases = trees.iter().map(|(_, tree)| tree.0).collect::<Vec<_>>();
    let trees_now = if rebuild_terrain {
        IncrementalTrees {
            cover: tree_cover_at(mirror, slice.level()),
            rederived: BTreeMap::new(),
            fallback_cells: Vec::new(),
        }
    } else {
        incremental_tree_cover(&live_tree_bases, mirror, slice.level(), dirty_tiles)
    };
    let tree_cover = &trees_now.cover;
    let rederived_columns = &trees_now.rederived;
    let tree_fallback_cells = &trees_now.fallback_cells;

    if rebuild_terrain {
        for (entity, _) in chips.iter() {
            commands.entity(entity).despawn();
        }
        for (entity, _, _, _) in terrain.iter() {
            commands.entity(entity).despawn();
        }
        for (entity, _) in trees.iter() {
            commands.entity(entity).despawn();
        }
        if let Some(assets) = assets {
            spawn_tree_meshes(commands, assets, mirror, slice.level());
        }
        let positions = terrain_positions_at_with_cover(mirror, slice.level(), tree_cover);
        // The draw-set oracle instrument (AC13). The shipped seed reports 39,936 terrain cubes
        // after 10.4 moved 5,048 tree cells to meshes; the simulation census remains 44,984
        // exposed cells. Read it as "did the rim, slice, or draw path silently drop terrain?",
        // never as a fixed constant.
        let started = Instant::now();
        let subdiv = subdivision.map_or(1, |subdivision| subdivision.0);
        if subdiv > 1 {
            // This used to `return` when the render assets were absent, AFTER despawning all
            // terrain — which also skipped dynamic-entity, item, designation and zone
            // reconciliation, silently, for the rest of the frame.
            if let Some((assets, meshes)) = assets.zip(meshes) {
                let stats = spawn_subdivided_terrain(
                    commands,
                    meshes,
                    assets,
                    mirror,
                    &positions,
                    subdiv,
                    slice.level(),
                    None,
                    tree_cover,
                );
                println!(
                    "subdiv {subdiv}: projected {} terrain cubes at z {} entities={} chunks={} \
                     faces={} triangles={} mesh_build_ms={}",
                    stats.cells,
                    slice.level(),
                    stats.entities,
                    stats.chunks,
                    stats.faces,
                    stats.triangles,
                    started.elapsed().as_millis()
                );
            } else {
                println!("subdiv {subdiv}: no render assets, terrain not respawned");
            }
        } else {
            // The control path is deliberately kept verbatim: no flag and `--subdiv 1` retain
            // the shipped one-entity-per-cell scene, including its snow caps and pick markers.
            println!(
                "projected {} terrain cubes at z {}",
                positions.len(),
                slice.level()
            );
            for position in positions.iter().copied() {
                let entity = commands
                    .spawn((
                        WorldProjected(terrain_id(position, mirror.dims())),
                        TerrainTile(position),
                        terrain_transform(mirror, position),
                    ))
                    .id();
                if let Some(assets) = assets {
                    commands.entity(entity).insert((
                        Mesh3d(assets.cube.clone()),
                        MeshMaterial3d(assets.terrain_material(mirror, position)),
                    ));
                    if has_snow_cap(mirror, position) {
                        spawn_snow_cap(commands, assets, mirror, position);
                    }
                }
            }
            if subdivision.is_some() {
                let snow_caps = positions
                    .iter()
                    .filter(|position| has_snow_cap(mirror, **position))
                    .count();
                // `triangles_derived`, not `triangles`: this path draws shared unit cuboids and
                // snow-cap meshes, so its count is arithmetic over the entity list, while every
                // k>1 row above is counted off the indices actually built. Putting the two under
                // one name is exactly the blend AC6 forbids for Axis B.
                // The two terms differ: a cube is 12 triangles, and a cap is the single quad
                // `snow_cap_mesh` builds. One `* 12` over both counted the slab this replaced.
                println!(
                    "subdiv 1: projected {} terrain cubes at z {} entities={} chunks=0 \
                     triangles_derived={} mesh_build_ms={}",
                    positions.len(),
                    slice.level(),
                    positions.len() + snow_caps,
                    derived_triangle_count(positions.len(), snow_caps),
                    started.elapsed().as_millis()
                );
            }
        }
    } else if subdivision.map_or(1, |subdivision| subdivision.0) > 1 && !dirty_tiles.is_empty() {
        // The fine path's incremental branch. A chunk mesh is a whole surface, so a changed cell
        // cannot be edited in place the way a per-cell cube entity can -- but only the chunks it
        // can reach need rebuilding, not the world. One dug tile touched 121 chunks and every
        // dwarf on screen stopped for the length of a full mesh build; it now touches at most a
        // handful, and `partial_rebuild_matches_the_whole_world_build` pins that the result is
        // identical either way.
        // Falls THROUGH rather than `return`ing: an absent asset set must not skip the
        // dig-chip, dynamic-entity, item, designation and zone reconciliation below. That is
        // exactly the defect the full-rebuild branch above was fixed for, and it relocated into
        // this branch because this branch did not exist when that fix was written.
        if let Some((assets, meshes)) = assets.zip(meshes) {
            let subdiv = subdivision.map_or(1, |subdivision| subdivision.0);
            let mut targets = dirty_chunks(dirty_tiles);
            // A tree that swapped between mesh and cubes changes chunks no dirty TILE names.
            targets.extend(dirty_chunks(tree_fallback_cells));
            for (entity, tile, cap, chunk) in terrain.iter() {
                let owner = tile
                    .map(|tile| tile.0)
                    .or_else(|| cap.map(|cap| cap.0))
                    .map(chunk_of);
                // Chunk meshes and their cell records carry no cell of their own; they are matched
                // by the chunk they were spawned for.
                let hit = match owner {
                    Some(chunk) => targets.contains(&chunk),
                    None => chunk.is_some_and(|chunk| targets.contains(&chunk.0)),
                };
                if hit {
                    commands.entity(entity).despawn();
                }
            }
            let started = Instant::now();
            // Scanning the whole world for the draw set costs ~130 ms here and dwarfs the meshing
            // it feeds. Only cells in the target chunks, plus one step outside them, can contribute
            // a face to those chunks -- the same rule `touches_chunks` applies.
            let positions = terrain_positions_near(mirror, slice.level(), &targets);
            let stats = spawn_subdivided_terrain(
                commands,
                meshes,
                assets,
                mirror,
                &positions,
                subdiv,
                slice.level(),
                Some(&targets),
                tree_cover,
            );
            println!(
                "subdiv {subdiv}: rebuilt {} of {} chunks for {} changed tiles, entities={} \
                 faces={} triangles={} mesh_build_ms={}",
                stats.chunks,
                targets.len(),
                dirty_tiles.len(),
                stats.entities,
                stats.faces,
                stats.triangles,
                started.elapsed().as_millis()
            );
        } else {
            println!("subdiv: no render assets, terrain not rebuilt");
        }
    } else {
        let mut affected = BTreeSet::new();
        affected.extend(tree_fallback_cells.iter().copied());
        for position in dirty_tiles {
            affected.insert(*position);
            for delta in NEIGHBOURS {
                affected.insert([
                    position[0] + delta[0],
                    position[1] + delta[1],
                    position[2] + delta[2],
                ]);
            }
        }
        for position in affected {
            for (entity, tile, cap, _) in terrain.iter() {
                if tile.is_some_and(|tile| tile.0 == position)
                    || cap.is_some_and(|cap| cap.0 == position)
                {
                    commands.entity(entity).despawn();
                }
            }
            if is_visible_at_slice(mirror, position, slice.level())
                && !is_mesh_drawn_tree(mirror, position, tree_cover)
            {
                let entity = commands
                    .spawn((
                        WorldProjected(terrain_id(position, mirror.dims())),
                        TerrainTile(position),
                        terrain_transform(mirror, position),
                    ))
                    .id();
                if let Some(assets) = assets {
                    commands.entity(entity).insert((
                        Mesh3d(assets.cube.clone()),
                        MeshMaterial3d(assets.terrain_material(mirror, position)),
                    ));
                    if has_snow_cap(mirror, position) {
                        spawn_snow_cap(commands, assets, mirror, position);
                    }
                }
            }
        }
    }

    if !rebuild_terrain && !dirty_tiles.is_empty() {
        // Every re-derived column is rebuilt whole: despawn whatever mesh it had, then spawn what
        // the mirror now says it should have. `tree_meshes`' whole-world sweep used to run here on
        // every tree-touching delta -- measured 43-63 ms on a 128x128x32 world, the same stall
        // class the terrain path carries `targets` to avoid, and logged by nothing.
        for (entity, tree) in trees.iter() {
            if rederived_columns.contains_key(&[tree.0[0], tree.0[1]]) {
                commands.entity(entity).despawn();
            }
        }
        if let Some(assets) = assets {
            for (base, variant) in rederived_columns.values().flatten() {
                spawn_tree_mesh(commands, assets, *base, *variant);
            }
        }
    }

    if !rebuild_terrain {
        for position in dirty_tiles {
            let emptied = matches!(mirror.tile(*position), Some(Tile::Empty));
            let above = [position[0], position[1], position[2] + 1];
            for (entity, chip) in chips.iter() {
                if chip.0 == *position || (emptied && chip.0 == above) {
                    commands.entity(entity).despawn();
                }
            }
            // Debris lies on whatever is under the emptied tile; with nothing there it would hang
            // in the air, as a felled pine's crown did (#168).
            let below = [position[0], position[1], position[2] - 1];
            if position[2] <= slice.level()
                && emptied
                && matches!(mirror.tile(below), Some(Tile::Solid(_) | Tile::Ramp(_)))
            {
                for offset in chip_offsets() {
                    let mut entity = commands.spawn((
                        DigChip(*position),
                        ClientLocal,
                        Transform::from_translation(world_to_render(*position) + offset)
                            .with_scale(Vec3::splat(0.14)),
                    ));
                    if let Some(assets) = assets {
                        entity.insert((
                            Mesh3d(assets.cube.clone()),
                            MeshMaterial3d(assets.debris.clone()),
                        ));
                    }
                }
            }
        }
    }

    let mut wanted: std::collections::BTreeMap<_, _> = mirror
        .entities()
        .filter(|entity| entity.pos[2] <= slice.level())
        .map(|entity| (entity.id, (entity.pos, Some(*entity))))
        .collect();
    let visible_items: Vec<_> = mirror
        .items()
        .filter(|item| item.pos[2] <= slice.level())
        .map(|item| (item.id, item.pos))
        .collect();
    let item_ids: std::collections::BTreeSet<_> = visible_items.iter().map(|(id, _)| *id).collect();
    let item_kinds: std::collections::BTreeMap<_, _> =
        mirror.items().map(|item| (item.id, item.kind)).collect();
    let stacks = item_stacks(mirror);
    wanted.extend(visible_items.iter().map(|(id, pos)| (*id, (*pos, None))));
    for (bevy_entity, marker, _, _) in projected.iter() {
        if !terrain.get(bevy_entity).is_ok() && !wanted.contains_key(&marker.0) {
            commands.entity(bevy_entity).despawn();
        }
    }
    for (id, (position, mirror_entity)) in wanted {
        // NOTE: terrain and simulation entities retain the same marker component and
        // numeric range. Keep this query filtered to prevent a terrain id colliding
        // with a simulation id until a story needs separate marker types.
        if let Some((bevy_entity, _, projected_light, projected_tunic)) =
            projected.iter().find(|(_, marker, _, _)| marker.0 == id)
        {
            if let Some(identity) = mirror_entity.and_then(|entity| entity.identity)
                && projected_tunic.is_none_or(|existing| existing.0 != identity.colour)
            {
                commands
                    .entity(bevy_entity)
                    .insert(ProjectedTunic(identity.colour));
            }
            // Translation belongs solely to `blend_entities` after spawn. Re-inserting it here
            // makes an otherwise-correct blend present-but-inert on the next reconcile.
            if let Some(light) = mirror_entity.and_then(|entity| entity.light) {
                if projected_light.is_none_or(|existing| existing.0 != light) {
                    commands
                        .entity(bevy_entity)
                        .insert((point_light(light), ProjectedLight(light)));
                }
            } else {
                commands
                    .entity(bevy_entity)
                    .remove::<(PointLight, ProjectedLight)>();
            }
        } else {
            let mut entity = commands.spawn((
                WorldProjected(id),
                Transform::from_translation(world_to_render(position)),
            ));
            if item_ids.contains(&id) {
                entity.insert(ProjectedItem(id));
            }
            if let Some(assets) = assets {
                if let Some(mirror_entity) = mirror_entity {
                    let appearance = entity_appearance(mirror_entity.kind);
                    if mirror_entity.kind == EntityKind::Dwarf {
                        // The authored model, not the shared cube. Placed at the cell FLOOR like
                        // the trees (`- Vec3::Y * 0.5`), not the cell centre: the asset contract
                        // puts an asset's base at min Y = 0, so a conforming model dropped on the
                        // entity path's centred placement stands half a cell in the air. The cube
                        // only looked right because a unit cube's centre is its middle.
                        entity.insert((
                            WorldAssetRoot(assets.dwarf_scene.clone()),
                            // Starts at rest. `blend_entities` is the only writer after this.
                            WalkPhase::default(),
                            DwarfClip::default(),
                            DigPhase::default(),
                            Transform::from_translation(
                                world_to_render(position) + entity_draw_offset(mirror_entity.kind),
                            )
                            // `unwrap_or_default()` is identity, and identity is right HERE: at
                            // the spawn there is no previous facing to hold. Written at both
                            // writers anyway, because the offset taught this story that the spawn
                            // being the easy half does not make it the only half.
                            .with_rotation(
                                entity_draw_rotation(
                                    mirror_entity.kind,
                                    mirror.previous_entity(id).map(|previous| previous.pos),
                                    position,
                                )
                                .unwrap_or_default(),
                            )
                            .with_scale(bevy::prelude::Vec3::splat(METRES_TO_CELLS)),
                        ));
                    } else {
                        entity.insert((
                            Mesh3d(assets.cube.clone()),
                            MeshMaterial3d(assets.entity_material(mirror_entity.kind)),
                            Transform::from_translation(world_to_render(position))
                                .with_scale(bevy::prelude::Vec3::splat(appearance.scale)),
                        ));
                    }
                    if let Some(identity) = mirror_entity.identity {
                        entity.insert(ProjectedTunic(identity.colour));
                    }
                    if let Some(light) = mirror_entity.light {
                        entity.insert((point_light(light), ProjectedLight(light)));
                    }
                } else if let Some(&kind) = item_kinds.get(&id) {
                    entity.insert((
                        Mesh3d(assets.cube.clone()),
                        MeshMaterial3d(match kind {
                            ItemKind::Stone => assets.slot(TerrainSlot::Stone, 0),
                            ItemKind::Tetrahedrite => assets.slot(TerrainSlot::Tetrahedrite, 0),
                            ItemKind::Bloodstone => assets.slot(TerrainSlot::Bloodstone, 0),
                            ItemKind::Wood => assets.wood_item.clone(),
                            ItemKind::Berries => assets.berry_item.clone(),
                        }),
                        Transform::from_translation(item_translation(position, kind, stacks[&id]))
                            .with_scale(item_scale(kind)),
                    ));
                }
            }
        }
    }

    let wanted_designations = mirror
        .designations()
        .iter()
        .filter(|designation| {
            designation.pos[2] <= slice.level() && designation.kind != DesignationKind::Forage
        })
        .map(|designation| (designation.pos, designation.kind))
        .collect::<std::collections::BTreeMap<_, _>>();
    let wanted_zones = mirror
        .zones()
        .iter()
        .filter(|zone| zone.pos[2] <= slice.level())
        .map(|zone| zone.pos)
        .collect::<BTreeSet<_>>();
    // A zone slab and a designation slab can land on the SAME surface two ways, and both are
    // reachable from the sim. (1) A channel and a stockpile may occupy the same standable air
    // tile. (2) A stockpile at z sits on rock whose DIG mark is at z-1, and a dig slab resting on
    // its own top face is that same surface — measured at the 2026-08-21 review, designation
    // [9,9,9] and zone [9,9,10] both projected to (9.000, 9.540, -9.000) at identical scale with
    // the same mesh, both opaque. The story's own recipe hits case (2): the stockpile columns sit
    // inside the dig rect, so the stockpile tiles would z-fight against the digs beneath them
    // exactly while AC5 ("is a stockpile tellable from a dig") is being judged.
    let zone_mark_overlaps = wanted_zones
        .iter()
        .filter(|position| {
            wanted_designations.get(*position) == Some(&DesignationKind::Channel)
                || wanted_designations.get(&[position[0], position[1], position[2] - 1])
                    == Some(&DesignationKind::Dig)
        })
        .copied()
        .collect::<BTreeSet<_>>();
    let existing_designations = designations
        .iter()
        .map(|(entity, mark, kind)| (mark.0, (entity, kind.0)))
        .collect::<std::collections::BTreeMap<_, _>>();
    for (&position, &(entity, _)) in &existing_designations {
        if !wanted_designations.contains_key(&position) {
            commands.entity(entity).despawn();
        }
    }
    for (&position, &kind) in &wanted_designations {
        if let Some(&(entity, existing_kind)) = existing_designations.get(&position) {
            commands.entity(entity).insert(designation_mark_transform(
                mirror,
                position,
                kind,
                slice.level(),
            ));
            if existing_kind != kind {
                commands
                    .entity(entity)
                    .insert(ProjectedDesignationKind(kind));
            }
            if let Some(assets) = assets {
                commands
                    .entity(entity)
                    .insert(MeshMaterial3d(assets.designation_material(kind)));
            }
        } else {
            let mut entity = commands.spawn((
                ProjectedDesignation(position),
                ProjectedDesignationKind(kind),
                designation_mark_transform(mirror, position, kind, slice.level()),
            ));
            if let Some(assets) = assets {
                entity.insert((
                    Mesh3d(assets.mark_mesh.clone()),
                    MeshMaterial3d(assets.designation_material(kind)),
                ));
            }
        }
    }

    let existing_zones = zones
        .iter()
        .map(|(entity, mark)| (mark.0, entity))
        .collect::<BTreeMap<_, _>>();
    for (&position, &entity) in &existing_zones {
        if !wanted_zones.contains(&position) {
            commands.entity(entity).despawn();
        }
    }
    for position in wanted_zones {
        let transform = zone_mark_transform(position, zone_mark_overlaps.contains(&position));
        if let Some(&entity) = existing_zones.get(&position) {
            commands.entity(entity).insert(transform);
        } else {
            let mut entity = commands.spawn((ProjectedZone(position), transform));
            if let Some(assets) = assets {
                entity.insert((
                    Mesh3d(assets.mark_mesh.clone()),
                    MeshMaterial3d(assets.zone_mark.clone()),
                ));
            }
        }
    }

    // Bushes: one entity per plant, ONE shared mesh per state and TWO shared materials (plain and
    // marked). A state or mark change swaps the handles and `ProjectedPlant` in place; a plant
    // that leaves the mirror is despawned (never stripped: removing components crashes the
    // render sync). A forage mark is shown on its bush, as a cut mark tints its tree.
    let forage_marks = mirror
        .designations()
        .iter()
        .filter(|designation| designation.kind == DesignationKind::Forage)
        .map(|designation| designation.pos)
        .collect::<BTreeSet<_>>();
    let wanted_plants = mirror
        .plants()
        .filter(|(pos, _)| pos[2] <= slice.level())
        .map(|(pos, state)| (pos, (state, forage_marks.contains(&pos))))
        .collect::<BTreeMap<_, _>>();
    let existing_plants = plants
        .iter()
        .map(|(entity, plant)| (plant.pos, (entity, (plant.state, plant.marked))))
        .collect::<BTreeMap<_, _>>();
    for (position, &(entity, _)) in &existing_plants {
        if !wanted_plants.contains_key(position) {
            commands.entity(entity).despawn();
        }
    }
    for (&position, &(state, marked)) in &wanted_plants {
        match existing_plants.get(&position) {
            Some(&(_, shown)) if shown == (state, marked) => {}
            Some(&(entity, _)) => {
                let mut entity = commands.entity(entity);
                entity.insert(ProjectedPlant {
                    pos: position,
                    state,
                    marked,
                });
                if let Some(assets) = assets {
                    entity.insert((
                        Mesh3d(assets.bush_mesh(state)),
                        MeshMaterial3d(assets.bush_material(marked)),
                    ));
                }
            }
            None => {
                let mut entity = commands.spawn((
                    ProjectedPlant {
                        pos: position,
                        state,
                        marked,
                    },
                    Transform::from_translation(world_to_render(position) - Vec3::Y * 0.5),
                ));
                if let Some(assets) = assets {
                    entity.insert((
                        Mesh3d(assets.bush_mesh(state)),
                        MeshMaterial3d(assets.bush_material(marked)),
                    ));
                }
            }
        }
    }
}

/// Where an item is drawn: the tile centre, dropped onto the tile floor, and lifted one log height
/// per item already stacked below it on the cell (`stack`, from `item_stacks`). Both the spawn and
/// `blend_entities` call this so the two cannot drift apart.
fn item_translation(position: [i32; 3], kind: ItemKind, stack: usize) -> Vec3 {
    let drop = match kind {
        // An ore item is the stone's cube in the ore's colour: same drop, same scale.
        ItemKind::Stone | ItemKind::Tetrahedrite | ItemKind::Bloodstone => STONE_ITEM_DROP,
        ItemKind::Wood => WOOD_ITEM_DROP,
        ItemKind::Berries => BERRY_ITEM_DROP,
    };
    // A berry lies beside the cell centre so a bush on its own cell does not hide it.
    let aside = match kind {
        ItemKind::Berries => BERRY_ITEM_SHIFT,
        ItemKind::Stone | ItemKind::Tetrahedrite | ItemKind::Bloodstone | ItemKind::Wood => 0.0,
    };
    world_to_render(position) + Vec3::new(aside, drop + ITEM_STACK_STEP * stack as f32, 0.0)
}

/// The drawn size of an item: a stone is a small cube, a log a long box, a berry a smaller cube.
fn item_scale(kind: ItemKind) -> Vec3 {
    match kind {
        ItemKind::Stone | ItemKind::Tetrahedrite | ItemKind::Bloodstone => {
            Vec3::splat(STONE_ITEM_SCALE)
        }
        ItemKind::Wood => WOOD_ITEM_SCALE,
        ItemKind::Berries => Vec3::splat(BERRY_ITEM_SCALE),
    }
}

/// Each item's place in the pile on its cell: items that share a cell stack by ascending id, so
/// every log is drawn at its own height instead of inside the one below.
fn item_stacks(mirror: &Mirror) -> std::collections::BTreeMap<u32, usize> {
    let mut items = mirror.items().collect::<Vec<_>>();
    items.sort_unstable_by_key(|item| item.id);
    let mut seen = std::collections::BTreeMap::<[i32; 3], usize>::new();
    items
        .into_iter()
        .map(|item| {
            let below = seen.entry(item.pos).or_default();
            *below += 1;
            (item.id, *below - 1)
        })
        .collect()
}

/// The z a DIG slab is drawn at. A dig marks the top face of its own tile, but
/// `is_visible_at_slice` draws every solid or ramp tile AT the cut as a full cube regardless of
/// exposure, and that cube spans `[z - 0.5, z + 0.5]` — so a dig with rock directly above it was
/// sealed inside opaque geometry. This is the STEADY STATE, not an edge case: the dwarves dig the
/// reachable tiles first, and reachable means open sky above, so the marks that survive a capture
/// window are exactly the buried ones. Measured at the 2026-08-21 review on this story's own
/// recipe: 25 of 79 visible at t+2, 9 at t+46, 2 at t+64, and 0 of 50 from t+120 onward — while
/// the instrument correctly printed `designations=50`, because all 50 were projected.
///
/// RULED 2026-08-21 (Wolf): promote a buried dig to the top face of the rock covering it, so the
/// order stays readable from the surface the boss is actually looking at.
///
/// NOTE: only the CONTIGUOUS drawn column directly above the dig is walked. A dig under a gap is
/// left where it is — it is already visible through that gap, and hoisting it would put the mark
/// on rock that is not the rock it marks.
fn dig_mark_level(mirror: &Mirror, position: [i32; 3], level: i32) -> i32 {
    let [x, y, z] = position;
    let mut top = z;
    while top < level && is_visible_at_slice(mirror, [x, y, top + 1], level) {
        top += 1;
    }
    top
}

fn designation_mark_transform(
    mirror: &Mirror,
    position: [i32; 3],
    kind: DesignationKind,
    level: i32,
) -> Transform {
    match kind {
        DesignationKind::Dig => {
            let [x, y, _] = position;
            slab_transform([x, y, dig_mark_level(mirror, position, level)], 0.54)
        }
        DesignationKind::Channel => channel_slab(mirror, position, level),
        // The mark sits at the trunk's base cell, on the ground that trunk stands on.
        // NOTE: not lifted over cells drawn above it as dig's is: a tree's base has open air
        // around it, and the trunk is not a cube that could seal the slab in.
        DesignationKind::Cut => slab_transform(position, -0.46),
        // Never projected as a slab (see the reconcile); the mark is the bush's tint.
        DesignationKind::Forage => slab_transform(position, -0.46),
    }
}

/// A channel mark sits at the BOTTOM of its air cell — the top face of the rock it will turn into
/// a ramp. That is right until something is drawn above it, and then the slab is sealed inside
/// opaque geometry, exactly as buried digs were before 7.2 fixed them. The instruments cannot see
/// it: a slab inside rock is projected and counted like any other, and 7.2 measured 0 of 50 marks
/// visible while the count correctly read 50. Dig got that fix; channel never did. This is it.
fn channel_slab(mirror: &Mirror, position: [i32; 3], level: i32) -> Transform {
    let [x, y, z] = position;
    let top = dig_mark_level(mirror, position, level);
    if top == z {
        slab_transform(position, -0.46)
    } else {
        slab_transform([x, y, top], 0.54)
    }
}

fn zone_mark_transform(position: [i32; 3], overlaps_mark: bool) -> Transform {
    if !overlaps_mark {
        return slab_transform(position, -0.46);
    }
    // Raise and inset the zone only where another mark shares its surface — a channel in the same
    // air tile, or a dig on the rock directly beneath it — so the zone's neutral centre and the
    // other mark's cold rim both stay readable instead of z-fighting at one opaque surface.
    slab_transform(position, -0.36).with_scale(Vec3::new(
        MARK_FOOTPRINT_SCALE * 0.72,
        MARK_FOOTPRINT_SCALE,
        MARK_FOOTPRINT_SCALE * 0.72,
    ))
}

fn slab_transform(position: [i32; 3], vertical_offset: f32) -> Transform {
    Transform::from_translation(world_to_render(position) + Vec3::Y * vertical_offset)
        .with_scale(Vec3::splat(MARK_FOOTPRINT_SCALE))
}

fn chip_offsets() -> [Vec3; CHIPS_PER_TILE] {
    [
        Vec3::new(-0.26, -0.32, -0.16),
        Vec3::new(0.19, -0.26, -0.24),
        Vec3::new(-0.12, -0.20, 0.21),
        Vec3::new(0.27, -0.30, 0.14),
    ]
}

/// Keeps point lights alive as presentation state rather than re-inserting table intensity.
pub fn flicker_lights(
    seconds: f32,
    lights: &mut Query<(&WorldProjected, &ProjectedLight, &mut PointLight)>,
) {
    for (id, kind, mut light) in lights.iter_mut() {
        light.intensity = light_properties(kind.0).intensity * flicker_scale(kind.0, id.0, seconds);
    }
}

/// Attach the walk graph to each `AnimationPlayer` the dwarf's scene brings with it.
///
/// The player is created by the glTF loader somewhere under the spawned scene, some frames
/// after the dwarf entity itself, so this cannot be done at the spawn site. It starts PAUSED:
/// `drive_dwarf_walk` resumes it the moment the dwarf actually moves, and a dwarf that spawns
/// standing should be standing.
pub fn start_dwarf_walk(
    mut commands: Commands,
    assets: Option<Res<ProjectionAssets>>,
    mut players: Query<(BevyEntity, &mut AnimationPlayer), Added<AnimationPlayer>>,
    mut armed: bevy::prelude::Local<usize>,
) {
    let Some(walk) = assets.as_ref().and_then(|assets| assets.dwarf_walk.clone()) else {
        return;
    };
    for (entity, mut player) in players.iter_mut() {
        player.play(walk.walk.node).repeat().pause();
        commands
            .entity(entity)
            .insert(AnimationGraphHandle(walk.graph.clone()));
        // Said ONCE, and said at all because this is the step with no gate on it: the headless
        // tests have no animation plugin, so nothing below the asset can prove a player was ever
        // created. A dwarf that draws but never animates should leave a line saying which half
        // failed, instead of looking identical to a dwarf with no clip.
        *armed += 1;
        if *armed == 1 {
            eprintln!("gui dwarf walk: armed an animation player");
        }
    }
}

/// Seek each player to the phase its dwarf's travel puts it at.
///
/// The player stays PAUSED for its whole life. In Bevy `paused` only stops the clock advancing
/// -- the pose is still applied from `seek_time` every frame -- so seeking a paused animation is
/// how you drive a cycle from something other than wall time. Here that something is ground
/// covered, which is what makes the feet land with the movement instead of near it.
///
/// A dwarf that stops moving stops advancing its phase and simply holds the pose it was in, so
/// no pause/resume logic is needed: standing still falls out of the same rule.
///
/// The phase is on an ANCESTOR -- the dwarf entity -- because that is where the movement system
/// can see it, so walk up `ChildOf` to find it. The depth is small and fixed (scene root,
/// armature, player), and the loop is bounded so a malformed hierarchy cannot hang the frame.
pub fn drive_dwarf_walk(
    mut players: Query<(BevyEntity, &mut AnimationPlayer)>,
    parents: Query<&ChildOf>,
    phases: Query<(&WalkPhase, &DwarfClip, &DigPhase)>,
    assets: Option<Res<ProjectionAssets>>,
    clips: Option<Res<Assets<AnimationClip>>>,
    mut announced: bevy::prelude::Local<bool>,
    mut frames: bevy::prelude::Local<u32>,
) {
    *frames += 1;
    let stalled = *frames == 180;
    let (Some(assets), Some(clips)) = (assets, clips) else {
        if stalled {
            eprintln!("gui dwarf walk: STALLED -- no ProjectionAssets or AnimationClip assets");
        }
        return;
    };
    let Some(walk) = assets.dwarf_walk.as_ref() else {
        if stalled {
            eprintln!("gui dwarf walk: STALLED -- the walk graph was never built");
        }
        return;
    };
    // Read the duration off the clip rather than restating 1.0 s here: a re-authored cycle of a
    // different length must keep working, and a constant beside the asset is how the reported
    // triangle figures came to lie about the artifact they described.
    if !clips.contains(&walk.walk.clip) {
        if stalled {
            eprintln!("gui dwarf walk: STALLED -- the Walk clip never loaded");
        }
        return;
    }
    if stalled {
        for (name, clip) in [
            ("Dig", &walk.dig),
            ("Carry", &walk.carry),
            ("Cut", &walk.cut),
        ] {
            if !clip.as_ref().is_some_and(|clip| clips.contains(&clip.clip)) {
                eprintln!("gui dwarf walk: STALLED -- the {name} clip never loaded");
            }
        }
    }
    for (entity, mut player) in players.iter_mut() {
        let mut current = entity;
        let mut found = None;
        for _ in 0..8 {
            if let Ok(state) = phases.get(current) {
                found = Some(state);
                break;
            }
            match parents.get(current) {
                Ok(parent) => current = parent.0,
                Err(_) => break,
            }
        }
        let Some((walk_phase, chosen, dig_phase)) = found else {
            if stalled {
                eprintln!("gui dwarf walk: STALLED -- no WalkPhase above an animation player");
            }
            continue;
        };
        // Only the resolved clip plays: stop the others, play it paused, and seek it. Seeking
        // EVERY active animation was right with one node and would drag the rest to this phase.
        let (clip, node, duration) = walk.resolve(*chosen, &clips);
        for other in walk.nodes().filter(|other| *other != node.node) {
            player.stop(other);
        }
        // `Walk` and `Carry` are locked to ground covered; `Dig` and `Cut` run on delivered ticks.
        let phase = match clip {
            DwarfClip::Dig | DwarfClip::Cut => dig_phase.phase,
            DwarfClip::Walk | DwarfClip::Carry => walk_phase.phase(),
        };
        player
            .play(node.node)
            .repeat()
            .pause()
            .seek_to(phase * duration);
        // Said once, and said at all because this is the step the gate cannot reach: the headless
        // tests have no animation plugin, so nothing below `WalkPhase` can prove a clip was ever
        // driven. A dwarf that draws but never animates should name the link that failed rather
        // than look identical to one with no clip at all.
        if !*announced {
            *announced = true;
            eprintln!("gui dwarf walk: driving a {duration:.3}s cycle from distance travelled");
        }
    }
    // The last link, and the only one that can fail with every piece of wiring above it present:
    // the clip is locked to ground covered, so a world where no dwarf has covered any ground
    // draws a figure standing at bind and looks exactly like a client with no clip at all.
    if stalled && !phases.is_empty() && phases.iter().all(|(phase, _, _)| phase.distance == 0.0) {
        eprintln!(
            "gui dwarf walk: STALLED -- no dwarf has covered any ground, so every phase is still at bind"
        );
    }
}

/// The armature node's translation as the GLB authored it, captured the first frame the nudge
/// sees it. The node is the `AnimationPlayer`'s entity (`SK_VoxelDwarf_Miner01_r17`).
#[derive(Component)]
pub struct ArmatureRest(Vec3);

/// While a dwarf plays `Cut`, draw him `CUT_OFFSET` toward the trunk by moving his armature node
/// -- never the dwarf entity, which `drawn_at_cell` and the walker own. Runs right after
/// `drive_dwarf_walk`. Bevy local -Z is his facing, and the dwarf's scale turns metres into cells.
///
/// NOTE: the nudge pops, without an ease, on the frame the clip switches.
pub fn nudge_dwarf_for_cut(
    mut commands: Commands,
    mut players: Query<(BevyEntity, &mut Transform, Option<&ArmatureRest>), With<AnimationPlayer>>,
    parents: Query<&ChildOf>,
    clips: Query<&DwarfClip>,
) {
    for (entity, mut transform, rest) in players.iter_mut() {
        let mut current = entity;
        let mut chosen = None;
        for _ in 0..8 {
            if let Ok(clip) = clips.get(current) {
                chosen = Some(*clip);
                break;
            }
            match parents.get(current) {
                Ok(parent) => current = parent.0,
                Err(_) => break,
            }
        }
        let Some(chosen) = chosen else {
            continue;
        };
        let rest = match rest {
            Some(rest) => rest.0,
            None => {
                commands
                    .entity(entity)
                    .insert(ArmatureRest(transform.translation));
                transform.translation
            }
        };
        transform.translation = if chosen == DwarfClip::Cut {
            rest + Vec3::new(0.0, 0.0, -CUT_OFFSET)
        } else {
            rest
        };
    }
}

/// The armature node's rotation as the GLB authored it, captured the first frame the slump sees
/// it (13.10).
#[derive(Component)]
pub struct SlumpRest(bevy::prelude::Quat);

/// 13.10 (Q5): a miserable dwarf is drawn pitched forward `SLUMP_PITCH` about his feet and sunk
/// `SLUMP_SINK` cells, by his armature node like `nudge_dwarf_for_cut` -- never the dwarf entity.
/// Runs right after the nudge and on top of the translation it set this frame, so a miserable
/// woodcutter keeps both offsets; a node the nudge has not captured yet waits a frame. The need is
/// the mirror's (`Entity.miserable`): the client holds no threshold.
///
/// NOTE: the slump pops on and off, without an ease, and applies over any clip.
// The armature row is read together; a `type` alias for one query would only move it.
#[allow(clippy::type_complexity)]
pub fn slump_miserable_dwarf(
    mut commands: Commands,
    mirror: Res<crate::ingest::MirrorResource>,
    mut players: Query<
        (BevyEntity, &mut Transform, Option<&SlumpRest>),
        (With<AnimationPlayer>, With<ArmatureRest>),
    >,
    parents: Query<&ChildOf>,
    dwarves: Query<&WorldProjected, With<DwarfClip>>,
) {
    let miserable: std::collections::BTreeSet<u32> = mirror
        .0
        .entities()
        .filter(|entity| entity.miserable == Some(true))
        .map(|entity| entity.id)
        .collect();
    for (entity, mut transform, rest) in players.iter_mut() {
        let mut current = entity;
        let mut dwarf = None;
        for _ in 0..8 {
            if let Ok(id) = dwarves.get(current) {
                dwarf = Some(id.0);
                break;
            }
            match parents.get(current) {
                Ok(parent) => current = parent.0,
                Err(_) => break,
            }
        }
        let Some(dwarf) = dwarf else {
            continue;
        };
        let rest = match rest {
            Some(rest) => rest.0,
            None => {
                commands
                    .entity(entity)
                    .insert(SlumpRest(transform.rotation));
                transform.rotation
            }
        };
        if miserable.contains(&dwarf) {
            // Local -Z is his facing, so a forward pitch turns +Y toward -Z: a negative turn about X.
            transform.rotation =
                bevy::prelude::Quat::from_rotation_x(-SLUMP_PITCH.to_radians()) * rest;
            transform.translation.y -= SLUMP_SINK / METRES_TO_CELLS;
        } else {
            transform.rotation = rest;
        }
    }
}

/// 13.11 (Q5): a napping dwarf is drawn pitched back `NAP_PITCH` about his feet, on top of the
/// rotation `slump_miserable_dwarf` wrote this frame (so it runs right after it, and a node the
/// slump has not captured yet waits a frame). The activity is the mirror's (`Entity.idle`). A dwarf
/// by the fire is turned toward it by `DwarfHeadings`, as a digging one is toward his rock.
///
/// NOTE: the nap pops on and off, without an ease, and applies over any clip.
#[allow(clippy::type_complexity)]
pub fn pose_idle_dwarf(
    mirror: Res<crate::ingest::MirrorResource>,
    mut players: Query<(BevyEntity, &mut Transform), (With<AnimationPlayer>, With<SlumpRest>)>,
    parents: Query<&ChildOf>,
    dwarves: Query<&WorldProjected, With<DwarfClip>>,
) {
    let napping: std::collections::BTreeSet<u32> = mirror
        .0
        .entities()
        .filter(|entity| entity.idle == Some(protocol::IdleKind::Nap))
        .map(|entity| entity.id)
        .collect();
    for (entity, mut transform) in players.iter_mut() {
        let mut current = entity;
        let mut dwarf = None;
        for _ in 0..8 {
            if let Ok(id) = dwarves.get(current) {
                dwarf = Some(id.0);
                break;
            }
            match parents.get(current) {
                Ok(parent) => current = parent.0,
                Err(_) => break,
            }
        }
        if dwarf.is_some_and(|dwarf| napping.contains(&dwarf)) {
            // Local -Z is his facing, so a backward pitch turns +Y toward +Z: a positive turn.
            transform.rotation =
                bevy::prelude::Quat::from_rotation_x(NAP_PITCH.to_radians()) * transform.rotation;
        }
    }
}

/// Applies presentation interpolation to dynamic wire projections only.
/// Each dwarf's facing, recorded as every delta is applied rather than once per frame.
///
/// `Mirror::previous_entity` keeps only the generation before the LATEST delta. When two deltas
/// land in one frame -- a step, then a stand -- the frame sees no move and the step's facing was
/// never drawn, so which way a dwarf faced depended on how deltas happened to batch into frames.
/// Two captures of one frozen world disagreed on three of five dwarves, and the campfire threw
/// the difference across the camp window of the distance-40 depth-of-field guard.
#[derive(Resource, Default)]
pub struct DwarfHeadings(
    std::collections::BTreeMap<u32, bevy::prelude::Quat>,
    // Field `.1`: the mirror tick each digging dwarf's current work run began on (12.5 AC4).
    // Recorded here because this is already the one place every delta passes through, `entered`
    // can only be known at the delta that changes it, and a snapshot must reset it with the
    // headings. `.0` stays the headings so the 10.5 mutation row that names it still applies.
    std::collections::BTreeMap<u32, u64>,
    // Field `.2`: the yaw toward his target while he works a DIG (12.5 AC6). Kept apart from `.0`
    // because the blend applies it only once he is DRAWN at his cell (Wolf at the seat: stop
    // first, then dig) -- until then he is still walking in and keeps his walking heading.
    std::collections::BTreeMap<u32, bevy::prelude::Quat>,
);
/// The yaw toward the tile a dwarf is digging, while he works a DIG, a CUT or a CHANNEL (12.9: he
/// works it from the next tile). `None` for anything that is not digging.
fn dig_yaw(entity: &protocol::Entity) -> Option<bevy::prelude::Quat> {
    if entity.state != protocol::JobState::Work {
        return None;
    }
    let Some(
        protocol::DwarfJob::Dig { target }
        | protocol::DwarfJob::Cut { target }
        | protocol::DwarfJob::Channel { target },
    ) = entity.job
    else {
        return None;
    };
    // The yaw from his cell to the target is the yaw of a step between them.
    entity_draw_rotation(entity.kind, Some(entity.pos), target)
}

/// 13.11 (Q5): the yaw toward the nearest campfire, while a dwarf stands by it (`gather` and
/// `state: idle`); a dwarf walking to it faces his steps. `None` otherwise.
///
/// NOTE: the nearest campfire in the mirror stands for the one he walked to (the wire does not
/// name it); the camp has one.
fn fire_yaw(entity: &protocol::Entity, mirror: &Mirror) -> Option<bevy::prelude::Quat> {
    if entity.idle != Some(protocol::IdleKind::Gather) || entity.state != protocol::JobState::Idle {
        return None;
    }
    let fire = mirror
        .entities()
        .filter(|fire| fire.kind == EntityKind::Campfire)
        .min_by_key(|fire| {
            let d = [0, 1, 2].map(|axis| i64::from(fire.pos[axis] - entity.pos[axis]));
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2], fire.id)
        })?;
    entity_draw_rotation(entity.kind, Some(entity.pos), fire.pos)
}

/// Whether a dwarf's DRAWN body has reached the cell the wire puts him in. The client walks him
/// there at `DWARF_WALK_CELLS_PER_SECOND`, about a second behind the wire. One rule for both the
/// dig facing (the blend) and the dig clip (`sync_dwarf_work`), so the two cannot disagree.
pub fn drawn_at_cell(entity: &protocol::Entity, translation: Vec3) -> bool {
    translation.distance(world_to_render(entity.pos) + entity_draw_offset(entity.kind)) <= 1e-4
}

impl DwarfHeadings {
    /// Call after EVERY `apply_delta`, before the next one overwrites the previous generation.
    pub fn record(&mut self, mirror: &Mirror) {
        for id in &mirror.changes().despawned {
            self.0.remove(id);
            self.1.remove(id);
            self.2.remove(id);
        }
        for &id in &mirror.changes().changed {
            let Some(entity) = mirror.entities().find(|entity| entity.id == id) else {
                continue;
            };
            let previous = mirror.previous_entity(id).map(|previous| previous.pos);
            let stepped = entity_draw_rotation(entity.kind, previous, entity.pos);
            if let Some(rotation) = stepped {
                self.0.insert(id, rotation);
            }
            // 12.5 AC6: a dwarf swinging at a dig faces the tile he is digging, a channel
            // included (12.9: he works it from the next tile). 13.11: one by the fire faces it.
            if let Some(rotation) = dig_yaw(entity).or_else(|| fire_yaw(entity, mirror)) {
                self.2.insert(id, rotation);
            } else if let Some(rotation) = self.2.remove(&id)
                && stepped.is_none()
            {
                // The dig ended where he stood: hold the rock-facing until his next step.
                self.0.insert(id, rotation);
            }
            if dwarf_clip(entity).swings() {
                // The same run continues only if he was already digging THIS job; a new job, or a
                // run after a walk, starts a new swing at this delta's tick.
                let continues = mirror.previous_entity(id).is_some_and(|previous| {
                    dwarf_clip(previous).swings() && previous.job == entity.job
                });
                if !(continues && self.1.contains_key(&id)) {
                    self.1.insert(id, mirror.tick());
                }
            } else {
                self.1.remove(&id);
            }
        }
    }

    /// A snapshot restarts every facing, and every swing at the snapshot's own tick.
    pub fn clear(&mut self, mirror: &Mirror) {
        self.0.clear();
        self.2 = mirror
            .entities()
            .filter_map(|entity| {
                dig_yaw(entity)
                    .or_else(|| fire_yaw(entity, mirror))
                    .map(|rotation| (entity.id, rotation))
            })
            .collect();
        self.1 = mirror
            .entities()
            .filter(|entity| dwarf_clip(entity).swings())
            .map(|entity| (entity.id, mirror.tick()))
            .collect();
    }
}

pub fn blend_entities(
    mirror: &Mirror,
    headings: &DwarfHeadings,
    clock: &mut TickClock,
    elapsed_seconds: f32,
    projected: &mut BlendQuery,
) {
    clock.advance(elapsed_seconds);
    let entities = mirror
        .entities()
        .map(|entity| (entity.id, entity))
        .collect::<std::collections::BTreeMap<_, _>>();
    let items = mirror
        .items()
        .map(|item| (item.id, item))
        .collect::<std::collections::BTreeMap<_, _>>();
    let stacks = item_stacks(mirror);
    let carried = entities
        .values()
        .filter_map(|entity| entity.carrying)
        .collect::<std::collections::BTreeSet<_>>();
    for (marker, mut transform, walk_phase, parent, motion) in projected.iter_mut() {
        if let Some(entity) = entities.get(&marker.0) {
            let previous = mirror
                .previous_entity(marker.0)
                .map(|previous| previous.pos);
            let delivered = blended_translation(previous, entity.pos, clock.factor())
                + entity_draw_offset(entity.kind);
            // Written HERE for the same reason translation and rotation are: this is the sole
            // writer of the dwarf's drawn position, so it is the only place that can pace him
            // across the ground and measure what he covered.
            //
            // A dwarf WALKS to his delivered cell instead of being lerped into it across one
            // tick. The wire only says which cell he is in; spreading that change over a single
            // 100 ms tick drew a 1.6 m stride in a tenth of a second, and no gait cycle survives
            // being played 32 times a second. Everything else still takes the delivered blend.
            match walk_phase {
                Some(mut walk) => {
                    let from = walk.last.unwrap_or(delivered);
                    let remaining = delivered - from;
                    let gap = remaining.length();
                    let drawn = if gap > DWARF_WALK_SNAP_CELLS || gap <= f32::EPSILON {
                        delivered
                    } else {
                        let step = (DWARF_WALK_CELLS_PER_SECOND
                            * walk_speed_ratio(mirror.speed())
                            * elapsed_seconds)
                            .min(gap);
                        from + remaining / gap * step
                    };
                    let travelled = (drawn - from).length();
                    if travelled <= DWARF_WALK_SNAP_CELLS {
                        // Render units are CELLS and a cell is 1.6 m, so divide by the
                        // metres-to-cells factor to get the metres the stride is measured in.
                        walk.distance = (walk.distance + travelled / METRES_TO_CELLS)
                            .rem_euclid(DWARF_WALK_STRIDE_METRES);
                    }
                    walk.last = Some(drawn);
                    transform.translation = drawn;
                }
                None => transform.translation = delivered,
            }
            // Rotation is written HERE as well as at the spawn, for the same reason the offset is:
            // this is the sole writer after the spawn frame, so a facing set only at the spawn
            // would be correct for exactly one frame. No heading means hold what is already there.
            if let Some(rotation) = headings.0.get(&marker.0) {
                transform.rotation = *rotation;
            }
            if let Some(rotation) = headings
                .2
                .get(&marker.0)
                .filter(|_| drawn_at_cell(entity, transform.translation))
            {
                transform.rotation = *rotation;
            }
        } else if let Some(item) = items
            .get(&marker.0)
            .filter(|_| parent.is_none() && motion.is_none() && !carried.contains(&marker.0))
        {
            // A carried item has a parent and is placed by `sync_dwarf_work`, not here. So is one
            // the wire says is carried but that is not parented yet (the hauler is still walking
            // in: its wire position is the hauler's tile, and following it would slide the stone),
            // and one mid set-down (`ItemMotion`).
            //
            // Items have no previous wire state; snapping is the only wire-true presentation.
            // Must go through `item_translation` for the same reason the spawn does: this is the
            // sole writer of translation after spawn, so a bare `world_to_render` here would lift
            // every item back off the tile floor on the frame after it appeared.
            transform.translation = item_translation(item.pos, item.kind, stacks[&item.id]);
        }
    }
}

fn terrain_material(mirror: &Mirror, position: [i32; 3]) -> Material {
    match mirror.tile(position) {
        Some(Tile::Solid(material) | Tile::Ramp(material)) => material,
        Some(Tile::Empty) | None => Material::Stone,
    }
}

fn terrain_transform(mirror: &Mirror, position: [i32; 3]) -> Transform {
    Transform::from_translation(world_to_render(position))
        .with_scale(Vec3::splat(foliage_scale(mirror, position)))
}

/// Keeps cube foliage readable as sparse spruce branches instead of a solid square canopy.
pub fn foliage_scale(mirror: &Mirror, position: [i32; 3]) -> f32 {
    if terrain_material(mirror, position) != Material::TreeFoliage {
        return 1.0;
    }
    let foliage_above = (1..=2)
        .take_while(|offset| {
            matches!(
                mirror.tile([position[0], position[1], position[2] + offset]),
                Some(Tile::Solid(Material::TreeFoliage))
            )
        })
        .count();
    // Trimmed at round 7 — full-scale crowns made the boot4 foreground read as clutter.
    match foliage_above {
        0 => 0.62,
        1 => 0.78,
        _ => 0.95,
    }
}

/// How far a cap sits above the cell top it paints, to stay off the cube's own top face.
///
/// The slab this replaced was 0.08 tall and centred 0.54 up, so it already occupied this band;
/// the lift is what remains of it once the thickness is gone.
const SNOW_CAP_LIFT: f32 = 0.01;

/// Settled snow on the `--subdiv 1` control path: the cell's top face, and nothing else.
///
/// RULING 2 (story 10.8): stone flanks under a snow cap, and the k=4 fine path is the winner.
/// This was a `Cuboid::new(1.02, 0.08, 1.02)` slab, and a slab's four vertical sides are snow --
/// silvered walls on every trench, plus a 2% overhang lying over whatever the neighbour is. The
/// fine path has no such faces because it PAINTS the top faces and adds no thickness at all
/// (`build_chunk_meshes`), so the control path is made to do the same thing: one quad, one
/// normal. `Vec3::Y` is `world_vector_to_render(Vec3::Z)`, which is the up-normal the fine
/// mesher builds for a top face -- the two paths are pinned to agree in render space by
/// `both_terrain_paths_paint_a_capped_cell_snow_on_its_top_face_only`.
fn snow_cap_mesh() -> Mesh {
    Mesh::from(Plane3d::new(Vec3::Y, Vec2::splat(0.5)))
}

fn spawn_snow_cap(
    commands: &mut Commands,
    assets: &ProjectionAssets,
    mirror: &Mirror,
    position: [i32; 3],
) {
    commands.spawn((
        SnowCap(position),
        ClientLocal,
        Mesh3d(assets.snow_cap_mesh.clone()),
        MeshMaterial3d(assets.slot(TerrainSlot::SnowCap, rim_level(position, mirror.dims()))),
        Transform::from_translation(world_to_render(position) + Vec3::Y * (0.5 + SNOW_CAP_LIFT)),
    ));
}

/// How far into the world-edge dissolve a tile sits: 0 for the interior, `RIM_LEVELS - 1` at
/// the boundary itself. The whole visible skyline at the boot framing IS the map boundary
/// (measured: silhouette depths 86-145 units against a camp at 71), so distance fog tight
/// enough to hide it also erases the valley. Keying the dissolve to world position instead of
/// camera depth removes the edge at every zoom without touching the interior.
pub fn rim_level(position: [i32; 3], dims: Dims) -> usize {
    let to_edge = position[0]
        .min(dims.x as i32 - 1 - position[0])
        .min(position[1])
        .min(dims.y as i32 - 1 - position[1])
        .max(0);
    if to_edge >= RIM_WIDTH {
        return 0;
    }
    // Quadratic ease: the dissolve stays subtle through its inner half and commits to the sky
    // only near the boundary. The linear 5-step/10-tile ramp read as a hard band on the boot4
    // vehicle capture (Wolf: "falloff to sky is too sharp").
    let steps = (RIM_LEVELS - 1) as i32;
    let inward = RIM_WIDTH - to_edge;
    ((inward * inward * steps) / (RIM_WIDTH * RIM_WIDTH)).clamp(0, steps) as usize
}

/// How many tiles inward the dissolve reaches.
pub const RIM_WIDTH: i32 = 26;

/// An exposed spruce crown catches snow light. This is a MATERIAL swap, not a terrain cap:
/// capping foliage puts a bright slab on every ground-level skirt tile and buries the landform.
///
/// RULED 2026-08-29 (Wolf, at 9.4's review): the sky-exposure test ALONE did exactly what the line
/// above says it was chosen to avoid. `place_trees` stamps a foliage ring at `surface + 1`, and
/// those skirt cells have open sky beside the trunk, so 1,246 of 1,824 ground-level skirt cells
/// (68 %) were taking the bright crown colour — a lit ring sitting ON the ground around every
/// trunk, which is what "snow cover" read wrong as. Snow now additionally requires the cell NOT to
/// rest directly on the ground: a crown sits on more tree, never on terrain.
pub fn has_snow_laden_crown(mirror: &Mirror, position: [i32; 3]) -> bool {
    terrain_material_at(mirror, position) == Some(Material::TreeFoliage)
        && !matches!(
            mirror.tile([position[0], position[1], position[2] + 1]),
            Some(Tile::Solid(_) | Tile::Ramp(_))
        )
        && !rests_on_the_ground(mirror, position)
}

/// Whether the cell directly below is terrain rather than tree. Foliage resting on the ground is a
/// SKIRT, not a crown — see `has_snow_laden_crown`.
// NOTE: 12.10 ore counts as stone here, though no tree grows on it: ore is interior rock.
fn rests_on_the_ground(mirror: &Mirror, position: [i32; 3]) -> bool {
    matches!(
        terrain_material_at(mirror, [position[0], position[1], position[2] - 1]),
        Some(
            Material::Stone
                | Material::Soil
                | Material::Ice
                | Material::Snow
                | Material::Tetrahedrite
                | Material::Bloodstone
        )
    )
}

/// Foliage is DRAWN at 0.62-0.95 of its cell (`foliage_scale`) so a crown reads as sparse
/// branches rather than a block. The pick marches full unit cells, so treating foliage as
/// pickable would claim the ~62% of the cell face the player is plainly seeing through, and
/// would occlude whatever is behind it. The pick excludes it so pick geometry and drawn
/// geometry agree.
pub(crate) fn is_tree_foliage(mirror: &Mirror, position: [i32; 3]) -> bool {
    // NOTE: matched directly rather than through `terrain_material_at`, whose exact expression
    // is story 5.4's sabotage anchor for the snow-cap swap. Sharing it made that row ambiguous
    // and it stopped applying — a row that cannot apply pins nothing.
    matches!(
        mirror.tile(position),
        Some(Tile::Solid(Material::TreeFoliage) | Tile::Ramp(Material::TreeFoliage))
    )
}

fn is_tree(mirror: &Mirror, position: [i32; 3]) -> bool {
    matches!(
        terrain_material_at(mirror, position),
        Some(Material::TreeTrunk | Material::TreeFoliage)
    )
}

/// A tree's cells occupy its trunk column and the one-cell crown ring. A delta arrives after it
/// has changed the mirror, so checking `is_tree` alone loses a just-dug foliage cell; retain the
/// mesh root long enough to rebuild or retire it from this conservative footprint.
fn tree_mesh_might_cover(base: [i32; 3], position: [i32; 3]) -> bool {
    position[2] >= base[2]
        && (position[0] - base[0]).abs() <= 1
        && (position[1] - base[1]).abs() <= 1
}

/// The material actually present, distinguishing air from the `terrain_material` fallback.
fn terrain_material_at(mirror: &Mirror, position: [i32; 3]) -> Option<Material> {
    match mirror.tile(position) {
        Some(Tile::Solid(material) | Tile::Ramp(material)) => Some(material),
        Some(Tile::Empty) | None => None,
    }
}

/// The cap is presentation-only: wire terrain remains its original material.
/// NOTE: soil is excluded because soil is never the natural surface here — the world's skin is
/// snow and ice, and soil only becomes sky-exposed when something DUG the tile above it. Capping
/// it drew fresh snow (146,158,184) on the trench floor, brighter than the snow it replaced
/// (136,150,178), so an excavation erased itself the moment it finished. Measured before the
/// change: 1,016 soil tiles are already exposed at boot and NONE of them carried a cap (they all
/// have solid rock above), so this alters exactly 0 of the 5,716 caps in the approved boot frame.
// NOTE: 12.10 ore is excluded for soil's reason (Wolf, review run 1). It is never exposed at boot,
// so the only way it meets the sky is a dig, and a cap would paint the vein a tunnel was dug to find.
pub fn has_snow_cap(mirror: &Mirror, position: [i32; 3]) -> bool {
    matches!(
        mirror.tile(position),
        Some(Tile::Solid(material) | Tile::Ramp(material))
            if material != Material::Ice
                && material != Material::TreeFoliage
                && material != Material::Soil
                && material != Material::Tetrahedrite
                && material != Material::Bloodstone
    ) && !matches!(
        mirror.tile([position[0], position[1], position[2] + 1]),
        Some(Tile::Solid(_) | Tile::Ramp(_))
    )
}

impl ProjectionAssets {
    fn slot(&self, slot: TerrainSlot, level: usize) -> Handle<StandardMaterial> {
        self.terrain[slot as usize][level.min(RIM_LEVELS - 1)].clone()
    }

    fn terrain_material(&self, mirror: &Mirror, position: [i32; 3]) -> Handle<StandardMaterial> {
        let level = rim_level(position, mirror.dims());
        if has_snow_laden_crown(mirror, position) {
            return self.slot(TerrainSlot::FoliageCrown, level);
        }
        self.slot(TerrainSlot::of(terrain_material(mirror, position)), level)
    }

    fn entity_material(&self, kind: EntityKind) -> Handle<StandardMaterial> {
        match kind {
            EntityKind::Dwarf => self.dwarf.clone(),
            EntityKind::Torch => self.torch.clone(),
            EntityKind::Campfire => self.campfire.clone(),
        }
    }

    fn bush_mesh(&self, state: PlantState) -> Handle<Mesh> {
        match state {
            PlantState::Ripe => self.bush_ripe_mesh.clone(),
            PlantState::Growing => self.bush_growing_mesh.clone(),
        }
    }

    fn bush_material(&self, marked: bool) -> Handle<StandardMaterial> {
        if marked {
            self.bush_marked.clone()
        } else {
            self.bush.clone()
        }
    }

    fn designation_material(&self, kind: DesignationKind) -> Handle<StandardMaterial> {
        match kind {
            DesignationKind::Dig => self.dig_mark.clone(),
            DesignationKind::Channel => self.channel_mark.clone(),
            DesignationKind::Cut => self.cut_mark.clone(),
            // Never a slab: the reconcile skips forage marks and tints the bush instead.
            DesignationKind::Forage => self.bush_marked.clone(),
        }
    }

    fn tree_scene(&self, variant: TreeVariant) -> Handle<WorldAsset> {
        self.trees[match variant {
            TreeVariant::Tree01 => 0,
            TreeVariant::Tree02 => 1,
            TreeVariant::Tree03 => 2,
            TreeVariant::Tree04R => 3,
        }]
        .clone()
    }

    pub fn tree_scenes_loaded(&self, asset_server: &AssetServer) -> bool {
        self.trees
            .iter()
            .all(|scene| asset_server.is_loaded_with_dependencies(scene.id()))
    }

    pub fn dwarf_scene_loaded(&self, asset_server: &AssetServer) -> bool {
        asset_server.is_loaded_with_dependencies(self.dwarf_scene.id())
    }
}

/// The trunk columns a mesh actually carries, keyed by column so a cell can ask in O(1).
///
/// Every tree cell OUTSIDE this cover falls back to the cube path. That fallback is the point:
/// `tree_meshes` REJECTS a column it cannot represent, and both spawn paths filter tree cells out
/// of the terrain, so before this existed a rejected column was drawn by the mesh path and the
/// cube path neither — the tree simply vanished, silently, with the cut-face oracle rejecting it
/// on both sides at once and reporting a match.
#[derive(Default)]
pub(crate) struct TreeCover {
    bases: BTreeMap<[i32; 2], i32>,
}

impl TreeCover {
    pub(crate) fn from_meshes<'a>(meshes: impl IntoIterator<Item = &'a [i32; 3]>) -> Self {
        Self {
            bases: meshes
                .into_iter()
                .map(|base| ([base[0], base[1]], base[2]))
                .collect(),
        }
    }

    /// A cell is carried by a mesh when a meshed column inside the one-cell crown ring starts at
    /// or below it — the same conservative footprint `tree_mesh_might_cover` uses for dirt, and
    /// safe to reuse because `place_trees` keeps trunks three cells apart in Chebyshev, so two
    /// rings never overlap.
    ///
    /// NOTE: this answers "does a mesh draw this cell", NOT "is this cell a tree". It is
    /// deliberately conservative and returns true for the plain terrain inside a crown ring, so
    /// it must only ever be consulted for cells that are already known to be tree cells.
    pub(crate) fn covers(&self, position: [i32; 3]) -> bool {
        (-1..=1).any(|dx| {
            (-1..=1).any(|dy| {
                let column = [position[0] + dx, position[1] + dy];
                self.bases.get(&column).is_some_and(|base_z| {
                    tree_mesh_might_cover([column[0], column[1], *base_z], position)
                })
            })
        })
    }
}

/// Whether a mesh draws this cell, and therefore the terrain path must not. Its complement over
/// tree cells is the fallback: a tree cell no mesh carries is drawn as cubes, exactly as it was
/// before mesh trees.
fn is_mesh_drawn_tree(mirror: &Mirror, position: [i32; 3], cover: &TreeCover) -> bool {
    is_tree(mirror, position) && cover.covers(position)
}

/// The single mesh rule, shared by the whole-world sweep and by the re-derivation of one changed
/// column, so the incremental path can never classify a tree differently from a full rebuild.
fn classify_trunk_column(
    x: i32,
    y: i32,
    base_z: i32,
    top_z: i32,
    cells: i32,
    slice_level: i32,
) -> Option<([i32; 3], TreeVariant)> {
    if base_z > slice_level {
        return None;
    }
    // `TreeMesh`'s doc comment promised a CONTIGUOUS column and nothing checked it. A dwarf
    // digging one mid-trunk cell leaves min and max untouched, so the client redrew an unbroken
    // pine over a hole the sim had already stored — no panic, no log, no test. A gapped column is
    // rejected here and falls back to cubes, which is exactly what drew it before mesh trees.
    if top_z - base_z + 1 != cells {
        return None;
    }
    let height = top_z - base_z + 2;
    let variant = match height {
        4 => TreeVariant::Tree01,
        5 if tree_variant_hash(x, y).is_multiple_of(2) => TreeVariant::Tree02,
        5 => TreeVariant::Tree03,
        6 => TreeVariant::Tree04R,
        // Worldgen has pinned this range since story 9.4. A malformed snapshot must
        // not silently stretch a signed-off mesh into a new resolution contract.
        _ => return None,
    };
    Some(([x, y, base_z], variant))
}

/// The trunk extent of one column: lowest cell, highest cell, and how many cells there actually
/// are. The third value is what makes a gap visible — without it a dug column is indistinguishable
/// from a whole one.
fn trunk_column_extent(mirror: &Mirror, x: i32, y: i32) -> Option<(i32, i32, i32)> {
    let mut extent: Option<(i32, i32, i32)> = None;
    for z in 0..mirror.dims().z as i32 {
        if terrain_material_at(mirror, [x, y, z]) == Some(Material::TreeTrunk) {
            extent = Some(match extent {
                Some((base, _, cells)) => (base, z, cells + 1),
                None => (z, z, 1),
            });
        }
    }
    extent
}

/// Re-derives ONE column. The incremental path uses this instead of `tree_meshes` because a
/// whole-world sweep on every tree-touching delta is the ~130 ms stall the terrain path already
/// carries `targets` to avoid; measured at 43-63 ms here on a 128x128x32 world.
fn tree_mesh_for_column(
    mirror: &Mirror,
    x: i32,
    y: i32,
    slice_level: i32,
) -> Option<([i32; 3], TreeVariant)> {
    let (base_z, top_z, cells) = trunk_column_extent(mirror, x, y)?;
    classify_trunk_column(x, y, base_z, top_z, cells, slice_level)
}

/// The cover an incremental pass draws with, and the cells whose draw path that pass changes.
///
/// No whole-world sweep: live `TreeMesh` entities already name every meshed column, so only the
/// columns the dirty tiles can reach are re-derived from the mirror. Returns the re-derivations
/// too, so the tree branch respawns from the same answer the terrain branch drew against — if the
/// two disagree, a tree is drawn twice or not at all.
struct IncrementalTrees {
    cover: TreeCover,
    /// Every column the dirty tiles could reach, re-derived: `Some` is the mesh it should now
    /// have, `None` means the mesh rule rejects it and the cube fallback owns it.
    rederived: BTreeMap<[i32; 2], Option<([i32; 3], TreeVariant)>>,
    /// The tree cells whose DRAW PATH changed, which the terrain branches must respawn.
    fallback_cells: Vec<[i32; 3]>,
}

fn incremental_tree_cover(
    live: &[[i32; 3]],
    mirror: &Mirror,
    slice_level: i32,
    dirty_tiles: &[[i32; 3]],
) -> IncrementalTrees {
    let mut touched = BTreeSet::<[i32; 2]>::new();
    for position in dirty_tiles {
        for dx in -1..=1 {
            for dy in -1..=1 {
                touched.insert([position[0] + dx, position[1] + dy]);
            }
        }
    }
    let rederived = touched
        .iter()
        .map(|&[x, y]| ([x, y], tree_mesh_for_column(mirror, x, y, slice_level)))
        .collect::<BTreeMap<_, _>>();
    let mut bases = live
        .iter()
        .map(|base| ([base[0], base[1]], base[2]))
        .collect::<BTreeMap<[i32; 2], i32>>();
    // A column that gains or loses its mesh changes how EVERY cell of that tree is drawn, not
    // only the cell that was dug: the mesh carried a whole 3x3 crown ring, so the cube fallback
    // has to be spawned across all of it or the tree comes back as a fragment.
    let mut fallback_cells = Vec::new();
    for (column, result) in &rederived {
        let was = bases.get(column).copied();
        let now = result.map(|(base, _)| base[2]);
        match now {
            Some(base_z) => {
                bases.insert(*column, base_z);
            }
            None => {
                bases.remove(column);
            }
        }
        if was == now {
            continue;
        }
        for dx in -1..=1 {
            for dy in -1..=1 {
                for z in 0..mirror.dims().z as i32 {
                    let position = [column[0] + dx, column[1] + dy, z];
                    if is_tree(mirror, position) {
                        fallback_cells.push(position);
                    }
                }
            }
        }
    }
    IncrementalTrees {
        cover: TreeCover { bases },
        rederived,
        fallback_cells,
    }
}

/// The cover a full rebuild draws with. O(world), which is what a full rebuild already is.
pub(crate) fn tree_cover_at(mirror: &Mirror, level: i32) -> TreeCover {
    TreeCover::from_meshes(tree_meshes(mirror, level).iter().map(|(base, _)| base))
}

/// The sim sends tree tiles, not tree identities. Rebuild one mesh tree from every trunk column
/// so presentation stays off the wire and BTreeMap's coordinate order fixes the result.
fn tree_meshes(mirror: &Mirror, slice_level: i32) -> Vec<([i32; 3], TreeVariant)> {
    let mut columns = BTreeMap::<[i32; 2], (i32, i32, i32)>::new();
    for_each_position(mirror.dims(), |[x, y, z]| {
        if terrain_material_at(mirror, [x, y, z]) == Some(Material::TreeTrunk) {
            columns
                .entry([x, y])
                .and_modify(|(base, top, cells)| {
                    *base = (*base).min(z);
                    *top = (*top).max(z);
                    *cells += 1;
                })
                .or_insert((z, z, 1));
        }
    });
    columns
        .into_iter()
        .filter_map(|([x, y], (base_z, top_z, cells))| {
            classify_trunk_column(x, y, base_z, top_z, cells, slice_level)
        })
        .collect()
}

/// NOTE: this shares `tree_meshes` with the spawn path, so it can only catch a despawn or
/// incremental leak — never a defect INSIDE the mesh rule, which would move both sides together.
/// The independent check is `assert_no_tree_is_undrawn`, which compares the MIRROR against what
/// was actually drawn and routes through neither.
pub fn expected_tree_mesh_count(mirror: &Mirror, slice_level: i32) -> usize {
    tree_meshes(mirror, slice_level).len()
}

/// Every tree cell at or below the cut, from the mirror alone. The capture oracle's independent
/// side: it knows nothing about the mesh rule, so a column that stops being drawn by BOTH paths
/// shows up here as a cell nothing accounts for.
pub fn tree_cells_at_or_below(mirror: &Mirror, slice_level: i32) -> Vec<[i32; 3]> {
    let mut cells = Vec::new();
    for_each_position(mirror.dims(), |position| {
        if position[2] <= slice_level && is_tree(mirror, position) {
            cells.push(position);
        }
    });
    cells
}

/// Stable across Rust releases, unlike `DefaultHasher`. FNV-1a over the column, then over each
/// extra word.
///
/// NOTE: `extra` is EMPTY for the variant draw, not a zero word. FNV-1a mixes every byte, so
/// appending a zero salt is not a no-op — it would have reshuffled which pine each column gets,
/// a look change nobody asked for, while looking like a pure refactor.
fn tree_hash(x: i32, y: i32, extra: &[u32]) -> u32 {
    let mut hash = 0x811C_9DC5_u32;
    for value in [x as u32, y as u32].iter().chain(extra) {
        for byte in value.to_le_bytes() {
            hash ^= u32::from(byte);
            hash = hash.wrapping_mul(0x0100_0193);
        }
    }
    hash
}

/// Only x/y shape the 5-cell tie-break. Unsalted, and it must stay that way: this is the shipped
/// species assignment.
fn tree_variant_hash(x: i32, y: i32) -> u32 {
    tree_hash(x, y, &[])
}

/// A SEPARATE draw, so yaw does not correlate with variant. Keying both off one value would make
/// every Tree02 face the same way, which is the repetition this exists to break.
fn tree_yaw_hash(x: i32, y: i32) -> u32 {
    tree_hash(x, y, &[YAW_SALT])
}

const YAW_SALT: u32 = 0x5941_5721;

/// One-shot state for `report_tree_meshes_once`.
#[derive(Resource, Default)]
pub struct TreeReportState {
    pub reported: bool,
    /// Tracked separately from `reported` ON PURPOSE. Sharing one flag gated the dwarf line on the
    /// TREES' readiness, and measured at `--z 0` and `--z 5` -- where no tree is above the cut --
    /// the dwarf line then never printed at all, though five dwarves were drawn. An instrument
    /// that goes quiet exactly when the scene is unusual is worse than none.
    dwarves_reported: bool,
    frames: u32,
    /// Set on the first frame this system runs, so the wall-clock half of the deadline measures
    /// the wait itself rather than process start.
    started: Option<Instant>,
}

/// Reports what the client ACTUALLY drew, once, on EVERY run -- windowed included.
///
/// The startup line can only ever speak for bytes compiled in. This is the line that says the
/// scenes decoded and the meshes reached the world, and until now that evidence was produced only
/// under `--headless --capture` -- i.e. never in the windowed run the vehicle sitting actually
/// does, which is the one run where a human is looking for it.
pub fn report_tree_meshes_once(
    mut state: ResMut<TreeReportState>,
    trees: Query<&TreeMesh>,
    // Scene-drawn PROJECTED entities are exactly the dwarves: trees carry `WorldAssetRoot` too but
    // are client-local and never `WorldProjected`, so this counts what it says without a mirror.
    scene_entities: Query<&WorldAssetRoot, With<WorldProjected>>,
    // AD-14 says every drawable entity is either `WorldProjected` or `ClientLocal`. Scene children
    // are neither: `WorldAssetRoot` spawns them at runtime and `classify_client_local` runs once at
    // `PostStartup`, so nothing ever reaches them. Counted here because the two partition tests
    // cannot see it -- both fixtures are `MinimalPlugins` with no `AssetServer`, so no scene ever
    // loads and no child is ever spawned in them.
    unmarked: UnmarkedQuery,
    assets: Option<Res<ProjectionAssets>>,
    asset_server: Option<Res<AssetServer>>,
    scene_source: Option<Res<SceneSource>>,
) {
    if state.reported && state.dwarves_reported {
        return;
    }
    state.frames += 1;
    let elapsed = state.started.get_or_insert_with(Instant::now).elapsed();
    let deadline_reached = report_deadline_reached(state.frames, elapsed);
    let (loaded, dwarf_loaded) = assets
        .zip(asset_server)
        .map_or((false, false), |(a, server)| {
            (a.tree_scenes_loaded(&server), a.dwarf_scene_loaded(&server))
        });
    let spawned = trees.iter().count();
    let dwarves = scene_entities.iter().count();
    // Read from the resource rather than printed as a literal. The previous `source=embedded` said
    // the same word with `--assets` pointed anywhere, which is the shape of a guard that reads text
    // the mechanism cannot move.
    let source = scene_source.as_deref().cloned().unwrap_or_default().label();
    // Report on success, or give up and report the FAILURE rather than staying silent: a line
    // that only ever appears when things worked is not an instrument.
    // The dwarf's counterpart, on its OWN readiness. Wolf's first vehicle run of the seam printed
    // the tree line and nothing about the dwarf, so the output could not say whether the authored
    // scene had loaded at all.
    if !state.dwarves_reported && ((dwarf_loaded && dwarves > 0) || deadline_reached) {
        state.dwarves_reported = true;
        eprintln!("gui dwarves: meshes={dwarves} scenes_loaded={dwarf_loaded} source={source}");
        // MEASURED 2026-09-06 at the boot slice: 1075 = 265 trees x 4 + 5 dwarves x 3, base 0.
        // The pines have carried this since 10.4; the dwarf adds 15 of it, 1.4%. Printed rather
        // than asserted because fixing it is a design change to how scene children are classified,
        // and that is bigger than the story that made it visible. An unmeasured hole gets argued
        // about; a printed one gets closed.
        eprintln!(
            "gui partition: unmarked={} (transform-bearing entities with neither marker)",
            unmarked.iter().count()
        );
    }
    if !state.reported && ((loaded && spawned > 0) || deadline_reached) {
        state.reported = true;
        eprintln!(
            "gui trees: meshes={spawned} scenes_loaded={loaded} source={source} frames={}",
            state.frames
        );
    }
}

/// The last `gui trees: materials=` line printed, so a test reads what the system said.
#[derive(Resource, Default)]
pub struct PineMaterialsReport(pub String);

/// #173's instrument: once the trees are reported loaded, says how many distinct materials the pine
/// meshes use and how many PINES wear each (a pine with two meshes on one material counts once),
/// and says it again whenever that changes. A label is the GLB material name, or `cut-tint`.
pub fn report_pine_materials(
    state: Res<TreeReportState>,
    mut report: ResMut<PineMaterialsReport>,
    tint: Option<Res<CutTint>>,
    meshes: Query<(
        BevyEntity,
        &MeshMaterial3d<StandardMaterial>,
        Option<&bevy::gltf::GltfMaterialName>,
    )>,
    trees: Query<(), With<TreeMesh>>,
    parents: Query<&ChildOf>,
) {
    if !state.reported {
        return;
    }
    let mut handles = BTreeSet::new();
    let mut wearing: BTreeSet<(BevyEntity, String)> = BTreeSet::new();
    for (mesh, material, name) in &meshes {
        let mut pine = mesh;
        while !trees.contains(pine) {
            match parents.get(pine) {
                Ok(parent) => pine = parent.0,
                Err(_) => break,
            }
        }
        if !trees.contains(pine) {
            continue;
        }
        handles.insert(material.0.id());
        let label = if tint.as_ref().is_some_and(|tint| tint.0 == material.0) {
            "cut-tint".to_string()
        } else {
            name.map_or("unnamed".to_string(), |name| name.0.clone())
        };
        wearing.insert((pine, label));
    }
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, label) in &wearing {
        *counts.entry(label).or_default() += 1;
    }
    if counts.is_empty() {
        return;
    }
    let labels: Vec<String> = counts.iter().map(|(l, n)| format!("{l}:{n}")).collect();
    let line = format!(
        "gui trees: materials={} [{}]",
        handles.len(),
        labels.join(", ")
    );
    if report.0 != line {
        eprintln!("{line}");
        report.0 = line;
    }
}

/// Long enough for the embedded scenes to decode on a software renderer, short enough that a
/// human sees the verdict during a sitting.
const TREE_REPORT_DEADLINE_FRAMES: u32 = 600;

/// The SAME intent as the frame deadline, expressed in the unit that intent is actually about.
///
/// "Short enough that a human sees the verdict during a sitting" is a claim about TIME, but it was
/// only ever enforced in FRAMES, so its real cost scaled with how fast the machine renders. On the
/// vehicle 600 frames is ten seconds; on this devpod's software renderer it is over three minutes
/// (0.313 s/frame, measured 2026-09-08). Two below-the-cut pixel guards have no dwarves to report
/// on, so they cannot fire on success and must sit out the whole deadline — 44% of every full
/// gate's rendered frames went on waiting for a line that says "I drew nothing".
///
/// Whichever limit trips first ends the wait, so the vehicle is unchanged and the slow renderer
/// stops paying frame-rate tax on a wall-clock promise.
const TREE_REPORT_DEADLINE: Duration = Duration::from_secs(12);

/// Extracted so the deadline can be tested without standing up the whole render world.
fn report_deadline_reached(frames: u32, elapsed: Duration) -> bool {
    frames >= TREE_REPORT_DEADLINE_FRAMES || elapsed >= TREE_REPORT_DEADLINE
}

fn spawn_tree_meshes(
    commands: &mut Commands,
    assets: &ProjectionAssets,
    mirror: &Mirror,
    slice_level: i32,
) {
    for (base, variant) in tree_meshes(mirror, slice_level) {
        spawn_tree_mesh(commands, assets, base, variant);
    }
}

fn spawn_tree_mesh(
    commands: &mut Commands,
    assets: &ProjectionAssets,
    base: [i32; 3],
    variant: TreeVariant,
) {
    // NOTE: slice rendering shows a whole tree once its base is at or below the cut; meshes
    // are not clipped to the slice because mesh clipping has no second use yet.
    // Quarter turns about the vertical, so 265 copies of four meshes do not all face the camera
    // identically. The bench has always done this and said why; the client did not, so the frame
    // Wolf approved as candidate D differed from the one the client actually draws.
    let yaw = (tree_yaw_hash(base[0], base[1]) % 4) as f32 * std::f32::consts::FRAC_PI_2;
    commands.spawn((
        TreeMesh(base),
        WorldAssetRoot(assets.tree_scene(variant)),
        Transform::from_translation(world_to_render(base) - Vec3::Y * 0.5)
            .with_rotation(bevy::math::Quat::from_rotation_y(yaw))
            .with_scale(Vec3::splat(0.625)),
    ));
}

pub fn terrain_positions(mirror: &Mirror) -> Vec<[i32; 3]> {
    terrain_positions_at(mirror, mirror.dims().z.saturating_sub(1) as i32)
}

/// The client-local draw set at a slice: retain full-depth exposure, then add the terrain floor
/// at the selected z. The latter arm is what makes a cut a filled cross-section rather than a
/// hollow shell; `is_exposed` remains the full-depth rule for ramps and the existing oracle.
/// The draw set restricted to the cells that can feed `targets`.
///
/// A partial rebuild must not pay for a whole-world scan; that scan was ~130 ms on the real world
/// against ~76 ms of meshing for the chunks it fed. The bounds are each target chunk's cell range
/// grown by one, which is exactly the reach `touches_chunks` allows.
fn terrain_positions_near(
    mirror: &Mirror,
    level: i32,
    targets: &BTreeSet<[i32; 3]>,
) -> Vec<[i32; 3]> {
    let dims = mirror.dims();
    let level = level.clamp(0, dims.z.saturating_sub(1) as i32);
    let limit = [dims.x as i32, dims.y as i32, dims.z as i32];
    let mut positions = Vec::new();
    let mut visited = BTreeSet::new();
    for chunk in targets {
        let low: [i32; 3] =
            std::array::from_fn(|axis| (chunk[axis] * TERRAIN_CHUNK_EDGE - 1).max(0));
        let high: [i32; 3] = std::array::from_fn(|axis| {
            ((chunk[axis] + 1) * TERRAIN_CHUNK_EDGE).min(limit[axis] - 1)
        });
        for z in low[2]..=high[2] {
            for y in low[1]..=high[1] {
                for x in low[0]..=high[0] {
                    let position = [x, y, z];
                    if visited.insert(position) && is_visible_at_slice(mirror, position, level) {
                        positions.push(position);
                    }
                }
            }
        }
    }
    positions
}

pub fn terrain_positions_at(mirror: &Mirror, level: i32) -> Vec<[i32; 3]> {
    terrain_positions_at_with_cover(mirror, level, &tree_cover_at(mirror, level))
}

/// The same draw set against a cover the caller already has, so a rebuild derives it once rather
/// than sweeping the world twice for the same answer.
pub(crate) fn terrain_positions_at_with_cover(
    mirror: &Mirror,
    level: i32,
    cover: &TreeCover,
) -> Vec<[i32; 3]> {
    let level = level.clamp(0, mirror.dims().z.saturating_sub(1) as i32);
    let mut positions = Vec::new();
    for_each_position(mirror.dims(), |position| {
        if is_visible_to_terrain_at_slice(mirror, position, level, cover)
            && !is_mesh_drawn_tree(mirror, position, cover)
        {
            positions.push(position);
        }
    });
    positions
}

/// Whether any solid or ramp tile sits strictly above `level`. This is what makes the readout's
/// surface/underground claim true — `level == top` only says where the cut is, never whether
/// anything covers it. Scans top-down and returns on the first hit, so the common case (rock
/// directly overhead) costs one lookup.
pub fn has_terrain_above(mirror: &Mirror, level: i32) -> bool {
    let dims = mirror.dims();
    let top = dims.z.saturating_sub(1) as i32;
    for z in ((level + 1)..=top).rev() {
        for y in 0..dims.y as i32 {
            for x in 0..dims.x as i32 {
                if matches!(mirror.tile([x, y, z]), Some(Tile::Solid(_) | Tile::Ramp(_))) {
                    return true;
                }
            }
        }
    }
    false
}

pub(crate) fn is_visible_at_slice(mirror: &Mirror, position: [i32; 3], level: i32) -> bool {
    position[2] <= level
        && (is_exposed(mirror, position)
            || (position[2] == level
                && matches!(mirror.tile(position), Some(Tile::Solid(_) | Tile::Ramp(_)))))
}

fn terrain_id([x, y, z]: [i32; 3], dims: Dims) -> u32 {
    x as u32 + y as u32 * dims.x + z as u32 * dims.x * dims.y
}

fn for_each_position(dims: Dims, mut visit: impl FnMut([i32; 3])) {
    // NOTE: `Dims` comes from validated snapshots; this loop is intentionally direct
    // rather than adding a one-use terrain iterator abstraction.
    for z in 0..dims.z as i32 {
        for y in 0..dims.y as i32 {
            for x in 0..dims.x as i32 {
                visit([x, y, z]);
            }
        }
    }
}

/// The r17 dwarf atlas's tunic cells as `(row, col)` in 32-px cells, from the 12.2 draft's
/// UV-to-skin-joint census: row 9 cols 0-3, and row 10 col 15 (chest, hips and shoulders).
// NOTE: these come from the r17 atlas census. A new dwarf asset repacks its atlas, so it must be
// re-censused and this table updated, or the recolour paints whatever now sits in these cells.
pub const TUNIC_CELLS: [(u32, u32); 5] = [(9, 0), (9, 1), (9, 2), (9, 3), (10, 15)];
const ATLAS_CELL_PX: u32 = 32;

/// The five colour ids, in the order `DwarfTunics` holds their materials. `protocol` has no `ALL`
/// and this is the only client that needs one.
const TUNIC_COLOURS: [protocol::DwarfColour; 5] = [
    protocol::DwarfColour::Red,
    protocol::DwarfColour::Gold,
    protocol::DwarfColour::Green,
    protocol::DwarfColour::Blue,
    protocol::DwarfColour::Purple,
];

/// The atlas with its tunic cells recoloured: each tunic texel becomes `colour x lum(texel) /
/// max tunic lum`, so the shading steps between cells survive and the brightest tunic texel is the
/// colour itself. Every other texel is untouched, byte for byte.
///
/// Done in sRGB BYTES, as the draft's render did: the atlas is `Rgba8UnormSrgb`, so scaling the
/// stored bytes keeps white the fixed point and needs no transfer function. `None` when the image
/// keeps no CPU copy of its pixels or is not four bytes a texel.
pub fn recolour_tunic(atlas: &Image, colour: protocol::DwarfColour) -> Option<Image> {
    let mut image = atlas.clone();
    let (width, height) = (image.width() as usize, image.height() as usize);
    let data = image.data.as_mut()?;
    if data.len() != width * height * 4 {
        return None;
    }
    let lum = |px: &[u8]| {
        0.2126 * f32::from(px[0]) + 0.7152 * f32::from(px[1]) + 0.0722 * f32::from(px[2])
    };
    let cell_texels = |(row, col): (u32, u32)| {
        (row * ATLAS_CELL_PX..(row + 1) * ATLAS_CELL_PX).flat_map(move |y| {
            (col * ATLAS_CELL_PX..(col + 1) * ATLAS_CELL_PX)
                .map(move |x| (y as usize * width + x as usize) * 4)
        })
    };
    let reference = TUNIC_CELLS
        .into_iter()
        .flat_map(cell_texels)
        .map(|at| lum(&data[at..at + 4]))
        .fold(0.0_f32, f32::max);
    if reference <= 0.0 {
        return None;
    }
    let rgb = bevy::color::ColorToPacked::to_u8_array_no_alpha(
        crate::appearance::dwarf_tunic_color(colour).to_srgba(),
    );
    for at in TUNIC_CELLS.into_iter().flat_map(cell_texels) {
        let scale = lum(&data[at..at + 4]) / reference;
        for channel in 0..3 {
            data[at + channel] = (f32::from(rgb[channel]) * scale).round().min(255.0) as u8;
        }
    }
    Some(image)
}

/// One material per colour id, cloned from the GLB's own with only the atlas swapped. Built the
/// first time a dwarf's scene has spawned, because the GLB's material is what it is cloned from.
#[derive(Resource)]
pub struct DwarfTunics(pub [Handle<StandardMaterial>; 5]);

impl DwarfTunics {
    fn handle(&self, colour: protocol::DwarfColour) -> Handle<StandardMaterial> {
        self.0[TUNIC_COLOURS
            .iter()
            .position(|c| *c == colour)
            .expect("ALL lists every colour")]
        .clone()
    }
}

type NewMeshQuery<'w, 's> = Query<'w, 's, BevyEntity, Added<MeshMaterial3d<StandardMaterial>>>;

/// Swaps the mesh material of each dwarf's spawned scene for his colour's tunic material.
///
/// A dwarf's scene spawns some frames after his entity, so two things arm this: a mesh material
/// appearing under a `ProjectedTunic` ancestor (the scene arrived), and a `ProjectedTunic`
/// changing (a snapshot gave his id a new identity). The `AnimationPlayer` and the hierarchy are
/// left alone: only the `MeshMaterial3d` handle is replaced.
// Every parameter is a distinct ECS partition: the two triggers, the hierarchy walks, and the
// asset stores the five materials are built from.
#[allow(clippy::too_many_arguments)]
pub fn apply_dwarf_tunics(
    mut commands: Commands,
    tunics: Option<Res<DwarfTunics>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    images: Option<ResMut<Assets<Image>>>,
    mut meshes: bevy::prelude::ParamSet<(
        NewMeshQuery,
        Query<&mut MeshMaterial3d<StandardMaterial>>,
    )>,
    changed: Query<BevyEntity, bevy::prelude::Changed<ProjectedTunic>>,
    tunic_of: Query<&ProjectedTunic>,
    parents: Query<&ChildOf>,
    children: Query<&bevy::prelude::Children>,
    mut reported: bevy::prelude::Local<bool>,
) {
    let (Some(mut materials), Some(mut images)) = (materials, images) else {
        return;
    };
    let mut targets: Vec<(BevyEntity, protocol::DwarfColour)> = Vec::new();
    for mesh in meshes.p0().iter() {
        let mut current = mesh;
        for _ in 0..8 {
            if let Ok(tunic) = tunic_of.get(current) {
                targets.push((mesh, tunic.0));
                break;
            }
            match parents.get(current) {
                Ok(parent) => current = parent.0,
                Err(_) => break,
            }
        }
    }
    for dwarf in &changed {
        let colour = tunic_of.get(dwarf).expect("Changed<ProjectedTunic>").0;
        let mut stack = vec![dwarf];
        while let Some(node) = stack.pop() {
            if meshes.p1().get(node).is_ok() {
                targets.push((node, colour));
            }
            if let Ok(kids) = children.get(node) {
                stack.extend(kids.iter());
            }
        }
    }
    if targets.is_empty() {
        return;
    }
    let tunics = match tunics {
        Some(tunics) => tunics.0.clone(),
        None => {
            // The GLB's own material, read off the first spawned dwarf mesh.
            let base = meshes
                .p1()
                .get(targets[0].0)
                .ok()
                .and_then(|handle| materials.get(&handle.0))
                .cloned();
            let atlas = base
                .as_ref()
                .and_then(|base| base.base_color_texture.as_ref())
                .and_then(|texture| images.get(texture))
                .cloned();
            let built: Option<Vec<Handle<StandardMaterial>>> =
                base.zip(atlas).and_then(|(base, atlas)| {
                    TUNIC_COLOURS
                        .iter()
                        .map(|colour| {
                            let recoloured = recolour_tunic(&atlas, *colour)?;
                            let mut material = base.clone();
                            material.base_color_texture = Some(images.add(recoloured));
                            Some(materials.add(material))
                        })
                        .collect()
                });
            let Some(built) = built else {
                if !*reported {
                    *reported = true;
                    eprintln!(
                        "gui dwarf tunic: the dwarf atlas has no readable CPU pixels; tunics keep the shipped colour"
                    );
                }
                return;
            };
            let handles: [Handle<StandardMaterial>; 5] =
                built.try_into().expect("one material per colour");
            commands.insert_resource(DwarfTunics(handles.clone()));
            handles
        }
    };
    let lookup = DwarfTunics(tunics);
    for (mesh, colour) in targets {
        if let Ok(mut material) = meshes.p1().get_mut(mesh) {
            material.0 = lookup.handle(colour);
        }
    }
}

/// Whether a pine is tinted for a cut mark (a designation, or the live cut drag catching it).
/// Inserted and replaced, NEVER removed: `remove_with_requires` strips render sync (see `ingest.rs`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CutTinted(pub bool);

/// A pine mesh's own material while the cut tint stands in for it, so clearing the mark can put it back.
#[derive(Component)]
pub struct PineOwnMaterial(Handle<StandardMaterial>);

type PineMaterialQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut MeshMaterial3d<StandardMaterial>,
        Option<&'static PineOwnMaterial>,
    ),
>;

/// The ONE tinted clone every marked pine shares.
#[derive(Resource)]
pub struct CutTint(Handle<StandardMaterial>);

/// The base of the tree this tree tile (trunk or crown) belongs to; `None` for anything else.
pub(crate) fn tree_base_at(mirror: &Mirror, tile: [i32; 3]) -> Option<[i32; 3]> {
    let [tx, ty, tz] = tile;
    (-1..=1)
        .flat_map(|dy| (-1..=1).map(move |dx| (tx + dx, ty + dy)))
        .find_map(|(x, y)| {
            let (base, top, _) = trunk_column_extent(mirror, x, y)?;
            (base <= tz && tz <= top + 1 && is_tree(mirror, tile)).then_some([x, y, base])
        })
}

/// Marks each `TreeMesh` whose base carries a cut designation, or which the live cut drag catches.
pub fn sync_cut_tint_marks(
    mut commands: Commands,
    mirror: Res<crate::ingest::MirrorResource>,
    drag_mode: Option<Res<DragMode>>,
    preview: Option<Res<DragPreviewCells>>,
    trees: Query<(BevyEntity, &TreeMesh, Option<&CutTinted>)>,
) {
    let mut marked: BTreeSet<[i32; 3]> = mirror
        .0
        .designations()
        .iter()
        .filter(|designation| designation.kind == DesignationKind::Cut)
        .map(|designation| designation.pos)
        .collect();
    if drag_mode.is_some_and(|mode| mode.0 == Some(DesignateMode::Cut)) {
        let cells = preview.as_deref().and_then(|cells| cells.0.as_deref());
        marked.extend(
            cells
                .into_iter()
                .flatten()
                .filter_map(|tile| tree_base_at(&mirror.0, *tile)),
        );
    }
    for (entity, tree, tinted) in &trees {
        let want = marked.contains(&tree.0);
        if want != tinted.is_some_and(|tinted| tinted.0) {
            commands.entity(entity).insert(CutTinted(want));
        }
    }
}

/// Swaps the shared tint onto a marked pine's meshes and the pine's own material back when the mark
/// goes, after the `apply_dwarf_tunics` pattern: armed by a scene mesh appearing under a tinted
/// `TreeMesh` (a respawn brings a fresh scene) and by `CutTinted` changing. Handles are replaced,
/// never components removed.
// Every parameter is a distinct ECS partition, as in `apply_dwarf_tunics`.
#[allow(clippy::too_many_arguments)]
pub fn apply_cut_tint(
    mut commands: Commands,
    tint: Option<Res<CutTint>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut meshes: bevy::prelude::ParamSet<(NewMeshQuery, PineMaterialQuery)>,
    changed: Query<(BevyEntity, &CutTinted), bevy::prelude::Changed<CutTinted>>,
    tinted_of: Query<&CutTinted>,
    parents: Query<&ChildOf>,
    children: Query<&bevy::prelude::Children>,
) {
    let Some(mut materials) = materials else {
        return;
    };
    let mut targets: Vec<(BevyEntity, bool)> = Vec::new();
    for mesh in meshes.p0().iter() {
        let mut current = mesh;
        for _ in 0..8 {
            if let Ok(tinted) = tinted_of.get(current) {
                if tinted.0 {
                    targets.push((mesh, true));
                }
                break;
            }
            match parents.get(current) {
                Ok(parent) => current = parent.0,
                Err(_) => break,
            }
        }
    }
    for (tree, tinted) in &changed {
        let mut stack = vec![tree];
        while let Some(node) = stack.pop() {
            if meshes.p1().get(node).is_ok() {
                targets.push((node, tinted.0));
            }
            if let Ok(kids) = children.get(node) {
                stack.extend(kids.iter());
            }
        }
    }
    let mut shared = tint.map(|tint| tint.0.clone());
    for (mesh, want) in targets {
        let mut query = meshes.p1();
        let Ok((mut material, own)) = query.get_mut(mesh) else {
            continue;
        };
        if !want {
            if let Some(own) = own {
                material.0 = own.0.clone();
            }
            continue;
        }
        let tint = shared.get_or_insert_with(|| {
            // The first pine mesh's own material, cloned with its texture dropped (the texture is
            // where the snow lives) and the foliage green as the flat colour.
            let mut clone = materials.get(&material.0).cloned().unwrap_or_default();
            clone.base_color_texture = None;
            clone.base_color = crate::appearance::material_color(Material::TreeFoliage);
            let handle = materials.add(clone);
            commands.insert_resource(CutTint(handle.clone()));
            handle
        });
        if material.0 != *tint {
            commands
                .entity(mesh)
                .insert(PineOwnMaterial(material.0.clone()));
            material.0 = tint.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use client_core::Mirror;
    use protocol::{Dims, MessageType, Snapshot, Speed, Tile};

    use super::*;

    fn synthetic_atlas() -> Image {
        let mut data = vec![0_u8; 512 * 512 * 4];
        for texel in data.chunks_exact_mut(4) {
            texel.copy_from_slice(&[100, 90, 80, 255]);
        }
        let mut set = |x: usize, y: usize, rgba: [u8; 4]| {
            data[(y * 512 + x) * 4..][..4].copy_from_slice(&rgba)
        };
        // The brightest tunic texel (row 9, col 0) and one exactly half as bright (row 10, col 15).
        set(0, 9 * 32, [200, 200, 200, 255]);
        set(15 * 32, 10 * 32, [100, 100, 100, 255]);
        Image::new(
            bevy::render::render_resource::Extent3d {
                width: 512,
                height: 512,
                depth_or_array_layers: 1,
            },
            bevy::render::render_resource::TextureDimension::D2,
            data,
            bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        )
    }

    /// The recolour touches the tunic cells and NOTHING else, and works in sRGB bytes: the brightest
    /// tunic texel becomes exactly the approved colour, a half-as-bright one exactly half of it.
    #[test]
    fn recolour_paints_only_the_tunic_cells_in_srgb_bytes() {
        let atlas = synthetic_atlas();
        let painted = recolour_tunic(&atlas, protocol::DwarfColour::Red).unwrap();
        let (before, after) = (atlas.data.as_ref().unwrap(), painted.data.as_ref().unwrap());
        let texel = |data: &[u8], x: usize, y: usize| -> [u8; 4] {
            data[(y * 512 + x) * 4..][..4].try_into().unwrap()
        };
        // Independent oracle: the approved red #B23A34, written out.
        assert_eq!(texel(after, 0, 9 * 32), [0xB2, 0x3A, 0x34, 255]);
        assert_eq!(texel(after, 15 * 32, 10 * 32), [89, 29, 26, 255]);
        // A tunic texel of the flat grey (lum 91.5 / 200) scales the same way.
        assert_eq!(texel(after, 1, 9 * 32 + 1), [81, 27, 24, 255]);
        // Non-tunic texels, in the rows either side of the tunic band and in the legs (row 9,
        // col 4), are byte-identical.
        for (x, y) in [
            (0, 0),
            (200, 8 * 32 + 31),
            (4 * 32, 9 * 32),
            (300, 11 * 32),
            (511, 511),
        ] {
            assert_eq!(texel(before, x, y), texel(after, x, y), "texel ({x}, {y})");
        }
        // Every byte outside the five cells is identical.
        let inside = |x: usize, y: usize| {
            TUNIC_CELLS
                .iter()
                .any(|&(row, col)| (y / 32) as u32 == row && (x / 32) as u32 == col)
        };
        for y in 0..512 {
            for x in 0..512 {
                if !inside(x, y) {
                    assert_eq!(texel(before, x, y), texel(after, x, y));
                }
            }
        }
        let mut no_cpu_copy = atlas.clone();
        no_cpu_copy.data = None;
        assert!(recolour_tunic(&no_cpu_copy, protocol::DwarfColour::Red).is_none());
    }

    /// Once a `--static-world` pause lands, every stride is held at one phase -- and not before,
    /// or a moving world's dwarves would stop walking.
    #[test]
    fn a_landed_static_world_holds_every_stride_at_one_phase() {
        let mut app = bevy::app::App::new();
        app.add_systems(bevy::app::Update, hold_walk_phase_in_static_world);
        let dwarf = app.world_mut().spawn(WalkPhase::default()).id();

        app.update();
        assert_eq!(
            app.world().get::<WalkPhase>(dwarf).unwrap().phase(),
            0.0,
            "no static world: the stride must stay wherever the walk put it"
        );

        app.insert_resource(crate::command::StaticWorldPause::landed_at_tick(120));
        app.update();
        assert!(
            (app.world().get::<WalkPhase>(dwarf).unwrap().phase() - STATIC_WORLD_WALK_PHASE).abs()
                < 1e-6,
            "a landed pause must hold the stride at the chosen phase"
        );
    }

    /// The startup report's deadline is a promise about a HUMAN'S wait, so it must hold in
    /// seconds as well as frames. Enforced only in frames, it cost this devpod over three minutes
    /// per below-the-cut capture for a line that says "I drew nothing", while the vehicle reached
    /// the same verdict in ten seconds.
    #[test]
    fn the_report_deadline_trips_on_wall_clock_as_well_as_frames() {
        // The frame limit still stands on its own, unchanged for a fast renderer.
        assert!(
            !report_deadline_reached(TREE_REPORT_DEADLINE_FRAMES - 1, Duration::ZERO),
            "a fast renderer short of the frame deadline must keep waiting"
        );
        assert!(
            report_deadline_reached(TREE_REPORT_DEADLINE_FRAMES, Duration::ZERO),
            "the frame deadline must still fire on its own"
        );
        // The wall-clock limit is what a slow renderer actually reaches first.
        assert!(
            report_deadline_reached(10, TREE_REPORT_DEADLINE),
            "a slow renderer must report once the human-facing deadline has passed, whatever \
             frame it is on"
        );
        assert!(
            !report_deadline_reached(10, TREE_REPORT_DEADLINE - Duration::from_millis(1)),
            "the wall-clock deadline must not fire early"
        );
    }

    /// The invariant Wolf's eye caught on the vehicle and no instrument could: a stone item must
    /// not swallow the debris chips that share its tile. At the scale-1.0 the item branch used to
    /// inherit, every chip lies inside the item's own volume and AC8's debris is unseeable.
    ///
    /// The item's own size is pinned in the headless test, against a hand-written literal read
    /// back off the spawned entity — asserting `scale == STONE_ITEM_SCALE` here would hold for ANY
    /// value including the 1.0 that caused the defect. This is the fourth story bitten by that shape.
    #[test]
    fn a_stone_item_never_encloses_its_chips() {
        // Every chip must lie OUTSIDE the item's own volume, on some axis, or it is invisible
        // wherever an item stands.
        let half = STONE_ITEM_SCALE / 2.0;
        for offset in chip_offsets() {
            let drop = Vec3::new(0.0, STONE_ITEM_DROP, 0.0);
            let separation = offset - drop;
            assert!(
                separation.x.abs() > half || separation.y.abs() > half || separation.z.abs() > half,
                "chip at {offset:?} sits inside the item cube and can never be seen"
            );
        }
    }

    /// The item must rest on the tile floor, not float at its centre — and the blend, which is the
    /// sole writer of translation after spawn, must agree with the spawn about where that is.
    #[test]
    fn an_item_rests_on_the_tile_floor_at_spawn_and_after_the_blend() {
        let position = [3, 4, 5];
        let resting = world_to_render(position).y - 0.3;
        let stone = item_translation(position, ItemKind::Stone, 0);
        assert!((stone.y - resting).abs() < 1e-6);
        assert_eq!(stone.x, world_to_render(position).x);
        assert_eq!(stone.z, world_to_render(position).z);
    }

    /// 13.9: a berry is its own small red cube, not wood's log, and it lies beside the cell
    /// centre so a bush on the same cell cannot swallow it. Literals are hand-written.
    #[test]
    fn a_berry_is_a_small_cube_beside_the_cell_centre() {
        assert_eq!(item_scale(ItemKind::Berries), Vec3::splat(0.24));
        assert_ne!(item_scale(ItemKind::Berries), item_scale(ItemKind::Wood));
        let position = [3, 4, 5];
        let berry = item_translation(position, ItemKind::Berries, 0);
        let centre = world_to_render(position);
        assert!(
            (berry.y - (centre.y - 0.38)).abs() < 1e-6,
            "rests on the floor"
        );
        assert!(
            (berry.x - (centre.x + 0.3)).abs() < 1e-6,
            "lies beside the bush"
        );
        assert_eq!(berry.z, centre.z);
        let wood = item_translation(position, ItemKind::Wood, 0);
        assert_eq!(wood.x, centre.x);
    }

    /// 13.9 R3: the forage preview is the whole box, like cut's; a RIPE bush's cell is lit, and a
    /// growing bush and bare ground wear the plain hover slab.
    #[test]
    fn the_forage_preview_lights_ripe_bushes_and_not_growing_ones() {
        use crate::designate::DesignateMode::Forage;
        let dims = Dims { x: 3, y: 1, z: 4 };
        let mut tiles = vec![Tile::Empty; 12];
        let at = |x: usize, z: usize| x + z * 3;
        for x in 0..3 {
            tiles[at(x, 0)] = Tile::Solid(protocol::Material::Stone);
            tiles[at(x, 1)] = Tile::Solid(protocol::Material::Stone);
        }
        let mirror = Mirror::from_snapshot(Snapshot {
            msg_type: MessageType::Snapshot,
            dims,
            tiles,
            entities: vec![protocol::Entity {
                id: 1,
                kind: EntityKind::Campfire,
                pos: [1, 0, 2],
                state: protocol::JobState::Idle,
                light: Some(protocol::LightKind::Campfire),
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            }],
            designations: Vec::new(),
            zones: Vec::new(),
            plants: vec![
                protocol::Plant {
                    pos: [0, 0, 2],
                    state: PlantState::Ripe,
                },
                protocol::Plant {
                    pos: [1, 0, 2],
                    state: PlantState::Growing,
                },
            ],
            items: Vec::new(),
            speed: Speed::Normal,
            tick: 0,
            goals: Vec::new(),
        })
        .unwrap();
        let slab = Handle::<StandardMaterial>::Uuid(
            bevy::asset::uuid::Uuid::from_u128(1),
            Default::default(),
        );
        let lit = Handle::<StandardMaterial>::Uuid(
            bevy::asset::uuid::Uuid::from_u128(2),
            Default::default(),
        );
        let assets = ProjectionAssets {
            cube: Handle::default(),
            snow_cap_mesh: Handle::default(),
            mark_mesh: Handle::default(),
            terrain: std::array::from_fn(|_| std::array::from_fn(|_| Handle::default())),
            dwarf: Handle::default(),
            torch: Handle::default(),
            campfire: Handle::default(),
            debris: Handle::default(),
            dig_mark: Handle::default(),
            channel_mark: Handle::default(),
            cut_mark: Handle::default(),
            wood_item: Handle::default(),
            berry_item: lit.clone(),
            zone_mark: Handle::default(),
            bush_marked: Handle::default(),
            bush: Handle::default(),
            bush_ripe_mesh: Handle::default(),
            bush_growing_mesh: Handle::default(),
            hover_highlight: slab.clone(),
            trees: std::array::from_fn(|_| Handle::default()),
            dwarf_scene: Handle::default(),
            dwarf_walk: None,
        };
        let style = |tile| preview_appearance(Forage, &mirror, tile, 3, &assets).1;
        assert_eq!(style([0, 0, 2]), lit, "a ripe bush cell is lit");
        assert_eq!(style([1, 0, 2]), slab, "a growing bush is not lit");
        assert_eq!(style([2, 0, 2]), slab, "bare ground wears the plain slab");
        assert!(
            sim_will_keep(&mirror, [2, 0, 2], Forage),
            "the whole box shows"
        );
    }

    /// 12.10b D2/D3: a channel mark is refused on an emitter's tile and where z < 2, and the
    /// preview mirrors the sim so it lights neither. A stockpile is refused on an emitter's tile
    /// too (the sim's `is_walkable`; 12.10b review run 2), but not below z 2.
    #[test]
    fn the_channel_preview_skips_an_emitters_tile_and_cells_below_z_two() {
        use crate::designate::DesignateMode::{Channel, Dig, Stockpile};
        let dims = Dims { x: 3, y: 1, z: 4 };
        let mut tiles = vec![Tile::Empty; 12];
        let at = |x: usize, z: usize| x + z * 3;
        for x in 0..3 {
            tiles[at(x, 0)] = Tile::Solid(protocol::Material::Stone);
            tiles[at(x, 1)] = Tile::Solid(protocol::Material::Stone);
        }
        let mirror = Mirror::from_snapshot(Snapshot {
            msg_type: MessageType::Snapshot,
            dims,
            tiles: tiles.clone(),
            entities: vec![protocol::Entity {
                id: 1,
                kind: EntityKind::Campfire,
                pos: [1, 0, 2],
                state: protocol::JobState::Idle,
                light: Some(protocol::LightKind::Campfire),
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            }],
            designations: Vec::new(),
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            tick: 0,
            goals: Vec::new(),
        })
        .unwrap();
        assert!(sim_will_keep(&mirror, [0, 0, 2], Channel));
        assert!(
            !sim_will_keep(&mirror, [1, 0, 2], Channel),
            "the campfire's own tile"
        );
        assert!(
            !sim_will_keep(&mirror, [1, 0, 2], Stockpile),
            "the sim's stockpile filter drops the campfire's tile"
        );
        assert!(sim_will_keep(&mirror, [0, 0, 2], Stockpile));
        assert!(
            !sim_will_keep(&mirror, [1, 0, 1], Dig),
            "under the campfire"
        );
        assert!(sim_will_keep(&mirror, [0, 0, 1], Dig));

        // Only the floor at z 0: the standable cell at z 1 has no cell two below it.
        let mut low = tiles;
        for x in 0..3 {
            low[at(x, 1)] = Tile::Empty;
        }
        let mirror = world(dims, low);
        assert!(client_core::is_standable(&mirror, [0, 0, 1]));
        assert!(!sim_will_keep(&mirror, [0, 0, 1], Channel));
        assert!(sim_will_keep(&mirror, [0, 0, 1], Stockpile));
    }

    /// 12.10b review: AC 9's preview half, through `preview_cells` itself. A channel or a
    /// stockpile dragged over the campfire's row lights the two cells beside the fire and not the
    /// fire. RED before the fix: the surface branch skipped `sim_will_keep`; and (review run 2)
    /// the stockpile drag lit the fire, which the sim drops.
    #[test]
    fn a_channel_drag_over_the_campfire_does_not_light_its_tile() {
        use crate::{designate::DesignateMode, pick::Face};
        let dims = Dims { x: 3, y: 1, z: 4 };
        let mut tiles = vec![Tile::Empty; 12];
        for x in 0..3 {
            tiles[x] = Tile::Solid(protocol::Material::Stone);
            tiles[x + 3] = Tile::Solid(protocol::Material::Stone);
        }
        let mirror = Mirror::from_snapshot(Snapshot {
            msg_type: MessageType::Snapshot,
            dims,
            tiles,
            entities: vec![protocol::Entity {
                id: 1,
                kind: EntityKind::Campfire,
                pos: [1, 0, 2],
                state: protocol::JobState::Idle,
                light: Some(protocol::LightKind::Campfire),
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            }],
            designations: Vec::new(),
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            tick: 0,
            goals: Vec::new(),
        })
        .unwrap();
        let cell = |tile| crate::pick::PickedCell {
            tile,
            face: Face::Top,
        };
        let drag = |mode| preview_cells(&mirror, 3, cell([0, 0, 1]), cell([2, 0, 1]), mode);
        assert_eq!(
            drag(DesignateMode::Channel),
            vec![[0, 0, 2], [2, 0, 2]],
            "the channel preview lights the cells beside the fire, never the fire"
        );
        assert_eq!(
            drag(DesignateMode::Stockpile),
            vec![[0, 0, 2], [2, 0, 2]],
            "the stockpile preview lights the cells beside the fire, never the fire"
        );
    }

    /// 8.2's follow-the-ground ruling, for the PREVIEW. A channel drag across a step lights the
    /// standable cell at BOTH heights, as the send path designates them
    /// (`tests/headless.rs::a_channel_drag_across_a_step_follows_the_ground_while_dig_stays_on_one_level`
    /// pins the send path only). On one level it would light the low cell alone.
    #[test]
    fn a_channel_preview_across_a_step_follows_the_ground() {
        use crate::{designate::DesignateMode, pick::Face};
        let dims = Dims { x: 2, y: 1, z: 6 };
        let mut tiles = vec![Tile::Empty; 12];
        let at = |x: usize, z: usize| x + z * 2;
        for z in 0..=3 {
            tiles[at(0, z)] = Tile::Solid(protocol::Material::Stone);
        }
        for z in 0..=2 {
            tiles[at(1, z)] = Tile::Solid(protocol::Material::Stone);
        }
        let mirror = world(dims, tiles);
        let cell = |tile| crate::pick::PickedCell {
            tile,
            face: Face::Top,
        };
        let mut lit = preview_cells(
            &mirror,
            5,
            cell([0, 0, 3]),
            cell([1, 0, 2]),
            DesignateMode::Channel,
        );
        lit.sort();
        assert_eq!(
            lit,
            vec![[0, 0, 4], [1, 0, 3]],
            "a channel preview across a step must light the ground at both heights"
        );
    }

    /// 12.10b review run 2: the sim refuses a channel over a tree tile (a cell standing on a
    /// trunk), so the preview does not light it; the cell beside it, on stone, stays lit.
    #[test]
    fn the_channel_preview_skips_a_cell_standing_on_a_tree() {
        use crate::designate::DesignateMode::Channel;
        let dims = Dims { x: 2, y: 1, z: 4 };
        let mut tiles = vec![Tile::Empty; 8];
        tiles[0] = Tile::Solid(protocol::Material::Stone);
        tiles[1] = Tile::Solid(protocol::Material::Stone);
        tiles[2] = Tile::Solid(protocol::Material::Stone);
        tiles[3] = Tile::Solid(protocol::Material::TreeTrunk);
        let mirror = world(dims, tiles);
        assert!(client_core::is_standable(&mirror, [1, 0, 2]));
        assert!(sim_will_keep(&mirror, [0, 0, 2], Channel));
        assert!(
            !sim_will_keep(&mirror, [1, 0, 2], Channel),
            "the cell standing on the trunk"
        );
    }

    /// The sim's Dig filter keeps `Solid | Ramp` but never a tree (12.10); the trunk is `Solid`.
    #[test]
    fn the_dig_preview_skips_a_tree_cell() {
        use crate::designate::DesignateMode::Dig;
        let dims = Dims { x: 2, y: 1, z: 2 };
        let mut tiles = vec![Tile::Empty; 4];
        tiles[0] = Tile::Solid(protocol::Material::Stone);
        tiles[1] = Tile::Solid(protocol::Material::TreeTrunk);
        let mirror = world(dims, tiles);
        assert!(sim_will_keep(&mirror, [0, 0, 0], Dig), "the stone");
        assert!(!sim_will_keep(&mirror, [1, 0, 0], Dig), "the trunk");
    }

    /// 12.7: the cut preview lights exactly the tree tiles the sim will catch, at the cut level.
    /// A ground drag follows the same rule the release does: one level above the ground picked.
    #[test]
    fn the_cut_preview_covers_every_rect_cell_and_only_tree_cells_are_in_the_cut_style() {
        use crate::{designate::DesignateMode, pick::Face};
        use protocol::Material::{Stone, TreeFoliage, TreeTrunk};
        let dims = Dims { x: 3, y: 1, z: 4 };
        let mut tiles = vec![Tile::Empty; 12];
        let at = |x: usize, z: usize| x + z * 3;
        for x in 0..3 {
            tiles[at(x, 0)] = Tile::Solid(Stone);
        }
        tiles[at(1, 1)] = Tile::Solid(TreeTrunk);
        tiles[at(1, 2)] = Tile::Solid(TreeTrunk);
        tiles[at(0, 2)] = Tile::Solid(TreeFoliage);
        tiles[at(2, 2)] = Tile::Solid(TreeFoliage);
        let mirror = world(dims, tiles);
        let cell = |tile| crate::pick::PickedCell {
            tile,
            face: Face::Top,
        };

        // Dragged over the ground: the cut level is the one above it, where only the trunk is.
        assert_eq!(
            preview_cells(
                &mirror,
                3,
                cell([0, 0, 0]),
                cell([2, 0, 0]),
                DesignateMode::Cut
            ),
            vec![[0, 0, 1], [1, 0, 1], [2, 0, 1]],
            "the whole box shows over open ground, not only the trunk"
        );
        // Dragged from a crown tile: the trunk's own level, and the foliage on it lights too.
        assert_eq!(
            preview_cells(
                &mirror,
                3,
                cell([0, 0, 2]),
                cell([2, 0, 2]),
                DesignateMode::Cut
            ),
            vec![[0, 0, 2], [1, 0, 2], [2, 0, 2]]
        );

        // Only the tree cells take the cut style; the rest of the box is the hover slab.
        let mut store = Assets::<StandardMaterial>::default();
        let (cut, hover) = (
            store.add(StandardMaterial::default()),
            store.add(StandardMaterial::default()),
        );
        let assets = ProjectionAssets {
            cube: Handle::default(),
            snow_cap_mesh: Handle::default(),
            mark_mesh: Handle::default(),
            terrain: std::array::from_fn(|_| std::array::from_fn(|_| Handle::default())),
            dwarf: Handle::default(),
            torch: Handle::default(),
            campfire: Handle::default(),
            debris: Handle::default(),
            dig_mark: Handle::default(),
            channel_mark: Handle::default(),
            cut_mark: cut.clone(),
            wood_item: Handle::default(),
            berry_item: Handle::default(),
            zone_mark: Handle::default(),
            bush_marked: Handle::default(),
            bush: Handle::default(),
            bush_ripe_mesh: Handle::default(),
            bush_growing_mesh: Handle::default(),
            hover_highlight: hover.clone(),
            trees: std::array::from_fn(|_| Handle::default()),
            dwarf_scene: Handle::default(),
            dwarf_walk: None,
        };
        let style = |tile| preview_appearance(DesignateMode::Cut, &mirror, tile, 3, &assets).1;
        assert_eq!(style([1, 0, 2]), cut, "a trunk cell is in the cut style");
        assert_eq!(style([0, 0, 2]), cut, "a foliage cell is in the cut style");
        assert_eq!(
            style([0, 0, 1]),
            hover,
            "open air in the box is the hover slab"
        );
    }

    /// §2: while a cut drag is live, the pines its box catches are tinted already, whichever of
    /// their cells (trunk or crown) the box covers; a box in another mode tints nothing.
    #[test]
    fn a_live_cut_drag_tints_the_pines_it_catches_and_no_other_mode_does() {
        use bevy::prelude::{App, Update};
        let dims = Dims { x: 3, y: 3, z: 5 };
        let mut tiles = vec![Tile::Empty; 45];
        let at = |x: i32, y: i32, z: i32| (x + y * 3 + z * 9) as usize;
        for z in 1..=3 {
            tiles[at(1, 1, z)] = Tile::Solid(protocol::Material::TreeTrunk);
        }
        tiles[at(0, 1, 2)] = Tile::Solid(protocol::Material::TreeFoliage);
        let mut app = App::new();
        app.insert_resource(crate::ingest::MirrorResource(world(dims, tiles)))
            .insert_resource(DragMode(Some(DesignateMode::Cut)))
            .insert_resource(DragPreviewCells(Some(vec![[0, 1, 2]])))
            .add_systems(Update, sync_cut_tint_marks);
        let tree = app.world_mut().spawn(TreeMesh([1, 1, 1])).id();
        let tinted = |app: &App| app.world().get::<CutTinted>(tree).map(|tinted| tinted.0);
        app.update();
        assert_eq!(
            tinted(&app),
            Some(true),
            "a crown cell in the box tints its pine"
        );
        app.insert_resource(DragMode(Some(DesignateMode::Dig)));
        app.update();
        assert_eq!(
            tinted(&app),
            Some(false),
            "a dig drag over a crown tints nothing"
        );
    }

    fn world(dims: Dims, tiles: Vec<Tile>) -> Mirror {
        Mirror::from_snapshot(Snapshot {
            msg_type: MessageType::Snapshot,
            dims,
            tiles,
            entities: Vec::new(),
            designations: Vec::new(),
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            tick: 0,
            goals: Vec::new(),
        })
        .unwrap()
    }

    /// Stepped columns: cliffs, coplanar tops across a cell boundary, and cells that are buried
    /// at the coarse scale until a neighbour's pit uncovers them.
    fn staircase() -> Mirror {
        let dims = Dims { x: 4, y: 4, z: 4 };
        let mut tiles = Vec::new();
        for z in 0..4 {
            for _ in 0..4 {
                for x in 0..4 {
                    tiles.push(if z <= x {
                        Tile::Solid(protocol::Material::Stone)
                    } else {
                        Tile::Empty
                    });
                }
            }
        }
        world(dims, tiles)
    }

    fn fine_geometry(mirror: &Mirror, subdiv: i32) -> (usize, usize) {
        let level = mirror.dims().z.saturating_sub(1) as i32;
        let positions = terrain_positions_at(mirror, level);
        let mut faces = 0;
        let mut triangles = 0;
        for (_, chunk_mesh) in build_chunk_meshes(
            mirror,
            &positions,
            subdiv,
            level,
            None,
            &tree_cover_at(mirror, level),
        ) {
            for (key, mask) in &chunk_mesh.masks {
                faces += mask.len();
                let mut builder = MeshBuilder::default();
                greedy_mask_into_mesh(&mut builder, *key, mask, subdiv);
                triangles += builder.indices.len() / 3;
            }
        }
        (faces, triangles)
    }

    fn flat_or_snowfield(material: Material) -> Mirror {
        let dims = Dims { x: 32, y: 32, z: 1 };
        world(dims, vec![Tile::Solid(material); 32 * 32])
    }

    /// The AC2 instrument is the real chunk mesher's triangle count, not its face count: a
    /// flat fine layer deliberately contains enough faces to look busy in that weaker measure.
    ///
    /// THE FLOOR IS PINNED, NOT DERIVED. Ice routes through `material_detail_depth` exactly like
    /// snow does, so reading the flat reference off a live ice fixture lets the floor drift with
    /// the very rule the ratio polices: a change that flattened snow AND roughened ice keeps the
    /// ratio and passes. Pinning 352 makes the ice branch falsify this test on its own.
    ///
    /// The `< 10_000` bar is this fixture's LOCAL stand-in for AC2's world bound of 231,905
    /// triangles at 128x128 -- it is not a scaled version of it. It sits above the coherent rule's
    /// measured 5,140 and below what the per-voxel hash produces; the mutation row "per-voxel
    /// relief hash breaks the AC2 triangle budget" is what proves the upper half discriminates.
    #[test]
    fn material_keyed_relief_keeps_the_reported_triangle_count_well_above_flat_ice() {
        const FLAT_ICE_TRIANGLES: usize = 352;

        let (_, flat_triangles) = fine_geometry(&flat_or_snowfield(Material::Ice), 4);
        let (_, shipped_triangles) = fine_geometry(&flat_or_snowfield(Material::Snow), 4);

        assert_eq!(
            flat_triangles, FLAT_ICE_TRIANGLES,
            "the flat ice reference moved to {flat_triangles}; the ratio below only means \
             something against a known floor, so re-measure it deliberately rather than \
             letting it follow the rule under test"
        );
        assert!(
            shipped_triangles > flat_triangles * 10,
            "the real mesher reported only {shipped_triangles} triangles for snow against \
             {flat_triangles} for a flat ice layer; AC2 needs a clearly non-flat surface"
        );
        assert!(
            shipped_triangles < 10_000,
            "the coherent 32x32 snowfield used {shipped_triangles} triangles; a per-voxel \
             hash must not meet AC2's relief budget"
        );
    }

    /// A 40x4x4 stepped slab: wide enough to span three 16-cell chunks on x.
    fn wide_terrain() -> Mirror {
        let dims = Dims { x: 40, y: 4, z: 4 };
        let mut tiles = Vec::new();
        for z in 0..4 {
            for _ in 0..4 {
                for x in 0..40 {
                    tiles.push(if z <= (x / 8) % 4 {
                        Tile::Solid(protocol::Material::Stone)
                    } else {
                        Tile::Empty
                    });
                }
            }
        }
        world(dims, tiles)
    }

    /// What a dig actually costs, measured on the real exported world.
    ///
    /// Manual: needs `scripts/bench/export_world.py` to have written a snapshot first.
    #[test]
    #[ignore = "manual dig-cost measurement; run with --ignored --nocapture"]
    fn resolution_bench_times_a_one_tile_rebuild_against_a_whole_one() {
        let path = std::env::var("FROSTVEIN_WORLD").expect("set FROSTVEIN_WORLD to a snapshot");
        let raw = std::fs::read_to_string(path).expect("snapshot readable");
        let snapshot: protocol::Snapshot = serde_json::from_str(&raw).expect("snapshot parses");
        let mirror = Mirror::from_snapshot(snapshot).expect("mirror builds");
        let level = mirror.dims().z.saturating_sub(1) as i32;
        let positions = terrain_positions_at(&mirror, level);
        for subdiv in [2, 4, 8] {
            let started = Instant::now();
            let whole = build_chunk_meshes(
                &mirror,
                &positions,
                subdiv,
                level,
                None,
                &tree_cover_at(&mirror, level),
            );
            let whole_ms = started.elapsed().as_millis();
            // One dug tile: its chunk plus the chunks its six neighbours fall in.
            let dug = [64, 64, 8];
            let mut targets = BTreeSet::from([chunk_of(dug)]);
            for delta in NEIGHBOURS {
                targets.insert(chunk_of([
                    dug[0] + delta[0],
                    dug[1] + delta[1],
                    dug[2] + delta[2],
                ]));
            }
            let started = Instant::now();
            let partial = build_chunk_meshes(
                &mirror,
                &positions,
                subdiv,
                level,
                Some(&targets),
                &tree_cover_at(&mirror, level),
            );
            let partial_ms = started.elapsed().as_millis();
            println!(
                "dig-cost k={subdiv} whole={whole_ms}ms ({} chunks) partial={partial_ms}ms \
                 ({} chunks) speedup={:.1}x",
                whole.len(),
                partial.len(),
                whole_ms as f64 / partial_ms.max(1) as f64
            );
        }
    }

    fn wide_terrain_without(dug: [i32; 3]) -> Mirror {
        let dims = Dims { x: 40, y: 4, z: 4 };
        let mut tiles = Vec::new();
        for z in 0..4 {
            for y in 0..4 {
                for x in 0..40 {
                    let solid = z <= (x / 8) % 4 && [x, y, z] != dug;
                    tiles.push(if solid {
                        Tile::Solid(protocol::Material::Stone)
                    } else {
                        Tile::Empty
                    });
                }
            }
        }
        world(dims, tiles)
    }

    /// A world that crosses a chunk boundary on ALL THREE axes.
    ///
    /// `wide_terrain` is 40x4x4, so only x ever crosses the 16-cell chunk grid; a neighbour-rule
    /// omission on y or z is invisible to it. This is 20x20x20 with a diagonal surface, so
    /// x = 15/16, y = 15/16 and z = 15/16 are all real chunk seams.
    fn boxy_terrain() -> Mirror {
        boxy_terrain_without([-1, -1, -1])
    }

    fn boxy_terrain_without(dug: [i32; 3]) -> Mirror {
        let dims = Dims {
            x: 20,
            y: 20,
            z: 20,
        };
        let mut tiles = Vec::new();
        for z in 0..20 {
            for y in 0..20 {
                for x in 0..20 {
                    // (x + y) / 2 reaches 19, so the surface genuinely spans the z = 16 seam.
                    // A divisor that capped it lower would leave the z chunk boundary empty and
                    // the seam cells below would silently test nothing.
                    let solid = z <= (x + y) / 2 && [x, y, z] != dug;
                    tiles.push(if solid {
                        Tile::Solid(protocol::Material::Stone)
                    } else {
                        Tile::Empty
                    });
                }
            }
        }
        world(dims, tiles)
    }

    /// Rebuilding SOME chunks must produce exactly what rebuilding all of them would.
    ///
    /// This is the whole safety argument for the incremental dig path. A chunk mesh is a whole
    /// surface, so the old code rebuilt the world on any terrain delta rather than risk an old
    /// face welded into a chunk — correct, and it cost a full mesh build per dug tile. A partial
    /// build is only allowed to replace that if it is indistinguishable from the whole one, which
    /// is not obvious: a cell's faces can be attributed to a NEIGHBOUR's chunk when its pit
    /// uncovers buried rock, so the cells that feed a chunk extend one step past its boundary.
    #[test]
    fn partial_rebuild_matches_the_whole_world_build() {
        for mirror in [wide_terrain(), staircase()] {
            let level = mirror.dims().z.saturating_sub(1) as i32;
            let positions = terrain_positions_at(&mirror, level);
            for subdiv in [1, 2, 4] {
                let whole = build_chunk_meshes(
                    &mirror,
                    &positions,
                    subdiv,
                    level,
                    None,
                    &tree_cover_at(&mirror, level),
                );
                assert!(!whole.is_empty(), "the fixture must produce chunks");
                for chunk in whole.keys() {
                    let targets = BTreeSet::from([*chunk]);
                    // Fed by the RESTRICTED scan, exactly as `reconcile` feeds it. Using the
                    // whole draw set here would leave the bounds of `terrain_positions_near`
                    // untested, and a scan one cell too tight loses faces silently.
                    let near = terrain_positions_near(&mirror, level, &targets);
                    let partial = build_chunk_meshes(
                        &mirror,
                        &near,
                        subdiv,
                        level,
                        Some(&targets),
                        &tree_cover_at(&mirror, level),
                    );
                    assert_eq!(
                        partial.keys().collect::<Vec<_>>(),
                        vec![chunk],
                        "a targeted build must touch no other chunk"
                    );
                    assert_eq!(
                        partial[chunk].masks, whole[chunk].masks,
                        "k={subdiv} chunk {chunk:?}: partial faces differ from the whole build"
                    );
                    assert_eq!(
                        partial[chunk].cells, whole[chunk].cells,
                        "k={subdiv} chunk {chunk:?}: partial cell record differs"
                    );
                }
                // And a multi-chunk subset, which is what a dig near a boundary actually asks for.
                let pair = whole.keys().take(2).copied().collect::<BTreeSet<_>>();
                let near = terrain_positions_near(&mirror, level, &pair);
                let partial = build_chunk_meshes(
                    &mirror,
                    &near,
                    subdiv,
                    level,
                    Some(&pair),
                    &tree_cover_at(&mirror, level),
                );
                for chunk in &pair {
                    assert_eq!(partial[chunk].masks, whole[chunk].masks);
                }
            }
        }
    }

    /// The dirty-chunk set must contain every chunk a change can actually alter.
    ///
    /// `partial_rebuild_matches_the_whole_world_build` proves a targeted build is faithful FOR THE
    /// CHUNKS IT IS GIVEN. That is only half the argument: if the set is too small, the rebuild is
    /// perfectly faithful and the world still keeps a stale chunk. This is the other half, and it
    /// is checked by diffing two whole-world builds of worlds that differ in one cell — not by
    /// restating the neighbour rule.
    #[test]
    fn the_dirty_chunk_set_covers_every_chunk_a_change_can_alter() {
        // x = 15 is the last cell of chunk 0 and x = 16 the first of chunk 1, so a change here
        // must reach both. A rule that only took the cell's own chunk would pass on any interior
        // cell and fail exactly here. `wide_terrain` is 40x4x4, so it can only ever exercise the
        // X seam -- `boxy_terrain` is 20x20x20 and carries the Y and Z seams too, because a
        // neighbour rule can be wrong on one axis and right on the others.
        let wide = [[15, 2, 1], [16, 2, 1], [15, 2, 0], [8, 2, 1]]
            .map(|dug| (dug, false))
            .to_vec();
        // The y and z seams, which `wide_terrain` is too thin to contain at all.
        let boxy = [
            [15, 15, 3],
            [16, 15, 3],
            [8, 15, 5],
            [8, 16, 5],
            [16, 16, 15],
            [16, 16, 16],
        ]
        .map(|dug| (dug, true))
        .to_vec();
        // The fixture must actually STRADDLE all three seams, or the six cases above test the
        // interior twice over and prove nothing about y or z. Assert it rather than trust the
        // arithmetic: every dug cell must be solid before it is dug, and the boxy world's
        // chunk set must span more than one index on each axis.
        {
            let boxy_world = boxy_terrain();
            for (dug, boxed) in &boxy {
                assert!(boxed);
                assert!(
                    matches!(boxy_world.tile(*dug), Some(Tile::Solid(_))),
                    "seam fixture cell {dug:?} is not solid, so digging it changes nothing"
                );
            }
            let boxy_level = boxy_world.dims().z.saturating_sub(1) as i32;
            let chunks = build_chunk_meshes(
                &boxy_world,
                &terrain_positions_at(&boxy_world, boxy_level),
                2,
                boxy_level,
                None,
                &tree_cover_at(&boxy_world, boxy_level),
            );
            for axis in 0..3 {
                let spread = chunks
                    .keys()
                    .map(|chunk| chunk[axis])
                    .collect::<BTreeSet<_>>();
                assert!(
                    spread.len() > 1,
                    "boxy fixture occupies one chunk on axis {axis}: {spread:?}"
                );
            }
        }
        for (dug, boxed) in [wide, boxy].concat() {
            let before = if boxed {
                boxy_terrain()
            } else {
                wide_terrain()
            };
            let after = if boxed {
                boxy_terrain_without(dug)
            } else {
                wide_terrain_without(dug)
            };
            let level = before.dims().z.saturating_sub(1) as i32;
            for subdiv in [2, 4] {
                let whole_before = build_chunk_meshes(
                    &before,
                    &terrain_positions_at(&before, level),
                    subdiv,
                    level,
                    None,
                    &tree_cover_at(&before, level),
                );
                let whole_after = build_chunk_meshes(
                    &after,
                    &terrain_positions_at(&after, level),
                    subdiv,
                    level,
                    None,
                    &tree_cover_at(&after, level),
                );
                let mut altered = BTreeSet::new();
                for chunk in whole_before.keys().chain(whole_after.keys()) {
                    let a = whole_before.get(chunk).map(|mesh| &mesh.masks);
                    let b = whole_after.get(chunk).map(|mesh| &mesh.masks);
                    if a != b {
                        altered.insert(*chunk);
                    }
                }
                let targets = dirty_chunks(&[dug]);
                assert!(
                    altered.is_subset(&targets),
                    "k={subdiv} digging {dug:?} altered {:?}, which the dirty set {targets:?} \
                     does not cover -- a stale chunk would survive the rebuild",
                    altered.difference(&targets).collect::<Vec<_>>()
                );
            }
        }
    }

    /// The fixture has to actually span several chunks, or the test above proves nothing.
    #[test]
    fn the_partial_rebuild_fixture_spans_more_than_one_chunk() {
        let mirror = wide_terrain();
        let level = mirror.dims().z.saturating_sub(1) as i32;
        let positions = terrain_positions_at(&mirror, level);
        let chunks = build_chunk_meshes(
            &mirror,
            &positions,
            2,
            level,
            None,
            &tree_cover_at(&mirror, level),
        );
        assert!(
            chunks.len() >= 3,
            "wide_terrain spans {} chunks; a one-chunk world cannot tell a partial rebuild from \
             a whole one",
            chunks.len()
        );
    }

    /// Snow is painted on the top faces, and ONLY the top faces.
    ///
    /// The sides and bottom of a capped cell are still rock: a cap is settled snow lying on a
    /// surface, not a change of material. Getting this wrong would silver the walls of every
    /// trench. Asserted on the mask keys, which is where the material partition actually lives.
    ///
    /// RULING 2 (story 10.8) made this the rule for BOTH meshers, so read this pin for what it
    /// is: the FINE path only, because mask keys are the fine path's partition and the control
    /// path has none. The control path drew a snow slab with four snow sides until 10.8, and
    /// this test could not see it. The other half is
    /// `both_terrain_paths_paint_a_capped_cell_snow_on_its_top_face_only`; neither test is the
    /// whole ruling on its own.
    #[test]
    fn a_capped_cell_paints_snow_on_its_top_faces_and_rock_everywhere_else() {
        let dims = Dims { x: 3, y: 3, z: 2 };
        let mut tiles = vec![Tile::Empty; 18];
        for y in 0..3 {
            for x in 0..3 {
                tiles[x + y * 3] = Tile::Solid(protocol::Material::Stone);
            }
        }
        let mirror = world(dims, tiles);
        let capped = [1, 1, 0];
        assert!(
            has_snow_cap(&mirror, capped),
            "the fixture must cap {capped:?} or this proves nothing"
        );
        let positions = terrain_positions_at(&mirror, 1);
        let snow = TerrainSlot::SnowCap as usize;
        let rock = TerrainSlot::of(protocol::Material::Stone) as usize;
        let mut tops = 0;
        let mut sides = 0;
        for (_, mesh) in
            build_chunk_meshes(&mirror, &positions, 2, 1, None, &tree_cover_at(&mirror, 1))
        {
            for (key, mask) in &mesh.masks {
                if key.axis == 2 && key.sign > 0 {
                    assert_eq!(
                        key.slot, snow,
                        "a top face of snow-capped rock must be snow"
                    );
                    tops += mask.len();
                } else {
                    assert_eq!(
                        key.slot, rock,
                        "axis {} sign {} was painted snow; only tops carry it",
                        key.axis, key.sign
                    );
                    sides += mask.len();
                }
            }
        }
        assert_eq!(tops, 36, "9 cells x 2x2 fine columns of top face");
        assert!(sides > 0, "the block must still have rock sides");
    }

    /// The distinct outward normals a mesh carries, in RENDER space, rounded to whole axes.
    ///
    /// Render space is the one space both paths can be compared in. The fine path stores faces
    /// as world-axis mask keys and only becomes render-space geometry in `append_quad`; the
    /// control path is a mesh from the start. Re-deriving the axis mapping here instead of
    /// running the production mesher would let the test agree with itself while the two meshers
    /// disagreed on screen.
    fn face_normals(mesh: &Mesh) -> BTreeSet<[i32; 3]> {
        mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
            .expect("a terrain mesh carries normals")
            .as_float3()
            .expect("normals are three floats")
            .iter()
            .map(|normal| normal.map(|value| value.round() as i32))
            .collect()
    }

    /// RULING 2 (story 10.8): both meshers paint a capped cell's snow on the same faces.
    ///
    /// Wolf chose the k=4 flank rule -- stone flanks under a snow cap -- so the k=1 control path
    /// is the loser and is made to match. RED against the slab it drew before this story: a
    /// `Cuboid::new(1.02, 0.08, 1.02)` reports all six axis normals, four of them vertical snow
    /// sides that silver the walls of a trench, against the fine path's single up-normal.
    ///
    /// The comparison is between the two paths, not against a literal, and the answer they must
    /// agree on is derived from `world_vector_to_render` rather than copied out of it -- a
    /// hand-written `[0, 1, 0]` would survive the y/z convention changing under both meshers.
    #[test]
    fn both_terrain_paths_paint_a_capped_cell_snow_on_its_top_face_only() {
        let dims = Dims { x: 3, y: 3, z: 2 };
        let mut tiles = vec![Tile::Empty; 18];
        for y in 0..3 {
            for x in 0..3 {
                tiles[x + y * 3] = Tile::Solid(protocol::Material::Stone);
            }
        }
        let mirror = world(dims, tiles);
        let capped = [1, 1, 0];
        assert!(
            has_snow_cap(&mirror, capped),
            "the fixture must cap {capped:?} or this proves nothing"
        );

        // The fine path, through the production mesher: the snow slot's own geometry.
        let subdiv = 2;
        let mut fine = MeshBuilder::default();
        let positions = terrain_positions_at(&mirror, 1);
        for (_, mesh) in build_chunk_meshes(
            &mirror,
            &positions,
            subdiv,
            1,
            None,
            &tree_cover_at(&mirror, 1),
        ) {
            for (key, mask) in mesh.masks {
                if key.slot == TerrainSlot::SnowCap as usize {
                    greedy_mask_into_mesh(&mut fine, key, &mask, subdiv);
                }
            }
        }
        let fine = face_normals(&fine.finish());
        let control = face_normals(&snow_cap_mesh());

        assert_eq!(
            control, fine,
            "the two meshers paint a capped cell's snow on different faces -- control {control:?} \
             against fine {fine:?}; a normal that is not the up-axis is a snow FLANK, which \
             Ruling 2 gives to rock"
        );
        let up = world_vector_to_render(Vec3::Z)
            .to_array()
            .map(|value| value.round() as i32);
        assert_eq!(
            fine,
            BTreeSet::from([up]),
            "both paths agree, but on the wrong face: settled snow is the cell's top and nothing \
             else"
        );
    }

    /// Every quad must be WOUND to face the way its own normal says it does.
    ///
    /// It was not, for every axis and both signs, since the chunk mesher shipped. The mesh is
    /// drawn with `StandardMaterial`'s default `cull_mode: Some(Face::Back)`, so the whole
    /// terrain surface was culled and `--subdiv N > 1` rendered the world as snow caps and tree
    /// cubes floating over a void. Wolf saw it from the vehicle both times and called it holes.
    ///
    /// No count could see this. Faces, quads, triangles, cells and chunks are all winding-blind,
    /// and the offline bench has no winding at all -- it counts a surface, it does not draw one.
    /// This asserts the one property that is only about drawing: cross the first triangle's edges
    /// and compare with the stored vertex normal.
    #[test]
    fn every_quad_is_wound_to_face_the_way_its_normal_points() {
        for axis in 0..3 {
            for sign in [-1, 1] {
                let key = MeshKey {
                    chunk: [0, 0, 0],
                    slot: 0,
                    rim: 0,
                    axis,
                    sign,
                    plane: 3,
                };
                let mut builder = MeshBuilder::default();
                let mask = BTreeSet::from([(1, 1)]);
                greedy_mask_into_mesh(&mut builder, key, &mask, 1);
                let corner = |index: usize| Vec3::from_array(builder.positions[index]);
                let (a, b, c) = (
                    corner(builder.indices[0] as usize),
                    corner(builder.indices[1] as usize),
                    corner(builder.indices[2] as usize),
                );
                let wound = (b - a).cross(c - b).normalize();
                let declared = Vec3::from_array(builder.normals[0]);
                assert!(
                    wound.dot(declared) > 0.9,
                    "axis {axis} sign {sign}: wound {wound:?} faces away from its own \
                     normal {declared:?} -- back-face culling deletes this quad"
                );
            }
        }
    }

    /// A few independently written world-space probes pin the snow drift field. They cross two
    /// coarse cells, so replacing it with a per-fine-voxel hash cannot satisfy the vector.
    #[test]
    fn snow_relief_is_coherent_in_world_space() {
        let vector = [
            [0, 0, 0],
            [1, 2, 3],
            [8, 5, 1],
            [9, 9, 9],
            [4, 11, 7],
            [4, 12, 7],
            [64, 17, 5],
        ];
        let depths: Vec<i32> = vector
            .iter()
            .map(|point| detail_depth(point[0], point[1], point[2], 4))
            .collect();
        assert_eq!(depths, vec![2, 1, 0, 1, 1, 1, 0]);
        for point in vector {
            assert_eq!(
                detail_depth(point[0], point[1], point[2], 1),
                0,
                "k=1 has no room for a pit, which is why the k=1 control cannot see this rule"
            );
        }
    }

    /// Hand-written counts for the whole fine surface, at k=1 and above.
    ///
    /// The mesher shipped with no count assertion anywhere: its only test compared entity
    /// presence and mesh handles, so a face buried in rock, a missing cross-cell connector and a
    /// diverged hash were all invisible. These literals come from the offline bench, which is in
    /// turn checked against a brute-force fine-voxel oracle -- two independent implementations
    /// have to agree before either is believed.
    #[test]
    fn the_fine_mesher_reproduces_the_benchs_face_and_triangle_counts() {
        let prism = mirror(vec![
            Tile::Solid(protocol::Material::Stone),
            Tile::Solid(protocol::Material::Stone),
        ]);
        assert_eq!(fine_geometry(&prism, 1), (10, 12));
        assert_eq!(fine_geometry(&prism, 2), (40, 12));
        assert_eq!(fine_geometry(&prism, 4), (136, 24));
    }

    /// The client mesher agrees with the offline bench on a world with rim levels in it.
    ///
    /// SPLIT OUT of the prism test deliberately. Three mutation rows are named for this
    /// bench-parity claim -- `side faces ignore the pit that carved them away`, `cross-cell
    /// connectors are dropped and the fine surface cracks` and `greedy tie-break drifts away
    /// from the bench's row order` -- and all three also move the prism counts, so with both
    /// halves in one test every row died on the FIRST assertion and the staircase comparison
    /// they name never ran. KILLED named the test, not the assertion. Keeping them apart is
    /// what makes those rows evidence for the thing they claim.
    #[test]
    fn the_fine_mesher_reproduces_the_benchs_staircase_counts() {
        // The staircase is 4 cells wide, so `rim_level` gives its cells three different
        // world-edge dissolve levels and the client partitions the masks by material AND rim
        // before merging. The bench has no rim, so it merges across all of it. The SURFACE is
        // the same either way -- that is the geometry claim -- while the client's triangle
        // count can only ever be greater, never smaller, because partitioning splits rectangles
        // and never joins them. Both halves are asserted; the prism above has one rim level and
        // pins the triangle counts exactly.
        // The triangle column is pinned EXACTLY, not by an inequality. `>= bench_triangles` let
        // the greedy tie-break drift freely -- the row named for that drift SURVIVED against it,
        // because reordering the merge changes which rectangles form and so the count, while
        // still leaving it above the unpartitioned bench figure. An inequality that every
        // plausible regression satisfies pins nothing.
        for (subdiv, faces, bench_triangles, client_triangles) in
            [(1, 84, 36, 60), (2, 336, 36, 60), (4, 1376, 108, 364)]
        {
            let (drawn, triangles) = fine_geometry(&staircase(), subdiv);
            assert_eq!(
                drawn, faces,
                "fine surface disagrees with the bench at k={subdiv}"
            );
            assert_eq!(
                triangles, client_triangles,
                "k={subdiv}: the client's partitioned triangle count moved"
            );
            assert!(
                triangles >= bench_triangles,
                "k={subdiv}: {triangles} triangles is FEWER than the unpartitioned \
                 {bench_triangles}, which partitioning cannot produce"
            );
        }
    }

    /// The defect that made every k>1 figure wrong: the mesher culled against the DRAWN set, so
    /// a solid cell nothing exposes was treated as air and its neighbour emitted a face sealed
    /// inside the rock. A 3x1x1 prism has a fully-enclosed middle cell only once it is 3 wide in
    /// every axis, so use a 3x3x3 block: exactly one cell is buried, and its six faces must not
    /// be drawn from either side.
    #[test]
    fn buried_rock_contributes_no_faces_from_either_side() {
        let dims = Dims { x: 3, y: 3, z: 3 };
        let block = world(dims, vec![Tile::Solid(protocol::Material::Stone); 27]);
        assert!(
            !is_exposed(&block, [1, 1, 1]),
            "the centre cell of a 3x3x3 block is enclosed"
        );
        // A cube's surface is 6 * 3 * 3 = 54 coarse faces. The enclosed cell adds none of its
        // own and hides none of its neighbours': every one of the 54 is a boundary face.
        assert_eq!(fine_geometry(&block, 1).0, 54);
        // At k=2 the flat sides expand to 4 samples each; the top carries pits, so the total is
        // measured rather than 54 * 4. What must NOT happen is the buried cell contributing.
        let (faces, _) = fine_geometry(&block, 2);
        assert!(
            faces < 54 * 4 + 4 * 4,
            "{faces} faces at k=2 is more than the outer surface can hold -- \
             something inside the block is being drawn"
        );
    }

    /// A mesh-drawn tree cell is drawn by ITS MESH and by nothing else, so it must not be
    /// allowed to hide a terrain face either. Wolf found the consequence by eye on the vehicle
    /// after 10.7 raised the sun: hard dark quads at the base of nearly every trunk at
    /// `--subdiv > 1`, and none at `--subdiv 1`. They were measured to be `rgb(5, 12, 28)` --
    /// exactly `SKY_RGB` -- so they were never shadows or a dark material. They were HOLES, and
    /// rebuilding with `shadow_maps_enabled: false` moved the count by 15 pixels out of 9,700.
    ///
    /// The mechanism: `build_chunk_meshes` skips a mesh-drawn tree cell outright, while
    /// `occludes` knows only "is this cell solid". So the ground cell beneath a trunk asked
    /// whether the cell above it was solid, got yes, and dropped its own top face -- and the
    /// trunk cell that "hid" it emitted nothing, having been skipped. Neither path drew it. The
    /// coarse path never had this defect because a `Cuboid` is a complete six-face box that
    /// culls nothing, which is exactly why `--subdiv 1` looked clean.
    ///
    /// INDEPENDENT ORACLE, deliberately not derived from the mesher: the terrain the mesher
    /// emits around a MESH-DRAWN tree must be identical to the terrain it emits for the same
    /// world with those tree cells EMPTY. The terrain neither draws the tree nor may pretend
    /// the tree hides anything on its behalf. Same defect class as 10.4's "drawn by NEITHER
    /// path" column, one render path over.
    #[test]
    fn a_mesh_drawn_tree_hides_no_terrain_face() {
        let dims = Dims { x: 3, y: 3, z: 8 };
        let at = |x: usize, y: usize, z: usize| x + y * 3 + z * 9;
        let mut tiles = vec![Tile::Empty; 3 * 3 * 8];
        for x in 0..3 {
            for y in 0..3 {
                tiles[at(x, y, 0)] = Tile::Solid(protocol::Material::Stone);
            }
        }
        // A contiguous four-cell trunk standing on the ground at the centre column, which
        // `classify_trunk_column` accepts, so a mesh really does carry it.
        let mut bare = tiles.clone();
        for z in 1..5 {
            tiles[at(1, 1, z)] = Tile::Solid(protocol::Material::TreeTrunk);
            bare[at(1, 1, z)] = Tile::Empty;
        }

        let with_tree = world(dims, tiles);
        let level = dims.z.saturating_sub(1) as i32;
        assert!(
            tree_cover_at(&with_tree, level).covers([1, 1, 1]),
            "the fixture is only meaningful if a mesh actually carries the trunk"
        );

        // A STONE column in the same place is the control, and it is what makes this a
        // discriminating test rather than a tautology: stone above IS drawn by the terrain, so
        // suppressing the face beneath it is correct. The mesh tree is not drawn by the terrain,
        // so suppressing the same face is a hole. Same geometry, opposite correct answers.
        let mut stone = bare.clone();
        for z in 1..5 {
            stone[at(1, 1, z)] = Tile::Solid(protocol::Material::Stone);
        }
        let with_stone = world(dims, stone);

        assert_eq!(
            face_quads(&with_stone, 2, [1, 1, 0], 2, 1),
            0,
            "terrain-drawn stone above SHOULD hide the face beneath it -- if this fails the \
             control is wrong and the assertion below proves nothing"
        );
        assert_eq!(
            face_quads(&with_tree, 2, [1, 1, 0], 2, 1),
            4,
            "the cell beneath a MESH-drawn trunk must keep its top face, ALL FOUR sub-quads of \
             it: the mesh does not draw terrain, so a face suppressed here is drawn by nothing \
             and reads as sky"
        );
    }

    /// The other TWO substituted call sites. `occludes_terrain` replaced `occludes` at three
    /// face-emission decisions -- the `above` top face, the `under` bottom face, and the four
    /// side-axis neighbours -- but the test above reaches only the first. The review found the
    /// bottom and side substitutions shipping with no coverage at all, which is how a fix gets
    /// half-proved: the mechanism is right, and two thirds of it is pinned by nothing.
    ///
    /// Each case carries its own STONE control, for the same reason the top-face test does. Stone
    /// is terrain-drawn, so it SHOULD hide the neighbouring face; a mesh-drawn trunk is not, so
    /// hiding the same face leaves it drawn by nothing. Same geometry, opposite correct answers --
    /// without the control the assertions would merely restate the mesher back to itself.
    #[test]
    fn a_mesh_drawn_tree_hides_neither_the_face_below_it_nor_the_face_beside_it() {
        let dims = Dims { x: 5, y: 3, z: 8 };
        let at = |x: usize, y: usize, z: usize| x + y * 5 + z * 15;
        let mut tiles = vec![Tile::Empty; 5 * 3 * 8];
        for x in 0..5 {
            for y in 0..3 {
                tiles[at(x, y, 0)] = Tile::Solid(protocol::Material::Stone);
            }
        }
        // A mesh-carried trunk at (1,1), and a terrain-drawn stone column at (3,1) as its twin.
        for z in 1..5 {
            tiles[at(1, 1, z)] = Tile::Solid(protocol::Material::TreeTrunk);
            tiles[at(3, 1, z)] = Tile::Solid(protocol::Material::Stone);
        }
        // Caps sitting ON each column: the BOTTOM face of each cap asks `occludes_terrain` about
        // the cell underneath it, which is a mesh trunk in one case and terrain stone in the other.
        tiles[at(1, 1, 5)] = Tile::Solid(protocol::Material::Stone);
        tiles[at(3, 1, 5)] = Tile::Solid(protocol::Material::Stone);
        // Neighbours BESIDE each column at the same height: the +X side face of each asks
        // `occludes_terrain` about the column cell next to it.
        tiles[at(0, 1, 1)] = Tile::Solid(protocol::Material::Stone);
        tiles[at(2, 1, 1)] = Tile::Solid(protocol::Material::Stone);
        // ...capped, so `column_heights` returns `None` for both and each side cell is a full
        // cube. Uncapped they carve to the exposed surface, the face runs shorter than the cell,
        // and the expected sub-quad count stops being `subdiv * subdiv` for a reason that has
        // nothing to do with trees. Both sides carry the cap so the comparison stays like-for-like.
        tiles[at(0, 1, 2)] = Tile::Solid(protocol::Material::Stone);
        tiles[at(2, 1, 2)] = Tile::Solid(protocol::Material::Stone);

        let world = world(dims, tiles);
        let level = dims.z.saturating_sub(1) as i32;
        assert!(
            tree_cover_at(&world, level).covers([1, 1, 1]),
            "the fixture is only meaningful if a mesh actually carries the trunk"
        );

        // --- the `under` site (axis 2, sign -1) ---
        assert_eq!(
            face_quads(&world, 2, [3, 1, 5], 2, -1),
            0,
            "terrain-drawn stone below SHOULD hide the cap's bottom face -- if this control is \
             wrong the assertion below proves nothing"
        );
        assert_eq!(
            face_quads(&world, 2, [1, 1, 5], 2, -1),
            4,
            "the cap resting on a MESH-drawn trunk must keep its bottom face: the trunk mesh does \
             not draw terrain, so a face suppressed here is drawn by nothing and reads as sky"
        );

        // --- the side-neighbour site (axis 0, sign +1) ---
        assert_eq!(
            face_quads(&world, 2, [2, 1, 1], 0, 1),
            0,
            "a terrain-drawn stone column beside it SHOULD hide the +X face -- if this control is \
             wrong the assertion below proves nothing"
        );
        assert_eq!(
            face_quads(&world, 2, [0, 1, 1], 0, 1),
            4,
            "the cell beside a MESH-drawn trunk must keep its +X face, all four sub-quads of it"
        );
    }

    /// The DRAW SET, which is what feeds every face-emission decision the tests above pin.
    ///
    /// Those tests all use a cell that is exposed for reasons of its own, so they pass whether or
    /// not the draw set is tree-aware -- and on the real world it was not. The ground directly
    /// under a trunk is ringed by rock and capped by the trunk; `is_visible_at_slice` reads a
    /// `TreeTrunk` cell as ordinary solid cover, judges the cell hidden, and it never reaches
    /// `build_chunk_meshes` at all. Its top face -- the ground the trunk stands on -- is then
    /// drawn by nothing, because the tree mesh draws no terrain.
    ///
    /// So the fixture here is deliberately the one the other tests do NOT have: the cell is
    /// enclosed on all four sides and below, and its ONLY opening is the trunk above it. The stone
    /// control is the same geometry with a terrain-drawn column, where hiding the face is correct.
    #[test]
    fn the_ground_under_a_trunk_reaches_the_mesher_even_when_rock_rings_it() {
        let dims = Dims { x: 3, y: 3, z: 8 };
        let at = |x: usize, y: usize, z: usize| x + y * 3 + z * 9;
        let build = |trunk: bool| {
            let mut tiles = vec![Tile::Empty; 3 * 3 * 8];
            for x in 0..3 {
                for y in 0..3 {
                    for z in 0..2 {
                        tiles[at(x, y, z)] = Tile::Solid(protocol::Material::Stone);
                    }
                }
            }
            let material = if trunk {
                protocol::Material::TreeTrunk
            } else {
                protocol::Material::Stone
            };
            for z in 2..5 {
                tiles[at(1, 1, z)] = Tile::Solid(material);
            }
            world(dims, tiles)
        };
        let (tree, stone) = (build(true), build(false));
        let level = dims.z.saturating_sub(1) as i32;
        assert!(
            tree_cover_at(&tree, level).covers([1, 1, 2]),
            "the fixture is only meaningful if a mesh actually carries the trunk"
        );
        assert!(
            !is_exposed(&stone, [1, 1, 1]),
            "the fixture is only meaningful if rock rings the cell -- an exposed cell reaches the \
             mesher for reasons that have nothing to do with trees, which is why every earlier \
             test here passes with the draw set unfixed"
        );

        assert_eq!(
            face_quads(&stone, 2, [1, 1, 1], 2, 1),
            0,
            "a terrain-drawn stone column above SHOULD hide the top face -- if this control is \
             wrong the assertion below proves nothing"
        );
        assert_eq!(
            face_quads(&tree, 2, [1, 1, 1], 2, 1),
            4,
            "the ground under a MESH-drawn trunk must reach the mesher and keep its top face, all \
             four sub-quads of it: the trunk mesh draws no terrain, so this face is drawn by \
             nothing and the camera sees straight through to the sky"
        );
    }

    /// How many fine sub-quads the terrain mesher emits for one cell's face on `(axis, sign)`.
    ///
    /// Asked of the emitted masks, not of a face count -- AC12 is about what is DRAWN, and a
    /// count cannot tell a missing face from a differently-merged one. It returns the COUNT and
    /// not a bool for the reason the review found: `any` is true when even one of the
    /// `subdiv * subdiv` sub-quads survives, so a regression dropping three of four at
    /// `--subdiv 2` reads exactly like a healthy face.
    ///
    /// Mask coordinates follow `emit_quad`'s corner mapping, which is NOT the same on every
    /// axis: axis 2 -> (fine x, fine y); axis 0 -> (fine y, fine z); axis 1 -> (fine z, fine x).
    fn face_quads(mirror: &Mirror, subdiv: i32, cell: [i32; 3], axis: usize, sign: i32) -> usize {
        let level = mirror.dims().z.saturating_sub(1) as i32;
        let positions = terrain_positions_at(mirror, level);
        let plane = (cell[axis] + i32::from(sign > 0)) * subdiv;
        let (ua, va) = match axis {
            0 => (1, 2),
            1 => (2, 0),
            _ => (0, 1),
        };
        let us = (cell[ua] * subdiv)..(cell[ua] * subdiv + subdiv);
        let vs = (cell[va] * subdiv)..(cell[va] * subdiv + subdiv);
        build_chunk_meshes(
            mirror,
            &positions,
            subdiv,
            level,
            None,
            &tree_cover_at(mirror, level),
        )
        .values()
        .map(|chunk_mesh| {
            chunk_mesh
                .masks
                .iter()
                .filter(|(key, _)| key.axis == axis && key.sign == sign && key.plane == plane)
                .map(|(_, mask)| {
                    mask.iter()
                        .filter(|(u, v)| us.contains(u) && vs.contains(v))
                        .count()
                })
                .sum::<usize>()
        })
        .sum()
    }

    /// `--subdiv N > 1` draws no `TerrainTile`, which is what broke the capture's draw-set
    /// oracle. Every drawn coarse cell must still be recorded on some chunk, and exactly once.
    #[test]
    fn every_drawn_cell_is_recorded_on_exactly_one_chunk() {
        let mirror = staircase();
        let level = mirror.dims().z.saturating_sub(1) as i32;
        let positions = terrain_positions_at(&mirror, level);
        let mut recorded = Vec::new();
        for (_, chunk_mesh) in build_chunk_meshes(
            &mirror,
            &positions,
            4,
            level,
            None,
            &tree_cover_at(&mirror, level),
        ) {
            recorded.extend(chunk_mesh.cells);
        }
        let unique = recorded.iter().copied().collect::<BTreeSet<_>>();
        assert_eq!(recorded.len(), unique.len(), "a cell was recorded twice");
        let drawn = positions.iter().copied().collect::<BTreeSet<_>>();
        assert!(
            drawn.is_subset(&unique),
            "a cell in the draw set reached no mesh at all"
        );
        // The fine mesher draws MORE coarse cells than the coarse draw set, and must: a pit
        // carved into one cell's top uncovers the side of a neighbour that is fully buried at
        // the coarse scale and so never appears in `positions`. Nothing else would emit those
        // faces, and the gap would be a hole in the rock. Every extra must be exactly that.
        for cell in unique.difference(&drawn) {
            assert!(
                !is_exposed(&mirror, *cell),
                "{cell:?} is exposed, so it belongs in the draw set, not outside it"
            );
            assert!(
                [[-1, 0], [1, 0], [0, -1], [0, 1]].iter().any(|[dx, dy]| {
                    let side = [cell[0] + dx, cell[1] + dy, cell[2]];
                    column_heights(&mirror, side, 4, level).is_some()
                }),
                "{cell:?} is buried and has no carved neighbour to uncover it"
            );
        }
    }

    fn mirror(tiles: Vec<Tile>) -> Mirror {
        Mirror::from_snapshot(Snapshot {
            msg_type: MessageType::Snapshot,
            dims: Dims { x: 2, y: 1, z: 1 },
            tiles,
            entities: Vec::new(),
            designations: Vec::new(),
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            tick: 0,
            goals: Vec::new(),
        })
        .unwrap()
    }

    #[test]
    fn exposed_predicate_keeps_boundary_solids_but_hides_fully_enclosed_ones() {
        let edge = mirror(vec![
            Tile::Solid(protocol::Material::Ice),
            Tile::Solid(protocol::Material::Ice),
        ]);
        assert!(is_exposed(&edge, [0, 0, 0]));
        let enclosed = Mirror::from_snapshot(Snapshot {
            msg_type: MessageType::Snapshot,
            dims: Dims { x: 3, y: 3, z: 3 },
            tiles: vec![Tile::Solid(protocol::Material::Ice); 27],
            entities: Vec::new(),
            designations: Vec::new(),
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            tick: 0,
            goals: Vec::new(),
        })
        .unwrap();
        assert!(!is_exposed(&enclosed, [1, 1, 1]));
    }

    #[test]
    fn ramps_are_drawn_and_occlude_like_solids() {
        let ramp_edge = mirror(vec![
            Tile::Ramp(protocol::Material::Ice),
            Tile::Solid(protocol::Material::Ice),
        ]);
        assert!(
            is_exposed(&ramp_edge, [0, 0, 0]),
            "a boundary ramp belongs to the draw set"
        );
        assert_eq!(
            terrain_material(&ramp_edge, [0, 0, 0]),
            protocol::Material::Ice
        );
        let mut tiles = vec![Tile::Solid(protocol::Material::Ice); 27];
        tiles[12] = Tile::Ramp(protocol::Material::Ice); // [0, 1, 1], a face neighbour of the centre
        let enclosed = Mirror::from_snapshot(Snapshot {
            msg_type: MessageType::Snapshot,
            dims: Dims { x: 3, y: 3, z: 3 },
            tiles,
            entities: Vec::new(),
            designations: Vec::new(),
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            tick: 0,
            goals: Vec::new(),
        })
        .unwrap();
        assert!(
            !is_exposed(&enclosed, [1, 1, 1]),
            "a ramp neighbour occludes like a solid"
        );
    }

    #[test]
    fn snow_caps_follow_material_and_exposure_in_a_seed_shaped_toy_world() {
        let toy = Mirror::from_snapshot(Snapshot {
            msg_type: MessageType::Snapshot,
            dims: Dims { x: 10, y: 1, z: 2 },
            tiles: vec![
                Tile::Solid(protocol::Material::Ice),
                Tile::Solid(protocol::Material::Snow),
                Tile::Solid(protocol::Material::TreeFoliage),
                Tile::Solid(protocol::Material::Stone),
                Tile::Solid(protocol::Material::Stone),
                Tile::Solid(protocol::Material::Soil),
                Tile::Ramp(protocol::Material::Ice),
                Tile::Ramp(protocol::Material::Snow),
                Tile::Ramp(protocol::Material::Stone),
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Solid(protocol::Material::Ice),
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
            ],
            entities: Vec::new(),
            designations: Vec::new(),
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            tick: 0,
            goals: Vec::new(),
        })
        .unwrap();
        assert!(
            !has_snow_cap(&toy, [0, 0, 0]),
            "exposed ice keeps its blue top"
        );
        assert!(has_snow_cap(&toy, [1, 0, 0]), "snow can settle on snow");
        assert!(
            !has_snow_cap(&toy, [2, 0, 0]),
            "foliage stays dark so ground-level skirts cannot read as snow slabs"
        );
        assert!(has_snow_cap(&toy, [4, 0, 0]), "stone can carry snow");
        // CHANGED 2026-08-18 from "soil can carry snow" (5.4's rule) at Wolf's second live
        // viewing: soil is never the natural surface on this seed, so a sky-exposed soil tile is
        // excavated ground, and capping it drew snow brighter than the tile that was dug away.
        // NOTE: stone has the same latent shape, but no named dig site exposes it, so the rule
        // stays narrow rather than general.
        assert!(
            !has_snow_cap(&toy, [5, 0, 0]),
            "sky-exposed soil is dug ground and must stay bare"
        );
        assert!(
            !has_snow_cap(&toy, [3, 0, 0]),
            "covered terrain keeps its dark flank"
        );
        assert!(
            !has_snow_cap(&toy, [6, 0, 0]),
            "ice ramps keep their blue tops"
        );
        assert!(has_snow_cap(&toy, [7, 0, 0]), "snow ramps are capped");
        assert!(has_snow_cap(&toy, [8, 0, 0]), "stone ramps are capped");
        assert!(!has_snow_cap(&toy, [9, 0, 0]), "air never receives a cap");
    }

    #[test]
    fn foliage_tapers_from_wide_mid_crown_to_narrow_tip_and_skirt() {
        let spruce = Mirror::from_snapshot(Snapshot {
            msg_type: MessageType::Snapshot,
            dims: Dims { x: 1, y: 1, z: 6 },
            tiles: vec![
                Tile::Solid(Material::TreeFoliage),
                Tile::Solid(Material::TreeTrunk),
                Tile::Solid(Material::TreeFoliage),
                Tile::Solid(Material::TreeFoliage),
                Tile::Solid(Material::TreeFoliage),
                Tile::Empty,
            ],
            entities: Vec::new(),
            designations: Vec::new(),
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            tick: 0,
            goals: Vec::new(),
        })
        .unwrap();

        assert_eq!(foliage_scale(&spruce, [0, 0, 0]), 0.62, "skirt");
        assert_eq!(foliage_scale(&spruce, [0, 0, 2]), 0.95, "mid crown");
        assert_eq!(foliage_scale(&spruce, [0, 0, 3]), 0.78, "upper crown");
        assert_eq!(foliage_scale(&spruce, [0, 0, 4]), 0.62, "crown tip");
    }

    #[test]
    fn tree_yaw_varies_between_columns_without_disturbing_the_variant_draw() {
        // The client drew all 265 pines at identity rotation while the bench randomised quarter
        // turns and said why, so the frame approved as candidate D differed from the one the
        // client draws. Three properties, and the third is the one a careless refactor breaks.
        let columns = (0..40).flat_map(|x| (0..40).map(move |y| (x, y)));

        // 1. Deterministic.
        assert_eq!(tree_yaw_hash(7, 11), tree_yaw_hash(7, 11));

        // 2. It actually varies -- all four quarter turns must appear, or the forest still reads
        //    as one repeated tree.
        let turns = columns
            .clone()
            .map(|(x, y)| tree_yaw_hash(x, y) % 4)
            .collect::<BTreeSet<_>>();
        assert_eq!(
            turns,
            BTreeSet::from([0, 1, 2, 3]),
            "every quarter turn must occur across a 40x40 patch"
        );

        // 3. Yaw is an INDEPENDENT draw from variant. Salting one hash to serve both would make
        //    every column of a given species face the same way.
        assert!(
            columns
                .clone()
                .any(|(x, y)| tree_yaw_hash(x, y) % 4 != tree_variant_hash(x, y) % 4),
            "yaw must not be a restatement of the variant draw"
        );

        // 4. The variant draw is UNCHANGED by adding yaw. FNV-1a mixes every byte, so routing the
        //    variant through a salted hash -- even with a zero salt -- silently reshuffles which
        //    pine each column gets. These are the pre-yaw values, computed by hand from FNV-1a
        //    over the two little-endian words alone.
        let mut expected = 0x811C_9DC5_u32;
        for value in [7_u32, 11_u32] {
            for byte in value.to_le_bytes() {
                expected ^= u32::from(byte);
                expected = expected.wrapping_mul(0x0100_0193);
            }
        }
        assert_eq!(
            tree_variant_hash(7, 11),
            expected,
            "the species assignment must be byte-identical to the unsalted hash"
        );
    }

    #[test]
    fn a_gapped_trunk_column_is_rejected_and_falls_back_to_cubes() {
        // The gap is PRE-EXISTING in the snapshot, never produced by digging through the new
        // code. The fallback exists for a world that ALREADY holds a column the mesh rule cannot
        // represent, and a fixture built by the new path would only prove that path agrees with
        // itself. Columns sit 4 apart because `place_trees` keeps trunks 3 apart in Chebyshev and
        // the cover's crown ring reaches one cell -- adjacent fixtures would overlap and the
        // assertions below would be measuring the wrong thing.
        let dims = Dims { x: 5, y: 1, z: 7 };
        let mut tiles = vec![Tile::Empty; 5 * 7];
        let at = |x: usize, z: usize| x + z * 5;
        for z in 0..3 {
            tiles[at(0, z)] = Tile::Solid(Material::TreeTrunk);
        }
        // Same base, same top, one cell missing in the middle: min and max are IDENTICAL to a
        // whole four-cell column, so height alone reads 5 and the rule accepted it before.
        for z in [0, 1, 3] {
            tiles[at(4, z)] = Tile::Solid(Material::TreeTrunk);
        }
        let mirror = Mirror::from_snapshot(Snapshot {
            msg_type: MessageType::Snapshot,
            dims,
            tiles,
            entities: Vec::new(),
            designations: Vec::new(),
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            tick: 0,
            goals: Vec::new(),
        })
        .unwrap();

        let level = 6;
        assert_eq!(
            tree_meshes(&mirror, level)
                .iter()
                .map(|(base, _)| *base)
                .collect::<Vec<_>>(),
            vec![[0, 0, 0]],
            "only the contiguous column may be meshed"
        );
        // Spelled out so the discriminator is visible: at the SAME extent, an ungapped column is
        // accepted. The extent is not what rejects the gapped one -- the cell count is.
        assert!(
            classify_trunk_column(4, 0, 0, 3, 4, level).is_some(),
            "a four-cell column spanning z0..z3 is representable, so extent is not the rejector"
        );

        let cover = tree_cover_at(&mirror, level);
        let positions = terrain_positions_at(&mirror, level);
        for z in [0, 1, 3] {
            assert!(
                !cover.covers([4, 0, z]),
                "no mesh draws the gapped column at z {z}"
            );
            assert!(
                positions.contains(&[4, 0, z]),
                "a tree cell no mesh draws must fall back to the cube path, not vanish"
            );
        }
        for z in 0..3 {
            assert!(
                !positions.contains(&[0, 0, z]),
                "a meshed tree cell must not ALSO be drawn as a cube"
            );
        }
    }

    #[test]
    fn trunk_columns_choose_the_height_matched_mesh_and_keep_the_base_below_the_slice() {
        let trees = Mirror::from_snapshot(Snapshot {
            msg_type: MessageType::Snapshot,
            dims: Dims { x: 3, y: 1, z: 7 },
            tiles: vec![
                // z = 0
                Tile::Solid(Material::TreeTrunk),
                Tile::Solid(Material::TreeTrunk),
                Tile::Solid(Material::TreeTrunk),
                // z = 1
                Tile::Solid(Material::TreeTrunk),
                Tile::Solid(Material::TreeTrunk),
                Tile::Solid(Material::TreeTrunk),
                // z = 2
                Tile::Solid(Material::TreeTrunk),
                Tile::Solid(Material::TreeTrunk),
                Tile::Solid(Material::TreeTrunk),
                // z = 3
                Tile::Empty,
                Tile::Solid(Material::TreeTrunk),
                Tile::Solid(Material::TreeTrunk),
                // z = 4
                Tile::Empty,
                Tile::Empty,
                Tile::Solid(Material::TreeTrunk),
                // z = 5
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                // z = 6
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
            ],
            entities: Vec::new(),
            designations: Vec::new(),
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            tick: 0,
            goals: Vec::new(),
        })
        .unwrap();

        let fixture_heights = (0..3)
            .map(|x| {
                let trunk_levels = (0..7)
                    .filter(|&z| {
                        terrain_material_at(&trees, [x, 0, z]) == Some(Material::TreeTrunk)
                    })
                    .collect::<Vec<_>>();
                trunk_levels.last().unwrap() - trunk_levels.first().unwrap() + 2
            })
            .collect::<Vec<_>>();
        assert_eq!(
            fixture_heights,
            vec![4, 5, 6],
            "fixture must express three mesh heights"
        );
        assert!(
            tree_variant_hash(1, 0).is_multiple_of(2),
            "the height-five fixture column selects Tree02 only when its verified hash is even"
        );

        let columns = tree_meshes(&trees, 4);
        assert_eq!(
            columns,
            vec![
                ([0, 0, 0], TreeVariant::Tree01),
                ([1, 0, 0], TreeVariant::Tree02),
                ([2, 0, 0], TreeVariant::Tree04R),
            ],
            "the literal trunk heights map to the three signed-off mesh heights"
        );
    }

    #[test]
    fn a_dirty_crown_cell_retires_its_owning_tree_mesh() {
        let base = [10, 20, 7];
        assert!(
            tree_mesh_might_cover(base, [9, 19, 11]),
            "a diagonally offset crown cell must rebuild the mesh after it becomes empty"
        );
        assert!(
            tree_mesh_might_cover(base, [10, 20, 7]),
            "the trunk base remains part of its tree mesh"
        );
        assert!(
            !tree_mesh_might_cover(base, [8, 20, 11]),
            "a tile outside the literal one-cell crown ring must not rebuild this tree"
        );
        assert!(
            !tree_mesh_might_cover(base, [10, 20, 6]),
            "terrain below the trunk base belongs to the ground, not the tree mesh"
        );
    }

    #[test]
    fn the_world_edge_dissolves_inward_and_leaves_the_interior_alone() {
        let dims = Dims {
            x: 128,
            y: 128,
            z: 32,
        };
        // The interior is untouched, whichever axis you approach from.
        assert_eq!(rim_level([64, 64, 9], dims), 0);
        assert_eq!(rim_level([RIM_WIDTH, 64, 9], dims), 0);
        assert_eq!(rim_level([64, RIM_WIDTH, 9], dims), 0);

        // Every boundary face reaches the last step, or one side of the map keeps a raw edge.
        for corner in [[0, 64, 9], [127, 64, 9], [64, 0, 9], [64, 127, 9]] {
            assert_eq!(
                rim_level(corner, dims),
                RIM_LEVELS - 1,
                "the map boundary at {corner:?} must dissolve completely"
            );
        }

        // Monotonic inward, so the dissolve reads as a gradient rather than a ring.
        let walk: Vec<usize> = (0..=RIM_WIDTH)
            .map(|x| rim_level([x, 64, 9], dims))
            .collect();
        for pair in walk.windows(2) {
            assert!(
                pair[1] <= pair[0],
                "the dissolve must ease inward; {walk:?}"
            );
        }
        assert_eq!(walk.first(), Some(&(RIM_LEVELS - 1)));
        assert_eq!(walk.last(), Some(&0));

        // Eased, not linear: at half depth the dissolve must still be gentle, or the ramp
        // reads as a hard band the way the linear version did on the boot4 capture.
        let halfway = rim_level([RIM_WIDTH / 2, 64, 9], dims);
        assert!(
            halfway <= (RIM_LEVELS - 1) / 3,
            "the inner half of the rim must stay subtle; level {halfway} at half depth"
        );
    }

    /// Wolf's ruling, review-patch round 5: trees read as dark clumps because the approved
    /// artifact carries snow on its spruce layer tops and cube foliage had no equivalent. This
    /// is a MATERIAL choice on the exposed crown, deliberately not a terrain cap — capping
    /// foliage was round 3's defect (it buried the landform under ~9,500 bright slabs).
    #[test]
    fn only_the_exposed_crown_of_a_spruce_catches_snow_light() {
        let spruce = Mirror::from_snapshot(Snapshot {
            msg_type: MessageType::Snapshot,
            dims: Dims { x: 2, y: 1, z: 3 },
            tiles: vec![
                Tile::Solid(Material::TreeFoliage),
                Tile::Solid(Material::Snow),
                Tile::Solid(Material::TreeFoliage),
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
            ],
            entities: Vec::new(),
            designations: Vec::new(),
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            tick: 0,
            goals: Vec::new(),
        })
        .unwrap();

        assert!(
            has_snow_laden_crown(&spruce, [0, 0, 1]),
            "the topmost exposed foliage cube catches the snow light"
        );
        assert!(
            !has_snow_laden_crown(&spruce, [0, 0, 0]),
            "foliage with foliage above it stays dark inside the crown"
        );
        assert!(
            !has_snow_laden_crown(&spruce, [1, 0, 0]),
            "snow terrain is not foliage and keeps the terrain cap path"
        );
        assert!(
            !has_snow_laden_crown(&spruce, [0, 0, 2]),
            "air never catches snow"
        );
        // The crown must not ALSO take a terrain cap — that combination was round 3's defect.
        assert!(
            !has_snow_cap(&spruce, [0, 0, 1]),
            "a snow-laden crown is a material, never a terrain slab"
        );
    }

    /// Wolf's ruling at 9.4's review: sky exposure alone put snow on the SKIRT. `place_trees`
    /// stamps a foliage ring at `surface + 1` whose cells have open sky beside the trunk, so
    /// 1,246 of 1,824 ground-level skirt cells were rendering at the bright crown colour — a lit
    /// ring around the base of every tree, which is the "bright slab on every ground-level skirt
    /// tile" the predicate's own doc comment says the material swap exists to avoid. Measured on
    /// the shipped world after this fix: ground-resting bright cells 1,029 -> 0.
    #[test]
    fn foliage_resting_on_the_ground_is_a_skirt_and_never_catches_snow() {
        // THE SKIRT CELL MUST HAVE OPEN SKY. A first draft of this fixture stacked foliage
        // directly above it, so the pre-existing sky-exposure clause returned false first and the
        // assertion passed without ever reaching the ground-rest clause — vacuous, and the
        // sabotage row caught it. Column x=0 is the skirt (on terrain, open sky); column x=1 is a
        // real crown (on foliage, open sky).
        let sapling = Mirror::from_snapshot(Snapshot {
            msg_type: MessageType::Snapshot,
            dims: Dims { x: 2, y: 1, z: 4 },
            tiles: vec![
                Tile::Solid(Material::Snow),
                Tile::Solid(Material::Snow),
                Tile::Solid(Material::TreeFoliage),
                Tile::Solid(Material::TreeFoliage),
                Tile::Empty,
                Tile::Solid(Material::TreeFoliage),
                Tile::Empty,
                Tile::Empty,
            ],
            entities: Vec::new(),
            designations: Vec::new(),
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            tick: 0,
            goals: Vec::new(),
        })
        .unwrap();

        assert!(
            !has_snow_laden_crown(&sapling, [0, 0, 1]),
            "foliage sitting directly on terrain is a skirt, not a crown, however open the sky \
             beside it"
        );
        assert!(
            has_snow_laden_crown(&sapling, [1, 0, 2]),
            "foliage standing on more foliage with open sky above it is still a crown"
        );
    }
}
