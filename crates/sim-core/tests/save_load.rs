use sim_core::{
    DIG_WORK_TICKS, DesignationKind, Dims, DwarfColour, DwarfName, Epithet, Identity, ItemKind,
    Job, JobId, JobKind, JobState, LightKind, Material, Pos, Profession, Rect, SavedDwarf,
    SimCommand, Tile, World,
};

const MUTATED_POS: Pos = Pos { x: 0, y: 0, z: 0 };

#[test]
fn save_load_then_tick_matches_never_saved() {
    let mut saved = World::generate(42, Dims::DEFAULT);
    let mut control = World::generate(42, Dims::DEFAULT);
    let worker = saved.dwarves()[2].1;
    assert_eq!(worker, control.dwarves()[2].1);
    let dx = if worker.x + 15 < saved.dims().x as i32 {
        1
    } else {
        -1
    };
    for distance in 1..15 {
        let pos = Pos {
            x: worker.x + dx * distance,
            ..worker
        };
        for world in [&mut saved, &mut control] {
            assert!(world.set_tile(
                Pos {
                    z: pos.z - 1,
                    ..pos
                },
                Tile::Solid(Material::Stone),
            ));
            assert!(world.set_tile(pos, Tile::Empty));
        }
    }
    let designation_pos = Pos {
        x: worker.x + dx * 15,
        ..worker
    };
    for world in [&mut saved, &mut control] {
        // Solid floor under the dug tile, so the stone it drops is on standable ground and can
        // actually be picked up — without it the mid-haul save point below is unreachable.
        assert!(world.set_tile(
            Pos {
                z: designation_pos.z - 1,
                ..designation_pos
            },
            Tile::Solid(Material::Stone),
        ));
        assert!(world.set_tile(designation_pos, Tile::Solid(Material::Stone)));
    }
    // A SECOND dig that no dwarf can ever reach, so the designation set is never empty at the
    // save point. Without it this test is VACUOUS for designations, and the two sabotages
    // `to_save drops designations` and `from_save discards designations` both SURVIVED the
    // 2026-08-23 full mutation re-run because of it.
    //
    // The cause is worth stating, because it is the *fix* for vacuity that caused it: the save
    // point below is a stepped CONDITION — the first tick a dwarf is holding a stone — chosen so
    // it "moves with the sim instead of going quietly vacuous". But a dwarf can only hold a stone
    // AFTER the dig completed, and a designation is deleted the instant its job completes
    // (`lib.rs:883,898`, the same line for "dug out" as for "cancelled"). So at the save point the
    // designation set had emptied itself and the round trip asserted nothing about designations.
    //
    // A dig buried in the rock mass is unreachable by construction: `work_positions` requires a
    // dwarf on a STANDABLE tile at the same z, orthogonally adjacent, and standable means empty
    // with solid below. Wall the four orthogonal neighbours in and no standing position exists,
    // so the job is queued and retried forever and the designation never dies. That is the same
    // mechanism the 7.2 vehicle session saw live as a permanent field of blue marks.
    let dy = if worker.y + 10 < saved.dims().y as i32 {
        1
    } else {
        -1
    };
    let buried_pos = Pos {
        y: worker.y + dy * 10,
        ..worker
    };
    for world in [&mut saved, &mut control] {
        assert!(world.set_tile(buried_pos, Tile::Solid(Material::Stone)));
        for (nx, ny) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            // An out-of-bounds neighbour is not standable either, so a rejected write is fine.
            let _ = world.set_tile(
                Pos {
                    x: buried_pos.x + nx,
                    y: buried_pos.y + ny,
                    ..buried_pos
                },
                Tile::Solid(Material::Stone),
            );
        }
    }

    saved.drain_dirty();
    control.drain_dirty();
    let buried_designation = SimCommand::Designate {
        kind: DesignationKind::Dig,
        rect: Rect {
            min: buried_pos,
            max: buried_pos,
        },
    };
    saved.apply_command(buried_designation);
    control.apply_command(buried_designation);
    let designation = SimCommand::Designate {
        kind: DesignationKind::Dig,
        rect: Rect {
            min: designation_pos,
            max: designation_pos,
        },
    };
    let stockpile_pos = saved.dwarves()[0].1;
    let stockpile = SimCommand::PlaceStockpile {
        rect: Rect {
            min: stockpile_pos,
            max: stockpile_pos,
        },
    };
    saved.apply_command(designation);
    control.apply_command(designation);
    saved.apply_command(stockpile);
    control.apply_command(stockpile);

    // AC11: the save point is a stepped CONDITION, never a magic tick count — the first tick a
    // dwarf is actually holding a stone. That covers the dig, the haul job's creation, its claim
    // and the pick-up in one, and it moves with the sim instead of going quietly vacuous.
    //
    // 12.9 re-pin of the guard, 600 -> 1,000: the corridor above is one wide and a dead end, and an
    // idle dwarf wandering in it now stops the hauler (FR49, no swap). The hauler backs out, the
    // idle dwarf follows it to the mouth and steps aside, and the hauler walks back in. The
    // pick-up now lands at tick 691.
    while saved.carrying().iter().all(|(_, item)| item.is_none()) {
        assert!(saved.tick() < 1_000, "no dwarf ever picked the stone up");
        saved.step();
        control.step();
        assert_eq!(saved.claims(), control.claims());
        assert_eq!(saved.carrying(), control.carrying());
    }
    let carrier = saved
        .carrying()
        .into_iter()
        .find_map(|(id, item)| item.map(|item| (id, item)))
        .expect("a dwarf holds a stone");
    let held = saved
        .claims()
        .into_iter()
        .find(|(id, _)| *id == carrier.0)
        .and_then(|(_, job)| job)
        .expect("a carrying dwarf holds that stone's haul job");
    assert_eq!(
        saved
            .jobs()
            .iter()
            .find(|job| job.id == held)
            .map(|job| job.kind),
        Some(JobKind::Haul { item: carrier.1 })
    );
    // THE GUARD. If this ever fails, the save point has drifted past the last surviving
    // designation and the round-trip assertions below stop covering designations at all — which
    // is exactly how this test went vacuous before. Assert the state the coverage depends on
    // rather than trusting that it holds.
    assert!(
        !saved.designations().is_empty(),
        "no designation survives to the save point, so the round trip below cannot cover \
         designation save/load — see the buried dig above"
    );
    assert!(saved.set_tile(MUTATED_POS, Tile::Empty));
    assert!(control.set_tile(MUTATED_POS, Tile::Empty));

    let mut loaded = World::from_save(saved.to_save());
    for _ in 0..200 {
        loaded.step();
        control.step();
        assert_eq!(loaded.tick(), control.tick());
        assert_eq!(loaded.dwarves(), control.dwarves());
        assert_eq!(loaded.tiles(), control.tiles());
        assert_eq!(loaded.jobs(), control.jobs());
        assert_eq!(loaded.claims(), control.claims());
        assert_eq!(loaded.carrying(), control.carrying());
        assert_eq!(loaded.identities(), control.identities());
        assert_eq!(loaded.professions(), control.professions());
        assert_eq!(loaded.items(), control.items());
        assert_eq!(loaded.item_kinds(), control.item_kinds());
        assert_eq!(loaded.emitters(), control.emitters());
        assert_eq!(loaded.designations(), control.designations());
        assert_eq!(loaded.zones(), control.zones());
        assert_eq!(loaded.plants(), control.plants());
        assert_eq!(loaded.item_counts(), control.item_counts());
    }
}

/// 12.12 AC 4: a world with one goal completed and the next one in progress. The completed goal's
/// stock is then removed, so only the saved `goals_completed` (not a recount) can say it is done.
#[test]
fn save_load_with_a_goal_done_and_the_next_in_progress_matches_never_saved() {
    let at = |x: i32| Pos { x, y: 0, z: 1 };
    let build = || {
        let mut save = World::generate(42, Dims::DEFAULT).to_save();
        let mut id = save.next_id;
        // Ten logs stored on cells 0..10 and four tetrahedrite on cells 20..24.
        for x in (0..10).chain(20..24) {
            let kind = if x < 10 {
                ItemKind::Wood
            } else {
                ItemKind::Tetrahedrite
            };
            save.items.push((id, at(x), kind, 1));
            save.zones.push(at(x));
            id += 1;
        }
        save.next_id = id;
        World::from_save(save)
    };
    let mut saved = build();
    let mut control = build();
    for world in [&mut saved, &mut control] {
        world.step();
        let goals = world.goals();
        assert!(goals[0].completed && goals[0].progress == 10, "{goals:?}");
        // Remove the wood's pile: the goal stays done and its count follows the stock down.
        world.apply_command(SimCommand::RemoveStockpile {
            rect: Rect {
                min: at(0),
                max: at(9),
            },
        });
        world.step();
    }
    // THE GUARD: wood done with no stock left, tetrahedrite in progress and not done.
    let goals = saved.goals();
    assert!(goals[0].completed && goals[0].progress == 0, "{goals:?}");
    assert!(
        !goals[1].completed && goals[1].progress == 4,
        "the next goal must be in progress: {goals:?}"
    );

    let mut loaded = World::from_save(saved.to_save());
    assert_eq!(loaded.goals(), saved.goals());
    for _ in 0..200 {
        loaded.step();
        control.step();
        assert_eq!(loaded.goals(), control.goals());
        assert_eq!(loaded.items(), control.items());
        assert_eq!(loaded.dwarves(), control.dwarves());
        assert_eq!(loaded.zones(), control.zones());
    }
}

#[test]
fn a_world_saved_after_a_reassignment_loads_with_the_new_trade_and_steps_identically() {
    let mut saved = World::generate(sim_core::DEFAULT_SEED, Dims::DEFAULT);
    let mut control = World::generate(sim_core::DEFAULT_SEED, Dims::DEFAULT);
    let dwarf = saved.dwarves()[0].1;
    let channel = SimCommand::Designate {
        kind: DesignationKind::Channel,
        rect: Rect {
            min: Pos {
                x: dwarf.x + 2,
                ..dwarf
            },
            max: Pos {
                x: dwarf.x + 2,
                ..dwarf
            },
        },
    };
    saved.apply_command(channel);
    control.apply_command(channel);
    while saved.claims().iter().all(|(_, held)| held.is_none()) {
        assert!(saved.tick() < 200, "no miner ever held the channel");
        saved.step();
        control.step();
    }
    let holder = saved
        .claims()
        .into_iter()
        .find_map(|(id, held)| held.map(|_| id))
        .unwrap();
    let reassign = SimCommand::SetProfession {
        dwarf: holder,
        profession: Profession::Hauler,
    };
    saved.apply_command(reassign);
    control.apply_command(reassign);
    saved.step();
    control.step();
    assert!(saved.professions().contains(&(holder, Profession::Hauler)));

    let mut loaded = World::from_save(saved.to_save());
    assert!(loaded.professions().contains(&(holder, Profession::Hauler)));
    for _ in 0..200 {
        loaded.step();
        control.step();
        assert_eq!(loaded.professions(), control.professions());
        assert_eq!(loaded.claims(), control.claims());
        assert_eq!(loaded.jobs(), control.jobs());
        assert_eq!(loaded.dwarves(), control.dwarves());
    }
}

#[test]
fn a_world_saved_mid_cut_with_wood_on_the_ground_loads_and_steps_identically() {
    let mut saved = World::generate(sim_core::DEFAULT_SEED, Dims::DEFAULT);
    let mut control = World::generate(sim_core::DEFAULT_SEED, Dims::DEFAULT);
    // Tree A (73,59) then tree B (73,56): A's logs lie at its base while Nain works B's cut.
    let a_base = Pos {
        x: 73,
        y: 59,
        z: 12,
    };
    let b_base = Pos {
        x: 73,
        y: 56,
        z: 13,
    };
    let cut = |base: Pos| SimCommand::Designate {
        kind: DesignationKind::Cut,
        rect: Rect {
            min: base,
            max: base,
        },
    };
    for world in [&mut saved, &mut control] {
        assert_eq!(world.apply_command(cut(a_base)), None);
    }
    while saved.items().is_empty() {
        assert!(saved.tick() < 3_000, "tree A was never felled");
        saved.step();
        control.step();
    }
    for world in [&mut saved, &mut control] {
        assert_eq!(world.apply_command(cut(b_base)), None);
    }
    let holds_a_cut = |world: &World| {
        world.claims().iter().any(|(_, held)| {
            world
                .jobs()
                .iter()
                .any(|job| Some(job.id) == *held && job.kind == JobKind::Cut)
        })
    };
    while !holds_a_cut(&saved) {
        assert!(saved.tick() < 3_000, "nobody ever held tree B's cut");
        saved.step();
        control.step();
    }
    // THE GUARD: the round trip below covers a cut in hand AND wood on the ground.
    assert!(saved.item_kinds().iter().all(|(_, k)| *k == ItemKind::Wood));
    assert_eq!(saved.item_kinds().len(), 4);

    let mut loaded = World::from_save(saved.to_save());
    assert_eq!(loaded.item_kinds(), saved.item_kinds());
    for _ in 0..300 {
        loaded.step();
        control.step();
        assert_eq!(loaded.tiles(), control.tiles());
        assert_eq!(loaded.jobs(), control.jobs());
        assert_eq!(loaded.claims(), control.claims());
        assert_eq!(loaded.items(), control.items());
        assert_eq!(loaded.item_kinds(), control.item_kinds());
        assert_eq!(loaded.designations(), control.designations());
        assert_eq!(loaded.dwarves(), control.dwarves());
    }
    assert!(
        loaded.item_kinds().len() > 4,
        "tree B was felled after the load"
    );
}

#[test]
fn save_round_trip_preserves_emitters() {
    let world = World::generate(42, Dims::DEFAULT);
    let expected = world.emitters();

    let loaded = World::from_save(world.to_save());

    assert_eq!(loaded.emitters(), expected);
}

#[test]
fn save_round_trip_restores_the_uniform_dwarf_lantern_without_saved_lantern_state() {
    let world = World::generate(42, Dims::DEFAULT);
    let expected = world.dwarves();
    let save = world.to_save();

    assert!(
        expected
            .iter()
            .all(|(_, _, _, light)| *light == LightKind::Lantern),
        "the generated world gives every dwarf the uniform lantern"
    );
    assert_eq!(
        save.dwarves.len(),
        expected.len(),
        "the existing saved dwarf records remain the complete saved dwarf state"
    );
    assert_eq!(World::from_save(save).dwarves(), expected);
}

#[test]
fn save_round_trip_preserves_a_mid_haul_carry() {
    let mut save = World::generate(42, Dims::DEFAULT).to_save();
    let stone = Pos { x: 9, y: 8, z: 7 };
    save.next_id = 13;
    save.items = vec![(12, stone, ItemKind::Wood, 1)];
    save.jobs = vec![Job {
        id: JobId(7),
        kind: JobKind::Haul { item: 12 },
        target: stone,
        created_tick: 3,
        retry_after: 0,
    }];
    save.next_job_id = 8;
    save.dwarves[0].current_job = Some(7);
    save.dwarves[0].carrying = Some(12);

    let round_trip = World::from_save(save).to_save();

    assert_eq!(
        round_trip.dwarves.len(),
        5,
        "a dwarf carrying nothing must still reach the save"
    );
    assert_eq!(round_trip.dwarves[0].carrying, Some(12));
    assert!(
        round_trip.dwarves[1..]
            .iter()
            .all(|dwarf| dwarf.carrying.is_none())
    );
    assert_eq!(round_trip.jobs[0].kind, JobKind::Haul { item: 12 });
    assert_eq!(round_trip.items, vec![(12, stone, ItemKind::Wood, 1)]);
}

#[test]
fn loading_does_not_reuse_entity_ids() {
    let world = World::generate(42, Dims::DEFAULT);
    let loaded = World::from_save(world.to_save());

    assert_eq!(loaded.to_save().next_id, 10);
}

#[test]
fn save_round_trip_preserves_items_and_current_job() {
    let mut save = World::generate(42, Dims::DEFAULT).to_save();
    let target = Pos { x: 9, y: 8, z: 7 };
    save.next_id = 13;
    save.items = vec![(12, target, ItemKind::Stone, 1)];
    save.jobs = vec![Job {
        id: JobId(7),
        kind: JobKind::Dig,
        target,
        created_tick: 3,
        retry_after: 29,
    }];
    save.next_job_id = 8;
    save.dwarves[0].current_job = Some(7);
    save.dwarves[0].work_progress = 3;

    let round_trip = World::from_save(save).to_save();

    assert_eq!(round_trip.items, vec![(12, target, ItemKind::Stone, 1)]);
    assert_eq!(round_trip.jobs.len(), 1);
    assert_eq!(round_trip.jobs[0].id, JobId(7));
    assert_eq!(round_trip.jobs[0].kind, JobKind::Dig);
    assert_eq!(round_trip.jobs[0].target, target);
    assert_eq!(round_trip.jobs[0].created_tick, 3);
    assert_eq!(round_trip.jobs[0].retry_after, 29);
    assert_eq!(round_trip.next_job_id, 8);
    assert_eq!(round_trip.dwarves[0].current_job, Some(7));
    assert_eq!(round_trip.dwarves[0].work_progress, 3);
}

#[test]
fn save_load_preserves_in_progress_work() {
    let mut control = World::generate(42, Dims::DEFAULT);
    // A dig is claimed by a miner only; seeds assign trades in different orders.
    let miner = control
        .professions()
        .into_iter()
        .find(|(_, profession)| *profession == Profession::Miner)
        .unwrap()
        .0;
    let worker = control
        .dwarves()
        .into_iter()
        .find(|(id, ..)| *id == miner)
        .unwrap()
        .1;
    let target = Pos {
        x: worker.x + 1,
        ..worker
    };
    assert!(control.set_tile(target, Tile::Solid(Material::Stone)));
    control.drain_dirty();
    control.apply_command(SimCommand::Designate {
        kind: DesignationKind::Dig,
        rect: Rect {
            min: target,
            max: target,
        },
    });
    while !control
        .dwarves()
        .iter()
        .any(|(_, _, state, _)| *state == JobState::Work)
    {
        assert!(control.tick() < 100, "adjacent dig never reached work");
        control.step();
    }
    control.step();

    let mut loaded = World::from_save(control.to_save());
    for _ in 0..6 {
        control.step();
        loaded.step();
        assert_eq!(loaded.dwarves(), control.dwarves());
        assert_eq!(loaded.jobs(), control.jobs());
        assert_eq!(loaded.claims(), control.claims());
        assert_eq!(loaded.items(), control.items());
        assert_eq!(loaded.tile(target), control.tile(target));
    }
}

#[test]
fn save_load_recomputes_every_path_invalidated_by_another_dig() {
    let dims = Dims { x: 7, y: 3, z: 3 };
    let index = |pos: Pos| {
        pos.x as usize
            + pos.y as usize * dims.x as usize
            + pos.z as usize * dims.x as usize * dims.y as usize
    };
    let mut tiles = vec![Tile::Solid(Material::Stone); (dims.x * dims.y * dims.z) as usize];
    for x in 0..=5 {
        tiles[index(Pos { x, y: 1, z: 2 })] = Tile::Empty;
    }
    let walking_start = Pos { x: 0, y: 1, z: 2 };
    let walking_target = Pos { x: 6, y: 1, z: 2 };
    let digging_start = Pos { x: 3, y: 0, z: 1 };
    let digging_target = Pos { x: 3, y: 1, z: 1 };
    tiles[index(digging_start)] = Tile::Empty;

    let mut save = World::generate(42, Dims::DEFAULT).to_save();
    save.tick = 100;
    save.dims = dims;
    save.tiles = tiles;
    save.next_id = 2;
    save.dwarves = vec![
        SavedDwarf {
            id: 0,
            pos: walking_start,
            state: JobState::Walk,
            home: walking_start,
            cooldown: 10,
            current_job: Some(0),
            work_progress: 0,
            carrying: None,
            identity: Identity {
                name: DwarfName::Durin,
                epithet: Epithet::Ironhand,
                colour: DwarfColour::Red,
            },
            profession: Profession::Miner,
            path: Vec::new(),
            clearing: None,
            squeeze: None,
            arriving: None,
            hunger: 0,
            idle: sim_core::Idle::Wander { until: 0 },
        },
        SavedDwarf {
            id: 1,
            pos: digging_start,
            state: JobState::Work,
            home: digging_start,
            cooldown: 10,
            current_job: Some(1),
            work_progress: DIG_WORK_TICKS,
            carrying: None,
            identity: Identity {
                name: DwarfName::Nori,
                epithet: Epithet::Ironhand,
                colour: DwarfColour::Blue,
            },
            profession: Profession::Miner,
            path: Vec::new(),
            clearing: None,
            squeeze: None,
            arriving: None,
            hunger: 0,
            idle: sim_core::Idle::Wander { until: 0 },
        },
    ];
    save.designations = vec![
        (walking_target, DesignationKind::Dig),
        (digging_target, DesignationKind::Dig),
    ];
    save.zones.clear();
    save.jobs = vec![
        Job {
            id: JobId(0),
            kind: JobKind::Dig,
            target: walking_target,
            created_tick: 0,
            retry_after: 0,
        },
        Job {
            id: JobId(1),
            kind: JobKind::Dig,
            target: digging_target,
            created_tick: 0,
            retry_after: 0,
        },
    ];
    save.next_job_id = 2;
    save.items.clear();

    let mut control = World::from_save(save);
    control.step();
    assert_eq!(control.tile(digging_target), Some(Tile::Empty));
    let mut loaded = World::from_save(control.to_save());

    for _ in 0..5 {
        control.step();
        loaded.step();
        assert_eq!(loaded.dwarves(), control.dwarves());
        assert_eq!(loaded.jobs(), control.jobs());
        assert_eq!(loaded.claims(), control.claims());
        assert_eq!(loaded.items(), control.items());
        assert_eq!(loaded.tiles(), control.tiles());
    }
}

#[test]
fn loading_starts_with_no_dirty_tiles() {
    let mut world = World::generate(42, Dims::DEFAULT);
    assert!(world.set_tile(MUTATED_POS, Tile::Empty));

    let mut loaded = World::from_save(world.to_save());

    assert!(loaded.drain_dirty().is_empty());
}

#[test]
fn save_orders_dwarves_by_id() {
    let world = World::generate(42, Dims::DEFAULT);
    let mut save = world.to_save();
    save.dwarves.reverse();

    let ids: Vec<_> = World::from_save(save)
        .to_save()
        .dwarves
        .into_iter()
        .map(|dwarf| dwarf.id)
        .collect();

    assert_eq!(ids, vec![0, 1, 2, 3, 4]);
}

// 12.9 AC7. A world saved while an idle dwarf follows an exit path must load and tick exactly
// like the never-saved one. Dead-end tunnel (room x 6..=10, tunnel x 11..=16, rock at x 17): the
// idle woodcutter 1 stands on the only work position of a dig, miner 0 is in the tunnel between it
// and the room. The miner backs out and the idle dwarf follows it out on an exit `Path`, which no
// fresh A* or wander roll would reproduce. A dwarf loaded without that path wanders instead.
#[test]
fn save_load_keeps_the_exit_path_of_an_idle_dwarf_leaving_a_dead_end() {
    let dims = Dims::DEFAULT;
    let index = |pos: Pos| {
        pos.x as usize
            + pos.y as usize * dims.x as usize
            + pos.z as usize * dims.x as usize * dims.y as usize
    };
    let (z, row) = (5, 20);
    let at = |x: i32, y: i32| Pos { x, y, z };
    let mut tiles = vec![Tile::Solid(Material::Stone); (dims.x * dims.y * dims.z) as usize];
    for x in 6..=10 {
        for y in row - 3..=row + 3 {
            tiles[index(at(x, y))] = Tile::Empty;
        }
    }
    for x in 11..=16 {
        tiles[index(at(x, row))] = Tile::Empty;
    }
    let east_end = at(17, row);

    let dwarf = |id: u32, pos: Pos, name: DwarfName, colour: DwarfColour| SavedDwarf {
        id,
        pos,
        state: JobState::Walk,
        home: pos,
        cooldown: 0,
        current_job: None,
        work_progress: 0,
        carrying: None,
        identity: Identity {
            name,
            epithet: Epithet::Ironhand,
            colour,
        },
        profession: Profession::Miner,
        path: Vec::new(),
        clearing: None,
        squeeze: None,
        arriving: None,
        hunger: 0,
        idle: sim_core::Idle::Wander { until: 0 },
    };
    let mut save = World::generate(42, dims).to_save();
    save.tick = 100;
    save.tiles = tiles;
    save.next_id = 2;
    save.dwarves = vec![
        dwarf(0, at(13, row), DwarfName::Durin, DwarfColour::Red),
        SavedDwarf {
            profession: Profession::Woodcutter,
            ..dwarf(1, at(16, row), DwarfName::Nori, DwarfColour::Blue)
        },
    ];
    save.designations = vec![(east_end, DesignationKind::Dig)];
    save.zones.clear();
    save.items.clear();
    save.jobs = [east_end]
        .into_iter()
        .enumerate()
        .map(|(id, target)| Job {
            id: JobId(id as u32),
            kind: JobKind::Dig,
            target,
            created_tick: 0,
            retry_after: 0,
        })
        .collect();
    save.next_job_id = 1;

    // Save the first tick the idle dwarf is at x 14, two cells out: mid exit path.
    let mut control = World::from_save(save);
    while control.dwarves()[1].1.x > 14 {
        assert!(control.tick() < 600, "the idle dwarf never got to x 14");
        control.step();
    }
    let leaving = control.dwarves()[1].1;
    assert_eq!(
        control.claims()[1],
        (control.dwarves()[1].0, None),
        "dwarf 1 must be idle"
    );

    let mut loaded = World::from_save(control.to_save());
    let mut xs = vec![leaving.x];
    for _ in 0..400 {
        control.step();
        loaded.step();
        assert_eq!(loaded.dwarves(), control.dwarves());
        assert_eq!(loaded.claims(), control.claims());
        assert_eq!(loaded.jobs(), control.jobs());
        let x = control.dwarves()[1].1.x;
        if xs.last() != Some(&x) {
            xs.push(x);
        }
    }
    // Precondition: the idle dwarf kept walking WEST out of the tunnel, one cell per step and
    // never back toward the face, which is what the saved path makes it do. (Without it the dwarf
    // wanders on a roll, and the loaded world diverges.)
    assert!(
        xs[..4].windows(2).all(|pair| pair[1] == pair[0] - 1),
        "the idle dwarf did not walk out on its exit path: {xs:?}"
    );
    assert!(control.jobs().is_empty(), "the dig should have completed");
}

#[test]
fn a_world_with_ore_items_lying_and_carried_saves_loads_and_steps_identically() {
    let mut saved = World::generate(42, Dims::DEFAULT);
    let mut control = World::generate(42, Dims::DEFAULT);
    let worker = saved.dwarves()[2].1;
    let tetrahedrite = Pos {
        x: worker.x + 1,
        ..worker
    };
    let bloodstone = Pos {
        x: worker.x - 1,
        ..worker
    };
    let pile = saved.dwarves()[0].1;
    for world in [&mut saved, &mut control] {
        for (at, material) in [
            (tetrahedrite, Material::Tetrahedrite),
            (bloodstone, Material::Bloodstone),
        ] {
            assert!(world.set_tile(Pos { z: at.z - 1, ..at }, Tile::Solid(Material::Stone)));
            assert!(world.set_tile(at, Tile::Solid(material)));
        }
        world.apply_command(SimCommand::PlaceStockpile {
            rect: Rect {
                min: pile,
                max: pile,
            },
        });
        world.apply_command(SimCommand::Designate {
            kind: DesignationKind::Dig,
            rect: Rect {
                min: bloodstone,
                max: tetrahedrite,
            },
        });
    }
    // THE GUARD: stop with ore on the ground and a dwarf carrying one.
    let carried_and_lying = |world: &World| {
        let kinds = world.item_kinds();
        kinds.len() == 2
            && kinds
                .iter()
                .all(|(_, kind)| matches!(kind, ItemKind::Tetrahedrite | ItemKind::Bloodstone))
            && world
                .to_save()
                .dwarves
                .iter()
                .any(|dwarf| dwarf.carrying.is_some())
    };
    while !carried_and_lying(&saved) {
        assert!(saved.tick() < 3_000, "never had ore both lying and carried");
        saved.step();
        control.step();
    }

    let mut loaded = World::from_save(saved.to_save());
    assert_eq!(loaded.item_kinds(), saved.item_kinds());
    for _ in 0..600 {
        loaded.step();
        control.step();
        assert_eq!(loaded.tiles(), control.tiles());
        assert_eq!(loaded.jobs(), control.jobs());
        assert_eq!(loaded.claims(), control.claims());
        assert_eq!(loaded.items(), control.items());
        assert_eq!(loaded.item_kinds(), control.item_kinds());
        assert_eq!(loaded.dwarves(), control.dwarves());
    }
    assert!(
        loaded.items().iter().any(|(_, at)| *at == pile),
        "no ore item reached the pile after the load"
    );
}

#[test]
fn a_world_saved_before_12_10_loads_ore_less_and_ticks() {
    let mut save = World::generate(42, Dims::DEFAULT).to_save();
    let ore = |tile: &Tile| {
        matches!(
            tile,
            Tile::Solid(Material::Tetrahedrite | Material::Bloodstone)
        )
    };
    let had_ore = save.tiles.iter().filter(|tile| ore(tile)).count();
    assert!(had_ore > 0, "the generated world must hold ore to strip");
    // A pre-12.10 save is exactly this: every tile one of the six old materials, no ore items.
    for tile in &mut save.tiles {
        if ore(tile) {
            *tile = Tile::Solid(Material::Stone);
        }
    }
    let mut world = World::from_save(save);
    assert!(!world.tiles().iter().any(ore));
    for _ in 0..50 {
        world.step();
    }
    assert_eq!(world.tick(), 50);
    assert!(
        !world.tiles().iter().any(ore),
        "loading must not regenerate ore"
    );
}

// 12.11 review run 1 (HIGH): a save taken at ANY tick of a miner's clear (walk to the stone, lift,
// carry, set-down) steps exactly like the never-saved world. The stone lies on a channel mark at
// DEFAULT_SEED's staircase site, so the mark's miner must carry it aside before he cuts.
#[test]
fn a_world_saved_at_every_tick_of_a_clear_loads_and_steps_identically() {
    let site = Pos { x: 61, y: 62, z: 9 };
    let fixture = || {
        let mut save = World::generate(sim_core::DEFAULT_SEED, Dims::DEFAULT).to_save();
        let id = save.next_id;
        save.next_id += 1;
        save.items.push((id, site, ItemKind::Stone, 1));
        let mut world = World::from_save(save);
        assert_eq!(world.tile(site), Some(Tile::Empty), "the site moved");
        assert_eq!(
            world.apply_command(SimCommand::Designate {
                kind: DesignationKind::Channel,
                rect: Rect {
                    min: site,
                    max: site,
                },
            }),
            None
        );
        (world, id)
    };
    // The window: from the miner's claim to the mark's completion.
    let (mut control, stone) = fixture();
    while control.claims().iter().all(|(_, held)| held.is_none()) {
        assert!(control.tick() < 500, "no miner ever claimed the channel");
        control.step();
    }
    let first = control.tick();
    let mut carried = false;
    while !control.designations().is_empty() {
        assert!(
            control.tick() < first + 2_000,
            "the channel never completed"
        );
        control.step();
        carried |= control
            .carrying()
            .iter()
            .any(|(_, held)| *held == Some(stone));
    }
    let last = control.tick();
    assert!(
        carried,
        "the miner never carried the stone, so no clear was saved"
    );

    let mut diverged = Vec::new();
    for save_tick in first..last {
        let (mut control, _) = fixture();
        while control.tick() < save_tick {
            control.step();
        }
        let mut loaded = World::from_save(control.to_save());
        for _ in save_tick..last + 20 {
            loaded.step();
            control.step();
            if loaded.dwarves() != control.dwarves()
                || loaded.items() != control.items()
                || loaded.carrying() != control.carrying()
                || loaded.claims() != control.claims()
                || loaded.clearing() != control.clearing()
            {
                diverged.push((save_tick, control.tick()));
                break;
            }
        }
    }
    assert!(
        diverged.is_empty(),
        "saves taken mid-clear diverged from the never-saved world (save tick, first diverged \
         tick): {diverged:?}"
    );
}

// 13.4 AC4: a save taken at ANY tick of a stand-off (a miner held by an idle woodcutter in a sealed
// two-cell pocket, until the wait has run and they trade tiles) steps exactly like the never-saved
// world. A load that drops the stand-off timer restarts the wait, so the swap lands later and the
// worlds part. 13.8b: was two head-on miners in a one-wide tunnel; head-on job-holders now swap on
// the first look, with no timer, so only an idle blocker leaves one to save.
#[test]
fn a_world_saved_at_every_tick_of_a_stand_off_loads_and_steps_identically() {
    let dims = Dims::DEFAULT;
    let index = |pos: Pos| {
        pos.x as usize
            + pos.y as usize * dims.x as usize
            + pos.z as usize * dims.x as usize * dims.y as usize
    };
    let (z, row) = (5, 20);
    let at = |x: i32, y: i32| Pos { x, y, z };
    let mut tiles = vec![Tile::Solid(Material::Stone); (dims.x * dims.y * dims.z) as usize];
    for x in 15..=16 {
        tiles[index(at(x, row))] = Tile::Empty;
    }
    // Miner 1 digs the pocket's east wall from its east cell, where idle woodcutter 0 stands with
    // no way out. The holder's id is 1 and the blocker's 0, so a timer written or read as blocker 1
    // is wrong.
    let east_end = at(17, row);
    let dwarf = |id: u32, pos: Pos, name: DwarfName, colour: DwarfColour, profession| SavedDwarf {
        id,
        pos,
        state: JobState::Walk,
        home: pos,
        cooldown: 0,
        current_job: None,
        work_progress: 0,
        carrying: None,
        identity: Identity {
            name,
            epithet: Epithet::Ironhand,
            colour,
        },
        profession,
        path: Vec::new(),
        clearing: None,
        squeeze: None,
        arriving: None,
        hunger: 0,
        idle: sim_core::Idle::Wander { until: 0 },
    };
    let fixture = || {
        let mut save = World::generate(42, dims).to_save();
        save.tick = 100;
        save.tiles = tiles.clone();
        save.next_id = 2;
        save.dwarves = vec![
            dwarf(
                0,
                at(16, row),
                DwarfName::Durin,
                DwarfColour::Red,
                Profession::Woodcutter,
            ),
            dwarf(
                1,
                at(15, row),
                DwarfName::Nori,
                DwarfColour::Blue,
                Profession::Miner,
            ),
        ];
        save.designations = vec![(east_end, DesignationKind::Dig)];
        save.zones.clear();
        save.items.clear();
        save.jobs = vec![Job {
            id: JobId(0),
            kind: JobKind::Dig,
            target: east_end,
            created_tick: 0,
            retry_after: 0,
        }];
        save.next_job_id = 1;
        World::from_save(save)
    };
    let paths = |world: &World| -> Vec<Vec<Pos>> {
        world
            .to_save()
            .dwarves
            .into_iter()
            .map(|d| d.path)
            .collect()
    };
    let squeezing = |world: &World| world.to_save().dwarves.iter().any(|d| d.squeeze.is_some());

    // The window: from tick 100 to the swap (the two traded tiles between consecutive ticks).
    let mut control = fixture();
    let mut stood_off = false;
    let mut last = None;
    while last.is_none() {
        assert!(control.tick() < 400, "the two never swapped");
        let before: Vec<Pos> = control.dwarves().iter().map(|d| d.1).collect();
        control.step();
        let now: Vec<Pos> = control.dwarves().iter().map(|d| d.1).collect();
        stood_off |= squeezing(&control);
        if now[0] == before[1] && now[1] == before[0] && before[0] != before[1] {
            last = Some(control.tick());
        }
    }
    let last = last.unwrap();
    assert!(stood_off, "no stand-off timer ever ran, so none was saved");

    let mut diverged = Vec::new();
    let mut saved_a_timer = false;
    for save_tick in 100..=last {
        let mut control = fixture();
        while control.tick() < save_tick {
            control.step();
        }
        let saved = control.to_save();
        saved_a_timer |= saved.dwarves.iter().any(|d| d.squeeze.is_some());
        // Only the miner (dwarf 1) times this stand-off, and his blocker is the woodcutter (0): the
        // idle woodcutter never holds a path to be blocked on.
        for d in &saved.dwarves {
            if let Some(squeeze) = &d.squeeze {
                assert_eq!(
                    (d.id, squeeze.blocker),
                    (1, 0),
                    "dwarf {} saved a stand-off timer naming the wrong blocker at tick {save_tick}",
                    d.id
                );
            }
        }
        let mut loaded = World::from_save(control.to_save());
        for _ in save_tick..last + 40 {
            loaded.step();
            control.step();
            if loaded.dwarves() != control.dwarves()
                || loaded.claims() != control.claims()
                || loaded.jobs() != control.jobs()
                || paths(&loaded) != paths(&control)
            {
                diverged.push((save_tick, control.tick()));
                break;
            }
        }
    }
    assert!(
        saved_a_timer,
        "no save in the window carried a stand-off timer"
    );
    assert!(
        diverged.is_empty(),
        "saves taken mid-stand-off diverged from the never-saved world (save tick, first \
         diverged tick): {diverged:?}"
    );
}

/// 13.6 AC 2: a 256² crew-200 world is the same world however it got to its tick. Ticks stay few:
/// debug steps this world at about 29 ms a tick.
#[test]
fn a_256_crew_200_world_saves_loads_and_steps_identically() {
    let mut never_saved = World::generate_with_crew(42, Dims::FRESH, 200);
    // AC 2: the same seed, dims and crew generate the same world.
    let twin = World::generate_with_crew(42, Dims::FRESH, 200);
    let encode = |world: &World| serde_json::to_vec(&world.to_save()).expect("a world encodes");
    assert_eq!(encode(&never_saved), encode(&twin));
    drop(twin);

    for _ in 0..10 {
        never_saved.step();
    }
    let saved = encode(&never_saved);
    println!("256² crew-200 to_save bytes at tick 10: {}", saved.len());
    let state = serde_json::from_slice(&saved).expect("a save decodes");
    let mut loaded = World::from_save(state);
    assert_eq!(loaded.dwarves().len(), 200);
    assert_eq!(loaded.dims(), Dims::FRESH);
    for _ in 0..20 {
        never_saved.step();
        loaded.step();
    }
    assert_eq!(loaded.tick(), 30);
    assert_eq!(loaded.dwarves(), never_saved.dwarves());
    assert_eq!(loaded.jobs(), never_saved.jobs());
    assert_eq!(encode(&loaded), encode(&never_saved));
}

fn encode(world: &World) -> Vec<u8> {
    serde_json::to_vec(&world.to_save()).expect("a world encodes")
}

fn step_to(world: &mut World, tick: u64) {
    while world.tick() < tick {
        world.step();
    }
}

/// 13.8 AC 4: arrivals are seeded from the world seed and the tick alone, so two worlds agree.
#[test]
fn same_seed_arrival_worlds_are_identical_after_three_periods() {
    let mut a = World::generate_with_arrivals(sim_core::DEFAULT_SEED, Dims::DEFAULT, 5);
    let mut b = World::generate_with_arrivals(sim_core::DEFAULT_SEED, Dims::DEFAULT, 5);
    step_to(&mut a, 3 * sim_core::ARRIVAL_PERIOD);
    step_to(&mut b, 3 * sim_core::ARRIVAL_PERIOD);

    assert!(
        a.dwarves().len() > 5,
        "the worlds must have grown to compare anything"
    );
    assert_eq!(encode(&a), encode(&b));
}

/// 13.8 AC 4: turning arrivals on shifts no embark draw, so up to the first period the two worlds
/// are the same world apart from the setting itself.
#[test]
fn arrivals_on_and_off_agree_until_the_first_period() {
    let seed = sim_core::DEFAULT_SEED;
    let mut off = World::generate(seed, Dims::DEFAULT);
    let mut on = World::generate_with_arrivals(seed, Dims::DEFAULT, 5);
    step_to(&mut off, sim_core::ARRIVAL_PERIOD - 1);
    step_to(&mut on, sim_core::ARRIVAL_PERIOD - 1);
    let mut on_save = on.to_save();
    assert!(on_save.arrivals && !off.to_save().arrivals);
    on_save.arrivals = false;

    assert_eq!(
        serde_json::to_vec(&on_save).unwrap(),
        encode(&off),
        "the setting must be the only difference"
    );
    step_to(&mut off, sim_core::ARRIVAL_PERIOD);
    step_to(&mut on, sim_core::ARRIVAL_PERIOD);
    assert_eq!(off.dwarves().len(), 5);
    assert!(on.dwarves().len() > 5);
}

/// 13.8 AC 7: a save taken while a group walks in carries each dwarf's destination, so the loaded
/// world steps on exactly like the never-saved one.
#[test]
fn a_save_made_while_a_group_walks_in_reloads_identically() {
    let mut control = World::generate_with_arrivals(sim_core::DEFAULT_SEED, Dims::DEFAULT, 5);
    while control.arriving_count() == 0 {
        control.step();
        assert!(
            control.tick() < 2 * sim_core::ARRIVAL_PERIOD,
            "nobody ever arrived"
        );
    }
    // Walking by now: the saved paths and cooldowns are mid-walk, not just-spawned.
    let walking = control.tick() + 100;
    step_to(&mut control, walking);
    let save = serde_json::to_vec(&control.to_save()).unwrap();
    assert!(
        control
            .to_save()
            .dwarves
            .iter()
            .any(|dwarf| dwarf.arriving.is_some()),
        "the save must hold a walking arrival"
    );
    let mut loaded = World::from_save(serde_json::from_slice(&save).expect("a save decodes"));

    let end = control.tick() + 300;
    step_to(&mut control, end);
    step_to(&mut loaded, end);
    assert_eq!(encode(&loaded), encode(&control));
}

/// 13.8 AC 8 (sim half): the setting decides, and a save keeps it.
#[test]
fn the_arrivals_setting_decides_the_crew_and_survives_a_save() {
    let seed = sim_core::DEFAULT_SEED;
    let mut off = World::generate(seed, Dims::DEFAULT);
    let mut on = World::generate_with_arrivals(seed, Dims::DEFAULT, 5);
    step_to(&mut off, 3 * sim_core::ARRIVAL_PERIOD);
    step_to(&mut on, 3 * sim_core::ARRIVAL_PERIOD);
    assert_eq!(off.dwarves().len(), 5);
    assert!(on.dwarves().len() > 5);

    for (world, setting) in [(&off, false), (&on, true)] {
        let bytes = serde_json::to_vec(&world.to_save()).unwrap();
        let loaded = World::from_save(serde_json::from_slice(&bytes).unwrap());
        assert_eq!(loaded.to_save().arrivals, setting);
    }
}

/// 13.8 AC 9: `epithet`, `arriving` and `arrivals` are required keys, and the unstripped save is
/// the control that loads.
#[test]
fn a_save_missing_an_arrivals_key_is_refused() {
    let mut world = World::generate_with_arrivals(sim_core::DEFAULT_SEED, Dims::DEFAULT, 5);
    step_to(&mut world, sim_core::ARRIVAL_PERIOD);
    let json: serde_json::Value = serde_json::to_value(world.to_save()).unwrap();
    assert!(
        serde_json::from_value::<sim_core::SaveState>(json.clone()).is_ok(),
        "the control must load"
    );

    let strip = |key: &str| {
        let mut json = json.clone();
        match key {
            "arrivals" => {
                json.as_object_mut()
                    .unwrap()
                    .remove(key)
                    .expect("a top-level key");
            }
            "arriving" => {
                for dwarf in json["dwarves"].as_array_mut().unwrap() {
                    dwarf
                        .as_object_mut()
                        .unwrap()
                        .remove(key)
                        .expect("a dwarf key");
                }
            }
            "epithet" => {
                for dwarf in json["dwarves"].as_array_mut().unwrap() {
                    dwarf["identity"]
                        .as_object_mut()
                        .unwrap()
                        .remove(key)
                        .expect("an identity key");
                }
            }
            _ => unreachable!(),
        }
        json
    };
    for key in ["epithet", "arriving", "arrivals"] {
        let refused = serde_json::from_value::<sim_core::SaveState>(strip(key));
        assert!(refused.is_err(), "a save without `{key}` loaded");
    }
}

/// 13.9 AC 8 (amended): saved mid-trip, a hauler carrying berries with count 2 and holding a
/// forage job, one bush mid-regrowth. The load must walk, forage, deliver and regrow on the very
/// ticks the never-saved world does, the counts included.
#[test]
fn a_world_saved_mid_trip_with_two_berries_in_hand_loads_and_steps_identically() {
    let mut saved = World::generate(sim_core::DEFAULT_SEED, Dims::DEFAULT);
    let camp = saved.camp_origin();
    let mut plants: Vec<Pos> = saved.plants().into_iter().map(|(pos, _)| pos).collect();
    plants.sort_by_key(|pos| ((pos.x - camp.x).abs() + (pos.y - camp.y).abs(), *pos));
    // Three bushes within reach of each other, so one trip takes all of them.
    let near = |a: &Pos, b: &Pos| a.x.abs_diff(b.x) + a.y.abs_diff(b.y) + a.z.abs_diff(b.z) <= 8;
    let marked: Vec<Pos> = plants
        .iter()
        .find_map(|first| {
            let group: Vec<Pos> = plants
                .iter()
                .filter(|other| near(first, other))
                .copied()
                .take(3)
                .collect();
            (group.len() == 3 && group.iter().all(|a| group.iter().all(|b| near(a, b))))
                .then_some(group)
        })
        .expect("three bushes in reach of each other");
    let hauler = saved.dwarves()[0].0;
    let miners: Vec<_> = saved.dwarves().iter().skip(1).map(|d| d.0).collect();
    let mut control = World::generate(sim_core::DEFAULT_SEED, Dims::DEFAULT);
    let pile = Rect {
        min: Pos {
            x: camp.x + 3,
            ..camp
        },
        max: Pos {
            x: camp.x + 5,
            y: camp.y + 2,
            z: camp.z,
        },
    };
    for world in [&mut saved, &mut control] {
        let hauler_command = SimCommand::SetProfession {
            dwarf: hauler,
            profession: Profession::Hauler,
        };
        assert_eq!(world.apply_command(hauler_command), None);
        for miner in &miners {
            let command = SimCommand::SetProfession {
                dwarf: *miner,
                profession: Profession::Miner,
            };
            assert_eq!(world.apply_command(command), None);
        }
        assert_eq!(
            world.apply_command(SimCommand::PlaceStockpile { rect: pile }),
            None
        );
        for plant in &marked {
            let mark = SimCommand::Designate {
                kind: DesignationKind::Forage,
                rect: Rect {
                    min: *plant,
                    max: *plant,
                },
            };
            assert_eq!(world.apply_command(mark), None);
        }
    }

    let holds_a_forage = |world: &World| {
        world.claims().iter().any(|(_, held)| {
            world
                .jobs()
                .iter()
                .any(|job| Some(job.id) == *held && job.kind == JobKind::Forage)
        })
    };
    let load = |world: &World| {
        let carried = world.carrying().into_iter().find_map(|(_, item)| item)?;
        world
            .item_counts()
            .into_iter()
            .find_map(|(id, count)| (id.0 == carried).then_some(count))
    };
    let growing = |world: &World| world.plants().iter().filter(|(_, ripe)| !ripe).count();
    while !(load(&saved) == Some(2) && holds_a_forage(&saved)) {
        assert!(saved.tick() < 3_000, "never two in hand with a forage held");
        saved.step();
        control.step();
    }
    // THE GUARD: the round trip below covers a load of count 2, a held forage job, two bushes
    // mid-regrowth and a mark still standing, with the regrowth and the delivery still ahead.
    assert_eq!(growing(&saved), 2);
    assert_eq!(saved.designations().len(), 1);
    assert_eq!(saved.stored_count(), 0);

    let mut loaded = World::from_save(saved.to_save());
    assert_eq!(loaded.plants(), saved.plants());
    assert_eq!(loaded.item_counts(), saved.item_counts());
    // Pending plant changes are not saved (a load starts clean, like dirty tiles), so the control
    // forgets its own; each regrow's change must then land on the same tick in both.
    control.drain_plant_changes();
    let mut regrew = false;
    for _ in 0..(sim_core::REGROW_TICKS + 100) {
        let before = growing(&loaded);
        loaded.step();
        control.step();
        regrew |= growing(&loaded) < before;
        assert_eq!(loaded.plants(), control.plants());
        assert_eq!(loaded.designations(), control.designations());
        assert_eq!(loaded.jobs(), control.jobs());
        assert_eq!(loaded.claims(), control.claims());
        assert_eq!(loaded.carrying(), control.carrying());
        assert_eq!(loaded.items(), control.items());
        assert_eq!(loaded.item_kinds(), control.item_kinds());
        assert_eq!(loaded.item_counts(), control.item_counts());
        assert_eq!(loaded.dwarves(), control.dwarves());
        assert_eq!(loaded.drain_plant_changes(), control.drain_plant_changes());
    }
    assert!(regrew, "no plant regrew after the load");
    assert_eq!(loaded.stored_berries_count(), 3, "the three bushes landed");
}

/// 13.9 AC 8: `plants` and an item's `count` are required, and the unstripped save is the control.
#[test]
fn a_save_missing_a_plants_key_or_an_item_count_is_refused() {
    let mut world = World::generate(sim_core::DEFAULT_SEED, Dims::DEFAULT);
    let mut save = world.to_save();
    let id = save.next_id;
    save.next_id += 1;
    save.items
        .push((id, Pos { x: 0, y: 0, z: 1 }, ItemKind::Berries, 3));
    world = World::from_save(save);
    let json: serde_json::Value = serde_json::to_value(world.to_save()).unwrap();
    assert!(!json["plants"].as_array().unwrap().is_empty());
    assert_eq!(json["items"][0][3], 3, "the count is saved");
    assert!(json.get("forage").is_none(), "the forage area is gone");
    assert!(
        serde_json::from_value::<sim_core::SaveState>(json.clone()).is_ok(),
        "the control must load"
    );
    let mut stripped = json.clone();
    stripped
        .as_object_mut()
        .unwrap()
        .remove("plants")
        .expect("a key");
    assert!(
        serde_json::from_value::<sim_core::SaveState>(stripped).is_err(),
        "a save without `plants` loaded"
    );
    // An item written without its count, as before 13.9's amendment, is refused.
    let mut uncounted = json;
    uncounted["items"][0].as_array_mut().unwrap().pop();
    assert!(
        serde_json::from_value::<sim_core::SaveState>(uncounted).is_err(),
        "a save with an uncounted item loaded"
    );
}

/// A forage mark is a designation, so it saves and loads as one.
#[test]
fn a_forage_mark_round_trips_through_a_save() {
    let mut world = World::generate(sim_core::DEFAULT_SEED, Dims::DEFAULT);
    let plant = world.plants()[0].0;
    let mark = SimCommand::Designate {
        kind: DesignationKind::Forage,
        rect: Rect {
            min: plant,
            max: plant,
        },
    };
    assert_eq!(world.apply_command(mark), None);
    let bytes = serde_json::to_vec(&world.to_save()).unwrap();
    let loaded = World::from_save(serde_json::from_slice(&bytes).unwrap());
    assert_eq!(
        loaded.designations(),
        vec![(plant, DesignationKind::Forage)]
    );
}

// ---- 13.10: hunger ----

/// A hungry world: the default crew with hunger on, one dwarf about to eat and one miserable, a
/// pile with stored berries, and the default world's bushes.
fn hungry_world() -> World {
    let mut world = World::generate(42, Dims::DEFAULT).with_hunger();
    let camp = world.camp_origin();
    let pile = (3..12)
        .map(|r| Pos {
            x: camp.x + r,
            ..camp
        })
        .find(|cell| {
            world.tile(*cell) == Some(Tile::Empty)
                && matches!(
                    world.tile(Pos {
                        z: cell.z - 1,
                        ..*cell
                    }),
                    Some(Tile::Solid(_))
                )
        })
        .expect("a standable cell east of the camp");
    world.apply_command(SimCommand::PlaceStockpile {
        rect: Rect {
            min: pile,
            max: pile,
        },
    });
    let mut save = world.to_save();
    save.items.push((save.next_id, pile, ItemKind::Berries, 3));
    save.next_id += 1;
    for dwarf in &mut save.dwarves {
        dwarf.hunger = match dwarf.id {
            0 => sim_core::EAT_AT - 1,
            1 => sim_core::MISERABLE_AT,
            _ => 0,
        };
    }
    World::from_save(save)
}

/// AC 6 (NFR9): same seed and commands give the same hunger every tick, with the setting on.
#[test]
fn hunger_is_deterministic_tick_by_tick() {
    let mut a = hungry_world();
    let mut b = hungry_world();
    let mut ate = false;
    for _ in 0..600 {
        a.step();
        b.step();
        assert_eq!(a.hunger(), b.hunger(), "tick {}", a.tick());
        ate |= a
            .hunger()
            .iter()
            .any(|(id, hunger)| id.0 == 0 && *hunger == 0);
    }
    assert!(ate, "the hungry dwarf ate, so the run covered a meal");
}

/// AC 6 (AD-11): a world saved mid-meal (one dwarf eating with work under way, another miserable),
/// loaded and stepped past the meal, equals the never-saved world.
#[test]
fn a_world_saved_mid_meal_matches_the_never_saved_world() {
    let mut control = hungry_world();
    let mid_meal = |world: &World| {
        let save = world.to_save();
        let jobs: Vec<Job> = save.jobs.clone();
        save.dwarves.iter().any(|dwarf| {
            dwarf.work_progress > 0
                && jobs.iter().any(|job| {
                    Some(job.id.0) == dwarf.current_job
                        && matches!(job.kind, JobKind::Eat { .. } | JobKind::EatPlant)
                })
        })
    };
    let mut steps = 0;
    while !mid_meal(&control) {
        control.step();
        steps += 1;
        assert!(steps < 1000, "no meal under way within 1000 ticks");
    }
    assert!(
        control.miserable().iter().any(|(_, miserable)| *miserable),
        "a miserable dwarf in the save"
    );
    let mut loaded = World::from_save(
        serde_json::from_str(&serde_json::to_string(&control.to_save()).unwrap()).unwrap(),
    );
    for _ in 0..300 {
        control.step();
        loaded.step();
    }
    assert_eq!(loaded.hunger(), control.hunger());
    assert_eq!(
        serde_json::to_string(&loaded.to_save()).unwrap(),
        serde_json::to_string(&control.to_save()).unwrap()
    );
}

/// AC 6: a save missing either hunger key fails to decode (simd refuses it); the full save decodes.
#[test]
fn a_save_missing_a_hunger_key_does_not_decode() {
    let save = serde_json::to_value(hungry_world().to_save()).unwrap();
    assert!(serde_json::from_value::<sim_core::SaveState>(save.clone()).is_ok());
    let mut no_setting = save.clone();
    no_setting.as_object_mut().unwrap().remove("hunger");
    assert!(serde_json::from_value::<sim_core::SaveState>(no_setting).is_err());
    let mut no_dwarf_hunger = save;
    no_dwarf_hunger["dwarves"][0]
        .as_object_mut()
        .unwrap()
        .remove("hunger");
    assert!(serde_json::from_value::<sim_core::SaveState>(no_dwarf_hunger).is_err());
}

/// 13.11 review P3 (AC 7): a save missing a dwarf's `idle` fails to decode (simd refuses it), like a
/// missing hunger key; the full save decodes.
#[test]
fn a_save_missing_the_idle_key_does_not_decode() {
    let save =
        serde_json::to_value(World::generate(sim_core::DEFAULT_SEED, Dims::DEFAULT).to_save())
            .unwrap();
    assert!(serde_json::from_value::<sim_core::SaveState>(save.clone()).is_ok());
    let mut no_idle = save;
    assert!(
        no_idle["dwarves"][0]
            .as_object_mut()
            .unwrap()
            .remove("idle")
            .is_some(),
        "the save carries no idle key to remove"
    );
    assert!(serde_json::from_value::<sim_core::SaveState>(no_idle).is_err());
}

/// 13.11 AC 7: a world saved while dwarves walk to the fire, stand by it and nap loads and steps
/// as the never-saved world does. 13.11 review P5: the three states are built by editing a
/// sim-written save, then stepped so the walk is under way, so the save always holds all three.
#[test]
fn a_world_saved_mid_idle_activity_loads_and_steps_identically() {
    let world = World::generate(sim_core::DEFAULT_SEED, Dims::DEFAULT);
    let fire = world
        .emitters()
        .into_iter()
        .find(|(_, _, kind)| *kind == sim_core::LightKind::Campfire)
        .unwrap()
        .1;
    // Dwarf 0 starts on his home spot (10 to 40 cells out, P13), so his walk lasts past the save.
    let mut save = world.to_save();
    save.dwarves[0].pos = save.dwarves[0].home;
    save.dwarves[0].idle = sim_core::Idle::ToFire { fire, waited: 0 };
    save.dwarves[1].idle = sim_core::Idle::AtFire { until: 400 };
    save.dwarves[2].idle = sim_core::Idle::Nap { until: 400 };
    let mut world = World::from_save(save);
    step_to(&mut world, 3);
    let has = |world: &World, kind: fn(&sim_core::Idle) -> bool| {
        world.idle().iter().any(|(_, idle)| kind(idle))
    };
    assert!(has(&world, |idle| matches!(
        idle,
        sim_core::Idle::ToFire { .. }
    )));
    assert!(has(&world, |idle| matches!(
        idle,
        sim_core::Idle::AtFire { .. }
    )));
    assert!(has(&world, |idle| matches!(
        idle,
        sim_core::Idle::Nap { .. }
    )));

    let mut loaded = World::from_save(serde_json::from_slice(&encode(&world)).unwrap());
    assert_eq!(loaded.idle(), world.idle());
    let end = world.tick() + 1_000;
    step_to(&mut world, end);
    step_to(&mut loaded, end);
    assert_eq!(encode(&loaded), encode(&world));
}
