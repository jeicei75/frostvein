# Story 13.10: hungry and miserable. Run alone, after commit:
#   env -u NO_COLOR RUST_TEST_THREADS=1 scripts/mutate.sh _bmad-output/implementation-artifacts/mutations/13-10.sh
# One row per decision (Task 9), each killed by the test named beside it. Every anchor is a named
# literal with a count guard, so `audit-mutations.py` can see it rot. Rows 32, 37 and 39 are
# Task 7's instrument REDs.

mutation "1 hunger never rises (AC 1, Q2)" sim-core hunger_starts_staggered_for_the_crew_and_each_arrival_and_rises_one_a_tick <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        hunger.0 = hunger.0.saturating_add(1);\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        hunger.0 = hunger.0.saturating_add(0);\n'))
PY

mutation "2 the setting gates nothing (AC 2, Q1)" sim-core hunger_stays_zero_with_the_setting_off <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = 'fn tend_hunger(ecs: &mut EcsWorld) {\n    if !ecs.resource::<HungerOn>().0 {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, 'fn tend_hunger(ecs: &mut EcsWorld) {\n    if false && !ecs.resource::<HungerOn>().0 {\n'))
PY

mutation "3 start hunger is not staggered (Q2)" sim-core hunger_starts_staggered_for_the_crew_and_each_arrival_and_rises_one_a_tick <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '    (hash % u64::from(EAT_AT)) as u32\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '    (hash % 1) as u32\n'))
PY

mutation "4 an arrival starts fed (Q2)" sim-core hunger_starts_staggered_for_the_crew_and_each_arrival_and_rises_one_a_tick <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        start_hunger(ecs.resource::<Seed>().0, id)\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        0\n'))
PY

mutation "5 a dwarf eats only once miserable (AC 1, EAT_AT)" sim-core a_hungry_miner_leaves_his_dig_eats_a_stored_berry_and_the_dig_is_done_later <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        if hunger < EAT_AT {\n            continue;\n        }\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        if hunger < MISERABLE_AT {\n            continue;\n        }\n'))
PY

mutation "6 a carrier is interrupted (AC 1, empty hands)" sim-core a_hungry_forager_delivers_his_load_before_he_eats_and_the_eaten_load_is_gone <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        if ecs\n            .get::<Carrying>(entity)\n            .is_some_and(|carrying| carrying.0.is_some())\n        {\n            continue;\n        }\n        if (tick + u64::from(id.0)).is_multiple_of(RETRY_COOLDOWN) {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        if (tick + u64::from(id.0)).is_multiple_of(RETRY_COOLDOWN) {\n'))
PY

mutation "7 a miserable dwarf claims trade work (AC 3, can_try)" sim-core a_miserable_miner_lets_go_of_his_dig_and_claims_no_trade_job <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '            && !wretched.contains(&id)\n'
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
PY

mutation "8 a miserable dwarf keeps his trade job (AC 3)" sim-core a_miserable_miner_lets_go_of_his_dig_and_claims_no_trade_job <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        if miserable(hunger) && held.is_some() {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        if false && miserable(hunger) && held.is_some() {\n'))
PY

mutation "9 a marked bush is eaten before its job stands (AC 3)" sim-core with_no_stored_food_a_hungry_dwarf_eats_an_unmarked_bush_and_never_a_marked_one <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                        !jobs.targets.contains(*pos) && !designations.contains_key(*pos)\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                        !jobs.targets.contains(*pos)\n'))
PY

mutation "10 a bush another job names is offered (AC 5)" sim-core one_ripe_bush_feeds_one_of_two_hungry_dwarves_and_the_other_waits <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                        !jobs.targets.contains(*pos) && !designations.contains_key(*pos)\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                        !designations.contains_key(*pos)\n'))
PY

mutation "11 an unheld meal is never retired (AC 5)" sim-core an_eat_job_nobody_holds_is_retired_on_the_next_tick <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        if food && holder.is_some() {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        if food || holder.is_none() {\n'))
PY

mutation "12 a meal is the miner's trade (AC 5, trade None)" sim-core a_trade_change_keeps_the_meal <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        JobKind::Eat { .. } | JobKind::EatPlant => None,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        JobKind::Eat { .. } | JobKind::EatPlant => Some(Profession::Miner),\n'))
PY

mutation "13 a meal eats no berry (AC 1, count)" sim-core a_hungry_miner_leaves_his_dig_eats_a_stored_berry_and_the_dig_is_done_later <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                count.0 = count.0.saturating_sub(1);\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                count.0 = count.0.saturating_sub(0);\n'))
PY

mutation "14 an item eaten to 0 stays (AC 1, despawn)" sim-core a_hungry_forager_delivers_his_load_before_he_eats_and_the_eaten_load_is_gone <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                if count.0 == 0 {\n                    ecs.despawn(stone);\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                if false {\n                    ecs.despawn(stone);\n'))
PY

mutation "15 a stored meal does not feed (AC 1, reset)" sim-core a_hungry_miner_leaves_his_dig_eats_a_stored_berry_and_the_dig_is_done_later <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                    stale = true;\n                }\n                ecs.get_mut::<Hunger>(entity)\n                    .expect("every dwarf has a hunger")\n                    .0 = 0;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    stale = true;\n                }\n                ecs.get_mut::<Hunger>(entity)\n                    .expect("every dwarf has a hunger")\n                    .0 += 0;\n'))
PY

mutation "16 a bush meal does not feed (AC 1, reset)" sim-core with_no_stored_food_a_hungry_dwarf_eats_an_unmarked_bush_and_never_a_marked_one <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '            if ate {\n                ecs.get_mut::<Hunger>(entity)\n                    .expect("every dwarf has a hunger")\n                    .0 = 0;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            if ate {\n                ecs.get_mut::<Hunger>(entity)\n                    .expect("every dwarf has a hunger")\n                    .0 += 0;\n'))
PY

mutation "17 a bush is preferred to stored berries (Q4/Q7)" sim-core two_hungry_dwarves_and_one_berry_one_eats_it_and_the_other_finds_a_bush <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '    nearest(berries(false))\n        .or_else(|| nearest(bushes(false)))\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '    nearest(bushes(false))\n        .or_else(|| nearest(berries(false)))\n'))
PY

mutation "18 retire_meals is not scheduled (AC 5)" sim-core an_eat_job_nobody_holds_is_retired_on_the_next_tick <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '            advance_goals,\n            retire_meals,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            advance_goals,\n'))
PY

mutation "19 removing a pile keeps its meals (AC 6)" sim-core removing_the_pile_ends_a_meal_of_its_berries_at_once <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        retire_meals(&mut self.ecs);\n        None\n    }\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        None\n    }\n'))
PY

mutation "20 the setting is not saved (AC 6)" sim-core a_world_saved_mid_meal_matches_the_never_saved_world <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '            hunger: self.ecs.resource::<HungerOn>().0,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            hunger: false,\n'))
PY

mutation "21 a dwarf's hunger is not saved (AC 6)" sim-core a_world_saved_mid_meal_matches_the_never_saved_world <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                    hunger: hunger.0,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    hunger: 0,\n'))
PY

mutation "22 a load forgets each dwarf's hunger (AC 6)" sim-core a_world_saved_mid_meal_matches_the_never_saved_world <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                    Hunger(dwarf.hunger),\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    Hunger(0),\n'))
PY

mutation "23 a meal nobody holds loads (AC 6)" simd a_meal_nobody_holds_save_is_logged_and_the_daemon_keeps_ticking <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '            ) && !claimed_job_ids.contains(&job.id)\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            ) && false\n'))
PY

mutation "24 a meal off the pile loads (AC 6)" simd a_meal_of_no_stored_berries_save_is_logged_and_the_daemon_keeps_ticking <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '                        && (stored_items.contains(&item) || loose_meal))\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                        && (true || loose_meal))\n'))
PY

mutation "25 a meal of a stone loads (AC 6)" simd a_meal_of_no_stored_berries_save_is_logged_and_the_daemon_keeps_ticking <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '                    if !(berries_ids.contains(&item)\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    if !(true\n'))
PY

mutation "26 two meals on one item load (AC 6)" simd two_meals_on_one_item_or_bush_save_is_logged_and_the_daemon_keeps_ticking <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '                    if !seen_eat_items.insert(item) {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    if false && !seen_eat_items.insert(item) {\n'))
PY

mutation "27 a bush meal does not share the job targets (AC 6)" simd two_meals_on_one_item_or_bush_save_is_logged_and_the_daemon_keeps_ticking <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '                sim_core::JobKind::EatPlant => {\n                    if !seen_job_targets.insert(job.target) {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                sim_core::JobKind::EatPlant => {\n                    if false && !seen_job_targets.insert(job.target) {\n'))
PY

mutation "28 a bush meal over no ripe plant loads (AC 6)" simd a_bush_meal_over_no_ripe_plant_or_a_forage_job_save_is_logged_and_the_daemon_keeps_ticking <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '                    if !ripe_plants.contains(&job.target) {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    if false {\n'))
PY

mutation "29 hunger on a world with hunger off loads (AC 6)" simd hunger_on_a_world_with_hunger_off_save_is_logged_and_the_daemon_keeps_ticking <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '            if !save.hunger && dwarf.hunger > 0 {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            if false {\n'))
PY

mutation "30 the fresh game is not hungry (Q1)" simd a_fresh_game_is_hungry_and_a_plain_world_is_not <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '    generate_world(sim_core::DEFAULT_SEED, dims, crew, true, true)\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '    generate_world(sim_core::DEFAULT_SEED, dims, crew, true, false)\n'))
PY

mutation "31 a seed start ignores hunger (Q1)" simd a_seed_start_may_turn_hunger_on_and_a_save_start_may_not <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/scenario.rs'); s = p.read_text()
old = '                    hunger: hunger.unwrap_or(false),\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    hunger: false,\n'))
PY

mutation "32 the end line counts no meal (AC 10, RED)" simd the_end_line_counts_meals_and_a_bush_meal_is_not_a_forage <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/scenario.rs'); s = p.read_text()
old = '            eaten += fed.len();\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            eaten += 0;\n'))
PY

mutation "33 a bush meal counts as a forage (AC 10)" simd the_end_line_counts_meals_and_a_bush_meal_is_not_a_forage <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/scenario.rs'); s = p.read_text()
old = '                - fed.iter().filter(|id| at_bush.contains(id)).count();\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                - 0;\n'))
PY

mutation "34 the wire says nobody is miserable (AC 7)" simd each_dwarf_carries_his_own_needs_and_an_emitter_none <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/bridge.rs'); s = p.read_text()
old = '                .map(|(_, miserable)| *miserable),\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                .map(|_| false),\n'))
PY

mutation "35 the wire says nobody is hungry (AC 7)" simd each_dwarf_carries_his_own_needs_and_an_emitter_none <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/bridge.rs'); s = p.read_text()
old = '                .map(|(_, hungry)| *hungry),\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                .map(|_| false),\n'))
PY

mutation "36 a miserable dwarf keeps his tunic (AC 7, Q6)" tui a_miserable_dwarf_is_drawn_cold_and_the_roster_and_status_name_the_needs <<'PY'
import pathlib
p = pathlib.Path('crates/tui/src/view.rs'); s = p.read_text()
old = '                            MISERY_COLOUR\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                            dwarf_colour(identity.colour)\n'))
PY

mutation "37 the status line ignores misery (AC 10, RED)" tui the_status_line_counts_a_dwarf_turning_miserable_under_no_color <<'PY'
import pathlib
p = pathlib.Path('crates/tui/src/view.rs'); s = p.read_text()
old = '        let miserable = needing(|entity| entity.miserable);\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        let miserable = needing(|_| None);\n'))
PY

mutation "38 the roster names no need (AC 7, Q6)" tui a_miserable_dwarf_is_drawn_cold_and_the_roster_and_status_name_the_needs <<'PY'
import pathlib
p = pathlib.Path('crates/tui/src/view.rs'); s = p.read_text()
old = '                .chain(\n                    need.map(|need| format!(" {need}"))\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                .chain(\n                    need.filter(|_| false).map(|need| format!(" {need}"))\n'))
PY

mutation "39 the slump is never registered (AC 10, RED)" gui a_miserable_dwarfs_armature_slumps_with_the_flag_and_his_entity_does_not_move <<'PY'
import pathlib
p = pathlib.Path('crates/gui/src/ingest.rs'); s = p.read_text()
old = '                crate::project::slump_miserable_dwarf,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
PY

mutation "40 the misery line never prints a change (AC 7)" gui a_misery_line_is_reported_once_per_change_and_the_panel_names_the_need <<'PY'
import pathlib
p = pathlib.Path('crates/gui/src/ingest.rs'); s = p.read_text()
old = '            .filter(|(id, miserable)| before.get(id).is_some_and(|old| old != *miserable))\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            .filter(|_| false)\n'))
PY

mutation "41 the slump does not sink (Q5)" gui a_miserable_dwarfs_armature_slumps_with_the_flag_and_his_entity_does_not_move <<'PY'
import pathlib
p = pathlib.Path('crates/gui/src/project.rs'); s = p.read_text()
old = '            transform.translation.y -= SLUMP_SINK / METRES_TO_CELLS;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
PY

mutation "42 the slump never clears (Q5)" gui a_miserable_dwarfs_armature_slumps_with_the_flag_and_his_entity_does_not_move <<'PY'
import pathlib
p = pathlib.Path('crates/gui/src/project.rs'); s = p.read_text()
old = '        } else {\n            transform.rotation = rest;\n        }\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        }\n'))
PY

# ---- 13.10 review patch pass (2026-11-28): one row per new test. The two HungerOn skips (retire_meals,
# claim_jobs' misery set) change cost only, not behaviour, so no test can kill a row on them. AC 9's
# tick-bench re-run is their evidence.

mutation "43 an arrival eats on his way in (review D1)" sim-core a_hungry_arrival_walks_in_before_he_eats <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        if ecs.entity(entity).contains::<Arriving>() {\n            continue;\n        }\n'
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
PY

mutation "44 a bush marked mid-walk is still eaten (review, AC 3)" sim-core a_bush_marked_while_its_eater_walks_to_it_is_not_eaten <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                    && !ecs.resource::<Designations>().0.contains_key(&job.target)\n'
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
PY

mutation "45 a meal on a hunger-off world loads (review, AC 6)" simd a_meal_on_a_world_with_hunger_off_save_is_logged_and_the_daemon_keeps_ticking <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '            if !save.hunger\n                && matches!(\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            if false\n                && matches!(\n'))
PY

mutation "46 hungry is renamed on the wire (review, AC 7)" protocol a_dwarfs_needs_are_literal_on_the_wire <<'PY'
import pathlib
p = pathlib.Path('crates/protocol/src/lib.rs'); s = p.read_text()
old = '    pub hungry: Option<bool>,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '    #[serde(rename = "hunger")]\n    pub hungry: Option<bool>,\n'))
PY

mutation "47 miserable is renamed on the wire (review, AC 7)" protocol a_dwarfs_needs_are_literal_on_the_wire <<'PY'
import pathlib
p = pathlib.Path('crates/protocol/src/lib.rs'); s = p.read_text()
old = '    pub miserable: Option<bool>,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '    #[serde(rename = "misery")]\n    pub miserable: Option<bool>,\n'))
PY

mutation "48 the counts come before a refusal (review D2)" tui a_miserable_dwarf_is_drawn_cold_and_the_roster_and_status_name_the_needs <<'PY'
import pathlib
p = pathlib.Path('crates/tui/src/view.rs'); s = p.read_text()
counts = '        // 13.10 review round 2 (Wolf, (b)): always, on a world that reports needs. A hunger-off\n        // world reports none (simd sends neither flag), so its line carries no counts.\n        if mirror.entities().any(|entity| entity.hungry.is_some()) {\n            status.push_str(&format!("  hungry {hungry}  miserable {miserable}"));\n        }\n'
anchor = '        // 13.10 review (Wolf, D2 (a)): the refusal first, so the counts never push it off.\n'
assert s.count(counts) == 1 and s.count(anchor) == 1
p.write_text(s.replace(counts, '').replace(anchor, counts + anchor))
PY

mutation "49 a marked bush meal completes from a loaded save (review round 2, AC 3)" sim-core a_save_loaded_at_a_marked_bush_meals_last_work_tick_does_not_eat_the_bush <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '            let ate = !marked && {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            let ate = {\n'))
PY

mutation "50 a hunger-off world reports its needs (review round 2)" simd a_hunger_off_world_reports_neither_need <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/bridge.rs'); s = p.read_text()
old = '    let (hungry, miserable) = if world.hunger_on() {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '    let (hungry, miserable) = if true {\n'))
PY

mutation "51 the counts show only while someone is hungry (review round 2, Wolf (b))" tui a_miserable_dwarf_is_drawn_cold_and_the_roster_and_status_name_the_needs <<'PY'
import pathlib
p = pathlib.Path('crates/tui/src/view.rs'); s = p.read_text()
old = '        if mirror.entities().any(|entity| entity.hungry.is_some()) {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        if hungry > 0 {\n'))
PY

mutation "52 a miserable dwarf with no job wanders (seat AC 13)" sim-core a_miserable_dwarf_with_no_job_stands_still_and_a_fed_one_wanders <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
# Re-pointed 13.11: `wander` reads the rule once into `is_miserable`.
old = '        if is_miserable {\n            *state = JobState::Idle;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        if false {\n            *state = JobState::Idle;\n'))
PY

mutation "53 a miserable dwarf is offered no marked bush (seat AC 14)" sim-core a_miserable_dwarf_eats_a_marked_bush_and_spends_its_mark <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        .or_else(|| desperate.then(|| nearest(bushes(true))).flatten())\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        .or_else(|| false.then(|| nearest(bushes(true))).flatten())\n'))
PY

mutation "54 a hungry dwarf eats like a miserable one (seat AC 14)" sim-core a_miserable_dwarf_eats_a_marked_bush_and_spends_its_mark <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '            let desperate = miserable(hunger);\n            if let Some'
assert s.count(old) == 1
p.write_text(s.replace(old, '            let desperate = true;\n            if let Some'))
PY

mutation "55 the eaten bush keeps its mark (seat AC 14)" sim-core a_miserable_dwarf_eats_a_marked_bush_and_spends_its_mark <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                    if kind == JobKind::EatPlant {\n                        remove_forage_mark(ecs, target);\n                    }\n'
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
PY

mutation "56 the eaten bush keeps its forage job (seat AC 14)" sim-core a_miserable_dwarf_eats_a_marked_bush_and_spends_its_mark <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                            _ => job.kind == JobKind::Forage && job.target == target,\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                            _ => false,\n'))
PY

mutation "57 a miserable dwarf is offered no loose berries (seat AC 14)" sim-core a_miserable_dwarf_eats_loose_berries_and_a_hungry_one_does_not <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        .or_else(|| desperate.then(|| nearest(berries(true))).flatten())\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        .or_else(|| false.then(|| nearest(berries(true))).flatten())\n'))
PY

mutation "58 the eaten item keeps its haul job (seat AC 14)" sim-core a_miserable_dwarfs_loose_meal_spends_the_items_unclaimed_haul_job <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                            JobKind::Eat { item } => job.kind == JobKind::Haul { item },\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                            JobKind::Eat { .. } => false,\n'))
PY

mutation "59 an eaten item gets a haul job (seat AC 14)" sim-core a_miserable_dwarfs_loose_meal_spends_the_items_unclaimed_haul_job <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        if jobs.haul_items.contains(&item) || jobs.eat_items.contains(&item) {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        if jobs.haul_items.contains(&item) {\n'))
PY

mutation "60 a miserable dwarf's loose meal is retired (seat AC 14)" sim-core a_miserable_dwarf_eats_loose_berries_and_a_hungry_one_does_not <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                (stored.contains(&item) || desperate && uncarried.contains_key(&item))\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                (stored.contains(&item) || false && desperate && uncarried.contains_key(&item))\n'))
PY

mutation "61 a hungry dwarf's meal survives its pile (seat AC 14)" sim-core removing_the_pile_ends_a_meal_of_its_berries_at_once <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                (stored.contains(&item) || desperate && uncarried.contains_key(&item))\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                (stored.contains(&item) || uncarried.contains_key(&item))\n'))
PY

mutation "62 a held haul's berries are offered (seat AC 14)" sim-core a_miserable_dwarf_leaves_a_held_forage_job_and_a_held_haul_alone <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                    .any(|job| job.kind == JobKind::Haul { item: **item })\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                    .any(|job| false && job.kind == JobKind::Haul { item: **item })\n'))
PY

mutation "63 a held forage job's bush is offered (seat AC 14)" sim-core a_miserable_dwarf_leaves_a_held_forage_job_and_a_held_haul_alone <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                            && !held.iter().any(|job| job.target == **pos)\n'
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
PY

mutation "64 a miserable dwarf's loose meal does not load (seat AC 14)" simd the_live_load_takes_a_save_holding_a_miserable_dwarfs_loose_meal <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '                        && (stored_items.contains(&item) || loose_meal))\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                        && (stored_items.contains(&item) || false && loose_meal))\n'))
PY

mutation "65 a hungry dwarf's loose meal loads (seat AC 14)" simd a_loose_meal_of_a_merely_hungry_dwarf_or_a_hauled_item_save_is_logged_and_the_daemon_keeps_ticking <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '                        desperate_meals.contains(&job.id.0) && !carried.contains(&item);\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                        !carried.contains(&item);\n'))
PY

mutation "66 an item both eaten and hauled loads (seat AC 14)" simd a_loose_meal_of_a_merely_hungry_dwarf_or_a_hauled_item_save_is_logged_and_the_daemon_keeps_ticking <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '        if let Some(item) = seen_eat_items.intersection(&seen_haul_items).next() {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        if let Some(item) = seen_eat_items.intersection(&seen_haul_items).next().filter(|_| false) {\n'))
PY

mutation "67 a hungry dwarf's roster face is the fed one (seat amendments 2, 3)" gui the_roster_opens_each_line_with_a_mood_face_and_a_miserable_dwarf_reads_cold <<'PY'
import pathlib
p = pathlib.Path('crates/gui/src/ingest.rs'); s = p.read_text()
old = '                (false, true) => (":| ", crate::appearance::FACE_HUNGRY_COLOR),\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                (false, true) => (":) ", crate::appearance::FACE_HUNGRY_COLOR),\n'))
PY

mutation "68 a miserable dwarf's roster face is the hungry one (seat amendments 2, 3)" gui the_roster_opens_each_line_with_a_mood_face_and_a_miserable_dwarf_reads_cold <<'PY'
import pathlib
p = pathlib.Path('crates/gui/src/ingest.rs'); s = p.read_text()
old = '                (true, _) => (":( ", crate::appearance::FACE_MISERABLE_COLOR),\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                (true, _) => (":| ", crate::appearance::FACE_MISERABLE_COLOR),\n'))
PY

mutation "69 a miserable dwarf's roster name keeps his tunic (seat amendment 2)" gui the_roster_opens_each_line_with_a_mood_face_and_a_miserable_dwarf_reads_cold <<'PY'
import pathlib
p = pathlib.Path('crates/gui/src/ingest.rs'); s = p.read_text()
old = '        let name_color = if miserable {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        let name_color = if false {\n'))
PY

mutation "70 a miserable dwarf's roster face is the hungry yellow (seat amendment 3)" gui the_roster_opens_each_line_with_a_mood_face_and_a_miserable_dwarf_reads_cold <<'PY'
import pathlib
p = pathlib.Path('crates/gui/src/ingest.rs'); s = p.read_text()
old = '                (true, _) => (":( ", crate::appearance::FACE_MISERABLE_COLOR),\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                (true, _) => (":( ", crate::appearance::FACE_HUNGRY_COLOR),\n'))
PY

mutation "72 a hungry dwarf's roster face is the fed green (seat amendment 3)" gui the_roster_opens_each_line_with_a_mood_face_and_a_miserable_dwarf_reads_cold <<'PY'
import pathlib
p = pathlib.Path('crates/gui/src/ingest.rs'); s = p.read_text()
old = '                (false, true) => (":| ", crate::appearance::FACE_HUNGRY_COLOR),\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                (false, true) => (":| ", crate::appearance::FACE_FED_COLOR),\n'))
PY

mutation "73 a fed dwarf's roster face is grey again (seat amendment 3)" gui the_roster_opens_each_line_with_a_mood_face_and_a_miserable_dwarf_reads_cold <<'PY'
import pathlib
p = pathlib.Path('crates/gui/src/ingest.rs'); s = p.read_text()
old = '                (false, false) => (":) ", crate::appearance::FACE_FED_COLOR),\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                (false, false) => (":) ", grey),\n'))
PY

mutation "71 a world that reports no needs gets roster faces (seat amendment 2)" gui the_roster_lists_every_dwarf_in_id_order_and_follows_a_trade_change <<'PY'
import pathlib
p = pathlib.Path('crates/gui/src/ingest.rs'); s = p.read_text()
old = '        if let Some(hungry) = entity.hungry {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        if let Some(hungry) = entity.hungry.or(Some(false)) {\n'))
PY
