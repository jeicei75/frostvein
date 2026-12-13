#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Duration;

/// Independent of `appearance.rs` on purpose: a lantern dimmer than this cannot read as a warm
/// pool, whatever the table says. Deliberately far below the shipped 5,000,000 so it constrains
/// only the dark end and never has to move when the look is tuned.
const LANTERN_VISIBLE_INTENSITY_FLOOR: f32 = 1_000_000.0;

use bevy::color::ColorToPacked;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::light::NotShadowCaster;
use bevy::time::TimeUpdateStrategy;
use bevy::{
    MinimalPlugins,
    app::App,
    camera::{CameraProjection, RenderTargetInfo},
    dev_tools::fps_overlay::FpsOverlayConfig,
    ecs::system::RunSystemOnce,
    input::{
        ButtonInput,
        mouse::{MouseButton, MouseMotion, MouseWheel},
    },
    pbr::{DistanceFog, FogFalloff},
    prelude::{
        Assets, Camera, DirectionalLight, Entity as BevyEntity, GlobalTransform, KeyCode, Mesh,
        Mesh3d, MeshMaterial3d, Or, PointLight, Resource, StandardMaterial, Text, Transform, UVec2,
        Vec2, Vec3, Window, With, Without,
    },
    window::{PrimaryWindow, WindowResolution},
};

#[derive(Resource)]
struct TestWireSender(std::sync::mpsc::SyncSender<anyhow::Result<WireMessage>>);
use client_core::Mirror;
use gui::{
    atmosphere::{Atmosphere, SNOWFLAKE_COUNT, STAR_COUNT, Snowflake, setup_atmosphere},
    camera::{CameraRig, camera_readout_line},
    capture::{CaptureState, accumulate_motion},
    command::PendingCommands,
    designate::{DesignateHint, DesignateMode, DragAnchor, DragMode, designation_hint},
    ingest::{
        CaptureDistance, IngestReceiver, LastCameraReadout, MirrorResource, ProjectionSet,
        ProjectionWork, ScriptedCursor, SliceReadout, WireMessage, client_systems, fog_falloff,
        projection_systems, reconcile_projection,
    },
    pick::{Face, PickedCell, PickedTile, SelectedDwarf},
    project::{
        ClientLocal, DragPreview, HoverHighlight, ProjectedDesignation, ProjectedItem,
        ProjectedZone, SnowCap, TerrainTile, WorldProjected, setup_projection_assets,
        sync_hover_highlight,
    },
    slice::SliceLevel,
    transform::world_to_render,
};
use protocol::{
    Delta, Designation, DesignationKind, Dims, Entity, EntityKind, Item, JobState, Material,
    MessageType, Snapshot, Speed, Tile, TileChange, Zone,
};

fn headless_app(snapshot: Snapshot) -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .insert_resource(MirrorResource(Mirror::from_snapshot(snapshot).unwrap()))
        .insert_resource(ProjectionWork {
            snapshot: true,
            dirty_tiles: Default::default(),
            ..Default::default()
        })
        .add_systems(bevy::app::Startup, setup_projection_assets);
    projection_systems(&mut app);
    app
}

/// Presses a key for exactly one frame. `MinimalPlugins` brings no `InputPlugin`, so nothing ever
/// runs `ButtonInput::clear()` and a pressed key stays JUST-pressed forever — a test that presses
/// once and then updates twice silently moves two levels and asserts against the wrong world.
/// Production is unaffected: `DefaultPlugins` carries `InputPlugin`.
fn press_once(app: &mut App, key: KeyCode) {
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(key);
    app.update();
    // `release` before `clear`: clearing alone drops `just_pressed` but leaves the key in
    // `pressed`, and a later `press` of a key already held registers nothing at all — so the
    // second tap of the same key would silently do nothing.
    let mut input = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    input.release(key);
    input.clear();
}

fn apply_delta(app: &mut App, delta: Delta) {
    app.world_mut()
        .run_system_once(
            move |mut mirror: bevy::prelude::ResMut<MirrorResource>,
                  mut work: bevy::prelude::ResMut<ProjectionWork>,
                  mut clock: bevy::prelude::ResMut<gui::blend::TickClock>,
                  mut headings: bevy::prelude::ResMut<gui::project::DwarfHeadings>| {
                gui::ingest::apply_wire_delta(
                    &mut mirror.0,
                    &mut work,
                    &mut clock,
                    &mut headings,
                    delta.clone(),
                );
            },
        )
        .expect("the production delta path must run");
}

fn apply_snapshot(app: &mut App, snapshot: Snapshot) {
    app.world_mut()
        .run_system_once(
            move |mut mirror: bevy::prelude::ResMut<MirrorResource>,
                  mut work: bevy::prelude::ResMut<ProjectionWork>,
                  mut clock: bevy::prelude::ResMut<gui::blend::TickClock>,
                  mut headings: bevy::prelude::ResMut<gui::project::DwarfHeadings>| {
                gui::ingest::apply_wire_snapshot(
                    &mut mirror.0,
                    &mut work,
                    &mut clock,
                    &mut headings,
                    snapshot.clone(),
                )
                .unwrap();
            },
        )
        .expect("the production snapshot path must run");
}

fn snapshot(tiles: Vec<Tile>, entities: Vec<Entity>) -> Snapshot {
    snapshot_with_dims(Dims { x: 2, y: 1, z: 1 }, tiles, entities)
}

fn snapshot_with_dims(dims: Dims, tiles: Vec<Tile>, entities: Vec<Entity>) -> Snapshot {
    Snapshot {
        msg_type: MessageType::Snapshot,
        dims,
        tiles,
        entities,
        designations: Vec::new(),
        zones: Vec::new(),
        plants: Vec::new(),
        items: Vec::new(),
        speed: Speed::Normal,
        tick: 0,
        goals: Vec::new(),
    }
}

fn delta(tiles: Vec<TileChange>, entities: Vec<Entity>) -> Delta {
    delta_at(1, tiles, entities)
}

fn delta_at(tick: u64, tiles: Vec<TileChange>, entities: Vec<Entity>) -> Delta {
    Delta {
        msg_type: MessageType::Delta,
        tick,
        tiles,
        entities,
        designations: Vec::new(),
        zones: Vec::new(),
        plants: Vec::new(),
        items: Vec::new(),
        speed: Speed::Normal,
        refusals: Vec::new(),
        goals: Vec::new(),
    }
}

fn projected_translation(app: &mut App, id: u32) -> bevy::prelude::Vec3 {
    app.world_mut()
        .query::<(&WorldProjected, &Transform)>()
        .iter(app.world())
        .find_map(|(projected, transform)| (projected.0 == id).then_some(transform.translation))
        .expect("the wire entity must have a projection")
}

fn projected_intensity(app: &mut App, id: u32) -> f32 {
    app.world_mut()
        .query::<(&WorldProjected, &PointLight)>()
        .iter(app.world())
        .find_map(|(projected, light)| (projected.0 == id).then_some(light.intensity))
        .expect("the emitter must have a point light")
}

fn dwarf(id: u32, pos: [i32; 3]) -> Entity {
    Entity {
        id,
        kind: EntityKind::Dwarf,
        pos,
        state: JobState::Idle,
        light: None,
        identity: None,
        profession: None,
        job: None,
        carrying: None,
        hungry: None,
        miserable: None,
        idle: None,
    }
}

fn lantern_dwarf(id: u32, pos: [i32; 3]) -> Entity {
    Entity {
        id,
        kind: EntityKind::Dwarf,
        pos,
        state: JobState::Idle,
        light: Some(protocol::LightKind::Lantern),
        identity: None,
        profession: None,
        job: None,
        carrying: None,
        hungry: None,
        miserable: None,
        idle: None,
    }
}

fn projected_scene(app: &mut App) -> Vec<(u32, Option<[i32; 3]>, [i32; 3])> {
    let mut scene = app
        .world_mut()
        .query::<(&WorldProjected, Option<&TerrainTile>, &Transform)>()
        .iter(app.world())
        .map(|(marker, terrain, transform)| {
            (
                marker.0,
                terrain.map(|tile| tile.0),
                gui::transform::render_to_world(transform.translation),
            )
        })
        .collect::<Vec<_>>();
    scene.sort_unstable();
    scene
}

/// AD-14's rebuild invariant applied to MARKS. It needs its own oracle because marks deliberately
/// do not carry `WorldProjected` (Decision D2 — that id space already mixes sim ids with synthetic
/// terrain ids), so `projected_scene` above is structurally blind to them: reviewed 2026-08-21,
/// AC11's test despawned `&WorldProjected` only and compared through an oracle keyed the same way,
/// leaving the newest projected entity types unguarded by the very assertion meant to cover them.
fn projected_marks(app: &mut App) -> Vec<([i32; 3], Option<&'static str>, [i32; 3])> {
    let mut marks = app
        .world_mut()
        .query::<(
            &ProjectedDesignation,
            &gui::project::ProjectedDesignationKind,
            &Transform,
        )>()
        .iter(app.world())
        .map(|(mark, kind, transform)| {
            (
                mark.0,
                Some(match kind.0 {
                    DesignationKind::Dig => "dig",
                    DesignationKind::Channel => "channel",
                    // 12.7 Task 4: the cut mark's own headless tests land with the gui.
                    DesignationKind::Cut => "cut",
                    DesignationKind::Forage => "forage",
                }),
                gui::transform::render_to_world(transform.translation),
            )
        })
        .collect::<Vec<_>>();
    marks.extend(
        app.world_mut()
            .query::<(&ProjectedZone, &Transform)>()
            .iter(app.world())
            .map(|(zone, transform)| {
                (
                    zone.0,
                    None,
                    gui::transform::render_to_world(transform.translation),
                )
            }),
    );
    marks.sort_unstable();
    marks
}

/// `--version` prints the build stamp and exits, touching nothing else.
///
/// WHY THIS TEST EXISTS, and it is not the obvious reason. The flag was added for
/// `scripts/launch-gui.ps1`, verified BY HAND once, and then never pinned — so when it later
/// appeared to be missing there was no way to tell a broken build from a broken memory, and I
/// asserted it had never been committed when it had. A capability with no test is a capability
/// nobody can answer questions about.
///
/// It also pins the CHICKEN-AND-EGG the launcher depends on: the SHA comparison is what reports a
/// stale binary, and a binary too old to answer `--version` never reaches that comparison. So this
/// flag is load-bearing for a guard, not a convenience.
///
/// No daemon, no window: `--version` must answer on a machine with neither, which is exactly the
/// vehicle's situation when someone is checking what they just copied.
#[test]
fn version_prints_the_build_stamp_and_exits_without_a_daemon() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_gui"))
        .arg("--version")
        .output()
        .expect("the client must run");

    assert!(
        output.status.success(),
        "--version must exit 0 with no daemon and no window; got {:?} with stderr {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let first = stdout.lines().next().unwrap_or_default();
    assert_eq!(
        first,
        format!("gui build {}", gui::BUILD_SHA),
        "the launcher matches this line with ^gui build (\\S+)$ and compares the sha to the \
         checkout HEAD; if the shape moves, the launcher stops being able to identify a binary"
    );
}

#[test]
fn snapshot_marks_project_through_the_live_ingest_schedule() {
    let dims = Dims { x: 2, y: 2, z: 3 };
    let initial = snapshot_with_dims(dims, vec![Tile::Empty; 12], Vec::new());
    let mut app = headless_app(initial.clone());
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    app.insert_resource(IngestReceiver::new(receiver));
    let mut marked = initial;
    marked.designations = vec![Designation {
        pos: [0, 0, 1],
        kind: DesignationKind::Dig,
    }];
    marked.zones = vec![Zone { pos: [1, 0, 2] }];
    sender
        .send(Ok(WireMessage::Snapshot(Box::new(marked))))
        .unwrap();

    app.update();

    let designations = app
        .world_mut()
        .query::<&ProjectedDesignation>()
        .iter(app.world())
        .map(|mark| mark.0)
        .collect::<BTreeSet<_>>();
    let zones = app
        .world_mut()
        .query::<&ProjectedZone>()
        .iter(app.world())
        .map(|mark| mark.0)
        .collect::<BTreeSet<_>>();
    assert_eq!(designations, BTreeSet::from([[0, 0, 1]]));
    assert_eq!(zones, BTreeSet::from([[1, 0, 2]]));
}

/// AC12: a delivered designation must be visible at the end of the FIRST frame that ingests it.
/// A second update here would hide an extra-frame projection latency behind reconciliation.
#[test]
fn designation_delta_projects_in_the_same_update_that_ingests_it() {
    let dims = Dims { x: 2, y: 2, z: 2 };
    let initial = snapshot_with_dims(dims, vec![Tile::Solid(Material::Stone); 8], Vec::new());
    let mut app = headless_app(initial);
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    app.insert_resource(IngestReceiver::new(receiver));
    sender
        .send(Ok(WireMessage::Delta(Box::new(Delta {
            msg_type: MessageType::Delta,
            tick: 1,
            tiles: Vec::new(),
            entities: Vec::new(),
            designations: vec![Designation {
                pos: [1, 0, 1],
                kind: DesignationKind::Dig,
            }],
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            refusals: Vec::new(),
            goals: Vec::new(),
        }))))
        .unwrap();

    app.update();

    assert_eq!(
        app.world_mut()
            .query::<&ProjectedDesignation>()
            .iter(app.world())
            .map(|mark| mark.0)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([[1, 0, 1]]),
        "the designation delta must project in its first ingested frame"
    );
}

#[test]
fn mark_slabs_rest_on_their_ordered_surfaces_and_layer_a_channel_zone_overlap() {
    let dims = Dims { x: 2, y: 1, z: 2 };
    let initial = snapshot_with_dims(
        dims,
        vec![
            Tile::Solid(Material::Stone),
            Tile::Solid(Material::Stone),
            Tile::Empty,
            Tile::Empty,
        ],
        Vec::new(),
    );
    let mut app = headless_app(initial.clone());
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    app.insert_resource(IngestReceiver::new(receiver));
    let mut marked = initial;
    marked.designations = vec![
        Designation {
            pos: [0, 0, 0],
            kind: DesignationKind::Dig,
        },
        Designation {
            pos: [0, 0, 1],
            kind: DesignationKind::Channel,
        },
    ];
    marked.zones = vec![Zone { pos: [0, 0, 1] }];
    sender
        .send(Ok(WireMessage::Snapshot(Box::new(marked))))
        .unwrap();
    app.update();

    let mut designations = app
        .world_mut()
        .query::<(&ProjectedDesignation, &Transform)>();
    let dig = designations
        .iter(app.world())
        .find_map(|(mark, transform)| (mark.0 == [0, 0, 0]).then_some(*transform))
        .expect("the dig mark must project");
    let channel = designations
        .iter(app.world())
        .find_map(|(mark, transform)| (mark.0 == [0, 0, 1]).then_some(*transform))
        .expect("the channel mark must project");
    let mut zones = app.world_mut().query::<(&ProjectedZone, &Transform)>();
    let zone = zones
        .iter(app.world())
        .find_map(|(mark, transform)| (mark.0 == [0, 0, 1]).then_some(*transform))
        .expect("the zone mark must project");

    assert!(
        (dig.translation.y - 0.54).abs() < 1e-6,
        "a dig slab must sit on top of its solid rock; got {}",
        dig.translation.y
    );
    assert!(
        (channel.translation.y - 0.54).abs() < 1e-6,
        "a channel slab rests on its empty tile floor; got {}",
        channel.translation.y
    );
    assert!(
        (zone.translation.y - 0.64).abs() < 1e-6,
        "an overlapping zone layers above its channel; got {}",
        zone.translation.y
    );
    assert!(
        (dig.scale.x - 0.94).abs() < 1e-6 && (channel.scale.x - 0.94).abs() < 1e-6,
        "ordinary mark slabs need a gutter between adjacent tiles; got dig={} channel={}",
        dig.scale.x,
        channel.scale.x
    );
    assert!(
        (zone.scale.x - 0.6768).abs() < 1e-6,
        "the raised zone leaves the channel rim readable; got {}",
        zone.scale.x
    );
    assert!(
        (zone.scale.z - 0.6768).abs() < 1e-6,
        "the raised zone stays square; got {}",
        zone.scale.z
    );
}

#[test]
fn a_designation_kind_change_restyles_the_existing_position_mark() {
    let dims = Dims { x: 2, y: 2, z: 2 };
    let initial = snapshot_with_dims(dims, vec![Tile::Empty; 8], Vec::new());
    let mut app = headless_app(initial.clone());
    let (sender, receiver) = std::sync::mpsc::sync_channel(2);
    app.insert_resource(IngestReceiver::new(receiver));
    let mut marked = initial;
    marked.designations = vec![Designation {
        pos: [1, 1, 1],
        kind: DesignationKind::Dig,
    }];
    sender
        .send(Ok(WireMessage::Snapshot(Box::new(marked))))
        .unwrap();
    app.update();
    sender
        .send(Ok(WireMessage::Delta(Box::new(Delta {
            msg_type: MessageType::Delta,
            tick: 1,
            tiles: Vec::new(),
            entities: Vec::new(),
            designations: vec![Designation {
                pos: [1, 1, 1],
                kind: DesignationKind::Channel,
            }],
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            refusals: Vec::new(),
            goals: Vec::new(),
        }))))
        .unwrap();
    app.update();

    let marks = app
        .world_mut()
        .query::<(
            &ProjectedDesignation,
            &gui::project::ProjectedDesignationKind,
        )>()
        .iter(app.world())
        .map(|(mark, kind)| (mark.0, kind.0))
        .collect::<Vec<_>>();
    assert_eq!(marks, vec![([1, 1, 1], DesignationKind::Channel)]);

    // AC10 asks that a kind change RESTYLES the mark, and the bookkeeping component above is not
    // the style. Reviewed 2026-08-21: deleting the update path's `MeshMaterial3d` insert left the
    // whole suite green, this test included, because nothing looked at the material — a dig
    // retuned to a channel would have kept dig blue forever with the sabotage table green too.
    // The handle is compared against the assets table's own channel handle, so this cannot be
    // satisfied by any material at all, only by the right one.
    let handle = app
        .world_mut()
        .query::<(&ProjectedDesignation, &MeshMaterial3d<StandardMaterial>)>()
        .iter(app.world())
        .map(|(_, material)| material.0.clone())
        .next()
        .expect("the restyled mark must still carry a material");
    let drawn = app
        .world()
        .resource::<Assets<StandardMaterial>>()
        .get(&handle)
        .expect("the mark's material handle must resolve")
        .base_color;
    assert_eq!(
        drawn.to_srgba().to_u8_array_no_alpha(),
        gui::appearance::designation_color(DesignationKind::Channel)
            .to_srgba()
            .to_u8_array_no_alpha(),
        "the mark must be WEARING the channel colour after the kind change"
    );
    assert_ne!(
        drawn.to_srgba().to_u8_array_no_alpha(),
        gui::appearance::designation_color(DesignationKind::Dig)
            .to_srgba()
            .to_u8_array_no_alpha(),
        "a restyled channel must not still be wearing dig blue"
    );
}

/// The defect that made this story's own capture recipe photograph an empty site and exit 0.
/// `is_visible_at_slice` draws every solid tile AT the cut as a full cube spanning `[z-0.5, z+0.5]`
/// regardless of exposure, so a dig slab resting at `z+0.54` on the tile BELOW that cube was
/// sealed inside opaque rock. Measured live at the 2026-08-21 review on the story's own recipe:
/// 0 of 50 surviving marks visible from t+120 onward, while the instrument correctly printed
/// `designations=50` — every one of them projected, none of them seeable.
///
/// RULED 2026-08-21 (Wolf): promote a buried dig to the top face of the rock covering it. The
/// oracle here is hand-written geometry, not a re-read of `dig_mark_level`.
#[test]
fn a_dig_buried_under_the_cut_is_drawn_on_the_rock_that_covers_it() {
    let dims = Dims { x: 2, y: 2, z: 3 };
    let index = |x: usize, y: usize, z: usize| x + y * 2 + z * 4;
    let mut tiles = vec![Tile::Empty; 12];
    // Column [0,0]: rock at the cut covers the dig one level below it.
    tiles[index(0, 0, 1)] = Tile::Solid(Material::Ice);
    tiles[index(0, 0, 2)] = Tile::Solid(Material::Ice);
    // Column [1,0]: open sky above the dig, so nothing hides it and it must NOT be moved.
    tiles[index(1, 0, 1)] = Tile::Solid(Material::Ice);

    let mut world = snapshot_with_dims(dims, tiles, Vec::new());
    world.designations = vec![
        Designation {
            pos: [0, 0, 1],
            kind: DesignationKind::Dig,
        },
        Designation {
            pos: [1, 0, 1],
            kind: DesignationKind::Dig,
        },
    ];
    let mut app = headless_app(world);
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    app.insert_resource(IngestReceiver::new(receiver));
    drop(sender);
    app.update();

    let heights = app
        .world_mut()
        .query::<(&ProjectedDesignation, &Transform)>()
        .iter(app.world())
        .map(|(mark, transform)| (mark.0, transform.translation.y))
        .collect::<std::collections::BTreeMap<_, _>>();

    // The cut cube in column [0,0] spans [1.5, 2.5]; a slab at 1.54 is inside it, one at 2.54 is
    // on top of it. Both marks keep their own identity — only where they are DRAWN changes.
    let buried = heights[&[0, 0, 1]];
    assert!(
        buried > 2.5,
        "a dig under the cut-face cube must be drawn above that cube's top face, not at \
         {buried} where the rock encloses it"
    );
    assert!((buried - 2.54).abs() < 1e-5, "buried dig sat at {buried}");

    let open = heights[&[1, 0, 1]];
    assert!(
        (open - 1.54).abs() < 1e-5,
        "a dig with open sky above it is already visible and must stay on its own tile, not be \
         hoisted onto rock it does not mark; sat at {open}"
    );
}

/// A stockpile sits on standable ground: solid at `z-1`, air at `z`. So a stockpile at z and a
/// dig on the rock beneath it at `z-1` are marks on the SAME surface, and before this fix they
/// projected to byte-identical translations and scales with the same opaque mesh — measured at the
/// 2026-08-21 review as designation `[9,9,9]` and zone `[9,9,10]` both at `(9.000, 9.540, -9.000)`.
/// The story's own recipe hits it: the stockpile columns sit inside the dig rect, so the tiles
/// would z-fight exactly while AC5 ("is a stockpile tellable from a dig") is being judged.
#[test]
fn a_stockpile_over_a_dig_does_not_share_the_digs_surface() {
    let dims = Dims { x: 2, y: 2, z: 3 };
    let index = |x: usize, y: usize, z: usize| x + y * 2 + z * 4;
    let mut tiles = vec![Tile::Empty; 12];
    tiles[index(0, 0, 1)] = Tile::Solid(Material::Ice);

    let mut world = snapshot_with_dims(dims, tiles, Vec::new());
    world.designations = vec![Designation {
        pos: [0, 0, 1],
        kind: DesignationKind::Dig,
    }];
    world.zones = vec![Zone { pos: [0, 0, 2] }];
    let mut app = headless_app(world);
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    app.insert_resource(IngestReceiver::new(receiver));
    drop(sender);
    app.update();

    let dig = app
        .world_mut()
        .query::<(&ProjectedDesignation, &Transform)>()
        .iter(app.world())
        .map(|(_, transform)| *transform)
        .next()
        .expect("the dig must project");
    let zone = app
        .world_mut()
        .query::<(&ProjectedZone, &Transform)>()
        .iter(app.world())
        .map(|(_, transform)| *transform)
        .next()
        .expect("the zone must project");

    assert_ne!(
        dig.translation, zone.translation,
        "a stockpile and the dig beneath it must not occupy one surface"
    );
    assert_ne!(
        dig.scale, zone.scale,
        "the zone over a dig must be inset so both marks stay readable"
    );
    assert!(
        zone.translation.y > dig.translation.y,
        "the stockpile is the upper tile, so its slab must sit above the dig's"
    );
}

#[test]
fn marks_follow_the_slice_control_at_and_below_the_cut() {
    let dims = Dims { x: 2, y: 2, z: 3 };
    let initial = snapshot_with_dims(dims, vec![Tile::Empty; 12], Vec::new());
    let mut app = headless_app(initial.clone());
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    app.insert_resource(IngestReceiver::new(receiver));
    let mut marked = initial;
    marked.designations = vec![
        Designation {
            pos: [0, 0, 1],
            kind: DesignationKind::Dig,
        },
        Designation {
            pos: [1, 0, 2],
            kind: DesignationKind::Channel,
        },
    ];
    sender
        .send(Ok(WireMessage::Snapshot(Box::new(marked))))
        .unwrap();
    app.update();
    press_once(&mut app, KeyCode::Comma);

    let marks = app
        .world_mut()
        .query::<&ProjectedDesignation>()
        .iter(app.world())
        .map(|mark| mark.0)
        .collect::<BTreeSet<_>>();
    assert_eq!(marks, BTreeSet::from([[0, 0, 1]]));
}

#[test]
fn marks_are_world_projected_never_client_local() {
    let dims = Dims { x: 2, y: 2, z: 2 };
    let initial = snapshot_with_dims(dims, vec![Tile::Empty; 8], Vec::new());
    let mut app = headless_app(initial.clone());
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    app.insert_resource(IngestReceiver::new(receiver));
    let mut marked = initial;
    marked.designations = vec![Designation {
        pos: [0, 0, 1],
        kind: DesignationKind::Dig,
    }];
    marked.zones = vec![Zone { pos: [1, 0, 1] }];
    sender
        .send(Ok(WireMessage::Snapshot(Box::new(marked))))
        .unwrap();
    app.update();

    let mut query = app.world_mut().query::<(
        BevyEntity,
        Option<&WorldProjected>,
        Option<&ProjectedDesignation>,
        Option<&ProjectedZone>,
        Option<&ClientLocal>,
    )>();
    for (entity, world, designation, zone, local) in query.iter(app.world()) {
        let is_world = world.is_some() || designation.is_some() || zone.is_some();
        if is_world || local.is_some() {
            assert_ne!(
                is_world,
                local.is_some(),
                "{entity:?} crossed the projection partition"
            );
        }
    }
}

#[test]
fn cancellation_delta_despawns_a_missing_designation() {
    let mut app = app_with_one_designation();
    send_empty_designation_delta(&mut app, Vec::new());
    assert_no_designations(&mut app);
}

#[test]
fn consumption_delta_despawns_a_missing_designation_by_the_same_path() {
    let mut app = app_with_one_designation();
    send_empty_designation_delta(
        &mut app,
        vec![TileChange {
            pos: [0, 0, 1],
            tile: Tile::Empty,
        }],
    );
    assert_no_designations(&mut app);
}

#[test]
fn snapshot_then_delta_in_one_frame_leaves_no_stale_marks() {
    let dims = Dims { x: 2, y: 2, z: 2 };
    let initial = snapshot_with_dims(dims, vec![Tile::Empty; 8], Vec::new());
    let mut app = headless_app(initial.clone());
    let (sender, receiver) = std::sync::mpsc::sync_channel(2);
    app.insert_resource(IngestReceiver::new(receiver));
    let mut marked = initial;
    marked.designations = vec![Designation {
        pos: [0, 0, 1],
        kind: DesignationKind::Dig,
    }];
    sender
        .send(Ok(WireMessage::Snapshot(Box::new(marked))))
        .unwrap();
    sender
        .send(Ok(WireMessage::Delta(Box::new(Delta {
            msg_type: MessageType::Delta,
            tick: 1,
            tiles: Vec::new(),
            entities: Vec::new(),
            designations: Vec::new(),
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            refusals: Vec::new(),
            goals: Vec::new(),
        }))))
        .unwrap();
    app.update();
    assert_no_designations(&mut app);
}

fn app_with_one_designation() -> App {
    let dims = Dims { x: 2, y: 2, z: 2 };
    let initial = snapshot_with_dims(dims, vec![Tile::Solid(Material::Stone); 8], Vec::new());
    let mut app = headless_app(initial.clone());
    let (sender, receiver) = std::sync::mpsc::sync_channel(2);
    app.insert_resource(IngestReceiver::new(receiver));
    let mut marked = initial;
    marked.designations = vec![Designation {
        pos: [0, 0, 1],
        kind: DesignationKind::Dig,
    }];
    sender
        .send(Ok(WireMessage::Snapshot(Box::new(marked))))
        .unwrap();
    app.world_mut().insert_resource(TestWireSender(sender));
    app.update();
    app
}

fn send_empty_designation_delta(app: &mut App, tiles: Vec<TileChange>) {
    app.world_mut()
        .resource::<TestWireSender>()
        .0
        .send(Ok(WireMessage::Delta(Box::new(Delta {
            msg_type: MessageType::Delta,
            tick: 1,
            tiles,
            entities: Vec::new(),
            designations: Vec::new(),
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            refusals: Vec::new(),
            goals: Vec::new(),
        }))))
        .unwrap();
    app.update();
}

fn assert_no_designations(app: &mut App) {
    assert_eq!(
        app.world_mut()
            .query::<&ProjectedDesignation>()
            .iter(app.world())
            .count(),
        0,
        "the replaced mirror list must remove its stale projection"
    );
}

#[test]
fn keyboard_slice_rebuilds_the_cut_face_and_hides_surface_entities() {
    let dims = Dims { x: 3, y: 3, z: 3 };
    let mut app = headless_app(snapshot_with_dims(
        dims,
        vec![Tile::Solid(Material::Stone); 27],
        vec![dwarf(91, [1, 1, 2]), dwarf(92, [1, 1, 1])],
    ));
    app.update();
    assert_eq!(
        app.world().resource::<SliceLevel>().level(),
        2,
        "the boot frame starts at the world top"
    );

    press_once(&mut app, KeyCode::Comma);

    let terrain = app
        .world_mut()
        .query::<&TerrainTile>()
        .iter(app.world())
        .map(|tile| tile.0)
        .collect::<BTreeSet<_>>();
    let expected = (0..3)
        .flat_map(|x| (0..3).map(move |y| [x, y, 0]))
        .chain((0..3).flat_map(|x| (0..3).map(move |y| [x, y, 1])))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        terrain, expected,
        "the z=1 cut must include its buried floor while hiding z=2 terrain"
    );

    let projected = app
        .world_mut()
        .query::<&WorldProjected>()
        .iter(app.world())
        .map(|marker| marker.0)
        .collect::<BTreeSet<_>>();
    assert!(
        !projected.contains(&91),
        "a surface dwarf must not float above a slice"
    );
    assert!(
        projected.contains(&92),
        "an entity at the slice remains visible"
    );
}

#[test]
fn the_level_readout_is_drawn_on_the_live_path_and_follows_the_cut() {
    // AC9's whole mechanism. Both its systems lived in `run()` only, where no test could reach
    // them: deleting them left the suite green while "always know which level you are on" was
    // gone. They now register through `projection_systems`, so this test holds them.
    let dims = Dims { x: 3, y: 3, z: 3 };
    // Rock only on the bottom two levels: z 2 is open sky, so a cut at z 1 has nothing above it.
    let mut tiles = vec![Tile::Solid(Material::Stone); 18];
    tiles.extend(vec![Tile::Empty; 9]);
    let mut app = headless_app(snapshot_with_dims(dims, tiles, Vec::new()));
    app.update();

    let readout = |app: &mut App| {
        app.world_mut()
            .query::<(&Text, &SliceReadout)>()
            .iter(app.world())
            .map(|(text, _)| text.0.clone())
            .collect::<Vec<_>>()
    };

    // Independent oracle: the expected strings are written here, not read back from SliceLevel.
    // `cursor -` and `N ?` are the HONEST answers under `MinimalPlugins`: nothing is picked and
    // there is no camera to take a bearing from. A readout that invented a cell or a direction
    // here would be worse than one that says it does not know — the compass exists precisely
    // because this client used to say nothing about which way it faced.
    assert_eq!(
        readout(&mut app),
        vec!["Slice: z 2/2 - surface  cursor -  N ?".to_string()],
        "the readout must exist at boot and name the level"
    );

    press_once(&mut app, KeyCode::Comma);
    assert_eq!(
        readout(&mut app),
        vec!["Slice: z 1/2 - surface  cursor -  N ?".to_string()],
        "z 1 has only empty sky above it, so it is not underground"
    );

    press_once(&mut app, KeyCode::Comma);
    assert_eq!(
        readout(&mut app),
        vec!["Slice: z 0/2 - underground  cursor -  N ?".to_string()],
        "z 0 is covered by the rock at z 1"
    );
}

#[test]
fn items_above_the_cut_are_hidden_with_the_entities() {
    // The entity filter is defended by the sabotage table; the item filter was not, and removing
    // both item filters left the whole suite green.
    let dims = Dims { x: 3, y: 3, z: 3 };
    let mut snapshot = snapshot_with_dims(
        dims,
        vec![Tile::Solid(Material::Stone); 27],
        vec![dwarf(91, [1, 1, 1])],
    );
    snapshot.items = vec![
        Item {
            id: 501,
            pos: [0, 0, 2],
            kind: protocol::ItemKind::Stone,
            count: 1,
        },
        Item {
            id: 502,
            pos: [0, 1, 1],
            kind: protocol::ItemKind::Stone,
            count: 1,
        },
    ];
    let mut app = headless_app(snapshot);
    app.update();

    press_once(&mut app, KeyCode::Comma);

    let projected = app
        .world_mut()
        .query::<&WorldProjected>()
        .iter(app.world())
        .map(|marker| marker.0)
        .collect::<BTreeSet<_>>();
    assert!(
        !projected.contains(&501),
        "an item above the cut must not float over the slice"
    );
    assert!(
        projected.contains(&502),
        "an item at or below the cut stays visible"
    );
}

#[test]
fn sliced_view_does_not_spawn_dig_chips_above_the_cut() {
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 1, y: 1, z: 2 },
        vec![Tile::Solid(Material::Stone); 2],
        Vec::new(),
    ));
    app.update();
    press_once(&mut app, KeyCode::Comma);

    apply_delta(
        &mut app,
        delta(
            vec![TileChange {
                pos: [0, 0, 1],
                tile: Tile::Empty,
            }],
            Vec::new(),
        ),
    );
    app.update();

    let chips = app
        .world_mut()
        .query::<&gui::project::DigChip>()
        .iter(app.world())
        .count();
    assert_eq!(
        chips, 0,
        "a later dig above the selected level must not leave floating debris"
    );
}

#[test]
fn channel_under_debris_removes_chips_above_the_opened_floor() {
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 1, y: 1, z: 3 },
        vec![Tile::Solid(Material::Stone); 3],
        Vec::new(),
    ));
    app.update();
    apply_delta(
        &mut app,
        delta(
            vec![TileChange {
                pos: [0, 0, 2],
                tile: Tile::Empty,
            }],
            Vec::new(),
        ),
    );
    app.update();
    let chips = |app: &mut App| {
        app.world_mut()
            .query::<&gui::project::DigChip>()
            .iter(app.world())
            .map(|chip| chip.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(chips(&mut app).len(), gui::project::CHIPS_PER_TILE);
    apply_delta(
        &mut app,
        delta(
            vec![TileChange {
                pos: [0, 0, 1],
                tile: Tile::Empty,
            }],
            Vec::new(),
        ),
    );
    app.update();
    assert!(
        chips(&mut app)
            .iter()
            .all(|position| *position != [0, 0, 2])
    );
}

/// #168: a felled pine empties its whole column in one delta. Debris lies only where something
/// is under the emptied tile, so the foot of the trunk keeps its chips and the air above gets none.
#[test]
fn a_felled_tree_leaves_debris_at_its_foot_and_none_in_the_air() {
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 1, y: 1, z: 4 },
        vec![
            Tile::Solid(Material::Stone),
            Tile::Solid(Material::TreeTrunk),
            Tile::Solid(Material::TreeTrunk),
            Tile::Solid(Material::TreeFoliage),
        ],
        Vec::new(),
    ));
    app.update();

    apply_delta(
        &mut app,
        delta(
            (1..=3)
                .map(|z| TileChange {
                    pos: [0, 0, z],
                    tile: Tile::Empty,
                })
                .collect(),
            Vec::new(),
        ),
    );
    app.update();

    let mut chips_per_tile = BTreeMap::<[i32; 3], usize>::new();
    for chip in app
        .world_mut()
        .query::<&gui::project::DigChip>()
        .iter(app.world())
    {
        *chips_per_tile.entry(chip.0).or_default() += 1;
    }
    assert_eq!(
        chips_per_tile,
        BTreeMap::from([([0, 0, 1], gui::project::CHIPS_PER_TILE)]),
        "debris at the trunk's foot only: none may hang where the trunk and crown were"
    );
}

#[test]
fn top_slice_is_the_full_depth_draw_set_and_cannot_rise_above_the_world() {
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 3, y: 3, z: 3 },
        vec![Tile::Solid(Material::Stone); 27],
        Vec::new(),
    ));
    app.update();
    press_once(&mut app, KeyCode::Period);

    assert_eq!(app.world().resource::<SliceLevel>().level(), 2);
    let terrain = app
        .world_mut()
        .query::<&TerrainTile>()
        .iter(app.world())
        .map(|tile| tile.0)
        .collect::<BTreeSet<_>>();
    let expected = (0..3)
        .flat_map(|x| (0..3).flat_map(move |y| (0..3).map(move |z| [x, y, z])))
        .filter(|position| *position != [1, 1, 1])
        .collect::<BTreeSet<_>>();
    assert_eq!(
        terrain, expected,
        "the top level keeps the complete full-depth boundary, with no above-world slice"
    );
}

#[test]
fn projection_pipeline_blends_at_a_midpoint() {
    let id = 71;
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(id, [0, 0, 0])],
    ));
    app.update();

    apply_delta(&mut app, delta(vec![], vec![dwarf(id, [2, 0, 0])]));
    app.world_mut()
        .resource_mut::<gui::blend::TickClock>()
        .advance(0.01);
    app.update();

    let midpoint = projected_translation(&mut app, id);
    assert!(
        midpoint.x > 0.0 && midpoint.x < 2.0,
        "the shared projection schedule must run the blend: {midpoint:?}"
    );
}

#[test]
fn later_production_reconciliation_does_not_clobber_a_blended_translation() {
    let id = 72;
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(id, [0, 0, 0])],
    ));
    app.update();

    apply_delta(&mut app, delta(vec![], vec![dwarf(id, [2, 0, 0])]));
    app.world_mut()
        .resource_mut::<gui::blend::TickClock>()
        .advance(0.01);
    app.update();
    let midpoint = projected_translation(&mut app, id);
    assert!(midpoint.x > 0.0 && midpoint.x < 2.0);

    app.world_mut()
        .run_system_once(reconcile_projection)
        .expect("production reconciliation must run");
    assert_eq!(
        projected_translation(&mut app, id),
        midpoint,
        "reconciliation must leave translation to the blend after spawn"
    );
}

/// AC3, and the frame AFTER the spawn is the one that matters.
///
/// The authored dwarf's origin is his feet (`min Y = 0` per the asset contract), so he is drawn on
/// the cell FLOOR while cube kinds are drawn at the cell CENTRE. Placing him at the spawn alone is
/// not enough: `apply_entity_blending` rewrites the translation of every projected entity on every
/// subsequent frame, and it did so from a bare `world_to_render`. That left the dwarf correct for
/// exactly one frame and half a cell in the air -- two thirds of his own height -- from the next
/// one on. Wolf saw it from the seat; a spawn-only assertion could not.
///
/// The expected values below are HAND-WRITTEN from the convention, not computed from the code
/// under test: `world_to_render([x, y, z]) = (x, z, -y)`, a dwarf at cell z stands on the solid
/// block at z-1 whose unit-cube top is at render y = z - 0.5.
#[test]
fn the_dwarf_stands_on_the_cell_floor_and_stays_there_after_a_blend() {
    let id = 91;
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(id, [0, 0, 0])],
    ));
    app.update();

    // Cell z = 0, so the floor -- and his feet -- are at render y = -0.5.
    assert_eq!(
        projected_translation(&mut app, id),
        bevy::prelude::Vec3::new(0.0, -0.5, 0.0),
        "at spawn the dwarf's origin must sit on the cell floor, not its centre"
    );

    // Move him and let the blend arm rewrite his translation. This is the arm that was wrong.
    //
    // The ARRIVAL is deliberately not asserted here any more. A dwarf is now WALKED to his
    // delivered cell at `DWARF_WALK_CELLS_PER_SECOND` rather than lerped into it across one tick,
    // and this harness advances real time by microseconds per update, so no reachable number of
    // updates gets him there. The floor offset is what this test is about, and it is asserted on
    // both arms below: while he is walking, and after a move far enough to snap.
    apply_delta(&mut app, delta(vec![], vec![dwarf(id, [2, 0, 0])]));
    app.world_mut()
        .resource_mut::<gui::blend::TickClock>()
        .advance(10.0);
    app.update();
    let walking = projected_translation(&mut app, id);
    assert_eq!(
        walking.y, -0.5,
        "while walking to the delivered cell the dwarf must STILL be on the floor. A bare \
         world_to_render here lifts him half a cell on the frame after he appears."
    );
    assert!(
        (0.0..=2.0).contains(&walking.x),
        "he must be between the cell he left and the one delivered, not beyond either: {walking:?}"
    );

    // Beyond the snap distance he is not walking, he has been moved -- and the offset has to
    // survive that arm too, which is the one a teleport takes.
    apply_delta(&mut app, delta(vec![], vec![dwarf(id, [9, 0, 0])]));
    app.update();
    assert_eq!(
        projected_translation(&mut app, id),
        bevy::prelude::Vec3::new(9.0, -0.5, 0.0),
        "a snapped dwarf must land on the floor of the cell he was moved to"
    );
}

/// The SPAWN arm's floor offset, pinned on its own.
///
/// `the_dwarf_stands_on_the_cell_floor_and_stays_there_after_a_blend` cannot see a broken spawn:
/// `apply_entity_blending` rewrites the translation on the same frame, so it CORRECTS the spawn
/// before any assertion runs. A mutation removing the spawn offset survived that test, which is the
/// mutation table doing its job -- a green test that cannot fail pins nothing.
///
/// So this one runs `reconcile_projection` ALONE, on an entity that has just arrived, and reads the
/// translation before the blend has ever touched it.
#[test]
fn the_spawn_arm_places_the_dwarf_on_the_floor_before_any_blend() {
    let existing = 81;
    let arriving = 82;
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(existing, [0, 0, 0])],
    ));
    app.update();

    // A second dwarf arrives on the wire. Reconciliation spawns it; nothing else runs.
    apply_delta(
        &mut app,
        delta(
            vec![],
            vec![dwarf(existing, [0, 0, 0]), dwarf(arriving, [3, 0, 0])],
        ),
    );
    app.world_mut()
        .run_system_once(reconcile_projection)
        .expect("production reconciliation must run");

    assert_eq!(
        projected_translation(&mut app, arriving),
        bevy::prelude::Vec3::new(3.0, -0.5, 0.0),
        "the spawn arm must place the dwarf on the cell floor itself, not lean on the blend \
         writer to correct it a system later"
    );
}

/// Facing follows travel, and HOLDS when the dwarf stops -- Wolf's ruling, 2026-09-06.
///
/// Asserted on the forward VECTOR, not on the quaternion. Two quats can be equal rotations and
/// unequal bit patterns, and the forward vector is the thing anyone can actually see.
///
/// `world_to_render([x, y, z]) = (x, z, -y)`, so a step along sim +x is a step along render +x,
/// and the model faces Bevy's forward, -Z. The expected vectors below are written from that, not
/// read back from the code under test.
#[test]
fn the_dwarf_faces_where_he_is_walking_and_holds_it_when_he_stops() {
    let id = 95;
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(id, [0, 0, 0])],
    ));
    app.update();

    let forward = |app: &mut App| {
        let mut query = app.world_mut().query::<(&WorldProjected, &Transform)>();
        query
            .iter(app.world())
            .find_map(|(projected, transform)| {
                (projected.0 == id).then(|| transform.rotation * bevy::prelude::Vec3::NEG_Z)
            })
            .expect("the wire entity must have a projection")
    };

    // Walk north FIRST: sim +y is render -z.
    apply_delta(&mut app, delta(vec![], vec![dwarf(id, [0, 3, 0])]));
    app.world_mut()
        .resource_mut::<gui::blend::TickClock>()
        .advance(10.0);
    app.update();
    let north = forward(&mut app);
    assert!(
        north.z < -0.9 && north.y.abs() < 0.01,
        "walking along sim +y must face render -z, got {north:?}"
    );

    // Then east, and stop facing EAST on purpose. Bevy's `looking_to` falls back to -Z when it is
    // handed a zero direction, and -Z is exactly what walking north produces -- so stopping while
    // facing north cannot tell "held his facing" from "snapped to the fallback". Ending on +x can.
    // The first version of this test stopped facing north, and the sabotage that deletes the
    // zero-delta guard SURVIVED it.
    apply_delta(&mut app, delta(vec![], vec![dwarf(id, [2, 3, 0])]));
    app.world_mut()
        .resource_mut::<gui::blend::TickClock>()
        .advance(10.0);
    app.update();
    let east = forward(&mut app);
    assert!(
        east.x > 0.9 && east.y.abs() < 0.01,
        "walking along sim +x must face render +x and stay level, got {east:?}"
    );

    // STOP. The same position twice: nothing to face, so hold what is already there. He stops
    // the way the sim stops him, by starting WORK where he stands: the mirror reports only an
    // entity that differs, so a stop that repeats him unchanged never reaches the facing code at
    // all, and the sabotage that deletes the zero-delta guard SURVIVED that version too.
    let working = Entity {
        state: JobState::Work,
        ..dwarf(id, [2, 3, 0])
    };
    for _ in 0..3 {
        apply_delta(&mut app, delta(vec![], vec![working]));
        app.world_mut()
            .resource_mut::<gui::blend::TickClock>()
            .advance(10.0);
        app.update();
    }
    let held = forward(&mut app);
    assert!(
        (held - east).length() < 0.001,
        "a stopped dwarf must HOLD his last facing, not snap to a default: {east:?} -> {held:?}"
    );

    // A step and a stand delivered in ONE frame. Facing read once per frame from the mirror's
    // previous generation saw only the stand and kept him facing east, so a frozen world's
    // facings depended on how deltas batched into frames and no two captures agreed.
    apply_delta(&mut app, delta(vec![], vec![dwarf(id, [2, 1, 0])]));
    apply_delta(&mut app, delta(vec![], vec![dwarf(id, [2, 1, 0])]));
    app.world_mut()
        .resource_mut::<gui::blend::TickClock>()
        .advance(10.0);
    app.update();
    let south = forward(&mut app);
    assert!(
        south.z > 0.9 && south.y.abs() < 0.01,
        "a step followed by a stand in the same frame must still turn him to face it, got {south:?}"
    );
}

/// The floor drop is the dwarf's alone: a cube kind is drawn at the cell centre and must not move.
#[test]
fn the_floor_drop_does_not_move_the_cube_kinds() {
    let id = 92;
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![Entity {
            id,
            kind: EntityKind::Torch,
            pos: [0, 0, 0],
            state: JobState::Idle,
            light: None,
            identity: None,
            profession: None,
            job: None,
            carrying: None,
            hungry: None,
            miserable: None,
            idle: None,
        }],
    ));
    app.update();
    assert_eq!(
        projected_translation(&mut app, id),
        bevy::prelude::Vec3::new(0.0, 0.0, 0.0),
        "a unit cube's centre is its middle, so a torch stays at the cell centre"
    );
}

#[test]
fn a_wire_declared_dwarf_lantern_uses_the_shared_appearance_table() {
    let id = 77;
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![lantern_dwarf(id, [0, 0, 0])],
    ));
    app.update();

    let (_, light) = app
        .world_mut()
        .query::<(&WorldProjected, &PointLight)>()
        .iter(app.world())
        .find(|(projected, _)| projected.0 == id)
        .expect("a wire-declared lantern must project a point light");
    let expected = gui::appearance::light_properties(protocol::LightKind::Lantern);
    assert_eq!(
        light.color.to_srgba().to_u8_array_no_alpha(),
        expected.color.to_srgba().to_u8_array_no_alpha()
    );
    assert_eq!(light.range, expected.range);
    assert!(
        (0.95 * expected.intensity..=1.05 * expected.intensity).contains(&light.intensity),
        "the projected lantern intensity must match the appearance table it is sourced from"
    );
    // The band above is the table checked against itself, which is the right oracle for AC10
    // (the value came from the table, not a draw site) and no oracle at all for AC9 (the pool is
    // visible): zero the table row and the band becomes 0.0..=0.0, which 0.0 satisfies. Nothing
    // else in the suite reads intensity — the capture instrument only reads `range` — and
    // WARM_PIXEL_FLOOR was baselined from the torches and campfire alone, before lanterns existed.
    // This literal floor is what stands between an invisible lantern and Wolf discovering it on a
    // vehicle session.
    assert!(
        light.intensity >= LANTERN_VISIBLE_INTENSITY_FLOOR,
        "the lantern must be bright enough to read as a warm pool, not merely present"
    );
}

#[test]
fn a_dwarf_lantern_stays_on_its_blended_projection_transform() {
    let id = 78;
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![lantern_dwarf(id, [0, 0, 0])],
    ));
    app.update();

    apply_delta(&mut app, delta(vec![], vec![lantern_dwarf(id, [2, 0, 0])]));
    app.world_mut()
        .resource_mut::<gui::blend::TickClock>()
        .advance(0.01);
    app.update();

    let (translation, has_light) = app
        .world_mut()
        .query::<(&WorldProjected, &Transform, Option<&PointLight>)>()
        .iter(app.world())
        .find_map(|(projected, transform, light)| {
            (projected.0 == id).then_some((transform.translation, light.is_some()))
        })
        .expect("the dwarf remains projected");
    assert!(has_light, "the blended dwarf owns its lantern point light");
    assert_eq!(
        translation,
        projected_translation(&mut app, id),
        "the lantern and rendered dwarf share one blended transform"
    );
    assert!(
        translation.x > world_to_render([0, 0, 0]).x
            && translation.x < world_to_render([2, 0, 0]).x,
        "the lantern must follow the mid-blend dwarf position, not snap: {translation:?}"
    );
}

#[test]
fn an_unlit_dwarf_gets_no_point_light() {
    let id = 79;
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(id, [0, 0, 0])],
    ));
    app.update();

    let has_light = app
        .world_mut()
        .query::<(&WorldProjected, Option<&PointLight>)>()
        .iter(app.world())
        .find_map(|(projected, light)| (projected.0 == id).then_some(light.is_some()))
        .expect("the dwarf remains projected");
    assert!(
        !has_light,
        "point lights must be driven by wire light, not dwarf kind"
    );

    // The spawn frame is not enough. Reconciliation has a SECOND light-insertion arm for entities
    // that already exist, and sabotaging only that arm left the whole suite green: the same
    // dwarf-kind special-casing on a later frame was invisible. This is 6.1's defect class --
    // reconcile doing something wrong on a frame the spawn-frame test never reaches.
    app.update();
    app.world_mut()
        .run_system_once(reconcile_projection)
        .expect("production reconciliation must run");
    let has_light_later = app
        .world_mut()
        .query::<(&WorldProjected, Option<&PointLight>)>()
        .iter(app.world())
        .find_map(|(projected, light)| (projected.0 == id).then_some(light.is_some()))
        .expect("the dwarf remains projected");
    assert!(
        !has_light_later,
        "a later reconciliation pass must not light an unlit dwarf either"
    );
}

#[test]
fn snapshot_rewind_snaps_at_a_mid_blend_clock() {
    let id = 73;
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(id, [0, 0, 0])],
    ));
    app.update();

    apply_delta(&mut app, delta(vec![], vec![dwarf(id, [2, 0, 0])]));
    app.world_mut()
        .resource_mut::<gui::blend::TickClock>()
        .advance(0.01);
    app.update();
    let midpoint = projected_translation(&mut app, id);
    assert!(midpoint.x > 0.0 && midpoint.x < 2.0);

    let mut rewind = snapshot(vec![Tile::Empty, Tile::Empty], vec![dwarf(id, [19, 0, 0])]);
    rewind.tick = 2;
    apply_snapshot(&mut app, rewind);
    app.world_mut()
        .resource_mut::<gui::blend::TickClock>()
        .advance(0.01);
    app.update();

    assert_eq!(
        projected_translation(&mut app, id),
        // The dwarf draws on the cell FLOOR, not its centre -- his origin is his feet. The drop
        // is written out here rather than read from `entity_draw_offset`, so that changing the
        // offset fails this test instead of moving with it.
        world_to_render([19, 0, 0]) - bevy::prelude::Vec3::Y * 0.5,
        "a snapshot must snap even while the clock is half way through an interval"
    );
}

/// The four seam tests above hand-drive `TickClock::advance`, so they pass whether or not the
/// production system ever moves the clock. Replacing `time.delta_secs()` with `0.0` in
/// `blend_projection` left the whole suite green; this is the test that catches it.
#[test]
fn production_drives_the_blend_clock_from_frame_time() {
    let id = 75;
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(id, [0, 0, 0])],
    ));
    app.update();

    apply_delta(&mut app, delta(vec![], vec![dwarf(id, [2, 0, 0])]));
    let before = app.world().resource::<gui::blend::TickClock>().elapsed();
    assert_eq!(before, 0.0, "a delivered tick re-bases the clock");

    // Deliberately no hand-advanced clock: only the production blend system may move it.
    std::thread::sleep(std::time::Duration::from_millis(5));
    app.update();

    let after = app.world().resource::<gui::blend::TickClock>().elapsed();
    assert!(
        after > before,
        "the production blend system must advance the clock from frame time, was {before} then {after}"
    );
}

/// Same class one level down: `flickered_light_survives_...` only asserts the intensity differs
/// from the table value, which is true at t=0 from the per-id phase offset alone. Replacing
/// `time.elapsed_secs()` with `0.0` left the suite green — nothing asserted a light CHANGES.
#[test]
fn production_drives_the_flicker_from_elapsed_time() {
    let id = 76;
    let emitter = Entity {
        id,
        kind: EntityKind::Torch,
        pos: [0, 0, 0],
        state: JobState::Idle,
        light: Some(protocol::LightKind::Torch),
        identity: None,
        profession: None,
        job: None,
        carrying: None,
        hungry: None,
        miserable: None,
        idle: None,
    };
    let mut app = headless_app(snapshot(vec![Tile::Empty, Tile::Empty], vec![emitter]));
    app.update();
    let first = projected_intensity(&mut app, id);

    std::thread::sleep(std::time::Duration::from_millis(20));
    app.update();
    let second = projected_intensity(&mut app, id);

    assert_ne!(
        first, second,
        "the production flicker system must animate the light from elapsed time"
    );
}

#[test]
fn flickered_light_survives_a_later_production_reconciliation() {
    let id = 74;
    let emitter = Entity {
        id,
        kind: EntityKind::Torch,
        pos: [0, 0, 0],
        state: JobState::Idle,
        light: Some(protocol::LightKind::Torch),
        identity: None,
        profession: None,
        job: None,
        carrying: None,
        hungry: None,
        miserable: None,
        idle: None,
    };
    let mut app = headless_app(snapshot(vec![Tile::Empty, Tile::Empty], vec![emitter]));
    app.update();

    let flickered = app
        .world_mut()
        .query::<(&WorldProjected, &PointLight)>()
        .iter(app.world())
        .find_map(|(projected, light)| (projected.0 == id).then_some(light.intensity))
        .expect("the emitter must have a point light");
    assert_ne!(
        flickered,
        gui::appearance::light_properties(protocol::LightKind::Torch).intensity,
        "the shared projection schedule must run the flicker"
    );

    app.world_mut()
        .run_system_once(reconcile_projection)
        .expect("production reconciliation must run");
    let after_reconcile = app
        .world_mut()
        .query::<(&WorldProjected, &PointLight)>()
        .iter(app.world())
        .find_map(|(projected, light)| (projected.0 == id).then_some(light.intensity))
        .expect("reconciliation must retain the point light");
    assert_eq!(after_reconcile, flickered);
}

#[test]
fn campfire_light_casts_shadows_and_is_not_rewritten_by_a_later_reconciliation() {
    let id = 91;
    let campfire = Entity {
        id,
        kind: EntityKind::Campfire,
        pos: [0, 0, 0],
        state: JobState::Idle,
        light: Some(protocol::LightKind::Campfire),
        identity: None,
        profession: None,
        job: None,
        carrying: None,
        hungry: None,
        miserable: None,
        idle: None,
    };
    let mut app = headless_app(snapshot(vec![Tile::Empty, Tile::Empty], vec![campfire]));
    app.update();

    let shadowed = app
        .world_mut()
        .query::<(&WorldProjected, &PointLight)>()
        .iter(app.world())
        .find_map(|(projected, light)| (projected.0 == id).then_some(light.shadow_maps_enabled))
        .expect("the campfire must have a point light");
    assert!(shadowed, "the campfire light must cast shadows");

    app.world_mut()
        .run_system_once(reconcile_projection)
        .expect("production reconciliation must run");
    let after_reconcile = app
        .world_mut()
        .query::<(&WorldProjected, &PointLight)>()
        .iter(app.world())
        .find_map(|(projected, light)| (projected.0 == id).then_some(light.shadow_maps_enabled))
        .expect("reconciliation must retain the campfire point light");
    // NOTE: this is a not-rewritten guard, not a re-insert guard. `reconcile_projection` only
    // re-inserts when the light KIND changes (project.rs:587), and a campfire's kind is static,
    // so the branch at :588-591 is unreachable from this fixture and the component read back is
    // the one spawned above. That is the same property the flicker precedent guards.
    assert!(
        after_reconcile,
        "a later reconciliation must leave campfire shadow casting alone"
    );
}

#[test]
fn snapshot_rebuild_reaches_reconcile_even_when_changes_are_empty() {
    let mut app = headless_app(snapshot(vec![Tile::Empty, Tile::Empty], Vec::new()));
    app.update();
    apply_snapshot(
        &mut app,
        snapshot(vec![Tile::Solid(Material::Ice), Tile::Empty], Vec::new()),
    );
    assert!(
        app.world()
            .resource::<MirrorResource>()
            .0
            .changes()
            .tiles
            .is_empty()
    );
    app.update();

    let terrain = app
        .world_mut()
        .query::<&TerrainTile>()
        .iter(app.world())
        .count();
    assert_eq!(terrain, 1, "a reset snapshot must fully rebuild terrain");
}

#[test]
fn terrain_ids_never_satisfy_a_simulation_id_lookup() {
    let dwarf_zero = Entity {
        id: 0,
        kind: EntityKind::Dwarf,
        pos: [1, 0, 0],
        state: JobState::Idle,
        light: None,
        identity: None,
        profession: None,
        job: None,
        carrying: None,
        hungry: None,
        miserable: None,
        idle: None,
    };
    let dwarf_one = Entity {
        id: 1,
        kind: EntityKind::Dwarf,
        pos: [0, 0, 0],
        state: JobState::Idle,
        light: None,
        identity: None,
        profession: None,
        job: None,
        carrying: None,
        hungry: None,
        miserable: None,
        idle: None,
    };
    let mut app = headless_app(snapshot(
        vec![Tile::Solid(Material::Ice), Tile::Empty],
        vec![dwarf_zero, dwarf_one],
    ));

    app.update();
    let dynamic = app
        .world_mut()
        .query::<(BevyEntity, &WorldProjected, Option<&TerrainTile>)>()
        .iter(app.world())
        .find_map(|(entity, marker, terrain)| {
            (marker.0 == 0 && terrain.is_none()).then_some(entity)
        })
        .expect("first reconciliation must create dwarf 0");
    app.world_mut().entity_mut(dynamic).despawn();
    // A second real reconciliation must not use terrain 0 as the lookup result for
    // dwarf 0. This recreates the second-frame collision without relying on query order.
    app.update();

    let mut terrain_at_origin = 0;
    let mut dwarf_at_position = 0;
    let mut second_dwarf_at_position = 0;
    let mut query = app
        .world_mut()
        .query::<(&WorldProjected, Option<&TerrainTile>, &Transform)>();
    for (marker, terrain, transform) in query.iter(app.world()) {
        if terrain.is_some() && transform.translation == world_to_render([0, 0, 0]) {
            terrain_at_origin += 1;
        }
        // Dwarves sit on the cell floor; the literal drop keeps this independent of the code.
        if terrain.is_none()
            && marker.0 == 0
            && transform.translation == world_to_render([1, 0, 0]) - bevy::prelude::Vec3::Y * 0.5
        {
            dwarf_at_position += 1;
        }
        if terrain.is_none()
            && marker.0 == 1
            && transform.translation == world_to_render([0, 0, 0]) - bevy::prelude::Vec3::Y * 0.5
        {
            second_dwarf_at_position += 1;
        }
    }
    assert_eq!(
        terrain_at_origin, 1,
        "the origin terrain cube must stay at the origin"
    );
    assert_eq!(
        dwarf_at_position, 1,
        "dwarf 0 needs its own projected entity"
    );
    assert_eq!(
        second_dwarf_at_position, 1,
        "dwarf 1 must remain keyed by its own simulation id"
    );
}

#[test]
fn dirty_delta_reprojects_only_the_dirty_terrain_cube() {
    let mut app = headless_app(snapshot(
        vec![Tile::Solid(Material::Ice), Tile::Solid(Material::Ice)],
        Vec::new(),
    ));
    app.update();
    let before = projected_scene(&mut app);
    let unchanged = before
        .iter()
        .find(|(_, terrain, _)| *terrain == Some([1, 0, 0]))
        .copied()
        .expect("the unaffected terrain cube must be projected first");

    apply_delta(
        &mut app,
        delta(
            vec![TileChange {
                pos: [0, 0, 0],
                tile: Tile::Empty,
            }],
            Vec::new(),
        ),
    );
    assert_eq!(
        app.world().resource::<MirrorResource>().0.changes().tiles,
        vec![[0, 0, 0]]
    );
    app.update();

    assert_eq!(projected_scene(&mut app), vec![unchanged]);
}

#[test]
fn dirty_delta_reprojects_newly_exposed_neighbours() {
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 5, y: 5, z: 5 },
        vec![Tile::Solid(Material::Ice); 125],
        Vec::new(),
    ));
    app.update();
    assert!(
        !projected_scene(&mut app)
            .iter()
            .any(|(_, terrain, _)| *terrain == Some([2, 2, 1])),
        "the interior neighbour is initially hidden"
    );

    apply_delta(
        &mut app,
        delta(
            vec![TileChange {
                pos: [2, 2, 2],
                tile: Tile::Empty,
            }],
            Vec::new(),
        ),
    );
    app.update();

    let terrain = projected_scene(&mut app)
        .into_iter()
        .filter_map(|(_, terrain, _)| terrain)
        .collect::<Vec<_>>();
    assert!(terrain.contains(&[2, 2, 1]));
    assert_eq!(
        terrain,
        gui::project::terrain_positions(&app.world().resource::<MirrorResource>().0)
    );
    let newly_exposed = app
        .world_mut()
        .query::<(
            &TerrainTile,
            Option<&Mesh3d>,
            Option<&MeshMaterial3d<StandardMaterial>>,
        )>()
        .iter(app.world())
        .find(|(tile, _, _)| tile.0 == [2, 2, 1])
        .expect("the newly exposed neighbour must be projected");
    assert!(
        newly_exposed.1.is_some() && newly_exposed.2.is_some(),
        "a terrain cube exposed by a delta must carry its render mesh and material"
    );
}

#[test]
fn out_of_bounds_dirty_tiles_leave_the_projection_equal_to_a_full_repaint() {
    let mut app = headless_app(snapshot(
        vec![Tile::Solid(Material::Ice), Tile::Empty],
        Vec::new(),
    ));
    app.update();
    apply_delta(
        &mut app,
        delta(
            vec![TileChange {
                pos: [2, 0, 0],
                tile: Tile::Solid(Material::Ice),
            }],
            Vec::new(),
        ),
    );
    assert!(
        app.world()
            .resource::<MirrorResource>()
            .0
            .changes()
            .tiles
            .is_empty()
    );
    app.update();

    let full_repaint = gui::project::terrain_positions(&app.world().resource::<MirrorResource>().0);
    let projected_terrain = projected_scene(&mut app)
        .into_iter()
        .filter_map(|(_, terrain, _)| terrain)
        .collect::<Vec<_>>();
    assert_eq!(projected_terrain, full_repaint);
}

#[test]
fn despawning_world_projection_then_reconciling_recreates_the_same_scene() {
    let dwarf = Entity {
        id: 11,
        kind: EntityKind::Dwarf,
        pos: [1, 0, 0],
        state: JobState::Idle,
        light: None,
        identity: None,
        profession: None,
        job: None,
        carrying: None,
        hungry: None,
        miserable: None,
        idle: None,
    };
    // AC11 says "marks included", so the snapshot must actually carry marks — reviewed
    // 2026-08-21, this test used an empty designation and zone list, so every assertion in it was
    // true of a scene with no marks in it at all.
    let mut world = snapshot(vec![Tile::Solid(Material::Ice), Tile::Empty], vec![dwarf]);
    world.designations = vec![Designation {
        pos: [0, 0, 0],
        kind: DesignationKind::Dig,
    }];
    world.zones = vec![Zone { pos: [1, 0, 0] }];
    let mut app = headless_app(world);
    app.update();
    let expected = projected_scene(&mut app);
    let expected_marks = projected_marks(&mut app);
    assert!(
        !expected_marks.is_empty(),
        "the rebuild invariant is only tested if there are marks to rebuild"
    );
    let projected = app
        .world_mut()
        .query::<(BevyEntity, &WorldProjected)>()
        .iter(app.world())
        .map(|(entity, _)| entity)
        .collect::<Vec<_>>();
    let marks = app
        .world_mut()
        .query_filtered::<BevyEntity, Or<(With<ProjectedDesignation>, With<ProjectedZone>)>>()
        .iter(app.world())
        .collect::<Vec<_>>();
    for entity in projected.into_iter().chain(marks) {
        app.world_mut().entity_mut(entity).despawn();
    }
    assert!(projected_scene(&mut app).is_empty());
    assert!(projected_marks(&mut app).is_empty());
    app.world_mut().resource_mut::<ProjectionWork>().snapshot = true;
    app.update();

    assert_eq!(projected_scene(&mut app), expected);
    assert_eq!(projected_marks(&mut app), expected_marks);
}

#[test]
fn world_and_client_local_markers_are_a_structural_partition() {
    let mut app = headless_app(snapshot(
        vec![Tile::Solid(Material::Ice), Tile::Empty],
        Vec::new(),
    ));
    app.world_mut().spawn(ClientLocal);
    app.update();

    let mut projected = app
        .world_mut()
        .query::<(&WorldProjected, Option<&ClientLocal>)>();
    assert!(
        projected
            .iter(app.world())
            .all(|(_, local)| local.is_none())
    );
    let mut local = app
        .world_mut()
        .query::<(&ClientLocal, Option<&WorldProjected>)>();
    assert!(
        local
            .iter(app.world())
            .all(|(_, projected)| projected.is_none())
    );

    // The COVERAGE half of the partition, which is the half that catches a NEW projected entity
    // type carrying neither marker. Reviewed 2026-08-21: this test still knew only
    // `WorldProjected`, and the disjointness test added alongside the marks skips any entity that
    // carries neither — so between them, an unmarked projected entity passed both. Marks are the
    // worked example: they are world-projected (AD-14, NFR5) and deliberately do NOT carry
    // `WorldProjected` (Decision D2), so they must be named here explicitly.
    let unclassified = app
        .world_mut()
        .query_filtered::<BevyEntity, (
            With<Transform>,
            Without<WorldProjected>,
            Without<ClientLocal>,
            Without<ProjectedDesignation>,
            Without<ProjectedZone>,
        )>()
        .iter(app.world())
        .count();
    assert_eq!(
        unclassified, 0,
        "every transformed entity must be world-projected or client-local; an entity carrying \
         neither marker is invisible to both halves of this partition"
    );
}

#[test]
fn a_camp_snapshot_lights_only_its_wire_declared_emitters_and_not_an_unlit_dwarf() {
    let entities = (0..4)
        .map(|id| Entity {
            id,
            kind: EntityKind::Torch,
            pos: [60 + id as i32, 64, 9],
            state: JobState::Idle,
            light: Some(protocol::LightKind::Torch),
            identity: None,
            profession: None,
            job: None,
            carrying: None,
            hungry: None,
            miserable: None,
            idle: None,
        })
        .chain(std::iter::once(Entity {
            id: 4,
            kind: EntityKind::Campfire,
            pos: [64, 64, 9],
            state: JobState::Idle,
            light: Some(protocol::LightKind::Campfire),
            identity: None,
            profession: None,
            job: None,
            carrying: None,
            hungry: None,
            miserable: None,
            idle: None,
        }))
        .chain(std::iter::once(Entity {
            id: 5,
            kind: EntityKind::Dwarf,
            pos: [64, 65, 9],
            state: JobState::Idle,
            light: None,
            identity: None,
            profession: None,
            job: None,
            carrying: None,
            hungry: None,
            miserable: None,
            idle: None,
        }))
        .collect();
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 2, y: 1, z: 10 },
        vec![Tile::Empty; 20],
        entities,
    ));

    app.update();

    let lights = app
        .world_mut()
        .query::<&PointLight>()
        .iter(app.world())
        .collect::<Vec<_>>();
    assert_eq!(
        lights.len(),
        5,
        "only wire-declared emitters receive lights"
    );
    assert!(lights.iter().all(|light| {
        let channels = light.color.to_srgba().to_u8_array_no_alpha();
        channels[0] > channels[2]
    }));
}

/// The test above keeps a dwarf the wire left unlit, so on its own the suite held no headless
/// picture of the camp as it NOW ships. Its name used to claim it was the recorded camp and assert
/// exactly five lights, while the live daemon emits ten — the stale-oracle shape AC7 forbids.
#[test]
fn the_camp_as_it_now_ships_lights_every_dwarf_as_well_as_every_emitter() {
    let entities = (0..4)
        .map(|id| Entity {
            id,
            kind: EntityKind::Torch,
            pos: [60 + id as i32, 64, 9],
            state: JobState::Idle,
            light: Some(protocol::LightKind::Torch),
            identity: None,
            profession: None,
            job: None,
            carrying: None,
            hungry: None,
            miserable: None,
            idle: None,
        })
        .chain(std::iter::once(Entity {
            id: 4,
            kind: EntityKind::Campfire,
            pos: [64, 64, 9],
            state: JobState::Idle,
            light: Some(protocol::LightKind::Campfire),
            identity: None,
            profession: None,
            job: None,
            carrying: None,
            hungry: None,
            miserable: None,
            idle: None,
        }))
        .chain((5..10).map(|id| lantern_dwarf(id, [60 + id as i32 - 5, 65, 9])))
        .collect();
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 2, y: 1, z: 10 },
        vec![Tile::Empty; 20],
        entities,
    ));

    app.update();

    let lantern = gui::appearance::light_properties(protocol::LightKind::Lantern);
    let lights = app
        .world_mut()
        .query::<&PointLight>()
        .iter(app.world())
        .collect::<Vec<_>>();
    assert_eq!(
        lights.len(),
        10,
        "five static emitters and five dwarf lanterns"
    );
    assert_eq!(
        lights
            .iter()
            .filter(|light| light.range == lantern.range)
            .count(),
        5,
        "every dwarf in the shipped camp carries a lantern"
    );
}

#[test]
fn snapshot_item_receives_a_render_mesh() {
    let mut snapshot = snapshot(vec![Tile::Empty, Tile::Empty], Vec::new());
    snapshot.items = vec![Item {
        id: 42,
        pos: [1, 0, 0],
        kind: protocol::ItemKind::Stone,
        count: 1,
    }];
    let mut app = headless_app(snapshot);

    app.update();

    let item = app
        .world_mut()
        .query::<(&WorldProjected, &ProjectedItem, Option<&Mesh3d>)>()
        .iter(app.world())
        .find(|(projected, _, _)| projected.0 == 42)
        .expect("the snapshot item must be projected");
    assert_eq!(item.1.0, 42);
    assert!(item.2.is_some(), "a projected item must carry a mesh");
}

/// The live half of the same invariant, through the real wiring: reconcile spawns the item and
/// `blend_entities` then writes its translation every frame. Both must place it as rubble resting
/// on the tile floor. A bare `world_to_render` in either one lifts it back to the tile centre, and
/// a missing scale restores the terrain-sized block that made a dug tile read as untouched rock.
///
/// Literals are hand-written rather than read from the appearance table, so this cannot pass by
/// agreeing with whatever the table happens to say.
#[test]
fn a_projected_item_is_rubble_resting_on_the_tile_floor() {
    let mut snapshot = snapshot(vec![Tile::Empty, Tile::Empty], Vec::new());
    snapshot.items = vec![Item {
        id: 42,
        pos: [1, 0, 0],
        kind: protocol::ItemKind::Stone,
        count: 1,
    }];
    let mut app = headless_app(snapshot);

    // Twice: the first update spawns, the second lets the blend write over what the spawn set.
    app.update();
    app.update();

    let transform = *app
        .world_mut()
        .query::<(&ProjectedItem, &Transform)>()
        .iter(app.world())
        .find(|(item, _)| item.0 == 42)
        .expect("the snapshot item must be projected")
        .1;
    assert!(
        (transform.scale.x - 0.4).abs() < 1e-6,
        "a stone item must be rubble, not a terrain-sized block: {}",
        transform.scale.x
    );
    assert!(
        (transform.translation.y - (world_to_render([1, 0, 0]).y - 0.3)).abs() < 1e-6,
        "a stone item must rest on the tile floor, not float at its centre: {}",
        transform.translation.y
    );
}

#[test]
fn capped_stone_keeps_its_bare_cube_beneath_a_snow_cap() {
    // A 56-wide world so the tested tile sits at [27, 27, 0], outside the 26-tile world-edge
    // dissolve. On a small toy every tile is boundary and every colour is correctly sky.
    const SPAN: usize = 56;
    let dims = Dims {
        x: SPAN as u32,
        y: SPAN as u32,
        z: 2,
    };
    let mut tiles = vec![Tile::Empty; SPAN * SPAN * 2];
    tiles[27 + 27 * SPAN] = Tile::Solid(Material::Stone);
    let mut app = headless_app(snapshot_with_dims(dims, tiles, Vec::new()));

    app.update();

    let handles = app
        .world_mut()
        .query::<&MeshMaterial3d<StandardMaterial>>()
        .iter(app.world())
        .map(|material| material.0.clone())
        .collect::<Vec<_>>();
    let materials = app.world().resource::<Assets<StandardMaterial>>();
    let mut colors = handles
        .iter()
        .map(|handle| {
            materials
                .get(handle)
                .expect("projected materials must be loaded")
                .base_color
                .to_srgba()
                .to_u8_array_no_alpha()
        })
        .collect::<Vec<_>>();
    colors.sort_unstable();

    assert_eq!(colors, vec![[60, 70, 92], [146, 158, 184]]);
    let caps = app
        .world_mut()
        .query::<(&SnowCap, Option<&ClientLocal>)>()
        .iter(app.world())
        .map(|(cap, local)| {
            assert!(
                local.is_some(),
                "snow caps belong to the client-local partition"
            );
            cap.0
        })
        .collect::<Vec<_>>();
    assert_eq!(
        caps,
        vec![[27, 27, 0]],
        "the capped tile needs one snow slab"
    );
}

#[test]
fn atmosphere_entities_are_client_local_and_never_world_projected() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<bevy::image::Image>>()
        .add_systems(bevy::app::Startup, setup_atmosphere);
    app.update();

    let mut atmosphere =
        app.world_mut()
            .query::<(&Atmosphere, Option<&ClientLocal>, Option<&WorldProjected>)>();
    let entities = atmosphere.iter(app.world()).collect::<Vec<_>>();
    // Stars + the aurora curtain + the moon and sun + snowflakes. Pinned exactly: a count threshold would
    // tolerate the marker being dropped from a whole class of atmosphere entity.
    assert_eq!(
        entities.len(),
        STAR_COUNT + 3 + SNOWFLAKE_COUNT,
        "the atmosphere spawn count is pinned"
    );
    assert!(
        entities
            .iter()
            .all(|(_, local, projected)| local.is_some() && projected.is_none())
    );
}

#[test]
fn empty_tile_delta_leaves_deterministic_client_local_chips_and_snapshot_clears_them() {
    // The dug tile has a floor under it: debris only lies on something (#168).
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 1, y: 1, z: 2 },
        vec![Tile::Solid(Material::Ice), Tile::Solid(Material::Ice)],
        Vec::new(),
    ));
    app.update();
    apply_delta(
        &mut app,
        delta(
            vec![TileChange {
                pos: [0, 0, 1],
                tile: Tile::Empty,
            }],
            Vec::new(),
        ),
    );
    app.update();
    let mut chips = app.world_mut().query::<(
        &gui::project::DigChip,
        Option<&ClientLocal>,
        Option<&WorldProjected>,
    )>();
    assert_eq!(
        chips.iter(app.world()).count(),
        gui::project::CHIPS_PER_TILE
    );
    assert!(
        chips
            .iter(app.world())
            .all(|(_, local, world)| local.is_some() && world.is_none())
    );

    apply_snapshot(
        &mut app,
        snapshot_with_dims(
            Dims { x: 1, y: 1, z: 2 },
            vec![Tile::Solid(Material::Ice), Tile::Empty],
            Vec::new(),
        ),
    );
    app.update();
    assert_eq!(chips.iter(app.world()).count(), 0);
}

/// Wolf, at the second live viewing: "digging .. I don't think anything changed". The dig ran
/// correctly; the presentation erased it. Every tile of the named site exposes soil, and the cap
/// rule drew fresh snow on it BRIGHTER than the snow that was dug away, so a finished excavation
/// read as untouched ground one voxel lower.
#[test]
fn a_dug_tile_leaves_bare_ground_not_fresh_snow() {
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 1, y: 1, z: 3 },
        vec![
            Tile::Solid(Material::Soil),
            Tile::Solid(Material::Snow),
            Tile::Empty,
        ],
        Vec::new(),
    ));
    app.update();
    let capped_before = app
        .world_mut()
        .query::<&SnowCap>()
        .iter(app.world())
        .filter(|cap| cap.0 == [0, 0, 0])
        .count();
    assert_eq!(
        capped_before, 0,
        "buried soil is not exposed and must never be capped"
    );

    // Dig the snow at z=1, exposing the soil beneath it to the sky.
    apply_delta(
        &mut app,
        delta(
            vec![TileChange {
                pos: [0, 0, 1],
                tile: Tile::Empty,
            }],
            vec![],
        ),
    );
    app.update();

    assert_eq!(
        app.world_mut()
            .query::<&SnowCap>()
            .iter(app.world())
            .filter(|cap| cap.0 == [0, 0, 0])
            .count(),
        0,
        "a dug tile must leave bare ground: capping the floor with snow brighter than the tile \
         that was removed makes the excavation invisible"
    );
}

#[test]
fn snow_still_caps_the_natural_surface() {
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 1, y: 1, z: 2 },
        vec![Tile::Solid(Material::Snow), Tile::Empty],
        Vec::new(),
    ));
    app.update();
    assert_eq!(
        app.world_mut()
            .query::<&SnowCap>()
            .iter(app.world())
            .count(),
        1,
        "excluding soil must not stop snow terrain being capped"
    );
}

#[test]
fn named_dig_site_stays_inside_the_boot_camera_frame() {
    // Re-picked at the live viewing (Wolf, 2026-08-18). The original [58,68,9]-[64,69,9]
    // straddled a slope, and slope tiles are `Tile::Ramp`, which is not diggable -- four of them
    // stood as a contiguous wall through the middle of the excavation. This site is the ONLY
    // 2x4 rect near the camp that is all-solid, sky-exposed, unoccluded from the boot camera and
    // in frame; 19 tiles in the whole neighbourhood meet all four constraints.
    let rig = gui::camera::CameraRig::new([64, 64, 9]);
    let mut projected = Vec::new();
    for x in 55..=56 {
        for y in 62..=65 {
            let point = rig
                .project_world_point([x, y, 9])
                .expect("dig site must be in front of the camera");
            assert!(
                (0.0..=1.0).contains(&point.x) && (0.0..=1.0).contains(&point.y),
                "[{x},{y},9] projects outside the boot frame at {point:?}"
            );
            projected.push(point);
        }
    }
    let min_x = projected.iter().map(|p| p.x).fold(f32::MAX, f32::min);
    let max_x = projected.iter().map(|p| p.x).fold(f32::MIN, f32::max);
    let min_y = projected.iter().map(|p| p.y).fold(f32::MAX, f32::min);
    let max_y = projected.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    println!("dig site projects to u {min_x:.3}-{max_x:.3} v {min_y:.3}-{max_y:.3}");
}

/// AC16 asks for the instrument to be driven by a hand-built sequence of MIRROR STATES. Driving
/// `LanternStats` with region literals leaves the production extraction — the dwarf/lantern filter,
/// the `light.range` read and the terrain sweep that turns a mirror plus transforms into a lit
/// region — with no caller outside a run that needs a window, so deleting that whole block left the
/// suite green. These two tests drive `accumulate_motion` itself.
fn lantern_capture_app(dwarf_at: [i32; 3]) -> App {
    // The world must be WIDER than twice the lantern's 16-unit range (`world_to_render` is 1:1),
    // or every terrain tile sits inside the pool from every dwarf position and the lit region
    // cannot change no matter how far the dwarf walks. The first draft of this test used a 3x3x3
    // world and failed for exactly that reason — the instrument was right and the test was wrong.
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 40, y: 1, z: 1 },
        vec![Tile::Solid(Material::Stone); 40],
        vec![lantern_dwarf(0, dwarf_at)],
    ));
    app.insert_resource(CaptureState::new(
        PathBuf::from("/dev/null"),
        u32::MAX,
        false,
    ));
    app.add_systems(bevy::app::Update, accumulate_motion.after(ProjectionSet));
    app
}

#[test]
fn accumulate_motion_derives_a_moving_lit_region_from_mirror_states() {
    let mut app = lantern_capture_app([0, 0, 0]);
    app.update();
    apply_delta(
        &mut app,
        delta(Vec::new(), vec![lantern_dwarf(0, [17, 0, 0])]),
    );
    // The blend must be driven before the observation. `accumulate_motion` samples on a delivered
    // POSITION change, which lands at factor ~0 with the light still rendered at the old tile, so
    // without this the pool has not moved yet when the instrument looks at it.
    app.world_mut()
        .resource_mut::<gui::blend::TickClock>()
        .advance(1.0);
    app.update();

    let capture = app.world().resource::<CaptureState>();
    assert!(
        capture.lantern_lit_tiles() > 0,
        "the production sweep must light terrain inside the lantern's range"
    );
    assert!(
        capture.lantern_moved(),
        "a dwarf that changed tiles must move its own lit region"
    );
    assert_eq!(
        capture.lantern_positions(),
        &BTreeSet::from([[0, 0, 0], [17, 0, 0]]),
        "both delivered dwarf positions must be observed"
    );
}

#[test]
fn accumulate_motion_reports_no_movement_for_a_dwarf_that_never_moves() {
    let mut app = lantern_capture_app([0, 0, 0]);
    app.update();
    apply_delta(
        &mut app,
        delta(Vec::new(), vec![lantern_dwarf(0, [0, 0, 0])]),
    );
    app.update();

    let capture = app.world().resource::<CaptureState>();
    assert!(
        capture.lantern_lit_tiles() > 0,
        "a still dwarf still lights the terrain it stands on"
    );
    assert!(
        !capture.lantern_moved(),
        "a world whose dwarf never moves must not report a moved lit region"
    );
}

// ===========================================================================================
// M2-1 — the live `App` that `run()` builds, made reachable from the suite.
//
// THE DEFECT THIS CLOSES, in one line: while `run()`'s registration tuples lived inline, no test
// could reach them, so deleting a system left the whole suite green. It was filed `[feature/MED]`
// and DEFERRED at story 5.4's review — and then produced the TOP-SEVERITY finding in the next
// four consecutive stories. 6.1 lost both projection systems with 54/54 green; 6.1's review found
// three production drive lines each of which killed wow beat 2 with 57/57 green; 6.2's
// `accumulate_motion` had zero test callers and had never executed anywhere; 7.1's whole on-screen
// readout and its `--z` pin were each deletable; 7.2's `--distance` parsed, validated and never
// reached the camera rig, with its only test NAMED for reaching the camera setup. Five of eight
// stories. The Milestone 2 retrospective ruled it closed at the root (Wolf, 2026-08-23).
//
// These tests drive `client_systems` — the SAME function `run()` calls — so a system dropped from
// either tuple fails here rather than shipping. Every assertion is an OBSERVABLE EFFECT, never
// "is it registered": a registration assertion would be the vacuity this project keeps re-finding.
// ===========================================================================================

/// Mirrors `run()`'s app as closely as `MinimalPlugins` allows. The resources supplied by hand are
/// exactly the ones `DefaultPlugins` and `FpsOverlayPlugin` provide in production; nothing else is
/// added, so the systems under test see the world they really run in.
fn live_app(
    snapshot: Snapshot,
) -> (
    App,
    std::sync::mpsc::SyncSender<anyhow::Result<WireMessage>>,
) {
    let (sender, receiver) = std::sync::mpsc::sync_channel(8);
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        // The aurora curtain samples a procedurally built gradient image.
        .init_resource::<Assets<bevy::image::Image>>()
        // `FpsOverlayPlugin` inserts this in production; `toggle_overlay` needs it to exist.
        .init_resource::<FpsOverlayConfig>()
        .insert_resource(MirrorResource(Mirror::from_snapshot(snapshot).unwrap()))
        .insert_resource(ProjectionWork {
            snapshot: true,
            dirty_tiles: Default::default(),
            ..Default::default()
        })
        .insert_resource(IngestReceiver::new(receiver));
    client_systems(&mut app);
    projection_systems(&mut app);
    (app, sender)
}

fn one_tile_snapshot() -> Snapshot {
    snapshot(vec![Tile::Solid(Material::Stone), Tile::Empty], vec![])
}

const PICK_VIEWPORT: UVec2 = UVec2::new(1920, 1080);

fn install_pick_camera(app: &mut App, rig: CameraRig, cursor: Vec2) {
    install_pick_camera_at(app, rig, cursor, PICK_VIEWPORT);
}

/// The same rig, at a viewport the caller chooses.
///
/// Every picking test used `PICK_VIEWPORT` alone — 1920x1080, the ONE aspect at which a pick
/// hardcoded to `BOOT_ASPECT_RATIO` agrees with the camera that is actually drawing. The window
/// is `resizable: true` and never locked, so that agreement is an accident of the fixture.
fn install_pick_camera_at(app: &mut App, rig: CameraRig, cursor: Vec2, viewport: UVec2) {
    // Run Startup first: `live_app` deliberately drives the same registration point as `run()`.
    app.update();

    let camera_entity = app
        .world_mut()
        .query_filtered::<BevyEntity, With<CameraRig>>()
        .single(app.world())
        .expect("live startup must spawn exactly one camera rig");
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: viewport,
        scale_factor: 1.0,
    });
    let mut projection = bevy::prelude::PerspectiveProjection {
        fov: gui::camera::BOOT_VERTICAL_FOV,
        ..Default::default()
    };
    projection.update(viewport.x as f32, viewport.y as f32);
    camera.computed.clip_from_view = projection.get_clip_from_view();
    let transform = rig.transform();
    app.world_mut().entity_mut(camera_entity).insert((
        camera,
        transform,
        GlobalTransform::from(transform),
        rig,
    ));

    let mut window = Window {
        resolution: WindowResolution::new(viewport.x, viewport.y),
        ..Default::default()
    };
    window.set_cursor_position(Some(cursor));
    app.world_mut().spawn((window, PrimaryWindow));
}

#[test]
fn a_cursor_at_a_visible_tiles_independent_projection_picks_that_tile() {
    let target = [1, 1, 0];
    let rig = CameraRig::new(target);
    let normalized = rig
        .project_world_point(target)
        .expect("the tile under the camera focus must project into the viewport");
    let mut app = live_app(snapshot_with_dims(
        Dims { x: 3, y: 3, z: 1 },
        vec![
            Tile::Empty,
            Tile::Empty,
            Tile::Empty,
            Tile::Empty,
            Tile::Solid(Material::Stone),
            Tile::Empty,
            Tile::Empty,
            Tile::Empty,
            Tile::Empty,
        ],
        vec![],
    ))
    .0;
    install_pick_camera(&mut app, rig, normalized * PICK_VIEWPORT.as_vec2());

    app.update();

    assert_eq!(
        app.world().resource::<PickedTile>().tile(),
        Some([1, 1, 0]),
        "the live client schedule must pick the visible tile under its projected cursor"
    );
}

#[test]
fn the_live_pick_spawns_a_client_local_highlight_and_despawns_it_without_a_pick() {
    let target = [1, 1, 0];
    let rig = CameraRig::new(target);
    let cursor = rig
        .project_world_point(target)
        .expect("the visible target must have a forward projection")
        * PICK_VIEWPORT.as_vec2();
    let mut app = live_app(snapshot_with_dims(
        Dims { x: 3, y: 3, z: 1 },
        vec![
            Tile::Empty,
            Tile::Empty,
            Tile::Empty,
            Tile::Empty,
            Tile::Solid(Material::Stone),
            Tile::Empty,
            Tile::Empty,
            Tile::Empty,
            Tile::Empty,
        ],
        vec![],
    ))
    .0;
    install_pick_camera(&mut app, rig, cursor);

    app.update();

    let highlights = app
        .world_mut()
        .query::<(&HoverHighlight, &ClientLocal, Option<&WorldProjected>)>()
        .iter(app.world())
        .collect::<Vec<_>>();
    assert_eq!(highlights.len(), 1, "a picked tile must gain one highlight");
    assert_eq!(highlights[0].0.0, [1, 1, 0]);
    assert!(
        highlights[0].2.is_none(),
        "a hover highlight is never simulation-projected"
    );

    app.world_mut()
        .query_filtered::<&mut Window, With<PrimaryWindow>>()
        .single_mut(app.world_mut())
        .expect("the pick harness owns one primary window")
        .set_cursor_position(None);
    app.update();

    assert_eq!(
        app.world_mut()
            .query::<&HoverHighlight>()
            .iter(app.world())
            .count(),
        0,
        "removing the cursor must remove the stale hover highlight"
    );
}

#[test]
fn a_vertical_hit_face_places_the_hover_slab_outside_the_cell_side() {
    let mut app = headless_app(one_tile_snapshot());
    app.update();
    let tile = [3, 4, 5];
    app.insert_resource(PickedTile(Some(PickedCell {
        tile,
        face: Face::East,
    })));
    app.world_mut()
        .run_system_once(sync_hover_highlight)
        .unwrap();
    app.world_mut().flush();

    let transform = *app
        .world_mut()
        .query::<(&HoverHighlight, &Transform)>()
        .single(app.world())
        .unwrap()
        .1;
    assert_eq!(
        transform.translation,
        world_to_render(tile) + bevy::prelude::Vec3::X * 0.55,
        "a side hit must hoist the thin mesh beyond that side, not onto the old top face"
    );
    // The offset alone is not the feature. `mark_mesh` is a THIN SLAB whose flat face is normal
    // to its local Y; hoisted beside a wall without being turned, it is a horizontal wafer seen
    // edge-on, which is invisible from exactly the viewpoint AC13 is about. This assertion reads
    // the rotation, which nothing did — deleting `with_rotation` from both call sites left the
    // whole suite green.
    let turned = transform.rotation * bevy::prelude::Vec3::Y;
    let normal = Face::East.normal();
    assert!(
        turned.distance(normal) < 1e-5,
        "the slab's thin axis must be turned onto the face normal {normal:?}, but it points \
         {turned:?} — the slab is lying flat against a vertical wall"
    );
}

fn picked_at(snapshot: Snapshot, rig: CameraRig, level: i32, cursor: Vec2) -> Option<[i32; 3]> {
    let mut app = live_app(snapshot).0;
    install_pick_camera(&mut app, rig, cursor);
    app.world_mut().resource_mut::<SliceLevel>().set(level);
    app.update();
    let picked = app.world().resource::<PickedTile>().tile();
    if picked.is_none() {
        assert_eq!(
            app.world_mut()
                .query::<&HoverHighlight>()
                .iter(app.world())
                .count(),
            0,
            "a no-pick frame must not leave a stale hover highlight"
        );
    }
    picked
}

fn solid_column_snapshot() -> Snapshot {
    let dims = Dims { x: 9, y: 9, z: 4 };
    let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    for z in 0..dims.z as usize {
        tiles[4 + 4 * dims.x as usize + z * dims.x as usize * dims.y as usize] =
            Tile::Solid(Material::Stone);
    }
    snapshot_with_dims(dims, tiles, vec![])
}

#[test]
fn camera_picking_covers_orbits_zoom_limits_and_sliced_levels() {
    let yaws = [-2.1, 0.0, 1.2];
    let distances = [4.0, 30.0, 500.0];
    let levels = [0, 1, 3];
    // AC3 says "any pitch", and these are the only pitches there are: `orbit()` clamps to
    // MIN_PITCH 0.15 ..= MAX_PITCH (FRAC_PI_2 - 0.15). The matrix used to run at -0.55, which
    // puts the camera BELOW the world looking up — a pose the rig cannot hold, so the clause
    // had zero coverage inside the reachable range. Both clamp ends and the boot pitch now run.
    let pitches = [0.15, 0.45, std::f32::consts::FRAC_PI_2 - 0.15];
    for yaw in yaws {
        for pitch in pitches {
            for distance in distances {
                for level in levels {
                    let target = [4, 4, level];
                    let rig = CameraRig {
                        focus: Vec3::new(target[0] as f32, target[1] as f32, target[2] as f32),
                        yaw,
                        pitch,
                        distance,
                        focus_max: Vec3::new(127.0, 127.0, 31.0),
                    };
                    let cursor = rig.project_world_point(target).expect(
                        "every test target must project through the independent camera rig",
                    ) * PICK_VIEWPORT.as_vec2();
                    assert_eq!(
                        picked_at(solid_column_snapshot(), rig, level, cursor),
                        Some(target),
                        "yaw={yaw}, pitch={pitch}, distance={distance}, slice={level} must pick \
                         literal target {target:?}"
                    );
                }
            }
        }
    }
}

/// AC4's occlusion clause: two slice-visible tiles on one ray, and the NEARER must win.
///
/// Every other picking scene is one isolated tile or one solid column, where "stop at the first
/// visible hit" cannot be told apart from "return any visible hit". The control half is what
/// makes this a test of ordering rather than of reachability: with the near tile removed, the
/// same camera and the same cursor must reach the far one.
#[test]
fn the_nearer_of_two_tiles_on_one_ray_is_the_one_picked() {
    fn tower(near: bool) -> Snapshot {
        let dims = Dims { x: 9, y: 9, z: 4 };
        let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
        let index = |[x, y, z]: [i32; 3]| {
            (x as u32 + y as u32 * dims.x + z as u32 * dims.x * dims.y) as usize
        };
        tiles[index([4, 4, 0])] = Tile::Solid(Material::Stone);
        if near {
            tiles[index([4, 4, 3])] = Tile::Solid(Material::Stone);
        }
        snapshot_with_dims(dims, tiles, vec![])
    }

    // Near-vertical, so one ray passes through both tiles' cells.
    let rig = CameraRig {
        focus: Vec3::new(4.0, 4.0, 3.0),
        yaw: 0.7,
        pitch: std::f32::consts::FRAC_PI_2 - 0.15,
        distance: 30.0,
        focus_max: Vec3::new(127.0, 127.0, 31.0),
    };
    let cursor = rig
        .project_world_point([4, 4, 3])
        .expect("the upper tile must project into the viewport")
        * PICK_VIEWPORT.as_vec2();

    assert_eq!(
        picked_at(tower(true), rig, 3, cursor),
        Some([4, 4, 3]),
        "the nearer of two tiles on one ray must occlude the farther one"
    );
    assert_eq!(
        picked_at(tower(false), rig, 3, cursor),
        Some([4, 4, 0]),
        "control: the same ray must REACH the far tile, so the answer above is ordering and \
         not reachability"
    );
}

#[test]
fn picking_nothing_leaves_no_hover_for_sky_hidden_tiles_and_outside_the_window() {
    let rig = CameraRig::new([1, 1, 0]);
    let sky = picked_at(
        snapshot_with_dims(
            Dims { x: 3, y: 3, z: 1 },
            vec![
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Solid(Material::Stone),
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
            ],
            vec![],
        ),
        rig,
        0,
        Vec2::ZERO,
    );
    assert_eq!(sky, None, "the top-left sky contains no terrain tile");

    let hidden_target = [1, 1, 1];
    let hidden_rig = CameraRig::new(hidden_target);
    let hidden_cursor = hidden_rig
        .project_world_point(hidden_target)
        .expect("the hidden tile would be in the camera frustum")
        * PICK_VIEWPORT.as_vec2();
    let hidden = picked_at(
        snapshot_with_dims(
            Dims { x: 3, y: 3, z: 2 },
            vec![
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Solid(Material::Stone),
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
                Tile::Empty,
            ],
            vec![],
        ),
        hidden_rig,
        0,
        hidden_cursor,
    );
    assert_eq!(hidden, None, "the slice must reject a tile above its cut");

    let outside = picked_at(solid_column_snapshot(), rig, 0, Vec2::new(-1.0, -1.0));
    assert_eq!(
        outside, None,
        "a cursor outside the viewport must not pick a default tile"
    );
}

#[test]
fn the_scripted_capture_cursor_reaches_the_live_pick_system() {
    let target = [1, 1, 0];
    let rig = CameraRig::new(target);
    let cursor = rig
        .project_world_point(target)
        .expect("the target must have an independent forward projection")
        * PICK_VIEWPORT.as_vec2();
    let mut app = live_app(snapshot_with_dims(
        Dims { x: 3, y: 3, z: 1 },
        vec![
            Tile::Empty,
            Tile::Empty,
            Tile::Empty,
            Tile::Empty,
            Tile::Solid(Material::Stone),
            Tile::Empty,
            Tile::Empty,
            Tile::Empty,
            Tile::Empty,
        ],
        vec![],
    ))
    .0;
    install_pick_camera(&mut app, rig, Vec2::ZERO);
    app.world_mut()
        .query_filtered::<&mut Window, With<PrimaryWindow>>()
        .single_mut(app.world_mut())
        .expect("the pick harness owns one primary window")
        .set_cursor_position(None);
    app.insert_resource(ScriptedCursor(cursor));

    app.update();

    assert_eq!(
        app.world().resource::<PickedTile>().tile(),
        Some([1, 1, 0]),
        "the parsed capture cursor must be written before the shared pick system runs"
    );
}

#[test]
fn mouse_drag_uses_the_anchor_level_and_clears_its_anchor_on_release() {
    let anchor = [1, 1, 1];
    let release = [2, 1, 0];
    let rig = CameraRig::new(anchor);
    let anchor_cursor = rig
        .project_world_point(anchor)
        .expect("the literal anchor must project")
        * PICK_VIEWPORT.as_vec2();
    let release_cursor = rig
        .project_world_point(release)
        .expect("the literal release tile must project")
        * PICK_VIEWPORT.as_vec2();
    let dims = Dims { x: 3, y: 3, z: 2 };
    let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let index =
        |[x, y, z]: [i32; 3]| (x + y * dims.x as i32 + z * dims.x as i32 * dims.y as i32) as usize;
    tiles[index(anchor)] = Tile::Solid(Material::Stone);
    tiles[index(release)] = Tile::Solid(Material::Stone);
    let mut app = live_app(snapshot_with_dims(dims, tiles, vec![])).0;
    install_pick_camera(&mut app, rig, anchor_cursor);
    app.update();

    press_once(&mut app, KeyCode::Digit1);
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.update();
    assert_eq!(
        app.world().resource::<DragAnchor>().0.map(|cell| cell.tile),
        Some(anchor)
    );
    // MinimalPlugins does not run InputPlugin's transition clearing between frames.
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .clear();

    app.world_mut()
        .query_filtered::<&mut Window, With<PrimaryWindow>>()
        .single_mut(app.world_mut())
        .unwrap()
        .set_cursor_position(Some(release_cursor));
    {
        let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        mouse.release(MouseButton::Left);
    }
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .clear();

    assert_eq!(app.world().resource::<DragAnchor>().0, None);
    assert_eq!(
        app.world()
            .resource::<PendingCommands>()
            .commands()
            .iter()
            .cloned()
            .collect::<Vec<_>>(),
        vec![protocol::Command::Designate {
            kind: DesignationKind::Dig,
            rect: protocol::Rect {
                min: [1, 1, 1],
                max: [2, 1, 1]
            },
        }],
        "a cross-height drag is one inclusive rectangle on the literal anchor level"
    );
}

/// AC11: this is the complete client round trip below the world top: a real mouse drag enters
/// the shared input schedule, the daemon's designation delta comes back, and the mark projects
/// at the pinned underground level rather than on the surface.
#[test]
fn mouse_designation_on_a_sliced_underground_level_round_trips_to_a_projected_mark() {
    let anchor = [1, 1, 1];
    let rig = CameraRig::new(anchor);
    let cursor = rig
        .project_world_point(anchor)
        .expect("the underground anchor must project")
        * PICK_VIEWPORT.as_vec2();
    let dims = Dims { x: 3, y: 3, z: 3 };
    let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let index =
        |[x, y, z]: [i32; 3]| (x + y * dims.x as i32 + z * dims.x as i32 * dims.y as i32) as usize;
    tiles[index(anchor)] = Tile::Solid(Material::Stone);
    let (mut app, sender) = live_app(snapshot_with_dims(dims, tiles, vec![]));
    install_pick_camera(&mut app, rig, cursor);
    app.world_mut().resource_mut::<SliceLevel>().set(anchor[2]);
    app.update();

    press_once(&mut app, KeyCode::Digit1);
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .clear();
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .clear();

    assert_eq!(
        app.world()
            .resource::<PendingCommands>()
            .commands()
            .iter()
            .cloned()
            .collect::<Vec<_>>(),
        vec![protocol::Command::Designate {
            kind: DesignationKind::Dig,
            rect: protocol::Rect {
                min: anchor,
                max: anchor,
            },
        }],
        "the underground drag must send its literal picked level, not the world top"
    );
    sender
        .send(Ok(WireMessage::Delta(Box::new(Delta {
            msg_type: MessageType::Delta,
            tick: 1,
            tiles: Vec::new(),
            entities: Vec::new(),
            designations: vec![Designation {
                pos: anchor,
                kind: DesignationKind::Dig,
            }],
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            refusals: Vec::new(),
            goals: Vec::new(),
        }))))
        .unwrap();

    app.update();

    assert_eq!(
        app.world_mut()
            .query::<&ProjectedDesignation>()
            .iter(app.world())
            .map(|mark| mark.0)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([anchor]),
        "the returned designation must project on the pinned underground slice"
    );
}

#[test]
fn the_live_startup_scene_spawns_its_camera_lighting_and_atmosphere() {
    let (mut app, _sender) = live_app(one_tile_snapshot());
    app.update();

    assert_eq!(
        app.world_mut()
            .query::<&CameraRig>()
            .iter(app.world())
            .count(),
        1,
        "setup_camera did not spawn the rig — the whole view depends on it"
    );
    assert_eq!(
        app.world_mut()
            .query::<&DirectionalLight>()
            .iter(app.world())
            .count(),
        1,
        "setup_night_lighting did not spawn the directional fill"
    );
    assert_eq!(
        app.world_mut()
            .query::<&Snowflake>()
            .iter(app.world())
            .count(),
        SNOWFLAKE_COUNT,
        "setup_atmosphere did not spawn the snowfall"
    );
    assert_eq!(
        app.world_mut()
            .query::<&Atmosphere>()
            .iter(app.world())
            .count(),
        STAR_COUNT + SNOWFLAKE_COUNT + 3,
        "setup_atmosphere did not spawn the full sky — stars, snow, the aurora curtain, moon and sun"
    );
    // 11.3 sitting: a star on the 650 m shell threw a shadow that swept the valley as the key moved.
    assert_eq!(
        app.world_mut()
            .query_filtered::<(), (With<Atmosphere>, Without<NotShadowCaster>)>()
            .iter(app.world())
            .count(),
        0,
        "a sky object casts a shadow onto the world"
    );
}

/// Story 7.2's review found `--distance` parsed, validated, and then never reaching the rig, while
/// its only test was NAMED for reaching the camera setup and asserted `parse_args_from` alone.
/// This drives the resource the flag writes, through the startup system that must read it.
#[test]
fn the_capture_distance_resource_reaches_the_camera_rig() {
    let (mut app, _sender) = live_app(one_tile_snapshot());
    app.insert_resource(CaptureDistance(30.0));
    app.update();

    let rig = app
        .world_mut()
        .query::<&CameraRig>()
        .iter(app.world())
        .next()
        .copied()
        .expect("the rig exists");
    assert_eq!(
        rig.distance, 30.0,
        "--distance did not reach the rig; the working-zoom capture would frame the boot vista"
    );
}

/// AD-14/AD-15's partition is only honest if it is TOTAL. `classify_client_local` runs at
/// PostStartup precisely so it sees the finished startup scene, plugin entities included.
#[test]
fn the_classification_pass_leaves_no_entity_outside_the_partition() {
    let (mut app, _sender) = live_app(one_tile_snapshot());
    app.update();

    let unmarked = app
        .world_mut()
        .query_filtered::<BevyEntity, (Without<WorldProjected>, Without<ClientLocal>)>()
        .iter(app.world())
        .count();
    assert_eq!(
        unmarked, 0,
        "{unmarked} entities carry neither partition marker; AD-14's rule is not total"
    );
}

#[test]
fn camera_controls_drive_the_rig() {
    let (mut app, _sender) = live_app(one_tile_snapshot());
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
        1.0 / 60.0,
    )));
    app.update();
    let before = *app
        .world_mut()
        .query::<&CameraRig>()
        .iter(app.world())
        .next()
        .expect("the rig exists");

    press_once(&mut app, KeyCode::KeyE);

    let after = *app
        .world_mut()
        .query::<&CameraRig>()
        .iter(app.world())
        .next()
        .expect("the rig exists");
    assert!(
        after.distance != before.distance,
        "E did not zoom: camera_controls is not driving the rig ({} unchanged)",
        before.distance
    );
}

#[test]
fn camera_controls_are_scaled_by_elapsed_time() {
    fn stepped(frame_count: u32, delta: Duration) -> CameraRig {
        let (mut app, _sender) = live_app(one_tile_snapshot());
        app.insert_resource(TimeUpdateStrategy::ManualDuration(delta));
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyD);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyW);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyE);
        for _ in 0..frame_count {
            app.update();
        }
        *app.world_mut()
            .query::<&CameraRig>()
            .iter(app.world())
            .next()
            .unwrap()
    }

    let sixty = stepped(60, Duration::from_secs_f32(1.0 / 240.0));
    let thirty = stepped(30, Duration::from_secs_f32(1.0 / 120.0));
    assert!(
        (sixty.yaw - thirty.yaw).abs() < 1e-4,
        "{:?} {:?}",
        sixty,
        thirty
    );
    assert!((sixty.pitch - thirty.pitch).abs() < 1e-4);
    assert!((sixty.distance - thirty.distance).abs() < 1e-3);
    assert!((sixty.yaw - 1.0).abs() < 1e-4, "{sixty:?}");
    assert!((sixty.pitch - 0.75).abs() < 1e-4, "{sixty:?}");
    assert!((sixty.distance - 105.0).abs() < 1e-3, "{sixty:?}");
}

#[test]
fn mouse_drag_maps_the_same_motion_at_every_frame_rate() {
    fn dragged(frame_count: u32, delta: Duration) -> CameraRig {
        let (mut app, _sender) = live_app(one_tile_snapshot());
        app.insert_resource(TimeUpdateStrategy::ManualDuration(delta));
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Middle);
        for _ in 0..frame_count {
            app.world_mut().write_message(MouseMotion {
                delta: Vec2::new(12.0 / frame_count as f32, -8.0 / frame_count as f32),
            });
            app.update();
        }
        *app.world_mut()
            .query::<&CameraRig>()
            .iter(app.world())
            .next()
            .unwrap()
    }

    let sixty = dragged(60, Duration::from_secs_f32(1.0 / 240.0));
    let thirty = dragged(30, Duration::from_secs_f32(1.0 / 120.0));
    assert!(
        (sixty.yaw - thirty.yaw).abs() < 1e-4,
        "{sixty:?} {thirty:?}"
    );
    assert!(
        (sixty.pitch - thirty.pitch).abs() < 1e-4,
        "{sixty:?} {thirty:?}"
    );
    // Hand-written, and they PIN THE DIRECTION as well as the magnitude: from the boot 0.7/0.45,
    // dragging right (+x) LOWERS yaw and dragging up (-y here) RAISES pitch. Kept as shipped on
    // Wolf's verdict from the seat (2026-09-17) after a reversal was tried and rejected; flipping
    // either sign reddens this test rather than passing silently.
    assert!((sixty.yaw - 0.58).abs() < 1e-4, "{sixty:?}");
    assert!((sixty.pitch - 0.53).abs() < 1e-4, "{sixty:?}");
}

/// AC3's wheel half, which NOTHING pinned until now — the wheel line could have been deleted and
/// all 88 tests would have stayed green. Found while raising the step on Wolf's verdict from the
/// seat, which is a reminder that the gap was in my own work and no gate could see it.
///
/// Every expected distance is hand-written from the boot 90.0, never read back from
/// `WHEEL_ZOOM_STEP` or `BOOT_DISTANCE` — so a moved step reddens this rather than sliding under it.
#[test]
fn the_wheel_zooms_the_rig_and_shift_multiplies_the_step() {
    fn wheeled(notches: f32, shift: bool) -> CameraRig {
        let (mut app, _sender) = live_app(one_tile_snapshot());
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            1.0 / 60.0,
        )));
        app.update();
        if shift {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::ShiftLeft);
        }
        app.world_mut().write_message(MouseWheel {
            unit: bevy::input::mouse::MouseScrollUnit::Line,
            x: 0.0,
            y: notches,
            window: BevyEntity::PLACEHOLDER,
            phase: bevy::input::touch::TouchPhase::Moved,
        });
        app.update();
        *app.world_mut()
            .query::<&CameraRig>()
            .iter(app.world())
            .next()
            .expect("the live startup must spawn a rig")
    }

    // Three notches out: 90 + 3 * 6.
    assert!((wheeled(3.0, false).distance - 108.0).abs() < 1e-3);
    // And back the other way, which a magnitude-only assertion would miss: 90 - 2 * 6.
    assert!((wheeled(-2.0, false).distance - 78.0).abs() < 1e-3);
    // Shift multiplies the step by 4: 90 + 1 * 6 * 4.
    assert!((wheeled(1.0, true).distance - 114.0).abs() < 1e-3);
    // A frame with no wheel input leaves the zoom exactly at boot, so the rows above are
    // measuring the wheel and not some other per-frame drift.
    assert!((wheeled(0.0, false).distance - 90.0).abs() < 1e-3);
}

/// AC3's pan half, which NOTHING pinned across all 551 mutation rows until now: `MouseButton::Middle`
/// appeared once in the tests, without shift, so the pan branch never executed and deleting or
/// inverting it left the suite, the gate and the whole table green. The IDENTICAL hole this story's
/// Change Log records closing for the wheel, left open one branch away.
///
/// Also pins the two objective defects the review's seat layer found. Shift is what SELECTS pan,
/// so the shift multiplier inside the pan branch was always 4.0 and the stated 0.12 rate was
/// unreachable; pan now takes its multiplier from CONTROL (Wolf, 2026-09-17). And the rate is
/// scaled by the rig's distance, because a fixed cells-per-pixel pan ran the ground at ~1.7x the
/// cursor at distance 90 and ~7.8x at 20.
///
/// Every expected focus is hand-written from the boot 0.7 yaw and the 0.12 rate, never read back
/// from `MOUSE_PAN_RATE` or `pan_scale` — a moved rate reddens this rather than sliding under it.
#[test]
fn shift_middle_drag_pans_the_focus_and_control_multiplies_the_rate() {
    fn panned(distance: f32, control: bool, motion: Vec2) -> CameraRig {
        let (mut app, _sender) = live_app(one_tile_snapshot());
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            1.0 / 60.0,
        )));
        app.update();
        for mut rig in app
            .world_mut()
            .query::<&mut CameraRig>()
            .iter_mut(app.world_mut())
        {
            rig.distance = distance;
            // The 2x1x1 fixture world would now clamp the pan to itself; this test pins pan rates
            // on the shipped 128 world, so give the rig that world's ceiling.
            rig.focus_max = Vec3::new(127.0, 127.0, 31.0);
        }
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.press(KeyCode::ShiftLeft);
            if control {
                keys.press(KeyCode::ControlLeft);
            }
        }
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Middle);
        app.world_mut().write_message(MouseMotion { delta: motion });
        app.update();
        *app.world_mut()
            .query::<&CameraRig>()
            .iter(app.world())
            .next()
            .expect("the live startup must spawn a rig")
    }

    // Dragging RIGHT by 10 px at the boot zoom: the focus moves 1.2 cells along the camera's own
    // -right axis, which at yaw 0.7 is (-sin, -cos) * 1.2 = (-0.7731, -0.9178) off (64, 64, 9).
    let plain = panned(90.0, false, Vec2::new(10.0, 0.0));
    assert!(
        (plain.focus - Vec3::new(63.226_94, 63.082_19, 9.0)).length() < 1e-3,
        "{plain:?}"
    );
    // Control multiplies that by 4 and nothing else: 4 * 1.2 = 4.8 cells of travel.
    let fast = panned(90.0, true, Vec2::new(10.0, 0.0));
    assert!(
        (fast.focus - Vec3::new(60.907_76, 60.328_76, 9.0)).length() < 1e-3,
        "{fast:?}"
    );
    // A REAL 1x and a REAL 4x: the two differ, which is what the dead conditional made impossible.
    assert!(
        (fast.focus - plain.focus).length() > 1.0,
        "control must multiply the pan rate; got {plain:?} and {fast:?}"
    );
    // Distance-scaled: the same drag at distance 20 moves the ground 20/90 as far, so the pan
    // covers the same fraction of the SCREEN at every zoom. 1.2 * 20/90 = 0.26667 cells.
    let close = panned(20.0, false, Vec2::new(10.0, 0.0));
    assert!(
        (close.focus - Vec3::new(63.828_21, 63.796_04, 9.0)).length() < 1e-3,
        "{close:?}"
    );
    // And the other axis, which a magnitude-only assertion would miss: dragging DOWN (+y) moves
    // the focus along the camera's own forward axis, (-cos, +sin) * 1.2.
    let vertical = panned(90.0, false, Vec2::new(0.0, 10.0));
    assert!(
        (vertical.focus - Vec3::new(63.082_19, 64.773_06, 9.0)).length() < 1e-3,
        "{vertical:?}"
    );
    // MMB WITHOUT shift is the orbit branch, so the focus must not move at all — the pan is
    // selected by the modifier and not by the button.
    let (mut app, _sender) = live_app(one_tile_snapshot());
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
        1.0 / 60.0,
    )));
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Middle);
    app.world_mut().write_message(MouseMotion {
        delta: Vec2::new(10.0, 0.0),
    });
    app.update();
    let orbited = *app
        .world_mut()
        .query::<&CameraRig>()
        .iter(app.world())
        .next()
        .expect("a rig");
    assert_eq!(orbited.focus, Vec3::new(64.0, 64.0, 9.0), "{orbited:?}");
}

/// AC6's key half. `LastCameraReadout` was built as the seam that makes the readout testable — "so
/// a test can assert what the operator saw" — and until now NOTHING read it: the two readout
/// mutation rows sabotage the FORMATTER, which `capture.rs` reaches independently, so they killed
/// without touching the key, the system or the resource. Change the keycode or drop the system
/// from the tuple and every test stayed green.
///
/// The wheel notch in the SAME frame is the ordering half. `camera_readout` reads the rig that
/// `camera_controls` and `frame_selected_dwarf` write; Bevy does not order a conflicting
/// read/write pair by declaration order, and in the unordered tuple it shipped in, the edge review
/// layer reproduced reader-before-writer every frame. An unordered readout prints distance=90 here
/// — last frame's framing — rather than the 108 the operator is looking at.
#[test]
fn the_readout_key_records_the_framing_as_it_stands_after_this_frames_camera_move() {
    let (mut app, _sender) = live_app(one_tile_snapshot());
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
        1.0 / 60.0,
    )));
    app.update();
    assert!(
        app.world().resource::<LastCameraReadout>().0.is_none(),
        "nothing is recorded until the key is pressed"
    );

    app.world_mut().write_message(MouseWheel {
        unit: bevy::input::mouse::MouseScrollUnit::Line,
        x: 0.0,
        y: 3.0,
        window: BevyEntity::PLACEHOLDER,
        phase: bevy::input::touch::TouchPhase::Moved,
    });
    press_once(&mut app, KeyCode::KeyC);

    let recorded = app
        .world()
        .resource::<LastCameraReadout>()
        .0
        .clone()
        .expect("the readout key must record the line it printed");
    // Hand-written: three notches out from the boot 90 at a step of 6.
    assert!(
        recorded.contains("distance=108"),
        "the readout must name the framing AFTER this frame's zoom, not before it; got {recorded:?}"
    );
    let rig = *app
        .world_mut()
        .query::<&CameraRig>()
        .iter(app.world())
        .next()
        .expect("a rig");
    assert_eq!(
        recorded,
        camera_readout_line(&rig),
        "the recorded line must be the one this rig prints"
    );
}

/// Where a point lands on screen, in viewport pixels, written out from first principles here.
///
/// Hand-rolled rather than called off the rig, because the two tests below exist to show the pick
/// disagreeing with the rig's own projection: an oracle that shared `project_render_point`'s
/// hardcoded aspect would share the very error it is meant to catch. `aspect` is a parameter for
/// the same reason — it is what the two callers vary.
fn viewport_position(rig: &CameraRig, viewport: Vec2, aspect: f32, point: Vec3) -> Vec2 {
    let camera = rig.transform();
    let offset = point - camera.translation;
    let depth = offset.dot(camera.forward().as_vec3());
    let half = (gui::camera::BOOT_VERTICAL_FOV * 0.5).tan();
    let ndc = Vec2::new(
        offset.dot(camera.right().as_vec3()) / (depth * half * aspect),
        offset.dot(*camera.up()) / (depth * half),
    );
    Vec2::new(
        (ndc.x + 1.0) * 0.5 * viewport.x,
        (1.0 - ndc.y) * 0.5 * viewport.y,
    )
}

fn set_cursor(app: &mut App, position: Vec2) {
    let mut windows = app
        .world_mut()
        .query_filtered::<&mut Window, With<PrimaryWindow>>();
    let world = app.world_mut();
    for mut window in windows.iter_mut(world) {
        window.set_cursor_position(Some(position));
    }
}

/// AC8, half one of the review's oracle finding: the pick must rank the dwarf the operator can
/// SEE, not the cell the wire last delivered.
///
/// `nearest_dwarf_to` projected `entity.pos` — the raw integer cell — while the figure on screen
/// is at the blended translation plus `entity_draw_offset` (-0.5 Y), and the blend trails the
/// delivered cell by up to `DWARF_WALK_SNAP_CELLS` while he walks. Against the 0.06 radius that
/// separation measured 0.0223 at the boot distance, 0.0496 at 40 and 0.0975 at 20 — so clicking
/// exactly on a walking dwarf missed him at precisely the close zoom a selection now drops to,
/// which is the zoom this feature exists for.
///
/// The last assertion is what gives this test its teeth: it states that the wire cell is further
/// from the cursor than the whole pick radius, so the oracle that shipped could not have hit.
#[test]
fn the_pick_ranks_the_drawn_dwarf_not_the_cell_the_wire_delivered() {
    let start = [2, 2, 1];
    let mut rig = CameraRig::new([4, 4, 1]);
    // The distance a selection now drops to, and the one the separation was measured at.
    rig.distance = 20.0;
    let dims = Dims { x: 8, y: 8, z: 2 };
    let tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let (mut app, sender) = live_app(snapshot_with_dims(dims, tiles, vec![dwarf(1, start)]));
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
        1.0 / 60.0,
    )));
    install_pick_camera(&mut app, rig, Vec2::ZERO);
    app.update();

    // He is mid-walk: two cells delivered, inside `DWARF_WALK_SNAP_CELLS`, so the blend paces him
    // across the ground rather than snapping him into the delivered cell.
    sender
        .send(Ok(WireMessage::Delta(Box::new(delta(
            Vec::new(),
            vec![dwarf(1, [4, 2, 1])],
        )))))
        .unwrap();
    for _ in 0..30 {
        app.update();
    }

    let drawn = drawn_translation(&mut app, 1);
    let delivered = world_to_render([4, 2, 1]);
    assert!(
        (drawn - delivered).length() > 0.5,
        "the drawn figure must actually lag the delivered cell, or this test proves nothing: \
         drawn {drawn:?}, delivered {delivered:?}"
    );

    let viewport = PICK_VIEWPORT.as_vec2();
    let aspect = viewport.x / viewport.y;
    let cursor = viewport_position(&rig, viewport, aspect, drawn);
    set_cursor(&mut app, cursor);
    click_once(&mut app, MouseButton::Left);
    assert_eq!(
        *app.world().resource::<SelectedDwarf>(),
        SelectedDwarf(Some(1)),
        "a click on the figure the operator sees must select him"
    );

    let wire = viewport_position(&rig, viewport, aspect, delivered);
    assert!(
        (wire - cursor).length() > 0.06 * viewport.y,
        "the wire cell must sit OUTSIDE the pick radius of the drawn figure, or the oracle this \
         test replaces would have passed it too; {:.1} px apart",
        (wire - cursor).length()
    );
}

/// AC8, half two: the pick must go through the LIVE camera, not a projection hardcoded to
/// `BOOT_ASPECT_RATIO`.
///
/// The window is `resizable: true` and never locked, and Bevy's `camera_system` drives the render
/// projection's aspect off the live window — so the moment the operator resizes, the rig's own
/// `project_*` describes a frame nobody is looking at. Every picking test used 1920x1080, the one
/// aspect where the constant is right, and derived its cursor from the same projection the pick
/// used, so the oracle shared the subject's error term. This one is 900x1200 and derives the
/// cursor from the viewport's TRUE aspect.
#[test]
fn the_pick_uses_the_live_windows_aspect_rather_than_the_boot_constant() {
    const TALL_VIEWPORT: UVec2 = UVec2::new(900, 1200);
    // Off to the side of the frame, where an aspect error is worth pixels rather than rounding —
    // but inside it, because Bevy's `cursor_position()` reports None for a point outside the
    // window and the click would then be judged on nothing at all.
    let dwarf_cell = [0, 2, 1];
    let mut rig = CameraRig::new([4, 4, 1]);
    rig.distance = 20.0;
    let dims = Dims { x: 8, y: 8, z: 2 };
    let tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let (mut app, _sender) = live_app(snapshot_with_dims(dims, tiles, vec![dwarf(1, dwarf_cell)]));
    install_pick_camera_at(&mut app, rig, Vec2::ZERO, TALL_VIEWPORT);
    app.update();

    let drawn = drawn_translation(&mut app, 1);
    let viewport = TALL_VIEWPORT.as_vec2();
    let cursor = viewport_position(&rig, viewport, viewport.x / viewport.y, drawn);
    set_cursor(&mut app, cursor);
    click_once(&mut app, MouseButton::Left);
    assert_eq!(
        *app.world().resource::<SelectedDwarf>(),
        SelectedDwarf(Some(1)),
        "a click on the drawn figure must select him at a viewport that is not 16:9"
    );

    let boot_aspect = viewport_position(&rig, viewport, gui::camera::BOOT_ASPECT_RATIO, drawn);
    assert!(
        (boot_aspect - cursor).length() > 0.06 * viewport.y,
        "the 16:9 projection must put him OUTSIDE the pick radius of where he is drawn, or this \
         test cannot tell the two apart; {:.1} px apart",
        (boot_aspect - cursor).length()
    );
}

/// AC8. Pinned with `live_app` + `install_pick_camera` and NOT with a headless capture: there is
/// no `PrimaryWindow` in a headless run, so the live pick is always `None` there and a capture
/// could only ever show the boot framing however broken the selection was.
///
/// Two dwarves, so "nearest" has something to discriminate.
#[test]
fn a_left_click_selects_the_nearest_dwarf_and_frames_him_at_screen_centre() {
    let near = [2, 2, 1];
    let far = [6, 6, 1];
    let rig = CameraRig::new([4, 4, 1]);
    let cursor = rig
        .project_world_point(near)
        .expect("the near dwarf must project")
        * PICK_VIEWPORT.as_vec2();
    let dims = Dims { x: 8, y: 8, z: 2 };
    let tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let mut app = live_app(snapshot_with_dims(
        dims,
        tiles,
        vec![dwarf(1, near), dwarf(7, far)],
    ))
    .0;
    install_pick_camera(&mut app, rig, cursor);
    app.update();

    // DesignateMode::None is the default, which is the mode this selection belongs to.
    assert_eq!(
        *app.world().resource::<DesignateMode>(),
        DesignateMode::None
    );
    click_once(&mut app, MouseButton::Left);

    assert_eq!(
        *app.world().resource::<SelectedDwarf>(),
        SelectedDwarf(Some(1)),
        "the dwarf under the cursor is selected, not the far one"
    );

    // The observable the criterion names: HE lands at screen centre. Measured against the rig as
    // it now stands, through the same projection every capture assertion uses.
    let framed = *app
        .world_mut()
        .query::<&CameraRig>()
        .iter(app.world())
        .next()
        .expect("the camera rig must survive the click");
    let drawn = drawn_translation(&mut app, 1);
    let screen = framed
        .project_render_point(drawn)
        .expect("the framed dwarf must project");
    assert!(
        (screen - bevy::prelude::Vec2::splat(0.5)).length() < 0.05,
        "the selected dwarf must land within 0.05 of screen centre; projected at {screen:?}"
    );

    // AC8's distance clause, which the story dropped at creation and the review put back: the
    // selection drops the zoom to a READABLE one. A dwarf is ~10.8 px tall at the boot 90, so a
    // centred speck still left the operator hand-flying the zoom. Hand-written, not read back
    // from `SELECT_DISTANCE`.
    assert!(
        (framed.distance - 20.0).abs() < 1e-3,
        "selecting a dwarf must drop the zoom to a readable distance; got {}",
        framed.distance
    );

    // And the focus was SOLVED for the composition push rather than pointed at him. Hand-written
    // literals: aiming the focus straight at the dwarf would leave it at his own position and
    // him 33 cells off-centre, which is the trap this AC exists for. The push scales with the
    // zoom, so these are the values at the selection distance of 20, not at the boot 90.
    let focus = framed.focus;
    assert!(
        (focus - bevy::prelude::Vec3::new(7.6088, -2.7243, 0.6111)).length() < 0.01,
        "the focus must be offset from the dwarf by the composition push; got {focus:?}"
    );
}

/// AC8's second half: the focus TRACKS him. A framing that were solved once at the click would
/// pass the test above and still leave a walking dwarf drifting out of frame.
#[test]
fn the_focus_tracks_the_selected_dwarf_as_he_walks() {
    let start = [2, 2, 1];
    let rig = CameraRig::new([4, 4, 1]);
    let cursor = rig
        .project_world_point(start)
        .expect("the dwarf must project")
        * PICK_VIEWPORT.as_vec2();
    let dims = Dims { x: 8, y: 8, z: 2 };
    let tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let (mut app, sender) = live_app(snapshot_with_dims(dims, tiles, vec![dwarf(1, start)]));
    // Real elapsed time, or nothing moves: the blend factor AND the walk pace are both driven by
    // `delta_secs()`, which under MinimalPlugins is the test's own microsecond frame time. Without
    // this the dwarf travels ~0.06 cells across 40 frames and a broken follow looks identical to a
    // working one.
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
        1.0 / 60.0,
    )));
    install_pick_camera(&mut app, rig, cursor);
    app.update();
    click_once(&mut app, MouseButton::Left);
    assert_eq!(
        *app.world().resource::<SelectedDwarf>(),
        SelectedDwarf(Some(1))
    );
    let before = app
        .world_mut()
        .query::<&CameraRig>()
        .iter(app.world())
        .next()
        .expect("a rig")
        .focus;

    // The zoom drops ONCE, at the click, and is the operator's again afterwards: three notches
    // out here must survive every following frame below. Holding him at `SELECT_DISTANCE` every
    // frame would centre him and then refuse to let anyone pull back for context.
    app.world_mut().write_message(MouseWheel {
        unit: bevy::input::mouse::MouseScrollUnit::Line,
        x: 0.0,
        y: 3.0,
        window: BevyEntity::PLACEHOLDER,
        phase: bevy::input::touch::TouchPhase::Moved,
    });
    app.update();

    // Move him on the wire and let the blend carry him. Several frames, because the walk paces
    // him across the ground rather than teleporting him into the delivered cell.
    // Two cells, deliberately INSIDE `DWARF_WALK_SNAP_CELLS` (2.5), so he is paced across the
    // ground by the walk rather than snapped into the delivered cell. A snap would move the focus
    // too, and would prove far less: the paced case is the one where a follow can lag.
    sender
        .send(Ok(WireMessage::Delta(Box::new(delta(
            Vec::new(),
            vec![dwarf(1, [4, 2, 1])],
        )))))
        .unwrap();
    // 0.9 cells/second over two cells needs ~2.2s of simulated time.
    for _ in 0..200 {
        app.update();
    }

    let after = app
        .world_mut()
        .query::<&CameraRig>()
        .iter(app.world())
        .next()
        .expect("a rig")
        .focus;
    assert!(
        (after - before).length() > 1.0,
        "the focus must follow the dwarf as he walks; it moved from {before:?} to {after:?}"
    );
    // Hand-written: 20 at the click, plus three notches of 6.
    let held = app
        .world_mut()
        .query::<&CameraRig>()
        .iter(app.world())
        .next()
        .expect("a rig")
        .distance;
    assert!(
        (held - 38.0).abs() < 1e-3,
        "the follow must leave the zoom where the operator put it; got {held}"
    );
    // POSITIVE: he is still centred at the end, which is the point of tracking.
    let framed = *app
        .world_mut()
        .query::<&CameraRig>()
        .iter(app.world())
        .next()
        .expect("a rig");
    let screen = framed
        .project_render_point(drawn_translation(&mut app, 1))
        .expect("the tracked dwarf must project");
    assert!(
        (screen - bevy::prelude::Vec2::splat(0.5)).length() < 0.05,
        "the tracked dwarf must stay within 0.05 of screen centre; projected at {screen:?}"
    );
}

/// AC9, both halves.
#[test]
fn escape_releases_the_selection_and_an_empty_click_leaves_the_rig_untouched() {
    let dwarf_at = [2, 2, 1];
    let rig = CameraRig::new([4, 4, 1]);
    let on_dwarf = rig
        .project_world_point(dwarf_at)
        .expect("the dwarf must project")
        * PICK_VIEWPORT.as_vec2();
    let dims = Dims { x: 8, y: 8, z: 2 };
    let tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let mut app = live_app(snapshot_with_dims(dims, tiles, vec![dwarf(1, dwarf_at)])).0;

    // A cursor far from the dwarf's projected position: the corner of the viewport.
    install_pick_camera(&mut app, rig, bevy::prelude::Vec2::new(4.0, 4.0));
    app.update();
    let untouched = *app
        .world_mut()
        .query::<&CameraRig>()
        .iter(app.world())
        .next()
        .expect("a rig");
    click_once(&mut app, MouseButton::Left);
    assert_eq!(
        *app.world().resource::<SelectedDwarf>(),
        SelectedDwarf(None),
        "a click with no dwarf inside the pick radius selects nothing"
    );
    let after_empty = *app
        .world_mut()
        .query::<&CameraRig>()
        .iter(app.world())
        .next()
        .expect("a rig");
    assert_eq!(after_empty.focus, untouched.focus, "the rig is untouched");
    assert_eq!(after_empty.yaw, untouched.yaw);
    assert_eq!(after_empty.pitch, untouched.pitch);
    assert_eq!(after_empty.distance, untouched.distance);

    // Now select him for real, then release with Escape.
    app.world_mut()
        .query_filtered::<&mut Window, With<PrimaryWindow>>()
        .single_mut(app.world_mut())
        .unwrap()
        .set_cursor_position(Some(on_dwarf));
    click_once(&mut app, MouseButton::Left);
    assert_eq!(
        *app.world().resource::<SelectedDwarf>(),
        SelectedDwarf(Some(1)),
        "the dwarf under the cursor is selected"
    );

    press_once(&mut app, KeyCode::Escape);
    assert_eq!(
        *app.world().resource::<SelectedDwarf>(),
        SelectedDwarf(None),
        "Escape releases the selection"
    );
}

/// AC10. Selection and camera state are client-local, so nothing may be queued for the daemon.
/// `PendingCommands` is the only route to the socket, so an empty queue after a select, a track
/// and a release is the whole claim.
#[test]
fn selecting_and_framing_a_dwarf_queues_nothing_for_the_daemon() {
    let dwarf_at = [2, 2, 1];
    let rig = CameraRig::new([4, 4, 1]);
    let cursor = rig
        .project_world_point(dwarf_at)
        .expect("the dwarf must project")
        * PICK_VIEWPORT.as_vec2();
    let dims = Dims { x: 8, y: 8, z: 2 };
    let tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let mut app = live_app(snapshot_with_dims(dims, tiles, vec![dwarf(1, dwarf_at)])).0;
    install_pick_camera(&mut app, rig, cursor);
    app.update();
    click_once(&mut app, MouseButton::Left);
    app.update();
    assert_eq!(
        *app.world().resource::<SelectedDwarf>(),
        SelectedDwarf(Some(1)),
        "the selection must have happened, or this test proves nothing"
    );
    press_once(&mut app, KeyCode::Escape);
    assert!(
        app.world().resource::<PendingCommands>().is_empty(),
        "a selection is client-local and sends nothing: {:?}",
        app.world().resource::<PendingCommands>().commands()
    );
}

/// One left click, then the frame that reads it.
///
/// The release-and-clear is not tidiness. `MinimalPlugins` has no `InputPlugin`, so nothing
/// clears the transition state between frames, and `ButtonInput::press` on a button that is
/// ALREADY pressed records no `just_pressed` — so a second click in the same test silently does
/// nothing. `clear()` alone is not enough, because it leaves the button held.
fn click_once(app: &mut App, button: MouseButton) {
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(button);
    app.update();
    let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
    mouse.release(button);
    mouse.clear();
}

/// The drawn translation `blend_entities` wrote for one entity — what the operator actually sees,
/// and what the framing solves against.
fn drawn_translation(app: &mut App, id: u32) -> bevy::prelude::Vec3 {
    app.world_mut()
        .query::<(&WorldProjected, &Transform)>()
        .iter(app.world())
        .find(|(marker, _)| marker.0 == id)
        .map(|(_, transform)| transform.translation)
        .expect("the dwarf must be projected")
}

/// The fog register has to follow the zoom continuum or the vista is a flat sky-coloured
/// rectangle — story 5.4's review found exactly that before the coupling existed.
#[test]
fn fog_follows_the_camera_rig_every_frame() {
    let (mut app, _sender) = live_app(one_tile_snapshot());
    app.update();

    let distance = 240.0_f32;
    {
        let mut rigs = app.world_mut().query::<&mut CameraRig>();
        let mut rig = rigs
            .iter_mut(app.world_mut())
            .next()
            .expect("the rig exists");
        rig.distance = distance;
    }
    // Two frames: `update_fog_from_camera` shares an unordered tuple with `camera_controls`, so
    // one frame could sample either side of the write.
    app.update();
    app.update();

    let (start, end) = fog_falloff(distance);
    let fog = app
        .world_mut()
        .query::<&DistanceFog>()
        .iter(app.world())
        .next()
        .cloned()
        .expect("the camera carries fog");
    match fog.falloff {
        FogFalloff::Linear {
            start: got_start,
            end: got_end,
        } => {
            assert_eq!(
                (got_start, got_end),
                (start, end),
                "fog did not track the rig; update_fog_from_camera is not running"
            );
        }
        other => panic!("fog falloff is no longer linear: {other:?}"),
    }
}

#[test]
fn snow_falls_every_frame() {
    let (mut app, _sender) = live_app(one_tile_snapshot());
    app.update();
    let before: Vec<f32> = app
        .world_mut()
        .query_filtered::<&Transform, With<Snowflake>>()
        .iter(app.world())
        .map(|t| t.translation.y)
        .collect();
    assert!(!before.is_empty(), "no snowflakes to fall");

    app.update();

    let after: Vec<f32> = app
        .world_mut()
        .query_filtered::<&Transform, With<Snowflake>>()
        .iter(app.world())
        .map(|t| t.translation.y)
        .collect();
    assert!(
        before.iter().zip(&after).any(|(b, a)| a < b),
        "no flake descended; fall_snow is not running"
    );
}

/// `--static-world` holds the snow: it falls on the wall clock, so two captures of one frozen
/// world drew it wherever each run's timing left it.
#[test]
fn snow_holds_still_in_a_static_world() {
    let (mut app, _sender) = live_app(one_tile_snapshot());
    app.insert_resource(gui::command::StaticWorld(true));
    app.update();
    let heights = |app: &mut App| -> Vec<f32> {
        app.world_mut()
            .query_filtered::<&Transform, With<Snowflake>>()
            .iter(app.world())
            .map(|t| t.translation.y)
            .collect()
    };
    let before = heights(&mut app);
    assert!(!before.is_empty(), "no snowflakes to hold");
    app.update();
    assert_eq!(
        heights(&mut app),
        before,
        "a static world must not move its snow"
    );
}

/// The overlay has no toggle any more, and F3 belongs to the perf log instead.
///
/// It was on F3 until 2026-09-22, when the F row ran out of keys and the overlay simply stayed on
/// (Wolf: "FPS could be on all the time now also .. does not harm"). This asserts the REPLACEMENT
/// rather than deleting the coverage: pressing F3 must leave the overlay exactly as it was, or the
/// old toggle is still wired up and is now fighting the perf mark for the same key.
#[test]
fn f3_no_longer_toggles_the_diagnostic_overlay() {
    let (mut app, _sender) = live_app(one_tile_snapshot());
    app.update();
    let before = app.world().resource::<FpsOverlayConfig>().enabled;

    press_once(&mut app, KeyCode::F3);

    assert_eq!(
        app.world().resource::<FpsOverlayConfig>().enabled,
        before,
        "F3 still flips the overlay; it marks the perf log now and the old toggle must be gone"
    );
}

// ---------------------------------------------------------------------------------------------
// Designation interaction, driven THROUGH the shared registration point.
//
// Round 1 of this story's review found that three of the four modes named in the story title,
// both `Esc` transitions, the hint bar and the drag preview could each be broken or deleted with
// the whole suite green. Every test below therefore presses real keys and real mouse buttons on a
// `live_app` and reads the wire commands the client actually queued.
// ---------------------------------------------------------------------------------------------

/// A 3x3x3 world with one solid tile, the camera aimed at it, sliced to its level.
fn designation_app(
    anchor: [i32; 3],
) -> (
    App,
    std::sync::mpsc::SyncSender<anyhow::Result<WireMessage>>,
) {
    let rig = CameraRig::new(anchor);
    let cursor = rig
        .project_world_point(anchor)
        .expect("the anchor tile must project")
        * PICK_VIEWPORT.as_vec2();
    let dims = Dims { x: 3, y: 3, z: 3 };
    let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let index =
        |[x, y, z]: [i32; 3]| (x + y * dims.x as i32 + z * dims.x as i32 * dims.y as i32) as usize;
    tiles[index(anchor)] = Tile::Solid(Material::Stone);
    let (mut app, sender) = live_app(snapshot_with_dims(dims, tiles, vec![]));
    install_pick_camera(&mut app, rig, cursor);
    app.world_mut().resource_mut::<SliceLevel>().set(anchor[2]);
    app.update();
    (app, sender)
}

fn preview_tiles(app: &mut App) -> Vec<[i32; 3]> {
    let mut tiles = app
        .world_mut()
        .query::<&DragPreview>()
        .iter(app.world())
        .map(|preview| preview.0)
        .collect::<Vec<_>>();
    tiles.sort_unstable();
    tiles
}

fn set_mouse(app: &mut App, act: impl FnOnce(&mut ButtonInput<MouseButton>)) {
    act(&mut app.world_mut().resource_mut::<ButtonInput<MouseButton>>());
}

/// MinimalPlugins does not run InputPlugin's transition clearing between frames.
fn clear_mouse(app: &mut App) {
    set_mouse(app, |mouse| mouse.clear());
}

fn queued(app: &App) -> Vec<protocol::Command> {
    app.world()
        .resource::<PendingCommands>()
        .commands()
        .iter()
        .cloned()
        .collect()
}

/// Presses the mode key, then presses and releases the left button on the same tile.
fn drag_one_tile(app: &mut App, mode_key: KeyCode) {
    press_once(app, mode_key);
    set_mouse(app, |mouse| mouse.press(MouseButton::Left));
    app.update();
    clear_mouse(app);
    set_mouse(app, |mouse| mouse.release(MouseButton::Left));
    app.update();
    clear_mouse(app);
}

/// AC2, AC8 and AC10: each of the four mode keys issues ITS OWN wire command, AT THE CELL THE SIM
/// WILL ACCEPT. Collapsing the digit arms, or making channel emit dig, or making stockpile emit
/// nothing, all left the suite green — only `Digit1` was ever pressed anywhere.
///
/// The cell matters as much as the command, and that is what this test gained on 2026-08-27.
/// Picking resolves a SOLID cell; `sim-core` filters channel and stockpile on standability and
/// drops everything else in silence. Sending the picked cell therefore made both modes completely
/// inert against the real daemon — proven, not inferred: a channel rect at the solid cell yields
/// 0 designations and the same rect one level up yields 9. Asserting only the command variant, as
/// this test did before, cannot see that at all.
#[test]
fn each_mode_key_sends_its_own_command_at_the_cell_the_sim_accepts() {
    let picked = [1, 1, 1];
    // The ray enters the top face here, so the standable neighbour is the air cell directly
    // above. Asserted rather than assumed: if the rig ever changes, this fails legibly instead of
    // silently re-testing a different geometry.
    let (probe, _probe_sender) = designation_app(picked);
    assert_eq!(
        probe.world().resource::<gui::pick::PickedTile>().0,
        Some(gui::pick::PickedCell {
            tile: picked,
            face: gui::pick::Face::Top
        }),
        "this test's expectations are written for a top-face hit on the anchor"
    );
    let standable = [1, 1, 2];
    assert!(
        client_core::is_standable(&probe.world().resource::<MirrorResource>().0, standable),
        "the neighbour across the entered face must be a cell the sim will keep — an independent \
         check of the rule, not a re-run of the client's own arithmetic"
    );

    let at = |tile: [i32; 3]| protocol::Rect {
        min: tile,
        max: tile,
    };
    let expected: [(KeyCode, Vec<protocol::Command>); 6] = [
        (
            KeyCode::Digit1,
            vec![protocol::Command::Designate {
                kind: DesignationKind::Dig,
                rect: at(picked),
            }],
        ),
        (
            KeyCode::Digit2,
            vec![protocol::Command::Designate {
                kind: DesignationKind::Channel,
                rect: at(standable),
            }],
        ),
        (
            KeyCode::Digit3,
            vec![protocol::Command::PlaceStockpile {
                rects: vec![at(standable)],
            }],
        ),
        // Clear must reach BOTH cells: the dig at the cell the ray hit, and the channel or
        // stockpile one cell across the entered face. Dropping either rect leaves the boss able
        // to designate something he can never remove.
        (
            KeyCode::Digit4,
            vec![
                protocol::Command::CancelDesignation { rect: at(picked) },
                protocol::Command::CancelDesignation {
                    rect: at(standable),
                },
                protocol::Command::RemoveStockpile {
                    rect: at(standable),
                },
                // 12.7: and the cut-target rect, which over bare ground is the cell above it.
                protocol::Command::CancelDesignation {
                    rect: at(standable),
                },
            ],
        ),
        // 12.7: cut over bare ground sends one `designate cut` one level up, like a channel.
        (
            KeyCode::Digit5,
            vec![protocol::Command::Designate {
                kind: DesignationKind::Cut,
                rect: at(standable),
            }],
        ),
        // 13.9 R3: forage is like cut: one `designate forage` on the cut-target rect.
        (
            KeyCode::Digit6,
            vec![protocol::Command::Designate {
                kind: DesignationKind::Forage,
                rect: at(standable),
            }],
        ),
    ];
    for (key, want) in expected {
        let (mut app, _sender) = designation_app(picked);
        drag_one_tile(&mut app, key);
        assert_eq!(
            queued(&app),
            want,
            "mode key {key:?} must issue its own command, at the cell the sim accepts"
        );
    }
}

/// AC7, AC14: the right-button abort, driven through the shared registration point rather than
/// by `run_system_once` with a hand-inserted anchor.
#[test]
fn right_button_during_a_drag_abandons_it_and_sends_nothing() {
    let (mut app, _sender) = designation_app([1, 1, 1]);
    press_once(&mut app, KeyCode::Digit1);
    set_mouse(&mut app, |mouse| mouse.press(MouseButton::Left));
    app.update();
    assert!(app.world().resource::<DragAnchor>().0.is_some());
    clear_mouse(&mut app);

    set_mouse(&mut app, |mouse| {
        mouse.press(MouseButton::Right);
        mouse.release(MouseButton::Left);
    });
    app.update();
    clear_mouse(&mut app);

    assert_eq!(app.world().resource::<DragAnchor>().0, None);
    assert!(
        queued(&app).is_empty(),
        "an aborted drag must put nothing on the wire"
    );
}

/// AC7's `Esc` half. `Esc` appeared ONLY in production source before this: removing it from the
/// abort condition left every test green.
#[test]
fn escape_during_a_drag_abandons_it_and_sends_nothing() {
    let (mut app, _sender) = designation_app([1, 1, 1]);
    press_once(&mut app, KeyCode::Digit1);
    set_mouse(&mut app, |mouse| mouse.press(MouseButton::Left));
    app.update();
    assert!(app.world().resource::<DragAnchor>().0.is_some());
    clear_mouse(&mut app);

    press_once(&mut app, KeyCode::Escape);
    set_mouse(&mut app, |mouse| mouse.release(MouseButton::Left));
    app.update();
    clear_mouse(&mut app);

    assert_eq!(app.world().resource::<DragAnchor>().0, None);
    assert!(queued(&app).is_empty(), "Esc must abandon the drag");
    assert_eq!(
        *app.world().resource::<DesignateMode>(),
        DesignateMode::Dig,
        "Esc during a drag abandons the DRAG; it does not also leave the mode"
    );
}

/// AC8's second clause: `Esc` with no drag in progress leaves the mode. That `else if` branch was
/// reached by no test at all.
#[test]
fn escape_with_no_drag_leaves_the_mode() {
    let (mut app, _sender) = designation_app([1, 1, 1]);
    press_once(&mut app, KeyCode::Digit2);
    app.update();
    assert_eq!(
        *app.world().resource::<DesignateMode>(),
        DesignateMode::Channel
    );

    press_once(&mut app, KeyCode::Escape);
    app.update();
    assert_eq!(
        *app.world().resource::<DesignateMode>(),
        DesignateMode::None,
        "Esc outside a drag must leave the mode"
    );
}

/// Wolf's ruling at review: a drag commits in the mode it BEGAN in, so a mode key pressed
/// mid-drag takes effect on the next drag rather than silently changing what the release issues.
#[test]
fn a_drag_commits_in_the_mode_it_began_in() {
    let anchor = [1, 1, 1];
    let (mut app, _sender) = designation_app(anchor);
    press_once(&mut app, KeyCode::Digit1);
    set_mouse(&mut app, |mouse| mouse.press(MouseButton::Left));
    app.update();
    clear_mouse(&mut app);

    // Switch to channel WHILE the button is still held.
    press_once(&mut app, KeyCode::Digit2);
    app.update();
    clear_mouse(&mut app);

    set_mouse(&mut app, |mouse| mouse.release(MouseButton::Left));
    app.update();
    clear_mouse(&mut app);

    assert_eq!(
        queued(&app),
        vec![protocol::Command::Designate {
            kind: DesignationKind::Dig,
            rect: protocol::Rect {
                min: anchor,
                max: anchor
            },
        }],
        "the drag began in dig and must commit as dig, whatever was pressed mid-drag"
    );
    assert_eq!(
        *app.world().resource::<DesignateMode>(),
        DesignateMode::Channel,
        "the mode key still takes effect — for the NEXT drag"
    );
    assert_eq!(app.world().resource::<DragMode>().0, None);
}

/// AC6's no-pick clause. `PickedTile(None)` appeared nowhere in the suite.
#[test]
fn a_release_over_nothing_commits_nothing_and_leaves_no_anchor() {
    let (mut app, _sender) = designation_app([1, 1, 1]);
    press_once(&mut app, KeyCode::Digit1);
    set_mouse(&mut app, |mouse| mouse.press(MouseButton::Left));
    app.update();
    assert!(app.world().resource::<DragAnchor>().0.is_some());
    clear_mouse(&mut app);

    // Point at the sky: the cursor leaves the terrain entirely before the release.
    app.world_mut()
        .query_filtered::<&mut Window, With<PrimaryWindow>>()
        .single_mut(app.world_mut())
        .unwrap()
        .set_cursor_position(Some(Vec2::new(2.0, 2.0)));
    app.update();
    assert_eq!(
        app.world().resource::<PickedTile>().tile(),
        None,
        "the corner of the viewport must not pick a tile in this world"
    );
    clear_mouse(&mut app);

    set_mouse(&mut app, |mouse| mouse.release(MouseButton::Left));
    app.update();
    clear_mouse(&mut app);

    assert!(
        queued(&app).is_empty(),
        "a release over nothing must commit nothing"
    );
    assert_eq!(
        app.world().resource::<DragAnchor>().0,
        None,
        "a missed release must never leave a stale anchor for the next drag"
    );
}

/// AC7's preview clause and Task 4. `DragPreview` was referenced only by production code, so the
/// whole preview system could be unregistered with the suite green.
#[test]
fn the_drag_preview_appears_while_dragging_and_disappears_on_release() {
    let anchor = [1, 1, 1];
    let (mut app, _sender) = designation_app(anchor);
    assert_eq!(
        app.world_mut()
            .query::<&DragPreview>()
            .iter(app.world())
            .count(),
        0,
        "nothing is previewed before a drag starts"
    );

    press_once(&mut app, KeyCode::Digit1);
    set_mouse(&mut app, |mouse| mouse.press(MouseButton::Left));
    app.update();
    clear_mouse(&mut app);
    let previewed = app
        .world_mut()
        .query::<&DragPreview>()
        .iter(app.world())
        .map(|preview| preview.0)
        .collect::<Vec<_>>();
    assert_eq!(
        previewed,
        vec![anchor],
        "the held drag must preview exactly the tile it covers"
    );

    set_mouse(&mut app, |mouse| mouse.release(MouseButton::Left));
    app.update();
    clear_mouse(&mut app);
    assert_eq!(
        app.world_mut()
            .query::<&DragPreview>()
            .iter(app.world())
            .count(),
        0,
        "the preview must disappear when the drag commits"
    );
}

/// The preview is the ONLY feedback for what a drag will designate, and it was being destroyed
/// on any frame whose ray missed terrain — cursor over sky, over a gap, past the world edge —
/// while the drag stayed live and still committed on release. Wolf hit it by hand on 2026-08-27:
/// "sometimes it loses dragged tile color". Dragging blind is worse than a flicker.
#[test]
fn the_drag_preview_survives_a_frame_whose_ray_misses_terrain() {
    let anchor = [1, 1, 1];
    let (mut app, _sender) = designation_app(anchor);
    press_once(&mut app, KeyCode::Digit1);
    set_mouse(&mut app, |mouse| mouse.press(MouseButton::Left));
    app.update();
    clear_mouse(&mut app);
    assert_eq!(
        preview_tiles(&mut app),
        vec![anchor],
        "the held drag previews the tile it covers"
    );

    // The ray now hits nothing. The DRAG IS STILL LIVE.
    app.world_mut()
        .query_filtered::<&mut Window, With<PrimaryWindow>>()
        .single_mut(app.world_mut())
        .expect("the pick harness owns one primary window")
        .set_cursor_position(None);
    app.update();

    assert!(
        app.world().resource::<DragAnchor>().0.is_some(),
        "a missed ray must not end the drag"
    );
    assert_eq!(
        preview_tiles(&mut app),
        vec![anchor],
        "a frame whose ray misses terrain must not erase the preview — the drag is still live \
         and still commits on release, so erasing it leaves the boss dragging blind"
    );
}

/// The sim keeps channel and stockpile designations ONLY at standable cells and drops the rest in
/// silence. An unfiltered preview therefore promised marks that could never appear — which is how
/// two completely inert modes read as "fragile" rather than broken.
#[test]
fn the_preview_covers_only_the_cells_the_sim_will_keep() {
    // Two solid cells on a diagonal. The drag rect is their 2x2 bounding box, but the two off-
    // diagonal columns have no support, so their standable targets do not exist.
    let anchor = [1, 1, 1];
    let release = [2, 2, 1];
    let rig = CameraRig::new(anchor);
    let anchor_cursor = rig
        .project_world_point(anchor)
        .expect("the literal anchor must project")
        * PICK_VIEWPORT.as_vec2();
    let release_cursor = rig
        .project_world_point(release)
        .expect("the literal release tile must project")
        * PICK_VIEWPORT.as_vec2();
    let dims = Dims { x: 4, y: 4, z: 3 };
    let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let index =
        |[x, y, z]: [i32; 3]| (x + y * dims.x as i32 + z * dims.x as i32 * dims.y as i32) as usize;
    tiles[index(anchor)] = Tile::Solid(Material::Stone);
    tiles[index(release)] = Tile::Solid(Material::Stone);
    let mut app = live_app(snapshot_with_dims(dims, tiles, vec![])).0;
    install_pick_camera(&mut app, rig, anchor_cursor);
    app.world_mut().resource_mut::<SliceLevel>().set(2);
    app.update();

    press_once(&mut app, KeyCode::Digit2);
    set_mouse(&mut app, |mouse| mouse.press(MouseButton::Left));
    app.update();
    clear_mouse(&mut app);
    app.world_mut()
        .query_filtered::<&mut Window, With<PrimaryWindow>>()
        .single_mut(app.world_mut())
        .expect("the pick harness owns one primary window")
        .set_cursor_position(Some(release_cursor));
    app.update();

    let previewed = preview_tiles(&mut app);
    let mirror = &app.world().resource::<MirrorResource>().0;
    assert!(
        !previewed.is_empty(),
        "the two supported columns must still preview"
    );
    for tile in &previewed {
        assert!(
            client_core::is_standable(mirror, *tile),
            "previewed {tile:?} is a cell the sim would discard without a word"
        );
    }
    assert_eq!(
        previewed.len(),
        2,
        "the 2x2 rect has only two supported columns; previewing all four promises marks that \
         will never appear. Got {previewed:?}"
    );
}

/// A channel mark sits at the bottom of its air cell, which seals it inside opaque geometry the
/// moment anything is drawn above — and the instruments cannot see it, because a slab inside rock
/// is projected and counted like any other. 7.2 measured 0 of 50 marks visible while the count
/// read 50 and fixed it FOR DIG ONLY. Deleting the climb here restores that defect for channel.
#[test]
fn a_buried_channel_mark_climbs_onto_the_rock_covering_it() {
    let dims = Dims { x: 3, y: 3, z: 4 };
    let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let index =
        |[x, y, z]: [i32; 3]| (x + y * dims.x as i32 + z * dims.x as i32 * dims.y as i32) as usize;
    // Support beneath the channel cell, and two drawn cells stacked ON TOP of it.
    tiles[index([1, 1, 0])] = Tile::Solid(Material::Stone);
    tiles[index([1, 1, 2])] = Tile::Solid(Material::Stone);
    tiles[index([1, 1, 3])] = Tile::Solid(Material::Stone);
    let (mut app, sender) = live_app(snapshot_with_dims(dims, tiles, vec![]));
    app.update();
    app.world_mut().resource_mut::<SliceLevel>().set(3);
    app.update();
    sender
        .send(Ok(WireMessage::Delta(Box::new(Delta {
            msg_type: MessageType::Delta,
            tick: 1,
            tiles: Vec::new(),
            entities: Vec::new(),
            designations: vec![Designation {
                pos: [1, 1, 1],
                kind: DesignationKind::Channel,
            }],
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            refusals: Vec::new(),
            goals: Vec::new(),
        }))))
        .unwrap();
    app.update();

    let height = app
        .world_mut()
        .query::<(&ProjectedDesignation, &Transform)>()
        .iter(app.world())
        .map(|(_, transform)| transform.translation.y)
        .next()
        .expect("the channel mark must be projected");
    // Render Y is world Z. Unburied the slab would sit at 1 - 0.46 = 0.54, INSIDE the rock at
    // z 2 and z 3. Climbing puts it on the top face of the highest drawn cell above it.
    assert!(
        height > 3.0,
        "a buried channel mark must climb onto the rock covering it; it sits at y {height}, \
         which is inside that rock and invisible while every instrument still counts it"
    );
}

/// MEASURED on the real world: the face neighbour is standable for 100% of TOP-face hits and only
/// 8.5-11.8% of SIDE-face hits, because on flat ground the cell beside a block is another block.
/// Pointing at the front edge of a surface block instead of its top therefore designated nothing —
/// Wolf's "dragging might skip 2 first blocks". The fallback keeps the ledge case and fixes the
/// flat-ground case.
#[test]
fn a_side_face_hit_on_flat_ground_falls_back_to_the_cell_above() {
    let dims = Dims { x: 4, y: 4, z: 3 };
    let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let index =
        |[x, y, z]: [i32; 3]| (x + y * dims.x as i32 + z * dims.x as i32 * dims.y as i32) as usize;
    // Flat ground: every column solid at z 1, open above.
    for y in 0..dims.y as i32 {
        for x in 0..dims.x as i32 {
            tiles[index([x, y, 1])] = Tile::Solid(Material::Stone);
        }
    }
    let mirror = client_core::Mirror::from_snapshot(snapshot_with_dims(dims, tiles, vec![]))
        .expect("the flat world must build a mirror");

    let picked = [1, 1, 1];
    let east = [2, 1, 1];
    assert!(
        !client_core::is_standable(&mirror, east),
        "on flat ground the cell beside a block is another block — this is the 8.5% case"
    );
    assert_eq!(
        gui::designate::designation_target(
            &mirror,
            gui::pick::PickedCell {
                tile: picked,
                face: gui::pick::Face::East
            },
            DesignateMode::Channel
        ),
        [1, 1, 2],
        "a side-face hit whose neighbour is solid must fall back to the cell above the block"
    );
    // The ledge case Wolf's ruling exists for is NOT sacrificed: where the face neighbour IS
    // standable, it still wins over the cell above.
    let mut ledged = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    ledged[index([1, 1, 1])] = Tile::Solid(Material::Stone);
    ledged[index([1, 1, 2])] = Tile::Solid(Material::Stone);
    ledged[index([2, 1, 0])] = Tile::Solid(Material::Stone);
    let mirror = client_core::Mirror::from_snapshot(snapshot_with_dims(dims, ledged, vec![]))
        .expect("the ledge world must build a mirror");
    assert_eq!(
        gui::designate::designation_target(
            &mirror,
            gui::pick::PickedCell {
                tile: picked,
                face: gui::pick::Face::East
            },
            DesignateMode::Channel
        ),
        [2, 1, 1],
        "pointing at a wall that borders a ledge must still target that ledge"
    );
}

/// 13.9 seat runs 2 and 3: a forage drag across a step marks the ripe bushes on BOTH levels, and
/// every rect it sends is single-level, because simd's `rect_is_valid` drops a taller rect with
/// only a log line (run 3's "still refuses to mark bushes in other than initial surface").
#[test]
fn a_forage_drag_across_a_step_sends_single_level_marks_on_both_levels() {
    let anchor = [1, 1, 1];
    let release = [2, 1, 0];
    let rig = CameraRig::new(anchor);
    let anchor_cursor = rig
        .project_world_point(anchor)
        .expect("the literal anchor must project")
        * PICK_VIEWPORT.as_vec2();
    let release_cursor = rig
        .project_world_point(release)
        .expect("the literal release tile must project")
        * PICK_VIEWPORT.as_vec2();
    let dims = Dims { x: 3, y: 3, z: 3 };
    let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let index =
        |[x, y, z]: [i32; 3]| (x + y * dims.x as i32 + z * dims.x as i32 * dims.y as i32) as usize;
    tiles[index(anchor)] = Tile::Solid(Material::Stone);
    tiles[index(release)] = Tile::Solid(Material::Stone);
    let mut snapshot = snapshot_with_dims(dims, tiles, vec![]);
    snapshot.plants = vec![
        protocol::Plant {
            pos: [1, 1, 2],
            state: protocol::PlantState::Ripe,
        },
        protocol::Plant {
            pos: [2, 1, 1],
            state: protocol::PlantState::Ripe,
        },
    ];

    let mut app = live_app(snapshot).0;
    install_pick_camera(&mut app, rig, anchor_cursor);
    app.world_mut().resource_mut::<SliceLevel>().set(2);
    app.update();
    press_once(&mut app, KeyCode::Digit6);
    set_mouse(&mut app, |mouse| mouse.press(MouseButton::Left));
    app.update();
    clear_mouse(&mut app);
    app.world_mut()
        .query_filtered::<&mut Window, With<PrimaryWindow>>()
        .single_mut(app.world_mut())
        .expect("the pick harness owns one primary window")
        .set_cursor_position(Some(release_cursor));
    set_mouse(&mut app, |mouse| mouse.release(MouseButton::Left));
    app.update();
    clear_mouse(&mut app);

    let sent = queued(&app);
    let at = |z| protocol::Command::Designate {
        kind: DesignationKind::Forage,
        rect: protocol::Rect {
            min: [1, 1, z],
            max: [2, 1, z],
        },
    };
    assert_eq!(
        sent,
        vec![at(1), at(2)],
        "a forage drag across a step must mark the bush on each level"
    );
    for command in &sent {
        let protocol::Command::Designate { rect, .. } = command else {
            panic!("a forage drag sends only designations: {command:?}");
        };
        assert_eq!(
            rect.min[2], rect.max[2],
            "simd drops a rect spanning levels: {command:?}"
        );
    }
}

/// AC4's single-z rect kept a median 19.4% of a 6x6 stockpile footprint on natural ground. RULED
/// 2026-08-27 (Wolf): the standable modes follow the surface instead. Dig keeps single-z, where
/// cutting one level into a slope is the point.
#[test]
fn a_channel_drag_across_a_step_follows_the_ground_while_dig_stays_on_one_level() {
    let anchor = [1, 1, 1];
    let release = [2, 1, 0];
    let rig = CameraRig::new(anchor);
    let anchor_cursor = rig
        .project_world_point(anchor)
        .expect("the literal anchor must project")
        * PICK_VIEWPORT.as_vec2();
    let release_cursor = rig
        .project_world_point(release)
        .expect("the literal release tile must project")
        * PICK_VIEWPORT.as_vec2();
    let dims = Dims { x: 3, y: 3, z: 3 };
    let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let index =
        |[x, y, z]: [i32; 3]| (x + y * dims.x as i32 + z * dims.x as i32 * dims.y as i32) as usize;
    tiles[index(anchor)] = Tile::Solid(Material::Stone);
    tiles[index(release)] = Tile::Solid(Material::Stone);

    let drag = |key: KeyCode| {
        let mut app = live_app(snapshot_with_dims(dims, tiles.clone(), vec![])).0;
        install_pick_camera(&mut app, rig, anchor_cursor);
        app.world_mut().resource_mut::<SliceLevel>().set(2);
        app.update();
        press_once(&mut app, key);
        set_mouse(&mut app, |mouse| mouse.press(MouseButton::Left));
        app.update();
        clear_mouse(&mut app);
        app.world_mut()
            .query_filtered::<&mut Window, With<PrimaryWindow>>()
            .single_mut(app.world_mut())
            .expect("the pick harness owns one primary window")
            .set_cursor_position(Some(release_cursor));
        set_mouse(&mut app, |mouse| mouse.release(MouseButton::Left));
        app.update();
        clear_mouse(&mut app);
        queued(&app)
    };

    assert_eq!(
        drag(KeyCode::Digit2),
        vec![
            protocol::Command::Designate {
                kind: DesignationKind::Channel,
                rect: protocol::Rect {
                    min: [1, 1, 2],
                    max: [1, 1, 2]
                },
            },
            protocol::Command::Designate {
                kind: DesignationKind::Channel,
                rect: protocol::Rect {
                    min: [2, 1, 1],
                    max: [2, 1, 1]
                },
            },
        ],
        "a channel drag across a step must reach the ground at BOTH heights, not flatten to one"
    );
    assert_eq!(
        drag(KeyCode::Digit1),
        vec![protocol::Command::Designate {
            kind: DesignationKind::Dig,
            rect: protocol::Rect {
                min: [1, 1, 1],
                max: [2, 1, 1]
            },
        }],
        "dig is unchanged: one single-z rect at the anchor's level"
    );
}

/// AC9's load-bearing clause: the bar NAMES THE ACTIVE MODE. Neutering `update_designate_hint`
/// left the suite green and the bar reading its no-mode string forever.
#[test]
fn the_hint_bar_names_the_mode_that_will_commit() {
    let (mut app, _sender) = designation_app([1, 1, 1]);
    let read_hint = |app: &mut App| -> String {
        app.world_mut()
            .query_filtered::<&Text, With<DesignateHint>>()
            .single(app.world())
            .expect("the hint bar must exist")
            .0
            .clone()
    };
    assert_eq!(
        read_hint(&mut app),
        designation_hint(DesignateMode::None, false)
    );

    press_once(&mut app, KeyCode::Digit3);
    app.update();
    assert_eq!(
        read_hint(&mut app),
        designation_hint(DesignateMode::Stockpile, false),
        "the bar must name the mode the operator just selected"
    );

    set_mouse(&mut app, |mouse| mouse.press(MouseButton::Left));
    app.update();
    clear_mouse(&mut app);
    assert_eq!(
        read_hint(&mut app),
        designation_hint(DesignateMode::Stockpile, true),
        "the bar must switch to its dragging text while a drag is live"
    );
}

/// The perf log's `dirty_tiles` column, read through the SCHEDULE rather than by calling
/// `record_perf_frame` by hand.
///
/// This shape is the only one that can see the defect it exists for. `reconcile_projection` drains
/// `ProjectionWork::dirty_tiles` in `Update` and `record_perf_frame` writes the row in `Last`,
/// which Bevy always runs afterwards -- so the column read an already-emptied set and reported `0`
/// on every row of every real run, while `perf.rs`'s own tests passed because they inject
/// `FrameCounts` directly and never exercise the ordering. The assertion is on the FILE, because
/// the file is the whole point: a vehicle run is read from it after the fact.
///
/// Both directions, deliberately: an edit frame must report a non-zero count, and the steady frame
/// after it must fall back to zero rather than inherit the edit's.
#[test]
fn the_perf_row_reports_the_tiles_the_reconcile_actually_drained() {
    let path =
        std::env::temp_dir().join(format!("frostvein-perf-drained-{}.csv", std::process::id()));
    let _ = std::fs::remove_file(&path);

    let (mut app, _sender) = live_app(snapshot(
        vec![Tile::Solid(Material::Stone), Tile::Empty],
        Vec::new(),
    ));
    app.insert_resource(gui::perf::PerfLog::new(path.clone()));
    app.update();

    apply_delta(
        &mut app,
        delta(
            vec![TileChange {
                pos: [1, 0, 0],
                tile: Tile::Solid(Material::Stone),
            }],
            Vec::new(),
        ),
    );
    app.update();
    app.update();

    let written = std::fs::read_to_string(&path).expect("the perf log must be on disk");
    let _ = std::fs::remove_file(&path);
    let dirty = written
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with("frame"))
        .map(|line| {
            line.split(',')
                .nth(6)
                .expect("every row carries a dirty_tiles column")
                .to_string()
        })
        .collect::<Vec<_>>();

    assert!(
        dirty.iter().any(|tiles| tiles != "0"),
        "no row recorded the dug tile, so the summariser's edit population can never fill: {dirty:?}"
    );
    assert_eq!(
        dirty.last().map(String::as_str),
        Some("0"),
        "the steady frame after an edit must report zero, not inherit the edit's count: {dirty:?}"
    );
}

/// The walk cycle is phase-locked to ground covered, through the real wiring.
///
/// A speed-driven clip only moves the legs at roughly the right cadence; it says nothing about
/// WHERE in the cycle the dwarf is, so each tick starts at whatever phase the last one ended on
/// and the feet plant in unrelated places. That is what "not synced with movement" looked like
/// from the seat. Locking the phase to distance means a foot plants at the same point of every
/// stride however the tick interval jitters.
///
/// The expectation is derived from the DRAWN translation rather than from a literal, so this
/// cannot pass by agreeing with whatever cadence the code happens to pick.
#[test]
fn the_walk_phase_tracks_the_ground_the_dwarf_covers() {
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(7, [0, 0, 0])],
    ));
    app.update();
    app.update();

    let before = walk_phase(&mut app, 7);
    let from = projected_translation(&mut app, 7);
    assert_eq!(
        before, 0.0,
        "a dwarf that has not moved must not have advanced its walk phase"
    );

    apply_delta(&mut app, delta(Vec::new(), vec![dwarf(7, [1, 0, 0])]));
    app.update();
    app.update();

    let after = walk_phase(&mut app, 7);
    let to = projected_translation(&mut app, 7);
    let travelled_cells = (to - from).length();
    assert!(
        travelled_cells > 0.0,
        "the delta must actually have moved the dwarf, or this proves nothing"
    );

    // Render units are cells; the stride is in metres, and a cell is 1.6 m.
    let strides =
        (travelled_cells / gui::project::METRES_TO_CELLS) / gui::project::DWARF_WALK_STRIDE_METRES;
    let expected = (before + strides).fract();
    assert!(
        (after - expected).abs() < 1e-3,
        "walk phase {after} must be the ground covered ({travelled_cells} cells) over one \
         stride, which is {expected}"
    );
}

/// The lock must hold FRAME BY FRAME, and a dwarf with no delivered movement must not animate.
///
/// The first version of this waited for the blend to settle and asserted the phase stopped. It
/// failed and the CODE was right: under the headless clock the blend creeps for many frames, so
/// "settled" never arrives. The invariant worth pinning is not that he stops -- it is that phase
/// advance is always the ground covered, which covers the standing dwarf too.
#[test]
fn walk_phase_advances_only_by_the_ground_covered() {
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(7, [0, 0, 0])],
    ));
    app.update();

    // Standing: nothing delivered, so nothing moves and nothing may animate.
    let resting = (projected_translation(&mut app, 7), walk_phase(&mut app, 7));
    for frame in 0..5 {
        app.update();
        assert_eq!(
            projected_translation(&mut app, 7),
            resting.0,
            "frame {frame}: an undelivered dwarf must not move"
        );
        assert_eq!(
            walk_phase(&mut app, 7),
            resting.1,
            "frame {frame}: a dwarf standing still must not walk on the spot"
        );
    }

    // Moving: every frame's phase advance must be that frame's ground covered.
    apply_delta(&mut app, delta(Vec::new(), vec![dwarf(7, [1, 0, 0])]));
    let mut moved_frames = 0;
    let mut previous = (projected_translation(&mut app, 7), walk_phase(&mut app, 7));
    for frame in 0..10 {
        app.update();
        let now = (projected_translation(&mut app, 7), walk_phase(&mut app, 7));
        let cells = (now.0 - previous.0).length();
        let strides =
            (cells / gui::project::METRES_TO_CELLS) / gui::project::DWARF_WALK_STRIDE_METRES;
        let advanced = (now.1 - previous.1).rem_euclid(1.0);
        assert!(
            (advanced - strides.rem_euclid(1.0)).abs() < 1e-3,
            "frame {frame}: phase advanced {advanced} but the dwarf covered {cells} cells, \
             which is {strides} strides"
        );
        if cells > 0.0 {
            moved_frames += 1;
        }
        previous = now;
    }
    // Guard the guard: a run where he never moved would satisfy every assertion above vacuously.
    assert!(
        moved_frames > 0,
        "the dwarf never moved, so the locking half of this test proved nothing"
    );
}

fn walk_phase(app: &mut App, id: u32) -> f32 {
    app.world_mut()
        .query::<(&gui::project::WorldProjected, &gui::project::WalkPhase)>()
        .iter(app.world())
        .find(|(marker, _)| marker.0 == id)
        .map(|(_, phase)| phase.phase())
        .expect("the dwarf must carry a WalkPhase")
}

/// 12.2 AC5: each dwarf's tunic material follows his identity's colour, and a snapshot that gives
/// an existing id a different identity re-colours him.
///
/// The GLB scene does not spawn under `MinimalPlugins` (no `AssetServer`, so `WorldAssetRoot`
/// holds the default handle and spawns nothing), so this stands in a scene instance the way Bevy
/// would spawn one: a mesh child of each projected dwarf, carrying the GLB's material and atlas.
/// Everything from there is the production path (`reconcile` -> `ProjectedTunic` ->
/// `apply_dwarf_tunics`); the Task 4 pixel guard carries the on-model evidence.
#[test]
fn a_dwarfs_tunic_material_follows_his_identity_and_a_swap_swaps_it() {
    use bevy::image::Image;
    use bevy::prelude::ChildOf;
    use protocol::{DwarfColour, DwarfName, Identity};

    fn named(id: u32, x: i32, colour: DwarfColour) -> Entity {
        Entity {
            identity: Some(Identity {
                name: DwarfName::Durin,
                epithet: protocol::Epithet::Ironhand,
                colour,
            }),
            ..dwarf(id, [x, 0, 0])
        }
    }
    let both = |first: DwarfColour, second: DwarfColour| {
        snapshot(
            vec![Tile::Empty, Tile::Empty],
            vec![named(1, 0, first), named(2, 1, second)],
        )
    };
    let mut app = headless_app(both(DwarfColour::Red, DwarfColour::Blue));
    app.init_resource::<Assets<Image>>();
    app.update();

    // A grey atlas whose brightest tunic texel (row 9, col 0) is white, standing in for the GLB's.
    let atlas = {
        let mut data = vec![90_u8; 512 * 512 * 4];
        for texel in data.chunks_exact_mut(4) {
            texel[3] = 255;
        }
        data[(9 * 32 * 512) * 4..][..4].copy_from_slice(&[255, 255, 255, 255]);
        Image::new(
            bevy::render::render_resource::Extent3d {
                width: 512,
                height: 512,
                depth_or_array_layers: 1,
            },
            bevy::render::render_resource::TextureDimension::D2,
            data,
            bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
            bevy::asset::RenderAssetUsages::default(),
        )
    };
    let atlas = app.world_mut().resource_mut::<Assets<Image>>().add(atlas);
    let base = app
        .world_mut()
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            base_color_texture: Some(atlas),
            ..Default::default()
        });
    let dwarves: Vec<(u32, BevyEntity)> = app
        .world_mut()
        .query::<(BevyEntity, &WorldProjected)>()
        .iter(app.world())
        .filter(|(_, marker)| marker.0 == 1 || marker.0 == 2)
        .map(|(entity, marker)| (marker.0, entity))
        .collect();
    assert_eq!(dwarves.len(), 2);
    let mut meshes = Vec::new();
    for (id, dwarf_entity) in &dwarves {
        let mesh = app
            .world_mut()
            .spawn((
                Mesh3d::default(),
                MeshMaterial3d(base.clone()),
                ChildOf(*dwarf_entity),
            ))
            .id();
        meshes.push((*id, mesh));
    }
    app.update();

    let handle_of = |app: &mut App, id: u32| {
        let mesh = meshes.iter().find(|(m, _)| *m == id).unwrap().1;
        app.world()
            .get::<MeshMaterial3d<StandardMaterial>>(mesh)
            .unwrap()
            .0
            .clone()
    };
    let (red, blue) = (handle_of(&mut app, 1), handle_of(&mut app, 2));
    assert_ne!(
        red, base,
        "the GLB's material must be replaced by a tunic material"
    );
    assert_ne!(blue, base);
    assert_ne!(
        red, blue,
        "different colours must end up with different material handles"
    );
    // The handles are the RIGHT ones: the recoloured atlas's white texel is the approved hex.
    let texel = |app: &mut App, handle: &bevy::prelude::Handle<StandardMaterial>| {
        let texture = app
            .world()
            .resource::<Assets<StandardMaterial>>()
            .get(handle)
            .unwrap()
            .base_color_texture
            .clone()
            .unwrap();
        app.world()
            .resource::<Assets<Image>>()
            .get(&texture)
            .unwrap()
            .data
            .as_ref()
            .unwrap()[(9 * 32 * 512) * 4..][..3]
            .to_vec()
    };
    assert_eq!(texel(&mut app, &red), [0xB2, 0x3A, 0x34]);
    assert_eq!(texel(&mut app, &blue), [0x3C, 0x62, 0xBA]);

    // A load: the same ids, swapped identities.
    apply_snapshot(&mut app, both(DwarfColour::Blue, DwarfColour::Red));
    app.update();
    assert_eq!(
        handle_of(&mut app, 1),
        blue,
        "id 1 must take the blue tunic"
    );
    assert_eq!(handle_of(&mut app, 2), red, "id 2 must take the red tunic");
}

/// A dwarf with the wire state 12.5's clip choice reads.
fn working(
    id: u32,
    pos: [i32; 3],
    state: JobState,
    job: Option<protocol::DwarfJob>,
    carrying: Option<u32>,
) -> Entity {
    Entity {
        state,
        job,
        carrying,
        ..dwarf(id, pos)
    }
}

fn dwarf_clip_of(app: &mut App, id: u32) -> gui::project::DwarfClip {
    app.world_mut()
        .query::<(&WorldProjected, &gui::project::DwarfClip)>()
        .iter(app.world())
        .find(|(marker, _)| marker.0 == id)
        .map(|(_, clip)| *clip)
        .expect("the dwarf must carry a DwarfClip")
}

const DIG_AT_EAST: protocol::DwarfJob = protocol::DwarfJob::Dig { target: [2, 0, 0] };

/// 12.5 AC3: the clip follows the wire state alone, within the frame that ingests the delta.
#[test]
fn a_dwarfs_clip_follows_his_wire_state_walk_to_dig_to_walk_and_walk_to_carry_to_walk() {
    use gui::project::DwarfClip::{Carry, Dig, Walk};
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(7, [0, 0, 0])],
    ));
    app.update();
    assert_eq!(dwarf_clip_of(&mut app, 7), Walk);

    let steps = [
        (JobState::Work, Some(DIG_AT_EAST), None, Dig),
        (JobState::Walk, Some(DIG_AT_EAST), None, Walk),
        (
            JobState::Walk,
            Some(protocol::DwarfJob::Haul),
            Some(70),
            Carry,
        ),
        (
            JobState::Work,
            Some(protocol::DwarfJob::Haul),
            Some(70),
            Carry,
        ),
        (JobState::Idle, None, None, Walk),
    ];
    for (tick, (state, job, carrying, expected)) in steps.into_iter().enumerate() {
        apply_delta(
            &mut app,
            delta_at(
                tick as u64 + 1,
                Vec::new(),
                vec![working(7, [0, 0, 0], state, job, carrying)],
            ),
        );
        app.update();
        assert_eq!(
            dwarf_clip_of(&mut app, 7),
            expected,
            "{state:?} with job {job:?} carrying {carrying:?}"
        );
    }
}

/// The precedence AC3 states: a dwarf who is digging while the wire also says he carries a stone
/// swings. This is the case that tells `Dig`-first from `Carry`-first.
#[test]
fn digging_outranks_carrying_in_the_clip_choice() {
    use gui::project::{DwarfClip, dwarf_clip};
    let both = working(1, [0, 0, 0], JobState::Work, Some(DIG_AT_EAST), Some(9));
    assert_eq!(dwarf_clip(&both), DwarfClip::Dig);
    let channel = working(
        1,
        [0, 0, 0],
        JobState::Work,
        Some(protocol::DwarfJob::Channel { target: [0, 0, 0] }),
        Some(9),
    );
    assert_eq!(dwarf_clip(&channel), DwarfClip::Dig);
    // A dig job that is still being walked to, and a haul's pick-up `work`, are not swings.
    let walking = working(1, [0, 0, 0], JobState::Walk, Some(DIG_AT_EAST), None);
    assert_eq!(dwarf_clip(&walking), DwarfClip::Walk);
    let stooping = working(
        1,
        [0, 0, 0],
        JobState::Work,
        Some(protocol::DwarfJob::Haul),
        None,
    );
    assert_eq!(dwarf_clip(&stooping), DwarfClip::Walk);
    let clearing_miner = working(
        1,
        [0, 0, 0],
        JobState::Work,
        Some(protocol::DwarfJob::Haul),
        Some(9),
    );
    assert_eq!(dwarf_clip(&clearing_miner), DwarfClip::Carry);
}

fn dig_phase_of(app: &mut App, id: u32) -> gui::project::DigPhase {
    app.world_mut()
        .query::<(&WorldProjected, &gui::project::DigPhase)>()
        .iter(app.world())
        .find(|(marker, _)| marker.0 == id)
        .map(|(_, phase)| *phase)
        .expect("the dwarf must carry a DigPhase")
}

fn tick_factor(app: &App) -> f32 {
    app.world().resource::<gui::blend::TickClock>().factor()
}

fn virtual_seconds(app: &App) -> f32 {
    app.world().resource::<bevy::time::Time>().elapsed_secs()
}

fn digging(id: u32) -> Entity {
    working(id, [0, 0, 0], JobState::Work, Some(DIG_AT_EAST), None)
}

/// 12.5 AC4: the swing is timed in delivered ticks. One work run (five ticks) sweeps the phase
/// from 0 to 1; a world that stops delivering ticks holds it; a snapshot restarts it.
#[test]
fn the_dig_phase_runs_on_delivered_ticks_and_holds_when_the_ticks_repeat() {
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(7, [0, 0, 0])],
    ));
    // Wall/virtual time ADVANCES every frame, so an implementation that reads it cannot hold
    // still across the repeated-tick frames below.
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    app.update();

    // Ticks n..n+4 of one work run, entered at n = 10. Each is followed by enough frames to
    // saturate the blend, so the phase is exactly (tick - n + 1) / 5.
    let n = 10;
    let mut seen = Vec::new();
    for offset in 0..5_u64 {
        apply_delta(&mut app, delta_at(n + offset, Vec::new(), vec![digging(7)]));
        app.update();
        let fresh = dig_phase_of(&mut app, 7);
        assert_eq!(fresh.entered, n, "he entered work at tick {n}");
        let expected_fresh = (offset as f32 + tick_factor(&app)) / 5.0;
        assert!(
            (fresh.phase - expected_fresh).abs() < 1e-5,
            "tick +{offset}: phase {} but ticks and factor give {expected_fresh}",
            fresh.phase
        );
        for _ in 0..8 {
            app.update();
        }
        let settled = dig_phase_of(&mut app, 7);
        let expected_settled = ((offset as f32 + 1.0) / 5.0).rem_euclid(1.0);
        assert!(
            (settled.phase - expected_settled).abs() < 1e-5,
            "tick +{offset} settled at {} not {expected_settled}",
            settled.phase
        );
        seen.push(fresh.phase);
    }
    assert!(
        seen[0] < 0.2,
        "the swing starts at the bottom of the cycle: {seen:?}"
    );
    assert!(seen[4] >= 0.8, "and ends at the top of it: {seen:?}");

    // Pause: the same tick delivered again and again while the clock keeps running.
    let held = dig_phase_of(&mut app, 7).phase;
    let before = virtual_seconds(&app);
    for _ in 0..6 {
        apply_delta(&mut app, delta_at(n + 4, Vec::new(), vec![digging(7)]));
        app.update();
        assert_eq!(
            dig_phase_of(&mut app, 7).phase,
            held,
            "a repeated tick must not move the swing"
        );
    }
    assert!(
        virtual_seconds(&app) - before > 0.5,
        "time must have advanced across the held frames, or this proved nothing"
    );

    // A snapshot restarts the swing at the snapshot's own tick.
    let mut restart = snapshot(vec![Tile::Empty, Tile::Empty], vec![digging(7)]);
    restart.tick = 40;
    apply_snapshot(&mut app, restart);
    app.update();
    let after = dig_phase_of(&mut app, 7);
    assert_eq!(after.entered, 40, "a snapshot resets every entered tick");
    assert!((after.phase - tick_factor(&app) / 5.0).abs() < 1e-5);
}

/// 12.8 Task 0.2: a cut swings once per 10 delivered ticks (5 chops in a 50-tick cut), a dig once per
/// 5. Five ticks in, a dig has wrapped its whole swing and a cut is half way through its own.
#[test]
fn a_cut_swing_advances_at_half_the_rate_of_a_dig_swing() {
    let settled_after_five_ticks = |job: protocol::DwarfJob| {
        let mut app = headless_app(snapshot(
            vec![Tile::Empty, Tile::Empty],
            vec![dwarf(7, [0, 0, 0])],
        ));
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            100,
        )));
        app.update();
        for offset in 0..4_u64 {
            let at = working(7, [0, 0, 0], JobState::Work, Some(job), None);
            apply_delta(&mut app, delta_at(10 + offset, Vec::new(), vec![at]));
            app.update();
        }
        let at = working(7, [0, 0, 0], JobState::Work, Some(job), None);
        apply_delta(&mut app, delta_at(14, Vec::new(), vec![at]));
        for _ in 0..9 {
            app.update();
        }
        dig_phase_of(&mut app, 7).phase
    };
    let dig = settled_after_five_ticks(DIG_AT_EAST);
    let cut = settled_after_five_ticks(protocol::DwarfJob::Cut { target: [1, 0, 0] });
    assert!(
        !(1e-5..=1.0 - 1e-5).contains(&dig),
        "a dig wraps at 5 ticks: {dig}"
    );
    assert!(
        (cut - 0.5).abs() < 1e-5,
        "a cut is half way at 5 ticks: {cut}"
    );
}

fn drawn_rotation(app: &mut App, id: u32) -> bevy::prelude::Quat {
    app.world_mut()
        .query::<(&WorldProjected, &Transform)>()
        .iter(app.world())
        .find_map(|(marker, transform)| (marker.0 == id).then_some(transform.rotation))
        .expect("the dwarf must have a projection")
}

/// 12.5 AC6: a dwarf working a dig faces his target, a channel leaves his heading alone, and his
/// next step goes back to facing the way he walks.
#[test]
fn a_digging_dwarf_faces_his_target_and_a_channel_keeps_his_heading() {
    use bevy::prelude::Quat;
    use std::f32::consts::FRAC_PI_2;
    // Wire +x is render +x, and the model faces render -Z: so west is +90 degrees of yaw, east
    // -90, and wire +y (render -Z) is the rest orientation. Written as plain angles on purpose.
    let west = Quat::from_rotation_y(FRAC_PI_2);
    let east = Quat::from_rotation_y(-FRAC_PI_2);
    let north = Quat::IDENTITY;
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 4, y: 4, z: 1 },
        vec![Tile::Empty; 16],
        vec![dwarf(7, [1, 1, 0])],
    ));
    // Each step is given time to be WALKED: the dig facing waits until he is drawn at his cell
    // (see `a_dwarf_still_walking_in_does_not_swing_or_turn_until_he_is_drawn_at_his_cell`).
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    app.update();
    let step = |app: &mut App, tick: u64, entity: Entity, expected: Quat, what: &str| {
        apply_delta(app, delta_at(tick, Vec::new(), vec![entity]));
        for _ in 0..20 {
            app.update();
        }
        let drawn = drawn_rotation(app, 7);
        assert!(
            drawn.dot(expected).abs() > 1.0 - 1e-5,
            "{what}: drew {drawn:?}, wanted {expected:?}"
        );
    };
    step(&mut app, 1, dwarf(7, [0, 1, 0]), west, "walking west");
    let channel = protocol::DwarfJob::Channel { target: [0, 1, 0] };
    step(
        &mut app,
        2,
        working(7, [0, 1, 0], JobState::Work, Some(channel), None),
        west,
        "a channel aimed at his own cell has no direction and keeps his heading",
    );
    let dig_east = protocol::DwarfJob::Dig { target: [1, 1, 0] };
    step(
        &mut app,
        3,
        working(7, [0, 1, 0], JobState::Work, Some(dig_east), None),
        east,
        "a dig to his east faces east",
    );
    step(
        &mut app,
        4,
        dwarf(7, [0, 2, 0]),
        north,
        "his next step resumes walking facing",
    );
}

/// 12.9 AC13: a channel is worked from the next tile, so a channelling miner faces the target cell
/// like a digging one does.
#[test]
fn a_channelling_miner_faces_the_target_cell() {
    use bevy::prelude::Quat;
    use std::f32::consts::FRAC_PI_2;
    let west = Quat::from_rotation_y(FRAC_PI_2);
    let east = Quat::from_rotation_y(-FRAC_PI_2);
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 4, y: 4, z: 1 },
        vec![Tile::Empty; 16],
        vec![dwarf(7, [1, 1, 0])],
    ));
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    app.update();
    // He steps west to [0,1,0] and channels the cell to his east.
    let channel_east = protocol::DwarfJob::Channel { target: [1, 1, 0] };
    apply_delta(
        &mut app,
        delta_at(
            1,
            Vec::new(),
            vec![working(
                7,
                [0, 1, 0],
                JobState::Work,
                Some(channel_east),
                None,
            )],
        ),
    );
    for _ in 0..20 {
        app.update();
    }
    let drawn = drawn_rotation(&mut app, 7);
    assert!(
        drawn.dot(east).abs() > 1.0 - 1e-5,
        "a channelling miner faces his target (east), drew {drawn:?}, not west {west:?}"
    );
}

/// Wolf at the 12.5 seat: "digging starts now when dwarf is still moving to place.. should
/// probably stop first and then start digging". The wire says `work` on the tick he reaches the
/// cell, but the client walks him there at `DWARF_WALK_CELLS_PER_SECOND`, so his drawn body
/// arrives about a second later. Until it does he keeps walking -- `Walk` and his walking heading
/// -- and only then turns to the rock and swings.
#[test]
fn a_dwarf_still_walking_in_does_not_swing_or_turn_until_he_is_drawn_at_his_cell() {
    use bevy::prelude::Quat;
    use gui::project::DwarfClip::{Dig, Walk};
    use std::f32::consts::FRAC_PI_2;
    let west = Quat::from_rotation_y(FRAC_PI_2);
    let north = Quat::IDENTITY;
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 4, y: 4, z: 1 },
        vec![Tile::Empty; 16],
        vec![dwarf(7, [1, 1, 0])],
    ));
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    app.update();

    // He steps west into [0,1,0] and the same delta says he is already digging the tile north.
    let dig_north = protocol::DwarfJob::Dig { target: [0, 2, 0] };
    apply_delta(
        &mut app,
        delta_at(
            1,
            Vec::new(),
            vec![working(7, [0, 1, 0], JobState::Work, Some(dig_north), None)],
        ),
    );
    app.update();
    assert_eq!(
        dwarf_clip_of(&mut app, 7),
        Walk,
        "still walking in: no swing yet"
    );
    let drawn = drawn_rotation(&mut app, 7);
    assert!(
        drawn.dot(west).abs() > 1.0 - 1e-5,
        "still walking in: he faces the way he walks, drew {drawn:?}"
    );

    // One cell at 0.9 cells/s is about 1.1 s; 20 frames of 100 ms is well past it.
    for _ in 0..20 {
        app.update();
    }
    assert_eq!(
        dwarf_clip_of(&mut app, 7),
        Dig,
        "drawn at his cell: he swings"
    );
    let drawn = drawn_rotation(&mut app, 7);
    assert!(
        drawn.dot(north).abs() > 1.0 - 1e-5,
        "drawn at his cell: he faces the rock, drew {drawn:?}"
    );
}

/// Wolf at the 12.5 seat: "hauler when dropping cargo walks into it ..so also it should stop
/// before dropping". The sim drops the stone on the tick it is delivered, while the client is
/// still walking him onto that cell; so he keeps holding it, and keeps `Carry`, until his drawn
/// body is there, and only then puts it down.
#[test]
fn a_hauler_keeps_his_stone_until_he_is_drawn_at_the_cell_he_drops_it_on() {
    use bevy::prelude::ChildOf;
    use gui::project::DwarfClip::{Carry, Walk};
    let mut start = snapshot_with_dims(
        Dims { x: 4, y: 1, z: 1 },
        vec![Tile::Empty; 4],
        vec![dwarf(7, [0, 0, 0])],
    );
    start.items = vec![Item {
        id: 70,
        pos: [0, 0, 0],
        kind: protocol::ItemKind::Stone,
        count: 1,
    }];
    let mut app = headless_app(start);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    app.update();
    let with_item = |tick: u64, entity: Entity, at: [i32; 3]| Delta {
        items: vec![Item {
            id: 70,
            pos: at,
            kind: protocol::ItemKind::Stone,
            count: 1,
        }],
        goals: Vec::new(),
        ..delta_at(tick, Vec::new(), vec![entity])
    };
    let parent_of_stone = |app: &mut App| {
        app.world_mut()
            .query::<(&ProjectedItem, Option<&ChildOf>)>()
            .iter(app.world())
            .find(|(item, _)| item.0 == 70)
            .map(|(_, parent)| parent.is_some())
            .expect("the stone must be projected")
    };
    let stone_translation = |app: &mut App| {
        app.world_mut()
            .query::<(&ProjectedItem, &Transform)>()
            .iter(app.world())
            .find(|(item, _)| item.0 == 70)
            .map(|(_, transform)| transform.translation)
            .expect("the stone must be projected")
    };

    // He picks it up where he stands.
    let hauling = working(
        7,
        [0, 0, 0],
        JobState::Walk,
        Some(protocol::DwarfJob::Haul),
        Some(70),
    );
    apply_delta(&mut app, with_item(1, hauling, [0, 0, 0]));
    for _ in 0..5 {
        app.update();
    }
    assert!(parent_of_stone(&mut app), "he holds it");

    // One step east, and the same delta says it is delivered on that cell.
    apply_delta(&mut app, with_item(2, dwarf(7, [1, 0, 0]), [1, 0, 0]));
    app.update();
    assert!(
        parent_of_stone(&mut app),
        "still walking onto the cell: he still holds it"
    );
    assert_eq!(dwarf_clip_of(&mut app, 7), Carry, "and still carries it");

    // One cell at 0.9 cells/s is about 1.1 s; 20 frames of 100 ms is well past it.
    for _ in 0..20 {
        app.update();
    }
    assert!(
        !parent_of_stone(&mut app),
        "drawn at the cell: he has put it down"
    );
    assert_eq!(
        stone_translation(&mut app),
        world_to_render([1, 0, 0]) + Vec3::new(0.0, gui::appearance::STONE_ITEM_DROP, 0.0)
    );
    assert_eq!(dwarf_clip_of(&mut app, 7), Walk, "and walks empty-handed");
}

/// #164 effect 1: the sim picks the stone up on the tick he reaches its cell, while the client
/// is still walking him there; the stone must stay on the ground until his drawn body arrives.
#[test]
fn a_hauler_does_not_pick_up_his_stone_until_he_is_drawn_at_its_cell() {
    use bevy::prelude::ChildOf;
    let mut start = snapshot_with_dims(
        Dims { x: 4, y: 1, z: 1 },
        vec![Tile::Empty; 4],
        vec![dwarf(7, [0, 0, 0])],
    );
    start.items = vec![Item {
        id: 70,
        pos: [1, 0, 0],
        kind: protocol::ItemKind::Stone,
        count: 1,
    }];
    let mut app = headless_app(start);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    app.update();
    let held = |app: &mut App| {
        app.world_mut()
            .query::<(&ProjectedItem, Option<&ChildOf>)>()
            .iter(app.world())
            .find(|(item, _)| item.0 == 70)
            .map(|(_, parent)| parent.is_some())
            .expect("the stone must be projected")
    };
    // One step east onto the stone's cell, and the same delta says he has picked it up.
    let hauling = working(
        7,
        [1, 0, 0],
        JobState::Walk,
        Some(protocol::DwarfJob::Haul),
        Some(70),
    );
    apply_delta(
        &mut app,
        Delta {
            items: vec![Item {
                id: 70,
                pos: [1, 0, 0],
                kind: protocol::ItemKind::Stone,
                count: 1,
            }],
            goals: Vec::new(),
            ..delta_at(1, Vec::new(), vec![hauling])
        },
    );
    app.update();
    assert!(
        !held(&mut app),
        "still walking onto the stone's cell: it is not in his hands yet"
    );
    // One cell at 0.9 cells/s is about 1.1 s; 20 frames of 100 ms is well past it.
    for _ in 0..20 {
        app.update();
    }
    assert!(held(&mut app), "drawn at the cell: he holds it");
}

/// #164 at Fast: a whole 50-tick work run lasts one second of wall time, so the drawn walker has to
/// keep pace with the sim speed or he reaches his cell after the work is over.
#[test]
fn a_dwarf_walking_in_at_fast_reaches_his_work_clip_within_the_run() {
    use gui::project::DwarfClip::Dig;
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 4, y: 4, z: 1 },
        vec![Tile::Empty; 16],
        vec![dwarf(7, [1, 1, 0])],
    ));
    // Fast delivers a tick every 20 ms.
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        20,
    )));
    app.update();
    let dig_north = protocol::DwarfJob::Dig { target: [0, 2, 0] };
    let mut reached = false;
    for tick in 1..=50 {
        let delta = Delta {
            speed: Speed::Fast,
            goals: Vec::new(),
            ..delta_at(
                tick,
                Vec::new(),
                vec![working(7, [0, 1, 0], JobState::Work, Some(dig_north), None)],
            )
        };
        apply_delta(&mut app, delta);
        app.update();
        reached |= dwarf_clip_of(&mut app, 7) == Dig;
    }
    assert!(reached, "never reached the Dig clip within the 50-tick run");
}

/// 12.5 AC7: while a dwarf carries a stone, it is his child at `CARRY_OFFSET`, whatever the blend
/// does each frame; the delta that clears it puts it back on its cell.
#[test]
fn a_carried_stone_is_the_dwarfs_child_at_the_carry_offset_until_he_lets_go() {
    use bevy::prelude::ChildOf;
    let mut start = snapshot_with_dims(
        Dims { x: 4, y: 1, z: 1 },
        vec![Tile::Empty; 4],
        vec![dwarf(7, [0, 0, 0])],
    );
    start.items = vec![Item {
        id: 70,
        pos: [0, 0, 0],
        kind: protocol::ItemKind::Stone,
        count: 1,
    }];
    let mut app = headless_app(start);
    // Real frame time, so the drop below can be WALKED: a delivered stone stays in his hands
    // until he is drawn on its cell (`a_hauler_keeps_his_stone_until_...`).
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    app.update();

    let with_item = |tick: u64, entity: Entity, at: [i32; 3]| Delta {
        items: vec![Item {
            id: 70,
            pos: at,
            kind: protocol::ItemKind::Stone,
            count: 1,
        }],
        goals: Vec::new(),
        ..delta_at(tick, Vec::new(), vec![entity])
    };
    let stone = |app: &mut App| {
        let mut query = app
            .world_mut()
            .query::<(BevyEntity, &ProjectedItem, &Transform, Option<&ChildOf>)>();
        let (_, _, transform, parent) = query
            .iter(app.world())
            .find(|(_, item, _, _)| item.0 == 70)
            .expect("the stone must be projected");
        (*transform, parent.map(|parent| parent.0))
    };
    let dwarf_entity = |app: &mut App| {
        app.world_mut()
            .query::<(BevyEntity, &WorldProjected, &gui::project::WalkPhase)>()
            .iter(app.world())
            .find(|(_, marker, _)| marker.0 == 7)
            .map(|(entity, _, _)| entity)
            .expect("the dwarf is projected")
    };

    // He picks it up and walks: several frames, so the blend has written over the spawn and a
    // blend that forgets to skip a carried stone would have moved it to a cell by now.
    apply_delta(
        &mut app,
        with_item(
            1,
            working(
                7,
                [1, 0, 0],
                JobState::Walk,
                Some(protocol::DwarfJob::Haul),
                Some(70),
            ),
            [1, 0, 0],
        ),
    );
    // One cell at 0.9 cells/s is about 1.1 s: he is drawn on the stone's cell, and so holds it,
    // only after 12 frames of 100 ms.
    for _ in 0..20 {
        app.update();
    }
    let (held, parent) = stone(&mut app);
    let dwarf_entity = dwarf_entity(&mut app);
    assert_eq!(parent, Some(dwarf_entity), "a carried stone is his child");
    assert_eq!(held.translation, gui::appearance::CARRY_OFFSET);
    // The dwarf is drawn at 0.625 cells per metre and a child inherits that, so the stone's own
    // scale is divided by it to keep the DRAWN size at the rubble scale.
    let dwarf_scale = app.world().get::<Transform>(dwarf_entity).unwrap().scale;
    assert!(
        ((held.scale * dwarf_scale).x - gui::appearance::STONE_ITEM_SCALE).abs() < 1e-6,
        "the carried stone must still be drawn at the rubble size, not {:?} of his",
        held.scale
    );

    // He drops it two cells on.
    apply_delta(&mut app, with_item(2, dwarf(7, [2, 0, 0]), [2, 0, 0]));
    // Two cells at 0.9 cells/s is about 2.2 s; 30 frames of 100 ms is past it.
    for _ in 0..30 {
        app.update();
    }
    let (dropped, parent) = stone(&mut app);
    assert_eq!(parent, None, "a released stone is nobody's child");
    assert_eq!(
        dropped.translation,
        world_to_render([2, 0, 0]) + Vec3::new(0.0, gui::appearance::STONE_ITEM_DROP, 0.0)
    );
    assert_eq!(
        dropped.scale,
        Vec3::splat(gui::appearance::STONE_ITEM_SCALE)
    );
    app.update();
    assert_eq!(stone(&mut app).0.translation, dropped.translation);
}

/// 12.9 AC14 fixture: dwarf 7 stands on [0,0,0] of a 4x1 strip and stone 70 lies on [1,0,0], one
/// tile away. Frames are 100 ms, so the 0.3 s lift and set-down span a few of them.
fn reach_app() -> App {
    let mut start = snapshot_with_dims(
        Dims { x: 4, y: 1, z: 1 },
        vec![Tile::Empty; 4],
        vec![dwarf(7, [0, 0, 0])],
    );
    start.items = vec![Item {
        id: 70,
        pos: [1, 0, 0],
        kind: protocol::ItemKind::Stone,
        count: 1,
    }];
    let mut app = headless_app(start);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    app.update();
    app
}

/// The stone's local-or-world translation and whether it has a parent.
fn stone_70(app: &mut App) -> (Vec3, bool) {
    use bevy::prelude::ChildOf;
    app.world_mut()
        .query::<(&ProjectedItem, &Transform, Option<&ChildOf>)>()
        .iter(app.world())
        .find(|(item, _, _)| item.0 == 70)
        .map(|(_, transform, parent)| (transform.translation, parent.is_some()))
        .expect("the stone must be projected")
}

fn stone_70_at(tick: u64, entity: Entity, at: [i32; 3]) -> Delta {
    Delta {
        items: vec![Item {
            id: 70,
            pos: at,
            kind: protocol::ItemKind::Stone,
            count: 1,
        }],
        goals: Vec::new(),
        ..delta_at(tick, Vec::new(), vec![entity])
    }
}

fn hauling_70(at: [i32; 3]) -> Entity {
    working(
        7,
        at,
        JobState::Walk,
        Some(protocol::DwarfJob::Haul),
        Some(70),
    )
}

/// 12.9 AC14 hold (seat pass 1: "logs are pushed before dwarf instead of carrying"): the stone
/// two tiles off is put in his hands by the wire while his drawn body is still walking in; the wire
/// moves it to his tile, but it stays drawn on its own cell until he is drawn there and parents it.
#[test]
fn a_stone_the_wire_puts_in_his_hands_holds_its_cell_while_the_hauler_walks_in() {
    let mut start = snapshot_with_dims(
        Dims { x: 4, y: 1, z: 1 },
        vec![Tile::Empty; 4],
        vec![dwarf(7, [0, 0, 0])],
    );
    start.items = vec![Item {
        id: 70,
        pos: [2, 0, 0],
        kind: protocol::ItemKind::Stone,
        count: 1,
    }];
    let mut app = headless_app(start);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    app.update();
    let cell = world_to_render([2, 0, 0]) + Vec3::new(0.0, gui::appearance::STONE_ITEM_DROP, 0.0);
    // The wire: he is on [1,0,0] and holds the stone, which therefore reads [1,0,0] too.
    apply_delta(&mut app, stone_70_at(1, hauling_70([1, 0, 0]), [1, 0, 0]));
    for frame in 0..5 {
        app.update();
        let (at, parented) = stone_70(&mut app);
        assert!(!parented, "frame {frame}: he is still walking in");
        assert_eq!(at, cell, "frame {frame}: the stone slid off its own cell");
    }
    // He arrives (1.1 s) and takes it.
    for _ in 0..20 {
        app.update();
    }
    assert!(stone_70(&mut app).1, "drawn at the cell: he holds it");
}

/// 12.9 AC14 rise: picked up from the next tile, the stone rises from its cell to his hands over a
/// short lift instead of jumping there.
#[test]
fn a_stone_picked_up_from_the_next_tile_rises_to_his_hands_over_a_lift() {
    let mut app = reach_app();
    let cell = world_to_render([1, 0, 0]) + Vec3::new(0.0, gui::appearance::STONE_ITEM_DROP, 0.0);
    apply_delta(&mut app, stone_70_at(1, hauling_70([0, 0, 0]), [0, 0, 0]));
    let carry = gui::appearance::CARRY_OFFSET;
    let mut seen = Vec::new();
    for _ in 0..8 {
        app.update();
        let (at, parented) = stone_70(&mut app);
        assert!(parented, "he is drawn at his cell: it is in his hands");
        seen.push(at);
    }
    assert_ne!(
        seen[0], carry,
        "the first frame of the lift is the end of it"
    );
    assert_ne!(seen[0], cell, "the lift made no progress at all");
    let intermediate = seen.iter().filter(|at| **at != carry).count();
    assert!(intermediate >= 2, "the lift took {intermediate} frames");
    for pair in seen.windows(2) {
        assert!(
            pair[1].distance(carry) <= pair[0].distance(carry) + 1e-6,
            "the lift went backwards: {seen:?}"
        );
    }
    assert_eq!(*seen.last().unwrap(), carry, "and it arrives at his hands");
}

/// 12.9 AC14 set-down: released onto the next tile, the stone moves from his hands down to its
/// cell over a short set-down. It is never on the cell in the first frame.
#[test]
fn a_stone_released_onto_the_next_tile_is_set_down_over_a_lift() {
    let mut app = reach_app();
    apply_delta(&mut app, stone_70_at(1, hauling_70([0, 0, 0]), [0, 0, 0]));
    for _ in 0..8 {
        app.update();
    }
    assert!(stone_70(&mut app).1 && stone_70(&mut app).0 == gui::appearance::CARRY_OFFSET);

    let cell = world_to_render([1, 0, 0]) + Vec3::new(0.0, gui::appearance::STONE_ITEM_DROP, 0.0);
    apply_delta(&mut app, stone_70_at(2, dwarf(7, [0, 0, 0]), [1, 0, 0]));
    let mut seen = Vec::new();
    for _ in 0..8 {
        app.update();
        let (at, parented) = stone_70(&mut app);
        assert!(!parented, "a released stone is nobody's child");
        seen.push(at);
    }
    assert_ne!(seen[0], cell, "the set-down is a one-frame snap");
    let on_the_way = seen.iter().filter(|at| **at != cell).count();
    assert!(on_the_way >= 2, "the set-down took {on_the_way} frames");
    for pair in seen.windows(2) {
        assert!(
            pair[1].distance(cell) <= pair[0].distance(cell) + 1e-6,
            "the set-down went backwards: {seen:?}"
        );
    }
    assert_eq!(*seen.last().unwrap(), cell, "and it arrives on the cell");
}

// ---------------------------------------------------------------------------------------------
// 12.7 Timber: the cut mode, the cut mark, wood, and the woodcutter's clip.
// ---------------------------------------------------------------------------------------------

/// A 3x3x3 world with one tree: a stone ground cell at [1,1,1] and a trunk standing on it at
/// [1,1,2]. The cursor is aimed at `cursor_at`, and the slice sits at `slice`, so slice 1 hides the
/// trunk and a drag there picks the GROUND at the tree's foot.
fn tree_app(
    cursor_at: [i32; 3],
    slice: i32,
) -> (
    App,
    std::sync::mpsc::SyncSender<anyhow::Result<WireMessage>>,
) {
    let rig = CameraRig::new(cursor_at);
    let cursor = rig
        .project_world_point(cursor_at)
        .expect("the cursor tile must project")
        * PICK_VIEWPORT.as_vec2();
    let dims = Dims { x: 3, y: 3, z: 3 };
    let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let index =
        |[x, y, z]: [i32; 3]| (x + y * dims.x as i32 + z * dims.x as i32 * dims.y as i32) as usize;
    tiles[index([1, 1, 1])] = Tile::Solid(Material::Stone);
    tiles[index([1, 1, 2])] = Tile::Solid(Material::TreeTrunk);
    let (mut app, sender) = live_app(snapshot_with_dims(dims, tiles, vec![]));
    install_pick_camera(&mut app, rig, cursor);
    app.world_mut().resource_mut::<SliceLevel>().set(slice);
    app.update();
    (app, sender)
}

fn at_cell(tile: [i32; 3]) -> protocol::Rect {
    protocol::Rect {
        min: tile,
        max: tile,
    }
}

/// 12.7 AC8: a `5` drag over a trunk is ONE `designate cut`, at the trunk's own level.
#[test]
fn a_cut_drag_over_a_trunk_writes_one_designate_cut_at_the_trunks_level() {
    let (mut app, _sender) = tree_app([1, 1, 2], 2);
    assert_eq!(
        app.world().resource::<PickedTile>().0.map(|cell| cell.tile),
        Some([1, 1, 2]),
        "this test's expectations are written for a hit on the trunk itself"
    );
    drag_one_tile(&mut app, KeyCode::Digit5);
    assert_eq!(
        queued(&app),
        vec![protocol::Command::Designate {
            kind: DesignationKind::Cut,
            rect: at_cell([1, 1, 2]),
        }]
    );
    let wire = serde_json::to_string(&queued(&app)[0]).unwrap();
    assert!(wire.contains(r#""kind":"cut""#), "{wire}");
}

/// 12.7 AC8: a drag that lands on the ground at a tree's foot is sent one level up, which is the
/// trunk's base. Without it the rect sits one below every trunk and marks nothing.
#[test]
fn a_cut_drag_at_a_trees_foot_writes_it_one_level_up() {
    let (mut app, _sender) = tree_app([1, 1, 1], 1);
    assert_eq!(
        app.world().resource::<PickedTile>().0.map(|cell| cell.tile),
        Some([1, 1, 1]),
        "with the trunk sliced away the ray lands on the ground"
    );
    drag_one_tile(&mut app, KeyCode::Digit5);
    assert_eq!(
        queued(&app),
        vec![protocol::Command::Designate {
            kind: DesignationKind::Cut,
            rect: at_cell([1, 1, 2]),
        }]
    );
}

/// 12.7 AC8: `4` at a tree's foot cancels a rect that holds the trunk's base, or a clear drag
/// aimed at the surface could never reach a cut mark.
#[test]
fn a_clear_drag_at_a_trees_foot_writes_a_cancel_that_holds_the_base() {
    let (mut app, _sender) = tree_app([1, 1, 1], 1);
    drag_one_tile(&mut app, KeyCode::Digit4);
    let commands = queued(&app);
    assert_eq!(
        commands.first(),
        Some(&protocol::Command::CancelDesignation {
            rect: at_cell([1, 1, 1])
        }),
        "the dig half of clear is unchanged"
    );
    assert_eq!(
        commands.last(),
        Some(&protocol::Command::CancelDesignation {
            rect: at_cell([1, 1, 2])
        }),
        "the last cancel must hold the trunk's base: {commands:?}"
    );
}

/// 12.7 AC8: a cut mark projects at the trunk's base, flat on the ground, in the cut colour and
/// not the dig colour.
#[test]
fn a_cut_mark_projects_at_the_base_with_the_cut_material() {
    let dims = Dims { x: 2, y: 1, z: 2 };
    let mut initial = snapshot_with_dims(
        dims,
        vec![
            Tile::Solid(Material::Stone),
            Tile::Empty,
            Tile::Solid(Material::TreeTrunk),
            Tile::Empty,
        ],
        Vec::new(),
    );
    initial.designations = vec![Designation {
        pos: [0, 0, 1],
        kind: DesignationKind::Cut,
    }];
    let mut app = headless_app(initial);
    app.update();

    let (transform, handle) = app
        .world_mut()
        .query::<(
            &ProjectedDesignation,
            &Transform,
            &MeshMaterial3d<StandardMaterial>,
        )>()
        .iter(app.world())
        .find(|(mark, _, _)| mark.0 == [0, 0, 1])
        .map(|(_, transform, material)| (*transform, material.0.clone()))
        .expect("the cut mark must project");
    // The base cell is [0,0,1]; its floor is the ground's top face at render y 0.54.
    assert!(
        (transform.translation.y - 0.54).abs() < 1e-6,
        "a cut slab rests on the ground at the trunk's foot; got {}",
        transform.translation.y
    );
    assert!((transform.scale.x - 0.94).abs() < 1e-6);
    let drawn = app
        .world()
        .resource::<Assets<StandardMaterial>>()
        .get(&handle)
        .expect("the mark's material must resolve")
        .base_color
        .to_srgba()
        .to_u8_array_no_alpha();
    assert_eq!(drawn, [30, 190, 150], "the cut mark wears the cut colour");
    assert_ne!(drawn, [56, 132, 250], "and not the dig blue it borrowed");
}

fn projected_item_pose(
    app: &mut App,
    id: u32,
) -> (Transform, bevy::prelude::Handle<StandardMaterial>) {
    app.world_mut()
        .query::<(
            &ProjectedItem,
            &Transform,
            &MeshMaterial3d<StandardMaterial>,
        )>()
        .iter(app.world())
        .find(|(item, _, _)| item.0 == id)
        .map(|(_, transform, material)| (*transform, material.0.clone()))
        .expect("the item must be projected")
}

fn material_rgb(app: &App, handle: &bevy::prelude::Handle<StandardMaterial>) -> [u8; 3] {
    app.world()
        .resource::<Assets<StandardMaterial>>()
        .get(handle)
        .expect("the item's material must resolve")
        .base_color
        .to_srgba()
        .to_u8_array_no_alpha()
}

/// 12.7 AC9: a wood item is a log (long in x, hand-written metres-of-cell literals) in a wood
/// colour resting on the floor; a stone beside it is still the 0.4 cube in stone.
#[test]
fn a_wood_item_projects_as_a_log_and_a_stone_still_as_a_stone() {
    let mut start = snapshot_with_dims(
        Dims { x: 2, y: 1, z: 1 },
        vec![Tile::Empty, Tile::Empty],
        Vec::new(),
    );
    start.items = vec![
        Item {
            id: 1,
            pos: [0, 0, 0],
            kind: protocol::ItemKind::Stone,
            count: 1,
        },
        Item {
            id: 2,
            pos: [1, 0, 0],
            kind: protocol::ItemKind::Wood,
            count: 1,
        },
    ];
    let mut app = headless_app(start);
    // Twice: the second update lets the blend write over what the spawn set.
    app.update();
    app.update();

    let (stone, stone_material) = projected_item_pose(&mut app, 1);
    let (log, log_material) = projected_item_pose(&mut app, 2);
    assert_eq!(stone.scale, Vec3::splat(0.4));
    assert_eq!(log.scale, Vec3::new(0.7, 0.28, 0.28), "a log, not a cube");
    assert!(
        (log.translation.y - (world_to_render([1, 0, 0]).y - 0.36)).abs() < 1e-6,
        "the log lies on the floor: {}",
        log.translation.y
    );
    assert_eq!(material_rgb(&app, &log_material), [164, 116, 66]);
    assert_ne!(
        material_rgb(&app, &stone_material),
        material_rgb(&app, &log_material),
        "wood must not be drawn in stone's material"
    );
}

/// 13.9 AC10: a berry is a small red cube on the floor beside the cell centre, not wood's log.
#[test]
fn a_berry_item_projects_as_a_small_red_cube_and_wood_still_as_a_log() {
    let mut start = snapshot_with_dims(
        Dims { x: 2, y: 1, z: 1 },
        vec![Tile::Empty, Tile::Empty],
        Vec::new(),
    );
    start.items = vec![
        Item {
            id: 1,
            pos: [0, 0, 0],
            kind: protocol::ItemKind::Berries,
            count: 1,
        },
        Item {
            id: 2,
            pos: [1, 0, 0],
            kind: protocol::ItemKind::Wood,
            count: 1,
        },
    ];
    let mut app = headless_app(start);
    // Twice: the second update lets the blend write over what the spawn set.
    app.update();
    app.update();

    let (berry, berry_material) = projected_item_pose(&mut app, 1);
    let (log, log_material) = projected_item_pose(&mut app, 2);
    assert_eq!(berry.scale, Vec3::splat(0.24), "a small cube");
    assert_eq!(log.scale, Vec3::new(0.7, 0.28, 0.28));
    assert!(
        (berry.translation.y - (world_to_render([0, 0, 0]).y - 0.38)).abs() < 1e-6,
        "the berry lies on the floor after the blend too: {}",
        berry.translation.y
    );
    assert!(
        (berry.translation.x - (world_to_render([0, 0, 0]).x + 0.3)).abs() < 1e-6,
        "the berry lies beside the cell centre, where a bush cannot hide it"
    );
    assert_eq!(material_rgb(&app, &berry_material), [222, 70, 84]);
    assert_ne!(
        material_rgb(&app, &berry_material),
        material_rgb(&app, &log_material),
        "berries must not be drawn in wood's material"
    );
}

/// The bushes the projection holds, by the cell each stands on: its state, mesh handle and the
/// vertex count of that mesh, read off the live `Assets<Mesh>` rather than from `project.rs`.
fn projected_bushes(
    app: &mut App,
) -> BTreeMap<[i32; 3], (protocol::PlantState, bevy::prelude::Handle<Mesh>, usize)> {
    let found = app
        .world_mut()
        .query::<(&gui::project::ProjectedPlant, &Mesh3d)>()
        .iter(app.world())
        .map(|(plant, mesh)| (plant.pos, plant.state, mesh.0.clone()))
        .collect::<Vec<_>>();
    let meshes = app.world().resource::<Assets<Mesh>>();
    let mut bushes = BTreeMap::new();
    for (pos, state, handle) in found {
        let vertices = meshes
            .get(&handle)
            .expect("a bush mesh is live")
            .count_vertices();
        assert!(
            bushes.insert(pos, (state, handle, vertices)).is_none(),
            "one bush entity per plant, two at {pos:?}"
        );
    }
    bushes
}

/// 13.9 R3 (AC 10): a mirror holding a forage designation on a bush projects THAT bush as marked,
/// wearing the shared marked material (a visible glow) while its neighbours keep the plain one,
/// no ground slab is projected for the mark, and removing the designation unmarks the bush.
#[test]
fn a_forage_mark_shows_on_its_bush_and_clears_with_the_designation() {
    use protocol::{Plant, PlantState};
    let dims = Dims { x: 4, y: 1, z: 3 };
    let mut tiles = vec![Tile::Empty; 12];
    for tile in tiles.iter_mut().take(4) {
        *tile = Tile::Solid(Material::Snow);
    }
    let mut start = snapshot_with_dims(dims, tiles, Vec::new());
    start.plants = vec![
        Plant {
            pos: [0, 0, 1],
            state: PlantState::Ripe,
        },
        Plant {
            pos: [1, 0, 1],
            state: PlantState::Ripe,
        },
    ];
    let mut app = headless_app(start);
    app.update();
    let looks = |app: &mut App| {
        app.world_mut()
            .query::<(
                &gui::project::ProjectedPlant,
                &MeshMaterial3d<StandardMaterial>,
            )>()
            .iter(app.world())
            .map(|(plant, material)| (plant.pos, (plant.marked, material.0.clone())))
            .collect::<BTreeMap<_, _>>()
    };
    let slabs = |app: &mut App| {
        app.world_mut()
            .query::<&gui::project::ProjectedDesignation>()
            .iter(app.world())
            .count()
    };
    let plain = looks(&mut app);
    assert!(
        !plain[&[0, 0, 1]].0 && !plain[&[1, 0, 1]].0,
        "nothing is marked yet"
    );

    let mut message = delta(Vec::new(), Vec::new());
    message.designations = vec![Designation {
        pos: [0, 0, 1],
        kind: DesignationKind::Forage,
    }];
    apply_delta(&mut app, message);
    app.update();
    let marked = looks(&mut app);
    assert!(
        marked[&[0, 0, 1]].0,
        "the marked bush is projected as marked"
    );
    assert!(!marked[&[1, 0, 1]].0, "its neighbour is not");
    assert_ne!(
        marked[&[0, 0, 1]].1,
        marked[&[1, 0, 1]].1,
        "the marked bush wears the marked material"
    );
    assert_eq!(marked[&[1, 0, 1]].1, plain[&[1, 0, 1]].1);
    let glow = app
        .world()
        .resource::<Assets<StandardMaterial>>()
        .get(&marked[&[0, 0, 1]].1)
        .expect("the marked material resolves")
        .emissive;
    assert_ne!(glow, bevy::color::LinearRgba::BLACK, "the mark glows");
    assert_eq!(slabs(&mut app), 0, "a forage mark is no ground slab");
    // The capture's mark oracle counts the marked bush as the mark's draw.
    let stats = app
        .world_mut()
        .run_system_once(gui::capture::draw_stats)
        .unwrap();
    assert_eq!(stats.designations(), 1, "the marked bush is the mark drawn");

    // The mark is used up: the next delta no longer holds it.
    apply_delta(&mut app, delta_at(2, Vec::new(), Vec::new()));
    app.update();
    let cleared = looks(&mut app);
    assert!(!cleared[&[0, 0, 1]].0, "the bush is unmarked again");
    assert_eq!(cleared[&[0, 0, 1]].1, plain[&[0, 0, 1]].1);
}

/// 13.9 AC10: every plant in the mirror has exactly one projected bush, in its state; a ripe bush
/// is a different (bigger) shared mesh than a growing one; a forage flips the bush in place to the
/// growing mesh; a plant that leaves the mirror is despawned.
#[test]
fn every_mirror_plant_has_a_bush_in_its_state_and_a_forage_flips_it() {
    use protocol::{Plant, PlantChange, PlantState};
    let dims = Dims { x: 4, y: 1, z: 3 };
    let mut tiles = vec![Tile::Empty; 12];
    for tile in tiles.iter_mut().take(4) {
        *tile = Tile::Solid(Material::Snow);
    }
    let mut start = snapshot_with_dims(dims, tiles, Vec::new());
    start.plants = vec![
        Plant {
            pos: [0, 0, 1],
            state: PlantState::Ripe,
        },
        Plant {
            pos: [1, 0, 1],
            state: PlantState::Ripe,
        },
        Plant {
            pos: [2, 0, 1],
            state: PlantState::Growing,
        },
    ];
    let mut app = headless_app(start);
    app.update();

    let check = |app: &mut App| {
        let mirror_plants = app
            .world()
            .resource::<MirrorResource>()
            .0
            .plants()
            .collect::<Vec<_>>();
        let bushes = projected_bushes(app);
        assert_eq!(bushes.len(), mirror_plants.len(), "one bush per plant");
        for (pos, state) in &mirror_plants {
            assert_eq!(
                bushes[pos].0, *state,
                "the bush at {pos:?} is drawn in its state"
            );
        }
        bushes
    };
    let bushes = check(&mut app);
    let ripe = &bushes[&[0, 0, 1]];
    let growing = &bushes[&[2, 0, 1]];
    assert_eq!(ripe.1, bushes[&[1, 0, 1]].1, "ripe bushes share ONE mesh");
    assert_ne!(ripe.1, growing.1, "ripe and growing are different meshes");
    assert!(
        ripe.2 > growing.2,
        "a ripe bush carries its berry dots on top of the leaf block ({} vs {} vertices)",
        ripe.2,
        growing.2
    );

    // The forage: the plant at [0,0,1] turns growing.
    let mut message = delta(Vec::new(), Vec::new());
    message.plants = vec![PlantChange {
        pos: [0, 0, 1],
        state: Some(PlantState::Growing),
    }];
    apply_delta(&mut app, message);
    app.update();
    let bushes = check(&mut app);
    assert_eq!(
        bushes[&[0, 0, 1]].1,
        bushes[&[2, 0, 1]].1,
        "it wears the growing mesh now"
    );
    assert_ne!(
        bushes[&[0, 0, 1]].1,
        bushes[&[1, 0, 1]].1,
        "its neighbour is still ripe"
    );

    // The ground goes: the plant is removed and its bush with it.
    let mut message = delta_at(2, Vec::new(), Vec::new());
    message.plants = vec![PlantChange {
        pos: [1, 0, 1],
        state: None,
    }];
    apply_delta(&mut app, message);
    app.update();
    let bushes = check(&mut app);
    assert!(
        !bushes.contains_key(&[1, 0, 1]),
        "a removed plant's bush is despawned"
    );
}

/// 12.10 AC7: an ore item is the stone's small cube (same scale, same drop) in the ore's colour,
/// and the three kinds are three different colours. Nothing glows.
#[test]
fn an_ore_item_projects_as_a_stone_cube_in_its_ore_colour() {
    let mut start = snapshot_with_dims(Dims { x: 3, y: 1, z: 1 }, vec![Tile::Empty; 3], Vec::new());
    start.items = vec![
        Item {
            id: 1,
            pos: [0, 0, 0],
            kind: protocol::ItemKind::Stone,
            count: 1,
        },
        Item {
            id: 2,
            pos: [1, 0, 0],
            kind: protocol::ItemKind::Tetrahedrite,
            count: 1,
        },
        Item {
            id: 3,
            pos: [2, 0, 0],
            kind: protocol::ItemKind::Bloodstone,
            count: 1,
        },
    ];
    let mut app = headless_app(start);
    app.update();
    app.update();

    let (stone, stone_material) = projected_item_pose(&mut app, 1);
    let (tetra, tetra_material) = projected_item_pose(&mut app, 2);
    let (blood, blood_material) = projected_item_pose(&mut app, 3);
    for (pose, x) in [(tetra, 1), (blood, 2)] {
        assert_eq!(pose.scale, stone.scale, "an ore is the stone's cube");
        assert_eq!(pose.scale, Vec3::splat(0.4));
        assert!(
            (pose.translation.y - (world_to_render([x, 0, 0]).y - 0.3)).abs() < 1e-6,
            "an ore item rests where a stone rests: {}",
            pose.translation.y
        );
    }
    assert_eq!(material_rgb(&app, &stone_material), [60, 70, 92]);
    assert_eq!(material_rgb(&app, &tetra_material), [40, 64, 176]);
    assert_eq!(material_rgb(&app, &blood_material), [120, 196, 176]);
    for handle in [&stone_material, &tetra_material, &blood_material] {
        let emissive = app
            .world()
            .resource::<Assets<StandardMaterial>>()
            .get(handle)
            .unwrap()
            .emissive;
        assert_eq!(emissive, bevy::color::LinearRgba::BLACK, "nothing glows");
    }
}

/// 12.10 AC7: a tetrahedrite and a bloodstone cell draw their own colours on the terrain faces
/// beside the stone around them. The world is wide enough that the centre has no rim dissolve.
#[test]
fn an_ore_cell_on_the_cut_face_draws_in_its_own_colour() {
    let dims = Dims { x: 60, y: 60, z: 2 };
    let index = |x: i32, y: i32| (x + y * dims.x as i32) as usize;
    let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    for y in 0..60 {
        for x in 0..60 {
            tiles[index(x, y)] = Tile::Solid(Material::Stone);
        }
    }
    tiles[index(30, 30)] = Tile::Solid(Material::Tetrahedrite);
    tiles[index(32, 30)] = Tile::Solid(Material::Bloodstone);
    let mut app = headless_app(snapshot_with_dims(dims, tiles, Vec::new()));
    app.update();
    app.update();

    let mut drawn = BTreeSet::new();
    let handles = app
        .world_mut()
        .query_filtered::<&MeshMaterial3d<StandardMaterial>, With<TerrainTile>>()
        .iter(app.world())
        .map(|material| material.0.clone())
        .collect::<Vec<_>>();
    for handle in &handles {
        drawn.insert(material_rgb(&app, handle));
    }
    let stone = [60, 70, 92];
    let tetrahedrite = [40, 64, 176];
    let bloodstone = [120, 196, 176];
    for (name, rgb) in [
        ("stone", stone),
        ("tetrahedrite", tetrahedrite),
        ("bloodstone", bloodstone),
    ] {
        assert!(
            drawn.contains(&rgb),
            "no {name} {rgb:?} face drawn: {drawn:?}"
        );
    }
    assert!(stone != tetrahedrite && tetrahedrite != bloodstone && stone != bloodstone);
}

/// 12.10 review run 1 (Wolf's ruling): ore is excluded from the snow cap as soil is, so a tunnel
/// dug down onto a vein shows the vein, not fresh snow. Both paths: ore floors the snapshot already
/// holds open to the sky, and ore floors a dig delta opens. At subdiv 1 the cube keeps its ore
/// colour under a cap, so the CAP COUNT is what discriminates; the colour pins what is seen.
#[test]
fn a_dug_ore_floor_draws_in_its_own_colour_not_a_snow_cap() {
    let dims = Dims { x: 60, y: 60, z: 3 };
    let index =
        |[x, y, z]: [i32; 3]| (x + y * dims.x as i32 + z * dims.x as i32 * dims.y as i32) as usize;
    let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    for y in 0..60 {
        for x in 0..60 {
            tiles[index([x, y, 0])] = Tile::Solid(Material::Stone);
        }
    }
    let open = [
        ([30, 30, 0], Material::Tetrahedrite, [40, 64, 176]),
        ([32, 30, 0], Material::Bloodstone, [120, 196, 176]),
    ];
    let dug = [
        ([30, 34, 0], Material::Tetrahedrite, [40, 64, 176]),
        ([32, 34, 0], Material::Bloodstone, [120, 196, 176]),
    ];
    for (cell, material, _) in open.iter().chain(&dug) {
        tiles[index(*cell)] = Tile::Solid(*material);
    }
    for (cell, _, _) in &dug {
        tiles[index([cell[0], cell[1], 1])] = Tile::Solid(Material::Stone);
    }
    let mut app = headless_app(snapshot_with_dims(dims, tiles, Vec::new()));
    app.update();
    app.update();
    apply_delta(
        &mut app,
        delta(
            dug.iter()
                .map(|(cell, _, _)| TileChange {
                    pos: [cell[0], cell[1], 1],
                    tile: Tile::Empty,
                })
                .collect(),
            Vec::new(),
        ),
    );
    app.update();
    app.update();

    let caps = app
        .world_mut()
        .query::<&SnowCap>()
        .iter(app.world())
        .map(|cap| cap.0)
        .collect::<BTreeSet<_>>();
    assert!(
        caps.contains(&[31, 30, 0]) && caps.contains(&[31, 34, 0]),
        "open stone beside the ore must still be capped, or this test sees nothing"
    );
    let faces = app
        .world_mut()
        .query::<(&TerrainTile, &MeshMaterial3d<StandardMaterial>)>()
        .iter(app.world())
        .map(|(tile, material)| (tile.0, material.0.clone()))
        .collect::<BTreeMap<_, _>>();
    for (cell, material, rgb) in open.iter().chain(&dug) {
        assert!(
            !caps.contains(cell),
            "{material:?} at {cell:?} open to the sky must not draw a snow cap"
        );
        assert_eq!(
            material_rgb(&app, &faces[cell]),
            *rgb,
            "{material:?} at {cell:?} must draw in its own colour"
        );
    }
}

/// 12.10 Task 0.2: dig takes ramps, so the preview must light a ramp cell as the sim will keep it.
#[test]
fn the_dig_preview_keeps_a_ramp_cell() {
    let anchor = [1, 1, 1];
    let release = [2, 1, 1];
    let rig = CameraRig::new(anchor);
    let anchor_cursor = rig
        .project_world_point(anchor)
        .expect("the literal anchor must project")
        * PICK_VIEWPORT.as_vec2();
    let release_cursor = rig
        .project_world_point(release)
        .expect("the literal release tile must project")
        * PICK_VIEWPORT.as_vec2();
    let dims = Dims { x: 4, y: 4, z: 3 };
    let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let index =
        |[x, y, z]: [i32; 3]| (x + y * dims.x as i32 + z * dims.x as i32 * dims.y as i32) as usize;
    tiles[index(anchor)] = Tile::Solid(Material::Stone);
    tiles[index(release)] = Tile::Ramp(Material::Stone);
    let mut app = live_app(snapshot_with_dims(dims, tiles, vec![])).0;
    install_pick_camera(&mut app, rig, anchor_cursor);
    app.world_mut().resource_mut::<SliceLevel>().set(2);
    app.update();

    press_once(&mut app, KeyCode::Digit1);
    set_mouse(&mut app, |mouse| mouse.press(MouseButton::Left));
    app.update();
    clear_mouse(&mut app);
    app.world_mut()
        .query_filtered::<&mut Window, With<PrimaryWindow>>()
        .single_mut(app.world_mut())
        .expect("the pick harness owns one primary window")
        .set_cursor_position(Some(release_cursor));
    app.update();

    assert_eq!(
        preview_tiles(&mut app),
        vec![anchor, release],
        "the solid and the ramp are both dig targets"
    );
}

/// 12.7 Task 0.2: four logs on one cell are drawn stacked, at four DISTINCT heights, in ascending
/// id order, one log height apart. A lone stone keeps its floor height.
#[test]
fn four_logs_on_one_cell_draw_at_four_distinct_heights() {
    let mut start = snapshot_with_dims(
        Dims { x: 2, y: 1, z: 1 },
        vec![Tile::Empty, Tile::Empty],
        Vec::new(),
    );
    // Listed out of id order on purpose: the stack is by ascending id, not by wire order.
    start.items = [13, 11, 10, 12]
        .map(|id| Item {
            id,
            pos: [1, 0, 0],
            kind: protocol::ItemKind::Wood,
            count: 1,
        })
        .to_vec();
    start.items.push(Item {
        id: 99,
        pos: [0, 0, 0],
        kind: protocol::ItemKind::Stone,
        count: 1,
    });
    let mut app = headless_app(start);
    app.update();
    app.update();

    let floor = world_to_render([1, 0, 0]).y - 0.36;
    for (n, id) in [10, 11, 12, 13].into_iter().enumerate() {
        let y = projected_item_pose(&mut app, id).0.translation.y;
        assert!(
            (y - (floor + 0.28 * n as f32)).abs() < 1e-5,
            "log {id} is number {n} in the stack and sits at {y}, wanted {}",
            floor + 0.28 * n as f32
        );
    }
    assert!(
        (projected_item_pose(&mut app, 99).0.translation.y - (world_to_render([0, 0, 0]).y - 0.3))
            .abs()
            < 1e-6,
        "a lone stone is not lifted"
    );
}

/// 12.7 AC9: a carried log is drawn at the carry offset at the LOG's scale, and put down it goes
/// back to the cell at the log's scale.
#[test]
fn a_carried_log_is_drawn_at_the_log_scale() {
    let mut start = snapshot_with_dims(
        Dims { x: 4, y: 1, z: 1 },
        vec![Tile::Empty; 4],
        vec![dwarf(7, [0, 0, 0])],
    );
    start.items = vec![Item {
        id: 70,
        pos: [0, 0, 0],
        kind: protocol::ItemKind::Wood,
        count: 1,
    }];
    let mut app = headless_app(start);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    app.update();
    let with_item = |tick: u64, entity: Entity, at: [i32; 3]| Delta {
        items: vec![Item {
            id: 70,
            pos: at,
            kind: protocol::ItemKind::Wood,
            count: 1,
        }],
        goals: Vec::new(),
        ..delta_at(tick, Vec::new(), vec![entity])
    };
    apply_delta(
        &mut app,
        with_item(
            1,
            working(
                7,
                [0, 0, 0],
                JobState::Walk,
                Some(protocol::DwarfJob::Haul),
                Some(70),
            ),
            [0, 0, 0],
        ),
    );
    for _ in 0..4 {
        app.update();
    }
    let dwarf_scale = {
        let mut query = app.world_mut().query::<(&WorldProjected, &Transform)>();
        query
            .iter(app.world())
            .find(|(marker, _)| marker.0 == 7)
            .map(|(_, transform)| transform.scale)
            .expect("the dwarf is projected")
    };
    let held = projected_item_pose(&mut app, 70).0;
    assert_eq!(held.translation, gui::appearance::CARRY_OFFSET);
    let drawn = held.scale * dwarf_scale;
    assert!(
        (drawn - Vec3::new(0.7, 0.28, 0.28)).abs().max_element() < 1e-6,
        "a carried log is drawn as a log, not a stone: {drawn:?}"
    );

    apply_delta(&mut app, with_item(2, dwarf(7, [1, 0, 0]), [1, 0, 0]));
    for _ in 0..20 {
        app.update();
    }
    let dropped = projected_item_pose(&mut app, 70).0;
    assert_eq!(dropped.scale, Vec3::new(0.7, 0.28, 0.28));
    assert!((dropped.translation.y - (world_to_render([1, 0, 0]).y - 0.36)).abs() < 1e-6);
}

/// 12.8 Task 3: a woodcutter working a cut plays the Cut clip, and only while he works it.
#[test]
fn a_woodcutter_on_a_cut_job_in_work_gets_the_cut_clip() {
    use gui::project::{DwarfClip, dwarf_clip};
    let cut = protocol::DwarfJob::Cut { target: [2, 0, 0] };
    let working_cut = working(1, [0, 0, 0], JobState::Work, Some(cut), None);
    assert_eq!(dwarf_clip(&working_cut), DwarfClip::Cut);
    // Still walking to the tree: not a swing.
    let walking = working(1, [0, 0, 0], JobState::Walk, Some(cut), None);
    assert_eq!(dwarf_clip(&walking), DwarfClip::Walk);

    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(7, [0, 0, 0])],
    ));
    app.update();
    apply_delta(
        &mut app,
        delta_at(
            1,
            Vec::new(),
            vec![working(7, [0, 0, 0], JobState::Work, Some(cut), None)],
        ),
    );
    app.update();
    assert_eq!(dwarf_clip_of(&mut app, 7), DwarfClip::Cut);
}

/// 12.8 Job 2: while he plays Cut the ARMATURE node (the player's entity) is drawn `CUT_OFFSET`
/// toward the trunk and nothing else moves; the dwarf entity stays on its cell and the node
/// returns exactly to rest when the work ends. A digger is never nudged.
#[test]
fn a_cutting_dwarfs_armature_is_nudged_toward_the_trunk_and_his_entity_is_not() {
    use bevy::prelude::{AnimationPlayer, ChildOf, Transform, Vec3};
    let cut = protocol::DwarfJob::Cut { target: [2, 0, 0] };
    let dig = protocol::DwarfJob::Dig { target: [2, 0, 0] };
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(7, [0, 0, 0]), dwarf(8, [1, 0, 0])],
    ));
    app.update();
    // The glTF loader's `SK_` armature node, standing in: a child of the dwarf carrying the player.
    let rest = Vec3::new(0.0, 0.0, -0.175_165_92);
    for id in [7, 8] {
        let dwarf_entity = app
            .world_mut()
            .query::<(bevy::prelude::Entity, &WorldProjected)>()
            .iter(app.world())
            .find(|(_, marker)| marker.0 == id)
            .map(|(entity, _)| entity)
            .unwrap();
        app.world_mut().spawn((
            AnimationPlayer::default(),
            Transform::from_translation(rest),
            ChildOf(dwarf_entity),
        ));
    }
    let armature = |app: &mut App, id: u32| -> Vec3 {
        let dwarf_entity = app
            .world_mut()
            .query::<(bevy::prelude::Entity, &WorldProjected)>()
            .iter(app.world())
            .find(|(_, marker)| marker.0 == id)
            .map(|(entity, _)| entity)
            .unwrap();
        app.world_mut()
            .query::<(&AnimationPlayer, &Transform, &ChildOf)>()
            .iter(app.world())
            .find(|(_, _, parent)| parent.0 == dwarf_entity)
            .map(|(_, transform, _)| transform.translation)
            .unwrap()
    };
    let drawn = |app: &mut App, id: u32| -> Vec3 {
        app.world_mut()
            .query::<(&WorldProjected, &Transform)>()
            .iter(app.world())
            .find(|(marker, _)| marker.0 == id)
            .map(|(_, transform)| transform.translation)
            .unwrap()
    };
    app.update();
    assert_eq!(armature(&mut app, 7), rest);
    let cell = drawn(&mut app, 7);

    apply_delta(
        &mut app,
        delta_at(
            1,
            Vec::new(),
            vec![
                working(7, [0, 0, 0], JobState::Work, Some(cut), None),
                working(8, [1, 0, 0], JobState::Work, Some(dig), None),
            ],
        ),
    );
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(
        armature(&mut app, 7),
        rest + Vec3::new(0.0, 0.0, -gui::appearance::CUT_OFFSET)
    );
    assert_eq!(armature(&mut app, 8), rest, "a digger is not nudged");
    assert_eq!(drawn(&mut app, 7), cell, "the dwarf entity must not move");

    apply_delta(
        &mut app,
        delta_at(
            2,
            Vec::new(),
            vec![working(7, [0, 0, 0], JobState::Walk, None, None)],
        ),
    );
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(armature(&mut app, 7), rest, "the nudge must clear exactly");
}

/// 13.10 (Q5): a miserable dwarf's ARMATURE node is drawn pitched forward `SLUMP_PITCH` and sunk
/// `SLUMP_SINK` cells, and comes back to rest exactly when the mirror's flag clears; the dwarf
/// entity never moves, and a miserable woodcutter on a cut keeps the cut nudge as well.
#[test]
fn a_miserable_dwarfs_armature_slumps_with_the_flag_and_his_entity_does_not_move() {
    use bevy::prelude::{AnimationPlayer, ChildOf, Quat, Transform, Vec3};
    use gui::appearance::{CUT_OFFSET, SLUMP_PITCH, SLUMP_SINK};
    use gui::project::METRES_TO_CELLS;
    let cut = protocol::DwarfJob::Cut { target: [2, 0, 0] };
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(7, [0, 0, 0]), dwarf(8, [1, 0, 0])],
    ));
    app.update();
    let rest = Vec3::new(0.0, 0.0, -0.175_165_92);
    let dwarf_entity = |app: &mut App, id: u32| {
        app.world_mut()
            .query::<(bevy::prelude::Entity, &WorldProjected)>()
            .iter(app.world())
            .find(|(_, marker)| marker.0 == id)
            .map(|(entity, _)| entity)
            .unwrap()
    };
    for id in [7, 8] {
        let parent = dwarf_entity(&mut app, id);
        app.world_mut().spawn((
            AnimationPlayer::default(),
            Transform::from_translation(rest),
            ChildOf(parent),
        ));
    }
    let armature = |app: &mut App, id: u32| -> Transform {
        let parent = dwarf_entity(app, id);
        *app.world_mut()
            .query::<(&AnimationPlayer, &Transform, &ChildOf)>()
            .iter(app.world())
            .find(|(_, _, child_of)| child_of.0 == parent)
            .map(|(_, transform, _)| transform)
            .unwrap()
    };
    let drawn = |app: &mut App, id: u32| -> Transform {
        *app.world_mut()
            .query::<(&WorldProjected, &Transform)>()
            .iter(app.world())
            .find(|(marker, _)| marker.0 == id)
            .map(|(_, transform)| transform)
            .unwrap()
    };
    let miserable = |mut entity: protocol::Entity, flag: bool| {
        entity.hungry = Some(flag);
        entity.miserable = Some(flag);
        entity
    };
    let pitch = Quat::from_rotation_x(-SLUMP_PITCH.to_radians());
    let sink = Vec3::new(0.0, -SLUMP_SINK / METRES_TO_CELLS, 0.0);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(armature(&mut app, 7).translation, rest);
    let cell = drawn(&mut app, 7);

    apply_delta(
        &mut app,
        delta_at(
            1,
            Vec::new(),
            vec![
                miserable(working(7, [0, 0, 0], JobState::Idle, None, None), true),
                miserable(working(8, [1, 0, 0], JobState::Idle, None, None), false),
            ],
        ),
    );
    for _ in 0..3 {
        app.update();
    }
    let slumped = armature(&mut app, 7);
    assert!(
        (slumped.translation - (rest + sink)).length() < 1e-6,
        "{slumped:?}"
    );
    assert!(slumped.rotation.abs_diff_eq(pitch, 1e-6), "{slumped:?}");
    assert_eq!(
        armature(&mut app, 8).translation,
        rest,
        "a fed dwarf stands"
    );
    assert_eq!(armature(&mut app, 8).rotation, Quat::IDENTITY);
    assert_eq!(drawn(&mut app, 7), cell, "the dwarf entity must not move");

    // A miserable woodcutter on a cut: both offsets.
    apply_delta(
        &mut app,
        delta_at(
            2,
            Vec::new(),
            vec![miserable(
                working(7, [0, 0, 0], JobState::Work, Some(cut), None),
                true,
            )],
        ),
    );
    for _ in 0..3 {
        app.update();
    }
    let both = armature(&mut app, 7);
    assert!(
        (both.translation - (rest + Vec3::new(0.0, 0.0, -CUT_OFFSET) + sink)).length() < 1e-6,
        "{both:?}"
    );

    apply_delta(
        &mut app,
        delta_at(
            3,
            Vec::new(),
            vec![miserable(
                working(7, [0, 0, 0], JobState::Idle, None, None),
                false,
            )],
        ),
    );
    for _ in 0..3 {
        app.update();
    }
    let back = armature(&mut app, 7);
    assert_eq!(back.translation, rest, "the slump must clear exactly");
    assert_eq!(back.rotation, Quat::IDENTITY);
}

/// 13.11 (Q5): a napping dwarf's ARMATURE node is drawn pitched back `NAP_PITCH`, and comes back
/// to rest exactly when the mirror's activity clears; the dwarf entity never moves and a dwarf
/// not napping stands.
#[test]
fn a_napping_dwarfs_armature_lies_back_with_the_activity_and_his_entity_does_not_move() {
    use bevy::prelude::{AnimationPlayer, ChildOf, Quat, Transform, Vec3};
    use gui::appearance::NAP_PITCH;
    let mut app = headless_app(snapshot(
        vec![Tile::Empty, Tile::Empty],
        vec![dwarf(7, [0, 0, 0]), dwarf(8, [1, 0, 0])],
    ));
    app.update();
    let rest = Vec3::new(0.0, 0.0, -0.175_165_92);
    let dwarf_entity = |app: &mut App, id: u32| {
        app.world_mut()
            .query::<(bevy::prelude::Entity, &WorldProjected)>()
            .iter(app.world())
            .find(|(_, marker)| marker.0 == id)
            .map(|(entity, _)| entity)
            .unwrap()
    };
    for id in [7, 8] {
        let parent = dwarf_entity(&mut app, id);
        app.world_mut().spawn((
            AnimationPlayer::default(),
            Transform::from_translation(rest),
            ChildOf(parent),
        ));
    }
    let armature = |app: &mut App, id: u32| -> Transform {
        let parent = dwarf_entity(app, id);
        *app.world_mut()
            .query::<(&AnimationPlayer, &Transform, &ChildOf)>()
            .iter(app.world())
            .find(|(_, _, child_of)| child_of.0 == parent)
            .map(|(_, transform, _)| transform)
            .unwrap()
    };
    let drawn = |app: &mut App, id: u32| -> Transform {
        *app.world_mut()
            .query::<(&WorldProjected, &Transform)>()
            .iter(app.world())
            .find(|(marker, _)| marker.0 == id)
            .map(|(_, transform)| transform)
            .unwrap()
    };
    let idle = |mut entity: protocol::Entity, kind: Option<protocol::IdleKind>| {
        entity.idle = kind;
        entity
    };
    for _ in 0..3 {
        app.update();
    }
    let cell = drawn(&mut app, 7);

    apply_delta(
        &mut app,
        delta_at(
            1,
            Vec::new(),
            vec![
                idle(
                    working(7, [0, 0, 0], JobState::Idle, None, None),
                    Some(protocol::IdleKind::Nap),
                ),
                idle(
                    working(8, [1, 0, 0], JobState::Idle, None, None),
                    Some(protocol::IdleKind::Gather),
                ),
            ],
        ),
    );
    for _ in 0..3 {
        app.update();
    }
    let napping = armature(&mut app, 7);
    assert!(
        napping
            .rotation
            .abs_diff_eq(Quat::from_rotation_x(NAP_PITCH.to_radians()), 1e-6),
        "{napping:?}"
    );
    assert_eq!(napping.translation, rest);
    assert_eq!(
        armature(&mut app, 8).rotation,
        Quat::IDENTITY,
        "a gatherer stands"
    );
    assert_eq!(drawn(&mut app, 7), cell, "the dwarf entity must not move");

    apply_delta(
        &mut app,
        delta_at(
            2,
            Vec::new(),
            vec![idle(
                working(7, [0, 0, 0], JobState::Idle, None, None),
                None,
            )],
        ),
    );
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(
        armature(&mut app, 7).rotation,
        Quat::IDENTITY,
        "the nap must clear exactly"
    );
}

/// 13.11 (Q5): a dwarf standing by the fire faces it; one walking to it faces his steps.
#[test]
fn a_dwarf_by_the_fire_faces_it() {
    use bevy::prelude::Quat;
    use std::f32::consts::FRAC_PI_2;
    let east = Quat::from_rotation_y(-FRAC_PI_2);
    // A delta carries the whole entity list, so the fire rides in every one.
    let fire = protocol::Entity {
        id: 9,
        kind: protocol::EntityKind::Campfire,
        pos: [3, 1, 0],
        state: JobState::Idle,
        light: Some(protocol::LightKind::Campfire),
        identity: None,
        profession: None,
        job: None,
        carrying: None,
        hungry: None,
        miserable: None,
        idle: None,
    };
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 4, y: 4, z: 1 },
        vec![Tile::Empty; 16],
        vec![dwarf(7, [0, 1, 0]), fire],
    ));
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    app.update();
    let gather = |state| {
        let mut entity = working(7, [0, 1, 0], state, None, None);
        entity.idle = Some(protocol::IdleKind::Gather);
        entity
    };
    // Walking to it: no turn, so he does not face east.
    apply_delta(
        &mut app,
        delta_at(1, Vec::new(), vec![gather(JobState::Walk), fire]),
    );
    for _ in 0..20 {
        app.update();
    }
    let walking = drawn_rotation(&mut app, 7);
    assert!(
        walking.dot(east).abs() < 1.0 - 1e-3,
        "a walker turned to the fire, drew {walking:?}"
    );
    apply_delta(
        &mut app,
        delta_at(2, Vec::new(), vec![gather(JobState::Idle), fire]),
    );
    for _ in 0..20 {
        app.update();
    }
    let drawn = drawn_rotation(&mut app, 7);
    assert!(
        drawn.dot(east).abs() > 1.0 - 1e-5,
        "a fire to his east faces east, drew {drawn:?}"
    );

    // 13.11 review P7, the turn's go: the stand over, he holds the facing where he stands, as a
    // dig's ends, until his next step; then he faces his steps.
    let leaves = |pos, state| working(7, pos, state, None, None);
    apply_delta(
        &mut app,
        delta_at(3, Vec::new(), vec![leaves([0, 1, 0], JobState::Idle), fire]),
    );
    for _ in 0..20 {
        app.update();
    }
    let held = drawn_rotation(&mut app, 7);
    assert!(
        held.dot(east).abs() > 1.0 - 1e-5,
        "the stand over, he turned before a step, drew {held:?}"
    );
    apply_delta(
        &mut app,
        delta_at(4, Vec::new(), vec![leaves([0, 2, 0], JobState::Walk), fire]),
    );
    for _ in 0..20 {
        app.update();
    }
    let step =
        gui::project::entity_draw_rotation(protocol::EntityKind::Dwarf, Some([0, 1, 0]), [0, 2, 0])
            .expect("a step has a heading");
    let drawn = drawn_rotation(&mut app, 7);
    assert!(
        drawn.dot(step).abs() > 1.0 - 1e-5,
        "he steps south facing {drawn:?}, not his step {step:?}"
    );
    assert!(
        drawn.dot(east).abs() < 0.9,
        "he still faces the fire: {drawn:?}"
    );
}

/// 12.7 Task 0.1: and he faces the trunk while he does it.
#[test]
fn a_woodcutter_working_a_cut_faces_the_trunk() {
    use bevy::prelude::Quat;
    use std::f32::consts::FRAC_PI_2;
    let east = Quat::from_rotation_y(-FRAC_PI_2);
    let mut app = headless_app(snapshot_with_dims(
        Dims { x: 4, y: 4, z: 1 },
        vec![Tile::Empty; 16],
        vec![dwarf(7, [0, 1, 0])],
    ));
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    app.update();
    let cut_east = protocol::DwarfJob::Cut { target: [1, 1, 0] };
    apply_delta(
        &mut app,
        delta_at(
            1,
            Vec::new(),
            vec![working(7, [0, 1, 0], JobState::Work, Some(cut_east), None)],
        ),
    );
    for _ in 0..20 {
        app.update();
    }
    let drawn = drawn_rotation(&mut app, 7);
    assert!(
        drawn.dot(east).abs() > 1.0 - 1e-5,
        "a cut to his east faces east, drew {drawn:?}"
    );
}

/// 12.8 Task 4 (§3 option a): a pine with a cut mark wears ONE shared tinted material, the mark's
/// removal puts its own material back, and a respawn of its `TreeMesh` (the incremental path
/// despawns and rebuilds a column whenever a tile beside it changes) does not lose the tint.
///
/// The GLB scene does not spawn under `MinimalPlugins`, so a mesh child stands in for it, as in the
/// tunic test. Everything from there is the production path.
#[test]
fn a_cut_marked_pine_wears_the_shared_tint_and_keeps_it_across_a_respawn() {
    use bevy::prelude::{ChildOf, Handle};

    let dims = Dims { x: 8, y: 3, z: 6 };
    let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let index =
        |[x, y, z]: [i32; 3]| (x + y * dims.x as i32 + z * dims.x as i32 * dims.y as i32) as usize;
    for x in 0..8 {
        for y in 0..3 {
            tiles[index([x, y, 0])] = Tile::Solid(Material::Stone);
        }
    }
    for z in 1..=3 {
        tiles[index([1, 1, z])] = Tile::Solid(Material::TreeTrunk);
        tiles[index([5, 1, z])] = Tile::Solid(Material::TreeTrunk);
    }
    let mut app = headless_app(snapshot_with_dims(dims, tiles, Vec::new()));
    app.update();
    let original = app
        .world_mut()
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial::default());

    // Stands a scene's mesh under every tree that has none yet.
    let seat_scenes = |app: &mut App| {
        let bare: Vec<BevyEntity> = {
            let world = app.world_mut();
            let trees: Vec<BevyEntity> = world
                .query_filtered::<BevyEntity, With<gui::project::TreeMesh>>()
                .iter(world)
                .collect();
            trees
                .into_iter()
                .filter(|tree| {
                    world
                        .query::<&ChildOf>()
                        .iter(world)
                        .all(|child_of| child_of.parent() != *tree)
                })
                .collect()
        };
        for tree in bare {
            app.world_mut().spawn((
                Mesh3d::default(),
                MeshMaterial3d(original.clone()),
                ChildOf(tree),
            ));
        }
    };
    let material_of = |app: &mut App, base: [i32; 3]| -> Handle<StandardMaterial> {
        let world = app.world_mut();
        let tree = world
            .query::<(BevyEntity, &gui::project::TreeMesh)>()
            .iter(world)
            .find(|(_, tree)| tree.0 == base)
            .map(|(entity, _)| entity)
            .expect("the pine must be drawn as a mesh tree");
        world
            .query::<(&ChildOf, &MeshMaterial3d<StandardMaterial>)>()
            .iter(world)
            .find(|(child_of, _)| child_of.parent() == tree)
            .map(|(_, material)| material.0.clone())
            .expect("the stand-in scene mesh must carry a material")
    };
    let mark = |app: &mut App, marks: Vec<[i32; 3]>| {
        let mut message = delta(Vec::new(), Vec::new());
        message.designations = marks
            .into_iter()
            .map(|pos| Designation {
                pos,
                kind: DesignationKind::Cut,
            })
            .collect();
        apply_delta(app, message);
        app.update();
    };
    seat_scenes(&mut app);
    app.update();
    assert_eq!(
        material_of(&mut app, [1, 1, 1]),
        original,
        "unmarked pines keep their own"
    );

    mark(&mut app, vec![[1, 1, 1], [5, 1, 1]]);
    let tinted = material_of(&mut app, [1, 1, 1]);
    assert_ne!(tinted, original, "a cut-marked pine must wear the tint");
    assert_eq!(
        material_of(&mut app, [5, 1, 1]),
        tinted,
        "every marked pine shares ONE tinted material"
    );
    assert_eq!(
        app.world()
            .resource::<Assets<StandardMaterial>>()
            .get(&tinted)
            .unwrap()
            .base_color,
        gui::appearance::material_color(Material::TreeFoliage),
        "the tint is the foliage green"
    );

    // Respawn the marked pine: a tile beside its column changes, so the incremental path rebuilds it.
    // A delta carries the whole designation set, so it must restate the marks.
    let mut respawn = delta(
        vec![TileChange {
            pos: [2, 1, 0],
            tile: Tile::Empty,
        }],
        Vec::new(),
    );
    respawn.designations = ([[1, 1, 1], [5, 1, 1]])
        .map(|pos| Designation {
            pos,
            kind: DesignationKind::Cut,
        })
        .to_vec();
    apply_delta(&mut app, respawn);
    app.update();
    seat_scenes(&mut app);
    app.update();
    assert_eq!(
        material_of(&mut app, [1, 1, 1]),
        tinted,
        "a respawned marked pine must come back tinted"
    );

    mark(&mut app, vec![[5, 1, 1]]);
    assert_eq!(
        material_of(&mut app, [1, 1, 1]),
        original,
        "clearing the mark puts the pine's own material back"
    );
    assert_eq!(
        material_of(&mut app, [5, 1, 1]),
        tinted,
        "the other mark stands"
    );
}

/// 12.8 Task 5 (#173's instrument): the `gui trees: materials=` line counts the distinct materials on
/// pine meshes and the pines wearing each, so a pine on the wrong material is visible without a
/// screenshot. It must MOVE with the marks: a line that printed a constant would pass a single read.
#[test]
fn the_trees_materials_line_counts_pines_per_material_and_follows_the_marks() {
    use bevy::gltf::GltfMaterialName;
    use bevy::prelude::ChildOf;

    let dims = Dims { x: 8, y: 3, z: 6 };
    let mut tiles = vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize];
    let index =
        |[x, y, z]: [i32; 3]| (x + y * dims.x as i32 + z * dims.x as i32 * dims.y as i32) as usize;
    for x in 0..8 {
        for y in 0..3 {
            tiles[index([x, y, 0])] = Tile::Solid(Material::Stone);
        }
    }
    for z in 1..=3 {
        for x in [1, 3, 5] {
            tiles[index([x, 1, z])] = Tile::Solid(Material::TreeTrunk);
        }
    }
    let mut app = headless_app(snapshot_with_dims(dims, tiles, Vec::new()));
    app.update();
    let original = app
        .world_mut()
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial::default());
    // The scene's meshes carry the GLB material name; a stand-in does the same.
    let trees: Vec<BevyEntity> = {
        let world = app.world_mut();
        world
            .query_filtered::<BevyEntity, With<gui::project::TreeMesh>>()
            .iter(world)
            .collect()
    };
    assert_eq!(trees.len(), 3, "three pines are drawn as mesh trees");
    for tree in trees {
        app.world_mut().spawn((
            Mesh3d::default(),
            MeshMaterial3d(original.clone()),
            GltfMaterialName("PineBark".to_string()),
            ChildOf(tree),
        ));
    }
    app.world_mut()
        .resource_mut::<gui::project::TreeReportState>()
        .reported = true;
    let line = |app: &App| {
        app.world()
            .resource::<gui::project::PineMaterialsReport>()
            .0
            .clone()
    };
    let mark = |app: &mut App, marks: Vec<[i32; 3]>| {
        let mut message = delta(Vec::new(), Vec::new());
        message.designations = marks
            .into_iter()
            .map(|pos| Designation {
                pos,
                kind: DesignationKind::Cut,
            })
            .collect();
        apply_delta(app, message);
        app.update();
        app.update();
    };

    app.update();
    assert_eq!(line(&app), "gui trees: materials=1 [PineBark:3]");
    mark(&mut app, vec![[1, 1, 1], [5, 1, 1]]);
    assert_eq!(
        line(&app),
        "gui trees: materials=2 [PineBark:1, cut-tint:2]"
    );
    mark(&mut app, vec![[5, 1, 1]]);
    assert_eq!(
        line(&app),
        "gui trees: materials=2 [PineBark:2, cut-tint:1]"
    );
}
