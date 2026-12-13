# 13.11 review patch pass (P9): older rows re-run on the patched code. P9's six were last run
# at 0fa7e7d7, before `wander` was rewritten; the rest were re-pointed by this pass, or their
# killing test was re-pinned by it.

# from 13-8.sh
mutation "11 the patience limit is gone: an arrival waits forever behind a blocker" sim-core an_arrival_gives_up_after_waiting_the_patience_limit_behind_a_blocker <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
# Re-pointed 13.11: an arrival and a gatherer share one patience count (`waited`).
old = '                        if *waited >= ARRIVAL_PATIENCE_TICKS {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                        if false {\n'))
PY

# from 13-10.sh
mutation "52 a miserable dwarf with no job wanders (seat AC 13)" sim-core a_miserable_dwarf_with_no_job_stands_still_and_a_fed_one_wanders <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
# Re-pointed 13.11: `wander` reads the rule once into `is_miserable`.
old = '        if is_miserable {\n            *state = JobState::Idle;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        if false {\n            *state = JobState::Idle;\n'))
PY

# from 3-2-the-dig.sh
mutation "wander moves a dwarf holding a job" sim-core a_walk_to_work_takes_one_step_per_step_rest <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
# Re-pointed 13.11: the skip also starts a fresh wander spell.
old = '''        if current_job.0.is_some() {
            *idle = fresh_spell;
            continue;
        }
'''
assert old in s
p.write_text(s.replace(old, ''))
PY

# from 5-1-the-world-grows-things-that-glow.sh
mutation "dwarf wander homes return to the camp" sim-core two_hundred_idle_dwarves_all_move_and_none_in_lockstep <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
# Re-pointed 13.11 review P13: the embark home is set by `home_spot` after the spawn, so the
# spawn_dwarf line no longer decides it (the old literal still matched, and changed nothing).
old = '            if let Some(home) = home_spot(seed, id, camp, &from_camp) {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            if let Some(home) = Some(camp) {\n'))
PY

# from 12-2.sh
mutation "tui never draws the roster" tui the_roster_row_names_each_dwarf_in_his_colour_and_follows_an_identity_swap <<'PY'
import pathlib
p = pathlib.Path('crates/tui/src/view.rs'); s = p.read_text()
# Re-pointed 2026-10-02 (12.4): the roster now pairs each identity with the dwarf's profession.
# Re-pointed 2026-11-26 (13.10): the roster pairs each identity with the dwarf's need too.
# Re-pointed 2026-12-07 (13.11): and with the idle activity, which fmt wraps onto one call.
old = '            entity.identity.map(|identity| {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            entity.identity.filter(|_| false).map(|identity| {\n'))
PY

# from 12-2.sh
mutation "named tui dwarf drawn as the emoji-capable smiley" tui a_named_dwarf_is_drawn_in_his_tunic_colour_and_a_nameless_one_in_his_job_colour <<'PY'
import pathlib
p = pathlib.Path('crates/tui/src/view.rs'); s = p.read_text()
# Re-pointed 2026-11-26 (13.10): the tunic colour gives way to the misery colour.
# Re-pointed 2026-12-07 (13.11): a napping dwarf is `NAP_GLYPH`, every other named one `☻`.
old = "                        } else {\n                            '☻'\n                        },\n"
assert s.count(old) == 1
p.write_text(s.replace(old, "                        } else {\n                            '☺'\n                        },\n"))
PY

# from 2-2-dwarves-wander-the-frost.sh
mutation "wander cooldown never resets" sim-core a_wanderer_strolls_a_few_cells_then_lingers_a_varied_while <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = "        wander.cooldown = STEP_REST_TICKS;\n        if rest.is_empty() {\n"
assert s.count(old) == 1
p.write_text(s.replace(old, "        wander.cooldown = 0;\n        if rest.is_empty() {\n"))
PY

# from 74-dwarves-path-through-fire.sh
mutation "wander forgets the rule, job routing keeps it" sim-core a_dwarf_never_stands_in_a_fire <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
# Re-pointed 13.11: wander's candidates are `astar_neighbours`', so the rule rides in `blocked`.
# Re-pointed 13.11 Amendment 1: the candidates are drawn per stroll cell, from `at`.
old = '            let candidates: Vec<Pos> = astar_neighbours(&terrain, &blocked, at)\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            let candidates: Vec<Pos> = astar_neighbours(&terrain, &BTreeSet::new(), at)\n'))
PY

# from 13-4.sh
mutation "4 the idle blocker's home is not moved (AC 1, Q1 a)" sim-core a_held_dwarf_swaps_only_after_the_wait <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
# Re-pointed 13.11 review P12: only a wanderer's home moves when he is pushed.
old = '    if idle && wanders {\n        wander.home = pos;\n    }\n'
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
PY

# from 2-2-dwarves-wander-the-frost.sh
mutation "wander choice is constant candidate zero" sim-core a_wanderer_strolls_a_few_cells_then_lingers_a_varied_while <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
# Re-pointed 13.11 Amendment 1: the draw is per stroll cell. A stroll never steps back, so it turns
# at the leash and `wander_directions_are_not_constant` passed (SURVIVED); the stroll test's
# heading spread kills it (y headings 15 and 21 of 400).
old = "            at = candidates[rng.0.random_range(0..candidates.len())];\n"
assert s.count(old) == 1
p.write_text(s.replace(old, "            at = candidates[0];\n"))
PY

# from 13-10.sh
mutation "36 a miserable dwarf keeps his tunic (AC 7, Q6)" tui a_miserable_dwarf_is_drawn_cold_and_the_roster_and_status_name_the_needs <<'PY'
import pathlib
p = pathlib.Path('crates/tui/src/view.rs'); s = p.read_text()
old = '                            MISERY_COLOUR\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                            dwarf_colour(identity.colour)\n'))
PY

# from 13-10.sh
mutation "38 the roster names no need (AC 7, Q6)" tui a_miserable_dwarf_is_drawn_cold_and_the_roster_and_status_name_the_needs <<'PY'
import pathlib
p = pathlib.Path('crates/tui/src/view.rs'); s = p.read_text()
old = '                .chain(\n                    need.map(|need| format!(" {need}"))\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                .chain(\n                    need.filter(|_| false).map(|need| format!(" {need}"))\n'))
PY

# from 13-10.sh
mutation "48 the counts come before a refusal (review D2)" tui a_miserable_dwarf_is_drawn_cold_and_the_roster_and_status_name_the_needs <<'PY'
import pathlib
p = pathlib.Path('crates/tui/src/view.rs'); s = p.read_text()
# Re-pointed 13.11 review P8: the counts go on in one ordered loop; the refusal moves after it.
refusal = '        // 13.10 review (Wolf, D2 (a)): the refusal first, so the counts never push it off.\n        if let Some(refusal) = &state.refusal {\n            status.push_str("  ");\n            status.push_str(client_core::refusal_text(refusal));\n        }\n'
anchor = '            status.push_str(&count);\n        }\n'
assert s.count(refusal) == 1 and s.count(anchor) == 1
p.write_text(s.replace(refusal, '').replace(anchor, anchor + refusal))
PY

# from 13-10.sh
mutation "51 the counts show only while someone is hungry (review round 2, Wolf (b))" tui a_miserable_dwarf_is_drawn_cold_and_the_roster_and_status_name_the_needs <<'PY'
import pathlib
p = pathlib.Path('crates/tui/src/view.rs'); s = p.read_text()
old = '        if mirror.entities().any(|entity| entity.hungry.is_some()) {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        if hungry > 0 {\n'))
PY

# from 13-6.sh
mutation "15 done= counts a mark the sim drops without its work" simd a_dig_the_sim_drops_without_work_is_not_counted_as_done <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/scenario.rs'); s = p.read_text()
old = ' && world.tile(pos) != tile {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, ' {\n'))
PY

# from 2-4-the-world-endures.sh
mutation "load accepts an out-of-bounds dwarf home" simd out_of_bounds_dwarf_home_is_logged_and_the_daemon_keeps_ticking <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = "            if !in_bounds(dwarf.home) {\n"
assert old in s
p.write_text(s.replace(old, "            if false {\n"))
PY
