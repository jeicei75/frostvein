# 13.11 round-2 patch pass, R2: row 55 of mutations/13-11.sh alone (P11's hold side). Run alone, after commit:
#   env -u NO_COLOR RUST_TEST_THREADS=1 scripts/mutate.sh _bmad-output/implementation-artifacts/13-11-signoff/prototypes/rerun-row-55.sh

mutation "55 a gatherer with no way round never holds (review D1/P11, the hold side; round 2 R2)" sim-core a_blocked_gatherer_walks_round_to_the_fire_or_holds_with_no_way_round <<'PY'
import pathlib
p = pathlib.Path('crates/sim-core/src/lib.rs'); s = p.read_text()
old = '                                        _ => {\n                                            end_gather_walk(&mut idle, tick);\n                                            *state = JobState::Idle;\n                                        }\n'
assert s.count(old) == 1
p.write_text(s.replace(old, '                                        _ => {}\n'))
PY
