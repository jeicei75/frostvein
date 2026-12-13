# 13.11 review patch pass: the five rows that SURVIVED at 2c7ae9da, re-run after a5143b8e.

# from 13-11.sh
mutation "35 a job claimed mid-linger walks at the linger's pace (Amendment 1)" sim-core a_job_taken_mid_linger_walks_at_the_step_pace <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                    wander.cooldown = wander.cooldown.min(STEP_REST_TICKS) - 1;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    wander.cooldown -= 1;\n'))
PY

# from 13-11.sh
mutation "42 a re-planned walk to the fire keeps a stale state (review P1)" sim-core a_re_planned_walk_to_the_fire_reads_walking <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = "                // 13.11 review P1: the re-plan's tick reads as the walk or the stand it starts.\n                *state = idle_walk_state(*idle);\n"
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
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
