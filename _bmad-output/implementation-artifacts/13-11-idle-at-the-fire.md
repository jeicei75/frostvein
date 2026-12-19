---
model: claude-fable-5-2  # the session's harness model, not the Opus default; Wolf did not pick it for this story
baseline_commit: 91a58410
---

# Story 13.11: Idle at the Fire

Status: in-progress

## Story

As the boss,
I want an idle dwarf to gather at the fire, nap and wander across levels, instead of standing still,
so that the fortress is not lifeless when there is no work.

## Branch

`story-13-11-idle-at-the-fire`, cut from `main` `91a58410` (13.10's merge as PR #247). 13.10's close-out is already on `main` (`f69bcd6b`), so this branch carries no close-out commit.

**Folds in:** #186 (wander is same-level only) and #227 (idle dwarves never move from about crew 50 up; routed here by Wolf, 2026-11-01). The PR closes both, each on its own `Closes #N` line and nothing else on that line (memory: `closing-keyword-closes-whole-issue`).

**Standing ACs that apply:** Epic 13's M3 ACs 1–8 (**one full gate per story, at PR**), plus M4 ACs 10–12 and 16–18.
- AC 13: an idle activity never refuses work or a meal (AC 3 below).
- AC 14 and 15 do not apply: no food or fuel stock, no new trade.
- AC 16: the two poses are plain transforms, so they go **straight to the seat** with no draft. The tui look is Q6, for Wolf to approve.

**Wire diff (AD-6, snake_case, Q4 (a)):**
- `protocol::Entity` gains `idle: Option<IdleKind>`, with `#[serde(default, skip_serializing_if = "Option::is_none")]` like `hungry`. `IdleKind` is `gather` or `nap`.
- It is `None` for every non-dwarf, every dwarf holding a job, and every wandering dwarf, so those stay byte-identical.
- No new `Snapshot`/`Delta` field, no new command, no `JobState` change.

**Saved field:** `SavedDwarf.idle: Idle`, with no `#[serde(default)]`. Every state hash moves, and so does behaviour, so the record reads end lines (standing AC 12).

## Task 0: Wolf rules before dev

Each question has a recommendation, and the ACs and Tasks are written for it. A different answer amends the ACs it names.

**Ruled 2026-12-07 (Wolf):** Q1–Q7 all (a): "1 yes 2 ok now we will tweak timing later on 3 yes 4 ok 5 ok 6 ok 7 ok". Q2's numbers ship as written; timing is tuned later, not in this story. Implementer: **claude-opus-5-5**, direct.

- **Q1. Always on, or a world setting like hunger (Found C)?**
  - (a) **Recommended:** always on, in every world. The two wander fixes (#186, #227) already move every scenario in which an idle dwarf wanders, so a setting would save no re-pin. Every committed scenario, the cage sweep and the long tests are re-read and re-pinned with the reason (standing AC 11).
  - (b) A third saved setting, on in the fresh game only. The wander fixes stay always on, so the re-pins still happen; only gathering and napping are held back.
- **Q2. The idle set and its numbers (standing AC 18; tuned at the seat).**
  - (a) **Recommended:**
    - A jobless dwarf is in one of three activities: **wander**, **gather**, **nap**. It starts in wander.
    - A wander spell lasts `IDLE_SPELL_TICKS = 300` (30 s at 1x). When it ends, `idle_choice(seed, id, tick) % 100` picks the next: below 60 another wander spell, below 85 gather, otherwise nap. The hash is the `start_hunger` shape (`lib.rs:769`): it draws on no RNG stream.
    - **Gather:** the dwarf walks to the nearest campfire and stands by it for `GATHER_HOLD_TICKS = 300`. Only a campfire within `GATHER_RANGE = 48` cells on x and y counts, and only with a route inside `MAX_ASTAR_NODES`. With neither, the choice is a wander spell.
    - **Nap:** the dwarf stays on its tile for `NAP_TICKS = 300`.
    - After a hold or a nap the next spell is always a wander, so two rests never chain on one tile.
    - A gatherer that waits `ARRIVAL_PATIENCE_TICKS` (100) on an occupied tile stops there and holds where it stands. That is how a crowd spreads round the fire.
    - A miserable dwarf with no job still stands (13.10 AC 13). An arrival has no idle life until its walk-in ends.
    - Any job ends the activity: a claim, a handed haul, a meal. The dwarf starts a fresh wander spell when the job is gone.
  - (b) Other numbers or shares.
- **Q3. The wander fixes (#186, #227, the lockstep NOTE).**
  - (a) **Recommended:**
    - **#186:** a wander step is drawn from `astar_neighbours` (`lib.rs:1843`), so it takes a ramp like any walk. The leash stays on x and y (`WANDER_RADIUS`), and z is free.
    - **#227:** an embark dwarf's home is its own spawn cell, not the camp (`lib.rs:5200`). Arrivals already get their home where the walk-in ends.
    - **Lockstep:** each wander step is followed by a rest of `WANDER_REST_TICKS + idle_choice(seed, id, tick) % WANDER_PAUSE_TICKS`, with `WANDER_PAUSE_TICKS = 20`. A dwarf ambles with pauses of 1 to 3 s at 1x, and no two dwarves keep one rhythm. The walk pace (`STEP_REST_TICKS`) does not change.
  - (b) Keep the fixed 10-tick rest and stagger only the spawn phase more widely. Twenty of 200 still step together on every tick.
- **Q4. The state's shape (mechanism; AD-6, AD-11).**
  - (a) **Recommended:** one required component on every dwarf, saved whole:
    ```rust
    #[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    pub enum Idle {
        Wander { until: u64 },
        ToFire { fire: Pos, waited: u32 },
        AtFire { until: u64 },
        Nap { until: u64 },
    }
    ```
    The wire carries `gather` for `ToFire` and `AtFire`, and `nap` for `Nap`, only while the dwarf holds no job. `ToFire` reads `state: walk` and `AtFire` reads `state: idle`, so a client can tell them apart with no third value.
  - (b) Wolf edits the shape.
- **Q5. The gui look (FR66, standing AC 16: plain, straight to the seat).**
  - (a) **Recommended:** two transforms on the armature node, composed with the slump and the cut nudge (`project.rs:2816`, `:2869`).
    - A napping dwarf lies on his back: pitched back `NAP_PITCH = 85°` about his feet. It pops on and off with no ease.
    - A dwarf at the fire (`gather` and `state: idle`) is turned to face it, by the dig-facing precedent (`project.rs:2937`). A dwarf walking to the fire looks like any walker.
    - The selection panel appends `napping` or `by the fire` after the trade and the need.
    - The gui prints `gui dwarf {id} idle gather|nap|off` on stderr at each change, beside `report_misery_changes` (`ingest.rs:1910`).
  - (b) Authored sit and sleep clips. That is an art round under the M2-24 hard stop.
- **Q6. The tui look (NFR10; this is the draft for Wolf to approve).**
  - (a) **Recommended:**
    ```
    map:     a napping dwarf is drawn as `z` in his tunic colour (ASCII, so no terminal draws it as an emoji)
             a dwarf at the fire keeps his glyph
    roster:  "Bifur Ironhand  miner  napping"   /   "...  hauler  by the fire"   (after any need word, in STATUS_TEXT grey)
    status:  "... hungry 2  miserable 1  fire 12  nap 7"   (last on the line, so at 80 columns it is the first thing clipped)
    ```
  - (b) Wolf edits the draft.
- **Q7. The idle bench file and NFR12 (standing AC 10; Found A, B).**
  - (a) **Recommended:** NEW committed `scenarios/idle-two-hundred.json`: 256², `DEFAULT_SEED`, crew 200, no commands, 3,000 ticks, hunger and arrivals off. `main`'s `simd` reads it, so `tick-bench.sh` compares it with `main` directly.
    - Its tick mean on `main` is 0.055 ms, because nobody moves. Any idle life is beyond that floor, so this row always needs Wolf's ruling under standing AC 10. The recommendation is to accept it while the row's mean stays under 2 ms and `two-hundred-on-256` stays inside NFR12 (mean ≤ 25 ms, p99 < 100 ms). This is the baseline 13.6's AC 8 left for this story to re-take.
  - (b) No new file. The idle cost at 200 is then read only at the seat.
- Then **ASK which implementer** (memory: `dev-implementer-is-sonnet-not-codex`).

## Found at creation (2026-12-07, `main` `91a58410`, release)

- **A. #227 reproduces.** Four live daemons on a throwaway file (256², `DEFAULT_SEED`, hunger and arrivals off, no commands), read by a wire tap over 600 deltas at fast4x. Dwarves that changed tile at all:

  | crew | moved | changed level | within 3 of the fire at the end |
  |---|---|---|---|
  | 5 | 5 | 0 | 5 |
  | 50 | 48 | 0 | 48 |
  | 100 | **0** | 0 | 48 |
  | 200 | **0** | 0 | 48 |

  The tap is the instrument's control: it reads movement at crew 5 and none at crew 200 on the same build. In the fresh game (`simd 7451 --crew 200`, hunger on) 66 of 200 moved in 600 ticks and 14 changed level: my reading is that those are hungry dwarves walking to bushes, not wanderers, since the hunger-off world shows none.
- **B. The idle world costs nothing today.** `simd --bench` on the same crew-200 file, 3,000 ticks: `mean=0.0546 p99=0.1276 max=0.782`, end line `crew=200 … eaten=0 hungry=0 miserable=0`.
- **C. The bench line today:** `bench two-hundred-on-256 end tick=2500 marks=1434 items=674 zones=1800 goals=28/0/0/25 done=dig:275,cut:90 stored=60 cells=2194 crew=200 arriving=0 foraged=32 food=25 eaten=32 hungry=13 miserable=0`. 13.8's record counts 152 of its 200 dwarves as spill spawns standing more than `WANDER_RADIUS` from their home, the camp (`13-8-they-keep-coming.md:63`). They start to move with this story, so this line will move.
- **D. #186 is pinned, not fixed.** `ONE_LEVEL_ISLANDS` holds `(13, 6, 0)`, `(15, 4, 1)`, `(15, 4, 4)` (`tests/scenario.rs:3083`). The issue's unlanded probe (wander from `astar_neighbours`) took the sweep from 5 of 32 to 1 of 32.
- **E. `wander` is the only idle system** (`lib.rs:3866-4045`). Its order of cases is: a job holder is skipped; the cooldown counts down; an idle dwarf with a `Path` follows it (an exit path, `:3930`); an arrival plans its walk-in (`:3980`); a miserable dwarf stands (`:4014`); then the random step (`:4018-4043`).
  - The epic's `lib.rs:3626` NOTE is now at `:5234-5238`: the spawn stagger `id % WANDER_REST_TICKS`.
  - The arrival branch is the only "walk an idle dwarf to a place" code. A blocked exit-path follower that is not an arrival waits with no limit (`:3939-3950`).
- **F. Home moves in five places:** `release_claim` (`:2467`), `step_aside` (`:2507`), `try_squeeze` (`:2575`), `resolve_blocked_step` (`:2901`) and `wander` itself. An idle dwarf pushed out of a worker's way is given a `Path` and a new home there.
- **G. No fire can be out yet.** Every campfire is an `Emitter(LightKind::Campfire)` (`lib.rs:252-259`, `:5367`), always lit. 13.12 adds lit and out.
- **H. `protocol::Entity` has no `Default`** (13.10 Found G): every struct literal lists every field, about 75 of them across protocol, simd, client-core, tui and gui.
- **I. The gui's fresh-world capture guard** fails on a frozen crew: "no dwarf position changes" (`gui/src/capture.rs:505`), and #227 records `:596` tripping on `--crew 200`.

## Acceptance Criteria

1. **An idle dwarf has a life (FR66).** A jobless dwarf that is neither miserable nor walking in is wandering, gathering or napping, by Q2's rule. On `DEFAULT_SEED` at crew 5 with no orders, each of the three activities is seen in at least one dwarf within 3,000 ticks.
2. **Wander crosses levels (#186).**
   - A red test first: an idle dwarf on a cell whose only free neighbour is a ramp step to another level stands for 500 ticks on `main`. After the change it leaves that cell within 200 ticks.
   - The cage sweep's `ONE_LEVEL_ISLANDS` is re-read. Each entry is gone, or is re-pinned with what holds the dwarf, read by dump (`tests/scenario.rs:3083`).
3. **Idle life never costs work (standing AC 13).**
   - Two runs from one sim-written save that differ only in one dwarf's `idle` (`Wander` against `Nap`, and against `AtFire`): a job of his trade made after the load is claimed on the same tick in both. The same holds for a hungry dwarf's meal.
   - The wire `idle` is `None` while he holds the job, and he starts a wander spell when it is gone.
4. **Two hundred idle dwarves move (#227).** On `scenarios/idle-two-hundred.json` (Q7):
   - every dwarf changes tile at least once in the 3,000 ticks: the end line reads `moved=200` (today 0 of 200 move);
   - no dwarf stays on one tile longer than `IDLE_STILL_BOUND`, a constant the test names from its measured reading plus a margin.
5. **No lockstep.** On the same world over 2,000 ticks (`LOCKSTEP_TICKS`; 1,000 until review P13, whose embark walk-out is not wander steps), take each dwarf's tile changes made while its activity is wander. No two dwarves with at least 10 such steps made them on the same ticks. (Today every pair of stepping dwarves with equal `id % 10` does.)
6. **A crowd at the fire (FR49).**
   - With 200 dwarves all sent to gather (a sim-written save with every dwarf's `idle` edited to `ToFire`), no tile ever holds two dwarves.
   - A gatherer that has waited `ARRIVAL_PATIENCE_TICKS` ticks in a row on an occupied tile holds where it stands, and every dwarf is holding by `CROWD_SETTLE_BOUND`.
   - Every dwarf changes tile again by `CROWD_FREE_BOUND`. The test names both bounds from its measured readings plus a margin.
7. **Determinism and save (NFR9, AD-11, standing AC 12).**
   - Same seed and commands give the same `idle` for every dwarf on every tick.
   - A world saved with one dwarf walking to the fire, one at it and one napping, then loaded and stepped 1,000 ticks, equals the never-saved world.
   - A save missing `idle` is refused, with a positive control. The four committed saves in `scenarios/saves/` are patched as data.
   - `simd`'s load validator refuses, each naming the cause: a `ToFire` whose `fire` holds no campfire; a `ToFire` whose `waited` is at or over `ARRIVAL_PATIENCE_TICKS`; a dwarf holding a job whose `idle` is not `Wander`.
8. **Both clients show it (NFR10).**
   - A dwarf `Entity` carries `idle` per the wire diff. The wire name and both values are pinned by a literal.
   - The tui draws Q6's look, with no TUI regression and no TUI input.
   - The gui draws Q5's two poses, the selection word and the stderr line.
9. **Outcomes that move carry a reason (standing AC 11).** Every committed scenario's end line on `main` and on HEAD is recorded side by side, and each moved pin (scenario asserts, the cage sweep, the long tests, pixel guards) is re-pinned with its reason beside it.
10. **The bench delta (standing AC 10, NFR12).** `RUNS=5 scripts/tick-bench.sh main HEAD` over the committed files, the new idle file included. The idle row's reading goes to Wolf (Q7).
11. **The instruments are tested (standing AC 8).**
    - The end line's new fields (Task 6) read `moved=0` on a world where every dwarf is boxed in, and `moved>=1`, `gather>=1`, `nap>=1` on worlds built for each, driven through the binary.
    - The tui capture shows a `z` for a napping entity and the status counts follow.
    - The gui headless test shows each pose appear and go with the mirror flag.
12. **The mutation table kills** (Task 8), and `python3 scripts/audit-mutations.py` exits 0.
13. **The seat (FR66, standing AC 16, 17).** In a fresh game with no orders, Wolf watches the idle crew while it grows, and his judgement against "not boring when not actively doing anything" is recorded in his words. Numbers changed at the seat stay under the hard stop: two rounds, then back to Wolf. The gui frame rate is recorded beside 13.10's reading.
14. **The crew spreads (Amendment 1, A1-A4).**
    - A gatherer keeps his home and walks back to it after his stand; beyond `WANDER_LEASH` a wanderer walks home first (A1). simd's load validator refuses a walk home that has waited out `ARRIVAL_PATIENCE_TICKS`.
    - Every dwarf gets his own seeded home spot round the camp (A2): an arrival walks in to his, and the embark crew walks out to theirs from the spawn (review D4/P13; the A2 draft as written). The spawn cell is home only on a world with no room for that ring.
    - The wander leash is `WANDER_LEASH` 8, split from the walk-in and fire goal box's `WANDER_RADIUS` 3 (A3).
    - At most `FIRE_CAP` 8 dwarves walk to or stand by the fire, counting both (A4).
15. **Each dwarf keeps his own tempo (runs 2-4).**
    - A wanderer strolls `skewed` 2-25 cells (`STROLL_STEPS`) at the step pace, then lingers `skewed` 10-400 ticks (`LINGER_TICKS`), drawn per dwarf and per stroll from the seed.
    - A stroll whose next cell is taken ends; it never waits in anyone's way. A job claimed mid-linger walks to its work at the step pace. A blocked arrival plans round the crowd before he settles short.
16. **The amendment's rows kill.** Rows 27-36 of `mutations/13-11.sh` (one per decision above), the rows re-pointed by the amendment (13-11 rows 1, 5, 5b, 5c, 5d; 2.2's three wander rows; #74's "wander forgets the rule") are run, not only audited, and `audit-mutations.py` exits 0. AC 9's end lines and AC 10's bench delta are re-read on the kept code, and the full gate runs once on it.

## Tasks / Subtasks

- [x] **Task 0: Wolf's rulings (Q1–Q7).** Ruled 2026-12-07, all (a). Implementer claude-opus-5-5.
- [x] **Task 1: the wander fixes (AC 2, 4, 5).** UPDATE `crates/sim-core/src/lib.rs`.
  - [x] Write AC 2's red test first, in the `tests` module beside the hand-built terrains (`:10118`), and see it fail.
  - [x] The random step (`:4018-4033`) draws from `astar_neighbours(&terrain, &blocked, here)`, keeping the x and y leash and the `occupied` filter. Remove the stale NOTE at `:4018`.
  - [x] `spawn_dwarves`' call (`:5200`) passes the spawn cell as `home`.
  - [x] NEW `fn idle_choice(seed: u64, dwarf: Id, tick: u64) -> u64`, the FNV shape of `reaction_delay` (`:737`). The step's rest becomes `WANDER_REST_TICKS + (idle_choice(..) % WANDER_PAUSE_TICKS) as u32` (`:4034`). `wander` needs `Res<Seed>` and `Res<Tick>`. Rewrite the NOTE at `:5234`.
  - [x] Tests pinned on the old rule and to be re-read: `wander_rest_is_ten_ticks` (`:10729`), `dwarves_spawn_idle_and_wander_in_staggered_id_order` (`:9423`), the radius guard (`:9485-9515`), `same_seed_wanders_identically` and `wander_directions_are_not_constant` (`tests/scenario.rs:276`, `:329`), `a_dwarf_that_travelled_to_a_distant_job_still_wanders_afterwards` (`:2206`).
- [x] **Task 2: the idle activities (AC 1, 3, 6).** UPDATE `lib.rs`.
  - [x] Constants beside `WANDER_REST_TICKS` (`:53`): `IDLE_SPELL_TICKS`, `GATHER_HOLD_TICKS`, `NAP_TICKS`, `GATHER_RANGE`, `WANDER_PAUSE_TICKS`.
  - [x] `pub enum Idle` (Q4) on every dwarf at both spawn sites: `spawn_dwarf` (`:5227`) and `from_save` (`:4439`). A fresh dwarf gets `Wander { until: idle_choice(seed, id, 0) % IDLE_SPELL_TICKS }`, so a crew does not choose on one tick.
  - [x] In `wander`, after the miserable check (`:4014`) and before the random step:
    - `Wander` past its `until`: choose by Q2. A gather plans one `astar` to the walkable cells within `WANDER_RADIUS` of the nearest campfire in range (the arrival branch's goal box, `:3986-3998`), inserts the `Path` and sets `ToFire`. No fire or no route: a new `Wander` spell.
    - `Nap` and `AtFire`: `state = Idle`, no step, no draw. Past `until`: `Wander { until: tick + IDLE_SPELL_TICKS }`.
  - [x] In the path-follower branch (`:3930-3976`): a `ToFire` dwarf counts `waited` on an occupied tile as an arrival does, and at `ARRIVAL_PATIENCE_TICKS`, or when its path ends or is given up, it becomes `AtFire { until: tick + GATHER_HOLD_TICKS }` with `home` where it stands. Share the arrival's patience code; do not write a second copy.
  - [x] A `ToFire` dwarf with no `Path` (a `clear_paths` took it, `:2484`) re-plans, as an arrival does.
  - [x] A job holder's `Idle` is `Wander { until: tick + IDLE_SPELL_TICKS }`, so he starts a full wander spell when the job is gone. Set it at the top of `wander`'s loop where job holders are skipped (`:3916`), so every way of getting a job is covered in one place. An arrival and a miserable jobless dwarf get the same.
  - [x] `// NOTE:` at the campfire filter: every campfire is lit until 13.12.
  - [x] Readers: `pub fn idle(&self) -> Vec<(Id, Idle)>`, sorted by `Id` like `hungry()` (`:5054`).
  - [x] Scenario tests in `tests/scenario.rs` for AC 1, 3, 4, 5, 6. Build a given idle state from a sim-written save with `idle` edited, never by waiting for the hash to choose it. Read the campfire from `emitters()` (`:5114`); never hardcode a cell.
- [x] **Task 3: save and the load validator (AC 7).** UPDATE `crates/sim-core/src/save.rs`, `lib.rs`, `crates/simd/src/main.rs`, `tests/serve.rs`, `crates/sim-core/tests/save_load.rs`.
  - [x] `SavedDwarf.idle: Idle` with the no-default NOTE (`save.rs:78-80` shape). `to_save` (`:4287`), `from_save` (`:4385`), and every `SavedDwarf { .. }` literal in the two test files.
  - [x] The three refusals in the per-dwarf loop (`main.rs:971`), beside the `arriving` checks (`:1105`, `:1119`). Each refusal test goes through a real daemon Load with a save **the sim wrote** as its positive control.
  - [x] Patch `scenarios/saves/*.save` with a throwaway script, not committed: each dwarf gets `"idle": {"Wander": {"until": 0}}` in the encoding `serde` gives the enum.
- [x] **Task 4: the wire (AC 8).** UPDATE `crates/protocol/src/lib.rs`, `crates/simd/src/bridge.rs`.
  - [x] `pub enum IdleKind { Gather, Nap }` (snake_case) and `Entity.idle` (`:256-276`), pinned in a wire literal that carries `"idle":"nap"`, and the bare-dwarf literal kept byte-identical.
  - [x] `dwarf_entities` (`bridge.rs:199`) joins `idle()` and sends `None` for a job holder and for `Wander`. `emitter_entity` sends `None`. One bridge test per value.
  - [x] Every `Entity { .. }` literal (Found H).
- [x] **Task 5: the clients (AC 8).** UPDATE `crates/client-core/src/lib.rs`, `crates/tui/src/view.rs`, `src/palette.rs`, `crates/gui/src/project.rs`, `src/ingest.rs`, `src/appearance.rs`.
  - [x] NEW `pub fn idle_text(entity: &protocol::Entity) -> Option<&'static str>` beside `need_text` (`client-core :90`): `napping`, `by the fire` (only with `state: idle`), else `None`.
  - [x] tui: the `z` cell in `palette.rs`, pinned in `every_look_is_pinned` (`:329`) and drawn in the dwarf's tunic colour by the identity override (`view.rs:453-459`); the roster word after the need (`:564-585`); the status counts last (`:537`), only when the world reports them.
  - [x] gui: NEW system `pose_idle_dwarf` modelled on `slump_miserable_dwarf` (`project.rs:2869`), registered after it and composed with it and with `nudge_dwarf_for_cut`. `NAP_PITCH` in `appearance.rs` beside `SLUMP_PITCH` (`:314`). The fire-facing yaw by the dig-facing precedent (`:2937`). The selection word in `name_readout_spans` (`ingest.rs:1921`), and the stderr line beside `report_misery_changes` (`:1910`).
  - [x] Tests: tui beside the 13.10 need tests (`view.rs:1421`), and one in `tui/tests/client.rs` on the stub server, where the `z` and the status counts follow an entity's `idle` turning `nap`; gui headless beside the slump test in `gui/tests/headless.rs`.
- [x] **Task 6: the instruments (AC 4, 10, 11).** UPDATE `crates/simd/src/scenario.rs`, `tests/bench.rs`; NEW `scenarios/idle-two-hundred.json`.
  - [x] The end line (`scenario.rs:495-513`) appends ` moved=M stillest=T gather=G nap=N` after `miserable=`. `moved` is the count of dwarves that changed tile during the run and `stillest` is the longest run of ticks any dwarf spent on one tile, both tracked per step outside the timed span (`:415-417`). `gather` and `nap` are counts at the end tick. Check every end-line reader first (`bench.rs:102`, `:200-203`; memory: `new-log-line-breaks-next-line-readers`).
  - [x] The idle file (Q7), and an `#[ignore]` release test beside `the_two_hundred_on_256_scenario_does_real_work` (`bench.rs:375`) asserting `moved=200`.
  - [x] Instrument tests in `bench.rs` per AC 11, on saves written by `sim_core` in the test.
  - [x] **RED first, for each instrument.** Restore each with an edit, never `git checkout --` (memory: `sabotage-restore-trap`).
    - Stop counting moves: the bench test must fail on `moved=0`.
    - Make the tui draw a napping dwarf as any other: the tui test must fail.
    - Leave `pose_idle_dwarf` unregistered: the headless test must fail.
- [x] **Task 7: the re-pins and the delta (AC 2, 9, 10).**
  - [x] End lines on `main` and HEAD for every committed scenario, saved to `13-11-signoff/state-{main,head}-<sha>.txt`. Re-pin each moved assert with its reason (`bench.rs:375` doc comment for the 256² file).
  - [x] The cage sweep (`tests/scenario.rs:3009`): re-read `ONE_LEVEL_ISLANDS`, `UNFINISHED` and the late pins by dump. A nap or a hold must not read as a cage: `STILL_BOUND` is 500 and the longest rest is 300.
  - [x] `RUNS=5 scripts/tick-bench.sh main HEAD`, saved to `13-11-signoff/tick-bench-main-<sha>.txt`, with the delta table in the Debug Log in 13.10's form. Use `bash -c` with `mapfile` for file lists (memory: `zsh-no-word-split`).
- [x] **Task 8: the mutation table (AC 12).** NEW `_bmad-output/implementation-artifacts/mutations/13-11.sh`, run saved to `13-11-signoff/`. At least one row each for: the ramp candidates; the x and y leash; the spawn home; the rest jitter; each share boundary of the choice; the `GATHER_RANGE` check; the patience end; the hold's end; the nap's end; rests never chaining; the job-holder reset; each validator arm; the save key; the bridge's `None` for a job holder; the tui `z`; the gui pose registration. Run `audit-mutations.py` before the first code commit: rows in older tables that anchor on `wander`'s step or the spawn stagger will need re-pointing (memory: `deleting-code-retires-rows-in-the-same-commit`).
- [x] **Task 9: the seat card (AC 13).** NEW `13-11-signoff/vehicle-card.md` in 13.10's skeleton: the run in the seat's form; what to watch in a fresh game with no orders at fast4x (wanderers taking ramps, the ring at the fire, nappers, the crew growing); one question on "not boring", one on each pose, one on the tui look; the sitting in Wolf's words.
- [x] **Task 10: the gate.** `RUST_TEST_THREADS=1 scripts/gate.sh`, once, at PR (memory: `gate-ooms-at-default-parallelism`).
- [x] **Task 11: the amendment, built for the seat (AC 14, 15).** `ab5330b7` (A1-A4), `1732dfd9` (stroll and linger), `ecf00aca` (skewed lengths); re-pins with reasons beside each, recorded in Amendment 1 above. Card runs 2-4 sat.
- [x] **Task 12: the amendment's mutation rows (AC 16).** Rows 27-36, a refusal test for the walk home past its patience (none existed: row 33 would have survived), and the stroll test bounded as it runs and asserting A3 directly (row 34 hung it: `while moves.len() < 400` had no tick cap, and a stroll waiting in the way never moves again). Run the 13-11 table and the re-pointed older rows; save to `13-11-signoff/`.
- [x] **Task 13: the delta and the gate on the kept code (AC 16).** End lines main vs HEAD, `RUNS=5 scripts/tick-bench.sh main HEAD`, then `RUST_TEST_THREADS=1 scripts/gate.sh`, each saved to `13-11-signoff/` at its sha.

### Review Findings

Round 1, 2026-12-11, `91a58410..7c821c86`. Four layers, all completed, none timed out, and each ran cargo 1.97.1:
- Blind Hunter (Sonnet): 6 findings.
- Edge Case Hunter (Sonnet): 4 findings.
- Acceptance Auditor (Opus): 15 findings.
- Feature Auditor (Opus): 4 findings, from live wire taps at crew 200.

Tags: severity, then the layer, then RAN or read. Three findings were dismissed: the `FIRE_CAP` snapshot count (benign), the nap pitch's pivot (a seat question, see D5) and the roster clip (#230).

**Wolf ruled D1-D5, 2026-12-12: "D1 1, D2 1, D3 1, D4 2, D5 1".**

- [x] [Review][Decision] **D1. A gatherer out of patience stands "by the fire" far from it** [`lib.rs:4089`; MED; blind + feature; RAN]
  - Live at crew 200: 37 of 61 stands were 5-34 cells out, some 9-12 levels off. Each faced a distant fire and held a `FIRE_CAP` slot.
  - **Ruled (1):** the walk to the fire gets the arrival's rule. He first plans round the dwarves in the way (`round_the_crowd`), and holds where he stands only with no way round. Becomes P11.
- [x] [Review][Decision] **D2. A push aside moves the home of a resting or walking dwarf, against A1** [`lib.rs:2573`, `:2967`; MED; blind; read]
  - **Ruled (1):** only a wandering dwarf's home moves when he is pushed; the push itself is unchanged. Becomes P12.
- [x] [Review][Decision] **D3. Five bench rows beyond the floor have no ruling (standing AC 10)** [`13-11-signoff/tick-bench-main-ef86c454.txt`; MED; auditor; RAN]
  - **Ruled (1):** all five accepted. The rows: `they-keep-coming` +7.6%, `two-hundred-on-256` +2.0% (5.13 ms against NFR12's 25), `deep-pit` +6.6%, `plan-compact-piles` +3.7%, `stuck-tunnel` +3.9%.
- [x] [Review][Decision] **D4. The A2 deviation was recorded as kept on silence** [story, Amendment 1; LOW; auditor; read]
  - **Ruled (2):** the embark crew also gets its own seeded home spots round the camp, as A2 was drafted. Becomes P13. Early-game fresh-world tests are expected to move: re-pin each with its reason.
- [x] [Review][Decision] **D5. AC 13 is still OPEN** [`13-11-signoff/vehicle-card.md`; MED; auditor + feature; read]
  - **Ruled (1):** one more seat sitting after the patches. It covers the fire-facing pose, the nap pose, the tui look (and whether the counts always show), and the gui frame rate beside 13.10's. AC 13 stays open until then.
  - **Sat 2026-12-19 (run 5, `6b676525`).** Wolf: "U1 yes U2 yes U3 did not check tui U4 too few I think". Both poses pass; the tui was not sat; the ring at the fire (D7) reads too few, open for his ruling, so AC 13 stays open. The perf stutter at crew 200 and large digs go to a follow-up story (#224, #225, #236, #245). Card § Sitting has his words and the frame table.
  - **Ruled 2026-12-19 (U4, three answers):** "1 and maybe dwarves could be a bit closer to fire also", then "yes" to (a) with 2 cells, then "yes" to option 1. So: 8 may walk to the fire and 8 more may stand by it, and a walker who arrives at a full ring wanders off; a stand lasts 600 ticks, was 300; the stand stays 3 cells out ("closer" DROPPED). Two cells out put standers on a pile laid round the camp, and with the 60 s stand its haulers jammed (105 pick-ups and let-gos where the pin is 0; a 609-tick retry against a bound of 100); each change alone passed, and keeping standers off pile cells moved the jam into a ring-shaped pile's hole (376 ticks). Probe over 12,000 ticks at crew 200, mean standers (max): run 5 2.75 (6); 8 + 8 at 2 cells 4.0 (8); with 16 walkers 6.2; 60 s at 2 cells 6.3; **60 s at 3 cells 6.6 (8)**, kept. Implementer claude-opus-5-5 direct. Code `7950f8a6`: rows 7, 10, 30, 31 and 55 re-pointed, 56 and 57 new, all KILLED (`mutate-run5-7950f8a6.txt`). Re-pins: the cap test counts walkers and standers apart and pins the 600; the 200-gatherer test holds 8 and turns 192 away (moving again by 645, was 913); the cage sweep's `UNFINISHED_LATE` grows from 2 runs to 5, all #218's shape (cause not traced; a crew of five stands by the fire, beside its channel, twice as long). U4 is re-sat on card run 6.
  - **Checks at `7950f8a6`.** End lines (`state-head-7950f8a6.txt`, against `state-head-a5143b8e.txt`): every scenario's work outcome holds except `plan-compact-piles` `stored` 48 -> 46 (the order of work moved); `gather` (walkers and standers) reads 15 at crew 200, was 8; `stillest` rises with the longer stand, to 924 at most (`plan-spread-piles`), under `IDLE_STILL_BOUND` 1,000 by 8%. Bench (`tick-bench-main-7950f8a6.txt`, RUNS=5): beyond the floor only the four rows D3 and D6 already accepted, within half a point of their last readings (`idle-two-hundred` +138.3%, `big-pile` +9.7%, `they-keep-coming` +9.0%, `two-hundred-on-256` +3.8%). Full gate GREEN at `7950f8a6` (2,383 s, `gate-full-7950f8a6.txt`).
- [x] [Review][Patch] **P1. A gatherer reads `state: idle` while walking (Q4)** [`lib.rs:4048`, `:4280-4284`, `:4201-4213`; MED; blind + auditor + feature; RAN] — landed `64c32579`
  - 5,188 of 7,237 `ToFire` dwarf-ticks read `idle`, in blocked waits of up to 100 ticks.
  - 58 of 61 walks also read `idle` on the choice tick.
  - Each such tick shows "by the fire", counts in `fire N` and turns the dwarf to face the fire mid-walk.
- [x] [Review][Patch] **P2. A dwarf who turns miserable mid-walk to the fire keeps the walk's `Path`, and its end makes the fire's side his home** [`lib.rs:4020`, `:4046`; LOW, in `wander`; blind; read] — landed `64c32579`
- [x] [Review][Patch] **P3. AC 7: no test refuses a save missing `idle`, and Task 8's "save key" row is missing** [`crates/sim-core/tests/save_load.rs`, `mutations/13-11.sh`; LOW, AC unmet; auditor; read] — landed `ef948577`
- [x] [Review][Patch] **P4. AC 7: no test that the same seed and commands give the same `idle` on every tick** [`crates/sim-core/tests/scenario.rs`; LOW, AC unmet; auditor; RAN] — landed `ef948577`
  - The behaviour holds, by a probe at crew 200 over 3,000 ticks; nothing pins it.
- [x] [Review][Patch] **P5. AC 7: the mid-activity save test can save with no dwarf at the fire** [`save_load.rs:1577`; LOW; auditor; RAN] — landed `ef948577`
  - At t890 the crew was `[Wander, Wander, ToFire, Stroll, Nap]`.
  - Build the three states by editing a sim-written save, as Task 2 asks.
- [x] [Review][Patch] **P6. Bounds named from readings that no longer hold (AC 4, 6, 9)** [`scenario.rs:7542`, `:7612`, `bench.rs:373`; LOW; auditor; RAN] — landed `5cef9094`
  - `IDLE_STILL_BOUND`: comment reads 635, now 899 (11% margin).
  - `CROWD_FREE_BOUND`: comment reads 506, now 716 (12% margin).
  - The 256² doc comment carries the `3d385251` figures.
- [x] [Review][Patch] **P7. AC 11: the gui fire-facing turn's "go" is untested** [`crates/gui/tests/headless.rs`; LOW; auditor; read] — landed `cb9ab48c`
- [x] [Review][Patch] **P8. The tui status counts clip mid-number at 80 columns** [`crates/tui/src/view.rs:550-558`; LOW, latent wrong value; edge + feature; RAN] — landed `44189a69`
  - `nap 12` can read `nap 1`.
  - The fresh game at 80 columns ends `fire 7  n`.
  - Append a count only if it fits whole.
- [x] [Review][Patch] **P9. Re-run the older re-pointed rows on the amendment's code** [`mutations/13-8.sh` #11, `13-10.sh` #52, `3-2` job-holder skip, `5-1` spawn home, `12-2` ×2; LOW, verification; auditor; read] — landed `217eac4b, a5143b8e`
  - They were last run at `0fa7e7d7`, before `wander` was rewritten.
  - 13-8 #11 anchors in the changed patience branch (memory `backstop-makes-old-rows-inert`).
- [x] [Review][Patch] **P10. Dev Agent Record stale, and AC 9's reason for the 256² drop** [story file; LOW; auditor; RAN] — landed `2c7ae9da, 5cef9094`
  - Stale: the Completion Notes cite the removed `WANDER_PAUSE_TICKS` and "home is the spawn cell"; the File List omits six amendment signoff files.
  - AC 9: every work figure falls on `two-hundred-on-256` (cells 2194 to 2106, −4%; stored 60 to 54). "Work landing in another order" understates this.
- [x] [Review][Patch] **P11 (D1). A blocked walk to the fire plans round the crowd before he holds where he stands** [`lib.rs:4089`] — landed `64c32579`
- [x] [Review][Patch] **P12 (D2). `step_aside` and `resolve_blocked_step` move a dwarf's home only while he wanders** [`lib.rs:2573`, `:2967`] — landed `f7879b01`
- [x] [Review][Patch] **P13 (D4). The embark crew gets seeded home spots round the camp, as arrivals do** [`lib.rs` `spawn_dwarves`, `home_spot`] — landed `9f9e59db`
- [x] [Review][Defer] **W1. simd's load validator accepts an arriving or miserable dwarf in a rest state** [`crates/simd/src/main.rs:1129-1174`; edge; read] — deferred, LOW tail. One tick of `nap`/`gather` on the wire after Load; the sim resets it on tick 1.
- [x] [Review][Defer] **W2. The gui idle stderr line is silent for a dwarf already napping or gathering when first seen** [`crates/gui/src/ingest.rs` `idle_change_lines`; edge; read] — deferred, LOW tail. Same as the misery line.
- [x] [Review][Defer] **W3. Two AC proxies** [`crates/simd/tests/bench.rs`, `crates/sim-core/tests/scenario.rs`; auditor; read] — deferred, LOW tail. AC 11's `moved=0` world is a crew held in `Nap{u64::MAX}`, not boxed in. AC 3's meal half compares Nap with Wander only.
- [x] [Review][Defer] **W4. A doc comment for `reach_from` sits above `home_spot`** [`crates/sim-core/src/lib.rs:5640`; feature; read] — deferred, LOW tail.

Round 2, 2026-12-14, `8e112b73..9d4b3acf` (the round-1 patch pass). Four layers, all completed, none timed out, and each ran cargo 1.97.1:
- Blind Hunter (Sonnet, `sim-core/src`): 6 findings.
- Edge Case Hunter (Sonnet, the shells and tests): 5 findings.
- Acceptance Auditor (Opus): 9 findings, and the closure table the patch pass did not write. It re-ran rows 38, 42, 45 and 46 by hand; each failed on the assertion it claims.
- Feature Auditor (Opus): 3 findings, from live wire taps at crew 200 and in the default fresh game.
- Cost: $17.17 over 245 turns (subagents 77% of the tokens). Afterwards `reap-build-caches.sh --tmp-only --force` cleared 15 `/tmp` directories (16.4 GB) and freed 11.2 GB.

**Delta against round 1.** No HIGH: 0 HIGH, 6 MED, 10 LOW. Two of these are rework: AC 14's text after D4/P13, and P10's AC 9 reason. Round 1's live defects are closed on the wire:
- P1: 0 of 57,482 walks to the fire read `idle` (round 1: 5,188 of 7,237). The choice tick reads `idle` 0 of 108 times (round 1: 58 of 61).
- D1/P11: 2 of 102 finished stands are off the ring (round 1: 37 of 61). Both are dwarves boxed in by the packed embark crew, which D1 allowed.
- Stopping rule: every new finding is below HIGH, so the static audit ends here. The next spend is the D5 seat.

Four dismissed:
- `reach_from`'s detached doc comment, already W4.
- The pinned counts in `a_dwarf_walking_to_the_fire_never_reads_idle`: the run is deterministic and the asserts still bite.
- The sampling order in `wander_directions_are_not_constant`: its asserts still bite.
- P7's "held" half passes on old code too: row 53 kills the "go" half, and the held half is a guard.

- [x] [Review][Decision] **D6. Bench rows after the patch pass need a ruling (standing AC 10)** [`13-11-signoff/tick-bench-main-2c7ae9da.txt`; MED; blind + feature + auditor; RAN]
  - `idle-two-hundred`'s +141% is now traced. Three layers turned P13 off, each in its own build, and read 0.094-0.100 ms. That matches `ef86c454`'s 0.092, so P11 adds nothing measurable.
  - It is P13's embark walk-out, a start-up cost. `wander` spends 102 ms in ticks 0-500 and 31 ms in ticks 500-1,000, then about 0.03 ms a tick. In the walk-out there are 200 walks home, 506 re-plans round the crowd and 190 fallback searches.
  - p99 went from 0.22 to about 1.0 ms, and the worst tick is about 4-5 ms. That is still inside Q7's 2 ms line for the mean, and NFR12 holds (`two-hundred-on-256` 5.35 ms against 25).
  - `big-pile` is +10.6% beyond floor (+9.6% re-benched). It is new, it has no ruling, and it was not attributed (53% spread at HEAD).
  - D3's `they-keep-coming` grew from +7.6% to +8.6%, and `two-hundred-on-256` from +2.0% to +3.3%. The `2c7ae9da` bench ran at load average 19.
- [x] [Review][Decision] **D7. The fire ring is thin: about 2-3 dwarves stand at the fire while 7-8 of the 8 slots are held** [`lib.rs:3999-4002` (`FIRE_CAP` counts walkers), `home_spot`; MED; feature; RAN]
  - A gather run lasts a median of about 780 ticks. Only 300 of those are the stand, so about 65% of the slots are held by dwarves still walking out from homes 10-40 cells away.
  - Mean standers: 2.57 (max 6) at crew 200 over 12k ticks, and 1.88 (max 6) in the default fresh game. The tui `fire N` reads 2-3.
  - This works as ruled (A4 plus P13), but the "crowd at the fire" may read as a few dwarves.

**Wolf ruled D6-D7, 2026-12-14: "1 and 1".**
- D6 (1): re-bench `big-pile` on a quiet box, then accept every row and record P13's walk-out as the cause. This becomes R6.
- D7 (1): carry the thin ring to the D5 seat card as an explicit item for Wolf to judge by eye. This folds into R3.

- [x] [Review][Patch] **R1. AC 14 and Amendment 1 still say the embark crew keeps its spawn homes; D4/P13 overturned that** [story AC 14 (line ~154), Amendment 1's A2 deviation and run-4 notes; MED, rework; auditor; read] — landed `f3551117`
- [x] [Review][Patch] **R2. Write the per-item closure table round 1's patch pass owed, and name a row for P11's hold side** [story Review Findings, `mutations/13-11.sh`; MED; auditor; RAN] — landed `fb4ce540`; row 55 KILLED
  - The table is below, built by the Acceptance Auditor.
  - P11's hold side is covered by its test. A `_ => {}` sabotage fails "still walking to the fire at 1000", but no row names it.
- [x] [Review][Patch] **R3. The D5 seat card is not ready: no run for D5's items, and the "What changed" text predates the amendment** [`13-11-signoff/vehicle-card.md:9-14`; MED; auditor; read] — landed `ed73e7b0`
  - Add run 5 for D5's items:
    - the fire-facing pose
    - the nap pose
    - the tui look, and whether the counts always show
    - the gui fps beside 13.10's
    - D7, if ruled to the seat
  - Correct the stale lines: "within 5 cells of the cell he spawned on", "0 to 2 s", and "then stands where he got to".
- [x] [Review][Patch] **R6 (D6). Re-bench on a quiet box, then record every row as accepted, with P13's walk-out as the cause** [`13-11-signoff/`, story patch-pass record; MED; blind + feature + auditor; RAN] — landed in this record; `big-pile` +10.3%, accepted
- [x] [Review][Patch] **R4. File the channel-over-a-dug-cell defect as an issue, after a probe on `main`** [story line ~499; `bench.rs` `a_dig_the_sim_drops_without_work_is_not_counted_as_done`; LOW, latent silent failure; auditor; read] — landed: #248, pre-existing on `main`
  - Found by running in the patch pass and recorded "found, not fixed (pre-existing)" with no issue. A channel over a cell already dug out never finishes: the mark stays and nobody claims it.
  - The live-bug rule wants `bug` + `route:story`, with the reproduction in the issue.
- [x] [Review][Patch] **R5. The story record is behind the patch pass: AC 5 and the File List** [story AC 5, File List; LOW, in the record being edited; auditor; read] — landed `f3551117`
  - AC 5's window is 2,000 ticks since P13 (`LOCKSTEP_TICKS`, `scenario.rs:7586`), but the AC still says 1,000.
  - The File List omits `mutations/13-4.sh` (row 4 re-pointed for P12) and the metrics files.
- [x] [Review][Defer] **W5. AC 9's reason is still "untraced"** [story patch-pass record; LOW, rework of P10; auditor; read] — deferred, LOW tail. `stored` 52 against `main`'s 60; the 256² floors hold, and the record says so honestly.
- [x] [Review][Defer] **W6. Round-1 closure gaps with no named row** [`lib.rs:4067`; LOW; auditor; read] — deferred, LOW tail.
  - P1's item-on-route give-up line has no row.
  - P12's push of a `ToFire`, `ToHome` or `Stroll` dwarf is not fixtured.
- [x] [Review][Defer] **W7. After P2's drop, `gathering` is stale for the rest of the tick** [`lib.rs:4029-4037`; LOW; blind; read] — deferred, LOW tail. It over-counts by one, which is conservative, and it corrects itself next tick.
- [x] [Review][Defer] **W8. P2's path drop also covers `ToHome` and `Stroll`, but its comment and test name only the fire** [`lib.rs:4020-4037`; LOW; blind; read] — deferred, LOW tail.
- [x] [Review][Defer] **W9. A walking-in arrival or an exit-path walker reads `idle` on wait ticks** [`lib.rs:4055-4057`; LOW, pre-existing; blind; read] — deferred. P1's flicker, still open for walks other than to the fire.
- [x] [Review][Defer] **W10. `reach_from` is an unbudgeted BFS that now runs in every `World::generate`** [`lib.rs:5629`, `:5716`; LOW; blind; read] — deferred, LOW tail. It runs once per world, and `arrive` already ran the same BFS.
- [x] [Review][Defer] **W11. P8 is tested at one boundary only, and `hungry` can now show without `miserable`** [`crates/tui/src/view.rs:587-594`; LOW; edge; read] — deferred, LOW tail. A refusal wider than `w` breaks safely. `chars().count()` stands in for display width.
- [x] [Review][Defer] **W12. `spawn_with_the_crew_held` drops paths but not jobs** [`crates/gui/tests/pixel_guard.rs:246-259`; LOW; edge; read] — deferred, LOW tail. The guard scenarios have no job at tick 3, and the full gate is green at `7833c713`.
- [x] [Review][Defer] **W13. A fire stander pushed aside finishes his stand where the push leaves him, and reads `idle` while moved** [`lib.rs:4057`, `:4184`; LOW; feature; RAN] — deferred. This is the existing "pushed onto an exit path" NOTE, and it is cosmetic.

**Closure table, round-1 patch pass** (rebuilt in round 2 by the Acceptance Auditor; R2 owes it in the patch pass's own words):

| Item | Side fixed for | Side tested | Named fixture / sabotage | Closed? |
|---|---|---|---|---|
| P1 | walker reads `walk` (wait, choice tick, re-plan) | both: `ToFire` reads Walk, hold reads Idle | rows 40, 41, 42 (42 re-run) | Yes. Item-on-route line has no row (W6) |
| P2 | misery drops the idle walk's path | `ToFire` drops it; the Wander exit path is kept | rows 43, 44 | Yes. `ToHome`/`Stroll` covered only by the shared condition (W8) |
| P3 | a save missing `idle` is refused | the full save decodes (positive control) | row 48 | Yes, at sim decode |
| P4 | per-tick idle determinism | two worlds compared | row 49 | Yes |
| P5 | three states from an edited sim save | load equals never-saved | rows 50-52 | Yes |
| P6 | bound comments | n/a (documentation) | none | Yes |
| P7 | the fire-facing turn "goes" | go side | row 53 | Yes |
| P8 | a count shown whole or not at all | both widths | row 54; 13-10 row 48 re-pointed | Yes |
| P9 | re-run old rows | 13 of 16, then 3 survivors killed at `a5143b8e` | `mutate-rerun-2c7ae9da`, `mutate-survivors-a5143b8e` | Yes |
| P10 | stale record | n/a | none | Partly (W5, R5) |
| P11 (D1) | plans round the crowd | round side and hold side | row 45 (re-run); hold side by sabotage only | Yes; the hold side gets a row (R2) |
| P12 (D2) | only a wanderer's home moves | Nap, AtFire, Wander at all three sites | rows 37-39 (38 re-run); 13-4 row 4 | Yes (W6) |
| P13 (D4) | embark home spots | a ring exists / no ring (fallback) | rows 46 (re-run), 47; 3-2 and 5-1 re-pointed | Code yes; spec no (R1) |

## Amendment 1 (2026-12-07, from the seat): spread the idle crew -- KEPT (run 4, 2026-12-09)

**What the seat found.** Run 1 (`a19d5071`): "it's a big mass of dwarves together so hard to say who is doing and what and when"; "200 dwarves next to fireplace is too much"; and "now it has looked overall the same for a two or more stories and hard to see what happens unless digging or cutting trees". Wolf ruled (2026-12-07) that the fix goes into 13.11 as an amendment, and named the four changes below as "most likely all of them but need to think more". **Nothing is coded until Wolf rules A1-A5.**

**Why it is a mass, read from the code at `a19d5071`:**

- Every arrival walks to "a free cell near the camp" (`Arriving::to`, 13.8), and the walk's end becomes his home. So about 195 of 200 dwarves have their home within a few cells of the camp. This predates 13.11; on `main` nobody moved, so it never showed.
- Wandering stays within `WANDER_RADIUS` = 3 cells of home (`lib.rs:40`, used at `:4184`). The same constant also sizes an arrival's goal box (`goal_box`, `near_arrival_target`).
- **A 13.11 defect:** any idle walk that ends sets `wander.home = *pos` (`lib.rs:4054`), the walk to the fire included. After one stand by the fire, his home is the fire for good. This contradicts Q3's ruling (home = his own spawn cell).
- The fire has no cap. A gatherer walks over however many stand there, waits up to `ARRIVAL_PATIENCE_TICKS` for a gap, then stands where he got to. The 256² idle test measured 36 by the fire at once.
- Kept as is: a dwarf whose job ends calls the cell he finished on home (`lib.rs:2509`). This already spreads workers about.

**Proposed, for Wolf to rule (first numbers; timing and numbers are tuned later, as Q2 ruled):**

- **A1. Keep home after the fire** (recommended: yes). A walk to the fire no longer moves a dwarf's home; after his stand he walks back to his own spot.
- **A2. Scatter the homes** (recommended: yes). Every dwarf, the first crew and each arrival, gets his own seeded home spot round the camp, about 10-40 cells out on standable ground reachable from the camp. An arrival walks in to his own spot. Cost: arrivals walk farther, and every committed scenario's end line moves again (re-pinned with reasons, as in Tasks 1-8).
- **A3. Wider wander** (recommended: yes). The wander leash goes from 3 to about 8 cells. It is split from the arrival goal box's constant, which stays 3.
- **A4. Cap the fire** (recommended: yes). At most about 8 dwarves (one ring) stand by the fire, counting those walking there. When it is full, a dwarf who would have gathered wanders instead.
- **A5. Gather range.** With homes 10-40 cells out, `GATHER_RANGE` 48 still takes in every dwarf. Keep it, or shrink it so only those living near go (recommended: keep, the cap does the work).

Once ruled: new ACs and tasks here, the implementer asked, code + tests + mutation rows, the full gate, then a re-sit of the card (fresh game, no orders) with the same four questions.

**Wolf, 2026-12-07: "ok well let's try those and then decide".** Built as a trial for the seat in `ab5330b7` (implementer claude-opus-5-5, as ruled at Task 0). A1-A4 as drafted, A5 kept (48), with these choices:

- **A2, one deviation for Wolf to rule:** only arrivals get a home spot. The embark crew keeps its spawn homes by the fire, the starting party. Scattering them too made them start every game walking up to 40 cells away; then a hauler was far off when the first job appeared, and every fresh-world test built on the five-dwarf crew moved (four failed on timing alone). *(Overturned in review round 1: Wolf ruled D4 (2), the embark crew gets seeded home spots too, as A2 was drafted; landed as P13 in `9f9e59db`, the moved fresh-world tests re-pinned with reasons.)*
- **A1:** only a plain wanderer's path moves his home; a walk to the fire, a stand, a nap or a walk home never does. Beyond his leash a dwarf walks home (new `Idle::ToHome { waited }`, saved, `None` on the wire, refused by simd past the patience). A walk home blocked past the patience keeps the home and plans again round the dwarves standing in the way. (A first cut gave the home up there; the arrivals test caught a dwarf then living 3 cells from the camp.)
- **A3:** `WANDER_LEASH` 8 for the wander step and the walk-home trigger; `WANDER_RADIUS` stays 3 for the walk-in and fire goal boxes.
- **A4:** `FIRE_CAP` 8 counts dwarves walking to or standing by the fire (one count over every campfire; there is one).

Measured (release, `simd --bench`): `idle-two-hundred` ends `moved=200 stillest=422 gather=8 nap=24` (was `stillest=635 gather=36 nap=17`); `they-keep-coming` ends `crew=200 arriving=0 moved=200 stillest=512 gather=8 nap=23`.

New tests: `arrivals_walk_in_to_homes_scattered_round_the_camp`, `the_fire_never_draws_more_than_eight`, `a_gatherer_keeps_his_home_and_walks_back_to_it`. Re-pinned with reasons beside them: four lib unit tests (homed where they stand, or a bystander held in a nap: fixture dwarves had stood still only because their home was far off), the camp bound (6 to 11), the cage sweep (`UNFINISHED` [(11,6,3)], slow, finished t4,146; `UNFINISHED_LATE` empty), and the carried-stone test (a refused hauler delivery left out by name, its NOTE's #238 case, probed at delay 15 t1510). Four 13-11 mutation rows re-pointed (audit clean).

**Run 2 (`b554e0cc`), Wolf:** "ok better.. but maybe one of the issues is that all dwarves are kind of in sync... they walk maybe 4s stop and continue and stop again .. so it doesn't look natural". Asked whether that means one rhythm for all or a rhythm shared by everyone, Wolf: "Same rhythm, each his own". A probe of the trial (fresh game, arrivals and hunger, t12,000-12,800, crew 148) found no global freeze: 1-16 dwarves moved on every tick, mean 7.5. What he saw is the tempo: every wanderer took one cell, stood 10-30 ticks, took one more, the same for all.

**The stroll, built in `1732dfd9` for the seat (A6, trial):** a wanderer strolls 2-6 cells in one go at the walking pace (`STROLL_STEPS`, a path, new `Idle::Stroll { until }`, saved, `None` on the wire), then lingers a seeded 20-250 ticks (`LINGER_TICKS`, 2-25 s at Normal; per dwarf and per stroll, from `idle_choice`). It replaces the 0-19 tick seeded pause (`WANDER_PAUSE_TICKS`, removed). A stroll never steps back onto its start or a cell it holds. A stroll whose next cell is taken just ends and he looks again at the step pace: it never waits in anyone's way. Two follow-ons the tests found:

- A job claimed mid-linger walked to its work at the linger's pace (the job walk shares the cooldown). The job walk now caps the cooldown at the step pace.
- An arrival blocked past the patience by a lingerer settled where he stood, short of his spot (`every_arrival_ends_its_walk_near_its_destination`). Now he first plans round the dwarves in the way (`round_the_crowd`, the walk home's rule) and settles short only with no way round.

Measured (release, `simd --bench`, 1 run): `idle-two-hundred` ends `moved=200 stillest=651 gather=8 nap=22` (mean 0.0911 ms); `they-keep-coming` ends `crew=200 arriving=0 moved=200 stillest=561 gather=7 nap=27` (mean 0.1090 ms). Stillest is up from 422/512: a linger then a nap or a stand is a dwarf still by design.

New test `a_wanderer_strolls_a_few_cells_then_lingers_a_varied_while` (replaces `a_wander_step_rests_ten_ticks_plus_its_seeded_pause`; the oracle is the ranges written out, not `linger`). Re-pinned, reasons beside each: the dead-end miner's woodcutters held in a nap; the two-hundred test counts `Stroll` steps as wandering; the distant-job window 200 to 1,000 ticks; the gather-range window 3,000 to 6,000; the busy crew's left mark (68,65,9) to (68,63,9), the same #187 loop (probed: retried to t16,000) and its move floor 600 to 300 (measured 498); the cage sweep's still bound 500 to 1,000 (worst 658) and `UNFINISHED` [(0,4,1),(12,6,10)] (both finish by t5,280, `UNFINISHED_LATE` stays empty); a simd fixture that handed a mid-stroll hauler a job now gives him a wander spell. Mutation rows re-pointed: 13-11 rows 1 and 5 (5 now "every linger is one length"), new 5b "a stroll is one cell", 2.2's three wander rows, #74's "wander forgets the rule" (audit clean, 1,181 rows; **none re-run yet**; 2.2's "constant candidate zero" may now survive, since a stroll never steps back).

**Run 3 (`94e06fe6`), Wolf:** "Well now they have their own tempo except walking and stopping takes always as long time for all dwarves so length for walking and waiting could be random and especially for walking sometimes much longer". A probe of the trial (fresh game, arrivals, t6,000-12,000, crew 148) found both draws working as written: strolls spread evenly over 2-6 cells (about 450-550 of each), lingers evenly over 30-260 ticks, 2% of strolls cut by a taken cell. An even draw over a narrow range is what read as "always as long".

**Skewed walks and lingers, built for the seat (run 4, trial):** both lengths are drawn `skewed`, the square of an even draw in integer maths, so most land near the short end and some far out. `STROLL_STEPS` 2-6 to 2-25 cells; `LINGER_TICKS` 20-250 to 10-400 ticks (1-40 s at Normal), the mean held at about 14 s so the crowd is no stiller on average. Cubed was tried first and put 35% of a crowd's strolls on the 2-cell floor. Probed the same way (crew 148): strolls 19% of 2 cells, a long tail out to the 24s; stops spread over the whole range; 10% of strolls now cut by a taken cell (a longer walk meets more dwarves).

Re-pinned, reasons beside each: the stroll test (ranges 1-25 cells and 20-410 ticks, plus a 2-cell and a 15+ stroll, a linger under 2 s and one over 29 s, over 400 moves); the busy crew's left mark (68,63,9) to none (all 25 clear, as on `main`); the cage sweep's islands none to (6,4,2), (11,4,4) (each a stone on three sides and a dwarf resting on the way out, a cage that opens), `UNFINISHED` to four (two slow, finished t4,003 and t7,474) and `UNFINISHED_LATE` none to (0,6,1) (#187's loop) and (6,4,1) (#182 mode ii). Rows 5 and 5b re-pointed, 5c and 5d new; NOT run.

**Run 4 (`0519b28a`), Wolf:** "T1 yes T2 yes now..we can tweak it later on T3 yes ... now it feels more natural already so I am happy atm". **Kept**, A1-A4 and the stroll with skewed lengths; the lengths are tuned later (Q2's ruling stands). The A2 deviation (the embark crew keeps its homes by the fire) went through runs 2-4 with no word against it: it stays, recorded as kept at the seat, not as a separate ruling. *(Overturned in review round 1: D4 ruled that silence is not a ruling, and P13 gave the embark crew home spots too. Run 5 on the seat card is the first sitting on that code.)* ACs 14-16 and Tasks 11-13 below are the amendment's.

**Amendment 1 kept at run 4 (2026-12-09).** Tasks 12-13 done; full gate GREEN at `86651cb7`. Owed: review.

## Verification

Only the baseline can run at creation, and it was run (Found A, B, C). The control and the RED of the baseline instrument are both in Found A: the same tap reads 5 of 5 at crew 5 and 0 of 200 at crew 200. Each line below states what the dev must produce.

```bash
# Baseline, run at creation (release, 91a58410), on a file equal to Task 6's idle file:
target/release/simd --bench scenarios/idle-two-hundred.json --runs 1 | rg ' end | run '
#   got on main: mean=0.0546 p99=0.1276 ... crew=200 ... (and 0 of 200 moved, by wire tap)
#   expect HEAD: ... moved=200 stillest<=IDLE_STILL_BOUND gather>=1 nap>=1
#   RED: stop counting moves -> moved=0 and the bench.rs instrument test fails; restore by edit

# AC 1-7: sim
cargo test -p sim-core
#   RED first (AC 2): the one-level-island test fails on main's wander

# AC 9: end lines, main vs HEAD (release, every committed scenario)
bash -c 'mapfile -t files < <(git ls-files "scenarios/*.json"); for f in "${files[@]}"; do target/release/simd --bench "$f" --runs 1 | rg " end "; done'
#   expect: each moved line re-pinned with its reason; two-hundred-on-256 still does real work

# AC 10: bench delta
RUNS=5 scripts/tick-bench.sh main HEAD 2>&1 | tee _bmad-output/implementation-artifacts/13-11-signoff/tick-bench-main-$(git rev-parse --short=8 HEAD).txt

# AC 8, 11: tui (the `z` survives NO_COLOR; read the level from the test's dwarf, never assume)
cargo test -p tui napping
#   RED: a napping dwarf drawn as any other -> the test fails

# AC 8, 11: gui poses (headless, devpod lavapipe)
cargo test -p gui --test headless idle
#   RED: pose_idle_dwarf left unregistered -> the test fails

# AC 12
env -u NO_COLOR RUST_TEST_THREADS=1 scripts/mutate.sh _bmad-output/implementation-artifacts/mutations/13-11.sh
python3 scripts/audit-mutations.py

# gate (once, at PR)
RUST_TEST_THREADS=1 scripts/gate.sh
```

The seat run lives on the vehicle card (Task 9), in the seat's form: WSL `simd 7451`, then PowerShell `.\scripts\launch-gui.ps1 -GuiArgs @('--subdiv','4','--perf-log','D:\Workspace\frostvein\.bin\13-11-seat.csv')`.

## Dev Notes

### Scope guardrails (do NOT)
- No following an animal and no other "stupid things" (13.19, 13.21). No sleep need (13.14): a nap is cosmetic and never makes a dwarf tired or rested.
- No fire state: no fuel, no lit or out, no placed fires (13.12, 13.15).
- No behaviour framework, state machine crate, trait or event bus: one `Idle` enum and one `wander` system.
- No art round and no new clip. Both poses are plain transforms (memory: `art-gates-visual-judgement`).
- No change to `claim_jobs`, squeeze or step-aside rules. An idle dwarf is still pushed out of a worker's way exactly as today.
- No TUI input (NFR10). No crew-list work (#230).
- No fix for #232 (arrivals giving up their walk-in) or #237.

### What already exists (build on it)
- **The arrival walk-in** (`lib.rs:3980-4011`) is the template for the gather walk: a goal box round a cell, one search, a `Path`, patience on an occupied tile (`:3939-3950`).
- **The path-follower branch** (`:3930-3976`) already walks an idle dwarf along a `Path` at the step pace and sets `home` at the end.
- **`start_hunger`** (`:769`) is the template for a seeded choice that shifts no RNG draw.
- **`slump_miserable_dwarf`** (`project.rs:2869`) and the dig-facing yaw (`:2937`) are the gui templates. **`need_text`** (`client-core :90`) is the template for the shared word.
- **13.10's `Hunger`** is the template for a required per-dwarf component end to end: spawn, save, reader, bridge join, validator.

### Key decisions & traps
- **An exit path is not a gather walk.** `resolve_blocked_step` gives any idle dwarf a `Path` (Found F). Only `ToFire` counts patience and ends in `AtFire`; a napper or a holder pushed aside walks its exit path and carries on resting at the new tile.
- **The candidate order is an outcome.** The step is `candidates[rng.random_range(0..n)]`, so the order `astar_neighbours` returns decides the tile. Do not sort or dedupe it differently between runs.
- **`idle_choice` takes the tick**, so one function gives the choice and the rest jitter. Feed the two uses different ticks or salts, or the rest length and the choice are the same number.
- **The wire flag is computed in the bridge from sim state.** No client reads a tick or a threshold (ADR 4).
- **A hungry dwarf that is not miserable has an idle life** when no food is in reach. A miserable one does not.
- **Pixel guards will move.** The rest jitter and the spawn home change where the crew stands at tick 120, in the fresh game and in every `--static-world` capture. Attribute each moved guard to that before re-baselining (13.9 Task 12's method).
- **The gui capture guard at `capture.rs:505` and `:596`** has been failing on a fresh crew 200 (#227). It should pass now; say so in the record if it does.
- **Naps under `STILL_BOUND`.** The cage sweep calls 500 still ticks frozen. Rests never chain (Q2), so the longest rest on one tile is 300.
- **Build probes in a scratch worktree**, never the shared tree, and `cd` into it to build (memories: `probe-sabotage-leaks-into-wolfs-build`, `cargo-target-dir-builds-cwd-sources`).

### Previous story intelligence
- 13.10: a new `Entity` field means every struct literal (Found H), and the wire names need their own literal: `None` fields in old literals pin nothing (13.10 review, item 6).
- 13.10 review: a validator arm is proven with a save the sim wrote in that state, through simd's live Load.
- 13.10 seat: Wolf read fast, reckless movement by jobless dwarves as wrong. Keep the idle pace calm: the rest jitter only ever lengthens a rest.

### Project Structure Notes
- UPDATE:
  - sim-core: `crates/sim-core/src/lib.rs`, `src/save.rs`, `tests/scenario.rs`, `tests/save_load.rs`
  - protocol: `crates/protocol/src/lib.rs`
  - simd: `crates/simd/src/bridge.rs`, `src/main.rs`, `src/scenario.rs`, `tests/bench.rs`, `tests/serve.rs`
  - client-core: `crates/client-core/src/lib.rs`
  - tui: `crates/tui/src/view.rs`, `src/palette.rs`, `tests/client.rs`
  - gui: `crates/gui/src/project.rs`, `src/ingest.rs`, `src/appearance.rs`, `tests/headless.rs`, plus the `Entity` literals in `src/capture.rs` and `tests/capture.rs`
  - data: `scenarios/saves/*.save` (data patch)
- NEW:
  - `scenarios/idle-two-hundred.json`
  - `_bmad-output/implementation-artifacts/mutations/13-11.sh`
  - `_bmad-output/implementation-artifacts/13-11-signoff/` (vehicle card, state lines, tick-bench, mutate runs)
- No new crate, no new dependency, no new crate edge.

### References
- Story 13.11 and M4 standing ACs: `_bmad-output/planning-artifacts/epics.md:3242-3266`, `:2950-2964`.
- FR49, FR66, NFR9, NFR10, NFR12, NFR13: `epics.md:130`, `:163`, `:215`, `:216`, `:218`, `:219`.
- Issues: #186 (one-level wander, with the probe result), #227 (frozen idle crew, with the crew table), #230 (crew list), #232 (arrivals give up), #224 (gui fps).
- 13.10 (need component pattern, slump, review lessons): `13-10-hungry-and-miserable.md`. 13.8 (arrival walk-in): `13-8-they-keep-coming.md`.

## Dev Agent Record

### Agent Model Used

claude-opus-5-5 (Claude Code, direct, in the session that created the story), as Wolf ruled at Task 0.

### Debug Log References

- **Commits:** `a0b9004f` sim, save, validator, wire; `89fb8720` clients; `3d385251` bench end line and the idle file; `0fa7e7d7` three pinning tests, the mutation table and the signoff; `873e632f` the leash test held for 2,000 ticks (mutation row 3); `17350e28` and `f662a51b` three pixel guards re-pinned after the full gate.
- **#227 and #186, red first.** The one-level-island test (`an_idle_dwarf_on_a_one_level_island_leaves_it_by_the_ramp`) failed on the old step at 500 ticks. Measured on HEAD: `idle-two-hundred` ends `moved=200 stillest=635 gather=36 nap=17` (on `main`, 0 of 200 moved).
- **Measured bounds.** `IDLE_STILL_BOUND` 1,000 against a measured 635 (a walk, a hold and a nap back to back). `CROWD_SETTLE_BOUND` 200 against 110 ticks for all 200 to hold, `CROWD_FREE_BOUND` 800 against 506 for all to move again; none gave up for want of a route.
- **Re-pins, each with its reason beside it in the test:**
  - `idle_dwarves_stay_standable_and_inside_the_camp`: bound 6, no level check (ramps), and every dwarf must move.
  - `a_busy_crew_never_shares_a_tile_and_still_works`: one channel mark (68,65,9) is left, by #187 (wall-in refusals, read by probe: the miner seals himself). `main` cleared all 25 at t1,250.
  - `a_fallen_stone_never_lands_on_a_dwarf`: dwarf 0 held with `cooldown = 1` (#186 let him step off the drop cell).
  - `a_miserable_dwarf_eats_a_marked_bush_and_spends_its_mark`: the eater held in a nap; "nearest" read by walking (`walk_steps`). Two bushes tie at 4 steps; which one he takes is the sim's.
  - Cage sweep: `ONE_LEVEL_ISLANDS` is empty (all three #186 cages gone). `UNFINISHED` is now `[(6,6,3), (11,6,7), (13,6,1)]`: the first two are slow (finished t4,313 and t4,500), (13,6,1) is stuck. `UNFINISHED_LATE` is `[(13,6,1)]`: stone 57 lies on the mark, so the channel has no work position (#218's shape).
  - `wander_rest_is_ten_ticks` became `a_wander_step_rests_ten_ticks_plus_its_seeded_pause`; `dwarves_stay_standable_and_near_home` checks wander steps against the dwarf's own home, ramps counted as ground.
  - tui: three status pins gain `  fire 0  nap 0`; the 80-column worst case is 61.
  - serve: the out-of-bounds home log reads y 65 (dwarf 0's spawn cell), was 64 (the camp).
  - bench.rs doc comment for the 256² file: `done=dig:277,cut:90 stored=52 cells=2172 foraged=31 food=23 eaten=33 hungry=12 miserable=0 moved=200`.
- **End lines** (`13-11-signoff/state-main-91a58410.txt`, `state-head-3d385251.txt`). Every committed scenario differs, because idle dwarves now stand elsewhere when they claim. Each moved figure is the work landing in another order; no assert pins them except the 256² test's floors, which hold. Two stillness readings were traced to pre-existing stalls, not 13.11:
  - `dig-loop` `stillest=8740`: dwarves 2 and 4 are walled in at (55,63,7) and (55,64,7) by stones at (56,64,8), (54,63,8) and (54,64,6). On `main` the same two are caged on the same tiles from t9,063.
  - `seat-slow` `stillest=3000`: dwarf 2 is mid-clear (stone 138 to (68,51,10)) holding Dig (69,49,10) and never steps. On `main` the same dwarf is stuck 2,975 of the 3,000 ticks before he frees.
- **AC 10, bench delta** (`13-11-signoff/tick-bench-main-3d385251.txt`, `RUNS=5`, main `91a58410` vs `3d385251`, every file from this checkout):
  - 11 of 13 rows are within floor; `two-hundred-on-256` reads 5.100 to 5.076 ms, −0.5% (NFR12 holds).
  - `idle-two-hundred` reads 0.0520 to 0.0849 ms, **+63.2% BEYOND FLOOR** (control −0.4%). Expected: on `main` nobody moves. Under Q7's line (accept while under 2 ms). For Wolf to rule.
  - `they-keep-coming` reads 0.1011 to 0.1072 ms, **+6.0% BEYOND FLOOR** (control +0.1%, floors 3.9/3.7/3.2%): its 200 arrivals now have idle life once they have walked in.
- **Mutations** (`13-11-signoff/mutate-13-11-0fa7e7d7.txt`): 25 of 26 KILLED. Row 3 (the y leash gone) SURVIVED: at 200 ticks a dwarf takes about 15 steps, too few to stray past 5 cells on y. The test now holds every dwarf in one wander spell for 2,000 ticks (`873e632f`); rows 2 and 3 re-run KILLED (`mutate-leash-873e632f.txt`). Rows 24-26 are Task 6's instrument REDs.
- **Older rows re-pointed** (`mutate-rerun-0fa7e7d7.txt`, run, not only audited): 2-2 cooldown; 13-10 #52; 13-8 #11; 3-2 job-holder skip; 5-1 spawn home (inverted: the row now puts the camp home back); 74 wander's blocked set; 12-2 roster and glyph (×2). 8 of 8 KILLED. `audit-mutations.py`: 1,180 rows, every literal matches.
- **Amendment 1 mutations** (Task 12, after run 4 kept it). `mutate-13-11-6115da95.txt`: 33 of 36 rows KILLED, rows 2, 3 and 32 SURVIVED; `mutate-rerun-6115da95.txt` (2.2's four wander rows, #74's): 3 of 5, 2.2's "constant candidate zero" and "radius widens from three to six" SURVIVED. Each traced and closed (`d467380f`):
  - Rows 2, 3: the leash test counted only a stroll's first step (its later cells are a `Path`), and the walk home (A1) brought a stray back before the next first step. It now counts every stroll cell and reads the ruled 8 written out, not `WANDER_LEASH`.
  - 2.2 "radius widens": `WANDER_RADIUS` no longer leashes the wander (A3). Re-pointed to "wander leash widens from eight to sixteen", killed by that written-out 8 (a test reading the constant widened with it).
  - 2.2 "constant candidate zero": a stroll never steps back, so it turns at the leash and `wander_directions_are_not_constant` passed. The stroll test now asserts each heading carries one step in eight (measured 97-102 of 400; candidate zero gave y 15 and 21).
  - Row 32: my sabotage (plan through the crowd) was wrong, and its test had stopped reaching the branch (since the skewed lengths no arrival in `every_arrival_ends_...` is held past his patience with a way round). NEW `an_arrival_blocked_past_his_patience_walks_round_to_his_destination` holds one behind a dwarf who never moves; settling short fails its end check, planning through the crowd its 2,000-tick bound.
  - Row 34 hung the stroll test before it was bounded (above); row 36 (A3) had only incidental killers (three measured bounds) until the stroll test asserted it.
  - Re-run of the six at `d467380f` (`mutate-survivors-d467380f.txt`): 6 of 6 KILLED, each at the assert written for it. `audit-mutations.py`: 1,193 rows, every literal matches.
- **Task 13, on the kept code (`ef86c454`).**
  - End lines (`state-head-ef86c454.txt`, `main` as `state-main-91a58410.txt`): `idle-two-hundred` ends `moved=200 stillest=899 gather=8 nap=21`; `they-keep-coming` `crew=200 arriving=0 moved=200 stillest=730 gather=8 nap=13`; `two-hundred-on-256` `done=dig:272,cut:86 stored=54 cells=2106 moved=200`, over its floors. `stillest` 899 is under `IDLE_STILL_BOUND` 1,000 with about 10% to spare: a 40 s linger chained with a nap or a stand. If the lengths are tuned up later, that bound is the first to read it.
  - Bench (`tick-bench-main-ef86c454.txt`, `RUNS=5`, `91a58410` vs `ef86c454`): `two-hundred-on-256` 5.029 to 5.132 ms, +2.0% BEYOND FLOOR (control +0.2%; was −0.5% before the amendment), far under NFR12's 25 ms. `idle-two-hundred` 0.054 to 0.092 ms, +70% (was +63%), under Q7's 2 ms line. `they-keep-coming` +7.6% (was +6.0%). `deep-pit` +6.6%, `plan-compact-piles` +3.7% and `stuck-tunnel` +3.9% read BEYOND FLOOR on worlds with no idle crowd; that size is cross-build layout noise (memory `cross-build-layout-noise`: 3-6% on identical code; the control is a lower bound).
  - Full gate RED (`gate-full-ef86c454.txt`, 2,193 s): two pixel guards, everything else green. Both read where idle dwarves stand at the freeze, the same family as at `873e632f`:
    - `bloom_lifts_the_camp_halo_without_brightening_open_snow`: median rise 5 against the 6 floor (mean rise 4.10, over its 3.0). The strolls and the wider leash walked lanterns out of `CAMP`. Held as the DoF guard is (Wolf's 2026-12-07 ruling): rise 7, mean 4.06. No bar moved.
    - `select_frames_a_different_dwarf_per_id_and_wears_his_own_colour`: margins −0.003 / −0.0004; the strolls moved both dwarves off the shared window. Held too, so idle tuning no longer moves the windows, and re-read from the captures: dwarf 0 (610,264,626,280), dwarf 2 (606,290,622,306). Shipped 0.039 / 0.056; every tunic painted red (a scratch build in its own target dir) 0.005 / −0.0005; floor 0.03 unchanged. A shared window peaked at 0.026.
- **Full gate at `86651cb7`: GREEN** (`gate-full-86651cb7.txt`, 2,188 s, `RUST_TEST_THREADS=1`).
- **Full gate at `873e632f`: RED** (`gate-full-873e632f.txt`, 2,221 s). Three pixel guards failed; everything else passed. All three read where idle dwarves stand when the world freezes, not the effect each guards:
  - `the_startup_line_reports_the_resolved_asset_source`: the disk run read `meshes=4`, not 5. Both runs shared one daemon, so the second started later, and a dwarf had climbed above `--z 9` (#186). Fix: one fresh daemon per run, as every other capture has (`17350e28`).
  - `select_frames_a_different_dwarf_per_id_and_wears_his_own_colour`: dwarf 2's window fell on his pack (margin −0.006). Both selected dwarves are now framed from behind in one pose, so one skirt window (640,314,656,330) serves both: shipped 0.044 / 0.049, a scratch all-red build −0.003 / −0.007 against the 0.03 floor (`17350e28`).
  - `dof_keeps_depth_separation_at_distance_40`: ratio 2.93 against 3.0. The far-ridge fall is 0.521 on every run (`main` and HEAD); only the camp window's fall moved (0.158 on `main` to 0.178), because the dwarf sprites carry much of its fine detail. Wolf ruled: hold the crew (the guard saves, sets every dwarf `AtFire` for good, loads, checks all load as `gather`) and set the bar from that reading. Held, it reads 2.775 every run; bar 2.5 (Wolf's option 1). A focus pushed to twice the distance reads 0.651 (scratch build, crew held) (`f662a51b`).
- **Full gate at `f662a51b`: GREEN** (`gate-full-f662a51b.txt`, 2,199 s, `RUST_TEST_THREADS=1`).
- **Fast-tier catches:** a lost newline in `main.rs` (fmt), and clippy's `needless_range_loop` in the rest-chain test.

#### Review patch pass (2026-12-12/13, claude-opus-5-5, P1-P13)

- **Mutation run at `2c7ae9da`** (`mutate-13-11-2c7ae9da.txt`, `mutate-rerun-2c7ae9da.txt`): 52 of 54 rows of the 13-11 table killed, and 13 of 16 re-run rows (`prototypes/rerun-rows-review.sh`). Five survived. Each test had lost its premise once the crew walks out to home spots (P13), or never reached the branch:
  - 13-11 #35 (linger cap): the stockpile test's hauler was no longer mid-linger. New `a_job_taken_mid_linger_walks_at_the_step_pace`: first step on tick 11, a step's rest plus the planning tick; the linger would be 400.
  - 13-11 #42 (P1 re-plan tick): the crowd test never reaches the re-plan arm. New `a_re_planned_walk_to_the_fire_reads_walking`.
  - 13-10 #52: on his home spot, a miserable dwarf freed of the rule still never moved, because P2 drops each walk home he plans. The test now homes the crew where it stands.
  - 3-2 "wander moves a dwarf holding a job": on the claim tick, its dwarf was resting between steps of his walk out, so no step could come either way. New `a_walk_to_work_takes_one_step_per_step_rest`: steps at 34/45/56/67/78, so a rest plus the step tick each.
  - #74 "wander forgets the rule": nobody strayed near a fire once homes moved out. `a_dwarf_never_stands_in_a_fire` homes the crew where it stands.
  - All five KILLED at `a5143b8e` (`mutate-survivors-a5143b8e.txt`, `prototypes/rerun-survivors.sh`).
- **`deep-pit` refused its last channel** at t1644 (on HEAD; `tick-bench-main-2c7ae9da.txt` FAILED row). That level now opens at t1658, so the mark moves to 1658 (bisected; 1644 to 1657 refused). `main` takes the file as edited.
- **End lines at `a5143b8e`** (`state-head-a5143b8e.txt`):
  - `idle-two-hundred`: `moved=200 stillest=707 gather=8 nap=12`.
  - `they-keep-coming`: `moved=200 stillest=711 gather=8 nap=17`.
  - `two-hundred-on-256`: `done=dig:291,cut:93 stored=52 cells=2265 foraged=32 food=23 eaten=34 hungry=11 moved=200`. Digs, cuts and cells are now above `main`'s 275/90/2194; stored stays below it (52 against 60).
  - AC 9: at `ef86c454` every work figure had fallen below `main`: cells 2194 to 2106 (−4%), stored 60 to 54. Neither drop is traced to a mechanism. Seeded home spots moved where the crew stands when it claims, and the work changed with it.
  - `deep-pit` takes all five commands and ends `marks=0`.
- **Bench** (`tick-bench-main-2c7ae9da.txt`, `RUNS=5`, `91a58410` vs `2c7ae9da`; the sim code is the same as `a5143b8e`; `deep-pit` re-benched at `a5143b8e` as `tick-bench-main-a5143b8e-deep-pit.txt`):
  - `two-hundred-on-256`: 5.17 to 5.35 ms, +3.3% BEYOND FLOOR (was +2.0%), far under NFR12's 25 ms.
  - `they-keep-coming`: +8.6% (was +7.6%).
  - **`idle-two-hundred`: 0.054 to 0.129 ms, +141% (was +70%).** Still under Q7's 2 ms line. Re-benched: +140.0% (`tick-bench-main-a5143b8e-confirm.txt`).
  - **`big-pile`: +10.6% BEYOND FLOOR, new; re-benched +9.6%.** It was within floor at `ef86c454` (+3.0%).
  - `deep-pit`: −13.1%, with its last mark re-timed. The two rows that grew are for Wolf: D3 accepted their size at `ef86c454`. Not traced. The candidates are longer walks out to home spots and P11's round-the-crowd re-plan.
  - Everything else is within floor.
- **P6:** `IDLE_STILL_BOUND`'s comment carries 899 (`ef86c454`) and 707 (`a5143b8e`). The 256² doc in `bench.rs` carries both readings. `CROWD_FREE_BOUND` was re-pinned with P13 (913 measured).
- **Full gate at `5cef9094`: RED** (`gate-full-5cef9094.txt`, 2,354 s). Two pixel guards failed, as at `ef86c454`: bloom read rise 5 against its floor of 6, and select read margin 0.028 against 0.03. The cause is in the test. `spawn_with_the_crew_held` set every dwarf `AtFire` but kept each one's saved `path`, and a loaded dwarf walks his path out. The save lands on tick 3, mid-walk for dwarves 0-2. Probed with a held save at tick 80: dwarves 0-2 still moved on the last green build (`86651cb7`, short strolls) and on HEAD (walks out to home spots, 7 cells for dwarf 0). With paths dropped, all five stood still. So the Amendment 1 hold never held a dwarf saved mid-walk. Moving dwarf 2 alone to the old build's cell left the select margins unchanged to four decimals.
  - Fix (`7833c713`): the hold drops saved paths. No bar moved. Bloom reads rise 11 (floor 6); DoF 2.891 (bar 2.5; it was 2.775). The select windows go back to dev's shared (640,314,656,330), the best of a scan of shared 16x16 windows: shipped 0.055 / 0.049, every tunic painted red 0.004 / −0.012 (a scratch build). DoF's 0.651 focus sabotage was not re-run: the bar did not move, and the shipped ratio rose.
- **Full gate at `7833c713`: GREEN** (`gate-full-7833c713.txt`, 2,499 s, `RUST_TEST_THREADS=1`).
- **Closure table, round 1** (owed by this pass and written in round 2's patch pass, R2; the Acceptance Auditor's rebuild under Review Findings agrees with it row for row). Fixture = the old-world state the test builds:

  | Item | Side fixed for | Side tested | Named pre-existing-state fixture | Rows |
  |---|---|---|---|---|
  | P1 | a walker to the fire reads `walk` | both: walk reads `Walk`; the hold at the end reads `Idle` | `a_blocked_gatherer_walks_round_..._no_way_round` (a gatherer behind a dwarf who never moves); `a_re_planned_walk_to_the_fire_reads_walking` (a `ToFire` with its `Path` wiped, as `clear_paths` leaves him); `a_dwarf_walking_to_the_fire_never_reads_idle` (the choice tick) | 40, 41, 42 |
  | P2 | misery drops the idle walk's path | both: a `ToFire` drops it; a miserable wanderer's exit path is kept (13.8) | `a_walk_to_the_fire_ends_where_misery_finds_him` (a gatherer mid-walk in `room_and_tunnel`, hunger turned on) | 43, 44 |
  | P3 | a save missing `idle` is refused | both: the full save decodes (control) | `a_save_missing_the_idle_key_does_not_decode` (a sim-written save with `idle` taken out, the pre-13.11 shape) | 48 |
  | P4 | the same seed gives the same `idle` every tick | two worlds side by side | `same_seed_and_commands_give_the_same_idle_every_tick` | 49 |
  | P5 | a save mid-activity loads identically | each state alone | `a_world_saved_mid_idle_activity_loads_and_steps_identically` (a sim-written save edited to `ToFire`, `AtFire`, `Nap`) | 50-52 |
  | P7 | the fire-facing turn goes | the go side (held side is a guard) | `a_dwarf_by_the_fire_faces_it` | 53 |
  | P8 | a count shows whole or not at all | both widths | `a_status_count_shows_whole_or_not_at_all` (the 80-column line that read `fire 7  n`) | 54; 13-10 row 48 |
  | P11 | a blocked gatherer plans round the crowd | both: round side (an open room) and hold side (`room_and_tunnel`, one wide) | `a_blocked_gatherer_walks_round_..._no_way_round` (a gatherer seven cells out behind a dwarf who never moves) | 45, **55 (new in round 2, R2)** |
  | P12 | only a wanderer's home moves | `Nap`, `AtFire` and `Wander` at all three push sites | `a_push_moves_only_a_wanderers_home` | 37-39; 13-4 row 4 |
  | P13 | the embark crew gets home spots | both: a ring exists; a world with no ring cell (fallback) | `the_embark_crew_gets_home_spots_round_the_camp_and_walks_out_to_them` (the default fresh world); `a_home_spot_needs_a_cell_on_the_ring` | 46, 47; 3-2 and 5-1 re-pointed |
  | P6, P9, P10 | records and re-runs | n/a | none | P9: `mutate-rerun-2c7ae9da`, `mutate-survivors-a5143b8e` |

- **Found, not fixed (pre-existing):** a channel over a cell already dug out is never finished. Its mark stays (still there at t1,500) and nobody claims it. Seen while re-pinning `a_dig_the_sim_drops_without_work_is_not_counted_as_done`, whose dig mark now lands a tick after the channel. *(Round 2, R4: probed on `main` `91a58410`, same result; filed as #248.)*

#### Round-2 patch pass (2026-12-14, claude-opus-5-5, R1-R6)

Only records changed in this pass, plus one mutation row, one bench and one issue; no source line moved (sim code as `a5143b8e`). Wolf ruled no full gate for it (last full gate GREEN at `7833c713`; every commit since is records or a test comment). Commits: `e8f36036` (the round-2 review record), `ed73e7b0` (R3), `f3551117` (R1, R5), `fb4ce540` (R2), then this record (R4, R6).

- **R1.** AC 14, Amendment 1's A2 deviation and its run-4 note now say the embark crew gets home spots too (D4/P13); the original text stays, marked overturned.
- **R2.** Round 1's closure table is written above, in the round-1 patch-pass record. New row 55 (P11's hold side: the no-way-round arm emptied) is KILLED by `a_blocked_gatherer_walks_round_to_the_fire_or_holds_with_no_way_round` at its tunnel half, panic `still walking to the fire at 1000` (`mutate-row-55-fb4ce540.txt`, `prototypes/rerun-row-55.sh`). `audit-mutations.py`: 1,212 rows, every literal matches.
- **R3.** The seat card has run 5 for D5 (U1 fire-facing pose, U2 nap pose, U3 the tui and whether the counts always show, U4 D7's thin ring, U5 the gui fps against 13.10's `.bin\13-10-seat-fresh.csv`; 13.10 recorded no fps figure in the repo). Its "What changed" lines now match the kept code: home spots 10-40 cells round the camp, strolls within 8, stroll 2-25 cells and linger 1-40 s, the fire capped at 8 and a blocked gatherer walking round.
- **R4.** The channel left over a dug-out cell is pre-existing: on `main` and on HEAD, a dig at t5 and a channel over it at t6 with one miner end `marks=1 cells=1 done=dig:1` at t1,500 and t4,000 (the dig alone ends `marks=0`). A channel designated after the cell is open is refused at designation, so only a pending channel that loses the race is left. Filed #248 (`bug`, `route:story`), with the scenario.
- **R5.** AC 5 reads 2,000 ticks (`LOCKSTEP_TICKS`, P13). The File List adds `mutations/13-4.sh`, `deferred-work.md` and the metrics files.
- **R6 (D6).** Re-bench (`tick-bench-main-e8f36036-quiet.txt`, `RUNS=5`, `91a58410` vs `e8f36036`, nothing else running; load 5.7 at start from the bench's own builds, 2.2 over 15 min): `big-pile` 0.0387 to 0.0427 ms, **+10.3% BEYOND FLOOR** (control +0.9%, floors 7-8%); `idle-two-hundred` 0.054 to 0.131 ms, +141.2% (control +0.4%). `big-pile` reads +9.6% to +10.6% over three benches, so the growth is real, not load. **Accepted, every row (D6).** Cause: P13's embark walk-out. For `idle-two-hundred` that is traced (round 2: P13 off reads 0.094-0.100 ms, `ef86c454`'s 0.092); for `big-pile` it is recorded by the ruling and was not traced on its own. All rows stay far under NFR12 (`two-hundred-on-256` 5.35 ms against 25) and Q7's 2 ms line.

**Closure table, round 2:**

| Item | Side fixed for | Side tested | Named pre-existing-state fixture | Rework? |
|---|---|---|---|---|
| R1 | the spec says what P13 did | the code: rows 46, 47 KILLED at round 1 (P13's both sides) | n/a (record) | REWORK (D4/P13 text) |
| R2 | P11's hold side has a named row | the hold side: row 55 KILLED at the tunnel half's assert; the round side stays row 45 | `room_and_tunnel` (one wide, no way round) with a gatherer behind a dwarf who never moves, `gatherer_behind_a_fixed_blocker` | REWORK (round 1's missing table) |
| R3 | the card matches the kept code | read against the code's constants (`WANDER_LEASH` 8, `STROLL_STEPS`, `LINGER_TICKS`, `FIRE_CAP` 8) | n/a (record; the seat is its test) | no |
| R4 | the defect is filed | both builds: `main` `91a58410` (the old world) and HEAD; control: the dig alone | `dig-then-channel` scenario on the `one-dig` world (in #248) | no |
| R5 | AC 5 and the File List match the code | `LOCKSTEP_TICKS` read at `scenario.rs:7586`; File List against `git log 91a58410..HEAD --name-only` | n/a (record) | REWORK (P10's record) |
| R6 | D6's rows are ruled | `main` vs HEAD with a shuffled-layout control | `91a58410` (`main`) as base | no |

### Completion Notes List

- **Sim (Tasks 1-2).**
  - Wander's step draws from `astar_neighbours`, so it takes ramps (#186). It keeps the x/y leash to `home` and the `occupied` filter.
  - Each dwarf's home is a seeded spot 10-40 cells round the camp (`home_spot`, Amendment 1 A2; the embark crew too since review P13). The spawn cell is home only on a world with no room for that ring, which is what fixed #227 at dev time (homed on the camp, from crew 100 up no idle dwarf moved). *(Corrected in the review patch pass: this note read "home is each dwarf's spawn cell", true only before Amendment 1.)*
  - A wanderer strolls `STROLL_STEPS` cells inside his `WANDER_LEASH` of 8, then lingers `LINGER_TICKS`, both drawn skewed (Amendment 1, runs 2-3). Beyond the leash he walks home first (`Idle::ToHome`). A dwarf with nowhere to go looks again at the step pace, so one asked out of a worker's way is not delayed. *(Corrected: this note described the removed `WANDER_PAUSE_TICKS`.)*
  - `pub enum Idle { Wander, ToFire, AtFire, Nap, ToHome, Stroll }` is on every dwarf. The choice is `idle_choice % 100` (nap from 85, gather from 60, while fewer than `FIRE_CAP` 8 gather). Gathering takes the nearest campfire within `GATHER_RANGE` and walks to `goal_box`, the arrival's goal set (one helper for both).
  - A gatherer shares the arrival's patience count. Out of patience, he plans round the dwarves in his way and holds where he stands only with no way round (review D1/P11); at path end or on a blocked route he holds (`end_gather_walk`). A rest always ends in a full wander spell.
  - A job holder, an arrival and a miserable dwarf are reset to a fresh spell at the top of `wander`.
- **Save and validator (Task 3).** `SavedDwarf.idle` with no default. simd refuses: a walk to a cell with no campfire, a walk that has waited out its patience, a job holder in any activity but wander. The four committed saves were patched by a throwaway script (not committed).
- **Wire (Task 4).** `Entity.idle: Option<IdleKind>` (`gather`, `nap`), `None` for a wanderer, a job holder (or clearing miner) and every emitter. The bare-dwarf literal is byte-identical.
- **Clients (Task 5).**
  - `client_core::idle_text`: `napping`, or `by the fire` only with `state: idle`.
  - tui: `NAP_GLYPH` `z` in the tunic (or misery) colour; the roster word after any need; `fire F  nap N` last on the status line.
  - **Decision:** the counts show whenever the map holds a dwarf. The wire sends nothing for a wanderer, so no client can tell "nobody idle" from "this world does not report idle"; showing them only when someone is idle would flicker. Noted in code.
  - gui: `pose_idle_dwarf` pitches a napper back `NAP_PITCH` 85° on top of the slump's rotation, registered right after it. The fire-facing turn rides `DwarfHeadings`' dig precedent (`fire_yaw` beside `dig_yaw`), so a dwarf turns only once drawn at his cell. The selection word and `gui dwarf N idle gather|nap|off` on stderr.
- **Instruments (Task 6).** The end line appends ` moved=M stillest=T gather=G nap=N`, tracked outside the timed span; every reader looks fields up by key. `scenarios/idle-two-hundred.json` and an ignored release test pinning `moved=200`.
- **Seat (Task 9).** `13-11-signoff/vehicle-card.md`: one fresh-game run with no orders, four questions.
- **Not in this story:** the stone-caged pair in `dig-loop` and the clearing stall in `seat-slow` (pre-existing, above); no issue filed, both are #218 / known seat-save shapes. The stderr idle line's registration has no test (its lines are unit-tested), as with 13.10's misery line.

### File List

- `crates/sim-core/src/lib.rs`, `crates/sim-core/src/save.rs`
- `crates/sim-core/tests/scenario.rs`, `crates/sim-core/tests/save_load.rs`
- `crates/protocol/src/lib.rs`
- `crates/simd/src/main.rs`, `crates/simd/src/bridge.rs`, `crates/simd/src/scenario.rs`
- `crates/simd/tests/serve.rs`, `crates/simd/tests/bench.rs`
- `crates/client-core/src/lib.rs`
- `crates/tui/src/palette.rs`, `crates/tui/src/view.rs`, `crates/tui/tests/client.rs`
- `crates/gui/src/appearance.rs`, `crates/gui/src/project.rs`, `crates/gui/src/ingest.rs`, `crates/gui/src/capture.rs`, `crates/gui/tests/headless.rs`, `crates/gui/tests/capture.rs`, `crates/gui/tests/pixel_guard.rs`
- NEW `scenarios/idle-two-hundred.json`; `scenarios/saves/{12-11-dig-loop-patched,12-12-seat-loop,12-12-seat-slow,no-food}.save`
- NEW `_bmad-output/implementation-artifacts/mutations/13-11.sh`; re-pointed rows in `mutations/{2-2-dwarves-wander-the-frost,3-2-the-dig,5-1-the-world-grows-things-that-glow,74-dwarves-path-through-fire,12-2,13-4,13-8,13-10}.sh` (13-4 row 4 re-pointed for review P12)
- NEW `_bmad-output/implementation-artifacts/13-11-signoff/`: `vehicle-card.md`, `state-main-91a58410.txt`, `state-head-3d385251.txt`, `tick-bench-main-3d385251.txt`, `mutate-13-11-0fa7e7d7.txt`, `mutate-rerun-0fa7e7d7.txt`, `mutate-leash-873e632f.txt`, `gate-full-873e632f.txt`, `gate-full-f662a51b.txt`; Amendment 1 (added in the review patch pass): `mutate-13-11-6115da95.txt`, `mutate-rerun-6115da95.txt`, `mutate-survivors-d467380f.txt`, `state-head-ef86c454.txt`, `tick-bench-main-ef86c454.txt`, `gate-full-ef86c454.txt`, `gate-full-86651cb7.txt`; review patch pass: `mutate-13-11-2c7ae9da.txt`, `mutate-rerun-2c7ae9da.txt`, `mutate-survivors-a5143b8e.txt`, `state-head-2c7ae9da.txt`, `state-head-a5143b8e.txt`, `tick-bench-main-2c7ae9da.txt`, `tick-bench-main-a5143b8e-deep-pit.txt`, `tick-bench-main-a5143b8e-confirm.txt`, `gate-full-5cef9094.txt`, `gate-full-7833c713.txt`, `prototypes/rerun-rows-review.sh`, `prototypes/rerun-survivors.sh`; round-2 patch pass: `tick-bench-main-e8f36036-quiet.txt`, `mutate-row-55-fb4ce540.txt`, `prototypes/rerun-row-55.sh`; seat run 5: `13-11-seat-run5.csv`, `mutate-run5-7950f8a6.txt`, `state-head-7950f8a6.txt`, `tick-bench-main-7950f8a6.txt`, `gate-full-7950f8a6.txt`
- `scenarios/deep-pit.json` (last mark re-timed, review patch pass)
- `_bmad-output/implementation-artifacts/13-11-idle-at-the-fire.md`, `sprint-status.yaml`, `deferred-work.md`
- `_bmad-output/implementation-artifacts/metrics/13-11-idle-at-the-fire.md`, `metrics/.session-cursors.json`

## Change Log

| Date | Change |
|---|---|
| 2026-12-07 | Story created (claude-fable-5-2) on `story-13-11-idle-at-the-fire` off `main` `91a58410`. Task 0 Q1–Q7 open for Wolf. Baseline measured: 0 of 200 idle dwarves move on a 256² world (#227 reproduced). |
| 2026-12-07 | Task 0 ruled by Wolf: Q1–Q7 all (a); timing tuned later. Implementer claude-opus-5-5. |
| 2026-12-07 | Dev (claude-opus-5-5): Tasks 1-9 done at `873e632f`. 26 of 26 mutation rows killed (row 3 after a strengthened test), 8 re-pointed older rows killed. Bench: `idle-two-hundred` +63% (0.052 to 0.085 ms) and `they-keep-coming` +6% beyond floor, for Wolf; `two-hundred-on-256` within floor. |
| 2026-12-07 | Full gate RED at `873e632f` on three pixel guards that read where idle dwarves stand; re-pinned (`17350e28`, `f662a51b`; DoF guard: crew held, bar 2.5, Wolf's ruling). Full gate GREEN at `f662a51b`. Status → review. |
| 2026-12-07 | Pushed `a19d5071` for the seat. Run 1 sat by Wolf (card Sitting): Q1 "well it's a big mass of dwarves together so hard to say who is doing and what and when"; Q2 "i did once in the start when there were just few dwarves"; Q3 "no idea". Q1 and Q3 not judged in a crowd; Q2 seen once. |
| 2026-12-07 | Amendment 1 DRAFTED from the seat (spread the idle crew: A1 keep home after the fire, A2 scatter homes, A3 wider wander, A4 cap the fire, A5 gather range). Wolf: "most likely all of them but need to think more"; into 13.11, not a new story. Status back to in-progress until ruled and built. |
| 2026-12-07 | Wolf: "ok well let's try those and then decide". Amendment 1 built as a seat trial `ab5330b7` (A1-A4; A5 kept; deviation: only arrivals get home spots, the embark crew stays by the fire). Fast gate green; full gate, mutation runs and ACs owed after Wolf decides. Card Run 2 added. |
| 2026-12-07 | Run 2 sat by Wolf: "ok better.. but maybe one of the issues is that all dwarves are kind of in sync... they walk maybe 4s stop and continue and stop again .. so it doesn't look natural"; then "Same rhythm, each his own". Stroll and linger built as a trial in `1732dfd9` (fast gate green; sim-core and simd tests green, serve.rs included). Card Run 3 added. |
| 2026-12-08 | Run 3 sat by Wolf: each his own tempo, but walks and stops "always as long time for all dwarves". Skewed lengths built as a trial in `ecf00aca` (fast gate green). Card Run 4 added. |
| 2026-12-09 | Run 4 sat by Wolf: "T1 yes T2 yes now..we can tweak it later on T3 yes ... now it feels more natural already so I am happy atm". Amendment 1 kept; ACs 14-16 and Tasks 11-13 written. Mutation rows 27-36 added, with a refusal test for a walk home past its patience, the stroll test bounded as it runs, and a direct A3 assert in it. |
| 2026-12-11 | Tasks 12-13: mutation runs (five survivors traced and pinned, `d467380f`; all killed), end lines and bench at `ef86c454`; full gate RED on the bloom and select guards (idle dwarves at the freeze), both now hold the crew, select re-read per dwarf (`86651cb7`). Full gate GREEN at `86651cb7`. Status → review. |
| 2026-12-11 | Code review round 1 (four layers, all completed): 5 decisions, 10 patches, 4 deferred, 3 dismissed. |
| 2026-12-12 | Wolf ruled D1 1, D2 1, D3 1, D4 2, D5 1 (P11-P13 added). Patches left as action items for a fresh-session patch pass. Status → in-progress. |
| 2026-12-13 | Review patch pass (claude-opus-5-5): P1-P13 landed (`f7879b01`..`a5143b8e`). Mutation rows 37-54 added. Five rows P13 left surviving pinned again, so every row is killed. `deep-pit`'s last mark re-timed. `idle-two-hundred` (+141%) and `big-pile` (+10%) grew beyond the floor since D3, for Wolf. Full gate RED at `5cef9094` (the pixel guards' crew hold leaked saved paths), fixed at `7833c713`; full gate GREEN at `7833c713`. Status stays in-progress: AC 13 and D5's seat sitting are owed. |
| 2026-12-14 | Code review round 2 of the patch pass (four layers, all completed, no HIGH): 2 decisions (Wolf: D6 1, D7 1), 6 patches R1-R6 left as action items for a fresh-session patch pass, 9 deferred, 4 dismissed. The static audit stops; next is the D5 seat. Status stays in-progress. |
| 2026-12-14 | Round-2 patch pass (claude-opus-5-5): R1-R6 landed (`ed73e7b0`..this record). Records brought up to P13; row 55 for P11's hold side KILLED; seat card run 5 for D5 and D7; the channel-over-a-dug-cell defect probed pre-existing on `main` and filed #248; D6's re-bench: `big-pile` +10.3%, accepted with every row. No source change, no full gate (Wolf). Status stays in-progress: AC 13 and the D5 seat sitting are owed. |
| 2026-12-19 | Seat run 5 (D5, D7): U1 and U2 (poses) yes, U3 (tui) not sat, U4 (the ring at the fire) "too few I think", open for Wolf. Round 3 of the review skipped. U5: crew-200 p50 19.6 ms, p95 61.8 ms, 329 frames >= 50 ms in 66 s; perf and large digs go to a follow-up story (#224, #225, #236, #245). Status stays in-progress. |
| 2026-12-19 | Wolf ruled U4 (claude-opus-5-5 direct): walkers and standers counted apart (8 + 8), a full ring turns the walker away, the stand 300 -> 600 ticks; "closer" dropped (two cells jammed a pile round the camp). Code `7950f8a6`, rows 56-57 new and five re-pointed, all KILLED; mean standers at crew 200 6.6, was 2.75. End lines and bench recorded, full gate GREEN at `7950f8a6`. Card run 6 for U4. Status stays in-progress. |
