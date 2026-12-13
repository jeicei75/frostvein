# Mutation set for story 5.1. Run:
# scripts/mutate.sh _bmad-output/implementation-artifacts/mutations/5-1-the-world-grows-things-that-glow.sh

# Retired 2026-10-05 (12.7): "tree yield guard always spawns stone" attacked `if yields_stone || true` in execute_jobs.
# Dig and channel can no longer be marked on tree tiles (12.7), so the tree branch and `yields_stone` are gone;
# a tree yields wood through a cut, pinned by 12-7.sh (rows 1, 2, 5 and 5b).

mutation "tree placement ignores the camp clearing" sim-core pines_use_both_tree_materials_and_leave_the_camp_clear <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/worldgen.rs'); s = p.read_text()
old = '''            if (x as i32 - camp.x).abs() <= camp_radius + 1
                && (y as i32 - camp.y).abs() <= camp_radius + 1
            {
                continue;
            }
'''
# 13.9: `place_plants` repeats this block after `place_trees`; the first match is the trees'.
assert s.count(old) == 2
p.write_text(s.replace(old, '', 1))
PY

mutation "trees consume the worldgen stream" sim-core spawn_positions_for_seed_42_are_pinned <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '        let mut tree_rng = ChaCha8Rng::seed_from_u64(seed ^ STREAM_TREES);\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '        let mut tree_rng = ChaCha8Rng::seed_from_u64(seed ^ STREAM_WORLDGEN);\n'))
PY

mutation "the emitter draw pass is deleted" tui growing_world_instrument_counts_change_with_trees_and_emitters <<'PY'
import pathlib
p = pathlib.Path('crates/tui/src/view.rs'); s = p.read_text()
# Re-pointed 2026-08-22: 5.2 moved `tui` off `snapshot.*` onto the shared client-core mirror,
# which rotted this anchor. The seam is unchanged.
old = '''    for entity in mirror.entities() {
        match entity.kind {
            EntityKind::Dwarf => {}
            EntityKind::Torch | EntityKind::Campfire => {
                if let Some(index) = screen_index(entity.pos) {
                    framebuffer.cells[index] = entity_cell(entity.kind, entity.state);
                }
            }
        }
    }

'''
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
PY

mutation "delta drops emitters while snapshot keeps them" simd snapshot_and_delta_carry_the_same_emitters <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/bridge.rs'); s = p.read_text()
old = '            .chain(world.emitters().into_iter().map(emitter_entity))\n'
assert s.count(old) == 2
at = s.rfind(old)
p.write_text(s[:at] + s[at + len(old):])
PY

mutation "terrain amplitude returns to four" sim-core default_world_has_mountainous_height_span <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/worldgen.rs'); s = p.read_text()
old = '            let height = (dims.z as f64 / 2.0 + (noise * 2.0 - 1.0) * 12.0).round();\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            let height = (dims.z as f64 / 2.0 + (noise * 2.0 - 1.0) * 4.0).round();\n'))
PY

# Inverted 13.11 (#227, Wolf's Q3 ruling): homes ARE each dwarf's spawn cell now, which is what
# this row used to sabotage in. The row now puts the camp home back, which froze every idle dwarf
# from crew 100 up.
mutation "dwarf wander homes return to the camp" sim-core two_hundred_idle_dwarves_all_move_and_none_in_lockstep <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
# Re-pointed 13.11 review P13: the embark home is set by `home_spot` after the spawn, so the
# spawn_dwarf line no longer decides it (the old literal still matched, and changed nothing).
old = '            if let Some(home) = home_spot(seed, id, camp, &from_camp) {\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '            if let Some(home) = Some(camp) {\n'))
PY

mutation "lantern saves reach the live world" simd loading_rejects_static_lantern_emitters_before_the_wire_bridge <<'PY'
import pathlib
p = pathlib.Path('crates/simd/src/main.rs'); s = p.read_text()
old = '''            if *light == sim_core::LightKind::Lantern {
                bail!("save emitter {id} uses unsupported lantern kind");
            }
'''
assert s.count(old) == 1
p.write_text(s.replace(old, ''))
PY

mutation "the shipped world seed changes unnoticed" sim-core default_world_has_mountainous_height_span <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = 'pub const DEFAULT_SEED: u64 = 0xF005_7E1A;\n'
assert s.count(old) == 1
p.write_text(s.replace(old, 'pub const DEFAULT_SEED: u64 = 42;\n'))
PY
