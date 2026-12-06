---
model: claude-opus-5-5  # session default (story authored on Opus 5.5)
baseline_commit: 0465969f
---

# Story 13.10: Hungry and Miserable

Status: done

## Story

As the boss,
I want dwarves to grow hungry and leave their work to eat, and to turn visibly miserable if I let the food run out,
so that the fortress has needs I can see, and neglect has a cost.

## Branch

`story-13-10-hungry-and-miserable`, cut from `main` `0465969f` (13.9's merge as PR #243). Its first commit, `de1940cf`, is 13.9's close-out and goes into this PR, as `b99f881e` did for 13.9.

**Standing ACs that apply:** Epic 13's M3 ACs 1–8 (**one full gate per story, at PR**), plus M4 ACs 10–14 and 16–18.
- AC 13 (needs before trades) applies for the first time.
- AC 15 does not apply: there is no new trade.
- AC 16: the posture is a plain pose, so it goes **straight to the seat** with no draft (epics.md:3231). The tui look and the selection-panel words are in Q6 for Wolf to approve.

**Wire diff (AD-6, snake_case, Q4 (a)):**
- `protocol::Entity` gains `hungry: Option<bool>` and `miserable: Option<bool>`. Both take `#[serde(default, skip_serializing_if = "Option::is_none")]`, like `profession`, so torch and campfire entities stay byte-identical. Every dwarf carries `Some(..)` for both.
- `DwarfJob` gains `Eat { target }`. `target` is the berries item's cell or the bush's cell.
- No new `Snapshot`/`Delta` field and no new command.

**Saved fields:**
- `SaveState.hunger: bool`, the world setting (Q1). No `#[serde(default)]`.
- `SavedDwarf.hunger: u32`. No `#[serde(default)]`.
- `JobKind::Eat { item }` and `JobKind::EatPlant` go in `jobs`.

Every state hash therefore moves (memory: `state-hash-covers-save-encoding`). AC 2 reads the reach with a strip build.

## Task 0: Wolf rules before dev

Each question has a recommendation, and the ACs and Tasks are written for it. A different answer amends the ACs it names.

**Ruled 2026-11-26 (Wolf):** Q1, Q2, Q3, Q5, Q6 (a) ("otherwise I trust your recommendations"). Q4 (a), with the rule widened: "they should find food and eat if there are some available". Q7 (a): "should dwarves just find food if nothing is in storage? Can be also later AI functionality". Together these give one food rule for every hungry dwarf, not just a miserable one: **stored berries first, else the nearest reachable ripe bush with no forage job.** Misery now changes only the work rule. Its one difference is that it gives up its trade job even when no food is found. The ACs, Tasks and Dev Notes below are amended to match. Restocking the pile on their own, with no mark, is filed as #246 (route:undecided).

- **Q1. Hunger is a world setting, like arrivals (Found A).**
  - (a) **Recommended:**
    - `Hunger(bool)` is a saved setting, on in the fresh game (`fresh_world`) and in any scenario whose `start` says `"hunger": true`.
    - It is off for every other `generate*` world, every committed scenario and the three seat saves. With it off, hunger never rises, so no committed 128² five-dwarf scenario or long test changes outcome (standing AC 11).
    - The bench file `two-hundred-on-256.json` turns it on (Q3).
  - (b) Always on, with every committed scenario and long test re-pinned. None of the 128² scenarios holds any food (no forage marks), so every dwarf in them would end up miserable and stop working.
- **Q2. Constants and the rule (standing AC 18).**
  - (a) **Recommended:**
    - `hunger` counts up by 1 per tick while the setting is on, saturating.
    - `EAT_AT = 12_000`: 20 min at 1x, 60 s at fast4x.
    - `MISERABLE_AT = 18_000`: 10 min later at 1x, 30 s later at fast4x.
    - `EAT_WORK_TICKS = 20`. One berry (one unit of an item's `count`) is one meal, and a meal sets hunger to 0.
    - Starting hunger is staggered, so 200 dwarves do not all get hungry on one tick: `start_hunger(seed, id) = fnv(seed, id) % EAT_AT`, the `reaction_delay` hash shape. It draws on no RNG stream, so no other draw shifts. It applies to the embark crew when the setting is turned on, and to each arrival at spawn.
    - **Hungry** means `hunger >= EAT_AT`. A hungry dwarf eats a reachable stored berries item, or else the nearest reachable ripe bush that **has no forage job** (ruled Q4/Q7: it never takes a bush the player marked).
      - With neither, it keeps working and looks again later.
      - A dwarf **carrying** something is not interrupted until his hands are empty, so hunger drops no stone or load on the ground. This applies to a delivery, a clearing set-down, or the end of a forage trip.
    - **Miserable** means `hunger >= MISERABLE_AT`.
      - It holds no trade job and claims none, even with no food found.
      - It eats by the hungry rule above.
      - Eating a bush regrows it as a forage does, for any eater.
      - It clears the moment hunger falls below `MISERABLE_AT`, which is at the meal.
    - The misery rule is one function, `fn miserable(hunger: u32) -> bool`, with a `// NOTE:` that cold (13.13) and tiredness (13.14) join it. There is no needs framework.
  - (b) Other numbers. With (a), no dwarf can be miserable inside the 2,500-tick bench window, because every starting hunger is below `EAT_AT` (Q3).
- **Q3. Food on the bench (FR67, standing AC 14; Found B).**
  - Today's bench forages 32 bushes for `food=31` by t2,500. That is recorded in `13-9-signoff/state-head-7afc35d8.txt` and was re-read live at creation.
  - With Q2 (a), about 200 × 2,500 / 12,000 ≈ 42 dwarves get hungry inside the window, most of them before the first berries are stored.
  - (a) **Recommended:** the bench file gains `"hunger": true` and a larger opening forage order. The dev widens it until the end line reads `eaten>=1 food>=1 miserable=0`, then records the box, the bush count and the reason in `about` and in the doc comment of `the_two_hundred_on_256_scenario_does_real_work` (standing AC 11).
    - If no box near the pile reaches `food>=1`, the run is recorded and Wolf rules. No haul change is made (#235 owns slow hauls).
    - `main`'s `simd` cannot read the new `start` key (`deny_unknown_fields`, `scenario.rs:38`), so the delta against `main` runs on `main`'s copy of the file, as in 13.9.
  - (b) A separate `hungry-on-256.json`, with the bench file left as it is. Every later story's tick-bench then runs two 256² files.
- **Q4. How a dwarf eats (mechanism; AD-12's one claim market).**
  - (a) **Recommended:** eating is a **personal job**.
    - `JobKind::Eat { item }` (a stored berries item) and `JobKind::EatPlant` (`target` is the bush's cell).
    - It is created by a new system and **handed straight to the hungry dwarf**, as a forage trip's Haul job is handed to its hauler (`lib.rs:3160-3176`).
    - It is never in the claim market: `trade` returns `Option<Profession>`, `None` for both Eat kinds, so `can_try` (`:779`) never matches one and `set_profession` (`:4437`) never releases one.
    - It walks, works and completes in `execute_jobs`, with the haul pick-up's work cells for an item and Forage's for a bush. An Eat job nobody holds is retired.
    - One Eat job per item at a time, so a load of 5 feeds its eaters one by one. Others choose another item or wait.
  - (b) A per-dwarf component with its own walking. That duplicates `execute_jobs`' path, step and squeeze rules.
- **Q5. The gui posture (FR65, standing AC 16: plain, straight to the seat).**
  - (a) **Recommended:** a procedural slump on the armature node, the `nudge_dwarf_for_cut` precedent (`project.rs:2810`).
    - A miserable dwarf is drawn pitched forward `SLUMP_PITCH = 20°` about his feet and sunk `SLUMP_SINK = 0.05` cells. Both are plain constants, judged at the seat.
    - It applies over any clip and pops on and off with no ease.
    - The selection panel appends `hungry` or `miserable` after the trade.
    - The gui prints `gui dwarf {id} miserable on|off` on stderr at each change, the `trade_change_lines` precedent (`ingest.rs:1843`).
  - (b) A new `Miserable` clip authored in Blender. That is an art round under the M2-24 hard stop.
- **Q6. The tui look (NFR10; this is the draft for Wolf to approve).**
  - (a) **Recommended:**
    ```
    map:     a miserable dwarf's ☻ in MISERY_COLOUR (110,120,150, a cold grey-blue) instead of his tunic
             (a hungry dwarf keeps his tunic)
    roster:  "Bifur Ironhand  miner  miserable"   /  "...  miner  hungry"   (the word in STATUS_TEXT grey)
    status:  "dwarves 5  hungry 2  miserable 1  ..."   (survives NO_COLOR; the map colour does not)
    ```
  - (b) Wolf edits the draft.
- **Q7. FR67 over a long run (Found C).**
  - Forage marks are one-time (13.9 Q8), so a regrown bush feeds nobody until it is marked again, and a fortress left alone runs out of berries.
  - The bench window does not reach that.
  - (a) **Recommended:** file it as an issue (`route:undecided`). This story changes no mark rule.
  - **Ruled (a), amended:** a hungry dwarf eats wild bushes when storage is empty (Q2, Q4). A regrown bush is unmarked, so it feeds an eater again, and a fortress left alone does not starve while it has reachable bushes. What runs out is only the stored food. Restocking it with no mark is the later AI, filed as #246.
  - (b) Fold it into this story.
- Then **ASK which implementer** (memory: `dev-implementer-is-sonnet-not-codex`).

## Found at creation (2026-11-26, `main` `0465969f`)

- **A. No 128² committed world holds food.**
  - The plan rows (10,006 ticks), full-pile-crowd, big-pile and deep-pit order no forage, and the three seat saves have `plants: []`.
  - The long tests run past any sensible eat threshold: the goal chain finishes at 9,828 (`tests/scenario.rs:5184-5187`), the cage sweep runs 16,000 × 32 (`:3006-3280`), the staircase sweeps run up to 6,000 per level (`:4825`, `:4922`), and arrivals run to 21,000 (`they-keep-coming.json`).
  - With hunger always on, every one of them ends with miserable, idle dwarves (Q1).
- **B. The bench food line:** `bench two-hundred-on-256 end tick=2500 … goals=29/0/0/31 … foraged=32 food=31`. Re-read live at creation in release, at `de1940cf`: `state=b9f67ecc34f14bcc`, equal to the committed `state-head-7afc35d8.txt:23`. The crew mix is miner : hauler : woodcutter = 2 : 2 : 1 (`lib.rs:48-52`).
- **C. Forage marks are used up** (`remove_forage_mark` on completion, `lib.rs:3128`), and a regrown bush is unmarked (13.9 AC 6).
- **D. No item is ever consumed today.**
  - Despawning one is new.
  - Its readers are `split_stored`/`uncarried_stones` (`:536`, `:1893`), `Carrying`, `Clearing.item`, haul jobs, and simd's validator.
  - Items are resent in full on every delta (`protocol :343`), so a despawn reaches both clients as a removal.
- **E. `trade()` is exhaustive** (`:713`) and read by `can_try` (`:780`) and `set_profession` (`:4437`). Making it `Option` is the one change that keeps Eat jobs out of the market (Q4).
- **F. `release_claim`** (`:2011`) is the one let-go funnel. It drops a carried item, resets `home`, and ends an arrival's walk-in (`:2105`). It does not remove the job, so a released trade job stays queued: "retried, never dropped" is already the behaviour.
- **G. `protocol::Entity` has no `Default`.** About 75 struct literals list every field: tui `view.rs` 19, gui `headless.rs` 15, gui `ingest.rs` 9, client-core 7, tui `client.rs` 6, and the rest in protocol, bridge, `project.rs` and `capture.rs`.
  - `Mirror` stores whole entities (`client-core/src/lib.rs:271-294`), so a new `Entity` field reaches it with no code. Its `Delta { .., }` destructure (`:251-262`) matters only for new top-level fields, and there are none.
- **H. The tui's identity override** (`view.rs:453-459`) paints every named dwarf in his tunic colour after every other choice. The misery colour has to win there.
- **I. The bench end line** (`simd/src/scenario.rs:443-455`) is split on `",cut:"` (`bench.rs:200-203`), so new fields go after `food=`.
- **J. The bench's per-tick dwarf join** (`bridge.rs:197-240`) finds each sibling reader's row with `.iter().find`. A `hunger()` reader joins it the same way.

## Acceptance Criteria

1. **Hunger rises and a hungry dwarf eats (FR62, standing AC 13).**
   - With the setting on, each dwarf's hunger rises 1 a tick from its staggered start (Q2).
   - At `EAT_AT`, a dwarf that carries nothing lets go of its trade job, which stays queued and is later done by someone. It walks to a reachable stored berries item, eats for `EAT_WORK_TICKS`, and the item's count falls by 1 (the item is gone at 0). Its hunger is then 0.
   - With no reachable stored berries, it walks instead to the nearest reachable ripe bush with no forage job, eats there for `EAT_WORK_TICKS`, and the bush regrows (`ripe_at = tick + REGROW_TICKS`). Its hunger is then 0. Stored berries win over a nearer bush (ruled Q4/Q7).
   - With neither, it keeps its trade job and keeps working.
   - A dwarf carrying an item is interrupted only once its hands are empty.
2. **Off changes nothing (standing AC 11, FR53).**
   - Every committed scenario run as on `main` (bench file per Q3) has `main`'s end line, apart from the new end-line fields.
   - A throwaway build that drops `SaveState.hunger` and `SavedDwarf.hunger` from the encoding (13.8's strip patch) reads `state` `same` against `main` on all of them.
   - Every existing test passes unchanged.
3. **Misery refuses trade work, never self-care (FR65, standing AC 13).**
   - At `MISERABLE_AT` a dwarf is miserable. It lets go of its trade job (once its hands are empty) and claims none until relieved.
   - It eats by AC 1's rule. With no food, it holds no trade job anyway.
   - A marked bush is never eaten, by a hungry or a miserable dwarf.
   - Its misery clears at the meal.
4. **No food anywhere, then food back (FR65, success criterion 3).**
   - A world with the setting on, no plant and no berries starts from a sim-written save with every dwarf's hunger set to `MISERABLE_AT - 1`, and runs 5,000 ticks. Then: every dwarf is still in the world, the tick has advanced every step with no panic, every dwarf is miserable, and no miserable dwarf holds a trade job. (Stepping to `MISERABLE_AT` from a fresh start is about 18,000 debug ticks, so the save edit replaces them.)
   - Stored berries are then put on the pile, through a sim-written save edited and reloaded. Every dwarf's misery clears within `RECOVERY_BOUND` ticks, a constant the test names from its measured reading plus a margin.
5. **Eat jobs are personal (mechanism AC, Q4: AD-12's one market).**
   - No dwarf ever claims another's Eat job.
   - `set_profession` never releases an Eat job.
   - An Eat job nobody holds is gone the next tick.
   - Two hungry dwarves and one item of count 1: one eats it, and the other does not walk on to a vanished item.
6. **Determinism and save (NFR9, AD-11, standing AC 12).**
   - Same seed and commands give identical hunger every tick, with the setting on.
   - A world saved mid-meal (a dwarf holding an Eat job with `WorkProgress > 0`, another miserable), loaded and stepped past the meal, equals the never-saved world, the `hunger()` reader included.
   - A save missing `hunger` (either key) is refused, with a positive control.
   - The three seat saves are patched as data (`"hunger": false`, `"hunger": 0` per dwarf), and their scenarios keep their end lines.
   - `simd`'s load validator refuses, each naming the cause:
     - an Eat job nobody holds;
     - an Eat job whose item is not a stored berries item;
     - an `EatPlant` whose target holds no ripe plant, or holds a forage job;
     - two Eat jobs on one item, or two `EatPlant` on one bush;
     - a dwarf with hunger above 0 on a world with the setting off.
7. **Both clients show it (NFR10).**
   - Each dwarf `Entity` carries `hungry` and `miserable`. The flags change on the threshold ticks only, not every tick.
   - The tui draws Q6's look, with no TUI regression and no TUI input.
   - The gui draws Q5's slump on a miserable dwarf only, and shows the selection-panel word.
8. **The bench (FR67, standing ACs 10 and 14).**
   - `two-hundred-on-256` (Q3) ends with `eaten=E food=F miserable=0`, where `E >= 1` and `F >= 1`, and no order is given after its opening commands. The `#[ignore]` release test asserts all three.
   - `miserable=0` holds by Q2's numbers, not by tuning. The discriminating readings are `eaten` and `food`.
9. **The bench delta (standing AC 10).** `RUNS=5 scripts/tick-bench.sh main HEAD` runs over the committed files, with `main`'s copy of the bench file. Two HEAD-only rows give the need's cost at 200: HEAD's file, and HEAD's file with `"hunger": false`, both on HEAD's build.
10. **The instruments are tested (standing AC 8).**
    - The end line's `eaten=` reads `0` on a sim-written save with hunger off and `>= 1` on the same save with one dwarf's hunger edited to `EAT_AT - 5` and a stored berries item, driven through the binary.
    - The tui status count follows a dwarf turning miserable in a capture.
    - The gui headless test shows the slump appear and go with the mirror flag.
11. **The mutation table kills** (Task 9), and `python3 scripts/audit-mutations.py` exits 0.
12. **The seat (standing AC 16, 17; success criterion 3, hunger half).**
    - In a fresh game with no forage marks, Wolf sees hungry dwarves leave their work, eat at unmarked bushes and go back to work.
    - He then marks bushes and sees stored berries eaten at the pile.
    - On the no-food save (Task 10), he sees dwarves turn miserable, slump and stop work.
    - His words on the plain slump and the tui look are recorded.
    - The gui frame rate is recorded beside 13.9's seat reading (NFR13).

## Tasks / Subtasks

- [x] **Task 0: Wolf's rulings (Q1–Q7).** Ruled 2026-11-26: see the Ruled line under Task 0 and the Change Log. #246 filed. Then ASK which implementer.
- [x] **Task 1: hunger state and the setting (AC 1, 2, 6).** UPDATE `crates/sim-core/src/lib.rs`, `src/save.rs`.
  - [x] Constants beside `FORAGE_*` (`lib.rs:97-104`): `EAT_AT`, `MISERABLE_AT`, `EAT_WORK_TICKS`.
  - [x] NEW `#[derive(Component)] struct Hunger(u32)` on every dwarf, at all three spawn sites: `spawn_dwarf` (`:4708`), `from_save`'s spawn (`:3970-3987`) and nothing else (`arrive` uses `spawn_dwarf`). It is a required component, not optional: see the `Carrying` NOTE (`:410-413`).
  - [x] NEW resource `struct HungerOn(bool)` beside `Arrivals` (`:1011-1014`), passed through `assemble` (`:3636`). NEW `pub fn with_hunger(mut self) -> World`: it sets the resource and gives each dwarf `start_hunger(seed, id)`. `arrive` gives each arrival its start hunger when the setting is on.
  - [x] NEW `fn start_hunger(seed: u64, dwarf: Id) -> u32`, shaped like `reaction_delay` (`:695`), and `fn miserable(hunger: u32) -> bool` with the cold/tiredness `// NOTE:`.
  - [x] Readers: `pub fn hunger(&self) -> Vec<(Id, u32)>`, `pub fn hungry(&self) -> Vec<(Id, bool)>` and `pub fn miserable(&self) -> Vec<(Id, bool)>`, sorted by `Id` like `professions()` (`:4558`). `pub fn hunger_on(&self) -> bool`.
  - [x] Save: `SaveState.hunger: bool` and `SavedDwarf.hunger: u32`, with no `#[serde(default)]` (`save.rs:32-34` NOTE shape). Update `to_save` (`:3841`) and `from_save`, and the `SavedDwarf { .. }` literals (`tests/save_load.rs:547,567,680,706,966`; `tests/scenario.rs:1624,1644,4626`).
- [x] **Task 2: eating and misery (AC 1, 3, 4, 5).** UPDATE `lib.rs`.
  - [x] `JobKind::Eat { item: u32 }` and `JobKind::EatPlant` (`:383`). `trade` becomes `fn trade(kind: JobKind) -> Option<Profession>`, `None` for both; update `can_try` (`:780`) and `set_profession` (`:4437`).
  - [x] Extend every exhaustive site:
    - `Jobs::insert`/`remove` (`:453-486`): `EatPlant` shares `targets`; `Eat` is unique by item through a NEW `eat_items` set.
    - `work_positions_with` (`:1795`): `Eat` uses the haul pick-up's cells for the item, or empty if it is not stored; `EatPlant` uses Forage's side neighbours.
    - The work-time match (`:2987-2992`).
    - `JobKind` matches in simd.
  - [x] NEW exclusive system `tend_hunger`, chained after `advance_tick`, which skips while paused (AD-2) and does nothing with the setting off:
    1. Retire every Eat job nobody holds.
    2. Add 1 to every dwarf's hunger, saturating.
    3. For each dwarf, ascending `Id`, that is hungry, holds no Eat job and carries nothing, on its look tick (`(tick + id) % RETRY_COOLDOWN == 0`, stateless): run ONE search to the union of the work cells of the stored berries items with no Eat job. If that fails, run one search to the side cells of ripe bushes with no job, the forage turn's union-search shape (`:848-883`). This applies to every hungry dwarf, miserable or not (ruled Q4/Q7).
    4. On a hit, `release_claim` its trade job, create the Eat job (`next_job_id`) and hand it over with its `Path`.
    - `// NOTE:` the search cost: two floods per hungry dwarf per look when no food is reachable. AC 9 measures it.
  - [x] Misery in the claim: `can_try` is false for a miserable dwarf. `tend_hunger` releases a miserable dwarf's trade job once its hands are empty, whether or not food is found.
  - [x] Completion in `execute_jobs`, beside Forage (`:3108`), dispatched before the terrain-change arm:
    - `Eat`: if the item is still a stored Berries item, take 1 from its `ItemCount` and despawn it at 0, setting `stale = true`. Then hunger goes to 0.
    - `EatPlant`: if the bush is ripe and has no other job, set `ripe_at = tick + REGROW_TICKS`, mark the plant `changed`, and set hunger to 0.
    - In both: remove the job and `release_claim`.
  - [x] Scenario tests in `tests/scenario.rs` for AC 1, 3, 4, 5. Build the hungry state from a sim-written save with edited hunger (`to_save` → edit → `from_save`), never by stepping 12,000 ticks in debug. Find a pile cell and a bush from the world's readers; never hardcode them.
- [x] **Task 3: the load validator (AC 6).** UPDATE `crates/simd/src/main.rs`, `tests/serve.rs`.
  - [x] In `try_load_world_from` (`:594`), Eat arms beside the Forage arm (`:766`): the AC 6 refusals. `EatPlant` shares `seen_job_targets`. Both are kept out of the tile-job and haul counts (`:701-704`). The per-dwarf loop (`:878`) gets the hunger-with-setting-off check.
  - [x] Refusal tests through a real daemon Load, each with a positive control written by the sim (13.9 review's lesson: prove it with a save the sim wrote).
  - [x] Patch `scenarios/saves/*.save` per AC 6 with a throwaway script, not committed.
- [x] **Task 4: the wire (AC 7).** UPDATE `crates/protocol/src/lib.rs`, `crates/simd/src/bridge.rs`, `scenario.rs`, `main.rs`.
  - [x] `Entity.hungry`/`.miserable` and `DwarfJob::Eat { target }`, pinned in the wire-literal tests (`protocol :487`, `:512`, `:761`). Torches and the campfire stay byte-identical (the `:487` test).
  - [x] `dwarf_entities` (`bridge.rs:197-240`) joins `hungry()`/`miserable()`. `emitter_entity` (`:181`) gets `None`. `dwarf_job` (`:242`) maps both Eat kinds. Add the first per-dwarf-field bridge test.
  - [x] Scenario `StartFile.hunger: Option<bool>` (`scenario.rs:38-47`). A save start with `hunger` is refused, as `arrivals` is (`:150-155`). `generate_world` (`main.rs:111`) takes it, and `fresh_world` (`:134`) turns it on.
  - [x] Every `Entity { .. }` literal (Found G).
- [x] **Task 5: the tui (AC 7).** UPDATE `crates/tui/src/view.rs`, `palette.rs`.
  - [x] `MISERY_COLOUR` in `palette.rs`, pinned in `every_look_is_pinned` (`:326`). The identity override (`view.rs:453-459`, Found H) uses it for a miserable dwarf.
  - [x] The roster word (`:537-570`) and the status counts (`:488-519`), per Q6.
  - [x] Tests beside `a_named_dwarf_is_drawn_in_his_tunic_colour…` (`:1391`) and `status_line_reports_speed_z_and_dwarf_count` (`:2075`).
- [x] **Task 6: the gui (AC 7).** UPDATE `crates/gui/src/project.rs`, `ingest.rs`.
  - [x] NEW system `slump_miserable_dwarf`, modelled on `nudge_dwarf_for_cut` (`project.rs:2810`) and composed with it so neither overwrites the other's armature offset. Register it after `nudge_dwarf_for_cut` in the chain (`ingest.rs:797-807`). It reads `miserable` from the mirror entity.
  - [x] The selection word in `name_readout_spans` (`ingest.rs:1880-1932`), and the stderr `miserable on|off` line beside `report_trade_changes` (`:1843-1878`).
  - [x] Headless tests in `gui/tests/headless.rs`, modelled on `a_cutting_dwarfs_armature_is_nudged_toward_the_trunk_and_his_entity_is_not` (`:6872`): the slump appears and goes with the flag, the entity transform is untouched, and a cutting miserable dwarf keeps both offsets.
- [x] **Task 7: the instruments (AC 8, 10).**
  - [x] The end line (`scenario.rs:443-455`) appends ` eaten=E hungry=H miserable=M` after `food=` (Found I). `eaten` counts completed meals (Eat and EatPlant). Check every end-line and `next_log` reader before changing the line (memory: `new-log-line-breaks-next-line-readers`).
  - [x] A test in `simd/tests/bench.rs`: a save written by `sim_core` in the test with hunger off reads `eaten=0`. The same save with the setting on, one dwarf's hunger set to `EAT_AT - 5` and a stored berries item reads `eaten>=1`.
  - [x] A tui test in `tui/tests/client.rs`, on the file's stub server: the status line's `miserable` count goes from 0 to 1 when one entity's `miserable` turns `Some(true)`.
  - [x] **RED first, for each instrument.** Restore each step with an edit, never `git checkout --` (memory: `sabotage-restore-trap`).
    - Comment out the `eaten` increment: the bench test must fail on `eaten=0`.
    - Make the status line ignore `miserable`: the tui test must fail.
    - Leave `slump_miserable_dwarf` unregistered: the headless test must fail.
- [x] **Task 8: the bench file and the delta (AC 2, 8, 9).**
  - [x] Per Q3, set `"hunger": true` in `two-hundred-on-256.json` and widen the opening forage order with a throwaway script until AC 8 holds. Record the box, the bush count and the reason in `about`, and add a re-pin line to the `bench.rs:294-307` doc comment, plus the AC 8 asserts.
  - [x] AC 2: run the end lines on `main` and HEAD, saved to `13-10-signoff/state-{main,head}-<sha>.txt`. Run the strip build in a scratch worktree (memory: `mutation-run-poisons-concurrent-builds`).
  - [x] AC 9: `RUNS=5 scripts/tick-bench.sh main HEAD`, saved to `13-10-signoff/tick-bench-main-<sha>.txt`, plus the two HEAD-only rows. Record the delta table in the Debug Log, in 13.9's form.
- [x] **Task 9: the mutation table (AC 11).** NEW `_bmad-output/implementation-artifacts/mutations/13-10.sh`, with count-guarded anchors, run saved to `13-10-signoff/`. At least one row each for:
  - the hunger increment;
  - the `HungerOn` gate;
  - `start_hunger`'s stagger;
  - the `EAT_AT` comparison;
  - the empty-hands condition;
  - `can_try`'s misery refusal;
  - the marked-bush exclusion;
  - the unheld-Eat retire;
  - `trade(Eat) = None`;
  - the count decrement;
  - the despawn at 0;
  - hunger reset at the meal;
  - each validator arm;
  - the save keys;
  - the bridge's `miserable` join;
  - the tui misery colour;
  - the gui slump registration.

  Run `audit-mutations.py` before the first code commit (memory: `deleting-code-retires-rows-in-the-same-commit`). Rows on `trade`'s match (13-9 row 2, 12-7 row 4) will need re-pointing.
- [x] **Task 10: the seat card (AC 12).** NEW `13-10-signoff/vehicle-card.md` in 13.9's skeleton:
  - the run in the seat's form (WSL `simd 7451`; PowerShell `launch-gui.ps1` with `--perf-log` to an absolute `D:\Workspace\frostvein\.bin\` path);
  - what to do at fast4x in a fresh game: mark nothing, and watch hungry dwarves eat at unmarked bushes and go back to work (the tui `hungry` count). Then mark bushes and watch stored berries being eaten at the pile;
  - the misery half: NEW committed `scenarios/saves/no-food.save`, a copy of a seat save (`plants: []`) with `"hunger": true` and each dwarf's hunger a few hundred ticks below `MISERABLE_AT`, made by a throwaway script from a sim-written save. Watch dwarves turn miserable, slump and stop work (the tui `miserable` count);
  - one question each on the slump and the tui look;
  - the sitting in Wolf's words.
- [x] **Task 11: the gate.** `RUST_TEST_THREADS=1 scripts/gate.sh`, once, at PR (memory: `gate-ooms-at-default-parallelism`).

### Review Findings

Code review round 1, 2026-11-28, fresh session, at `ef2886fb` against `main` `0465969f`. Four layers: Blind Hunter (Sonnet, pure logic), Edge Case Hunter (Sonnet, shells), Acceptance Auditor (Opus), Feature Auditor (Opus). All four ran cargo (1.97.1) in their own `/tmp/review-<layer>/target`. None timed out or failed. Each finding is tagged with its layer, the severity triage gave it (layer guesses discarded), and whether it was RAN (confirmed by running) or READ (reasoned from the source).

- [x] [Review][Patch] **An arrival that eats on its way in never reaches camp** (Wolf 2026-11-28: option a) (acceptance+feature, MED, RAN). `tend_hunger` → `release_claim` (`lib.rs:923`) removes `Arriving` (`lib.rs:2399`). A new arrival whose staggered start crosses `EAT_AT` during its walk-in eats at a bush near the map edge, its `home` becomes that bush, and it never walks in. Feature's run: a fresh game at fast4x to t9000. All 13 arrivals that ate on the way in were still 103–130 cells from camp (ids 16, 23, 27, 38, 41, 42, 58, 60, 61, 68, 69, 72, 79). All 56 that never ate reached it. No test covers `Arriving` together with hunger. Options: (a) **recommended**: an arriving dwarf does not look for a meal until its walk-in ends. Hunger still rises, and it eats once it is in. This is one `continue` and leaves 13.8's rule ("a job ends the walk-in") untouched. (b) It eats, then resumes its walk-in: `Arriving` would have to survive a meal's `release_claim`.
- [x] [Review][Patch] **The tui status line drops a refusal at 80 columns while anyone is hungry** (Wolf 2026-11-28: option a, refusal first) (edge+acceptance, LOW, READ, plus a live clip check). `view.rs:530-531` appends `  hungry H  miserable M` (about 23 characters) before the refusal. A 33-character refusal fits in 80 columns without it and is cut off with it. The comment's aim ("a fed crew's line keeps room for a refusal") holds only while nobody is hungry, which is short-lived in a fresh game. This also differs from Q6's draft (always shown, after `dwarves N`), a difference the Debug Log discloses but the Change Log does not. Options: (a) **recommended**: put the refusal before the needs text, so a transient refusal always shows and the counts clip instead. (b) Leave it, and ask at the seat (card Q2).
- [x] [Review][Patch] **A bush marked while its eater walks to it is still eaten** (acceptance, MED, RAN) [`crates/sim-core/src/lib.rs:976-980`]. This breaks AC 3 and the Q4/Q7 ruling ("never a bush the player marked"). `find_meal` checks for a mark only when it chooses the bush. `retire_meals` and the `EatPlant` completion check only that the bush is ripe. Probe: dwarf 0 at `EAT_AT` holds `EatPlant` at (59,61,9) at t20. Marking that bush is accepted, he eats it at t88, and at t288 a Forage job sits on the now-growing bush, so the mark is spent on a bush with no berries. Card Run 1 step 3 (mark bushes while dwarves eat at them) hits this. Fix: `retire_meals` treats an `EatPlant` whose cell holds a designation as food gone. Add a test that marks after the meal is taken, plus a mutation row.
- [x] [Review][Patch] **Hunger-off ticks still pay for hunger, and AC 9's "layout noise" verdict was never discriminated** (blind+acceptance, MED, READ) [`crates/sim-core/src/lib.rs:951-960`, `:1010-1014`]. With the setting off, `retire_meals` still filters every job once per tick and again after each rect command, and `claim_jobs` builds the `wretched` set over every dwarf every tick. Both are always empty when the setting is off. The record shows the 256 row +2.9% `BEYOND FLOOR` against control +1.2%. The on/off rows are one build against itself, so they cannot split main from HEAD. Fix: gate both on `HungerOn` (safe once the next patch refuses a meal on a hunger-off world), then re-run `RUNS=5 scripts/tick-bench.sh main HEAD` and record whether the gap closes.
- [x] [Review][Patch] **simd accepts a meal job on a hunger-off world, and the food is then eaten silently** (edge, LOW, RAN, silent-failure exception) [`crates/simd/src/main.rs:950`]. A sim-written mid-meal save edited to `"hunger": false` with every dwarf's hunger at 0 loads. The dwarf finishes the meal, `food` drops 2 → 1, and `eaten=0`. The validator refuses hunger above 0 on such a world, but not a meal job. Fix: refuse any `Eat`/`EatPlant` job when `!save.hunger`, with a named message and a sim-written positive control.
- [x] [Review][Patch] **The wire names `hungry` and `miserable` are pinned by no literal** (acceptance, LOW, READ, silent-failure exception) [`crates/protocol/src/lib.rs` wire-literal tests]. Task 4 says they are pinned at protocol `:487`, `:512`, `:761`, but those tests only gained `None` fields. A serde rename passes every test. Fix: one wire literal carrying `"hungry":true,"miserable":false`.
- [x] [Review][Patch] **The seat card would show less than it promises** (feature, LOW, RAN) [`13-10-signoff/vehicle-card.md:43-62`, `:70`].
  - Run 1 gives no miner or woodcutter any work to leave: every dwarf is idle until step 3. With a dig order the auditor saw dig → eat → dig, and a clearing carry finished before eating. Add a dig order to step 1.
  - Run 2: Nain (0) and miner 4 have no work in that save from the start. Bifur (2) is the known frozen carrier: stone 138 is the same in `seat-slow.json` with hunger off. The carry exemption never ends for him, so he turns miserable and keeps job 128 (`"job":"haul"` on the wire at t56759). The card should say which dwarves stop work.
  - Q2's tui opens at z 18 while the dwarves stand at z 10 and 15, so no `☻` is drawn. Say `--z 10`.
- [x] [Review][Patch] **The Change Log names one deviation, and there are two** (acceptance, LOW, READ) [this file, Change Log]. Add the tui status-line deviation (counts only while someone is hungry, after `N up`) beside `retire_meals`'s.
- [x] [Review][Defer] **The roster at 80 columns hides the need word past the second dwarf** [`crates/tui/src/view.rs:559-590`] (edge+feature, LOW, RAN). Deferred: pre-existing roster truncation, #230. The need word adds 7–10 characters a dwarf. The status counts still show.
- [x] [Review][Defer] **Every delta carries `hungry` and `miserable` for every dwarf, every tick, on hunger-off worlds too** [`crates/simd/src/bridge.rs:241-250`] (edge, LOW, READ). Deferred: the delta already resends every entity every tick by design. This is about 34 B a dwarf a tick and was not measured.
- [x] [Review][Defer] **The gui misery line is silent for a dwarf already miserable when first seen, or after a Load** [`crates/gui/src/ingest.rs:1884-1900`] (edge, LOW, READ). Deferred: Q5 asks for a line at each change, and a first sight is not a change. Dwarves never despawn.
- [x] [Review][Defer] **An `Eat` job's saved `target` cell is only bounds-checked against its item** [`crates/simd/src/main.rs:1417-1427`] (edge, LOW, READ). Deferred: a hand-edited save only. The sim reads the item's live position, so only the displayed job target is wrong.
- [x] [Review][Defer] **`find_meal` is costly per hungry dwarf** [`crates/sim-core/src/lib.rs:788-875`] (blind, LOW, READ). `item_entity` scans every entity once per stored item. With no stored food, `cells_of` runs for every ripe unmarked bush. Deferred: measured hunger on against off at 200 dwarves is +1.3%. Revisit if the bench grows.
- [x] [Review][Defer] **A miserable dwarf on a crowded cell loses the cold colour** [`crates/tui/src/view.rs:443`] (feature, LOW, READ). Deferred: pre-existing, `crowd_cell` wins.
- [x] [Review][Defer] **A frozen carrier can never be released by misery** [`crates/sim-core/src/lib.rs:912-919`] (feature, LOW, RAN). Deferred: the carry exemption waits on a carry that, for seat-slow's Bifur, never ends (pre-existing, memory `stuck-tunnel-seat-confirmed`). AC 4's test world is unaffected.

**Patch pass, 2026-11-28** (fresh session, Opus direct, Wolf's choice). Commits `698e0e47`..`e0227763`. The closure table follows. No row is REWORK: none re-closes an earlier round's fix.

| Item | Side the fix was written for | Side then tested | Pre-existing-state fixture | Commit, mutation |
|---|---|---|---|---|
| D1 arrival strand | an arrival at `EAT_AT` during its walk-in | the same arrivals eat once in (a positive `fed` assert); non-arriving eaters unchanged (the AC 1 scenario tests) | 13.8's first group of `generate_with_arrivals(DEFAULT_SEED, 5)` mid-walk, every arrival's `Hunger` set to `EAT_AT`. RED: arrival 10 ended at (36,127,26) | `9d370ad9`, row 43 |
| D2 status order | a hungry crew with a refusal, 80 columns | a hungry crew with no refusal (`dwarves 3  N up  hungry 2  miserable 1` still pinned) | the existing three-dwarf needs fixture plus a `PlaceStockpile` refusal. RED: the counts pushed the refusal off | `6ccd26c3`, row 48 |
| Mid-meal mark | a mark landing on a bush the eater already holds an `EatPlant` on | a mark before the meal (`with_no_stored_food_…_never_a_marked_one`); unmarked bush meals still complete | the eater stepped until he HOLDS the `EatPlant` (the old code's world), then the mark. RED: the meal survived the mark | `2dbfce3d`, row 44 |
| HungerOn skips | hunger-off ticks (cost) | hunger-on worlds still retire and refuse (sim-core suite: unheld retire, pile removal, misery refusal) | the committed hunger-off scenarios on main's build (tick-bench below). Cost only, so no mutation can kill it (noted in the table) | `230b3c43`, none (cost only) |
| simd hunger-off meal | a sim-written mid-meal save turned hunger-off | the same save with hunger on loads (`the_live_load_takes_a_save_holding_a_meal_of_either_kind`) | `meal_save(true)` and `meal_save(false)`, sim-written, edited to `"hunger": false` with every hunger 0. RED: it loaded | `81aef915`, row 45 |
| Wire literal | a serde rename of either field | the existing bare-dwarf literal (no needs keys) still byte-identical | a hand literal of today's wire, `"hungry":true,"miserable":false` | `698e0e47`, rows 46, 47 |
| Seat card | Run 1 with nothing to leave; Run 2 promising every dwarf stops; tui at z 18 | n/a (a doc): read against `no-food.save` (Ori 1 and Frar 3 hold haul jobs, Nain 0 and Dori 4 none, Bifur 2 carries stone 138 on dig job 128) and tui `--z` | `scenarios/saves/no-food.save` as committed | `eef88aa6` |
| Change Log | the dev row naming one deviation | n/a (a doc) | n/a | `eef88aa6` |

Mutation: rows 43–48 all KILLED, each by its named test at the new assertion (`13-10-signoff/mutate-review-patch-e0227763.txt`). `audit-mutations.py`: 1,129 rows, every literal matches.

AC 9 re-run (`13-10-signoff/tick-bench-main-e0227763.txt`, `RUNS=5`, main `0465969f` vs `e0227763`, the bench row on main's copy of the file): `two-hundred-on-256` 4.867 to 4.941 ms, **+1.5%, within floor** (control +0.5%, floors 3.0/3.9/1.7%). Every other row is also within floor. Before the skips it read +2.9% BEYOND FLOOR. This run's 256 floors are wider than the first run's (1.5/0.8/1.2%), so the honest reading is that the gap is no longer distinguishable from noise. It is not proof that it closed.

Dismissed (4): the gui slump fighting the walk animation over rotation (blind; feature checked that the GLB's 4 clips have no channel on the armature node); `Clearing.item` holding a despawned id for a tick (blind; the validator does not check it, and the sim recomputes it the next tick); the lift loop not releasing `Eat` holders (blind; `retire_meals` covers it in the same tick); three minor notes (blind; documented or fine).

Review cost: $20.89, 364 turns (82% of the tokens were the four layers). The patches are left as action items for a fresh `/bmad-review-patch` session (Wolf, option 2). Reaped 10 layer cache directories under /tmp afterwards (45.3 GB listed, 22.8 GB free space reclaimed). GitHub issues for the three run-found defects (the arrival strand, the mid-meal mark, the hunger-off meal load) were NOT filed: `gh` reports GH_TOKEN invalid.

AC verdicts from the auditors: 1, 2, 4, 5, 6, 8, 10 and 11 MET. 3 PARTIAL (the mid-meal mark). 7 PARTIAL (the status line, unpinned names). 9 PARTIAL (the bench verdict). **12 OPEN, Wolf's seat.** Observed live by the feature layer in the real daemon: bush and pile meals, stored food before a bush, the carrier exemption, leaving and resuming work, misery refusing work, a mid-meal save finishing on the same tick, the tui colour, roster word and counts, and the bench line `foraged=32 food=25 eaten=32 hungry=13 miserable=0`. Tests only: the gui slump (a synthetic `AnimationPlayer`, not the real scene).

**Code review round 2, 2026-11-28** (fresh session, diff `37fbdcc9..0f0556fd`). Four layers launched. Blind Hunter (Sonnet, the sim-core lib), Edge Case Hunter (Sonnet, the shells and tests) and Acceptance Auditor (Opus, whole diff) ran cargo 1.97.1, each in its own `/tmp/review-<layer>/target`. **Feature Auditor (Opus) was stopped by Wolf before it reported: a COVERAGE HOLE, not a clean result.** Round 2's live re-drive (a fresh game with arrivals to t9000, a mark during a meal, a hunger-off Load, the card walk) did not run.

Delta against round 1: **4 NEW findings and 1 REWORK, all LOW; 0 HIGH, 0 MED.** By the stopping rule the static audit ends here. The next spend goes to the seat (AC 12), not to a round 3. Closure table audited (acceptance): items 1, 2 and 4 to 8 CLOSED. Item 3 is REWORK (below). Blind found no logic defect: it ran the arrival test with the `continue` deleted (RED at the strand assert), confirmed that the HungerOn skips are behaviour-neutral, and confirmed that the mark check matches `find_meal`. Acceptance inverted each HungerOn gate on a copy: 3 and 2 hunger-on tests fail, so hunger-on behaviour is guarded without a mutation row.

- [x] [Review][Decision] **The reason for the status line's "counts only while someone is hungry" is gone** (Wolf 2026-11-28: option b, always shown) (acceptance, LOW, READ). Debug Log `:430` and Completion Notes `:454` justify the deviation from Q6's draft (counts always shown, after `dwarves N`) by "always-on counts truncated refusals at 80 columns". With D2's refusal-first order, the counts can no longer push a refusal off. Options: (a) keep "only while hungry" and record the new reason (a fed crew's line stays short); (b) restore Q6's draft, always shown.
- [x] [Review][Patch] **Show the hunger counts always, as Q6's draft did** (Wolf's ruling (b) above) [`crates/tui/src/view.rs:526-540`]. `hungry H  miserable M` shows on every status line with hunger on, after any refusal (D2 order kept). Drop the second deviation from the Change Log, Debug Log `:430` and Completion Notes `:454`, and update the card's status-line line and any test that pins the fed-crew line without counts. Re-mutate row 48 if its test changes. Open question for the patch pass: whether a hunger-off world shows the counts (Q6's draft predates the setting). Recommended: not shown, since they would always be 0.
- [x] [Review][Patch] **A meal at a marked bush is still eaten when a save is loaded at its last work tick** (acceptance, LOW, RAN, REWORK of item 3, silent-failure exception) [`crates/sim-core/src/lib.rs:3388-3402`, `crates/simd/src/main.rs:866-883`]. The `EatPlant` completion in `execute_jobs` checks only ripeness, and the validator refuses a forage job on the bush but not a mark. Fixture: a sim-written save with dwarf 0 holding `EatPlant` at (59,61,9) with `work_progress == EAT_WORK_TICKS`, plus a Forage mark on that bush. Live Load accepts it, and the end line reads `marks=1 … eaten=1`: the marked bush is eaten on the first tick. Only pre-fix-build or hand-edited saves reach this. Fix: the completion arm also requires no designation on the target (the same clause as `retire_meals`). Add a test from that loaded state and a mutation row.
- [x] [Review][Patch] **The card and a code comment promise that a refusal "always shows whole"** (edge+acceptance, LOW, RAN) [`13-10-signoff/vehicle-card.md:28`, `crates/tui/src/view.rs:529`]. At 80 columns, after a 44-character prefix (`tick 53759  fast4x  z 10/31  dwarves 5  N up`), the dig (103), forage (104), cut (96) and channel refusals clip whether or not anyone is hungry. Only the stockpile and trade refusals fit. The card's Run 1 drags are exactly dig and forage. Fix: reword to "the counts never push a refusal off".
- [x] [Review][Patch] **AC 9's hunger on/off rows predate the hunger-off skips** (acceptance, LOW, READ) [this file, AC 9 record; `13-10-signoff/tick-bench-head-only-hunger-on-off.txt`]. The +1.3% "need's cost at 200" was measured at `cd2d3bce`, before `230b3c43` changed the hunger-off path. Fix: label it pre-patch (or re-run it).
- [x] [Review][Defer] **Four of five designate refusals clip at 80 columns** [`crates/tui/src/view.rs:529-537`] (edge, LOW, RAN). Deferred, pre-existing: the `cause` text is lost before 13.10 too (status-line width, #230 territory).

Review cost: $17.94, 334 turns (87.5% of the tokens were the layers). The 4 patches are left as action items for a fresh `/bmad-review-patch` session (Wolf, option 2). Reaped 10 layer cache directories under /tmp (15.6 GB listed, 7.9 GB free space reclaimed).

Dismissed (4): the D2 tui test pinning one refusal at one prefix width (edge, brittle but a valid order pin); the arrival test's `fed` oracle (blind; only meals lower hunger); a stale word in the `retire_meals` comment (blind, nit); the `Hunger` query param (blind, nit).

**Patch pass 2, 2026-11-28** (fresh session, Opus direct, Wolf's choice). Commits `efdaa19f`..`04a81172`. Wolf ruled the open question: a hunger-off world shows no counts (simd now sends neither need flag for its dwarves). The closure table follows. One row is REWORK.

| Item | Side the fix was written for | Side then tested | Pre-existing-state fixture | Commit, mutation |
|---|---|---|---|---|
| Counts always shown | a fed hunger-on crew (no counts before) | a hunger-off world: its dwarves carry neither flag and its line has no counts. The hungry crew line and D2's refusal-first order are still pinned | the bridge: `World::generate(42)`'s hunger-off save (old wire: `Some(false)` for each dwarf) and the same save with `hunger: true`. The tui: the three-dwarf needs fixture with every flag `Some(false)` (a fed crew's old wire), then `None`. `client.rs`'s fed frame now pins `hungry 0  miserable 0` | `9d054825`, rows 48 (re-pointed), 50, 51. Rows 36–38 re-run |
| Marked bush at the last work tick (**REWORK** of item 3) | a save loaded with an `EatPlant` at `EAT_WORK_TICKS` on a marked bush | the same save unmarked eats on the first tick (a positive control in the test). The mid-walk and before-meal mark tests still pass | the default seed with dwarf 0 at `EAT_AT`, stepped until he works his `EatPlant` (sim-written). `work_progress` set to `EAT_WORK_TICKS`, plus a Forage designation on the bush: the state a pre-fix save holds. RED: he was fed | `efdaa19f`, row 49 |
| "Always shows whole" wording | the card's `:28` and the `view.rs` comment | n/a (doc and comment) | n/a | `9d054825` |
| AC 9 on/off rows | the Debug Log record and the artifact's header | n/a (a label, not re-run) | n/a | `04a81172` |

The validator side of the marked-bush finding (`simd main.rs:866-883`, a loaded mark is not refused) was not changed: the finding's fix asks only for the completion arm, and with it a loaded mark is harmless.

Mutation: rows 36–38 and 48–51 were all KILLED, each by its named test, and each new row at its new assertion (`13-10-signoff/mutate-review-patch-2-04a81172.txt`). These were focused runs, so exclusivity is unverified. `audit-mutations.py`: 1,132 rows, every literal matches. Full gate `RUST_TEST_THREADS=1 scripts/gate.sh` GREEN at `04a81172` (2,266 s, exit 0, pixel guards included): `13-10-signoff/gate-full-review-patch-2-04a81172.txt`.


## Amendment 1 (2026-12-06, from the seat)

Wolf's sitting: "Q1 well not really .. dwarves just move around recklessly with high speed". Asked what happens when everyone is miserable and food exists, and shown the two cases below, he ruled "1 yes 2 yes".

13. **A miserable dwarf with no job stands still.** `wander` moves no dwarf that is miserable and holds no job. He still follows a step-aside path and an arrival still walks in. A meal is a job, so a miserable dwarf with food in reach walks to it as before.
14. **A miserable dwarf eats what an ordinary hungry dwarf leaves alone.** When he finds no stored berries and no unmarked ripe bush, he looks, in this order, for:
    - a berries item lying loose (uncarried, not stored) that no meal names and no dwarf holds a haul of. Its unclaimed haul job is removed, and no haul job is made for an item a meal names.
    - a ripe bush with a forage mark whose forage job nobody holds. The mark and its job are spent, as a forage spends them, and he eats there.
    - A miserable dwarf's meal of an item is therefore an uncarried berries item, stored or not: `retire_meals` and simd's load check read it that way. simd refuses a save whose eaten item also has a haul job.
    - Nothing changes for a dwarf that is hungry and not miserable.

- [x] **Task 12 (AC 13, 14).** The three sim changes, their tests, simd's load check, mutation rows, the card's run 2 text. Full gate, then the seat again (Q1).

## Amendment 2 (2026-12-06, from the seat)

Wolf, after amendment 1 was pushed: "could we visualize status of dwarf with smiley or other icon with name in the list in gui". Offered ASCII faces (the shipped gui font draws nothing else) or a real icon as a later issue, he ruled "yes ascii is enough".

15. **The gui roster opens each line with a mood face.** `:)` fed, `:|` hungry, `:(` miserable, before the name, on a world that reports needs. A hunger-off world's roster is unchanged. A miserable dwarf's face and name are drawn in the tui's misery colour (110, 120, 150); every other face is the roster grey. No sim or wire change.

- [x] **Task 13 (AC 15).** `name_readout_spans`, `MISERY_TEXT_COLOR`, one headless test, mutation rows 67-71.

## Amendment 3 (2026-12-06, from the seat)

Wolf, on the grey faces: "maybe faces should be color coded also .. green, yellow, red.. hard to see otherwise during day at least".

16. **The roster faces are colour coded.** `:)` green (90, 200, 110), `:|` yellow (235, 200, 70), `:(` red (230, 80, 70). This replaces AC 15's face colours; a miserable dwarf's name stays in the misery colour. No sim or wire change.

- [x] **Task 14 (AC 16).** Three face colours in `appearance.rs`, the roster test's expected colours, mutation rows 67, 68, 70 re-pointed and 72, 73 added.

## Verification

Only the baseline can run at creation, and it was run (Found B). Each line below states what the dev must produce: the exact command, the non-zero observation, and the RED to see first.

```bash
# Baseline, run at creation (release, de1940cf):
target/release/simd --bench scenarios/two-hundred-on-256.json --runs 1 | rg ' end '
#   got: ... goals=29/0/0/31 done=dig:287,cut:96 stored=66 cells=2304 crew=200 arriving=0 foraged=32 food=31

# AC 1-6: sim
cargo test -p sim-core
#   expect: the new hunger tests pass and every existing test passes unchanged (AC 2)

# AC 2, 8: end lines, main vs HEAD (release, every committed scenario; the bench row on main's copy)
for f in $(git ls-files 'scenarios/*.json'); do target/release/simd --bench "$f" --runs 1 | rg ' end '; done
#   expect HEAD: main's line plus ' eaten=0 hungry=0 miserable=0'
#   expect HEAD two-hundred-on-256 (hunger on): eaten>=1 food>=1 miserable=0
#   RED: comment out the eaten increment -> eaten=0 and the bench.rs instrument test fails; restore by edit

# AC 9: bench delta
RUNS=5 scripts/tick-bench.sh main HEAD 2>&1 | tee _bmad-output/implementation-artifacts/13-10-signoff/tick-bench-main-$(git rev-parse --short=8 HEAD).txt

# AC 7, 10: tui (status count survives NO_COLOR; read the level from the test's dwarf, never assume)
cargo test -p tui --test client miserable
#   RED: the status line ignores `miserable` -> the test fails

# AC 7, 10: gui slump (headless, devpod lavapipe)
cargo test -p gui --test headless slump
#   RED: slump_miserable_dwarf left unregistered -> the test fails

# AC 11
env -u NO_COLOR RUST_TEST_THREADS=1 scripts/mutate.sh _bmad-output/implementation-artifacts/mutations/13-10.sh
python3 scripts/audit-mutations.py

# gate (once, at PR)
RUST_TEST_THREADS=1 scripts/gate.sh
```

The seat run lives on the vehicle card (Task 10), in the seat's form: WSL `simd 7451`, then PowerShell `.\scripts\launch-gui.ps1 -GuiArgs @('--subdiv','4','--perf-log','D:\Workspace\frostvein\.bin\13-10-seat.csv')`.

## Dev Notes

### Scope guardrails (do NOT)
- No cold, sleep, meals or cooking (13.13, 13.14, 13.20). No moods beyond misery, and no death (FR65).
- No change to forage marks or regrowth (Q7), and no haul change, even if `food=0` (#235).
- No needs framework, trait or event bus: one `Hunger` component and one `miserable()` function.
- No art round. The slump is a plain transform (memory: `art-gates-visual-judgement`).
- No TUI input (NFR10). No #230 crew-list work: the roster stays what it is.
- No change to `claim_jobs`' order (AD-12): Eat jobs never enter it.

### What already exists (build on it)
- **The forage trip's handed-over Haul job** (`lib.rs:3160-3176`) is the template for handing a job straight to one dwarf.
- **The forage turn's one union search** (`:848-883`) is the template for "nearest food by path".
- **`release_claim`** already keeps the released job queued and resets `home` (Found F).
- **13.8's `Arrivals`** is the template for the setting, end to end: the resource, `assemble`, `generate_with_arrivals`, `StartFile.arrivals`, `generate_world`, `fresh_world`, the save key, and the strip-build proof (`13-8-signoff/prototypes/strip-new-fields.patch`).
- **`nudge_dwarf_for_cut`** (`project.rs:2810`) is the armature-offset template.

### Key decisions & traps
- **Hunger is a counter, misery is derived.** Only `hunger` is saved, and both wire flags are computed from it in sim-core: clients hold no threshold (ADR 4).
- **The look tick is stateless** (`(tick + id) % RETRY_COOLDOWN`), so nothing new is saved for it.
- **A hungry dwarf with empty hands and no reachable food keeps its trade job.** Only misery takes the job without food.
- **Stored berries win over a nearer bush** (ruled Q4/Q7), so marking bushes keeps eaters near the pile. The two searches run in that order, not as one union.
- **Eating an item despawns it at count 0.** Set `stale = true` in `execute_jobs` (`:2704`), or the kept stone map goes wrong and its debug asserts (`:2748-2768`) fire.
- **No eater takes a marked bush.** Its job sits in `Jobs.targets`, so `EatPlant` uniqueness enforces this too.
- **Pixel guards may move in the fresh game.** Starting hungers are staggered below `EAT_AT`, so some dwarves turn hungry within the first ticks and walk to a bush. Nobody is miserable before tick 6,000. A guard that captures a fresh game with a frame count can therefore see a dwarf elsewhere. Attribute any moved guard to this before re-baselining (13.9 Task 12).
- **`dwarf_clip` has no Eat arm** (`project.rs:484-500`), so an eating dwarf holds the Walk clip, standing still. That is plain and intended; no eat animation (no art round).
- **The cage sweep hardcodes dwarves 0..5 and `STILL_BOUND = 500`** (`scenario.rs:3199-3207`). The setting is off there, so it must not move.

### Previous story intelligence
- 13.9 review: a validator arm must be proven with a save **the sim wrote** in that state, through simd's live Load. A hand-built save once passed while a sim-written one was refused (#244).
- 13.9: `two-hundred-on-256`'s 54 bushes on pile cells count as stored with no haul. The forage box widened for Q3 must still avoid the pile and the dig and cut marks.
- Run the gate with `RUST_TEST_THREADS=1` (45–65 min). Build probes in a scratch worktree, never in the shared tree (memories: `probe-sabotage-leaks-into-wolfs-build`, `cargo-target-dir-builds-cwd-sources`).

### Project Structure Notes
- UPDATE:
  - sim-core: `crates/sim-core/src/lib.rs`, `src/save.rs`, `tests/scenario.rs`, `tests/save_load.rs`
  - protocol: `crates/protocol/src/lib.rs`
  - simd: `crates/simd/src/bridge.rs`, `src/main.rs`, `src/scenario.rs`, `tests/bench.rs`, `tests/serve.rs`
  - client-core: `crates/client-core/src/lib.rs` (entity literals only; a shared `need_text` beside `profession_text` `:80` if both clients spell the words)
  - tui: `crates/tui/src/view.rs`, `src/palette.rs`, `tests/client.rs`
  - gui: `crates/gui/src/project.rs`, `src/ingest.rs`, `tests/headless.rs`, plus the `Entity` literals in `src/capture.rs` and `tests/capture.rs`
  - data: `scenarios/two-hundred-on-256.json`; `scenarios/saves/*.save` (data patch); NEW `scenarios/saves/no-food.save` (Task 10, seat only)
- NEW:
  - `_bmad-output/implementation-artifacts/mutations/13-10.sh`
  - `_bmad-output/implementation-artifacts/13-10-signoff/` (vehicle card, state lines, tick-bench, mutate runs)
- No new crate, no new dependency, no new crate edge.

### References
- Story 13.10 and M4 standing ACs: `_bmad-output/planning-artifacts/epics.md:3213-3240`, `:2950-2962`. M3 standing ACs: `:2557-2570`.
- FR62, FR65, FR67: `epics.md:156`, `:162`, `:167`. M4 PRD: `prds/prd-frostvein-2026-10-28/prd.md:141-169` (FRs), `:211` (NFRs), `:214-226` (success criterion 3).
- 13.8 (setting pattern, strip build): `13-8-they-keep-coming.md:37-38`, `:183-189`, `:441`. 13.9 (forage, bench file, review lessons): `13-9-forage.md`.
- Issues: #224 (gui fps), #230 (crew list), #235 (slow haul), #245 (dig fps).

## Dev Agent Record

### Agent Model Used

claude-opus-5-5 (Opus direct, Wolf's choice 2026-11-26), one session.

### Debug Log References

- **AC 2, end lines** (release): `13-10-signoff/state-main-0465969f.txt`, `state-head-cd2d3bce.txt`. All 12 committed scenarios end as on `main`, apart from ` eaten=0 hungry=0 miserable=0`. The bench row was run on main's copy of the file (hunger off).
- **AC 2, strip build:** `prototypes/strip-hunger-fields.patch` (`#[serde(skip_serializing)]` on both new keys) on HEAD `cd2d3bce`, recorded in `state-strip-cd2d3bce.txt`. Every `state=` equals main's on all 12.
  - Nine ran on main's scenario files.
  - `dig-loop`, `seat-slow` and `stuck-tunnel` ran on HEAD's files, because their saves need the new keys and HEAD refuses main's saves.
- **AC 8, bench** (HEAD's file, `"hunger": true`): `done=dig:275,cut:90 stored=60 cells=2194 foraged=32 food=25 eaten=32 hungry=13 miserable=0`.
  - No widening was needed (Q3 a's "until it holds" was met on the first run): hungry dwarves with no stored berry eat wild bushes.
  - Against hunger off: dig 287 to 275, cut 96 to 90, food 31 to 25. That is the work time spent eating.
- **AC 4:** recovery measured at 280 ticks (six berries on two pile cells, five eaters), so `RECOVERY_BOUND = 600`.
- **No-food seat save:** `scenarios/saves/no-food.save`, probed through HEAD's validator. After 2,500 ticks it reads `hungry=5 miserable=5 eaten=0`.
- **Mutation run 1** (`mutate-13-10-cd2d3bce.txt`): 41 of 42 KILLED.
  - Row 10 (the job-targets filter in `find_meal`) SURVIVED: no test had two eaters competing for one bush.
  - Added `one_ripe_bush_feeds_one_of_two_hungry_dwarves_and_the_other_waits` and re-pointed the row to it. The re-run is in `mutate-rerun-9a26560e.txt`.
- **Re-pointed older rows**, re-run with mutate.sh in `mutate-rerun-9a26560e.txt`, not only audited (memory: backstop-makes-old-rows-inert):
  - 12-11 23b; 12-4 ×2; 12-6 ×4; 12-7 4; 13-9 2; 2-4 ×3; 12-2 ×2; 13-6 5; 8-2 compass.
  - Also 12-12 1 and 3-1 ×2. Their text was kept unchanged by spelling my new code around them.
- **Fast-tier catch:** the first status line (`dwarves N  hungry H  miserable M  N up`, always shown) pushed three refusal texts past the 80-column test terminal (tui `client.rs` refusal tests).
  - Now the counts show only while someone is hungry, appended after `N up`. The original format string and its three pins are unchanged.
  - Superseded in the round-2 patch pass (Wolf (b)): the counts are always shown again, after any refusal (D2), so they never push one off. A hunger-off world reports no needs (simd sends neither flag) and shows no counts.

- **AC 9, bench delta** (`13-10-signoff/tick-bench-main-1b0b00b4.txt`, `RUNS=5`, main `0465969f` vs HEAD `1b0b00b4`, the bench row on main's copy of the file):
  - 11 of 12 rows are within floor.
  - `two-hundred-on-256` reads 4.932 to 5.076 ms, **+2.9% BEYOND FLOOR** (control +1.2%, floors 1.5/0.8/1.2%), with hunger OFF.
  - The off path adds only `retire_meals`' scan of the jobs and `claim_jobs`' scan for miserable dwarves, each microseconds against a 5 ms tick. +2.9% is near 2× the control, which is weak evidence between two builds (memory: cross-build-layout-noise, identical code read 3–6%). It is recorded, not chased further. Review may rule otherwise.
- **AC 9, HEAD-only rows, PRE-PATCH** (`tick-bench-head-only-hunger-on-off.txt`, one build at `cd2d3bce`, 5 interleaved pairs): hunger on 5.175 ms against off 5.111 ms, **+1.3%** for the need at crew 200. Measured before `230b3c43` (the review patch pass's hunger-off skips) changed the off path, and not re-run (review round 2).

### Completion Notes List

- **Sim (Tasks 1–2).**
  - `Hunger(u32)` is on every dwarf. `HungerOn` is the setting, with `World::with_hunger`, `start_hunger` (FNV, no RNG stream) and `fn miserable`.
  - `tend_hunger` runs after `advance_tick`. It handles the rise, the look tick, the meal search and the hand-over, and lets a miserable dwarf go.
  - `retire_meals` runs last in the tick and after every rect command. It ends a meal whose eater or food is gone, so a sim-written save never holds a meal the validator refuses.
  - `trade()` is now `Option<Profession>`, so meals never enter the claim market (AD-12).
- **One deviation from Task 2's text.** The story put the retire inside `tend_hunger`, at the start of the tick. It runs at the end instead. A meal released mid-tick (food lifted, carried, or its pile removed) would otherwise sit in a save unheld or over no food until the next tick, and simd's own validator would then refuse a sim-written save. That is the #244 class 13.9's review caught.
- **Food order (Wolf's Q4/Q7 ruling).** Stored berries are searched first, then unmarked ripe bushes, as two searches. A failed flood is kept for the rest of the call.
- **The validator (Task 3)** has six refusals, each proven through a live daemon Load, with a positive control from a sim-written save of each meal kind. The three seat saves were patched as data (`"hunger": false`, `"hunger": 0`).
- **Wire, bridge and scenario (Task 4).**
  - `Entity.hungry` and `Entity.miserable` are added and are `None` on emitters, so those encode byte-identically. `DwarfJob::Eat { target }` is added.
  - `StartFile.hunger` is added; a save start that names it is refused. The fresh game is hungry.
  - 64 `Entity` literals were patched by a compile-error-driven script.
- **tui (Task 5).**
  - A miserable named dwarf is drawn in `MISERY_COLOUR`. The roster adds the need after the trade, through the shared `client_core::need_text`.
  - The status line always ends `hungry H  miserable M` (Q6's draft, Wolf (b) at review round 2), after `N up` and after any refusal (D2), so the counts never push a refusal off. A hunger-off world shows no counts: simd sends neither flag for its dwarves.
- **gui (Task 6).** `slump_miserable_dwarf` runs after `nudge_dwarf_for_cut` and composes with it. The selection panel names the need. `gui dwarf N miserable on|off` prints at each change.
- **Instruments (Task 7).**
  - The end line adds `eaten=`, `hungry=` and `miserable=`. A meal is a hunger falling to 0, and a bush meal is taken off `foraged=`.
  - The REDs are mutation rows 32, 37 and 39, all KILLED.
- **Bench (Task 8).** `"hunger": true` is set, and no widening was needed.
- **Mutation table (Task 9).** 42 rows. The first run killed 41. Row 10 needed a new test, then was killed. The 20 re-pointed rows were re-run, and all were killed.
- **Seat card (Task 10).** `13-10-signoff/vehicle-card.md`, with the no-food save for the misery half. The sitting is Wolf's.

### File List

- `crates/sim-core/src/lib.rs`, `src/save.rs`, `tests/scenario.rs`, `tests/save_load.rs`
- `crates/protocol/src/lib.rs`
- `crates/simd/src/main.rs`, `src/bridge.rs`, `src/scenario.rs`, `tests/bench.rs`, `tests/serve.rs`
- `crates/client-core/src/lib.rs`
- `crates/tui/src/view.rs`, `src/palette.rs`, `tests/client.rs`
- `crates/gui/src/project.rs`, `src/ingest.rs`, `src/appearance.rs`, `src/capture.rs`, `tests/headless.rs`, `tests/capture.rs`
- `scenarios/two-hundred-on-256.json`, `scenarios/saves/12-11-dig-loop-patched.save`, `12-12-seat-loop.save`, `12-12-seat-slow.save`, NEW `scenarios/saves/no-food.save`
- NEW `_bmad-output/implementation-artifacts/mutations/13-10.sh`; re-pointed rows in `mutations/12-2.sh`, `12-4.sh`, `12-6.sh`, `12-7.sh`, `12-11.sh`, `13-6.sh`, `13-9.sh`, `2-4-the-world-endures.sh` (`8-2` touched and restored)
- NEW `_bmad-output/implementation-artifacts/13-10-signoff/`: `vehicle-card.md`, `no-food.json`, `state-main-0465969f.txt`, `state-head-cd2d3bce.txt`, `state-strip-cd2d3bce.txt`, `mutate-13-10-cd2d3bce.txt`, `mutate-rerun-9a26560e.txt`, `tick-bench-main-1b0b00b4.txt`, `tick-bench-head-only-hunger-on-off.txt`, `gate-full.txt`, `mutate-review-patch-e0227763.txt`, `tick-bench-main-e0227763.txt`, `gate-full-review-patch-e0227763.txt`, `mutate-review-patch-2-04a81172.txt`, `gate-full-review-patch-2-04a81172.txt`, `prototypes/strip-hunger-fields.patch`, `prototypes/rerun-rows.sh`
- `_bmad-output/implementation-artifacts/sprint-status.yaml`, this story file

## Change Log

| Date | Change |
|---|---|
| 2026-11-26 | Created (claude-opus-5-5) from epics.md 13.10, on `main` `0465969f`. Baseline bench line re-read live (Found B). Task 0 Q1–Q7 open for Wolf. |
| 2026-11-26 | Task 0 ruled by Wolf. Q1, Q2, Q3, Q5, Q6 (a). Q4 (a), widened: "they should find food and eat if there are some available". Q7 (a): "should dwarves just find food if nothing is in storage? Can be also later AI functionality". One food rule now covers every hungry dwarf: stored berries first, else the nearest unmarked ripe bush. Amended Q2, Q7, AC 1, 3, 6 (two `EatPlant` on one bush), 12, Tasks 2 and 10 (NEW `no-food.save` for the seat's misery half), and the Dev Notes. Self-restocking filed as #246 (route:undecided). |
| 2026-11-26 | Dev (claude-opus-5-5, Opus direct). Tasks 0–10 done: sim, validator, wire, both clients, instruments, bench, 42-row mutation table (all killed after one added test), 20 re-pointed older rows re-run (all killed), seat card. One deviation: meals are retired at the end of the tick (and after rect commands), not at its start, so no sim-written save can hold one the validator refuses. Task 11 (full gate) pending. |
| 2026-11-26 | Full gate `RUST_TEST_THREADS=1 scripts/gate.sh` GREEN at `1b0b00b4` (2,189 s, exit 0; pixel guards included: hunger in the fresh game moved none), `13-10-signoff/gate-full.txt`. Status → review. The seat sitting (AC 12) is Wolf's. |
| 2026-11-28 | Review patch pass (claude-opus-5-5, Opus direct, fresh session). All 8 `[Review][Patch]` items landed, `698e0e47`..`e0227763`: D1 (an arrival eats only once its walk-in ends), D2 (the tui refusal before the counts), the mid-meal mark (`retire_meals` ends a bush meal at a designation), HungerOn skips in `retire_meals` and `claim_jobs`, simd refusing a meal on a hunger-off world, the wire literal, the seat card, and the second deviation. Closure table under Review Findings. Mutation rows 43–48 all KILLED. AC 9 re-run: 256 +1.5% within floor (was +2.9% beyond). Full gate `RUST_TEST_THREADS=1 scripts/gate.sh` GREEN at `e0227763` (2,230 s, exit 0). AC 12 (the seat) is still open. |
| 2026-11-28 | Review patch pass 2 (claude-opus-5-5, Opus direct, fresh session). All 4 `[Review][Patch]` items landed, `efdaa19f`..`04a81172`: the tui counts are always shown (Wolf (b)), with none on a hunger-off world (simd sends neither flag, Wolf at the patch pass); a bush meal on a marked bush is refused at completion too (REWORK); the "never push a refusal off" wording; AC 9's on/off rows labelled pre-patch. The second deviation was dropped from the dev row. Mutation rows 36–38 and 48–51 KILLED. Full gate GREEN at `04a81172` (2,266 s, exit 0). AC 12 (the seat) is still open. |
| 2026-12-06 | Seat sitting (Wolf, `64d91dd4`): "Q1 well not really .. dwarves just move around recklessly with high speed Q2 yes... no need to file issues that were fixed". Q2 met. Q1 not met: the slump does not read, because a miserable dwarf with no job keeps roaming like an idle one and the no-food run is at fast4x. AC 12 stays open until Wolf rules the fix. No issues for the three round-1 run-found bugs (fixed before merge). |
| 2026-12-06 | Amendment 1 (Wolf "1 yes 2 yes"), Opus direct. `5faa6164`, `bbf3b779`: a jobless miserable dwarf stands still (`wander`); a miserable dwarf with no other food eats loose berries (their unclaimed haul job spent, none made while a meal names the item) or a forage-marked bush nobody is fetching (mark and forage job spent); `retire_meals` and simd's load check allow a miserable eater's loose meal, and simd refuses an item both eaten and hauled. Seven new tests (five sim-core, two simd live-Load). Mutation rows 52-66 new; rows 9, 10, 17, 24, 25 and 3-3's haul row re-pointed at the changed text; all 21 KILLED after two fixes: row 59's test had no pile, and row 9 had been inert since review patch 1's `retire_meals` backstop (its test now pins the look on the tick the mark lands). Live on the real daemon with `no-food.json`: 5 of 5 miserable, the dwarves in view held their cells across 14,866 ticks. Not covered by a test: a carried item named by a loose meal in a save; a channel mark over a bush for a miserable eater. AC 12 Q1 awaits the re-sit (card Run 3). |
| 2026-12-06 | Full gate `RUST_TEST_THREADS=1 scripts/gate.sh` GREEN at `419a0620` (2,262 s, exit 0; pixel guards and the release real-work scenario included). AC 12 Q1 still awaits the re-sit. |
| 2026-12-06 | Amendment 2 (Wolf "yes ascii is enough"), Opus direct, `3db66a66`: the gui roster opens each line with `:)` / `:|` / `:(` on a world that reports needs; a miserable dwarf's face and name are cold. One headless test, mutation rows 67-71 all KILLED. Full gate `RUST_TEST_THREADS=1 scripts/gate.sh` GREEN at `3db66a66` (2,266 s, exit 0). Not seen in a real window: the seat is the first look (card Q3). AC 12 Q1 and Q3 await the re-sit. |
| 2026-12-06 | Amendment 3 (Wolf: faces "color coded also .. green, yellow, red"), Opus direct: the roster faces are green, yellow and red; the miserable name stays cold. Rows 67-70, 72, 73 all KILLED. The colours are picked by eye from numbers, not seen in a window: the seat judges them (card Q3). |
| 2026-12-06 | Full gate `RUST_TEST_THREADS=1 scripts/gate.sh` GREEN at `c2c376dc` (2,310 s, exit 0). AC 12 Q1 and Q3 await the re-sit. |
| 2026-12-06 | Second sitting (Wolf, `46605747`): "yes now it's clear enough". Q3 met: the coloured faces read. Q1 (the slump with the dwarves standing) is not named in his words and stays open until he says. |
| 2026-12-06 | Wolf on Q1: "yes it is as readable as it can be without animations.. so yes I can accept the story done". AC 12 met: Q1, Q2 and Q3 all yes. Status → done. Last full gate GREEN at `c2c376dc`; only story and card text since. The merge of PR #247 is Wolf's. |
