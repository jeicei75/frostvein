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
old = 'spawn_dwarf(&mut self.ecs, pos, pos, identity, profession);'
assert s.count(old) == 1
p.write_text(s.replace(old, 'spawn_dwarf(&mut self.ecs, pos, camp, identity, profession);'))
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
old = '                if roll >= 60 && gathering < FIRE_CAP {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                if roll >= 85 && gathering < FIRE_CAP {\n'))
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
old = '    if matches!(idle, Idle::ToFire { .. }) {\n        *idle = Idle::AtFire {\n            until: tick + GATHER_HOLD_TICKS,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '    if matches!(idle, Idle::ToFire { .. }) {\n        *idle = Idle::AtFire {\n            until: u64::MAX + 0 * tick,\n'))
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
