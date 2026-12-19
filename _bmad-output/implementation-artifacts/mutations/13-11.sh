# Story 13.11: idle at the fire. Run alone, after commit:
#   env -u NO_COLOR RUST_TEST_THREADS=1 scripts/mutate.sh _bmad-output/implementation-artifacts/mutations/13-11.sh
# One row per decision (Task 8), each killed by the test named beside it. Every anchor is a literal
# with a count guard, so `audit-mutations.py` can see it rot. Rows 24-26 are Task 6's instrument
# REDs (the bench, the tui and the gui).

mutation "1 wander keeps to one level (#186)" sim-core an_idle_dwarf_on_a_one_level_island_leaves_it_by_the_ramp <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
# Re-pointed Amendment 1: the candidates are drawn per stroll cell, from `at`.
old = '            let candidates: Vec<Pos> = astar_neighbours(&terrain, &blocked, at)\n                .into_iter()\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            let candidates: Vec<Pos> = astar_neighbours(&terrain, &blocked, at)\n                .into_iter()\n                .filter(|p| p.z == at.z)\n'))
PY

mutation "2 the x leash is gone" sim-core dwarves_stay_standable_and_near_home <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                (p.x - wander.home.x).abs() <= WANDER_LEASH\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                true\n'))
PY

mutation "3 the y leash is gone" sim-core dwarves_stay_standable_and_near_home <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                    && (p.y - wander.home.y).abs() <= WANDER_LEASH\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    && true\n'))
PY

mutation "4 every home is the camp again (#227, Q3)" sim-core two_hundred_idle_dwarves_all_move_and_none_in_lockstep <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
# Re-pointed 13.11 review P13: the embark home is set by `home_spot` after the spawn, so the
# spawn_dwarf line no longer decides it (the old literal still matched, and changed nothing).
old = '            if let Some(home) = home_spot(seed, id, camp, &from_camp) {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            if let Some(home) = Some(camp) {\n'))
PY

# Re-pointed Amendment 1 (was "a wander step takes no seeded pause"): the seeded pause became the
# linger after a stroll. Every linger one length is the lockstep rhythm again. Re-pointed run 3: the
# draw is `skewed`'s now; a fixed draw is one length.
mutation "5 every linger is one length (AC 5, Amendment 1)" sim-core a_wanderer_strolls_a_few_cells_then_lingers_a_varied_while <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        idle_choice(seed, dwarf, tick) / 100 % (SKEW_STEPS + 1),\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        500 + 0 * (idle_choice(seed, dwarf, tick) / 100 % (SKEW_STEPS + 1)),\n'))
PY

# Amendment 1 (Wolf at the seat: walk, stop, walk on one tempo): a stroll is one cell again.
mutation "5b a stroll is one cell (Amendment 1)" sim-core a_wanderer_strolls_a_few_cells_then_lingers_a_varied_while <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = 'const STROLL_STEPS: std::ops::RangeInclusive<u64> = 2..=25;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, 'const STROLL_STEPS: std::ops::RangeInclusive<u64> = 1..=1;\n'))
PY

# Run 3 (Wolf at the seat: "especially for walking sometimes much longer"): no stroll is long.
mutation "5c no stroll is long (run 3)" sim-core a_wanderer_strolls_a_few_cells_then_lingers_a_varied_while <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = 'const STROLL_STEPS: std::ops::RangeInclusive<u64> = 2..=25;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, 'const STROLL_STEPS: std::ops::RangeInclusive<u64> = 2..=6;\n'))
PY

# Run 3 ("walking and stopping takes always as long time for all dwarves"): the lingers are run 3's
# even 2-25 s again, never very short or long.
mutation "5d the lingers are neither short nor long (run 3)" sim-core a_wanderer_strolls_a_few_cells_then_lingers_a_varied_while <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = 'const LINGER_TICKS: std::ops::RangeInclusive<u64> = 10..=400;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, 'const LINGER_TICKS: std::ops::RangeInclusive<u64> = 20..=250;\n'))
PY

mutation "6 nobody naps: the nap share is gone (Q2)" sim-core an_idle_crew_wanders_gathers_at_the_fire_and_naps <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                if roll >= 85 {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                if roll >= 100 {\n'))
PY

mutation "7 nobody gathers: the gather share is gone (Q2)" sim-core an_idle_crew_wanders_gathers_at_the_fire_and_naps <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
# Re-pointed seat run 5: the walk to the fire has its own count.
old = '                if roll >= 60 && walking_to_fire < FIRE_CAP {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                if roll >= 85 && walking_to_fire < FIRE_CAP {\n'))
PY

mutation "8 the gather range is unbounded (Q2)" sim-core a_dwarf_beyond_the_gather_range_never_walks_to_the_fire <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                            (fire.x - here.x).abs() <= GATHER_RANGE\n                                && (fire.y - here.y).abs() <= GATHER_RANGE\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                            true\n'))
PY

mutation "9 a gatherer never runs out of patience (AC 6)" sim-core two_hundred_gatherers_spread_round_the_fire_without_freezing <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                    } else if let Idle::ToFire { waited, .. } | Idle::ToHome { waited } = &mut *idle\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    } else if let Idle::ToHome { waited } = &mut *idle\n'))
PY

mutation "10 a hold by the fire never ends (AC 6)" sim-core two_hundred_gatherers_spread_round_the_fire_without_freezing <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
# Re-pointed seat run 5: the stand is set inside the ring's cap.
old = '            Idle::AtFire {\n                until: tick + GATHER_HOLD_TICKS,\n            }\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            Idle::AtFire {\n                until: u64::MAX + 0 * tick,\n            }\n'))
PY

mutation "11 a nap never ends (AC 4)" sim-core two_hundred_idle_dwarves_all_move_and_none_in_lockstep <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                        until: tick + NAP_TICKS,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                        until: u64::MAX,\n'))
PY

mutation "12 a rest chains straight into the next roll (Q2)" sim-core a_rest_ends_in_a_full_wander_spell <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                if tick >= until {\n                    *idle = fresh_spell;\n                }\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                if tick >= until {\n                    *idle = Idle::Wander { until: tick };\n                }\n'))
PY

mutation "13 a job leaves the idle activity as it was (AC 3)" sim-core a_napper_or_a_dwarf_at_the_fire_claims_work_on_the_wanderers_tick <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        if current_job.0.is_some() {\n            *idle = fresh_spell;\n            continue;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        if current_job.0.is_some() {\n            continue;\n'))
PY

mutation "14 to_save drops the idle activity (AC 7)" sim-core a_world_saved_mid_idle_activity_loads_and_steps_identically <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                    idle: *idle,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    idle: Idle::Wander { until: 0 + 0 * idle_choice(0, Id(0), 0) },\n'))
PY

mutation "15 from_save drops the idle activity (AC 7)" sim-core a_world_saved_mid_idle_activity_loads_and_steps_identically <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                    Hunger(dwarf.hunger),\n                    dwarf.idle,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    Hunger(dwarf.hunger),\n                    Idle::Wander { until: 0 },\n'))
PY

mutation "16 the validator takes a walk to no campfire (AC 7)" simd a_walk_to_no_campfire_save_is_logged_and_the_daemon_keeps_ticking <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '                        *pos == fire && *light == sim_core::LightKind::Campfire\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                        let _ = (pos, light, fire);\n                        true\n'))
PY

mutation "17 the validator takes a walk past its patience (AC 7)" simd a_walk_to_the_fire_past_its_patience_save_is_logged_and_the_daemon_keeps_ticking <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '                    if waited >= sim_core::ARRIVAL_PATIENCE_TICKS =>\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    if waited > u32::MAX - 1 =>\n'))
PY

mutation "18 the validator takes a napping job holder (AC 7)" simd a_job_holder_napping_save_is_logged_and_the_daemon_keeps_ticking <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '                _ if dwarf.current_job.is_some() => {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                _ if false => {\n'))
PY

mutation "19 the bridge sends a job holder's idle state (AC 8)" simd each_dwarf_carries_his_idle_activity_and_a_job_holder_none <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/bridge.rs'); s = p.read_text()
old = '            idle: if clearing.iter().any(|(miner, _)| *miner == id)\n                || claims\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            idle: if clearing.iter().any(|(miner, _)| *miner == id)\n                || false && claims\n'))
PY

mutation "20 a dwarf walking to the fire reads by the fire (Q5, Q6)" tui a_napping_dwarf_is_drawn_z_and_the_roster_and_status_name_idle_dwarves <<'PY'
import pathlib
p = pathlib.Path('crates/client-core/src/lib.rs'); s = p.read_text()
old = '        (Some(protocol::IdleKind::Gather), protocol::JobState::Idle) => Some("by the fire"),\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        (Some(protocol::IdleKind::Gather), _) => Some("by the fire"),\n'))
PY

mutation "21 the gui never turns a dwarf to the fire (Q5)" gui a_dwarf_by_the_fire_faces_it <<'PY'
import pathlib
p = pathlib.Path('crates/gui/src/project.rs'); s = p.read_text()
old = '            if let Some(rotation) = dig_yaw(entity).or_else(|| fire_yaw(entity, mirror)) {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            if let Some(rotation) = dig_yaw(entity) {\n'))
PY

mutation "22 the end line never counts stillness (AC 11)" simd the_end_line_counts_moving_still_gathering_and_napping_dwarves <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/scenario.rs'); s = p.read_text()
old = '                stillest = stillest.max(tick - *since);\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                stillest = stillest.max(0 * (tick - *since));\n'))
PY

mutation "23 the end line counts a rest as gathering (AC 11)" simd the_end_line_counts_moving_still_gathering_and_napping_dwarves <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/scenario.rs'); s = p.read_text()
old = '                    sim_core::Idle::ToFire { .. } | sim_core::Idle::AtFire { .. }\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    sim_core::Idle::ToFire { .. }\n                        | sim_core::Idle::AtFire { .. }\n                        | sim_core::Idle::Nap { .. }\n'))
PY

# Rows 24-26: Task 6's instrument REDs.
mutation "24 the end line never counts a move (Task 6 RED)" simd the_end_line_counts_moving_still_gathering_and_napping_dwarves <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/scenario.rs'); s = p.read_text()
old = '                    moved.insert(id);\n'
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
PY

mutation "25 the tui draws a napping dwarf as any other (Task 6 RED)" tui a_napping_dwarf_is_drawn_z_and_the_roster_and_status_name_idle_dwarves <<'PY'
import pathlib
p = pathlib.Path('crates/tui/src/view.rs'); s = p.read_text()
old = "                        glyph: if entity.idle == Some(protocol::IdleKind::Nap) {\n                            NAP_GLYPH\n"
assert s.count(old) == 1
p.write_text(s.replace(old, "                        glyph: if entity.idle == Some(protocol::IdleKind::Nap) {\n                            let _ = NAP_GLYPH;\n                            '☻'\n"))
PY

mutation "26 pose_idle_dwarf is never registered (Task 6 RED)" gui a_napping_dwarfs_armature_lies_back_with_the_activity_and_his_entity_does_not_move <<'PY'
import pathlib
p = pathlib.Path('crates/gui/src/ingest.rs'); s = p.read_text()
old = '                crate::project::pose_idle_dwarf,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
PY

# Rows 27-36: Amendment 1's decisions (A1-A4, the stroll's follow-ons), added after run 4 kept it.
mutation "27 a walk to the fire moves his home (A1)" sim-core a_gatherer_keeps_his_home_and_walks_back_to_it <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        let keeps_home = !matches!(*idle, Idle::Wander { .. });\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        let keeps_home = false;\n'))
PY

mutation "28 beyond his leash he never walks home (A1)" sim-core a_gatherer_keeps_his_home_and_walks_back_to_it <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        if (here.x - home.x).abs() > WANDER_LEASH || (here.y - home.y).abs() > WANDER_LEASH {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        if false {\n'))
PY

mutation "29 an arrival walks in to the camp, not his home spot (A2)" sim-core arrivals_walk_in_to_homes_scattered_round_the_camp <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        let to = home_spot(seed, id, camp, &from_camp).unwrap_or(to);\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        let _ = (seed, id, &from_camp);\n'))
PY

mutation "30 the walk to the fire has no cap (A4)" sim-core the_fire_never_draws_more_than_eight <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
# Re-pointed seat run 5: the cap on setting out counts the walkers alone.
old = '                if roll >= 60 && walking_to_fire < FIRE_CAP {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                if roll >= 60 {\n'))
PY

# Re-pointed seat run 5 (was "the cap forgets those walking to the fire"): A4's one count over
# walkers and standers is the mutant now; it held the ring to about 2.75 (Wolf: "too few").
mutation "31 the walk to the fire counts the standers too (A4's one count, seat run 5)" sim-core the_fire_never_draws_more_than_eight <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '    let mut walking_to_fire = dwarves\n        .iter()\n        .filter(|(.., idle)| matches!(**idle, Idle::ToFire { .. }))\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '    let mut walking_to_fire = dwarves\n        .iter()\n        .filter(|(.., idle)| matches!(**idle, Idle::ToFire { .. } | Idle::AtFire { .. }))\n'))
PY

# First written as "plans through the crowd" against `every_arrival_ends_...`: SURVIVED. Since the
# skewed lengths no arrival in that run is held past his patience with a way round; the new test
# holds one behind a dwarf who never moves. (Planning through the crowd also dies there: he waits
# for good and the test's 2,000-tick bound fails.)
mutation "32 a blocked arrival settles short, never trying a way round (Amendment 1)" sim-core an_arrival_blocked_past_his_patience_walks_round_to_his_destination <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                                    match round {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                                    match round.filter(|_| false) {\n'))
PY

mutation "33 the validator takes a walk home past its patience (A1)" simd a_walk_home_past_its_patience_save_is_logged_and_the_daemon_keeps_ticking <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '                sim_core::Idle::ToHome { waited } if waited >= sim_core::ARRIVAL_PATIENCE_TICKS => {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                sim_core::Idle::ToHome { waited } if waited > u32::MAX - 1 => {\n'))
PY

# The stroll test bounds every stand as it goes: under this row it hung (no tick cap) until it did.
mutation "34 a stroll waits in the way when its next cell is taken (Amendment 1)" sim-core a_wanderer_strolls_a_few_cells_then_lingers_a_varied_while <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                if let Idle::Stroll { until } = *idle\n                    && occupied.contains(&next)\n'
assert s.count(old) == 1
p.write_text(s.replace(old, old + '                    && false\n'))
PY

# Re-pointed in the review patch pass: it SURVIVED at 2c7ae9da (the stockpile test's hauler was
# no longer mid-linger once the crew walks out to home spots); a dedicated test now holds a linger.
mutation "35 a job claimed mid-linger walks at the linger's pace (Amendment 1)" sim-core a_job_taken_mid_linger_walks_at_the_step_pace <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                    wander.cooldown = wander.cooldown.min(STEP_REST_TICKS) - 1;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    wander.cooldown -= 1;\n'))
PY

# A3 had only incidental killers (three measured bounds); the stroll test now asserts it directly.
mutation "36 the wander leash is the walk-in box's 3 again (A3)" sim-core a_wanderer_strolls_a_few_cells_then_lingers_a_varied_while <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = 'const WANDER_LEASH: i32 = 8;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, 'const WANDER_LEASH: i32 = 3;\n'))
PY

# ---- 13.11 review round 1 patch pass (P1-P13), 2026-12-13 ----

mutation "37 a push aside moves a napper's home (review P12)" sim-core a_push_moves_only_a_wanderers_home <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '    if wanders {\n        wander.home = aside;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '    if true {\n        wander.home = aside;\n'))
PY

mutation "38 a squeeze moves a napper's home (review P12)" sim-core a_push_moves_only_a_wanderers_home <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '    if idle && wanders {\n        wander.home = pos;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '    if idle {\n        wander.home = pos;\n'))
PY

mutation "39 a one-cell escape moves a napper's home (review P12)" sim-core a_push_moves_only_a_wanderers_home <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '    if rest.is_empty() && idle && wanders {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '    if rest.is_empty() && idle {\n'))
PY

mutation "40 a walker waiting on a taken cell reads idle (review P1)" sim-core a_blocked_gatherer_walks_round_to_the_fire_or_holds_with_no_way_round <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '            // 13.11 review P1: a walker waiting on a taken cell still reads as walking.\n            *state = idle_walk_state(*idle);\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            *state = JobState::Idle;\n'))
PY

mutation "41 the walk to the fire reads idle on its choice tick (review P1)" sim-core a_dwarf_walking_to_the_fire_never_reads_idle <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                                // 13.11 review P1: the walk reads as one from its choice tick.\n                                *state = JobState::Walk;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
PY

# SURVIVED at 2c7ae9da: the crowd test never reaches the re-plan arm. A dedicated test does.
mutation "42 a re-planned walk to the fire keeps a stale state (review P1)" sim-core a_re_planned_walk_to_the_fire_reads_walking <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = "                // 13.11 review P1: the re-plan's tick reads as the walk or the stand it starts.\n                *state = idle_walk_state(*idle);\n"
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
PY

mutation "43 misery keeps the walk's path (review P2)" sim-core a_walk_to_the_fire_ends_where_misery_finds_him <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '            if idle_walk_state(*idle) == JobState::Walk {\n                commands.entity(entity).remove::<Path>();\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            if false {\n                commands.entity(entity).remove::<Path>();\n'))
PY

mutation "44 misery's dropped path is still followed on its tick (review P2)" sim-core a_walk_to_the_fire_ends_where_misery_finds_him <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                commands.entity(entity).remove::<Path>();\n                path = None;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                commands.entity(entity).remove::<Path>();\n'))
PY

mutation "45 a gatherer out of patience holds with a way round (review D1/P11)" sim-core a_blocked_gatherer_walks_round_to_the_fire_or_holds_with_no_way_round <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                                Idle::ToFire { fire, .. } => {\n                                    let goals = goal_box(&terrain, &blocked, fire);\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                                Idle::ToFire { fire, .. } => {\n                                    let _ = fire;\n                                    let goals = BTreeSet::new();\n'))
PY

mutation "46 the embark crew keeps its spawn homes (review D4/P13)" sim-core the_embark_crew_gets_home_spots_round_the_camp_and_walks_out_to_them <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '            if let Some(home) = home_spot(seed, id, camp, &from_camp) {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            if let Some(home) = None::<Pos> {\n'))
PY

mutation "47 a reach with no ring cell gives the camp as home (review P13)" sim-core a_home_spot_needs_a_cell_on_the_ring <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '    if ring.is_empty() {\n        return None;\n    }\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '    if ring.is_empty() {\n        return Some(camp);\n    }\n'))
PY

mutation "48 a save missing idle decodes (AC 7, review P3: Task 8's save key)" sim-core a_save_missing_the_idle_key_does_not_decode <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/save.rs'); s = p.read_text()
old = '    pub idle: Idle,\n'
assert s.count(old) == 1
s = s.replace(old, '    #[serde(default = "default_idle")]\n    pub idle: Idle,\n')
p.write_text(s + '\nfn default_idle() -> Idle {\n    Idle::Wander { until: 0 }\n}\n')
PY

mutation "49 the idle choice draws on a call count, not the seed alone (AC 7, review P4)" sim-core same_seed_and_commands_give_the_same_idle_every_tick <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '    let mut hash = 0xcbf29ce484222325_u64;\n    for byte in seed\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);\n    let mut hash = 0xcbf29ce484222325_u64\n        ^ CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);\n    for byte in seed\n'))
PY

mutation "50 a load forgets a ToFire (AC 7, review P5: the save holds it)" sim-core a_world_saved_mid_idle_activity_loads_and_steps_identically <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                    dwarf.idle,\n                    dwarf.identity,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    match dwarf.idle {\n                        Idle::ToFire { .. } => Idle::Wander { until: 0 },\n                        other => other,\n                    },\n                    dwarf.identity,\n'))
PY

mutation "51 a load forgets a AtFire (AC 7, review P5: the save holds it)" sim-core a_world_saved_mid_idle_activity_loads_and_steps_identically <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                    dwarf.idle,\n                    dwarf.identity,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    match dwarf.idle {\n                        Idle::AtFire { .. } => Idle::Wander { until: 0 },\n                        other => other,\n                    },\n                    dwarf.identity,\n'))
PY

mutation "52 a load forgets a Nap (AC 7, review P5: the save holds it)" sim-core a_world_saved_mid_idle_activity_loads_and_steps_identically <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                    dwarf.idle,\n                    dwarf.identity,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    match dwarf.idle {\n                        Idle::Nap { .. } => Idle::Wander { until: 0 },\n                        other => other,\n                    },\n                    dwarf.identity,\n'))
PY

mutation "53 the fire-facing never goes (review P7)" gui a_dwarf_by_the_fire_faces_it <<'PY'
import pathlib
p = pathlib.Path('crates/gui/src/project.rs'); s = p.read_text()
old = '            } else if let Some(rotation) = self.2.remove(&id)\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            } else if let Some(rotation) = self.2.get(&id).copied()\n'))
PY

mutation "54 a status count is clipped mid-number (review P8)" tui a_status_count_shows_whole_or_not_at_all <<'PY'
import pathlib
p = pathlib.Path('crates/tui/src/view.rs'); s = p.read_text()
old = '            if status.chars().count() + count.chars().count() > usize::from(w) {\n                break;\n            }\n'
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
PY

mutation "55 a gatherer with no way round never holds (review D1/P11, the hold side; round 2 R2)" sim-core a_blocked_gatherer_walks_round_to_the_fire_or_holds_with_no_way_round <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
# Re-pointed seat run 5: the call takes the ring's count.
old = '                                        _ => {\n                                            end_gather_walk(\n                                                &mut idle,\n                                                tick,\n                                                &mut standing_at_fire,\n                                                fresh_spell,\n                                            );\n                                            *state = JobState::Idle;\n                                        }\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                                        _ => {}\n'))
PY

mutation "56 a walker arriving at a full ring stands anyway (seat run 5)" sim-core the_fire_never_draws_more_than_eight <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        *idle = if *standing_at_fire < FIRE_CAP {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        *idle = if true {\n'))
PY

mutation "57 a stand at the fire is 300 ticks again (seat run 5)" sim-core the_fire_never_draws_more_than_eight <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = 'const GATHER_HOLD_TICKS: u64 = 600;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, 'const GATHER_HOLD_TICKS: u64 = 300;\n'))
PY
