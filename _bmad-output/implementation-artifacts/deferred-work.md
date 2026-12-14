# Deferred Work

Items surfaced by review that were real but not actionable at the time. Each entry
names where it came from and what should trigger revisiting it.

## Deferred from: code review of 5-2-one-mirror-two-clients (2026-08-11)

- **Duplicate entity/item ids silently collapse to last-one-wins** (`client-core/src/lib.rs:75-78`,
  `:101`, `:151-162`). Proven with a probe crate: a snapshot carrying two `Entity{id:5}` yields one
  entity, the first gone with no diagnostic; same for items, and for duplicates inside one delta.
  The mirror validates tile count and nothing else, so an id-reuse bug in `simd` would make a dwarf
  vanish from every client silently. **Why deferred, and this is the interesting part:** the obvious
  fix — a `DuplicateId` variant — is forbidden by AC9, which says the tile-count error is "the only
  error the crate defines". Not reachable today: sim ids are unique by construction. **Revisit
  trigger:** any story that makes the daemon allocate or recycle entity ids, or the first time a
  second producer feeds the mirror. Raised by the Blind Hunter.
- **`rect_is_valid` is a structural gate, not a dims gate** (`simd/src/main.rs:714-716`). A rect
  spanning the full `i32` range passes validation: a live probe sent
  `min:[-2147483648,0,3] max:[2147483647,0,3]` and designated an entire 128-tile map row in one
  command — no log, no rejection. Harmless today because `sim-core`'s unchanged clamp bounds the
  work, and this is AC11 exactly as written (it names `min.z != max.z` and `min > max`, nothing
  about dims). Recorded because "the daemon now validates rects" is easy to misread as bounds
  safety that in fact still lives entirely in `sim-core`, outside this story's diff. **Revisit
  trigger:** any story that removes or weakens `World::apply_command`'s clipping. Raised by the
  Edge Case Hunter.
- **Ascending `items()` order has no test that would fail if it flipped**
  (`client-core/tests/mirror.rs:82-85`). The only ordering assertion over items is a single-element
  list, so adding `.rev()` to `items()` would be killed by nothing — unlike the entity counterpart,
  which the mutation table covers. AC4 names items explicitly. Structurally safe today because
  `BTreeMap`. One-line fixture change plus a mutation entry when next in the file. Raised by the
  Acceptance Auditor.
- **A NOTE documenting a still-live limitation was deleted** (`tui/src/main.rs:255-258`). The removed
  comment said dims are assumed never to change between snapshots. `Mirror::apply_snapshot` does now
  replace dims, but `ViewState.camera` and `.z` are still not re-clamped against the new ones — the
  limitation survived, only its documentation went. Behaviour is identical to `main` and the render
  path bounds-checks everything, so a shrunken world renders blank rather than panicking.
  Comment-only regression. Raised by the Acceptance Auditor.
- **Pre-existing `simd` test flakes under parallel execution**
  (`serve.rs::more_haul_jobs_than_items_save_is_logged_and_the_daemon_keeps_ticking`). Failed with
  "daemon stderr closed unexpectedly" at default parallelism, passed in isolation. No rect
  involvement — unrelated to this diff. **Two candidate causes, and they are not distinguishable
  from here:** the project's known target-lock/resource contention trap, or contamination from a
  sibling review layer that ran `pkill -x simd` (self-disclosed by the Feature Auditor, and it
  signals by process name, so it could have killed another layer's daemon). Recorded so a future
  green-gate claim showing red here is not mistaken for a 5.2 regression. **Revisit trigger:** if it
  reproduces outside a concurrent review. Raised by the Edge Case Hunter.
- **AC17's "equals a hand-written expected mirror" is unmeetable as worded**
  (`client-core/tests/mirror.rs:45-143`). `Mirror` derives `PartialEq` but all fields are private, so
  an integration test cannot construct an expected value; the AC is met by 34 field-by-field accessor
  assertions instead. The evidence is real — the ordering mutant died via this file. A literal
  `Mirror == Mirror` would also compare the transient `changes` field, which is probably not the
  intent. AC phrasing to correct at the next story, not a code defect. Raised by the Feature Auditor.

## Deferred from: story 5.2

- `client-core::Mirror::previous_entity()` and `changes()` have no live caller yet. Their
  decision surface is headlessly tested; Story 5.3 is the wiring story for gui reconciliation
  and AD-15 interpolation.
- **`changes()` IS DELTA-ONLY, AND 5.3 MUST READ THIS BEFORE WRITING A RECONCILER.** Wolf's ruling
  at 5.2's review (2026-08-11): keep the current shape, document the contract. After
  `apply_snapshot`, `changes()` reports **empty** — no spawned, no despawned, no changed, no dirty
  tiles — even for entities the snapshot carries (pinned by `client-core/tests/mirror.rs:139-142`).
  A gui reconciler driven naively by `changes()` will therefore create **nothing** for a world it
  just received in full: an empty Bevy window beside a correctly-rendering TUI, on every reconnect
  and every `Load`. **A snapshot means "rebuild everything from `entities()`/`items()`/`tile()`",
  and the only signal that one arrived is that `previous_entity()` returns `None` for every id** —
  AD-15's "absence is the signal", which costs a full scan to detect. Second half of the same
  contract: an out-of-bounds dirty tile in a delta is skipped *and* omitted from `changes().tiles`
  (`client-core/src/lib.rs:68-73`), so a client repainting only `changes().tiles` diverges silently
  from one repainting everything. The skip is deliberate and specified (Task 2, "skipped, not an
  error"); the silent omission from `changes()` is what 5.3 must not build on. Rejected at review:
  populating `spawned` with every id on a snapshot (asymmetric with tiles), and populating
  `tiles` with every position (a ~6MB `Vec<[i32;3]>` per snapshot on the shipped 128×128×32 world,
  for a consumer that does not exist yet). Raised by the Feature Auditor and the Acceptance Auditor.

## Deferred from: code review of 1-1-a-seeded-frozen-world-exists (2026-08-02)

- **A spawn that ignores the RNG draw is not detected by the test suite**
  (`crates/sim-core/src/lib.rs:166`). Replacing `rng.random_range(0..candidates.len())`
  with a constant index still passes all six tests, including the strengthened
  cross-seed dwarf-position assertion — because the candidate list is itself
  terrain-derived and therefore seed-dependent, so positions still differ between
  seeds. Left open deliberately: it violates no AC (AC7 requires distinct positions,
  valid tiles and allocator-issued ids; AC8/AC9 still hold) and contradicts only the
  task wording "positions chosen from the worldgen stream". Closing it requires
  asserting scan-order properties — either duplicating production candidate logic in
  the test or a brittle clustering heuristic — both worse than the gap under the
  project's simplicity policy. **Revisit if** spawn placement becomes
  gameplay-relevant (embark-site selection), which would give it a real AC to test
  against.

- **Single RNG stream couples dwarf positions to terrain's exact draw count**
  (`crates/sim-core/src/lib.rs:79-91`). One `ChaCha8Rng` is threaded sequentially
  through `height_field` → `layered_terrain` → `spawn_dwarves`. `layered_terrain`
  consumes exactly `dims.x * dims.y` bool draws before the spawn code reads a single
  value, so any later change to surface-material selection (a third material, a
  skipped draw for ramp columns) silently relocates all five dwarves and invalidates
  every recorded scenario baseline and save file — with no test failing to explain
  why. Story 1.1 mandated the single `STREAM_WORLDGEN` stream, so the code is
  compliant. AD-7's "purpose-named streams" is the relevant architectural decision.
  **RESOLVED — scheduled into Story 2.2 (AC2, AC3), Wolf's call 2026-08-03**: spawn draws from
  its own `STREAM_SPAWN`, and the five positions for seed 42 are pinned as literals so a future
  terrain-draw change cannot move them silently. Rationale: without the split, a pinned test
  degrades into pasting over new values whenever terrain changes, which trains the signal away;
  and 2.4's `SaveState` baselines make the fix costlier from then on. Evidence is inverted
  sabotage — an extra `layered_terrain` draw must leave the pinned test green.
  ~~**Revisit at Story 2.4**, when `SaveState` must persist RNG stream state.~~
  ~~**CORRECTED 2026-08-03 (Epic 2 dependency sweep): revisit at Story 2.2, not 2.4.**~~
  AD-7 names two purpose-named streams — worldgen and **wander** — and the wander stream
  is born in 2.2. Further, `World` retains no RNG state at all today: the `ChaCha8Rng` is
  a local inside `generate()` and is dropped when it returns [crates/sim-core/src/lib.rs:95].
  So 2.2 must both split the streams and persist them on `World`; 2.4 only serializes what
  2.2 creates. Acting at 2.4 would mean recording save baselines against a stream layout
  that 2.2 had already invalidated.

- **Spawn distribution is biased toward the map border**
  (`crates/sim-core/src/lib.rs:143-153`). `is_flat` filters out-of-bounds neighbours
  before `.all()`, so a corner column is judged on 2 neighbours while an interior
  column is judged on 4 — border columns are systematically likelier to qualify.
  Observed: seed 0 spawns a dwarf at `Pos { x: 0, y: 26, z: 20 }`, hard against the
  wall. No AC requires interior spawning, so this is an unintended distribution
  rather than a defect. **Revisit if** dwarf starting position becomes
  gameplay-relevant, or when a real embark-site rule replaces the placeholder.
  **CLOSED in Story 5.1:** the real embark-site rule now selects the nearest qualifying
  central 7x7 flat clearing, and all five seeded spawn draws are restricted to it.

- **Story artifacts reference planning docs that are untracked**
  (`_bmad-output/implementation-artifacts/1-1-a-seeded-frozen-world-exists.md`
  References section). The story cites `_bmad-output/planning-artifacts/epics.md`,
  the architecture spine, the PRD, the implementation-readiness report, and
  `docs/architecture.md` — all currently untracked in git. This branch commits the
  artifact while leaving every dependency uncommitted, so a fresh clone gets a story
  whose evidence chain dangles. Pre-existing repo hygiene, not caused by this story.
  **Revisit when** Wolf decides what of `_bmad-output/` belongs in version control.

## Deferred from: code review of story 1-3-behold-the-frozen-world (2026-08-03)

- **A panic in the interactive loop is invisible.** The panic hook prints to stderr while the
  alternate screen is still active; `TerminalGuard::drop` then issues `LeaveAlternateScreen`, which
  restores the primary buffer and wipes the message. Observed behaviour is "the client vanished, no
  error" [crates/tui/src/main.rs:20-27,82].
- **No SIGTERM/SIGHUP handling.** `TerminalGuard` runs only on return or unwind, so a killed client
  leaves the terminal in raw mode and the alternate screen, requiring `reset`
  [crates/tui/src/main.rs:26-35].
- ~~**AC11's 100×40 fallback is unreachable on Linux.**~~ **RESOLVED 2026-08-03** (at 2.2 story
  creation, per the retro item "fix it at the next TUI story"). crossterm's `terminal::size()`
  shells out to `tput cols`/`tput lines` before returning `Err`, so the fallback cannot fire while
  `tput` is on PATH; a no-TTY frame renders at whatever terminfo guesses (verified: 80×24 = 1920
  cells). Side effect: two forked `tput` processes per `--frame` run. This was a spec-accuracy
  issue in the AC text, not a code defect: story 1.3's AC11 now states that the frame renders at
  the reported size and falls back to 100×40 only on an error or a zero dimension, which is what
  `frame_size` does [crates/tui/src/main.rs:214-219]. No code changed.

## Deferred from: code review of story 2-1-the-world-runs-on-its-own-clock (2026-08-03)

- **The status line outgrows an 80-column terminal as the tick counter gains digits.** `view.rs`
  now prepends `"tick {}  "`, taking the status row from 69 to 78 columns at `tick 87`. Truncation
  is a silent `(0..w).zip(status.chars())`, so at `tick 1000000` (~28 h of uptime at 10 Hz) the row
  reaches 84 columns and pushes `q quit` off screen. Graceful, not a panic. **Revisit when** the
  next TUI story touches the status line. (The AC11 spec-text item it was once paired with is
  closed; 2.2 colors dwarves by state and deliberately leaves the status line alone, so this
  stays open) [crates/tui/src/view.rs:131-147].
- **The dirty-tile path is inert in production.** `set_tile` has zero production callers — every
  call site is a test — so the schedule's one system touches only `Tick` and `Delta.tiles` is `[]`
  on every real tick (confirmed on a live wire dump: four consecutive deltas, `tiles=[]` each
  time). This is the story's explicit, recorded decision: build the AD-8 mechanism now, prove it
  with AC4's direct test, first real producer arrives with the dig. **Revisit at Story 3.2** —
  which is the first time a `TileChange` crosses the wire for real, and the first time this
  plumbing is exercised end to end. Do not read AC6 as evidence that tile streaming has been
  proven [crates/sim-core/src/lib.rs:169-178].
  **SCHEDULED into Story 3.2 (2026-08-06).** Its dig and channel jobs are the first production
  callers of `set_tile`, and AC12's task carries the live-daemon test that finally reads a delta with
  a non-empty `tiles` off a real socket. Until that test is green, this item stays open.
  **CLOSED by Story 3.2 (2026-08-06):** dig/channel now call `set_tile`, and the bounded live-daemon
  test observes a single real delta carrying both non-empty `tiles` and non-empty `items`.

## Deferred from: code review of story 2-2-dwarves-wander-the-frost (2026-08-03)

- **`NO_COLOR` silently deletes the entire visual feature this story shipped.** crossterm gates
  every colour sequence on the `NO_COLOR` env var, and colour is 2.2's *only* signal for job
  state — there is no glyph, brightness or marker fallback. With it set, an idle dwarf and a
  walking dwarf render as the identical uncolourised `☺` and nothing in the client says the
  distinction has been dropped. This devpod sets `NO_COLOR=1` by default, which already made one
  round of the dev agent's own colour evidence vacuous until it was rerun with the var unset —
  so the trap has bitten once. **Not** patched here: a fallback glyph is a design change beyond
  this story, and "24-bit truecolor from the start, colour as data" is a recorded stack decision
  in `docs/technical-preferences.md` rather than an oversight. **Revisit when** a story adds a
  second state signal or the first accessibility pass.
  **Partly closed the same day, before story 2.3.** The *evidence* half is fixed: `tui --frames N`
  now checks `NO_COLOR` itself (mirroring crossterm's rule — set and non-empty) and warns on
  stderr that the capture cannot evidence job-state colours, so a colourless capture can no longer
  be mistaken for proof that the colours work. Two tests drive the real binary — one asserts a
  walking dwarf reaches the capture wearing `38;2;214;154;78`, the other asserts the warning
  appears when colour is suppressed — and both have mutations in the 2.2 set. What remains
  deferred is the *product* half: a player who runs with `NO_COLOR` set still gets no state signal
  at all, because there is no glyph or brightness fallback. That is a design change and still
  belongs to a later story [crates/tui/src/main.rs, crates/tui/src/frame.rs:50-60].

## Deferred from: code review of story 2.3 (2026-08-04)

- ~~**Partial line at EOF is misreported as a 64 KB overflow.**~~ **RESOLVED in Story 3.1
  (2026-08-05).** `read_inbound` now distinguishes a short EOF-terminated partial line from a
  line that reaches `MAX_LINE_BYTES`; the former is reported as an unterminated partial line and
  only the latter as an overflow. A focused daemon test pins the distinction. Previously,
  `read_inbound` treated *any*
  `read_until` result not ending in `\n` as having hit `MAX_LINE_BYTES`, so a client that sends
  a truncated command and closes is logged as `client line exceeded 65536 bytes; closing
  connection`. Proved live with 24 bytes + FIN. A real flood and a benign mid-command
  disconnect are therefore indistinguishable in the logs — an observability defect in a project
  whose recurring failure class is false evidence. The correct pattern already exists in this
  repo: `crates/tui/src/main.rs:366` splits the two cases on `bytes as u64 >= MAX_*`. **Not**
  patched here: it is pre-existing 1.2 code and CLAUDE.md rule 3 forbids improving adjacent code
  that this story did not break. **Revisit when** a story next touches `read_inbound` — 3.1 adds
  world-mutating commands and will [crates/simd/src/main.rs:270].

- **A terminal persistently reporting 0×0 renders nothing forever, with no diagnostic.** The
  startup-0×0 case is already handled and documented — the render guard re-queries the size
  rather than trusting the startup reading. What remains is that nothing ever *reports* the
  condition: keypresses still reach the daemon and the daemon still obeys them, but the screen
  stays blank, which a user reports as "the client is broken". Hit live by a review layer
  driving the TUI under `script` with redirected output. **Revisit when** the first
  accessibility/robustness pass lands, or alongside the still-open `NO_COLOR` product-half item
  above — both are the same shape: the client silently drops its only output channel
  [crates/tui/src/main.rs:240-251].

- **Fast mode shrinks the client-queue slack fivefold.** `CLIENT_QUEUE` is 16 messages, which is
  ~1.6 s of buffer at the 100 ms tick but only ~320 ms at the 20 ms fast tick. A terminal that
  reads slowly is markedly likelier to hit the bounded-queue eviction path while the session is
  fast-forwarding — precisely when the operator is least likely to be watching that terminal.
  Not a defect in 2.3: the eviction path is 1.2's and is working as designed. **Revisit when**
  eviction is observed in practice, or when a story adds reconnect (deliberately out of scope
  through Epic 2) [crates/simd/src/main.rs:22].

- ~~**Stale-speed compose trap in the TUI keymap (owner: Story 3.1).**~~ **RESOLVED in Story 3.1
  (2026-08-05).** The client now updates its local speed optimistically when it emits a speed
  command, so consecutive keys compose from the intended local value; every authoritative wire
  update overwrites that prediction. A mapping test and mutation pin both halves. Previously,
  speed for the next command
  is read from the last delta, never from an optimistic local value. Two *different* keys pressed
  inside one 100 ms round-trip therefore compose against the same stale baseline and settle on a
  speed neither implies: at `Normal`, `+` sends `SetSpeed{Fast}` and `-` sends `SetSpeed{Paused}`,
  and the daemon's last-write-wins drain lands on **Paused**. Because speed is a single shared
  value broadcast to every client, one operator's fumbled double-tap silently pauses the session
  for every watching terminal, with no error and no indication why. Found independently by three
  review layers at 2.3 and reproduced both in isolation and against a live daemon. **Not** patched
  at 2.3: the fix is optimistic client-side speed, which 2.3's scope guardrails and AD-4
  explicitly forbid; Wolf's call at review was to accept it now with an accurate `// NOTE:`.
  **Revisit at Story 3.1**, which already owns the pause/command-consumption split and is the
  natural home for client-side command state [crates/tui/src/view.rs:180-195].

## Deferred from: code review of 2-4-the-world-endures (2026-08-04)

- ~~**No in-UI affordance for `Command::Quit` (owner: Story 3.1).**~~ **RESOLVED in Story 3.1
  (2026-08-05).** The normal-mode hint now says `q quit client`, making the shared-daemon lifetime
  explicit without adding the deliberately forbidden daemon-shutdown key. The wire command, the daemon arm
  and the clean shutdown all work — `quit` logs `shutting down on client quit`, exits 0, and every
  connected client sees EOF. But nothing in the shipped client can send it: AC9 deliberately forbids
  a client quit key, because a shared daemon must not die from one viewer's keypress. The result is
  that the status line advertises only `q quit`, `q` closes the client while the daemon keeps
  ticking, and the only way to stop the daemon is a raw TCP client (the story's own Verification
  section uses `nc`). Spec-sanctioned, so not patched at 2.4. **Revisit at Story 3.1**, which owns
  FR21's hint bar and is the natural place to either surface a shutdown affordance or state plainly
  that the daemon outlives the client [crates/tui/src/view.rs:222].

- **`MAX_SAVE_BYTES` and `Dims::DEFAULT` are not tied together.** The read cap and the write refusal
  share one constant, so those two cannot diverge by edit — but neither is connected to world size.
  The live save is 6,910,452 bytes against a 16,777,216-byte cap: 2.4x headroom. Grow the default
  world past roughly that factor and `save_world` starts refusing every save while still logging,
  so the fortress silently stops being savable. The suite does catch it —
  `saved_file_decodes_as_a_save_state` fails with `saved file must exist` — but that message points
  at the wrong thing entirely, so whoever bumps `Dims::DEFAULT` will not learn why. **Revisit when a
  story changes world dimensions**; the cheap fix is one assertion tying the default world's encoded
  size to the cap [crates/simd/src/main.rs:24].

  **UPDATE — this fired at Story 3.1 (2026-08-05), by the other route.** Not a dims change: 3.1
  added *state*. Designations clip to the whole world, so a legal command produced a 23.2 MB save
  against the 16 MB cap and the world became unsaveable. The cap was raised to 64 MB (matching the
  client's `MAX_SNAPSHOT_BYTES`) at 3.1's review. **The underlying defect is unchanged and still
  open:** the cap is a hand-picked constant, not derived from the largest legal world, so the next
  story that adds per-tile state can silently re-break it. The prediction above was right about the
  mechanism and wrong only about which input would grow.

## Deferred from: code review of 3-1-give-the-order (2026-08-05)

- **AD-8's full-resend makes designation volume a wire amplifier.** Every delta carries *every*
  designation, so cost scales with total marks rather than with what changed. Measured live at
  3.1's review: one designate command clipping to the whole world (128x128x32 = 524,288 marks) takes
  a delta from 378 bytes to **16,761,209 bytes**, sustained at **34.7 MB/s** (11 deltas in 5.3 s) to
  every connected client, with no recovery short of a daemon restart. Reachable from the shipped
  client, not only a hostile one: the TUI clamps a rect to a single z-level (16,384 marks, ~5 MB/s),
  so 32 ordinary designate commands reach the full volume. Deliberately not fixed at 3.1 — every
  candidate fix either changes AD-8's full-resend contract (absence means deletion) or invents a
  game rule bounding how much may be designated, and both are architecture calls rather than
  patches. **Owner: Story 3.2**, which adds the job market on top of designations and must revisit
  this area regardless; it will make marks more numerous, not fewer. Note the interaction already
  closed: the save half of this same root cause hard-failed and was fixed by raising the cap above
  [crates/simd/src/bridge.rs:74-92, crates/sim-core/src/lib.rs:445-470].

  **SCHEDULED into Story 3.2 (Wolf's ruling, 2026-08-06), not re-deferred.** The fix is a
  deterministic `MAX_DESIGNATIONS = 4096` cap inside `apply_command`, which bounds the worst-case
  delta at roughly 131 KB rather than 16.8 MB. Chosen over delta-encoding designations, which would
  have broken AD-8's "absence is deletion" full-resend contract for one section and made a client
  resync bug silent; and over a third deferral. Two things to read carefully. (1) The cap is a *game
  rule* about how much may be marked, and it lives in `sim-core` precisely so it is deterministic —
  a cap applied in `simd` would not survive the scenario harness. (2) 3.2's diggability filter does
  most of the work independently: a `Dig` mark is recorded only on `Solid` tiles and a `Channel` mark
  only where `is_standable` holds, so a surface rect that used to mark every tile now marks almost
  none. The cap is what bounds the remaining case, a rect through solid rock.
  **CLOSED by Story 3.2 (2026-08-06):** `apply_command` enforces the deterministic 4,096-mark cap
  and the kind-specific diggability filter described above.

## Deferred from: code review of 3-2-the-dig (2026-08-06)

Four layers ran, all completed — no coverage holes. Each item carries its originating LAYER and
SEVERITY. Every item below is LOW; HIGH/MED went to patch or to Wolf as a decision.

- **A Channel job is permanently orphaned when an independent Dig removes its support**
  [`crates/sim-core/src/lib.rs:463-469`] — LAYER: edge-case-hunter. SEVERITY: med.
  **Wolf's ruling, 2026-08-06: leave as specified. No code change.** Designate a channel at `P`
  (needs `is_standable(P)`, so `P.z-1` is `Solid`), then separately designate a dig at `P.z-1` —
  independently valid, it is solid. If the dig lands first, `is_standable(P)` is false forever,
  `work_positions` returns the empty set, and no dwarf can ever take the job. Live-verified over
  500 ticks: `jobs().len()` pinned at 1, `retry_after` climbing to 602, never converting to `Ramp`.
  WHY THIS IS NOT A DEFECT: AC11 deliberately specifies "the job stays in the market and is retried,
  never dropped (FR8)". The retry is nearly free — `astar_with_budget` early-returns on an empty
  goal set *before* spending any node budget — so there is no starvation and no performance cost.
  The designation mark stays visible on screen and `x` cancels it, so the player is not without a
  signal. REVISIT only if it actually bites in play. If it ever is addressed, note that "permanently
  unwinnable" is not trivially decidable: a channel target can become standable again if the tile
  below is refilled, and nothing in phase one refills terrain — but that is an assumption about
  today's rules, not an invariant.

- **`jobs.next_id += 1` is a plain add** [`crates/sim-core/src/lib.rs:176`] — LAYER:
  edge-case-hunter. Every neighbouring tick/id computation added by the same story uses
  `saturating_add` (`created_tick.saturating_add`, `tick.saturating_add(RETRY_COOLDOWN)`), which
  makes this one look like an oversight rather than a choice. In debug it panics on overflow; in
  release it wraps to 0, and because `Jobs::insert`'s uniqueness check only looks at *live* jobs, a
  wrapped id could silently reuse a long-completed `JobId`. Deferred because it needs ~4 billion
  lifetime job creations to reach — but note `simd`'s `load_world` already rejects an exhausted
  `next_job_id` on load, so the guard exists on one side only. One-line fix when next in this
  function.
  **CLOSED at Story 3.3 (2026-08-07).** The second allocation site arrived, so the increment became
  one `Jobs::next_job_id()` using `saturating_add`, shared by `create_jobs` and `create_haul_jobs`.
  Pinned by `next_job_id_counts_up_and_saturates_at_the_maximum` and by a `wrapping_add` mutation.

- **The AD-12 seam promised to Story 3.3 is heavier than planned** — LAYER: acceptance-auditor.
  The guardrail says 3.3 adds `Haul` "as a variant plus its execution system and **must not touch
  claiming logic**". Because `claim_jobs` now computes work positions, runs A* and spends a shared
  per-tick node budget, a `Haul` variant will require both `work_positions` and the claim-time
  search to understand hauling. Not an AC violation and not a defect — but the seam is no longer
  purely `JobKind`, and 3.3's planning should budget for it rather than discover it.

- **Crowd counting and crowd drawing use different entity filters** [`crates/tui/src/view.rs`] —
  LAYER: acceptance-auditor. `dwarf_counts` counts only `EntityKind::Dwarf`, but the draw loop
  applies `crowd_cell()` to *any* entity that lands on a crowded screen index. Harmless today
  because dwarf is the only `EntityKind`, and AC14 only speaks about dwarves. It becomes a silent
  visual defect the moment a second entity kind reaches the wire — which is the same failure shape
  as the 2.2 defect AC14 exists to fix.
  **CLOSED at Story 3.3 (2026-08-07).** The cell contention rule was rewritten for the carrier
  glyph, and both loops now filter on `EntityKind::Dwarf`; the stone count is built in the very pass
  that draws the stones, so count and draw cannot disagree about screen position or level either. A
  `// NOTE:` records that a second entity kind must decide its own contention rule. Pinned by a
  wrong-z stone case and by a "counting and drawing use different filters" mutation.

- **The daemon test lock lengthens the gate** [`crates/simd/tests/serve.rs`] — LAYER:
  acceptance-auditor. A new `static DAEMON_TEST_LOCK` serializes *every* daemon test in the file and
  `read_delta_with_speed`'s retry budget went 5 to 50. It was added for a real reason — dozens of
  concurrent daemon processes competing on timing assertions — and no guardrail forbids it. But it
  serializes tests this story never touched and changes their failure mode, so a future flaky-gate
  investigation should know it is here. Revisit if gate wall-clock becomes a problem.

## Deferred from: code review of 3-3-the-haul-and-the-skeleton-walks (2026-08-07)

Only ONE of four review layers reported: the Acceptance Auditor. Blind Hunter, Edge Case Hunter and
Feature Auditor were killed at the 20-minute time-box having produced nothing, so the adversarial,
edge-case and does-it-actually-work territories of this story are UNREVIEWED. Read the short list
below as "what one layer found", not as "what is wrong with 3.3".

- **Haul jobs are no longer bounded by `MAX_DESIGNATIONS`** [`crates/simd/src/main.rs:317-329`] —
  LAYER: acceptance-auditor. Before 3.3, `save.jobs.len() > MAX_DESIGNATIONS` rejected the whole
  save; now that cap applies to tile jobs only, and haul jobs are bounded by `save.items.len()`,
  which nothing caps but `MAX_SAVE_BYTES` (64 MB). WHY IT IS NOT A DEFECT: capping haul jobs at 4096
  would refuse a *legitimate* late-game save — designations are consumed as tiles are dug while
  stones accumulate, so a long game can hold far more than 4096 stones, and AC12 deliberately
  specifies the item-count bound instead. The exposure is a local, operator-written file bounded at
  64 MB. **Revisit if** a save ever carries enough items that `from_save` or a tick becomes slow
  enough to measure, or if saves ever arrive from anywhere but the local operator.

- **The entity draw loop skips any non-`Dwarf` `EntityKind`** [`crates/tui/src/view.rs:193`] —
  LAYER: acceptance-auditor. Story 3.3 closed the older "counting and drawing use different filters"
  item by making BOTH filter on `EntityKind::Dwarf`, which is strictly better today (they can no
  longer disagree) but converts the old defect into a narrower one: a second entity kind would not be
  drawn at all rather than being drawn with the wrong glyph. Behaviour-identical while
  `protocol::EntityKind` has one variant, and the code carries a `// NOTE:` saying a second kind must
  decide its own contention rule. **Revisit when** a second `EntityKind` reaches the wire — that
  story owns the rule, and this is where it lands.
  **CLOSED in Story 5.1:** fixed emitters draw in their own pass above items and below dwarves;
  only dwarves participate in crowd/carrier contention and the status count.

- **`glyph_positions` records only the first occurrence of a glyph per line**
  [`crates/tui/tests/client.rs:2154`] — LAYER: acceptance-auditor. Sound for the one-stone haul stub,
  where "all early `*` are at the source column" is a valid derivation. It would not notice a SECOND
  stone glyph appearing on the same row. **Revisit when** a capture stub grows a second item, which
  is likely the first multi-stone TUI story.

- **Placing a stockpile on solid rock is a silent no-op** [`crates/sim-core/src/lib.rs`,
  `SimCommand::PlaceStockpile`] — LAYER: feature-auditor (story 3.3 review). The command filters to
  standable tiles, so a rect entirely in rock adds zero zones and the player is told nothing — no
  mark, no message, no refusal. The auditor hit this for real: aiming one z level low produced a
  capture with zero of every glyph and exit 0, which is indistinguishable from "hauling is broken".
  Pre-existing since 3.1. **CLOSED in Story 12.1:** an all-invalid stockpile now returns a typed
  refusal in the next broadcast delta, shown by both clients. The dig twin (a dig rect hitting
  nothing diggable) remains open.

- **The client's opening camera z is nondeterministic** [`crates/tui/src/view.rs`, `initial`] —
  LAYER: feature-auditor (story 3.3 review). `initial` takes z from `snapshot.entities.first()`, i.e.
  dwarf 0, who wanders and settles wherever work took it. Two clients connecting to the same daemon
  minutes apart therefore open on different levels, which makes every `--key` capture recipe in this
  project fragile: the same key sequence aims at a different z depending on when it is run. This cost
  a false "the feature does not work" reading during 3.3's review. **Revisit when** the next TUI story
  touches the camera; the options are an explicit `--z` flag, opening on the level with the most
  standable ground, or documenting that every scripted capture must range-check its own glyphs first.

- **Two dig designations never completed across ~38k ticks** — LAYER: feature-auditor (story 3.3
  review). Observed in a live run: `×` flat at 2 marks while everything else progressed. Most likely
  the known unreachable-target class (a tile with no standable work position), which 3.2 ruled is
  retried forever rather than dropped, but it was not chased. **Revisit if** a player ever reports
  designations that never clear, or alongside the channel-orphan item above.
  **Chased in 12.3 (2026-10-01):** most likely the ramp-shielded empty-goal class — hill tiles at
  the dig's z behind a strip of `Ramp` tiles, whose same-z `Dig` work positions are empty, so the
  job is retried forever at no cost (`scripts/task6-designate.py` drains 79 -> 50 the same way).
  Wolf ruled it **leave as FR8** (12.3 question 1). The other never-clear class, digs with
  non-empty but unreachable work positions (tree crowns), starved the whole job market (#132); 12.3
  fixed the STARVATION only. The crown marks themselves still never clear: they stay designated and
  retried under FR8 until 12.7 stops dig taking tree tiles.

- **The glyph client may be near its visual ceiling** — LAYER: Wolf, at 3.3's AC17 sign-off
  (2026-08-07). Verdict on the finished haul loop: "looks ok for 2d tui game atm ... not sure how much
  more visually pleased it could be without designing own font or something". This is not a defect and
  not a request: it is the standing judgement that further investment in the 2D presentation has low
  expected return, and that FR23's icy-grim-identity-in-motion question is better answered by the depth
  view than by more work on glyphs and truecolor. **Revisit at epic 4, specifically story 4.1b** (`4-1b-dwarves-in-depth` — the 4.1 split of 2026-08-08 put the FR23 verdict on the creatures story, not the renderer)
  — and note the implication for scope: a custom font or a tileset is the alternative lever, and
  neither is in milestone 1. Treat "make the TUI prettier" stories as needing an explicit case against
  this entry.

## Deferred from: code review of 4-1a-behold-the-fortress-in-depth (2026-08-08)

- **Camera inside solid rock renders a featureless full-screen `█` with no cue why**
  [crates/tui/src/raycast.rs:174-207]. The camera's own voxel is tested on iteration 0, so a solid
  camera tile returns `distance 0.0` → band 0 for every ray: `tui --z 5 --frames 2 --key v` gives a
  map-area histogram of exactly `[('█', 1760)]`. The spec pre-declares this "a legitimate picture,
  not a bug", and for captures AC12's two-distinct-bands check is the guard. But it is reachable in
  ordinary play — `<`, `<`, `v` — and a player then sees a screen indistinguishable from a crashed
  renderer, with neither the status line nor the hint saying "you are inside rock". Raised by the
  Feature Auditor.
- **`shade()` has no direct test and `percent = 0` is never exercised anywhere**
  [crates/tui/src/palette.rs:151-159]. The new public cross-module home of the "scale colour toward
  black" formula is reached only via `dim()` (which early-returns at depth 0, never touching
  `shade`) and via `raycast.rs`'s tests at 100/80/62/46. Its lower boundary and identity case are
  unverified in the module that owns it. Raised by the Edge Case Hunter.
- **Partial-clamp corner untested** [crates/tui/src/view.rs:563-567]. The only new edge-clamp test
  sits the camera in a full corner of a 4×4 world so both axes clamp together. No test covers one
  axis already at its bound while the other moves freely (e.g. `dims 4×4`, heading `se`, start
  `(3,1)` → expect `(3,2)`). Correct by construction — the two `.clamp()` calls are independent —
  so this is a coverage gap, not a defect. Raised by the Edge Case Hunter.
- **`simd` serve suite flakes under heavy concurrent load** [crates/simd/tests/serve.rs:148].
  `two_haul_jobs_on_one_item_save_is_logged_and_the_daemon_keeps_ticking` failed twice with
  `snapshot line must match the protocol: Error("EOF while parsing a value")` while four review
  layers were running cargo concurrently, and passed 3/3 in isolation (0.71s each); the full gate is
  GREEN on a quiet machine. EOF means the daemon *closed the socket*, not that it was slow, so this
  is not a plain timeout. Pre-existing and entirely outside 4.1a's diff (which never leaves
  `crates/tui`), but it matters to process: the review workflow mandates four concurrent
  cargo-running layers, so this will keep firing and will keep looking like a story defect.
  Not port contention — `Daemon::spawn` passes `0` and lets the OS assign. Raised by the orchestrator.
- **SPEC premise false: "this devpod sets `NO_COLOR=1`"** (story 4.1a Key decisions). `NO_COLOR` is
  unset here (`COLORTERM=truecolor`); both hunters independently found this and had to force it to
  test the glyph-ramp claim. The design conclusion survives — the ramp does carry geometry with
  colour stripped, verified live both ways — but two things follow: the reasoning rests on a false
  premise, and the stale `NO_COLOR` warning at `main.rs:382-388` never fires in this devpod, which is
  why nobody noticed it had gone out of date. Raised by the Edge Case and Feature Auditors.

## Deferred from: code review of story-5.1 (2026-08-10)

- **`bridge::entity_kind` panics on `LightKind::Lantern`, and the only guard lives in another crate**
  [crates/simd/src/bridge.rs:144-157]. `entity_kind` runs on the daemon's main thread inside the
  tick loop (`simd/src/main.rs:142,189,209`) with no `catch_unwind` anywhere in `simd`, so the panic
  would take down the whole process and disconnect every client, not fail one request. Today it is
  genuinely unreachable and correctly guarded — but the guard is `simd::load_world_from`
  (`main.rs:501-504`), which only covers the save-load path, while `World::emitters()` and
  `World::from_save` in `sim-core` accept `Lantern` without complaint. The invariant is enforced by
  convention across a crate boundary, not by a type. Note `light_kind()` maps `Lantern` correctly;
  only the `kind` field panics, which is easy to miss on inspection. NOT patched because there is no
  correct wire mapping to give it: `protocol` has no `EntityKind::Lantern`, and adding one would
  breach AC12's "exactly this and nothing else". **Revisit trigger: FR29 (moving lights), which is
  first on the M2 cut list and is the story that makes `Lantern` live.** Raised independently by the
  Edge Case Hunter and the Acceptance Auditor.
- **The emitter test oracle copies production's `unreachable!()` arms instead of decoding
  independently** [crates/simd/src/bridge.rs:399-409]. `snapshot_and_delta_carry_the_same_emitters`
  builds its "expected" values with `LightKind::Lantern => unreachable!(...)` twice — textually the
  same arms as production `entity_kind`/`light_kind`. This same file documents the opposite
  discipline for another bridge: `expected_job_state` (`bridge.rs:232-239`) hand-decodes wire
  strings "rather than repeating the production match — a second copy of the same arms would pass
  even when the author got a mapping wrong." For the `Lantern` case the test can therefore never
  produce a useful assertion diff; it would crash with production's own message. Raised by the Edge
  Case Hunter.
- **Two emitters on one cell render with silent last-write-wins** [crates/tui/src/view.rs:218-227].
  The emitter draw pass has no per-cell counting comparable to `item_counts` (`view.rs:210-216`) or
  `dwarf_counts` (`view.rs:231-238`); a second emitter on the same tile overwrites the first with no
  visual signal that anything is hidden. Unreachable from worldgen today — `camp_emitters` places
  all five at distinct positions — so this is reasoned from the code, not demonstrated. Revisit if
  emitter placement ever becomes data-driven or a hand-crafted save can reach the renderer. Raised
  by the Edge Case Hunter.
- **`opening_z` counts tree foliage as standable ground** [crates/tui/src/view.rs:111-113]. The
  condition matches `Tile::Solid(_)` uniformly, so a tree canopy is indistinguishable from a rock
  floor for the opening-level heuristic. Measured against the live daemon: at the winning level
  (z 19) 684 of 1638 tiles counted as standable are canopy, not ground. Excluding tree materials
  still picks z 19 on the shipped seed (954 vs 908 next-best), so there is no behaviour change
  today. **Coupled to the decision item in story 5.1's Review Findings** — if `opening_z` is
  reworked to find the camp, this belongs in the same edit. Raised by the Edge Case Hunter.
- **The camp/tree code carries an undocumented `dims.x, dims.y >= 2*CAMP_RADIUS+1` precondition**
  [crates/sim-core/src/worldgen.rs:144,177; crates/sim-core/src/lib.rs:1516-1517]. `dims.y - radius`
  on a map smaller than 7 wraps in release (overflow-checks off) and the subsequent `heights[...]`
  index panics with `index out of bounds: the len is 4 but the index is 9`, not the intended
  `.expect("worldgen requires one 7x7 flat camp clearing")` at `worldgen.rs:158`; a debug build
  panics earlier with "attempt to subtract with overflow". Reproduced with a scratch harness calling
  `World::generate(1, Dims { x: 2, y: 2, z: 10 })`. The old `spawn_dwarves` walked the full grid with
  no radius subtraction and tolerated arbitrarily small maps, so this is a precondition **this story
  introduced**. Every call site in the repo uses `Dims::DEFAULT`, so it is dead code today. **Revisit
  trigger: the first story that generates a world at a non-default `Dims`** — a small test map or a
  scenario-test helper — where the panic message would give no hint the real cause is camp sizing.
  Raised by the Blind Hunter.
- **AC16's glyph-distinctness assertion proves less than the AC claims**
  [crates/tui/src/palette.rs:323-345]. The four new glyphs were added to `existing_glyphs`, and the
  only new assertion checks the four are distinct **from each other**. Nothing asserts they differ
  from `█ ▓ ▒ ░ ▲ ␠ ☺`. Setting `Tile::Solid(Material::TreeTrunk)`'s glyph to `▲` would leave
  `every_look_is_pinned` green while the distinctness claim silently became false. The claim is true
  today — every palette glyph was enumerated and confirmed — but the test named as its guard does not
  enforce it. Raised by the Acceptance Auditor.
- **AC5's "spawn position is standable" is only half-asserted**
  [crates/sim-core/tests/worldgen.rs:113]. `all_dwarves_spawn_inside_the_camp_with_room_to_move`
  defines a correct `is_standable` helper (`worldgen.rs:21-30`) and uses it for the *neighbour*
  clause, but for the spawn tile itself asserts only `world.tile(pos) == Some(Tile::Empty)` — the
  "solid or ramp below" half is skipped, so a spawn floating one level above the ground would pass.
  The production code does call `terrain.is_standable` (`lib.rs:1519`) and a 3000-seed sweep found no
  violation, so the behaviour is right; the assertion is just weaker than the AC. Raised by the
  Acceptance Auditor.
- **AC18's "at generation" half is not asserted for emitters**
  [crates/sim-core/tests/worldgen.rs:33-39]. `same_seed_produces_identical_worlds` still compares
  `tiles()` and `dwarves()` only. Emitters are compared solely inside
  `same_seed_and_commands_remain_deterministic`'s loop, i.e. from tick 1 onward. Emitters never move,
  so a generation-time divergence would surface one tick later — the gap is narrow, but the AC names
  both moments and only one is covered. Raised by the Acceptance Auditor.
- **Clustering the dwarves makes the crowd glyph the common case** [crates/tui/src/view.rs:239-249].
  Measured on 300 live frames: 115 (38%) had two dwarves on one cell, so a capture routinely shows
  `☺=3` where five dwarves exist. The status line correctly still reads `dwarves 5`, so AC17 holds
  and this is per spec. The rule is pre-existing and deliberate (3.2 AC14, Wolf's ruling that the fix
  is a crowd glyph rather than tile reservation), but it was near-unreachable when dwarves spawned
  ~104 tiles apart and is now routine in a 49-cell clearing holding 5 dwarves and 5 emitters.
  Recorded so a later reader does not read a low `☺` count as a missing dwarf. Raised by the Feature
  Auditor.
- **The default TUI view opens ten levels above the camp** [crates/tui/src/view.rs:97-125].
  `tui <port>` with no `--z` opens at z 19 while the camp sits at z 9 on the shipped seed. Measured
  live: `†=0 ♨=0 ☺=0` on screen while the status line simultaneously reads `dwarves 5` — a user who
  runs the client the obvious way sees a forest and none of story 5.1's headline content.
  `opening_z` picks the level with the most standable ground; the behaviour is pre-existing and
  deliberate (it carries a `// NOTE:` that the answer is a centre-on-dwarf key, never a
  nondeterministic opening), but 5.1 makes it categorically worse — dwarves used to be scattered
  over z 15–20 near the auto-picked level, and are now all concentrated ten levels below it. **No AC
  covers the default opening level, so nothing is violated**; this is the 4.1a class (meetable,
  implemented, not what the user wanted to see) and only a live run finds it. **Wolf's ruling at
  5.1's review (2026-08-10): leave it.** The TUI is a 2D instrument, not the product; 5.3's Bevy
  window is the real viewer, and the instrument recipe pins `--z 9`. Rejected: reworking `opening_z`
  to prefer the level where the dwarves are (`Snapshot.entities` already carries them, so it is a
  `tui`-only change with no wire change — this is the cheap fix if the ruling is ever revisited);
  putting the camp z on the wire (breaches AC12). **Revisit trigger: 5.4, the wow gate** — if that
  sign-off is ever taken through the TUI rather than the Bevy client, the default invocation shows
  none of what 5.4 is judging. Raised by the Feature Auditor and the Edge Case Hunter.

## Deferred from: story 5.3

- `Mirror::previous_entity()` remains without a live caller. AD-15 interpolation is deliberately
  deferred to story 6.1; reconciliation lands in 5.3, but blending does not.

## Deferred from: code review of 5-3-a-window-onto-the-valley (2026-08-14)

- Camera focus is hardcoded `[64, 64, 9]` (`crates/gui/src/ingest.rs:167`), ignoring the wire's
  `dims`; any world other than the shipped 128×128×32 spawns the camera looking outside the
  terrain with no correcting path. AC21's `zoom_never_moves_the_focus` asserts a constant that
  no code can change. Cheap fix when it fires: read `MirrorResource` in `setup_camera` (the
  mirror exists before the App is built). `[edge+auditor/LOW]`
- CLI accepts multiple positional port arguments and the last silently wins
  (`crates/gui/src/ingest.rs:150`); `tui` bails on extras with `port_was_set`. Live-verified:
  `gui 9999 7522` connects to 7522 with no warning. `[edge/LOW]`
- `--frames N` without `--capture` is accepted and silently discarded
  (`crates/gui/src/ingest.rs:132-164`); validation is one-directional. `[edge/LOW]`
- The `--capture` path spawns a `Screenshot` entity during `Update`
  (`crates/gui/src/capture.rs`) after `classify_client_local` has run at `PostStartup`, so it
  carries neither partition marker; the AC12 structural test only inspects already-marked
  entities and cannot see a third class. `[auditor/LOW]`
- `toggle_overlay` stays registered during `--capture` runs (`crates/gui/src/ingest.rs:105`);
  an F3 keypress during the N capture frames re-enables the overlay the startup forcing turned
  off, defeating AC23 on an interactive display. `[blind+auditor/LOW]`
- `ProjectedItem` (`crates/gui/src/project.rs:33`, inserted at `:155`) is never queried by any
  system or test — dead code against the YAGNI policy. `[blind/LOW]`
- Dead condition in the stale-entity despawn loop (`crates/gui/src/project.rs:137`):
  `terrain.get(bevy_entity)` is structurally always `Err` because the query carries
  `Without<TerrainTile>`; the clause reads as if it does real work. `[blind/LOW]`
- `scripts/gate.sh` label columns diverged: `run()` uses `printf '  %-28s'` (line 47) while the
  probe loop uses `%-40s`, so outputs misalign; the header comment still describes "first four
  checks" and a single `tui` probe. Task 1 asked for the widening once. `[auditor/LOW]`
- `ingest_messages` and `reconcile_projection` are registered without `.chain()`
  (`crates/gui/src/ingest.rs:99-107`); both take `ResMut<ProjectionWork>` so Bevy serialises
  them, but the order is incidental, and it is load-bearing for AC16's same-frame dirty-tile
  path. Related: a small `--frames` value screenshots before the first reconcile's queued
  spawns apply (recipe uses 60, floor is >0). `[feature/LOW]`

## Deferred from: code review of 5-4-the-cold-boot (2026-08-15)

- Entity/item id collision in `reconcile`'s `wanted` map silently erases the entity's kind,
  light, and appearance (`crates/gui/src/project.rs:219`) — probed: a campfire sharing an
  item's id renders as a bare stone cube with no light. Unreachable today because
  `sim-core`'s single `IdAllocator` never collides entity and item ids, but nothing in
  `gui`/`client-core`/`protocol` documents or asserts that invariant, and 5.4 widened the
  blast radius from position-only to full identity. `[edge/LOW]`
- ~~Point lights cast no shadows~~ **CLOSED 2026-08-28 by Story 9.1:** the campfire's projected
  `PointLight` now sets `shadow_maps_enabled: true`, pinned through a later reconciliation pass.
  Torches and lanterns deliberately remain unshadowed: each extra point light costs six cube-map
  faces, and the measured defect is the campfire. Vehicle performance remains Task 6 evidence.
- Degenerate captures produce misleading diagnostics (`crates/gui/src/capture.rs:76`): an
  empty pixel buffer asserts "capture is black", a 1-pixel capture always asserts "capture
  is uniform". Unreachable through a real primary-window screenshot. `[edge/LOW]`
- The live `App` built by `run()` (`crates/gui/src/ingest.rs:81`) has no test of any kind —
  every headless test assembles its own `MinimalPlugins` app, so a system dropped from the
  registration tuples, a mis-ordered resource insert, or changed fog/framing constants would
  pass the whole suite. Needs a test-architecture decision (what of `run()` is assertable
  without `DefaultPlugins`). `[feature/MED]`
- NFR6 headroom note for Task 8: 5.4 adds 16,992 cap-slab entities (+32% over the 53,365
  terrain cubes) plus a 2048² shadow cascade over ~70k meshes; the 146 fps baseline predates
  all of it. If AC14's reading fails, this is the measured cause to check first.
  `[feature+auditor/LOW]`
- Tree presentation: the wire's trees are foliage-skirted cube stacks, while 5.4's approved
  sign-off artifact drew "snow-laden spruce sprites instead of per-tile boxes" with visible
  trunks (`_bmad-output/implementation-artifacts/5-4-signoff/artifact_render.py:7,234`).
  Wolf ruled 2026-08-15: accept cube trees for 5.4, AC19 judged on light/sky/snow/framing;
  spruce-like presentation (expose occluded trunks in the draw set + taper foliage scale —
  changes the exposed-predicate and the 53,365 oracle) is a candidate later story. RETRO
  NOTE: Task 0 artifact scripts must not substitute geometry the renderer is not tasked to
  produce. `[wolf-live+orchestrator/HIGH-deferred]`

## Deferred from: code review of 6-1-the-world-moves (2026-08-18)

Four layers, none a coverage hole. R1's territory split has **no mapping for the M2 crates** — it
names `sim-core` / `simd`+`tui`+`protocol`, none of which a gui-only diff touches — so it was
adapted for this story (Blind Hunter → `blend.rs`+`appearance.rs`, Edge Case Hunter → `project.rs`,
`ingest.rs`, `capture.rs`, `tests/`). **Give R1 a real M2 mapping at the Epic 5/6 retro.**

- NaN passes through `f32::clamp`, so `TickClock::factor` and `blended_translation`'s "clamped to
  [0,1]" guarantee has a hole: a NaN `elapsed` is *stored* at `crates/gui/src/blend.rs:35` and does
  not self-heal until the next successful `observe_tick`, and `Vec3::lerp` with a NaN `t` yields a
  garbage screen position. Unreachable — Bevy never emits a NaN `delta_secs()` — and guarding it is
  error handling for an impossible scenario, which ground rule 1 makes a defect in itself.
  `crates/gui/src/blend.rs:47`, `:55`. `[blind/LOW]`
- `flicker_scale`'s per-id phase collides *exactly* for ids ≥ 2^24: `id as f32` stops distinguishing
  consecutive integers, so two emitters of the same kind pulse in perfect sync for all time —
  an unconditional violation of AC10's distinctness clause, not a near-miss. Needs ~16.7M
  `IdAllocator` allocations (entities and dug-stone items share one monotonic `u32`), so it is out
  of reach this milestone. `crates/gui/src/appearance.rs:84`. `[blind/LOW]`
- The flicker aliases from ~3.2 days of client uptime and freezes entirely at ~11.6 days: at 60 fps
  the f32 ULP of `Time::elapsed_secs()` exceeds one frame delta once elapsed > 2^24/60 ≈ 279,620 s,
  after which successive frames feed `flicker_scale` bit-identical seconds. Measured, not argued.
  `crates/gui/src/appearance.rs:85-88`. `[blind/LOW]`
- `TickClock::observe_tick(0)` is a silent no-op — the guard is `tick > self.last_tick` and
  `Default` sets `last_tick: 0`. Not reachable today (a snapshot's `reset` always precedes the first
  delta, and world ticks start at 0), but a future protocol delivering a `Delta` before a `Snapshot`
  would swallow tick 0 rather than be defended against. `crates/gui/src/blend.rs:33`. `[blind/LOW]`
- `TickClock::reset` zeroes `elapsed` and `last_tick` but leaves `interval` at whatever was last
  measured, so the first frames after a reconnect blend against a stale cadence. Never extrapolates
  (worst case it snaps early), so recorded rather than fixed. `crates/gui/src/blend.rs:41-44`.
  `[blind/LOW]`
- `DigChip` entities have no lifetime cap: a tile's chips are removed only when that exact position
  is dirtied again or a full snapshot rebuild occurs, so a long session digging many distinct,
  never-revisited tiles accumulates chip entities without bound.
  `crates/gui/src/project.rs:294-318`. `[edge/LOW]`
- A tile emptied by a delta that lands in the same frame as, and after, a snapshot permanently loses
  its debris chips: `reconcile_projection` takes `rebuild = true` and `mem::take`s `dirty_tiles`,
  while the whole dig-chip block sits behind `if !rebuild_terrain`. No test covers snapshot-then-
  delta in one frame. Cosmetic — chips are `ClientLocal` eye candy with no sim meaning.
  `crates/gui/src/ingest.rs:398-401`, `crates/gui/src/project.rs:294`. `[edge/LOW]`
- The dig-chip test asserts count and markers only: never that the chips are *at* the tile, never
  AC8's "identical for the same position on every run" determinism, and neither of Task 4's two
  negative cases (a tile changing to something solid spawns none; the same position twice does not
  double). The de-dup loop is unguarded by any assertion. Separately `chip_offsets()` is a **fixed**
  array, not "deterministic offsets derived from the tile position" as Task 4 specifies, so every
  dug tile gets an identical four-chip arrangement — satisfies AC8's wording, deviates from the task
  text, and nothing tests either reading. `crates/gui/tests/headless.rs:684-722`,
  `crates/gui/src/project.rs:382-389`. `[auditor/LOW]`
- AC3's mutation removes the clamp in `blended_translation` (`crates/gui/src/blend.rs:55`), but that
  clamp is dead defence — the only production caller passes an already-clamped `clock.factor()`. The
  load-bearing clamp in `TickClock::factor` (`:47`) has a test but no mutation, so the sabotage table
  proves the belt and not the braces. `mutations/6-1-the-world-moves.sh:3-9`. `[auditor/LOW]`
- Making `--expect-work` a no-op leaves 57/57 green. The flag is reachable and its rejection without
  `--capture` is real, but neither is defended by a test; the sibling `--capture`-requires-`--frames`
  guard *is* tested. `crates/gui/src/ingest.rs:189`, `:201`. `[auditor+feature/LOW]`
- `MIN_TICK_INTERVAL` is never exercised: the only clock test walks the high end via `advance(10.0)`.
  Zeroing the floor would make `factor()` divide by ~0, kept benign only by the outer clamp — half
  of Task 1's clamp subtask is unproved and unmutated. `crates/gui/src/blend.rs:35`. `[auditor/LOW]`
- Reconcile no longer refreshes an existing entity's scale (a consequence of the AC5 sole-writer
  edit, not an AC violation): scale is set at spawn only and only when `ProjectionAssets` exists, so
  an entity spawned in a frame without assets keeps scale 1.0 permanently and a wire kind change no
  longer restyles it. Not live under `run()`, where assets exist from the first `Update`. No test
  covers either path. `crates/gui/src/project.rs:335-350`. `[auditor/LOW]`
- Speculative public surface: `MotionStats`'s four counter fields and both `TickClock` interval
  constants are `pub` with no reader outside their own module. `crates/gui/src/capture.rs:31-34`,
  `crates/gui/src/blend.rs:7-8`. `[auditor/LOW]`
- Deleting `clock.reset(...)` on snapshot leaves 57/57 green — harmless today only because
  `Mirror::apply_snapshot` clears `previous_entities` so the snap still happens, i.e. the reset is
  belt over an existing brace and nothing would catch its loss.
  `crates/gui/src/ingest.rs:344`. `[feature/LOW]`
- Three `// NOTE:`s the story's own tasks asked for are absent: the per-frame id map and the
  two-deltas-in-one-frame limitation (Task 1), and point-light-not-emitter-material (Task 3). Only
  the AC14 global-counts NOTE exists. `[feature/LOW]`
- AC18's "RED output pasted into the Dev Agent Record" is half-satisfied: the 8-row KILLED table and
  the before/after suite counts are pasted, but no RED assertion text for the four mutations added by
  the continuation run. The table is what `mutate.sh` prints, so this is a format gap rather than a
  fabrication. `[auditor/LOW]`
- **This register was not updated by story 6.1, so entries the story closed still read as open.**
  Closed by 6.1: 5.3's "`Mirror::previous_entity()` remains without a live caller" — the blend is now
  that caller; and 5.3's review's "`ingest_messages` and `reconcile_projection` are registered
  without `.chain()` … the order is incidental" — the order is now `.chain()`ed and load-bearing.
  Partly closed: 5.4's "the live `App` built by `run()` has no test of any kind" `[feature/MED]` —
  AC6's shared `projection_systems` now gives the live tuple app-level coverage, so the entry needs
  **narrowing to the parts still untested** (fog/framing constants, resource-insert order) rather
  than deletion. `[orchestrator/LOW]`

## Deferred from: code review of 6-2-lanterns-in-the-dark (2026-08-19)

Four layers, none a coverage hole. Only the LOW tail is deferred here; both HIGHs, all five MEDs and
four LOWs (three of them silent-failure/record traps) went to the story's Review Findings as patch
items. Context that outlives the story: **the wire half of 6.2 is proven on a live daemon, the
rendered half has no evidence of any kind, and the instrument built to supply that evidence has never
executed a single line of its production path.**

- Two of AC11's three assertions are tautological — `assert_eq!(translation, projected_translation(…))`
  compares a value to itself, because the `PointLight` sits on the same entity as the `WorldProjected`
  /`Transform` it is compared against, so only one `Transform` exists. AC11 as written is unfalsifiable
  given the chosen architecture. Left standing because the third assertion (translation strictly
  between the two endpoint x's) genuinely dies if the blend is deleted, so AC11 keeps real coverage.
  AC-text defect, not an implementation one. `[auditor/LOW]`
- AC4's and AC5's lantern assertions cannot fail, and AC5's scenario test does not exist. `dwarves()`
  appends the compile-time `DWARF_LIGHT` to every tuple, so the round-trip comparison can never
  disagree on the light and the determinism comparison has no random input to vary; `scenario.rs`
  gained **no new test function**, only mechanical `(_, _, _, _)` destructuring updates, while AC5 names
  a scenario test. The oracles that do carry weight are the literal `*light == LightKind::Lantern`
  check and the diff proving `SavedDwarf` gained no field. Satisfied-by-construction is the honest,
  YAGNI-correct outcome of the story's own "simplest encoding" decision — **re-word the ACs, do not
  change the code.** 10th instance of the AC-text-defect class. `[auditor+feature/LOW]`
- The mutation table covers both bridge arms, both guards, both reconcile light arms and three
  `LanternStats` assertions, but nothing sabotages AC11's blend, the `DWARF_LIGHT` constant, or the
  save round-trip. AC11 is the story's headline interaction and its one falsifiable assertion is
  unsabotaged. This is the residue once the extraction-block mutation named in the story's second HIGH
  patch item is added. `[auditor/LOW]`
- ~~**Process, not code — the per-layer build isolation has no reaper.**~~ **CLOSED 2026-08-28**,
  and the entry under-estimated it by an order of magnitude. Wolf noticed the symptom from the
  outside — `frostvein/target` at 62 GB with 38.5 GB written in 24 h — and the target tree turned out
  to be the *smaller* half: **`/tmp` held 295 GB, of which 277 GB was stale layer caches**, the oldest
  dated 2026-08-09, none in use, nothing running against any of them. The review scaffolding
  outweighed the project's entire build tree more than fourfold. The 62 GB itself is not a leak:
  Bevy links 1.2–1.5 GB test binaries with full debuginfo and cargo never GCs stale hashes, so each
  gate round that touches `gui` relinks ~6.3 GB — six rounds in 24 h is exactly the 38.5 GB observed.
  **276 GB reclaimed; free space 304 GB → 581 GB, 69 % → 40 % used.** The fix is a command, not a
  reminder: `scripts/reap-build-caches.sh`, which the code-review config now requires the
  orchestrator to run after triage (`--tmp-only --force`), with the reclaimed figure recorded in the
  review. It touches only *directories* under `/tmp`, never the repo, never a file (so
  `/tmp/review-findings.md` and the two stray `.diff`s survived), never a symlink, and it refuses
  anything touched within the hour unless forced.

  **SECOND PASS THE SAME DAY, because the first fix answered the smaller half.** Asked whether it
  would hold for 9.1, the honest answer was no: `mutate.sh` and the gate build into the repo's own
  `target/`, which the reaper is forbidden to touch. Measured there: **49 GB of the 62 was
  `debug/deps`, and 29 GB of THAT was 60 stale hash-copies of our own `gui` binary plus its
  `headless` and `capture` test binaries** at 1.2–1.4 GB each. Bevy's rlibs — the expensive half to
  rebuild — are the *small* half and are never touched. So the script gained a second zone and a
  name that no longer lies. **35.2 GB reclaimed in the second pass** (28.8 GB from `target/`, 6.4 GB
  from `/tmp` directories that matched no name pattern), and the trigger moved from a person to
  `scripts/gate.sh`'s full tier — the gate is what *creates* the garbage.

  **Three defects were caught by testing it before trusting it, and two were serious:**
  (1) the symlink guard tested the *leaf*, so a second-level glob walked through a symlinked `/tmp`
  entry and queued **8.6 GB inside the repository** for deletion — the one thing the header promised
  could never happen; now a `realpath` containment test. (2) `CACHEDIR.TAG` as the proof-of-target-dir
  was a **silent no-op on the only tree that mattered**: cargo writes that marker only when *cargo*
  creates the directory, and `gate.sh` does `mkdir -p target` first, so the whole 62 GB was skipped
  while the script reported success — this project's signature failure shape, caught only because the
  dry run's number looked too small. (3) "Keep the newest N sets" was **wrong on its own** and the
  clock said so: one gate round keeps ~11 `gui` hashes alive at once, so N=2 deleted live artifacts
  and made the next gate cost 28–43 s against 9 s warm. The rule is now an age window (7 days) with a
  floor (newest 4), which makes the steady state a genuine no-op — nothing deleted, nothing relinked,
  ~0.3 s — and is why it sits in the full tier and never in the pre-commit one.

  **Standing lesson, the same one M2-7 taught:** every previous guard here was a procedure, and a
  procedure is exactly what an accumulating cache defeats. **Second lesson, from the second pass:**
  a fix aimed at the half you happened to measure is not a fix — the question "will it work for the
  next story?" is what turned a closed entry back into 35 GB. `[orchestrator/LOW → closed]`

## Deferred from: code review of 7-1-slice-into-the-mountain (2026-08-19)

- **`SliceLevel::rebind` is untested and speculative.** Replacing it with `false` leaves 84/84
  green. It keeps a retained client-local level valid if a later snapshot changes world dimensions,
  which cannot happen while `Dims::DEFAULT` is a constant — an untested branch defending an
  impossible case, against this repo's YAGNI-is-policy rule. `crates/gui/src/slice.rs:44-47`
  `[auditor/LOW]`
- **The capture's slice line is untested, and its format disagrees with the startup oracle's.**
  Deleting the `println!` entirely leaves 84/84 green; only `DrawStats::assert_valid` is covered.
  The two lines carry the same number in two shapes — `slice: z 9 projected 36788 terrain cubes`
  vs `projected 36788 terrain cubes at z 9` — so a recipe grepping for one misses the other.
  `crates/gui/src/capture.rs:395-398` vs `crates/gui/src/project.rs:236-240` `[auditor/LOW]`
- **An out-of-range `--z` clamps silently.** `--z 999` becomes z 31 and `--z -5` becomes z 0 with
  no diagnostic. Not false evidence — the printed line names the level actually used — but an
  operator scripting a capture at a level the world does not have gets a silent success.
  `crates/gui/src/slice.rs:17-21` `[auditor/LOW]`
- **`update_slice_readout` rebuilds the whole `Text` every frame** with no `is_changed()` guard,
  re-triggering text layout and glyph work for the life of the process. One small node, so almost
  certainly invisible against AC14's 60 fps floor. `crates/gui/src/ingest.rs:313-317`
  `[feature/LOW]`
- ~~**6.1's vehicle runbook quotes the pre-slice oracle string exactly.**~~ **CLOSED 2026-08-19**,
  same session — fixed while writing the vehicle runbooks rather than left to rot, since the runbook
  is handed to Wolf. The line now names the `at z 31` suffix and says to match the prefix.
  `_bmad-output/implementation-artifacts/6-1-signoff/task-6-vehicle-runbook.md` `[auditor/LOW]`

## Deferred from: code review of 7-2-read-the-working-zoom (2026-08-21)

- **Duplicate-position designations in one payload silently resolve last-write-wins.** The
  `wanted_designations` `BTreeMap` collect drops the earlier entry with no log or assert. Not
  currently reachable — no sim/wire path permits two designations at one position — so this rests
  on an invariant enforced in `sim-core`. Blind Hunter proved the behaviour by execution: Dig then
  Channel at `[1,1,1]` yields one mark, kind Channel, no crash, no orphan.
  `crates/gui/src/project.rs:439-444` `[blind/LOW]`
- **Marks re-insert `Transform` and `MeshMaterial3d` every reconcile tick regardless of change.**
  Efficiency only; no `Changed<T>`/`Added<T>` filter exists anywhere in `gui` today, so nothing
  observable breaks. But the adjacent `WorldProjected` light path gates its insert on
  `existing.0 != light` (`project.rs:396-406`) and the new mark code does not follow that
  established local pattern, while zones are uncapped and full-resent every tick. NOTE the tension
  with the review's Patch 1: the unconditional insert is *why* a kind change restyles today, so
  gating it and asserting the restyle must land together.
  `crates/gui/src/project.rs:466-480, :505-518` `[blind/LOW]`
- **Zone slabs hang in mid-air once the rock supporting them is dug out.** Not `gui`'s defect — the
  sim keeps the zone when the tile below becomes empty. But the story's own recipe places the
  stockpile inside the dig rect, so after ~60 ticks `[56,64,10]` and `[56,65,10]` have empty below
  them (verified live against a real daemon) and two teal slabs float over the pit. Expect it to be
  the first thing Wolf asks about at the viewing. `crates/sim-core` zone lifetime `[feature/LOW]`
- **The "hollow shell" doc comment is attached to the wrong function.** The diff inserted the two
  new mark getters between the comment and its original target, so the rationale for why
  `terrain_tiles > 0` alone is insufficient now documents `pub fn designations()` instead of
  `pub fn assert_valid()`. Cosmetic. `crates/gui/src/capture.rs:55-68` `[edge/LOW]`

## Deferred from: code review of 8-1-point-at-the-world (2026-08-25)

- **`project_world_point` hardcodes `BOOT_ASPECT_RATIO` 16:9 while the pick derives aspect from the
  live viewport.** `project_render_point` divides by the literal `16.0/9.0` (`camera.rs:30,86`),
  while `Camera::viewport_to_world` uses the real render target. The AC8 round-trip cannot detect
  the mismatch because `PICK_VIEWPORT` is pinned to 1920x1080 — exactly 16:9 — so both sides agree
  by construction. Mostly pre-existing (the constant also drives `atmosphere.rs:222`), but 8.1 is
  what makes it load-bearing: the capture oracle multiplies a 16:9-derived normalized coordinate by
  the *actual* `window.resolution.size()` (`capture.rs:635`), so a non-16:9 vehicle window
  desynchronises oracle from pick. **Check the window is 16:9 before believing a Task 6 mismatch.**
  `crates/gui/src/camera.rs:30`, `crates/gui/src/capture.rs:635` `[edge+feature/MED]`
- **`mirror.tile(world).is_some() &&` is redundant.** `is_visible_at_slice` already requires
  `Some(Tile::Solid(_) | Tile::Ramp(_))` on both of its returning branches, so no path can reach
  `true` with the tile absent. Harmless dead redundancy. `crates/gui/src/pick.rs:100` `[blind/LOW]`
- **AC8's mutual-inverse pin landed in the wrong file.** The story's Project Structure table
  specified extending `transform.rs`'s round-trip pin; `git diff main...HEAD -- crates/gui/src/transform.rs`
  is empty. The property IS genuinely proven — `a_cursor_at_a_visible_tiles_independent_projection_picks_that_tile`
  (`headless.rs:2069`) takes its cursor from the independent forward projection and asserts the pick
  returns the literal tile — so substance is met and only discoverability is lost. Recorded because
  the structure table now points at a file that does not contain the pin. `[acceptance/LOW]`
- **AC13's "the RED output is pasted" is discharged by a reference table.** The round-2 table gives
  `file:line — assertion message` per row rather than pasted RED output; only Task 3's Debug Log
  entry pastes a verbatim block. Every cited location was verified to resolve to the named
  assertion, so the evidence is real and checkable — it is simply not the form the AC asks for.
  `[acceptance/LOW]`
- **AC3 is unmeetable as written, and AC7 silently drops its pitch clause.** AC3 quantifies over
  "any orbit yaw, any pitch, any distance in 4.0..=500.0, and any slice level" — an unbounded
  universal with no finite obligation. AC7, the checkable proxy, enumerates orbit angles, distances
  and slice levels and does **not** mention pitch; Task 3 likewise. So AC3's pitch clause had no
  owner, which is precisely how the unreachable-pitch coverage hole opened. This is the project's
  recurring spec-defect class — "AC unmeetable as written" — at instance five-plus. Belongs to the
  Epic 8 retro, not to a patch. `[acceptance/LOW]`
- **Task 1 contradicts Task 4/D8.** Task 1: "One public entry point; no other module gains screen or
  axis math." Task 4 + D8: the instrument's expected tile "comes from the independent forward
  projection". `expected_pick` (`capture.rs:626-640`) is exactly screen math in another module, in
  production code. The dev followed the later instruction, which was the right call; the story asked
  for both. Spec-defect class. `[acceptance/LOW]`
- **`min_by` tie-break depends on undocumented ECS iteration order.** If two visible tiles ever
  project to exactly equal screen distance from the cursor, `Iterator::min_by` returns first-of-ties
  and the winner is decided by `Query<&TerrainTile>` archetype order, which nothing pins. No test
  constructs the tie (every test cursor sits at zero distance from its target).
  `crates/gui/src/capture.rs:638` `[edge/LOW]`
- **AC6's "cursor outside the window" asserts Bevy's own bounds check, not this story's code.**
  `Window::physical_cursor_position` already returns `None` for any out-of-bounds coordinate, so
  `cursor_position()` is `None` before `pick.rs` is reached. Separately, the pick's own
  `viewport_to_world(...).ok()` error branch has no test at all.
  `crates/gui/src/pick.rs:35` `[feature/LOW]`
- **The highlight trails the pick by one rendered frame, by construction.** `sync_hover_highlight`
  runs after `TransformSystems::Propagate`, so the `Transform` it inserts is not propagated to
  `GlobalTransform` until the next frame's `PostUpdate`, and a newly spawned highlight has default
  `ViewVisibility` on its spawn frame. Not observable at 60 fps, but worth knowing before anyone
  chases a "one tile behind" report from the vehicle.
  `crates/gui/src/project.rs:214-240` `[feature/LOW]`
- ~~**The hover highlight is invisible on every tile with a drawn tile above it.**~~ **CLOSED
  2026-08-26 by commit `8782a0d` "Preview mouse designations on picked faces"** — 8.2 took the
  first of the three candidate fixes below, the hit-face slab: `sync_hover_highlight` now offsets
  along the picked face normal and rotates to it (`project.rs:236-238`), guarded by
  `a_vertical_hit_face_places_the_hover_slab_outside_the_cell_side` and four sabotage rows in
  8.2's table. **This entry was left unstruck for two days and Epic 9's story 9.2 was then written
  from it on 2026-08-28, copying the defect description and its three candidate fixes verbatim —
  fabricating a story's worth of scope for work already shipped.** Only the LOOK question remains
  and it is filed separately under 8.2's vehicle deferrals. Struck 2026-08-28. ORIGINAL ENTRY
  BELOW, kept for the record: DEFERRED TO 8.2 by
  Wolf, 2026-08-25 — reason: waiting on final gfx, and the standing art rule (2026-08-22) is that a
  look change needs a concrete defect and the art pass is owed first. The defect is concrete and
  measured: `sync_hover_highlight` places the slab at `world_to_render(pos) + Y*0.55`, the cube above
  tile *z* spans render y `z+0.5..z+1.5`, so the 0.08-thick slab at `z+0.51..z+0.59` is wholly
  enclosed on every cliff face, corridor wall and shaft side. Measured live at production-legal
  pitches: picks correct, highlight buried, only the top row visible. `dig_mark_level`
  (`project.rs:597-604`) solves this for dig marks by hoisting to the top of the contiguous drawn
  column, but **hoisting is the wrong fix here** — the picked tile is by construction visible, so
  moving its marker up the column would highlight a different tile than the one under the cursor.
  Candidate fixes when the art lands: slab on the hit face (the DDA already knows which axis it
  crossed), an outline box around the cell, or a slightly-inflated cell-sized cube. **8.2 designates
  by pointing at exactly these vertical faces, so this lands before 8.2 ships, not after.**
  `crates/gui/src/project.rs:227,230` `[feature/HIGH]`
- **The hover slab is not visible near the campfire.** Observed by Wolf at the 8.1 review, 2026-08-25.
  Story 9.1 enabled campfire shadows without changing intensity, range, flicker, or emissive; its
  vehicle card requires a re-check at Epic 9's shared sitting to determine whether the campfire
  was the cause. The rendered hover fix, if still needed, remains Story 9.2. `[wolf/MED]`
  **RESTATED 2026-08-29 (9.1 AC15). CAUSATION ANSWERED: YES, and it is structural rather than
  incidental.** The hover slab is `(80,220,210)`, luminance **189.5** — a LIGHT-ON-DARK marker,
  +40.5 against night snow (149.0), which is why it reads everywhere else. It sits **10.5 BELOW
  the 200 near-white threshold** that defines the campfire's blown pool, and that pool covers
  0.65-1.0 % of the frame and saturates toward 255. Inside it the background is BRIGHTER than the
  marker, so the contrast inverts and the slab disappears. Measured on 9.1's controlled pair: the
  pool persists at every threshold in BOTH shadow states, so shadows do not recover it.
  **WHAT 9.2 INHERITS:** a brighter slab cannot fix this — nothing beats a background that reaches
  255 on luminance alone. The marker needs hue/saturation separation or an outline. **STILL OPEN:**
  the rendered judgement, which is 9.2's, and which needs a window (the hover path reads
  `windows.single()`, so it cannot be exercised headlessly).

## Deferred from: code review of 8-2-designate-with-the-mouse (2026-08-26)

- **Paired `Clear` commands can split at the 256-command bound** [crates/gui/src/command.rs:18] —
  `PendingCommands::push` is called in a loop across the bound check, so a Clear designation can
  send `CancelDesignation` while `RemoveStockpile` is dropped, leaving the daemon with an
  inconsistent designate/stockpile pair. Deferred: reaching the bound needs 256 queued
  designations. Fix shape is a single atomic `push_all(Vec<Command>)`.
- **`--at-tick 0` boundary untested** [crates/gui/tests/capture.rs:933] — `target_tick ==
  start_tick` means the first `capture_after_frames` call satisfies the tick test trivially.
  Tested value is 3; 0 is a distinct literal boundary. Deferred: plausible-but-untested only.
- **Test-harness writers set no write timeout, unlike production** [crates/gui/src/command.rs:84] —
  production sets one in `connect_to_daemon`; no test harness does, so a harness bug (e.g. a wrong
  `read_line` count) hangs the test process indefinitely instead of failing fast. Deferred:
  test-only, no production consequence.
- **`SNAPSHOT_READ_TIMEOUT` names two unrelated things** [crates/gui/src/ingest.rs:57] — 8.2 reuses
  it as the command *write* timeout. The 30 s value is right for both; the name is now misleading.
  Deferred: cosmetic. (Note: if the blocking-write decision changes the write timeout, this stops
  being cosmetic and should be split then.)
- ~~**`.codex/` is untracked and not git-ignored** [.gitignore]~~ — **CLOSED 2026-08-27.** Not
  deferred after all: the tree holds `.codex/auth.json`, a live credential, and the `.gitignore`
  secret patterns (`*token*`, `*secret*`, `.env*`) do not match that name. One `git add -A` away
  from committing an auth token is a latent trap, not housekeeping. `.codex/` added to
  `.gitignore`; `git check-ignore -v .codex/auth.json` now resolves to `.gitignore:16`.
- ~~**M2-7's build stamp is missing for the FIFTH time**~~ **CLOSED 2026-08-28**, on its SIXTH
  firing and after being re-noted in five stories without ever being automated. The sixth was the
  one that settled it: the trap left the binary and moved into the *instructions* — 8.2's vehicle
  runbook card named a `gui.exe` one commit stale, so the procedure telling you to check the mtime
  was itself checking against the wrong build. Every previous guard was a procedure, and a
  procedure is what a stale binary defeats. Now `crates/gui/build.rs` stamps the short SHA into the
  binary (`-dirty` when the tree had uncommitted changes, `unknown` when git cannot answer — never
  a fabricated value), `gui::BUILD_SHA` exposes it, and `ingest::run` prints `gui build <sha>` as
  its first line, before the connect can fail, so a session that cannot even reach the daemon still
  learns which binary it is holding. A value compiled into the binary cannot go stale: it is
  whatever the binary actually is. Mutation row added and KILLED. The runbook now compares that
  line against `git rev-parse --short HEAD` instead of doing timestamp arithmetic.
  ORIGINAL ENTRY: `rg 'GIT_SHA|git_sha|vergen' crates/gui/src/` returns nothing and `scripts/`
  holds no build-stamp automation. Recurring because it is re-noted per story and never automated.
  The stale-binary trap it guards has fired five times. Deferred here only because it is a
  process/tooling item, not part of this diff — but it is now the longest-running open item in M2.
- **Blocking socket write inside the Bevy `Update` schedule** [crates/gui/src/command.rs:37] —
  `send_commands` blocks on `write_all` under a 30 s write timeout, in the frame loop; an executed
  reproducer confirms a back-pressured peer stalls it for the full timeout. **ACCEPTED, not
  unnoticed** (Wolf, 2026-08-26): the daemon is localhost, so the stall shape is not real today,
  and a background writer thread is speculative machinery YAGNI forbids. REOPEN TRIGGER: `simd`
  running off-box, or the client pointed at any non-loopback daemon. If that happens this is a
  render-loop freeze, not a latency nit.

## Deferred from: 8.2 vehicle session (2026-08-27)

- **AC13's rendered half — the hit-face hover highlight has never been judged by eye.**
  [crates/gui/src/project.rs] The geometry is proven (the march face and the slab rotation both
  have tests and sabotage rows now), but whether the slab READS on a cliff face, stays distinct
  from the dig/channel/zone marks and clear of the near-white reserved for stars and emitter
  faces is a look question. **DEFERRED by Wolf 2026-08-27**: *"it will get clearer with only real
  gfx... now it's too confusing still to understand what happens."* This is the standing art rule
  ([[art-gates-visual-judgement]]) applied to 8.2. REOPEN TRIGGER: real game art lands.
  `[wolf/MED]`
- **The campfire's vehicle outcome remains open.** Story 9.1 added the discriminating blown-pool
  instrument (boot7 ceiling 0.6651% at threshold 200) and enabled campfire-only shadow maps, while
  preserving every withheld look lever. The required controlled shadows-off/on capture and Wolf's
  judgement have not run outside gingerspice; record those numbers before closing or escalating
  this item. `[feature/MED]`
- **AC19's fps readings and AC18's `tui` cross-check are owed but NOT art-blocked.**
  Both are objective readouts that a short vehicle session closes regardless of how the client
  looks. Listed here so they are not swept up in the art deferral above. `[wolf/HIGH]`
- ~~**`a_mid_haul_save_loads_and_the_daemon_keeps_ticking` flaked once**~~ **CLOSED 2026-08-27 on
  its second sighting**, which is the trigger this entry set for itself. Root cause was not
  contention: `read_snapshot_after_load` budgeted **four lines** for the load snapshot to arrive,
  which is a timing assumption wearing a budget's clothes — the daemon ticks at 10 Hz and keeps
  broadcasting while the load command is in flight, so how many deltas arrive first is set by
  machine load. **The same unit error as M2-15** (`--frames`, a render-rate quantity, feeding
  assertions denominated in ticks). Now bounded by a deadline, with a 1,000-line runaway backstop,
  and the panic reports how many deltas it saw. Five consecutive runs green, then a full gate
  green. ORIGINAL ENTRY: `a_mid_haul_save_loads_and_the_daemon_keeps_ticking` flaked once
  — failed in one full-gate run on 2026-08-27, passed alone immediately after and on the next full
  gate. Pre-existing and untouched by that round, but the round added two daemon-spawning tests to
  the serialized `serve.rs` set, which lengthens the run and may have made an existing timing
  sensitivity more likely to fire. Deferred: one observation, not yet a pattern. **Reopen on the
  second sighting** — a gate that goes red one run in N is a gate nobody trusts, and this project
  relies on the gate being believed. `[feature/MED]`

## Deferred from: 8.2 vehicle session (2026-08-28)

- **Clear cannot reach a mark whose column holds a SECOND standable cell, if the clear drag is
  anchored at a different height than the drag that made it.** [crates/client-core/src/lib.rs
  `standable_in_column`] Each column resolves to the standable cell nearest the *drag anchor's*
  height, so a channel anchored on a cave floor and a clear anchored on the surface above it
  target different cells in the same column. The mark survives, silently, with no way to remove
  it but re-dragging from the original height. MEASURED 2026-08-28 on a synthetic column with
  standable cells at z 2 and z 5: `near_z=2 -> [[0,0,2]]`, `near_z=5 -> [[0,0,5]]`.

  **NOT what the vehicle session hit** — the two leftover marks there were at z 9 and z 10, which
  cannot both be standable in one column, so they were separate columns outside the clear drag's
  footprint. This was found while checking that, and is a distinct latent case.

  **DEFERRED by Wolf 2026-08-28**, asked and answered explicitly rather than filed and forgotten:
  it needs a cave or an overhang to fire, and open ground has one standable cell per column. It is
  the same silent-no-op shape as the two dead modes this story already produced
  ([[silent-sim-filter-trap]]), so it is logged rather than dropped. REOPEN TRIGGER: caves,
  overhangs or multi-level interiors become reachable by a drag. `[feature/MED]`

## Deferred from: code review of 9-1-the-frame-stops-blowing-out (2026-08-28)

Four layers, all live, fresh context, **no coverage holes**. Six deferrals; the review's HIGH and
MED findings were routed to patch, not here.

- **AC5's "before ANY assertion" is only half-guarded** [crates/gui/src/capture.rs:1091-1103].
  The source ordering is correct — the metrics line precedes `capture is black` and `capture is
  uniform` — but `capture_range_report_is_emitted_before_a_blown_pool_panic` uses a frame that is
  neither black nor uniform, so moving `report(...)` back below those two guards leaves every test
  green and sabotage row (e) untouched. Closing it needs a new mutation row paired with a
  black-or-uniform test frame. Raised by the acceptance layer.
- **No sabotage row exercises AC7's second clause** [mutations/9-1-the-frame-stops-blowing-out.sh].
  Row (d) kills the discrimination test through the pool clause only. Nothing proves the
  `median_ground_luminance == 123` assertions at tests/capture.rs:193-200 are load-bearing — and
  that clause is the entire reason AC7 is non-tautological rather than self-referential. The honest
  guard is a row that moves the ground window so the median DOES separate the two frames. Raised by
  the acceptance layer.
- **The blown-pool ceiling carries ~1 ulp of headroom over boot7's own measurement**
  [crates/gui/src/capture.rs:442]. Constant as f32 is `0.0066514760`; boot7's `6130/921600` is
  `0.0066514756`. Difference ≈4.7e-10. This is deliberate — AC6 says "no larger than in boot7.png"
  — but it means the vehicle frame must come in at or below boot7 to the pixel, with no tolerance.
  Stated here so a one-pixel overshoot at the sitting is read as the intended bar and not as noise.
  Raised by the acceptance layer.
- **The cut-level skip line bypasses the injected reporter** [crates/gui/src/capture.rs:1107-1110].
  It prints via `println!` rather than through `report`, so it is invisible to any
  report-capturing test. Not an AC violation; the reporting seam is simply half-injected. Raised by
  the acceptance layer.
- **Panic-hook contamination between concurrent tests** [crates/gui/tests/capture.rs:216-221].
  `std::panic::set_hook`/`take_hook` are process-global while `cargo test` runs this binary across
  up to 32 worker threads, so a sibling test panicking inside the window loses its diagnostic
  stderr. Diagnostics-only — the affected tests assert on the panic payload rather than stderr, and
  the hook is restored before the test's own assertion can fail, so nothing leaks into later tests.
  Three default-threaded runs showed no observed message loss. Raised by the edge layer.
- **Story 9.1 carries ZERO self-gate coverage.** Codex's single `codex review --base main` pass was
  harness-killed before producing any findings, against a cap of three. Disclosed honestly in the
  story's own Dev Agent Record. Recorded here so that this code review is not later mistaken for
  having backfilled that hole — four review layers are not a self-gate, and the two are counted
  separately on this project. Raised by the acceptance layer.

## Deferred from: code review of 9-4-trees-fewer-and-distinct-from-the-ground (2026-08-29)

- **Ice and Snow are excluded from the foliage separation guard**
  [crates/gui/src/appearance.rs:296]. The new loop checks foliage against stone and soil only. Of
  the five other `Material` variants, three are silent implicit branches; margins are currently
  large (Ice 130.1, Snow 159.3) so there is no live risk. Trunk was the one that mattered and is
  being patched now. Raised by the edge layer.
- **`MIN_MARK_SEPARATION` now backs two orthogonal constraints with no isolation between them**
  [crates/gui/src/appearance.rs:530]. It was authored as a mark-vs-palette floor — its own docstring
  says to raise it "if a mark is ever tuned toward the palette" — and this story added a second,
  unrelated terrain-vs-terrain use with only ~8-9.6 units of headroom. Raising the constant for mark
  reasons would break the terrain check as an unrelated side effect. Deferred because it fails
  LOUDLY (a red test), not silently, which is the opposite of the class this project patches on
  sight. Nothing documents that the two purposes now share one knob. Raised by the edge layer.
- **No cross-client consistency check exists for TERRAIN colours, only for marks**
  [crates/tui/src/palette.rs:198]. The gui↔tui cross-check at `appearance.rs:441-471` covers
  designation marks and carries an explicit docstring on why marks may diverge. Terrain has no
  equivalent and no documented ruling: the tui's `TreeTrunk (105,76,48)` is warm brown, red over
  blue, which would violate the gui's own terrain invariant, while the tui's foliage `(54,106,78)`
  converges with the gui's new green only by coincidence. 9.4's claim that "the two clients now
  agree" is true of foliage's hue direction and of nothing else — the two foliage values are 23.2
  apart. Leaving the tui alone was still correct. Raised by the edge and feature layers.
- **The density band only discriminates roll denominators outside roughly `36..52`**
  [crates/sim-core/tests/worldgen.rs:190]. Measured by sweeping the denominator on an out-of-repo
  copy: `0..36` → 310 (fails high), `0..40` → 282, `0..44` → 265, `0..48` → 242 (shipped), `0..56` →
  214 (fails low). So a future tuning nudge from 48 to 44 would pass unnoticed. Inherent to one-seed
  banded testing rather than a defect in this diff, and mitigated: the re-pinned terrain fingerprint
  in the same file catches ANY perturbation of the tree stream. Related: `DEFAULT_SEED`'s 265 — the
  number the band was chosen from — is the one figure with no direct guard. Raised by the blind and
  acceptance layers.
- **Two shipped comments assert opposite things about the cool directional**
  [crates/gui/src/appearance.rs:117]. `:117-119` says the directional "compresses exactly that axis"
  (green) and gives that as the reason dig and channel were moved onto RED; 9.4's new comment at
  `:214` says foliage separates on "GREEN, the axis the cool directional does not compress". One of
  two load-bearing rationales is false and both are quoted by later stories. The feature layer
  measured the pure green-axis pair from `:117-119` under the shipped directional and found it does
  NOT collapse (30.7 / 41.0 / 54.7 / 64.7 at gains 0.5-3.0), which favours 9.4's reading — but
  re-ruling another story's stated rationale on one layer's measurement is not this story's to take.
  9.4's own comment is being narrowed to what it actually measured. Raised by the feature layer.
- **AC9's third sabotage row as specified is unkillable and had to be substituted**
  [_bmad-output/implementation-artifacts/mutations/9-4-trees-fewer-and-distinct-from-the-ground.sh].
  The AC demands a row that lowers the separation floor so the old colour would pass; with foliage at
  48.1 a floor lowered to 5.0 still passes, so the row can never go red. The dev found this by running
  the table, replaced it with a brown-foliage production mutation, and documented why — the right
  call, and the replacement genuinely kills at W2's invariant rather than at the equality pin.
  Recorded because the AC text remains a trap for anyone reusing this story as a template: you cannot
  sabotage an assertion and expect that same assertion to catch it. Raised by the acceptance and
  feature layers.

## Deferred from: 9.4 review — Wolf's vehicle observations, measured (2026-08-29)

Both were reported by Wolf from a rendered frame during 9.4's review and then measured against the
shipped world by direct computation. **Neither is caused by story 9.4** — both are pre-existing
worldgen/projection geometry that the density cut merely made easier to see. Recorded here as
concrete measured defects, which is what the standing art rule (2026-08-22) requires before any
look change becomes a story.

- ~~**A THIRD OF ALL TREES HAVE NO VISIBLE TRUNK, and it is deterministic rather than
  incidental.**~~ **RESOLVED THE SAME DAY, 2026-08-29, commit `465f967`** — Wolf ruled it in rather
  than deferring it, after a second look showed the same ring as "green boxes on ground level".
  Removing the `surface + 1` foliage ring fixed both: trees showing a trunk **179 -> 265 of 265**,
  foliage cells 6,329 -> 4,505, draw-set oracle 45,261 -> 44,984, trunk columns unchanged at 265.
  "Underground" was measured and disproven — every trunk sits flush on its own ground. Pinned by
  `every_tree_shows_a_trunk_and_no_foliage_sits_at_the_trunk_base` plus a sabotage row that restores
  the ring. The finding as originally recorded follows, unedited:
  **86 of 265 trees (32.5%) draw zero trunk cells** — and it is exactly the height-4 trees, 100% of
  them; height 5 leaves one bare trunk level, height 6 leaves two.
  [crates/sim-core/src/worldgen.rs:196-227]. **Cause, from the source:** the trunk spans
  `surface+1 ..= surface+height-1`, while foliage rings are stamped at `surface+1` (the skirt),
  `crown_top-2` and `crown_top-1`. `height` is `rng.random_range(4..=6)`. At height 4 those three
  rings cover *every* trunk level, so each trunk cell has all six neighbours solid, `is_exposed`
  returns false and the cell is never drawn. Wolf: *"some trees look like they don't have trunk at
  all (are trunks under ground level) .. not too many of those"* — the trunks are not underground;
  they are enclosed by their own foliage. Cheapest fix to weigh: raise the minimum height to 5, or
  stop stamping the skirt ring at `surface+1`. Either changes every seeded world and needs its own
  before/after numbers.
- ~~**Most of the "snow-laden crown" is not on top — 68% of the ground-level skirt is bright.**~~
  **RESOLVED THE SAME DAY, 2026-08-29, commit `a634235`** — Wolf ruled "fix also snow cover" at the
  review rather than deferring it. `has_snow_laden_crown` now additionally requires the cell not to
  rest on terrain. Measured on the shipped world: ground-resting bright cells **1,029 -> 0**, crown
  cells 3,631 -> 2,602, and 9.4's new green reaches 3,727 of 6,329 foliage cells (58.9%) rather than
  2,698 (42.6%). Pinned by `foliage_resting_on_the_ground_is_a_skirt_and_never_catches_snow`
  [crates/gui/src/project.rs:1424] and by a sabotage row that deletes the clause. **The first
  fixture was VACUOUS and the row caught it** — it stacked foliage above the skirt cell so the
  pre-existing sky-exposure clause fired first and the new clause was never reached. The finding as
  originally recorded follows, unedited:
  [crates/gui/src/project.rs:933]. `has_snow_laden_crown` fires for ANY foliage cell with nothing
  solid directly above it, which is the whole outward-facing surface, not the apex. Measured on the
  shipped world: the tip ring is 265 cells, 100% crown-coloured (correct); the upper shoulder rings
  are 4,240 cells, 50% crown; and **the skirt ring at ground level is 1,824 cells of which 1,246
  (68%) take the bright `(156,170,196)` crown colour**. That is a bright ring sitting on the ground
  around each trunk. The predicate's own comment at `project.rs:931` says the material-swap design
  was chosen precisely so that capping foliage would not "put a bright slab on every ground-level
  skirt tile and bury the landform" — **it does exactly that anyway.** Wolf asked at review whether
  snow-on-top would look better if fixed; the measurement says most of the snow is not on top today,
  so there is a real defect to fix rather than a taste question. Restricting the crown swap to the
  tip and upper rings (or requiring the cell to be the topmost foliage in its column) would remove
  the ground ring. Interacts with 9.4: only 42.6% of foliage takes 9.4's new green precisely because
  the crown swap claims the other 57.4%.

## Carried out of Epic 9's shared sitting (2026-08-29) — the next story candidate

- **The withheld levers, plus AC13's ceiling reading.** Story 9.1 proved with a controlled pair that
  campfire shadows are insufficient to close the blow-out — they help (warm-lit pixels −15.7 %,
  near-white area −10 %) but nowhere near enough, and Wolf's eye agrees. Its standing rule then
  stopped it rather than reaching further, which is what the rule is for. **Opening intensity,
  amplitude, range or emissive is a new ruling from Wolf and belongs in its own story with its own
  before/after numbers.** **AC13's ceiling reading is DONE** — taken on the vehicle
  2026-08-29: `near-white-area=2.0316%` against the 1.5630426 % ceiling, **over by 30 %**. The
  ceiling is CONFIRMED, not corrected, and the frame fails it — consistent with Wolf's eye and with
  9.1's conclusion that shadows are insufficient. The follow-up story inherits a measured bar rather
  than an open question. `[wolf/MED]`
- **9.2 inherits a measured constraint, not a preference.** The hover slab is `(80,220,210)`,
  luminance **189.5**; the campfire's near-white pool exceeds **200** and saturates toward **255**,
  in both shadow states and at every threshold swept. **A brighter slab cannot fix this** — nothing
  beats a background reaching 255 on luminance alone. 9.2's fix needs hue/saturation separation or
  an outline. `[measured 2026-08-29]`

## Found while closing Epic 9 (2026-08-29)

- **`--frames` is a wall-clock budget expressed in frames, and it inverts with machine speed.**
  [crates/gui/src/ingest.rs:71] `DEFAULT_AT_TICK_FRAME_BUDGET = 1_500`. On the headless software
  renderer (~2 fps) that is ~12 minutes and hundreds of daemon ticks; on the vehicle's RTX 4080
  (~140 fps) it is ~11 seconds and **8 ticks**, which fails an `--at-tick 20` floor before any range
  check prints. **The faster the machine, the shorter the budget in real time** — the opposite of
  what an operator expects, and it cost the first vehicle attempt at 9.1's AC13 reading. This only
  became a trap once headless rendering existed and the same recipe started running on machines two
  orders of magnitude apart in frame rate. Fix shape: express the budget in ticks or seconds, or
  derive the frame budget from the requested tick count and the observed tick rate. Vehicle cards
  now carry an explicit `--frames 200000`, which is a workaround, not the fix.
  **Measured on the vehicle, 2026-08-29:** the daemon ticks every 100 ms (`TICK_PERIOD`), so
  `--at-tick 20` needs 2 SECONDS. The RTX 4080 ran 1,500 frames in under a second (8 ticks) and
  6,000 in about a second (11 ticks) — the update loop is unthrottled, so the cap expires long
  before the sim advances. Note the cap is only ever a cut-off: with `--at-tick` the run ends when
  the tick arrives, so a huge cap costs nothing and a small one silently truncates. An operator has
  no way to convert "frames" into "will this reach tick 20 on my machine" without knowing their own
  frame rate, which is exactly the calculation a recipe should not require. `[measured]`

- **`--at-tick`'s floor counts SAMPLED ticks, not ticks the world advanced — and a startup burst
  breaks it on any fast machine.** [crates/gui/src/capture.rs:302, crates/gui/src/ingest.rs:911]
  `ingest_messages` drains the socket in a `loop`, applying every queued delta in ONE frame, while
  `accumulate_motion` runs once per frame and records at most one tick per frame. During startup
  (window creation, ~45k cubes) the client stalls for a second or two; the daemon keeps ticking at
  10/s (`TICK_PERIOD` 100 ms), those deltas queue, and the first drain leaps the mirror ~15 ticks in
  a single frame. **Measured on the vehicle 2026-08-29, three runs: the mirror reached the target
  tick — the capture fired, and no budget message printed — while only 8, 11 and 11 distinct ticks
  had been sampled, against a floor of 20.** `--at-tick 20` is therefore unusable on the RTX 4080
  vehicle and cost three attempts at 9.1's AC13 ceiling reading.
  **Why it never showed up before:** on the headless software renderer (~2 fps) the client is always
  the slower party, so no backlog forms and sampled ticks track real ones — the bug needs a machine
  fast enough to stall at startup and then outrun the daemon.
  **Fix shape:** assert on `mirror.tick() - start_tick` (what the world actually advanced), which is
  what the AC means, and keep the sampled count as a separate diagnostic. The plain `--frames` path
  is unaffected in kind but shares the sampling weakness. `[measured]`

- **llvmpipe UNDER-READS near-white area by ~16 %, and that is the metric now used as the gate.**
  Measured 2026-08-29 by running the same tree headlessly and on the vehicle. Four of five metrics
  agree closely — ground median **exact** (117 vs 117), warm-lit pixels, p99 and the blown-pool
  diagnostic all inside the headless range — so the software renderer is a faithful proxy for
  luminance-distribution work. Near-white area is the exception: headless 1.738-1.753 % against the
  vehicle's 2.0316 %. **A headless area figure is therefore OPTIMISTIC and must never be judged
  against `NEAR_WHITE_AREA_CEILING`, which is calibrated on a GPU frame.** Read headless area only
  as a delta between two headless runs — which is how AC7 and AC13's controlled pair were read, so
  neither conclusion is affected. If headless area is ever wanted as a gate, it needs its own
  renderer-specific ceiling calibrated the same way boot7's was. `[measured]`

## Deferred from: code review of 10-1-the-headless-bench (2026-08-29)

Four layers, zero coverage holes. Three items deferred as real-but-not-now; the two LOW
latent-silent-failure items (`audit-mutations.py`'s Rust-only orphan wording and `mutate.sh`'s
backup set missing `_bmad/scripts/*.py`) were NOT deferred — they were patched under the standing
frostvein exception for instruments that report a wrong value nobody will ever see.

- **No `timeout=` anywhere in the new Blender-spawning chain.**
  `scripts/tests/test_valley_bench.py:81-101` calls `subprocess.run([...blender...])` with no
  `timeout=`; `scripts/mutate.sh:69-70` and `scripts/gate.sh:117` both call into it unwrapped.
  These are the first subprocesses in this repo that can hang the gate or a mutation run
  indefinitely with no recovery. `mutate.sh`'s own comments treat exactly this class as
  first-class for cargo (the NO-COMPILE false-green history) but nothing covers the new tier.
  No hang has been observed; deferred on that basis.

- **`export_world.py` ignores `CARGO_TARGET_DIR`.**
  `scripts/bench/export_world.py:18` derives `<repo>/target/debug/simd` from `__file__`, which is
  exactly what AC5 required (runs from either devpod mount) and is met. But a user who builds with
  a target-dir override gets a stale or missing binary — the "stale-binary trap" the story records
  as having fired six times, in a seventh shape. Deferred: correct for both real mount paths today.

- **THE BENCH'S FIRST FINDING, and it points at the CLIENT, not the bench — Wolf, 2026-08-30.**
  Shown the pair, Wolf's verdict was that **the bench looks MORE like what we are targeting than
  `gui-capture.png` does** (noise aside). This inverts the story's premise, so it is worth stating
  precisely. It is NOT the terrain: that is calibrated to the client (mean band luma 103.6 vs
  105.7). The difference he is responding to is the **camp pool** — the client's campfire runs at
  25,000,000 lm and blows its centre to flat white, where the bench's Cycles 1,500 keeps detail.
  **This is the same complaint as 6.2's carried-open "camp is too blown out", and the 2026-08-22
  ruling that closed it explicitly did NOT treat this case.** That ruling's own comment
  [`appearance.rs:66-76`] says the blow-out "is in the PEAK", drops the base so the peak lands on
  5.4's approved ceiling, and records that "this still frame never moved". `gui-capture.png` is a
  still frame. So the still-frame blow-out was ruled out of scope, not ruled acceptable.
  **For the art pass (10.4) to decide, not this story:** whether the client's still-frame camp
  should come down toward what the bench shows. Do not change `light_properties()` on the strength
  of one observation — but this is the first time the bench has been used for the thing it was
  built for, judging a look before anyone builds it, and the answer it gave was about the client.

- **AC9 guards the light table's colours but not its intensities.**
  `crates/gui/src/appearance.rs:45,48` carries `ambient_brightness: 4_500.0` and
  `directional_illuminance: 22_000.0`; the bench uses `sun_data.energy = 3.0`
  (`scripts/bench/valley_bench.py:352`) and point energies `750/1500/300` against the client's
  `14M/25M/5M` (`appearance.rs:52-86`). Blender and Bevy units genuinely differ, so the AC's
  "literal-equal" cannot apply to intensities and the delivered guard silently covers only the
  colour half. An interpretation question for 10.3's contract work, not a defect.

- **Ramp tiles render as full cubes; the bench has no sloped geometry.**
  `scripts/bench/valley_bench.py:215-218` treats a `{"ramp": ...}` tile as solid for exposure
  (correct — it matches `project.rs:429-442`, and `Ramp(_)` must occlude), but `FACE_CORNERS`
  defines only axis-aligned cube faces, so a ramp draws as an ordinary cube. The script names its
  other known divergence in a `// NOTE:` (the client's top-slice layer) and does not name this one.
  Deferred as a simplification; folded into `what-you-will-see.md` so Wolf is not asked to
  rediscover it.

## Deferred from: code review of story 10-2-the-live-seat-blendermcp-on-gingerspice-spike (2026-08-31)

Four-layer fresh-context review, no coverage holes; baseline `311e169..HEAD` (the story's own commit
range — the frontmatter `baseline_commit` was stale by three merged PRs). The spike's bit-exact
claim was independently reproduced by three layers and holds.

- **`MIN_SUBJECT_LUMA` does not catch a total lighting failure.**
  `scripts/bench/spike_pine_render.py:45`. Both suns at energy 0 still renders
  `subject_luma=34.578` against the 20.0 floor and exits 0, because Cycles treats the world
  backdrop colour as an environment light — the subject stays lit with no key and no fill. Only
  ~1.7x headroom, and it is a side effect of Cycles physics rather than a designed margin. The
  floor's comment ("the asset renders too dark") implies it guards a lighting regression; it does
  not. Belongs to the already-owed "harden `spike_pine_render.py`" item (story 10.2's decision
  record, owed item 3), which currently has no home — see the action-item finding in that story.

- **The other three floors in the spike render bench are decoration for anything short of
  "nothing rendered".** `scripts/bench/spike_pine_render.py:43-46`. Measured headroom against the
  four real assets: `MIN_SUBJECT_FRACTION` (0.02) 3.9-7.8x; `MIN_DISTINCT_COLORS` (32) 325-353x,
  and still 74x with both lights off. `MAX_SUBJECT_FRACTION` (0.90) is untestable by any normal
  content change (real fractions sit at 0.08-0.16) and exists purely as the sRGB/linear trip-wire —
  which it does correctly: reintroducing the documented bug drives it to 0.999770 and exits 1. Not
  a defect, but the guard set should be recalibrated when the script is hardened.

- **Binary data artifacts committed against AC2's own condition.** AC2 and Task 3 commit the
  `.blend`/glTF **iff** handoff candidate (b) wins. Candidate (a) won, and the record calls the
  GLBs "committed as convenience" — the exact thing the condition excludes. The four
  `export/*.glb` are pure redundancy (byte-reproducible from `voxel_pine.py` in ~2.5 s each);
  `tree.glb` earns its place on other grounds, as the evidence for the AC4 revision-mismatch
  finding. Deferred rather than patched: labelling the stale artifact addresses the real harm, and
  deleting committed assets is a call for Wolf, not a review.

- **3.7 MB of next-story assets committed into 10.2's signoff folder.**
  `10-2-signoff/dwarf.mp4` (3.4 MB), `dwarf-animation-reference.jpg`, `dwarf-contact-sheet.jpg`.
  `what-was-found.md:12` states plainly: "Input for a later story; nothing in this one consumes
  it." Outside the story's declared file list and git-permanent. Relevant to 10.5 (dwarves), which
  will want them — so the question is placement, not whether to keep them.

- **The `*:Zone.Identifier` gitignore rule leaves two already-tracked files behind.**
  `.gitignore:39-41`. `_bmad-output/implementation-artifacts/6-1-signoff/6-1-motion-after.png:Zone.Identifier`
  and `...-before.png:Zone.Identifier` are tracked; gitignore never untracks. Pre-existing from 6.1,
  not 10.2's mess, and explicitly left alone per CLAUDE.md ss3. The new rule itself was verified
  correct at every depth and does not disturb the `!_bmad/scripts/session_tokens.py` re-include
  immediately above it.

- **`ASSET_NOTES.md`'s "Generating" block uses relative paths without stating a working
  directory.** `10-2-signoff/ASSET_NOTES.md:10-17` gives `blender --background --python
  voxel_pine.py -- <type> <out.glb>` and `export/SM_VoxelPine_Tree01.glb` with no cwd stated. Folded
  into the `tree.glb` labelling patch if that is taken; recorded here in case it is not.

### Story 10.2's three OWED items — recorded here because they had no durable home

Found at review: `sprint-status.yaml` rules that action-item state lives on GitHub issues labelled
`action-item` "**and nowhere else**". Verified with `gh issue list --label action-item --state all`
— 10 issues, newest #53, **none** of them 10.2's. `action-items.md` has no 10.2 entry either. All
three items below lived only in one story's prose, which is how a deferral gets lost.
**RESOLVED 2026-08-31: issues opened — M2-20 (#57, route:story, the scale constant),
M2-21 (#58, route:undecided, the handover runbook), M2-22 (#59, route:story, hardening the
spike bench). STATUS NOW LIVES ON THOSE ISSUES; the prose below is reasoning only.**
Numbered M2-, not M3-: epics 9 and 10 are ADDED SCOPE INSIDE M2 (Wolf, 2026-08-28), and 8.3
is still the milestone gate. Wolf's ruling
at review (2026-08-31): the handover process and mechanism are real work but **not 10.2's scope**,
so they are recorded, not built. **Issues are NOT opened — that is Wolf's call to make.**

1. **The handover runbook.** Wolf: *"just need to think about handover process at start"* /
   *"templates are first step .. that is not urgent now"*. The content already exists, proven on one
   asset: the standing asset contract and the per-asset brief, both drafted in 10.2's Dev Agent
   Record and applied in `10-2-signoff/ASSET_NOTES.md`. **Caveat found at review:** the story names
   10.3 as its "natural home", but 10.3's epic text is about `docs/tech-art-guidelines.md` contracts,
   not a session handover procedure — so 10.3 will not pick this up on its own.

2. **The metres-per-voxel project constant. BLOCKS ASSET #2.** Currently unset. The tree was built
   at 0.2 m voxels off a 1.2 m dwarf; at that same voxel size the DWARF is 6 voxels tall, which
   cannot carry the beard, belt, tunic panel and lantern the reference sheet draws. Pick it from the
   dwarf's detail needs (~0.1 m or finer), fix it once, let every other asset follow. Second,
   coupled decision: the client's cell is a unit cube (`Cuboid::default()`) while `worldgen.rs`
   grows trees 4–6 cells, against this asset's ~6.3 — so cells-per-asset belongs with it.
   **Caveat found at review:** `epics.md:1505-1506` does name grid scale as blocking 10.4/10.5, but
   that text predates the spike and contains none of the measured finding above. The sprint board's
   claim that 10.3's blocker text "is already right" overstates what 10.3 will actually read.

3. **Hardening `scripts/bench/spike_pine_render.py`** — a test plus a sabotage row, per Task 3's
   stated exception ("if the decision keeps the script, hardening it is the follow-up's first
   task"). The decision keeps it. **This one had no home at all** — no issue, no deferred entry, and
   10.3 is a docs story. Two concrete inputs from this review, both already deferred above: the
   `MIN_SUBJECT_LUMA` floor does not catch a total lighting failure (34.578 against a floor of 20.0,
   ~1.7x and coincidental), and the other three floors are decoration for anything short of "nothing
   rendered".

## Deferred from: code review of 10-6-how-fine-can-we-go (2026-08-31)

- **`--subdiv` is discoverable nowhere and `gui --help` fails** [crates/gui/src/ingest.rs:509].
  Unknown arguments fall through to the port parse, so `gui --help` exits with "invalid digit
  found in string" rather than printing usage. Nothing in `docs/` or `README.md` mentions
  `--subdiv`, and the vehicle card says "read the frame-time overlay" without saying the overlay
  is off by default and toggled with F3 (`ingest.rs:912`). The missing `--help` is pre-existing
  and larger than this story; only the undocumented new flag belongs to 10.6. Raised by the
  Feature Auditor.
- **No test covers `--subdiv 0` or `--subdiv` with a missing value.** The parser rejects both
  correctly at runtime (`ingest.rs:466-478`), so this is a test-coverage gap in CLI parsing
  rather than a defect in this story's code, and it matches the existing coverage level of the
  sibling flags. Raised by the Acceptance Auditor.

## Deferred from: code review of 10-6-how-fine-can-we-go (2026-09-01)

- **Malformed or truncated snapshot raises a raw traceback instead of the bench's own diagnostic** [scripts/bench/resolution_bench.py:66-68, :105-112, :115-133, :531]. `KeyError`/`IndexError` are not in the `except (OSError, ValueError, subprocess.CalledProcessError)` tuple, so a snapshot missing `dims` or `tiles`, or carrying a `tiles` array shorter than `dims` implies, exits 1 with an unfiltered stack trace rather than `resolution bench failed: …`. Verified by running on three malformed fixtures. Deferred because it fails LOUDLY and produces no wrong number — it is not a silent-failure trap. [edge, round 2]
- **AC6's A\* rows come from an `#[ignore]`d test** [crates/sim-core/src/lib.rs]. `resolution_bench_times_existing_astar_on_subdivided_flat_grids` never runs on the gate, so the axis-b path-found column — the reproducible half of that table, and its real finding — has no regression protection. Deferred: acceptable for a measurement instrument, and story 10.6's "costed, not built" guardrail argues against touching `sim-core` further. Revisit if a later story makes the sim grid finer for real. [feature, round 2]
- **Vestigial `SnowCap` match arm in the incremental rebuild branch** [crates/gui/src/project.rs:1173-1183]. `spawn_snow_cap` is called only from the two subdiv ≤ 1 branches, so under `subdiv > 1` — the only condition the incremental loop runs under — the `cap` arm is permanently `None`. Harmless; falls through correctly to the `TerrainChunk` match. Left from before `bace455` moved snow from entities to paint. [blind, round 2]
- **`terrain_positions_near` inherited `terrain_positions_at`'s doc comment** [crates/gui/src/project.rs:1755-1763]. The "client-local draw set at a slice: retain full-depth exposure…" paragraph now documents the restricted-scan function, and `terrain_positions_at` at :1791 has none. [acceptance, round 2]

## Deferred from: 10.6 vehicle observation (2026-09-01)

- **Re-benchmark the fine terrain path UNDER LOAD.** Every figure in 10.6 — fps, per-dig mesh build, boot build — was measured on a nearly-idle world: tick 21, ten entities, five dwarves, and digs issued one at a time by hand. A populated fortress adds dwarves, items, point lights, designations and zones, and digs far more often and in bursts. So 10.6's fps numbers are an UPPER BOUND and its dig frequency an under-count, and the adopted k=4 is chosen with that stated rather than hidden. Wolf, 2026-09-01: "might be of course when we have more things going on it starts to degrade performance so need to benchmark this later on." Owed once there is a fortress worth loading — likely after the M2 gameplay stories, not before. [vehicle, round 2]

## Deferred from: code review of 10-3-the-rules-of-the-look (2026-09-01)

- **Nothing auto-checks any asset that does not already exist.**
  `scripts/tests/test_check_asset.py:52` hardcodes the five committed `.glb` paths. The gate does
  re-check those five on every run — better than assumed — but there is no glob, no discovery and
  no CI (`.github/` does not exist in this repo). `assets/gltf/`, the runtime home the contract
  names at `docs/tech-art-guidelines.md:272`, is created by story 10.5. **10.5 inherits this**: an
  asset landing there is checked by nothing.
- **Nothing hands the asset producer the contract.** Hops 1-2 of the feature path are unwired: no
  generator, hand workflow or MCP session is given the rules at production time.
  `voxel_pine.py:714` cites "the asset contract's clause 6", which resolves to nothing in `docs/`.
  The MCP runbook is explicitly out of scope (issue #58).
- **Batch runs abort at the first bad file.** `scripts/bench/check_asset.py:289` returns on the
  first failure, so a user with ten assets fixes them one round-trip at a time. Spec-consistent
  with AC6's "the first violated clause". Related: a structurally invalid GLB emits no `FIGURES`
  line at all, though AC6 promises one per file.
- **"Three divergent implied values" is two consistent halves plus one stale constant.**
  `docs/tech-art-guidelines.md:181`. The sheet's dwarf reading (12 voxels = 1.20 m = 0.75 cells)
  and its tree reading (measured in 1.6 m cells) are two halves of ONE self-consistent derivation,
  not rival values; the only real divergence is `gui`'s stale `scale: 0.65`. The Dev Notes admit
  this ("it is one stale constant") but the shipped contract text keeps the three-way framing.
  AC3's letter is met. This is the project's recorded "check the upstream reference" pattern.
- **Re-run the tech-art contracts against REAL art.** Wolf, 2026-09-02: "we need to go through
  this again when we start to have real gfx in place." `docs/tech-art-guidelines.md` is written
  against placeholder cubes and one approved concept artifact, and the clauses it marks **eye-only**
  are precisely the ones only real art can settle — aurora colour and fold character, the declared
  voxel multiple's visual read, the intended palette-role read, the solid cut face, downstream-tool
  suitability, figures-vs-signoff comparison. Two measured reasons this is owed rather than
  optional: 96.8% of 10.6's k=4 triangle ceiling is the placeholder detail rule (story 10.6), and
  the round-7 albedo trims were decided by eye on placeholder geometry, so every value in the
  Materials table is a placeholder-era reading. Revisit the whole document — values, budgets and
  the eye-only marks — once 10.4/10.5 land authored terrain, trees and dwarves. Related: the
  standing ruling that art gates visual judgement (Wolf, 2026-08-22).
- ~~**The adopted terrain `k = 4` has no constant and no owner.**~~ **CLOSED 2026-09-08 by Story
  10.8, commit `25f217b`:** `DEFAULT_TERRAIN_SUBDIV` now ships `k = 4`. `docs/tech-art-guidelines.md`
  records 0.4 m terrain visual voxels as an ADOPTED DECISION, but the shipped default is `k = 1`
  — `TerrainSubdivision` is inserted only under `--subdiv` [`crates/gui/src/ingest.rs:203`] and
  consumers fall back via `subdivision.map_or(1, ..)` [`crates/gui/src/project.rs:1108`, `:1184`,
  `:1196`]. Reaching the adopted resolution today requires `--subdiv 4`. Making k=4 the default —
  putting the adopted `k` in one constant so a future evidence-led revision changes one constant
  rather than a grid convention — is owed by whichever story next
  takes terrain rendering; 10.4 (trees) and 10.5 (dwarves) are not natural owners.
  `docs/tech-art-guidelines.md` now carries only a three-line normative note and points here. The
  sentence it used to carry, verbatim, and the reason this entry exists: **"Do not read this
  paragraph as a description of what the client does."** Wolf's ruling
  at 10.6 fixed the adopted value at 4 (k=8 is servable at 100–140 fps but every dig hitches
  38–78 ms against k=4's 5–13 ms). Related: `--subdiv` "is discoverable nowhere and `gui --help`
  fails" (see the earlier entry in this file).
- **10.2's standing-contract clauses 6 and 8 were not ported into the durable contract.**
  Clause 6 (self-verification order; "Exit 0 with no output is not a result"; signed volume vs
  voxel count) and clause 8 (declare known deviations) remain only in
  `10-2-the-live-seat-blendermcp-on-gingerspice-spike.md:570-597`. Clause 7 WAS ported by the
  2026-09-01 review. Consequence to close with them:
  `_bmad-output/implementation-artifacts/10-2-signoff/voxel_pine.py:714` cites "the asset
  contract's clause 6" and that reference now resolves to nothing under `docs/`.

## Deferred from: code review of 10-4-the-trees-look-right-the-pilot (2026-09-02)

- **`authored_bench.py`'s `strip_trees` misses ramp-shaped tree tiles.** It filters only on
  `tile["solid"]`, while `trunk_columns` scans the *unstripped* snapshot through
  `vb.terrain_material`, which checks both `solid` and `ramp` — so a `Tile::Ramp(TreeTrunk)` cell
  would be left as terrain AND get a mesh pine placed over it. Verified unreachable in a generated
  world: `place_ramps` (`crates/sim-core/src/lib.rs:1091`) runs BEFORE `place_trees` (`:1094`) and
  only converts existing terrain surface solids. Real asymmetry, inert today, scratch script.
  [`_bmad-output/implementation-artifacts/10-4-signoff/authored_bench.py:93-100`]
- **`authored_bench.py` clamps out-of-range trunk heights instead of dropping them.**
  `by_height.get(height) or by_height[min(..., key=abs difference)]` maps ANY height into `{4,5,6}`,
  the opposite of `tree_meshes`' deliberate `_ => None`. The bench can therefore render a tree the
  shipped client would draw nothing for. Scratch evidence script, not gated.
  [`10-4-signoff/authored_bench.py:167-170`]
- **`pine_6cell.py --seed` with no value raises an unhandled `IndexError`** where its sibling
  `else` branch raises a clean `SystemExit`. Single-operator evidence script.
  [`10-4-signoff/pine_6cell.py:886-891`]
- **Mesh crowns overhang the 3×3 cell footprint** that `tree_mesh_might_cover` and the foliage ring
  assume. Measured at the shipped 0.625 scale: Tree01 3.125×3.125, Tree02 **3.125×3.375**, Tree03
  2.375×2.125, Tree04R 2.625×2.625 cells — Tree02 overhangs by ~0.19 cell per side. Cosmetic:
  picking marches the voxel grid, so overhanging pixels select the terrain behind them, which is
  consistent with foliage already being non-pickable. Revisit if a tree ever becomes pickable.
  [`crates/gui/src/project.rs:1772`]
- **9.4's vehicle runbook still carries the superseded draw-set figure.**
  `9-4-signoff/task-7-vehicle-runbook.md:13` reads `projected 44984 terrain cubes at z 31` while
  `epic-9-shared-sitting-card.md:59` was updated to 39,936. Defensible as history — the shared card
  calls the 9.4 card history — but both are read at the same sitting, which is how a stale figure
  gets acted on.
- **`build.rs`'s commit stamp went stale for one build.** After a commit, `cargo build` produced a
  binary still stamping the PREVIOUS commit with `-dirty`, despite
  `cargo:rerun-if-changed=../../.git/index`; touching `build.rs` fixed it. Found while regenerating
  10.4's AC5 captures, which is why the capture had to be repeated. M2-7's entire claim is that a
  stamp compiled into the binary cannot go stale — a stamp that silently lags is worse than none,
  because it is trusted. Worth a look at whether the rerun triggers cover the files git actually
  touches on commit. [`crates/gui/build.rs:17-18`]

## Deferred from: Wolf's look review of 10.4's mesh trees (2026-09-02)

- **The tree ROOT reads artificial where the trunk meets the terrain.** Wolf's call on the
  corrected captures, and explicitly NOT 10.4's to fix. Two separable halves, and they belong to
  different kinds of story:
  - **Asset half — the root geometry itself.** The pines are generated by
    `10-2-signoff/voxel_pine.py`; the trunk simply ends at the mesh's base plane. There is no
    flare, no root spread, no irregularity where a real conifer meets ground. Fixing this means
    regenerating the GLBs, so it is an asset story in 10.2's shape, not a client change.
  - **Client half — nothing softens the junction.** `spawn_tree_mesh`
    (`crates/gui/src/project.rs:2205`) places the mesh at `world_to_render(base) - Vec3::Y * 0.5`,
    i.e. exactly on the base cell's floor plane, with no skirt geometry and no terrain blend. Worth
    knowing: the cube trees DID have a ground-level foliage ring and **9.4 removed it**, so the
    thing that used to break that silhouette line is gone and the mesh trees never had a
    replacement. A skirt, a slight sink into the cell, or a scattered base decoration are all
    candidates — none of them measured yet.
  - **The ground foliage ring is the named candidate (Wolf, 2026-09-02) — but read 9.4 before
    touching it.** 9.4 removed that ring on Wolf's OWN second vehicle ruling (*"I see green boxes
    on ground level next to some full trees"*), for three measured reasons: it read as foliage
    lying on the terrain rather than as a tree; it sealed the lower trunk on all four sides so
    **86 of 265 trees — every height-4 tree — drew no trunk at all**; and it broke on slopes,
    using the TRUNK's surface height for all eight neighbours, leaving **285 cubes hanging in the
    air and 296 dropped** across 110 of 265 trees. Reverting that commit would re-import all three.
    **What makes it worth revisiting anyway:** all three defects are artifacts of the ring being
    SIM tiles stamped by `place_trees` at a fixed `surface + 1`. A PRESENTATION-side skirt on the
    mesh is a different mechanism and dodges each by construction — it is not wire state (AD-16
    holds), it cannot seal a trunk because a mesh tree draws one mesh rather than exposed trunk
    cells, and it can read each neighbour column's own surface instead of the trunk's. That is an
    argument for re-opening the question, NOT evidence that a skirt works; it has to be benched and
    put in front of Wolf like any other look change. Also worth carrying forward from 9.4:
    "underground" was measured and DISPROVEN there — all 265 trunks sit flush at
    `base - surface = 1`. Trees READ as sunk when their base line is wrong, which is exactly the
    symptom being reported again now.
  - Wolf named the uniform rotation as part of the same artificial read; that half IS fixed in
    10.4 (per-tree quarter-turn yaw, measured at 116,963 px at delta>=4 against a 46,050 noise
    floor). The root and the terrain blend remain.
  - **Judgement is Wolf's eye on the vehicle**, per the standing rule that art changes need a
    concrete defect and his look. This entry records the defect; it does not propose a fix.

## Deferred from: 10.4 vehicle sitting (2026-09-03)

- **Frame rate varies while dwarves move, and the cause is unattributed.** Wolf on the RTX 4080:
  >100 fps typically, brief drops to ~60 depending on view, varying with dwarf movement. **NFR6 is
  MET** (60 working zoom / 30 full vista), so this is a question about headroom, not a breach, and
  10.4's fps obligation is discharged. Wolf's read is lighting; recorded as a hypothesis because it
  was not measured. Two modes fit the symptom: **clustered lighting** (dwarf lanterns are
  non-shadow-casting `PointLight`s — only the campfire casts, `crates/gui/src/project.rs:497` — so
  the cost is per-fragment clustered evaluation, which fits "depending on view"), and **per-delta
  work on the incremental re-mesh path** (moving dwarves emit deltas every tick, and 10.4's review
  already removed a whole-world sweep costing 43-63 ms per tree-touching delta from exactly that
  path). **One run separates them:** hold a view that shows the dip and pause the daemon (`-` in
  the TUI, `set_speed: paused`; one daemon serves both clients). Lanterns stay, deltas stop —
  fps recovers means the delta path, dips persist means lighting.
- **The near-white ceiling reads 2.2071 % on the vehicle against its 1.5630 % bar** — the worst
  reading taken, and on the venue the constant was calibrated for. The constant is 9.1's. Trees are
  an unlikely cause: the only controlled pair (headless, `2ef194d` 1.6709 % vs HEAD 1.6604 %) moves
  it the other way. **What is missing is a baseline GPU capture** — no `2ef194d` frame has ever been
  taken on this hardware, so venue and content stay confounded. One cross-build and copy settles it.
  **Do not raise the ceiling to clear the panic.**

## Found while closing 10.4: THE SUN IS UNDER THE MAP (2026-09-03)

Wolf, on the vehicle: *"Trees don't really generate shadows I think or maybe it's just hard to see
because of lighting config."* **Measured here, and it is not confined to the trees.**

**The experiment.** Set `shadow_maps_enabled: false` on the only `DirectionalLight`
(`crates/gui/src/ingest.rs:856`), rebuild, capture at boot framing, and diff against the shipped
build — with a same-build control pair for the noise floor, because moving dwarves make every
frame differ. Headless, lavapipe, subdiv 1, 1280x720, `--frames 160`:

| comparison | raw | >=4 | >=16 |
|---|---:|---:|---:|
| **noise** (same build, two runs) | 65,519 | **38,989** | **5,134** |
| shadows ON vs OFF (run a) | 63,941 | 27,200 | 8,734 |
| shadows ON vs OFF (run b) | 63,328 | 30,686 | 7,574 |

**Deleting the entire directional shadow pass moves FEWER pixels than two runs of the same build.**
At delta>=16 it reaches only 1.5-1.7x noise, against the 5.7x / 22.6x this story required before it
would call a change visible. The sun's shadows are not a visible feature of the frame.

**THE CAUSE IS FOUND, AND IT IS NOT SHADOWS AT ALL: THE SUN IS UNDER THE MAP.**

`aurora_light_transform()` (`crates/gui/src/atmosphere.rs:209`) puts the only `DirectionalLight` at
`aurora_core()`, whose height is the **midpoint of the aurora curtain** — `(AURORA_BOTTOM +
AURORA_TOP) * 0.5` with `AURORA_BOTTOM = -162.0` and `AURORA_TOP = 45.0`
(`crates/gui/src/atmosphere.rs:41-43,67-71`). That midpoint is **Y = -58.5**, while the terrain
surface sits at `CAMP_SURFACE_Y = 9.0`. **The sun is parked 67.5 units beneath the world, shining
upward at it.** Every visible surface faces away from it, so the directional contribution is zero —
and shadows of a light that lights nothing are invisible by definition.

The line reads correctly at a glance, which is why it survived: `aurora_core()` IS the centre of
the aurora curtain, and the curtain legitimately hangs from +45 down to -162. Using the curtain's
CENTRE as the sun's position is the error.

**Measured three ways** (headless, lavapipe, subdiv 1, boot framing, `--frames 160`). The
instrument is the frame's luminance distribution, not a pixel diff — two runs of the same build
differ by 0.08 mean and 3 dark pixels out of 921,600, so it resolves far below any real change:

| build | mean luminance | dark (<40) | shade-band (40-89) |
|---|---:|---:|---:|
| shipped, run a | 87.894 | 161,492 | 223,502 |
| shipped, run b — **the noise floor** | 87.973 | 161,495 | 223,412 |
| directional `shadow_maps_enabled: false` | 87.906 | 161,493 | 223,343 |
| `CascadeShadowConfig` max distance 150 -> 500 | 87.865 | 161,489 | 223,492 |
| directional `illuminance: 0.0` — **sun deleted** | 87.815 | 161,489 | 223,560 |
| **sun lifted to Y=200** | **101.188** | **160,432** | **198,034** |

Read the last two rows together. **Deleting the sun entirely changes less than run-to-run noise;
lifting it moves the mean by 13.3, about 170x that noise, and empties 25,468 pixels out of the
shade band.** The light is fine. Its position is wrong.

**A candidate this falsified, recorded because the wrong answer was persuasive.** The first version
of this entry named Bevy's default `CascadeShadowConfig { maximum_distance: 150.0 }` as the
strongest candidate — never set here, and 150 render units is 150 CELLS at this project's one-unit-
per-cell scale (`crates/gui/src/transform.rs:4`). It is a real latent oddity and it fit the symptom
perfectly. **It is not the cause:** setting it to 500 changed the frame by less than noise (row 4).
It was tested before it was believed, and it should stay untested-and-unfixed until something
actually needs it.

**Ambient is NOT the cause either** (the other original candidate): with the sun inert, ambient at
4,500 is currently doing nearly all the lighting work, so its balance against
`directional_illuminance = 22_000` cannot even be judged until the sun is above ground.

### Why this is bigger than a shadow bug

**Every look decision this project has made was made with the sun off.** 9.1's blow-out work, 9.4's
tree colours, 10.3's rules of the look, 10.4's tree judgement, the `NEAR_WHITE_AREA_CEILING`
calibrated on `boot7.png` — all tuned against a scene lit by ambient and point lights alone.
Raising the sun moves mean luminance by ~15 % and will move the near-white figure with it. **That
does not invalidate those decisions, but it moves the ground they stand on**, and any of them may
need re-judging afterwards. Whoever fixes this should expect to re-open the ceiling, not just
the light.

**Not 10.4's, and deliberately NOT fixed here.** The one-line change is known and measured, but
raising the sun is the largest look change anyone has proposed on this project — it needs its own
story, a bench, and Wolf's eye, exactly like any other. It also probably explains part of the
tree-root reading filed on 2026-09-02: an object casting no ground shadow has nothing anchoring it
to the terrain, so the root/junction complaint and this may be one defect seen twice.

**The measurement limits, stated.** Software rendering, boot framing, one subdivision. The luminance
instrument is venue-dependent in absolute terms; the ratios against the same-venue noise floor are
what carry the argument. The *code* facts — the light's height and the surface's height — are
venue-independent and are the actual finding.

## Deferred from: 10.7, the near-white ceiling's calibration frame is gone (2026-09-03)

- **`NEAR_WHITE_AREA_CEILING` was already breached before story 10.7 started, on both venues, and
  10.7 does not touch it (AC7).** Filed here because a pre-existing breach with no home is a
  panic everyone learns to step over. **Measured, headless, `gui --headless --subdiv 1 --frames 160`:**

  | build | near-white area | ceiling | exit |
  |---|---:|---:|---|
  | `47139fa`, sun below horizon (run a / run b) | 1.8757 % / 1.7755 % | 1.5630 % | 101 |
  | 10.7's approved `+17.66°` sun (run a / run b) | 2.2546 % / 2.2541 % | 1.5630 % | 101 |

  The vehicle reads **2.2071 %** on the shipped build (10.4's sitting, entry above), so the breach
  is not a headless artefact. Raising the sun made it worse — expectedly, a lit valley has more
  bright pixels — but **it did not cause it**: the shipped build breaches by 20 % with the sun
  under the map.

- **The real finding is not the breach, it is the calibration.** The ceiling is 9.1's, calibrated
  on `boot7.png` — **a frame rendered with the sun below the horizon**, like every other look
  decision on this project before 10.7. The constant does not merely need raising to fit a new
  scene; **its calibration frame no longer represents the game**, so re-deriving it means picking a
  new reference frame under the sun, not scaling the old number. That is a look decision needing
  Wolf's eye and a bench, i.e. its own story — and it is the same shape as the ambient balance that
  10.7's Task 4 was explicitly forbidden from touching for the same reason.

- **Do not raise the constant to clear the panic.** The check saves the PNG before it validates
  (`capture.rs:1250-1253`), so every capture stays usable at exit 101; the panic costs evidence
  nothing today. Whoever takes this needs one baseline capture on the calibration venue plus a new
  reference frame under the approved sun, and should re-read 9.1 before moving a digit.

## Found at 10.7's vehicle sitting: BLACK QUADS AT BOX BOTTOMS, ONLY AT SUBDIV > 1 (2026-09-03)

Wolf, on the vehicle, after 10.7 raised the sun: *"shadows for terrain work with subdiv 1 without
an issue.. with higher subdivs there are some black hard artifacts"*, and on being asked:
*"I don't mean tree shadows actually but there are some black artifacts in box bottoms or something
like that.. probably terrain shadows wrongly rendered in case of higher subdiv"*.

**What is actually on screen.** At `--subdiv > 1`, a **pure-black, hard-edged quad sits at the base
of nearly every pine trunk**, and the dark banding along each terrace step is far harder than at
`--subdiv 1`. At `--subdiv 1`, in the same region at the same framing, **there are none**.

**Evidence, all committed to `10-7-signoff/`:**

| file | what it is |
|---|---|
| `vehicle-subdiv-artifacts-2026-09-03.png` | Wolf's own vehicle screenshot, 3825x1523, RTX 4080 |
| `subdiv-artifact-headless-subdiv2.png` | matched crop, headless devpod, `--subdiv 2` — black quads at trunk bases |
| `subdiv-artifact-headless-subdiv1.png` | the SAME region and framing at `--subdiv 1` — clean |
| `candidate-client-subdiv2.png` | the full headless `--subdiv 2` capture the crops come from |

**IT REPRODUCES HEADLESS IN THE DEVPOD.** The signature in `subdiv-artifact-headless-subdiv2.png`
is the same as the vehicle's, so whoever takes this can **iterate here** and needs the vehicle only
for the final look judgement. That is the difference between a cheap story and an expensive one.

**CAUSE NARROWED 2026-09-03 (orchestrator, measured). IT IS NOT LIGHTING — THEY ARE HOLES.**
The dark quads are `rgb(5, 12, 28)`, which is **exactly `SKY_RGB`**. They are not shadows and not a
dark material: they are **sky showing through missing geometry**. Two measurements settle it:

- **Shadow maps OFF changes nothing.** Rebuilt with `shadow_maps_enabled: false` at `--subdiv 2`,
  identical geometry (`chunks=118 faces=227110 triangles=151062`): sky-coloured terrain pixels
  9,685 vs 9,700 with shadows on — a 15-pixel difference, i.e. noise. The quads are in the same
  places, the same shapes. Evidence: `probe-subdiv2-shadows-off.png` and its crop.
- **The excess is only at `--subdiv > 1`.** Sky-coloured pixels below the skyline: 9,147 at
  `--subdiv 2` against 7,990 at `--subdiv 1` — **~1,157 pixels of hole**, on frames whose framing
  and content are otherwise identical.

**FAMILY 1 (shadow bias / cascade) IS FALSIFIED.** Do not spend time there. As a side-effect this
also means the void `CascadeShadowConfig` falsification no longer needs re-running for this defect.

**LEADING HYPOTHESIS — verify it, do not assume it.** The tree-cell exclusion is the same predicate
on both render paths (`is_mesh_drawn_tree` = `is_tree() && cover.covers()`, used at
`project.rs:740`, `:817`, `:1305`, `:2268`), so the exclusion is not asymmetric. What differs is
what each path draws *after* excluding: a `Cuboid` is a complete six-face box, so removing one
leaves every neighbour's faces intact and the gap is filled visually; the greedy chunk mesher only
emits faces at height/material transitions, so **removing a column can leave no face at all where
that column's sides used to be** — and you see through into the box. That is exactly the shape of
Wolf's "black artifacts in box bottoms", and it is the same DEFECT CLASS as 10.4's "drawn by
NEITHER path" hole that `TreeCover` was introduced to close, one render path over.

**The guard AC12 needs writes itself from this finding:** count sky-coloured pixels inside the
terrain silhouette. A hole is sky where terrain should be — a property that exists only in the
drawing, which is precisely what a geometry count cannot see.

**Superseded below — the two families as originally filed, kept for the record:**
1. **Shadow-map bias / cascade behaviour on the chunk-mesher path.** At `--subdiv > 1` terrain goes
   through the chunk mesher instead of per-cell `Cuboid`s, so the geometry is finer and the bias
   tuned for the coarse path may self-shadow. `CascadeShadowConfig` was measured and FALSIFIED in
   10.7's investigation (`probe-cascade-max-500-FALSIFIED.png`) — but that was measured **with the
   sun below the horizon**, i.e. with nothing casting, so **that falsification is void for this
   question** and must be re-run under the approved sun before it is quoted again.
2. **Unlit faces out of the mesher.** `emit_quad` (`crates/gui/src/project.rs:1040-1085`) gives all
   four vertices one face normal and picks winding by `key.sign`. The comment there records that
   the winding was inverted on every axis and both signs until it was fixed — and it was fixed
   against **culling**, i.e. against faces being VISIBLE, which is winding-blind to lighting.
   Nothing yet asserts that a mesher face is LIT the way the equivalent `Cuboid` face is.

**Why this could not have been caught before 10.7.** With the sun 6.42° below the horizon nothing
cast anything and every face was ambient fill, so no build before this one could show it. It is a
latent defect the sun revealed, exactly as 10.4's vehicle sitting revealed the sun itself.

**It is not shipping broken today** — the client default is `--subdiv 1` (`project.rs:53`), which is
the clean path and the one 10.7's AC4 measured. **But it is on the adopted road**: 10.6 ruled k=4,
and k>1 *is* this path. Whoever schedules 10.6's adoption inherits this.

**How 10.7's own evidence missed it.** Task 4's subtask read *"Lighting is per-scene, not per-path,
so confirm rather than assume — capture at both and say so."* Both captures were taken, the
`--subdiv 2` one was committed, and the conclusion was drawn from `chunks=118 faces=227110
triangles=151062` — **the counts, never the picture**. The artifact was sitting in the story's own
committed evidence for the whole review window. Counts are winding-blind and they are lighting-blind
too; a "capture both and confirm" subtask needs an assertion about the PIXELS, not the geometry.

## Found while closing 10.7: the metrics ledger's quota column is the WRONG WINDOW (2026-09-03)

**STATUS 2026-09-03, Wolf: KNOWN AND ALREADY FIXED UPSTREAM in forge-process. It is NOT to be
fixed here, and it is waiting on a forge sync that will happen at a good moment, not now. Do not
re-file it and do not raise it again — the record below is kept for the frostvein-side figures
only.**

**`session_tokens.py` reads `rate_limits.primary.used_percent` and labels it the weekly quota.**
On this account `primary` is the **300-minute (5-hour)** window and `secondary` is the
**10080-minute (7-day)** one — read straight off a live rollout:

```
"primary":   {"used_percent": 0.0,  "window_minutes": 300,   "resets_at": 1788451268}
"secondary": {"used_percent": 67.0, "window_minutes": 10080, "resets_at": 1788766582}
```

So **every `quota_pp` figure in every metrics file is the 5-hour number wearing the weekly label.**
Measured on 10.7's two dev runs: the ledger rows read `23pp` and `22pp`; the weekly window actually
moved `67% -> 70%` and `70% -> 74%`, i.e. **3 and 4 points**. The 5-hour figures were right; the
column heading and the docstring at `_bmad/scripts/session_tokens.py:281` are wrong.

**Why this matters beyond tidiness.** `quota_pp` exists because it is *the axis that actually binds*
for Codex — the ledger header says so explicitly and tells readers `est_usd` is not a substitute.
A story that reads "burned 23 points of the weekly quota" when it burned 3 will make scheduling
decisions that are wrong by 8x, in the cautious direction.

**AND IT MAY HAVE ALREADY DONE SO.** Story 8.2's record says *"THIS STORY CONSUMED THE ENTIRE
WEEKLY CODEX QUOTA: 0% -> 100%"*, and the Epic 3 retro says 3.2 ate *"~51-60 percentage points of a
full week's quota"* and blocked the next story's dev for six days. **If those readings came from
`primary`, they were 5-hour windows and both conclusions are overstated** — though the six-day block
is real and fits a weekly exhaustion, so this is a question to settle, not an answer. **NOT YET
CHECKED**: read `secondary.used_percent` from 8.2's and 3.2's rollouts directly; do not re-derive
it from the ledger, which is the thing under suspicion.

**Fix is small and has a trap.** Report both windows, named by their `window_minutes` rather than by
position — `primary`/`secondary` are an ordering, not a meaning, and a plan change could swap them.
The tests pin a real rollout line verbatim (deliberately), so extend that fixture rather than
writing a synthetic one.

## Proposed instrument, out of 10.7's vehicle sitting: per-source light toggles (2026-09-03)

Wolf, 2026-09-03: *"maybe to be test more we should be able to turn on/off different light sources
separately?"* **Recommended, and the case is now concrete rather than speculative.**

Today the only way to attribute a lighting effect is to **delete a light and rebuild** — which is
literally how the sun-under-the-map defect was found ("deleting it entirely moves the frame LESS
than run-to-run noise"). That is a source edit, a rebuild and a fresh capture per question.

**Three concrete uses already exist, which is what clears the YAGNI bar** (no abstraction before a
third case):
1. **10.7's own black-quad defect** — is it the sun's shadow map, or the campfire/lantern
   `PointLight`s? One run with only the sun on answers it. Currently: two rebuilds.
2. **The deferred ambient-balance question** — 10.7 was forbidden from touching
   `ambient_brightness`/`directional_illuminance` because ambient cannot be judged until the sun is
   up. It is up now, and separating ambient from directional is exactly this flag.
3. **Wolf's own reading at the sitting** — *"camp fire and lanterns are lighting I think"* was a
   hypothesis he could not test from the seat. This turns it into one run.

**Shape, and keep it this small:** a `--lights <list>` flag naming which sources are active
(`sun`, `campfire`, `lanterns`, `ambient`), defaulting to all. It is an instrument, **not** a config
system — no file, no plugin, no runtime toggling. **Its own test is not optional** (this project's
instrument rule): each named source, switched off alone, must measurably change the frame, and the
flag must reject a name it does not know rather than silently ignoring it. An untested instrument
manufactures false evidence rather than merely missing true evidence.

## Measured 2026-09-03: THE CAMP'S WARM SIGNATURE IS MOSTLY TORCHES, NOT THE CAMPFIRE

Wolf, on being handed the new toggles: *"i just wonder how much time we spent for tweaking campfire
intensity and actually it was all about torches"*. **Measured, and he is substantially right.**
This became measurable only today: torches were hardcoded lit until F9 existed, so no run in this
project's history could separate them.

`camp_emitters` (`sim-core/src/lib.rs:1564`) puts **four torches at ±2 cells on the diagonals around
the campfire**. Campfire 25,000,000 lm / range 28; each torch 14,000,000 / range 20, so the ring
carries **56M lm against the fire's 25M**, spread across the very pool that was tuned.

Headless `--subdiv 1 --frames 160`, one build per treatment, figures from the capture range check:

| treatment | warm-lit px | ground median | near-white | blown-pool |
|---|---:|---:|---:|---:|
| all on (a / b) | 19,341 / 20,117 | 135 | 2.28 / 2.23 % | 1.158 / 1.157 % |
| campfire off | 20,009 | 133 | 2.09 % | 1.145 % |
| torches off | 9,264 | 123 | 1.85 % | 1.039 % |
| torches **and** campfire off | 6,956 | 118 | 1.51 % | 0.805 % |

**Marginal contributions, taken with the confounder removed** — the second column is the trap: with
torches lit, the campfire's whole contribution is invisible.

| | warm-lit px | blown-pool |
|---|---:|---:|
| torches | **-10,436** | -0.118 pp |
| campfire, torches still lit | +300 (nil, swamped) | -0.012 pp |
| campfire, torches already off | -2,308 | **-0.234 pp** |

**The nuance matters, so state it precisely rather than as "it was all torches":**
- **Warm-lit pixel count is a torch detector.** 10,436 against the campfire's 2,308 — **4.5 : 1**.
  This is the metric `WARM_PIXEL_FLOOR` guards.
- **The blown white core is the campfire's**, and by a factor of two: 0.234 pp against 0.118 pp.
  That is consistent with the tuning note in `light_properties` ("72M lm blew a ~9-tile pool to flat
  white"), so that pass was aimed at the right knob for the thing it was looking at.
- **The breached near-white ceiling is split roughly evenly** — 0.40 pp torches, 0.34 pp campfire.

**CONSEQUENCE FOR THE DEFERRED NEAR-WHITE STORY** (§ "10.7, the near-white ceiling's calibration
frame is gone"): about **40 % of the breach is four torches nobody has ever examined**, and every
tuning pass on record moved the campfire. Whoever takes it should start by measuring the torch ring,
not the fire — and now can, with F9.

**The generalisable trap:** four small identical emitters around one big one are invisible to
single-light reasoning and to any measurement that cannot switch them off. The campfire was the
named thing, so it got the attention; the ring outweighed it 2:1 in lumens and nothing in the
project could see it. **Before tuning an emitter, switch off everything else that emits nearby** —
that is now one keypress.

## Raised at 10.8: A BIGGER WORLD, AND THE TWO VERY DIFFERENT COSTS OF ONE (2026-09-08)

- **Wolf, on hiding the world edge: "yes eventually just need to make bigger world I think".**
  He is right that distance solves it, and the numbers say it is a NEAR MISS rather than a wild
  mismatch — which is the useful part:

  ```
  128x128x32    524,288 cells   205 m across   far edge ~192 m from the boot camera
  192x192x32  1,179,648 cells   307 m across   far edge ~244 m
  256x256x32  2,097,152 cells   410 m across   far edge ~295 m
  fog saturates at 210 (code) or 155 (what docs/tech-art-guidelines.md:251-254 claims)
  ```

  At 128 the far edge lands at ~192 m against a fog that finishes at 210. **It shows because it
  misses by about 18 m.** Either lever closes it: grow the world past the fog, or fix the fog to
  finish before the world (the doc's own 155 already does, and that discrepancy is its own open
  finding — see 10.8's record).

  **THE COST SPLITS IN TWO AND ONLY ONE HALF IS EXPENSIVE.** A bigger SIMULATED world is 2.25x
  cells at 192 and 4x at 256, and the protocol sends TILES in the snapshot on connect (AD-3), so
  the wire cost, worldgen, pathfinding and mirror memory all scale with it. A bigger VISUAL world
  — a non-simulated backdrop skirt beyond the play area — costs triangles and nothing else, and
  **the edge problem only needs the visual half.** Deciding which one is wanted is the actual
  question; "bigger world" reads as one thing and is two.
  **Revisit trigger:** whoever picks up Ruling 3's diorama defect, or the first story that wants
  more play area for its own sake. Not before the fog doc-vs-code disagreement is settled, because
  that decides whether any world growth is needed at all.

## Ruled out of 10.8 as a MECHANISM: SNOWFALL THAT FILLS THE VIEW AT ANY ANGLE (2026-09-09)

- **Ruling 3 defect (b), *"snowfall does not start from the top of the screen depending view
  angle"*, cannot be fixed by moving a constant.** Wolf asked directly: *"possible from all view
  angles?"* — **no.** Flakes spawn in a FIXED disc (`atmosphere.rs:182-196`): radius
  `SNOWFLAKE_DISC_RADIUS 48.0` around `CAMP_FOCUS`, heights `11.0` to `11.0 +
  SNOWFLAKE_FALL_SPAN 20.0`. Any camera that looks above that ceiling or past that edge sees the
  field END, and that is the mechanism rather than a badly chosen number. Widening the disc and
  the band buys more angles and costs density, because the same `SNOWFLAKE_COUNT 96` then has a
  larger volume to fill — so it trades one defect for a thinner snowfall.
  **Making it true at ANY angle means anchoring the field to the CAMERA** so it always fills the
  frustum, which is how weather is normally done and is a mechanism, not a constant. AC15
  authorises constants only, which is why 10.8 recorded it instead of building it.
  **Revisit trigger: Epic 11.2** (DoF and volumetric haze), which is where the atmosphere
  mechanisms live. If a cheaper answer is wanted first, Wolf naming the framings he actually uses
  would let the disc and band be sized to cover those — that IS a constant change, and it closes
  the defect for the views that matter without pretending to close it for all of them.

## Raised at 10.8's opening sitting: SNOW AS AN ACCRETING LAYER, NOT A SURFACE RULE (2026-09-08)

- **Settled snow should be a layer that grows over time and reveals stone when dug.** Wolf, ruling
  on 10.8's Ruling 2 (verbatim): *"How snow works really.. in dream case there would be a separate
  layer of snow growing to some extend over time ..if digged then ofc under that should be
  stone.. so maybe yes flank-k4 is closer to target but maybe snow layer it bit too thick?"*
  **This is a SIM-SIDE feature, not a client look constant, which is why 10.8 did not take it:**
  today snow is a rendering decision made per exposed face — at k=1 a `snow_cap_mesh` slab
  (`project.rs:335, 1937`) and at k>1 a material painted on top faces (`project.rs:940-975`) — and
  neither is a tile, so neither can be dug, accumulate, or sit above stone as a distinct
  substance. A real layer means depth in the world state, which is `sim-core` and `protocol` work,
  a new tile or a per-column snow depth, and only then a client rule that draws it.
  **What 10.8 DID settle:** Ruling 2 adopted the k=4 flank rule, stone flanks under a snow cap,
  and the k=1 slab path was made to match (AC14, `990a65a`).

  **CORRECTION, 2026-09-09 — Ruling 2's answer to the *"bit too thick"* half was INCOMPLETE, and
  the correction is the reason Wolf called for a separate terrain story.** The ruling said the
  cap has no thickness and concluded the depth the eye reads is therefore the detail carving
  (`project.rs:1159`, a MEASUREMENT STAND-IN). The first clause is true and now verified — the
  k>1 mesher's lateral faces take `owner`, the cell's own slot, and never `SnowCap`, so the cap
  is genuinely paint with zero thickness. **The conclusion does not follow.** The dominant cause
  is in the SIM, not the renderer:

  ```
  worldgen.rs:100   let surface = if rng.random::<bool>() { Material::Snow } else { Material::Ice };
                    tiles[index(dims, x, y, height)] = Tile::Solid(surface);
  ```

  **Every surface tile is a full solid cell of Snow or Ice**, one whole cell thick (~2.26 m), on a
  coin flip. So the thickness Wolf sees is a real one-cell snow layer that no 10.8 constant can
  thin and no renderer change can fix — and `has_snow_cap` then puts a snow cap on top of it,
  because it explicitly allows snow to settle on snow. The same fact explains the *"silvered
  walls"* he saw at `--subdiv 1` on 2026-09-09: those are the snow CELL's own cube faces, not the
  cap's, so AC14 removing the cap's four snow sides could not and did not change them. **Nothing
  was lost; the cap fix is intact and pinned.**

  Note how close the shipped world already is to the dream case: the layer exists, and digging it
  does reveal soil and then stone (`worldgen.rs:92-96`). What is missing is that it is generated
  once rather than accreting.

  **WOLF'S CALL, 2026-09-09: this gets its own terrain story** — *"I think we need to have a
  separate terrain story anyway"*, immediately after *"even with 4 the layer that looks like snow
  is too thick"* and *"but no need to fix it now"*. **Nothing is to be tuned before that story.**
  **Revisit trigger:** that story being written, or the first M3 story that touches terrain
  materials in the simulation. It now has a concrete first question — whether the surface layer
  should be a full cell at all — which is a worldgen decision, not a look constant.

## Found at 10.7's second sitting: THE TWO RENDER PATHS DISAGREE ABOUT SNOW'S FLANKS (2026-09-03)

**DEFERRED BY WOLF, 2026-09-03: *"need to think how snow and rock will work together in some other
story not this"*. This is NOT 10.7's and is not an open defect in it. It is a look question awaiting
Wolf's thinking, and it gets its own story when he has decided what he wants. A reviewer meeting the
dark flanks at `--subdiv > 1` should read this entry and move on rather than filing it again.**

Wolf, on the fixed subdiv-2 build: *"still bottom of the blocks have different color than rest of
the blocks with higher subdiv .. maybe it is in purpose?"* **Half on purpose, and that is the
problem.** Measured in one terrace region (140x90 px), by palette rather than by eye:

| | subdiv 1 | subdiv 2 |
|---|---|---|
| terrace tops | `rgb(75,102,150)` luma 99 | the same |
| **risers / flanks** | **no dark colour present at all** | **`rgb(52,60,78)` luma 59, 4.3 % of the region** |

`(52,60,78)` is `Material::Stone (60,70,92)` under this light. So **a snow cell's vertical faces are
SNOW at `--subdiv 1` and ROCK at `--subdiv > 1`.**

**Each path is behaving as designed, and no one decided they should differ.**
- The coarse path draws the whole cell in its own material and lays a separate `snow_cap_mesh` slab
  (1.02 x 0.08 x 1.02) on top, so the flanks are snow-coloured.
- The fine path deliberately dropped the slab — it is cell-scale, sits at the coarse top while the
  fine surface is a pit deeper, and "covers 102 % of the cell so it hides 17.9 % of the very detail
  this path exists to draw" — and paints snow onto TOP FACES only.
  `a_capped_cell_paints_snow_on_its_top_faces_and_rock_everywhere_else` pins exactly that, down to
  the assertion "covered terrain keeps its dark flank".

Both rules are defensible on their own. **What was never decided is that the world should LOOK
different at the two fidelities** — and 10.6 adopted k=4 as the target, so this is the look the game
moves to. Snow blocks gain hard dark stone flanks; that is a material change to the terrain's
appearance, not a detail.

**It needs Wolf's eye, not an engineer's guess** — snow settling on tops and not on vertical faces is
arguably the more truthful rule, which is an argument for the FINE path being right and the coarse
one being the stale look. Note also that the fine path's top-face detail carving is labelled in
source as "a MEASUREMENT STAND-IN for 10.4's authored terrain look, NOT a visual decision"
(`project.rs:995`), so some of what the eye reads at `--subdiv > 1` is placeholder by its own
admission. Whoever takes this should put the two side by side at the same framing and ask which is
the intended winter, then make the loser match — rather than leaving the answer to depend on a flag.

## Deferred from: code review of 10-7-the-sun-lights-the-valley (2026-09-03)

Four-layer review, no coverage holes. All seven are LOW and none is caused by 10.7's own change;
they are recorded here rather than patched, per the review-cost LOW-tail cap.

- **`TreeCover`'s ring overlap depends on a `sim-core` spacing constant nothing ties it to**
  (`crates/gui/src/project.rs:1934`). `TreeCover::covers` ORs a 3x3 ring over every stored base with
  no check that the covered cell belongs to that base's own column. It is sound only because
  `worldgen.rs:186-187` rejects any trunk within Chebyshev distance 2, keeping trunks 3 apart — an
  invariant enforced in `sim-core` and documented only as a comment in `gui`, with no test tying the
  two crates together. Loosen the worldgen spacing to 1 and a rejected (gapped) trunk column falls
  inside an accepted neighbour's footprint, `is_mesh_drawn_tree` reports true for a cell no mesh
  draws, and the tree vanishes — drawn by neither path, with every `gui` test green. 10.7 did not
  create this; it added three more consumers of it (the `occludes_terrain` sites). A cross-crate
  assertion on the spacing would close it.
- **The Python bench oracle is bounds-only, with wide bands**
  (`scripts/tests/test_valley_bench.py:186`). The replaced test derived its expected value
  independently from `AURORA_BOTTOM`/`AURORA_TOP`; the new one calls `sun_direction()` and checks
  only `direction[1] < -0.15`, `direction[0] > 0.5` and unit length. `direction[0] > 0.5` accepts
  azimuth 0-60 degrees, so a materially drifted value still passes. The exact constants are pinned
  by `bench_contract.rs`, so this is belt-and-braces rather than an open hole.
- **`light_controls` skips the explicit ordering annotation the rest of the file uses**
  (`crates/gui/src/ingest.rs:498`). It writes the `LightingToggles` resource that
  `apply_lighting_toggles` reads, but carries no `.after(...)` — unlike every other ordering-sensitive
  system in the file, which states its constraint and why. Not proven broken: the relevant test passed
  25/25 reruns. The risk is that a future re-registration reorders it without failing loudly.
- **The `is_mesh_drawn_tree(neighbour)` tie-break no longer does distinguishable work**
  (`crates/gui/src/project.rs:849`). With `solid = occludes_terrain(neighbour)`, a mesh-drawn tree
  neighbour now always yields `false`, forcing `floor = 0`, so the tie (`top == floor`) is reachable
  only at `top == 0` — which the `else` branch's `if low >= high { continue; }` already handles
  identically. Not a functional defect; a comprehension hazard, since a maintainer who believes that
  branch still guards a live case for trees would be wrong. A `// NOTE:` would settle it.
- **Toggle-off-then-a-delta-spawns-a-new-light is uncovered** (`crates/gui/src/ingest.rs:1083`).
  `lighting_keys_change_the_live_scene_and_its_readout` toggles pre-existing fixture entities only.
  Ordering suggests a source switched off before a new campfire or torch arrives is corrected in the
  same frame — `reconcile_projection` sits earlier in the `ProjectionSet` chain that
  `apply_lighting_toggles` runs after — and adjacent passing tests depend on that same
  spawn-then-same-frame interaction, but this exact path is pinned by nothing.
- **Unlit contributors are bright in an all-off frame, keyless and absent from the readout**
  (`crates/gui/src/atmosphere.rs:258-280`). Snowflakes, stars and the aurora curtain are
  `unlit: true`: they emit pixels but illuminate no geometry, so no toggle reaches them and none is
  listed in the readout. In the measured all-off frame the snowflakes remain conspicuously bright
  grey squares against a black valley. AC10's point is that a frame can never be judged without
  knowing which sources were lit; someone judging a low-light frame will see light the readout says
  is off. One line in the readout or the vehicle runbook would close it.
- **No mutation row covers the emissive branch**
  (`_bmad-output/implementation-artifacts/mutations/10-7-the-sun-lights-the-valley.sh`). The emissive
  assignment is the fix for Wolf's actual complaint and its restore assertion was verified
  non-vacuous by hand (stubbing the assignment reddens the exact assertion), but that check is
  recorded in prose and not carried by a row. All 7 existing rows were verified to still apply at
  HEAD during this review, so none is stale.

## Surfaced at 10.7's pre-merge vehicle sitting (2026-09-04)

- **FOUR LARGE ENCLOSED-SKY HOLES AT THE RIDGE, AT BOTH SUBDIVISIONS, AND THEY PREDATE 10.7.**
  945 / 525 / 294 / 186 px at `--subdiv 2` and the same four at `--subdiv 1` (801 / 363 / 232 / 217),
  clustered at `x 164-325` and `x 1096-1151`, `y 257-301` at the boot framing — up on the far ridge
  where the terrain meets the sky. Measured with `10-7-signoff/enclosed.py`; painted magenta in
  `10-7-signoff/wolf-sitting-sd1-holes-marked.png`. **They are byte-identical in
  `control-shipped-a-e930d07.png`**, a capture of the shipped build taken before any change in story
  10.7, so this story neither caused them nor touched them. These are what Wolf saw as "2-3 black
  holes on top of terrain cubes" — they are by far the largest holes on screen, ~1,650 px of the
  1,650 px total at the shipped `--subdiv 1`. **Cause NOT diagnosed. Do not presuppose one** — the
  two candidates not yet separated are a missing terrain face at the world's outer boundary, and
  sky beyond the world's edge enclosed by trees standing past the last terrain cell. Distinguishing
  them needs the geometry, not the pixels. **Revisit trigger:** whoever picks up the AC12 remainder;
  it wants its own story, because it is a different mesher question from the trunk-base family and
  it affects the shipped default, which the trunk-base family does not.
- **`holes.py` and `pixel_guard.rs::interior_sky` measure open sky, not interior sky.** Their
  per-column silhouette rule never engages, because the night sky is a gradient and no column's
  topmost pixel is ever exactly `SKY_RGB` — the silhouette resolves at `y <= 19` in all 1,280
  columns. Superseded by `10-7-signoff/enclosed.py` (border flood fill, 0 px noise floor). Left
  here as the entry that says the OLD figures in this story and in `pixel_guard.rs` are readings of
  a different quantity, so nobody re-derives a conclusion from them. See the story's
  "AC12 IS NOT MET" section for the arithmetic.

## Deferred from: code review of 10-5b-the-art-iteration-loop (joint with 10-5) — 2026-09-07

Joint four-layer review of Part A + Part B. All ten below are LOW and go straight here per the
review-cost rule (no patch, no covering test, no re-gate). The HIGH/MED findings and the three
decision-needed items live in the story file's Review Findings section, not here.

- **`toggle_pause` and `send_commands` share `ResMut<PendingCommands>` with no enforced relative
  order** (`crates/gui/src/ingest.rs:572`). Each is ordered against a different upstream system,
  neither against the other. The comment's claim that a space press "reaches the daemon on the same
  frame" rests on Bevy's implementation-defined tie-break, not a real constraint — and ambiguity
  detection defaults to `LogLevel::Ignore`, so it would resolve silently either way.
- **`entity_appearance(EntityKind::Dwarf).color` is dead for the live render path**
  (`crates/gui/src/appearance.rs:290`). The dwarf now draws via `WorldAssetRoot`; the cube material
  carrying that colour is still built at startup and attached to nothing. Harmless, but it is the
  "constant nothing reads any more" shape.
- **The "dwarves" counters count scene-rendered `WorldProjected` entities, not dwarves**
  (`crates/gui/src/ingest.rs:1405`, `crates/gui/src/project.rs:2391`). Correct today because
  dwarves are the only scene-drawn kind. The moment a second one exists, both the perf column and
  the startup line silently report a mixed total under a name that says "dwarves" — the exact trap
  `perf.rs:34` warns about for the `terrain` field, not applied here.
- **`launch-gui.ps1` assumes both `git rev-parse --short` calls pick the same abbreviation length.**
  Neither side pins `--abbrev=N`, and git auto-scales by object count. Fails SAFE (over-rejects, it
  cannot accept a wrong binary), which is why it is deferred rather than patched.
- **`entity_draw_offset`'s non-Dwarf arm is exercised only through `Torch`, never `Campfire`**
  (`crates/gui/tests/headless.rs`). Same code path, so low value — but `Campfire` is the one enum
  member the new test never names.
- **Part A's File List calls `assets/gltf/SM_VoxelDwarf_Miner01.glb` "NEW".** It existed on `main`
  at 16,688 bytes (added at `ef44d98`) and was OVERWRITTEN with 1,009,476. `1528360`'s commit
  message says so plainly ("TWO ROUNDS STALE"); the story record does not. Two different meshes
  have now shared this name in this repo — see [[superseded-artifact-identity-collision]].
- **A mutation row's label overstates what it sabotages** (`mutations/10-5b-the-art-iteration-loop.sh`).
  The row "rows are buffered instead of written" replaces the row content with an empty string; it
  blanks content, it does not introduce buffering. The durability property IS genuinely pinned
  elsewhere, so the KILLED verdict is real — but the row does not prove the thing its name claims.
- **AC6 says "both startup lines"; the test asserts one** (`crates/gui/tests/pixel_guard.rs:279`).
  Only `gui dwarves:` is read. Both lines read the same `source` local, so the risk is small, but
  the trees line's `source=` is pinned by nothing.
- **`--assets` existence is not checked at parse time** (`crates/gui/src/ingest.rs:789`; only
  `is_absolute` is checked). A typo yields a client with no trees and no dwarves whose only
  complaint is `scenes_loaded=false` after `TREE_REPORT_DEADLINE_FRAMES = 600` — about 12 minutes
  on this venue. The launcher checks; a hand-run does not.
- **No `--help`, and the new flags are undocumented outside the story.** An unrecognised flag falls
  through to the port branch (`crates/gui/src/ingest.rs:806`) and reports `invalid port`.
  `--assets`, `--perf-log` and `--version` appear only in the story file and `launch-gui.ps1`'s
  comment header; the README documents no `gui` flags at all.

## Deferred from: code review of 10-9-the-land-reads-natural (2026-09-10)

- **`apply_lake`'s `.expect("lake footprint is non-empty")` is a new, undocumented panic surface.**
  `crates/sim-core/src/worldgen.rs:141`, reached from `crates/sim-core/src/lib.rs:1140`.
  `World::generate`'s doc comment (`lib.rs:1122-1129`) deliberately enumerates the panics small
  worlds hit and says small-world support "arrives when a scenario test actually needs one". This
  adds a THIRD panic that fires EARLIER in the call order than both documented ones, and the list
  was not updated. Demonstrated by sweeping `Dims { x: N, y: N, z: 32 }` in a release build:
  `N=3,5,6` panic in the lake; `N=4,7,8` in the pre-existing camp clearing. No live impact —
  `crates/simd/src/main.rs:88` always passes `Dims::DEFAULT`. Fix is one line in the doc list.
- **AC6's ridge raise is pinned only at `(0,0)` and `(127,127)`, the two most protected cells.**
  `crates/sim-core/tests/worldgen.rs`, `ridges_only_change_the_far_edge_footprint_and_lake`.
  Both corners lie in BOTH ridge bands, so the re-run `clamp_steps` cannot pull them back — they
  are the cells least able to falsify the raise. Live band means show the ridge does not out-rise
  the world's own relief (`x<6` mean 16.2 vs 14.98 at x=10-20; `y>=122` mean 15.57 vs 17.56 at
  y=100-110): it is a wedge that clamps flat toward the band's inner edge. No test pins the
  mid-band raise. AC6 itself holds — an independent rebuild of `sim-core` at `5133a86` found
  ZERO columns changed outside the band union the lake footprint.
- **`apply_ridges` has an unguarded `dims.z - 2`.** `crates/sim-core/src/worldgen.rs:185`.
  With `dims.z < 2` this underflows: panics in debug, wraps to a huge `u32` in release and defeats
  the `.min` clamp entirely. `World::generate`'s `debug_assert!(dims.z >= 6)` guards the only live
  caller, but `apply_ridges` is `pub(crate)` and tests already call it directly, bypassing that.
- **RESOLVED 2026-09-11 by Wolf's ruling at 10.9's sitting — do not revisit this as open work.**
  Scoured ground now emits `Material::Stone`, so 1,872 stone surface columns exist at boot and the
  branch below executes in the judged frame: `triangles=` moved 94,442 -> 123,644, and that +31 %
  IS this branch. The census in the entry is stale with it — the live world now reads snow 14,299
  columns / stone 1,872 / ice 213. What remains true is the SOIL half (soil still never surfaces)
  and the closing sentence about AD-19. Left in place unstruck because the measurement method is
  worth keeping; the original text follows.
- **The rock relief branch never executes in the frame the boss judges.**
  `crates/gui/src/project.rs:1193`. Live world, cells whose top face is drawn, by material:
  ice 2,038, snow 13,970, tree_foliage 2,328, **stone 0, soil 0**. `layered_terrain` always writes
  a Snow/Ice tile at the surface, so no stone/soil top face exists until something digs. Task 2's
  "rock a shorter wavelength" is real code (depth histogram over plane 40: {0:18415, 1:28851,
  2:18220, 3:50}) exercised only by the `prism`/`staircase` unit fixtures. Becomes live with
  AD-19's terrain-state epic.
- **AC4/AC5's statistical thresholds cannot catch a patch-boundary error in the scour lattice.**
  `crates/sim-core/tests/worldgen.rs:332-379` asserts `shared_fraction >= 0.85` and
  `sloped_snow < flat_snow`. These aggregate assertions would still pass under a materially
  different patch rule. The companion unit test
  `biome_decision_is_consumed_by_the_surface_material_rule` uses a perfectly FLAT height field, so
  `gradient` is always 0 and the scour branch never fires there at all. Patch-index arithmetic was
  checked by hand for `x,y` in `0..128` and no boundary defect was found — this is a coverage gap,
  not a confirmed defect.


## Deferred from: code review of 10-10-take-the-camera-where-you-want-it (2026-09-17)

- **`MouseScrollUnit` is ignored in the wheel zoom** (`crates/gui/src/ingest.rs:1566`). `wheels.read().map(|w| w.y).sum()` never consults `w.unit`. On a Windows precision touchpad or Wayland, winit reports `MouseScrollUnit::Pixel` with `y` in the tens or hundreds per gesture rather than +/-1 per notch, so `wheel * WHEEL_ZOOM_STEP` (6.0) slams the rig to a clamp on the first flick. The only wheel test writes `unit: MouseScrollUnit::Line` (`tests/headless.rs:3121`). Not reproducible in this devpod — no window, no pointing device. Raised by the feature layer.
- **Escape does double duty** (`crates/gui/src/pick.rs:90`). `select_dwarf` clears the selection on Escape BEFORE its `DesignateMode::None` guard, so the release is unconditional while the selection itself is mode-gated. With a dwarf followed, arming dig and then pressing Escape to leave dig also silently drops the dwarf. No test covers the combination. Raised by the feature layer.
- **A selection is never released when the dwarf leaves the mirror** (`crates/gui/src/pick.rs:176`). If the followed entity drops out of `DrawnEntities`, `frame_selected_dwarf` returns early and the camera freezes at his last framing with `SelectedDwarf` still `Some(id)`; nothing but Escape or a fresh selection clears it, and no UI reads `SelectedDwarf`, so there is no indicator. Probably unreachable in M2 (dwarves do not die), which is why it is deferred rather than patched. Raised by the blind and feature layers.


## Deferred from: the seat round closing 10-10-take-the-camera-where-you-want-it (2026-09-18)

- **The camera controls tell a human nothing about themselves.** There is no `--help`, and the hint
  bar still reads only `1 dig  2 channel  3 stockpile  4 clear` (`designate.rs:51`) -- so MMB orbit,
  shift+MMB pan, ctrl for fast pan, the wheel, the `C` readout and left-click-to-follow are
  discoverable only by reading the source or being told. Raised by the review's feature layer; Wolf
  HELD it for a seat round, and the seat round did not answer it: he signed the feel off from a seat
  where he already knew every binding, which is exactly the operator this gap is invisible to.
  Deferred rather than ticked. NOTE the two shapes are not equal in cost -- a `--help` block is a
  print statement, while a hint bar that names six mouse gestures has a layout question behind it.

## Deferred from: code review of 11-1a-a-chosen-exposure-and-a-clean-edge (2026-09-19)

Four-layer review, no coverage holes. Three LOW-tail items deferred under the review-cost rule.
None is a latent silent-failure trap of the class that forces a patch regardless of severity — the
two that were (both in `creases.py`) are in the patch list, not here.

- **`lumstats.load()` does not validate PNG bit depth.** `10-7-signoff/lumstats.py:9-15` unpacks
  `bd` from IHDR at line 12 and never checks it; only colour type is validated at line 15. The Edge
  Case Hunter built a 16-bit RGB PNG and called `load()` directly: it returned `len(px)=48` where a
  correct unpack needs 96 bytes, so every 2-byte channel is read as 1 byte and every subsequent
  index is misaligned, with no exception raised. Deferred as **pre-existing and not reachable in
  practice**: this story does not touch the file, and every capture in the repo is 8-bit RGB written
  by the same Rust path. Worth one `if bd != 8: raise` if anyone edits that file. Raised by the Edge
  Case Hunter.

- **AC4's test asserts the post-press state, not a transition.** `crates/gui/src/ingest.rs:2200-2224`.
  AC4 says the test "asserts the recorded readout string **changes**"; `f10_toggles_fxaa_and_the_live_readout`
  reads the readout only after the press. The "before" state is asserted by three sibling tests
  (`:2489, :2594, :2834`) now expecting `F10 fxaa on`, so the pair of states is covered across the
  suite and the mutation row that hardcodes `"on"` still dies. Deferred because nothing is unpinned
  today; a single test capturing before and after would match the AC exactly and survive a future
  edit to those sibling literals. Raised by the Acceptance Auditor.

- **Task 6's third sub-item is a prohibition rendered as an unticked checkbox.** The story's Task 6
  carries "Never `exec` a mutation payload to test whether it applies" as `- [ ]`, so the task reads
  as incomplete when nothing is owed. Cosmetic. Raised by the Acceptance Auditor.
## Deferred from: code review of 11-1b-the-air-has-depth (2026-09-19)

Four-layer review, no coverage holes. Three LOW-tail items deferred under the review-cost rule
(cap the low tail: patch HIGH and MED, record LOW). None is a latent silent-failure trap, which is
the standing frostvein exception that would have forced a patch regardless of severity.

- **`campstats.py` hardcodes an absolute repo path.** `11-1-signoff/campstats.py:12` does
  `sys.path.insert(0, "/workspace/projects/frostvein/_bmad-output/implementation-artifacts/10-7-signoff")`
  where its sibling `creases.py:14-17` derives the same path from `__file__`. This new instrument
  breaks in any other clone or worktree. Deferred because it fails LOUDLY with an ImportError
  rather than silently producing a wrong number — the class that would otherwise force a patch
  here. Raised by the Acceptance Auditor.

- **`lighting_readout` carries a live `unreachable!()` arm.** `crates/gui/src/ingest.rs:1490-1496`
  maps `KeyCode` to a label with `_ => unreachable!("the fixed effect keys are F10 through F12")`.
  Safe today because `CameraEffect::ALL` only ever yields F10-F12, and deliberate per the code's own
  comment. It is a maintenance landmine for whoever next extends `CameraEffect::ALL` without
  updating this match. NOTE the review's separate PATCH item about the two weak-kill mutation rows
  is a consequence of this arm — those rows retarget a key to `F13` and kill by panicking HERE
  rather than by failing a key-binding assertion. If that patch is taken by deriving the label from
  the `KeyCode` instead of swapping F11<->F12, this item closes with it. Raised by the Blind Hunter.

- **`CameraEffect::from_name`'s error text hardcodes the accepted-name list.**
  `crates/gui/src/ingest.rs:185` bails with a literal `"expected fxaa, ao, or bloom"` rather than
  deriving it from `CameraEffect::ALL`. AC6 requires the error to name all accepted names and it
  does so correctly today; it starts lying the moment a fourth effect is added — which 11.2 (depth
  of field, volumetric haze) is scheduled to do next. Raised by the Feature Auditor.

## Deferred from: code review of 11-2-the-miniature (2026-09-23)

All LOW. Tags name the layer and severity.

- **Stale key comments** (accept + feature LOW). `crates/gui/src/ingest.rs:99` and `:325` still
  say lights are F5-F9 (now F8-F12). `crates/gui/src/perf.rs:3` says F3 shows fps; F3 is now the
  perf mark and the overlay has no key.
- **`simd` repeated flags** (edge LOW). A second `--pause-at` or a second port positional
  silently overrides the first (`crates/simd/src/main.rs:74-94`).
- **`push.sh --fast --no-gate`** (edge LOW). Given together, one flag is forwarded to `git push`,
  which rejects it with an unrelated error (`scripts/push.sh:38-44`). It fails loud, so it is not a
  silent trap.
- **Pixel-guard arithmetic** (edge LOW, unreachable at today's call sites):
  - `rec601_lap_mean` returns NaN on a rect ≤2 px (`crates/gui/tests/pixel_guard.rs:95-117`).
  - The `far_fall`/`lap_fall` divisions are unguarded (`:503, :564, :610`); a zero there
    produces NaN, which fails the comparison loudly.
- **Two independent 60 s timeouts** (blind LOW). `capture.rs:45` `TICK_WAIT_TIMEOUT` and
  `command.rs:197` `STATIC_WORLD_PAUSE_TIMEOUT` can drift apart if one is retuned.
- **The fog density ramp's shape is uncommented** (blind LOW). It is `1×64×1` D3; X/Z are
  uniform by intent, but no comment says so (`ingest.rs` `fog_density_ramp_image`).
- **The static-world pause timer counts Startup** (blind LOW). It accumulates `Time<Real>`
  from the first `Update`, so a slow Startup counts against the 60 s (`command.rs:218-243`).
- **No mutation row drops `density_texture`** (accept LOW). Nothing sabotages
  `density_texture: Some(..)` in `setup_fog_volume` (`ingest.rs:1549`). The AC8 guard would
  probably kill it, but that is unproven.
- **Tech-art figures are from creation** (accept LOW). `docs/tech-art-guidelines.md:72-73` carry
  the creation figures (13.45→8.60, 49→69); this build measures 9.41→6.44 and 50→69. They are not
  labelled as creation values.
- **AC4's margin is thin** (feature LOW). The ratio is 3.49 against a bar of 3, and at distance
  40 the camp window reads median 155, so it is no longer looking at the camp.
- **`sprint-status.yaml` is stale** (accept LOW). `last_updated` is stale, and the 11-2 comment
  block still ends "ready to implement".

## Deferred from: code review of 11-3-night-falls-day-breaks (2026-09-24)

These are the LOW tail from run 1 on `d917314`. The two live findings that need a ruling are in
the story, and one of them is also issue #125.

- **Two sources for the key** (accept LOW). `lighting_at()` blends `directional` and
  `directional_illuminance`, but nothing reads them (`crates/gui/src/appearance.rs:94-96`). The
  key takes both only from `key_at`, and the two disagree between 05:00 and 07:00.
- **A doc comment moved onto the wrong item** (accept LOW). `CaptureClock` was inserted between
  `capture_after_frames` and its doc and lint comments (`crates/gui/src/capture.rs:934-943`), so
  those comments now document the struct. A meaningless `too_many_arguments` allow also sits on it.
- **A superseded row reads as D's** (accept + orchestrator LOW). In the Lights table
  (`docs/tech-art-guidelines.md:61-65`), the day rows and the D row separate
  `night_lighting().directional` from its "↳ before 10.8 (superseded)" row.
- **AC5 is tested at two hours only** (accept LOW). ClearColor, fog and rim are compared at
  12:00 and 22:00, never swept across hours on the live app.
- **The AC6/AC7 tests are loose** (accept LOW). They call `current_hour()` on swapped resources,
  and the unpinned test builds two apps. AC7's RED line `clock=22.1x` was never recorded
  (`crates/gui/src/ingest.rs:2698`).
- **`--lights-off` away from the boot hour** (accept LOW). It is untested; it is correct by
  construction because there is a single writer (`crates/gui/src/ingest.rs:1811`).
- **Key colour and direction while lit** (accept LOW). The AC4 sweep does not check their
  continuity; they are constant or continuous by construction.
- **Key swap at about 0.006 lux** (blind LOW). At 06:00 and 18:00 the colour and direction change
  while the outgoing body still carries about 0.006 lux. That breaches AC4's "only while 0"
  literally, but it cannot be seen (`crates/gui/src/atmosphere.rs:262`).
- **`+` pressed twice before the echo** (edge LOW). The second press re-sends Normal, because
  `step_speed` reads the echoed speed (`crates/gui/src/command.rs:225`). The TUI does the same
  (`crates/tui/src/view.rs:484-491`).
- **`--clock 23.9999999`** (edge LOW). It rounds to f32 24.0 and is rejected
  (`crates/gui/src/ingest.rs:1096`).
- **README speed line** (orchestrator LOW). "`+` steps Normal to Fast" omits Paused→Normal
  (`README.md:182`).
- **A stale sprint-status comment** (orchestrator LOW). The 11-3 block still reads "DEV STARTED
  -> in-progress … sitting 1".
- **An archive build's stamp is clean** (feature LOW, pre-existing). A `gui` built from a
  `git archive` copy stamps `d917314` with no `-dirty`, so its stamp cannot vouch for its content.
- **The predawn frames trip the capture value floor** (feature MED, deferred by Wolf 2026-09-24). Tracked in
  **#125**, and the issue is the state. Between about 03:40 and 05:20 the ground median reads 51–54, against a
  floor of 55. Wolf's reason for deferring: "settle it in #125 with the frames in hand; the seat never runs
  the capture check."

## Deferred from: code review of 12-1-stones-stay-out-of-the-fire (2026-09-29)

- **A second stone on a pile cell draws as stored** (edge LOW). The tui paints any stone on a zone cell
  green, though the sim treats a second one as loose; two stones show as one `*`
  (`crates/tui/src/view.rs:315`). Only reachable through the routes in 12.1's AC9 decision.
- **The tui status row cuts the refusal** (edge+feature LOW). The refusal is appended after a ~40-78
  character row and truncated to the terminal width, so below ~80 columns it reads `...no valid cel` or
  vanishes (`crates/tui/src/view.rs:1002`).
- **`--frames 12` misses a refusal at speed** (feature LOW). The headless tui reads only the backlog
  behind the connect snapshot; on a fast4x daemon the refusal first showed at frame 71.
- **A malformed stockpile rect is not refused** (edge LOW). `rect_is_valid` failures (min > max, or
  min.z != max.z) are logged and dropped with no `Refusal` (`crates/simd/src/main.rs:766`). Neither
  client can send one.
- **The two clients clear the refusal on different commands** (edge LOW). The gui clears only when a
  drag produced a command (`crates/gui/src/designate.rs:194`); the tui clears on Designate,
  PlaceStockpile and Commands (`crates/tui/src/view.rs:607`).
- **An old save's emitter zone cell is never pruned** (blind LOW). No haul targets it after 12.1, but it
  stays in `Zones` and the clients draw it as stockpile until the player removes it.
- **Three cited mutation proofs are not in the table** (accept LOW). `/tmp/12-1-boundary-red.sh` and
  `/tmp/12-1-wire-red.sh` rows (emitter unit test, empty gui drag, `skip_serializing_if`) are not in
  `mutations/12-1.sh`, so the gate never re-checks them.

## Deferred from: code review of 12-2-five-dwarves-you-can-name (2026-10-01)

- **The tunic materials are cloned from one mesh's material** (blind LOW, latent). `apply_dwarf_tunics` reads the
  base material from `targets[0]` and gives the clone to every dwarf mesh (`crates/gui/src/project.rs:~3114`).
  The r17 GLB has one material and one mesh. If a future dwarf asset has a second material, it would be silently
  replaced.
- **The atlas is not checked against `TUNIC_CELLS`** (blind LOW, latent). Only `len == w*h*4` is checked. A smaller
  repack panics out of bounds, a larger one recolours the wrong cells, and a linear-format atlas gets sRGB maths
  (`crates/gui/src/project.rs:~3000`).
- **A first tunic build that fails is never retried** (blind+feature LOW, latent). If the atlas is unreadable when
  the first mesh appears, the system logs once, and that `Added` event is spent; those dwarves keep the shipped
  colour until an identity changes (`crates/gui/src/project.rs:3140-3166`).
- **The ancestor walk is capped at 8 levels with no signal** (blind LOW, latent). In a deeper scene the mesh is never
  matched and nothing is logged (`crates/gui/src/project.rs:~3128`).
- **`ProjectedTunic` is never removed** when an id's identity becomes `None` (blind+feature LOW, latent;
  `crates/gui/src/project.rs:1773`). The daemon always names a dwarf.
- **`to_save` silently drops a dwarf that lacks `Identity`** (blind LOW). This is the existing `filter_map` shape
  (`crates/sim-core/src/lib.rs:~1331`), and both spawn sites insert it.
- **No golden pin of the identities for a seed** (blind LOW). A `rand` bump would reshuffle every seed's names
  without a test failing.
- **The bridge's name and colour arms have no independent oracle** (edge LOW). A swapped pair stays green
  (`crates/simd/src/bridge.rs:170-199`). All 21 arms were checked by eye on 2026-10-01.
- **Delta identity is untested** (accept LOW). `save_then_load_rewinds_every_client` checks snapshots only, and
  6-2's snapshot and delta dwarf rows now sabotage the same `dwarf_entities` site. It was seen live, 5/5 dwarves.
- **The tui roster's truncation and nameless-skip are unpinned** (edge LOW; `crates/tui/src/view.rs:~429-443`).
  Correct live at six terminal sizes.

## Deferred from: code review of 12-2-five-dwarves-you-can-name, run 2 (2026-10-01)

- **A refused `gui` capture leaves an older PNG at the `--capture` path untouched** (feature LOW, pre-existing
  shape). `cp a2.png stale.png; gui ... --capture stale.png --select 99` exits 1 and the md5 is unchanged. Every
  capture failure before the screenshot does the same; the exit code is the signal and the harnesses read it. A
  script checking only "PNG exists" would grade the old frame (`crates/gui/src/ingest.rs:2508`).
- **README says the tui opens at z 19; a live run on 2026-10-01 opened at `z 18/31`** (feature side note, LOW, not
  investigated: possibly the most-standable level moving as dwarves dig, or a stale line) (`README.md:73`).
- **`gui --select` frames a dwarf the slice hides unless `--z` is given** (feature MED, Task 4 code) — Wolf ruled
  2026-10-01: filed as **#157**, left for a later story (the seat never used `--select`; AC8 passed with a click).
  THE ISSUE IS THE STATE.

## Deferred from: code review of 12-3-no-dwarf-stuck-after-digging (2026-10-01)

- **A haul pays two A* searches per successful claim** (blind LOW; `crates/sim-core/src/lib.rs:501-540`). The
  delivery pre-search (dwarf to `free`) succeeds, its path is discarded, and then the pick-up search runs on the
  same 50k budget. A far stockpile in open terrain costs both legs every time it is claimed. It is not a starvation
  risk (a completed failure records its component), and the cost was not measured.
- **The claim-time budget still starves when the dwarves' components SUM past `MAX_ASTAR_NODES`** (accept MED).
  Wolf ruled at review 2026-10-01: filed as **#159**, NOTE extended. It cannot happen on today's worlds (one ~16k
  component). THE ISSUE IS THE STATE.
- **A stockpile cell sealed off MID-WALK still costs one pick-up/drop per retry** (accept LOW; `lib.rs:812-813`
  NOTE). 12.3's Q2 fix checks delivery reachability only at claim time. A wire instrument cannot see the cycle
  (feature layer: zero visible moves on both `bbf1518` and the branch), so only scenario tests show it.
- **AC3 scenario test soft spots** (edge+accept LOW; `crates/sim-core/tests/scenario.rs:263-271`). It never
  asserts the holder held `Some(channel job)` before the support was removed. That is implied by the single
  queued job, but if the claim were already `None` the 2-tick release assertion would be vacuous. Also,
  `assert!(world.tick() <= removed_at + 2)` is tautological after exactly two steps.
- **Fixture prerequisites are assumed, not asserted** (edge LOW). In the AC1 plate (`scenario.rs:105-117`), the
  odd-row floor cells are not asserted standable or unreachable from the valley. In
  `a_sealed_off_pile_cell_does_not_starve_a_reachable_dig` (~`:1844`), the target and floor are overwritten
  without a prior-state assertion. Today the live RED and the mutation rows carry the discrimination.

## Deferred from: code review of 12-4-every-dwarf-has-a-trade (2026-10-02)

- **Determinism test named in the spec does not compare `professions()`** (accept LOW; `crates/sim-core/tests/scenario.rs:1755`).
  The compare landed in `designate_dig_stockpile_haul_and_the_stone_reaches_the_pile_headlessly` (`:1089`), which is
  also seed + commands, so AC6 holds. The swap is undocumented in the story.
- **12.4's Dev Agent Record line refs point into MUTATED sources** (accept LOW). `crates/sim-core/src/lib.rs:3401/:3500/:3562/:3261` are
  mutate.sh panic sites. In the committed tree they are blank lines or fields, so a reader cannot follow them to the
  assertion.
- **AC7's "deltas carry a profession" has no automated test** (accept LOW; `crates/simd/tests/serve.rs`).
  Only snapshots are checked. Deltas share `dwarf_entities` (`bridge.rs:69`), and two review layers saw them carry
  trades live.
- **AC4's RED was never re-measured on the committed fixture** (accept LOW;
  `hauling_starts_while_the_dig_backlog_is_still_queued`, `crates/sim-core/tests/scenario.rs:1671`, assertion at `:1687`). The fixture anchors on the first Miner
  rather than `dwarves()[2]`. Mutation row 1 stands in for the RED.
- **A job with no free dwarf of its trade re-plans its work positions every tick** (blind LOW;
  `crates/sim-core/src/lib.rs:483-495`). The goal set is computed before the trade filter, and such a job is never
  stamped. It now happens whenever both haulers are busy. The cost was not measured.
- **A trade with zero dwarves leaves its jobs unclaimed SILENTLY** (feature LOW; `lib.rs:503,570`). It is unreachable
  today (always 2/2/1). It becomes reachable when 12.6 lets the player reassign the last hauler or miner, so it is
  input for 12.6's design: what does the player see?

## Deferred from: code review of 12-5-dwarves-at-work-dig-and-haul (2026-10-04)

- **The dig swing is anchored to the wire's work-entry tick, not to arrival** (blind + feature, LOW;
  `crates/gui/src/project.rs:516-523,2500-2508`). Because of stop-first, the first drawn swing starts
  mid-cycle, and ~2 of the 10 swings are spent walking in. Tune it with #164.
- **A stone first seen already carried is drawn at its own cell for one frame** (acceptance, LOW;
  `project.rs:536-546`). This happens after a snapshot or slice change, because `ChildOf` goes through
  deferred commands.
- **`apply_dwarf_tunics` walks every descendant on `Changed<ProjectedTunic>`** (feature, LOW, not
  observed; `project.rs:3465-3475`). A stone held at that moment would take the tunic material.
- **`work_wire.py` passes on `dig_ticks > 0` and `carry_ticks > 0` alone** (edge, LOW;
  `12-5-signoff/work_wire.py`). It never requires `job: haul` on a hauler, and never checks that an idle
  dwarf holds no job. Both are clean live today.
- **AC5's Carry phase-lock has no automated test or mutation row** (acceptance, LOW; `drive_dwarf_walk`).
  Its evidence is the round-19 artifact only.
- **Work visuals trail the drawn walker** (blind + feature + acceptance, MED; issue #164, which holds the state; `crates/gui/src/project.rs:491,547,2472`).
  Three effects: the pick-up stone pops into his hands; a dropped stone can ride away with him; the dig
  is mostly unseen at Fast. Wolf parked it on #164 at review, 2026-10-04. His seat verdict was "need to
  fine tune it later on".

## Deferred from: code review of 12-6-wolf-gives-them-their-trades (2026-10-05)

- **`gui --select <missing id> --trade` still sends `set_profession`** (edge + feature + acceptance, LOW, RAN;
  `crates/gui/src/ingest.rs:1791` against `:2677`). `refuse_select_of_a_missing_dwarf` only writes
  `AppExit::error()`, so `send_commands` writes the line first. Every attached client then shows
  `trade refused: no such dwarf`, and the world is unchanged. This contradicts `12-6-signoff/draft.md:66`.
  Fix: give `push_startup_trade` the same dwarf-exists check. The GitHub issue was drafted and is not filed
  (permission blocked at review).
- **The roster test reaches "Escape brings the roster back" with `select(None)`, not the Escape key**
  (acceptance, LOW; `ingest.rs:3787`).
- **The roster's id-order assert cannot fail on order** (acceptance, LOW; `ingest.rs:3682`). The fixture is
  pre-sorted, so the order rests on `Mirror.entities` being a `BTreeMap`.
- **The determinism test's `SetProfession` reassigns an idle woodcutter** (acceptance, LOW;
  `same_seed_and_commands_remain_deterministic`). `release_claim` determinism is covered only by the
  save/load round trip.
- **`trade_change_lines` is silent for a dwarf that first appears, or reappears, in a delta** (edge, LOW;
  `ingest.rs:1808`). It is unreachable while no dwarf spawns after connect.

## Deferred from: code review of 12-7-timber (2026-10-05)

- **Stacked items hop one step while a carrier stands on their cell** (blind + feature + acceptance, LOW,
  cosmetic; new in 12.7; `crates/gui/src/project.rs:2262`). `item_stacks` counts carried items, whose wire
  `pos` is the carrier's cell, so a hauler crossing a pile cell lifts a higher-id log by `ITEM_STACK_STEP`.
  The gui knows `carrying` and could skip those items.
- **A pile of 4-5 logs pokes out of its cell** (blind, LOW, cosmetic; `crates/gui/src/appearance.rs:251`).
  The 4th log's top is 1.12 cells above the floor. Seen and passed at the seat.
- **`item_stacks` re-sorts all items every frame, and once per released item** (blind, LOW;
  `crates/gui/src/project.rs:566,2625`). No measured cost; n is in the hundreds.
- **The loader accepts a cut mark that is not a tree base** (edge, LOW, RAN; `crates/simd/src/main.rs:641`).
  With a hand-edited save, a mark on air is worked and vanishes with no wood, and a mid-trunk or foliage
  mark idles the woodcutter forever.
- **The bridge's "every designation kind" table lacks `Cut`, and nothing unit-pins
  `refusal_out(Designate)` or `item_kind_out`** (acceptance, LOW; `crates/simd/src/bridge.rs:381`). Covered
  end to end by the serve test.
- **`--drag` is dead headless, and its README row does not say it needs a window** (feature, LOW, RAN;
  pre-existing; `README.md:271`). `--drag cut` and `--drag dig` both panic `scripted --drag never completed`.
- **A lagging walker can miss the whole cut swing** (feature, LOW, RAN in lavapipe;
  `crates/gui/src/project.rs:509`). It is #164's `DwarfClip::Dig if !arrived` gating. The cut window is 5 s
  at Normal and 0.25 s at fast4x. This is input for 12.8's clip tuning.
- **The approved 12.7 draft says felling takes "10 s … like a dig"** (acceptance, LOW; record). The code is
  50 ticks (5 s), equal to dig.

## Deferred from: code review of 12-7-timber, run 2 (2026-10-06)

- **At the mark cap, a designate that overlaps existing marks drops its new cells silently** (feature +
  blind, LOW, RAN; pre-existing since story 3.2's cap; `crates/sim-core/src/lib.rs:1794`). An
  already-marked cell counts as applied, so no refusal is raised. THE ISSUE IS THE STATE: **#170**
  (route:undecided).

## Deferred from: code review of 12-8-dwarves-at-work-the-cut (2026-10-07)

- **AC7's real-binary test proves `clip cut` only with the sim held 30 s** (feature + acceptance + edge, LOW,
  RAN; `crates/gui/tests/pixel_guard.rs:1084`). The un-held release run on a loaded devpod logged no
  `clip cut` for a cut at Normal, and did log one at Fast. THE ISSUE IS THE STATE: **#175**.
- **The pick-up and drop gates are frame-sampled** (blind + feature + acceptance, LOW;
  `crates/gui/src/project.rs:212,231`).
  - Pick-up keys on his current wire cell, not the item's.
  - The drop needs a frame within 0.1 cell of the drop cell. At Fast4x, below ~4 fps, or when the
    pursuit path cuts a corner, the stone rides to his wire cell and snaps back.
  - Unreachable at Normal or Fast at 60 fps (a 17-tick stand against an 11-tick walk).
- **Drag-tinted pines go snowy for one delta on release before the wire mark re-tints them** (feature +
  acceptance, LOW; `crates/gui/src/project.rs:587`). Draft §2 says "stay tinted".
- **Look departures from 12.8's draft that Wolf passed at the seat** (acceptance + blind, LOW;
  `crates/gui/src/project.rs:666,1050`). The tint is flat green with no texture, trunk included; the box
  slabs sit at the cut level, not on the ground.
- **`gui trees: materials=` counts per label, not per handle** (acceptance, LOW, RAN;
  `crates/gui/src/project.rs:506`). All four pine GLBs name their material `M_VoxelPine`, so a same-named
  cross-variant swap is invisible to #173's instrument.
- **Fast2x/Fast4x walker ratios are unpinned; no woodcutter walk-in-without-Cut test** (edge + acceptance,
  LOW; `crates/gui/src/project.rs:250`). The Fast test passes any ratio of about 1.12 or more.
- **`report_pine_materials` and `sync_cut_tint_marks` run every frame, unmeasured (NFR6)** (acceptance, LOW;
  `crates/gui/src/project.rs:477,573`).

## Deferred from: code review of 12-8-dwarves-at-work-the-cut, run 2 (2026-10-08)

- **The Ramp-foliage clause of the cut-mode pick guard is untested** (acceptance + blind + edge, LOW, RAN;
  `crates/gui/src/pick.rs:344`). `pine()` has no Ramp tile, so dropping `|| is_tree_foliage` survives the
  test. `cut_target` treats `Ramp(TreeFoliage)` as non-tree (z+1 on an orphan ramp crown; pre-existing).
  `Ramp(TreeFoliage)` would only come from the dig-ramp rule at `sim-core/src/lib.rs:1219`; reachability
  unproven.
- **`a_cut_drag_over_a_trunk_writes_one_designate_cut_at_the_trunks_level` no longer drags from a trunk**
  (feature, LOW, RAN; `crates/gui/tests/headless.rs:5693`). Its precondition is checked in mode None; after
  `5` the anchor is the foot `[1,1,1]`. The wire is unchanged (`[1,1,2]`: base == trunk level in that
  fixture), so it stays green while its name and doc describe a path the trunk->foot patch removed.
- **A trunk-anchored cut drag now slabs at the tree's base z, not the hit z** (feature, LOW, read;
  `crates/gui/src/designate.rs:201`). It matches crown/foot anchors and the draft's "box at the cut level";
  on a slope the single-level box misses uphill pines. Preview and wire agree. A seat question only.

## Deferred from: code review of 12-9-one-dwarf-per-tile (2026-10-09)

- **AC10 can break within one tick** (feature, LOW, RAN; `crates/sim-core/src/lib.rs:1664`).
  - What happens: a hauler lifts a stone in `execute_jobs`, then `wander` moves an idle dwarf onto that cell in the same tick
    (seed 5, 6x10, t834). The gui keeps the stone drawn on its cell until it is parented, so the dwarf is drawn walking into it.
  - Risk: the live instrument would read STONES RED if this hit the story's recipe.
- **Job holders stall up to ~65 ticks behind a blocker** (feature, LOW, RAN; `lib.rs:1695`). Measured 64/65/57/52 on seeds
  1/6/15/11, against ≤11 at base. An idle dwarf's exit `Path` waits on its wander cooldown, and the holder re-checks once
  per step period.
- **Tick-cost spikes** (feature + blind, LOW, RAN; `lib.rs:1204`). The release max is 9-17.6 ms in 8/28 runs, against ≤0.41 ms
  at base; p99 is 30-156 µs. That is inside NFR2's fast4x budget. Likely cause: a blocked re-route or escape exhausting
  `MAX_ASTAR_NODES`. Relevant to #179.
- **A sidestep or yield can move a blocker a second cell in one tick** (blind, LOW, read; `lib.rs:1240,1303`).
- **gui lift takes `from` as world space when the item is still another dwarf's child** (blind, LOW, read;
  `crates/gui/src/project.rs`, `sync_dwarf_work`). This is a two-carrier hand-off in one frame.
- **The `serve.rs` channel-from-the-next-tile assert may never run** (edge, LOW, read; `crates/simd/tests/serve.rs:646`). The
  test returns once dig, haul and carry are seen, without requiring a channel Work delta.
- **The AC8 channel guard passes only through its Ramp branch** (edge + acceptance, LOW, RAN; `crates/sim-core/tests/scenario.rs`,
  `a_channel_worker_whose_support_is_removed_lets_go_and_the_crew_goes_on`). Another miner finishes the channel.
- **The AC7 precondition is asserted indirectly** (edge + acceptance, LOW, RAN; `crates/sim-core/tests/save_load.rs`). The test
  checks three west steps, not `!to_save().dwarves[1].path.is_empty()`. Row 8 kills it on the equality assert.
- **The campfire re-pin comment says full by ~2,250; measured 2,149** (acceptance, LOW, RAN; `crates/sim-core/tests/scenario.rs`,
  `a_stockpile_around_the_campfire_never_zones_or_receives_the_fire`).
- **AC1's "stone on the pile" counts a carried stone** (acceptance, LOW, RAN; `scenario.rs`,
  `a_busy_crew_never_shares_a_tile_and_still_works`). The carried stone is counted at 184; the first loose one lands at 201.
  `occupancy_wire.py`'s `on_pile` has the same shape.
- **`dwarf_tiles` spells `.cloned()` to avoid #74 row 3's `.copied()` anchor, with no comment** (acceptance, LOW, read;
  `crates/sim-core/src/lib.rs`).
- **Five 3-3 and 12-1 mutation rows were already dead on `26185a0`** (acceptance, LOW, RAN; pre-existing).
  - 3-3: `free stockpile tiles ignore standability`, `the pick-up leg drops the free-tile gate` and `every stone on a zone tile
    counts as stored` SURVIVED; `load_world accepts two dwarves carrying one item` is NO-COMPILE.
  - 12-1: `retry drop stacks a full stockpile` SURVIVED.
  - These rows read as coverage they do not give; the reviewer recommends an issue.

## Deferred from: code review of 12-9-one-dwarf-per-tile, run 2 (2026-10-09)

Diff `2a10797..02e313c`, the run-1 patch pass. Four layers, none timed out.

- **A saved `path` tile is only bounds-checked** (edge, LOW, read; `crates/simd/src/main.rs:604`). Adjacency and walkability are
  not checked, so a hand-edited save can make `wander` step a dwarf into rock. Matches the run-1 ruling (checked like `pos`/`home`).
- **The #182 sweep's "crew worked" check is satisfiable without a haul** (edge, LOW, read; `crates/sim-core/tests/scenario.rs`
  ~:439). `on_pile` counts any item in the pile rect, and the pile may overlap the channel.
- **Any exit 2 in `occupancy_wire.py` masks a RED** (edge, LOW, RAN on a fake daemon). The counts still print above it.
- **`occupancy_wire.py` cannot see an item under a dwarf in the first delta, or one there from tick 0** (edge, LOW, read).
- **`walls_in_a_dwarf` treats equal-sized pieces as no wall-in** (blind, LOW, read; `crates/sim-core/src/lib.rs:812`,
  `piece.len() < largest`). Two dwarves in two equal pockets can both be sealed.
- **The abnormal-drop BFS in `release_claim` has no node bound and runs `walls_in_a_dwarf` per visited cell** (blind +
  acceptance, LOW, read; `lib.rs:1160-1191`). The "nowhere" fallback fired 0 times in 60 probe runs.
- **A channel mark on the campfire tile now completes** (feature, LOW, RAN): stone on the camp tile, `Ramp(Snow)` under the
  fire (seed 0, 6x10). AC13 round-1 code. **Issue #188** holds the state.

## Deferred from: code review of 12-9-one-dwarf-per-tile, run 3 (2026-10-10)

Diff `c203ea6..c75def6`, the run-2 patch pass. Round 3 found no HIGH, so it ends the audit; the next spend is the seat.

- **Equal-sized split pockets cage two dwarves** (blind, MED, RAN; `lib.rs:851` `piece.len() < largest`, and the drop
  search at `:1191`). 5-cell corridor, carrier at c0 and a dwarf at c4: the stone drops at c2, a 2|2 split that neither
  side calls a wall-in; a 3-cell corridor gives 1|1. The rule is the run-2 deferral (old and new flood agree on 120,075
  fuzz inputs); new only in that the nearest-tile search reaches such a tile deliberately. Unobserved in 88 real runs.
- **The remaining fast4x breach is one `astar_with_budget` call inside `execute_jobs`** (feature, MED, RAN; pre-existing).
  HEAD: 12 of 32 sweep runs over 5 ms, max 8.99-9.20 ms; max A* call 8.9-9.1 ms vs max wall-in call 0.19 ms; old side A*
  8.56-8.91 ms. Under load 8 runs crossed 10 ms (max 11.3). The run-1 tick-cost deferral with its cause named; posted on #179.
- **The `release_claim` drop search has no node cap** (blind, LOW; `lib.rs:1191-1206`). The run-2 deferral, revisited as it
  asked: drops land at most 2 tiles from the carrier over 35 sweep and 12,103 command let-gos; the own-tile fallback fired 0
  times. No observed cost.
- **The sweep's marks pin is keyed by (seed, width, count)** (edge, LOW, read; `scenario.rs:2934`). A #187 loop swapped for a
  #182 mode-ii mark at the same count stays green. Any count change is loud.
- **The frozen pin reads "ever still 500 ticks", not "still at the end", and cannot tell caged from idle** (edge, LOW, read;
  `scenario.rs:3056`). Per-dwarf keying is correct; only the #186 comment separates the two.
- **Load never checks for an item under a dwarf** (feature, LOW, read; `lib.rs:2160`). A save from the pushed tip `34b6783`,
  whose channel stones landed under dwarves, loads with the stone in place, invisible to the wire's first delta. Explicit Load
  only; matches the run-2 saved-path ruling.
- **The let-go can set the carrier's own stone on its last same-level exit and strand it** (feature, MED, RAN; `lib.rs:1183-1212`).
  Seed 16/4 dwarf 0: let-go at t932 lands east, foliage west, a pile stone north, nothing standable south; still for 3,069
  ticks. 6 of 12,103 forced let-gos on `c75def6`, 0 of 6,594 on `c203ea6`. **Ruled 2026-10-10 (Wolf): fold into #186 and
  defer**; the measurement is posted there and the sweep pins (16,4,0).

## Deferred from: code review of 12-10-ore-in-the-rock (2026-10-11)

Diff `32565fd...6e4e8c6`, run 1. Four layers, none timed out.

- **The "cut face" headless test never slices and never runs `--subdiv 4`** (feature + acceptance, LOW, read;
  `crates/gui/tests/headless.rs:6126`). It uses a 2-tall world with ore on top and queries `TerrainTile`, which exists at
  subdiv 1 only. Both paths read `TerrainSlot::of`, but a `TERRAIN_SLOTS` drift in the chunk mesher would pass it.
- **The pre-12.10 save test is synthesised by the new code** (edge, LOW, RAN; `save_load.rs`
  `a_world_saved_before_12_10_loads_ore_less_and_ticks`). It rewrites ore to stone in a new save, so a change of enum
  representation would not fail it. A real `main`-written save was loaded live in review (ore 0, ticks on).
- **The tui ore-capture test is a lower-bound presence check** (edge, LOW, RAN; `crates/tui/tests/client.rs:1462-1490`).
  It checks `found >= 1` per colour escape and cannot see a wrong item count.
- **`•` and `◊` are East-Asian-Width Ambiguous** (edge, LOW, read; `crates/tui/src/palette.rs`). They may draw wide in
  some terminals; this is AC 8's seat check. Neither is emoji-capable.

## Deferred from: code review of 12-10-ore-in-the-rock, run 2 (2026-10-11)

Diff `571c15e..4f78d88` (patch pass 1). Four layers, none timed out.

- **No test pins ore's top-face colour at `--subdiv 4`** (blind + acceptance, LOW, RAN;
  `crates/gui/tests/headless.rs:6167-6241`, `crates/gui/src/project.rs:1492`). The dug-ore test runs subdiv 1, where its
  own-colour assert cannot fail. The fine mesher shares `has_snow_cap`, which a probe and a pixel A/B proved in review.
  A duplicated cap predicate there would pass every test. This joins run 1's cut-face item above; acceptance's probe
  (a 3×3 ore slab through `build_chunk_meshes(.., 4, ..)`, about 25 lines) is the fix.
- **`ore_wire.py`'s docstring does not say that the BROKEN check is waived once every kind is piled** (edge, LOW,
  read; `12-10-signoff/ore_wire.py`). Cosmetic.

## Deferred from: code review of 12-10b-a-way-down (2026-10-14)

Diff `015548f...1ab1703`, run 1. Four layers, none timed out. Live bugs from this run are issues #193 (patched in the
story) and #194 (`route:undecided`); they are not repeated here.

- **A channel over a tile holding a stone (or a pile cell) leaves it in mid-air** (blind, MED, RAN; `lib.rs`
  Channel arm, filter `:2459`). This is a new route into #135: before 12.10b a channel target stayed standable. The
  stone's haul job retries forever (FR8 NOTE). It belongs to 12.11.
- **A refused channel completion retries forever, a full `DIG_WORK_TICKS` per cycle, with no feedback** (blind,
  LOW-MED). This is #187. After the #193 patch it is the normal fate of a stair-severing mark.
- **A refused cut's undo dirties both tiles, so every retry sends no-op deltas** (blind + acceptance, LOW, RAN;
  `lib.rs:1791-1805`).
- **A dwarf on the target falls through an `Empty` base (D2) into a cavity the wall-in check never measured** (blind,
  LOW). The occupant is outside the check's closed set.
- **`make_room_down_the_idle_chain`'s route may pass the holder's tile, and a second holder in the same tick can
  overwrite a leaving dwarf's `Path`** (blind, LOW, read; `lib.rs:1324-1364`).
- **AC 3's scenario test credits any dwarf seen at z 8, and its walk-back leg is "reaches z 9 at all"** (edge +
  acceptance, LOW, read).
- **The staircase sweep asserts open floors, never a dwarf on the new level** (edge, LOW). The wire carries it.
- **`way_down_wire.py`'s OK does not need the deepest dwarf to be the one that came back** (edge, LOW).
- **The wire's pile keeps 22 cells for 28 blocks and passes because about 6 float** (feature, LOW, RAN). Resize it
  at 12.11.
- **tui ramps one or more levels below the view are dimmed to about rgb(15-47) on (8,10,14)** (feature, LOW, RAN).
  This is a seat judgement.
- **Record nits** (acceptance, LOW): the `ONE_LEVEL_ISLANDS` comment carries interim narrative, and the
  `3-2-the-dig.sh` re-point dropped older provenance lines.

## Deferred from: code review of 12-10b-a-way-down, run 2 (2026-10-14)

- **#193's refusal loop burns a miner** (feature, RAN). A lit refused mark is re-claimed about every 70 ticks, at 20-72 work entries per mark and up to 2,964 work ticks for one miner. With 2 miners it starves the next row. Pre-existing; tracked as #187.
- **`way_down_wire.py:109-131`** (edge, read). The first `send` calls sit outside the `OSError` try, and a non-object JSON line raises `AttributeError`. Either gives a traceback with exit 1, not BROKEN exit 2. The window is microseconds and the traceback is visible.
- **The wire's `same` shape** (edge, RAN). Its verdict is always RED and cannot tell a #193 refusal from any other stall (no `Refusal` is printed for a refused completion). Only the lines can.
- **The #194 one-wide sweep's mutants** (edge, RAN). They take 465-676 s in a debug build because every stalled delay burns its tick cap. They still report KILLED.
- **The #194 case-1 fallback** (`lib.rs:~1462-1467`, blind, read). Its search closes only `blocked`, so the idle blocker can get a `Path` whose first tile is a third dwarf. It then freezes in `wander` until that tile frees. Bounded, no swap, and no worse than the old `return false`.

## Deferred from: code review of 12-10b-a-way-down, run 3 (2026-10-14)

- **#195 fall cell vs `settle`'s actual landing** (`crates/sim-core/src/lib.rs:1839-1841`): the cut check counts a dwarf on the channel target at its fall cell, but `settle` lands it BESIDE that cell when an item or another dwarf is there, possibly in a different piece of the pit. The NOTE discloses it. Not constructed. (blind, read)
- **No preview test uses a Torch** (`crates/gui/src/project.rs` tests): both new Stockpile asserts and the Channel emitter asserts use the Campfire only. `on_emitter` matches `Torch | Campfire`, so the behaviour is correct; only a pin is missing. (blind, read)
- **#196 fixture is loose** (`crates/sim-core/tests/scenario.rs` `job_holders_head_on_in_a_one_wide_staircase_do_not_wait_forever`): a 6,000-tick bound on a ~1 s test, and no assert that a dwarf went low or came back up. The `low` set is passed to `step_and_watch` but never asserted. Row 15 still kills it at the level-2 stall. (edge)
- **#196 has one deterministic guard**: with row 15 (back-out for idle blockers only) applied, the one-wide sweep stays green. Only the head-on fixture catches it, and the 1,200-run release probe behind "frozen one-wide 4 -> 0" is scratch code, not in the repo. (acceptance, RAN)

## Deferred from: code review of 12-11-nothing-floats, run 1 (2026-10-17)

- **AC 6 is asserted only in part** (`crates/sim-core/tests/scenario.rs:4320`, acceptance, RAN). "No dwarf on air longer than his fall" is asserted nowhere. Standable-or-falling is asserted only in the two-wide staircase sweep's `run_until`. A per-tick probe over the 32 cage runs and the 24 staircase delays found 0 violations.
- **AC 7 (terrain never falls) has no test or mutation row** (acceptance). No terrain-fall code exists to test.
- **A clearing set-down may land on a free stockpile cell** (`crates/sim-core/src/lib.rs:1234`, acceptance, read). Harmless, but the "never carries to the pile" guardrail and the record do not say so.
- **`closes_last_level_exit` counts only same-level sides** (`crates/sim-core/src/lib.rs:833`, blind, read). A fallen stone whose one candidate is refused hangs until the dwarf moves. That case is D2's NOTE, and Wolf ruled the check kept everywhere. For an idle dwarf it is the #186 shape.
- **A one-tick flap of the clearing trigger resets the miner's dig progress** (`crates/sim-core/src/lib.rs:1914`, blind, read). The kept-stone rule covers the ping-pong that was observed.
- **`caging_stone`'s per-tick BFS cost is unmeasured** (`crates/sim-core/src/lib.rs:1863`, blind, read). The BFS is capped at 64 cells, plus one per adjacent stone, for each miner whose faces are open.
- **A dig's own spawned stone landing has no `closes_last_level_exit`** (`crates/sim-core/src/lib.rs:2240`, blind, read). It sits beside #203.
- **The serve D7 test does not pin one dwarf across its before/during/after stages** (`crates/simd/tests/serve.rs:2935`, edge, read). It also relies on DEFAULT_SEED cells, so a worldgen change would surface as a 2,000-delta timeout.
- **The serve mid-clear load test's "opened" check does not pin the carrier as the cutter** (`crates/simd/tests/serve.rs:1271`, edge, read).

## Deferred from: code review of 12-11-nothing-floats, run 2 (2026-10-18)

- **A kept clearing landing is re-checked against only part of the set-down rules** (`crates/sim-core/src/lib.rs:1799-1807`, acceptance + edge, read). The kept-landing filter re-checks blocked, occupied, standable, drop side and last exit, but not `walls_in_a_dwarf`, the target column, `job_positions`, marked cells or `z < pos.z`. A landing that turns illegal between the lift and the set-down is used anyway: a dwarf steps into a pocket it closes, or Wolf marks the cell. simd validates neither `SavedClearing.landing` nor `drop_from`, which a real save never gets wrong. The sweeps found no violation.
- **simd's mid-clear positive control covers only the carry tick** (`crates/simd/tests/serve.rs:3138`, edge, RAN). The committed test saves at the first carried tick only, so a validator that refused a walk-to-stone or lift-phase save would stay green. The edge layer's probe loaded a real DEFAULT_SEED save at every tick of a clear: 73 clearing ticks, 28 carry ticks, 0 refused.

## Deferred from: code review of 12-12-the-first-goals, run 1 (2026-10-18)

- **AC 1 has no pinning test** (`crates/sim-core/tests/scenario.rs:5101`, acceptance, RAN). Nothing asserts that a fresh world's `goals()`, or the first delta's goals, have progress 0 and nothing completed. A live probe confirmed both on a real daemon.
- **AC 4's "logged reason" is not asserted** (`crates/simd/src/main.rs:1050`, `:1076`, edge + acceptance, RAN). The two refusal tests check only `is_none()`. The log lines were seen live.
- **The Snapshot is pinned order-insensitively** (`crates/protocol/src/lib.rs:523-527`, acceptance, read). It uses a `serde_json::Value` compare, so "goals after tick" on `Snapshot` is unpinned. This is pre-existing practice; the Delta is byte-exact.
- **The real-daemon goal test never checks `completed`** (`crates/simd/tests/serve.rs:3243`, edge, read). `completed` is pinned only in the `bridge.rs` unit test and in sim-core save_load.
- **The ring test counts naively and skips AC 11's no-retry clause** (`crates/sim-core/tests/scenario.rs:5192`, acceptance, read). It counts any item on a zone cell, carried items and stacks included. Row 13 still kills it. It goes with Review Decision 1 if that one is closed now.
- **The tui goal row clips silently at narrow widths** (`crates/tui/src/view.rs:445`, edge, read). There is no ellipsis. The longest line is 72 columns.
- **The gui goal readout may overlap the designate hint in a narrow window** (`crates/gui/src/ingest.rs:1932`, edge, read). The readout is bottom-right, the hint bottom-left. Not observed.
- **Per-tick item scans are unmeasured** (`crates/sim-core/src/lib.rs:409`, `:444`, blind, read). `split_stored` runs in `create_haul_jobs` and again in `advance_goals`, plus once per Snapshot/Delta via `goals()`.
- **`World::from_save` does not bound `goals_completed`** (`crates/sim-core/src/lib.rs:2818`, blind, read). Only simd bounds it (`crates/simd/src/main.rs:375`). Any other loader would accept a count past the chain and report every goal done.
- **`goal_lines`' `{:>2}` misaligns the `/` at progress 100 or more** (`crates/client-core/src/lib.rs:112`, blind, read). Cosmetic.

## Deferred from: code review of 12-12-the-first-goals, run 2 (2026-10-19)

- **The ring test's retry bound is checked only until the ring fills, and its message overclaims** (`crates/sim-core/tests/scenario.rs:5248-5253`, `:5280-5283`, edge, RAN). Passing runs read 0 (plain ring) and 20 (boulder); the old rule reads 4569 with the free-cell assert stubbed. The counter counts any Haul job in cooldown, not only while a pile cell is free, and the loop exits at fill, so nothing after the fill is counted. With 26 stones for 20 cells, haul jobs may legitimately retry after the fill.
- **Only one boulder position is tested, and no ring touching a drop or the map edge** (`crates/sim-core/tests/scenario.rs:5296-5301`, edge, read). Row 14's mutant keys on any non-standable side neighbour, so one position kills it. A pit in the hole was RAN live by the feature layer (20/20). The map edge and the other three hole cells are unprobed.

## Deferred from: code review of 12-12-the-first-goals, run 3 (2026-10-19)

- **No mutation row kills the entrance flood's stop at an already-answered cell** (`crates/sim-core/src/lib.rs:881-884`, blind+edge, read). Removing it changes cost and the test-only `FLOODED` count only; the cache unit test asserts `flooded == 0` on a repeat call, which still holds. A cost-only mutant, the class 12.12 Task 2b hit.
- **spread5 is not reproducible from the 12.12 run 2 patch pass record** (story, run 2 patch pass RED table, acceptance, read). No pile cells for spread5 or for the 518-cell pile beyond "camp +-20, z +-3"; spread5's 12/0/0 end goes uncommented.
- **The card's pile cost line sits under the "big pile (several hundred cells)" heading** (`_bmad-output/implementation-artifacts/12-12-signoff/vehicle-card.md:133-134`, acceptance, read). Five 25-cell piles are not that, and 2.86 ms is `World::step` for plan + spread5. Feature measured 2.4-2.9 ms live, so the figure holds.
- **Ticks grow with loose items when haulers are short** (`crates/sim-core/src/lib.rs:583-593`, feature, RAN). 0 haulers, 66 loose stones: 11.17 ms/tick on HEAD (`bdac2d4`), 11.70 on main `60955ef`, ~90 t/s at fast4x. Cost is the per-haul-job `work_positions` evaluation in `claim_jobs`, not the entrance floods. Pre-existing; candidate for #206 (slow ticks).
- **`Terrain.tiles` is not guarded, so a future direct writer would skip the `pile_ground` invalidation** (`crates/sim-core/src/lib.rs:704-712`, blind, read). Every production write goes through `Terrain::set_tile` today; only test fixtures assign `.tiles` directly, before any `pile_targets` call.

## Deferred from: code review of 13-1-scripted-runs-and-the-tick-bench (2026-10-21)

- **A huge `ticks` panics instead of failing cleanly** (`crates/simd/src/scenario.rs:73-75`, `:293`, `:186`, blind, RAN). With `ticks` = u64::MAX, `--bench` panics with `capacity overflow` from `Vec::with_capacity`. With 5e9 under a ulimit, the allocator aborts, with no scenario context in either message. Both still exit non-zero. In `Live::new`, `start + ticks` would wrap in release, so a served run would end at once. No real scenario comes near this.
- **A zero mean makes tick-bench's awk produce NaN and read `within floor`** (`scripts/tick-bench.sh:103`, `:107`, edge, read plus an awk probe). It needs a mean that prints as `0.0000` (under 50 ns per tick). The cheapest shipped scenario is about 0.03 ms.
- **A client `Load` after a scenario's `done` still prints `abandoned`** (`crates/simd/src/main.rs:297-302`, edge, RAN). `scenario.take()` is unconditional, and the line prints the loaded save's tick. The done line and its hash were already printed, so no result is misreported.
- **Served scenario refusals are not logged by the daemon, and `applied` counts a refused command** (`crates/simd/src/main.rs:330-332`, `scenario.rs:160`, edge, read). An `at: 0` refusal before the first connect reaches no client. With no client sim commands the served run is the bench's run, and the bench bails on any refusal. A refusal that comes from client interference already shows `(clients sent N commands)`.
- **`simd --bench --runs 3` reports a port error, and repeated flags are last-wins** (`crates/simd/src/main.rs` parse_args, edge, RAN). The value after `--bench` is taken unconditionally. Still a loud exit 1.
- **No test covers a save that decodes but fails the live checks** (`crates/simd/tests/bench.rs`, acceptance, RAN). Mutation row 11 replaces the whole loader and dies on the missing save. The behaviour is right: a copy with tampered dims exits 1 with `save has 524288 tiles but dims 127x128x32 need 520192`.
- **The done line does not prove the gui watched the run** (`crates/simd/src/scenario.rs:234`, feature, RAN). `tui --frames 3` released the hold and left, and the daemon still printed the matching hash. Card Q3 checks the CSV on its own; the done line could also count connected clients.
- **Speed keys leave no trace in the done line** (`crates/simd/src/main.rs:255-287`, feature, read). This is right for the hash, but `+`/`-`/Space change the run's wall length unrecorded. The card says not to press them.
- **After `done` (or `--pause-at`), the gui's first Space press is a no-op** (`crates/gui/src/command.rs:298`, feature, read). This predates 13.1. The gui's `SimPaused` belief stays false, so the first press sends `Paused` to an already-paused daemon.
- **The served run-shape test panics, rather than failing, when the stream ends early, and three served behaviours are untested** (`crates/simd/tests/bench.rs`, edge, read). The panic comes from `after.remove(0)` / `take(6)`. The client-command count, the abandon line and two clients have no test, though all three were RAN live by the edge and acceptance layers.
- **An off-map designate/cancel/remove rect is accepted silently** (`crates/sim-core/src/lib.rs:3061-3071`, acceptance, RAN). This predates 13.1 and breaks Epic 12 standing AC 6. Filed as **#214**: the issue is the state, this line is the record.

## Deferred from: code review of 13-1-scripted-runs-and-the-tick-bench, run 2 (2026-10-22)

- **An over-long `RUNS` digit string passes tick-bench's validation** (`scripts/tick-bench.sh:40`, edge, RAN). `RUNS=99999999999999999999` makes `[ -lt 3 ]` fail with `integer expression expected` (status 2, read as false by `||`), and the script builds and would loop effectively forever. It is loud, not silent. The fix is a length cap such as `^[0-9]{1,4}$`.
- **perf_summary pools the paused tail after a scenario's `done`** (`scripts/bench/perf_summary.py:121-147`, feature, RAN). F3's `MARKED` line shows where the run ended, but p50/p95, `over Ns` and the hitch counts still include every cheap paused frame up to quit, so the run's figures read low. The seat card discloses it. A cut-at-mark option would close it.
- **No committed test drives F3 through to the CSV's `mark=1`** (`crates/gui/src/perf.rs:265`, `ingest.rs:902`, feature, scratch test RAN green). `f3_no_longer_toggles_the_diagnostic_overlay` checks only the overlay. Dropping `mark_perf_frame_on_key` from the Update tuple would keep the suite green and silently remove 13.1's seat-card end marker.

## Deferred from: code review of 13-2-the-way-through-pathfinding-and-reachability-spike (2026-10-24)

- **The 313 → 20.8 ms headline compares runs taken under different loads** (`13-2-signoff/proposal.md:208`, acceptance, RAN). The base ran in a batch of four `simd`s, and pile-memo ran beside one census. Review re-runs read 303.7 → 24.25 (12.5x, shared load) and 338.0 → 20.94 (16x, back to back). Counts and `state=e0b2df85` are equal. Only the ms ratio is soft, and "a fifth of the budget" by the mean holds.
- **The 256² scale cells are lower bounds** (`proposal.md:210-212`, `scale-table.md`, acceptance + edge, RAN). In 2,000 ticks nothing reaches the pile at 256², so pile-memo's 5.69/8.45 ms and "A\* is the next cost at 256²" omit the full-pile cost. The proposal discloses it; an M4 sizing read should label them lower bounds.
- **§ Issues vocabulary** (`proposal.md:305-306`, acceptance, read). #159/squeeze reads "unchanged (not movement)" with no number, though squeeze's 256² exhausted counts differ (10/16/74/118/141 against 10/10/131/218/138). #186's "worse/reshuffled" is off AC 4's vocabulary. #204/squeeze reads "unchanged" while seat-slow goals move 12 → 11.
- **The sweeps table has no pile-memo column, and squeeze variant A is unbacked** (`proposal.md` § Prototypes, acceptance, RAN). pile-memo's sweep lines equal C0, as verified from `census-pile-memo.txt`. Variant A's "nearly inert" and "sweep byte-identical" have no patch or raw output.
- **Raw-file provenance** (acceptance + feature + edge, RAN). The cost-8 and conn-I census files share their sibling's header; the env knobs `FV_CLAMBER_COST=8` and `FV_CONN=i` are named only in the notes. `scale-base.txt`, `scale-connectivity-sub.txt`, `timer*.txt` and `tickbench.txt` have no patch-hash header. tickbench's SHAs (`ec1478b4`, `e6835ad4`, `09389db1`, `c1bc95db`, `a8ab0c8a`) are dangling objects that `git gc` will prune; their trees equal C0 plus each option patch. `census-base.txt`/`census-ghost.txt` come from the earlier `--runs 1` script, so a re-run differs in the header line only.
- **Uncommitted soundness REDs for 13.4/13.5** (`proto-squeeze.md`, `proto-clamber.md`, `proto-connectivity.md`, acceptance, read). These are prose only: the squeeze holder-Pos sabotage (shares=64), the clamber emitter sabotage (407), the connectivity ramps RED (plan marks 0 → 49), and the lib-test tallies.
- **"28 of 28 `walls_in_a_dwarf` calls in dig-loop"** (`proposal.md:294`, acceptance, read). dig-loop makes 42 calls; the probe measured 28, so the wording should be "28 of the 28 measured".
- **Profile labels** (`proposal.md` § Profile/§ Prototypes, acceptance, read):
  - the ticks column gives the end tick, not ticks run (dig-loop 17640 for 10,000);
  - the option tick-bench deltas are against C0, not base;
  - the control column is one range, not per row;
  - the issue comments link a branch that is not on origin until push.
- **Crews above about 48 spawn across several z-levels** (`prototypes/scale.patch` spawn hunk, `scale/README.md`, edge, RAN). The spawn BFS widens over ramps: crew 200 lands on 4 levels, crew 400 on 6-8. All dwarves spawn and are distinct, but the README says "camp ring".
- **A SIGKILLed census or scale run leaves a stale `.git/worktrees` entry** (`13-2-signoff/census.sh:11`, `scale.sh:11`, edge, read). The EXIT trap does not run on SIGKILL. Fix with `git worktree prune`.
- **Timer shares are inclusive, and the counters inflate `pile_targets`** (`prototypes/timer.patch`, blind, read). `walls_in_a_dwarf(_from)` contains the timed `stranded`. Counter bookkeeping inside the timed `pile_targets` (one BTreeMap insert per hit, about 20M in plan-compact) inflates its share by a few percent. The headline is not affected.
- **`can_clamber` keys on the counters' sticky caller label** (`prototypes/clamber.patch`, blind, read). It is harmless in the prototype, because every live caller sets a label. 13.5 must take a real parameter.
- **Squeeze's wait timer is unsaved and unhashed** (`prototypes/squeeze.patch`, blind + feature, read). A save mid-stand-off restarts the 10-tick wait. A real 13.4 probably adds it to the save, which rots `scenarios/saves/*` (13.4's own #206 reproducer) unless it uses `serde(default)`. No test loads `scenarios/*.json`, so the rot would show only at the next census or tick-bench.

## Deferred from: code review of 13-2-the-way-through-pathfinding-and-reachability-spike, run 2 (2026-10-24)

- **The MISSING flags never change an exit code** (`13-2-signoff/census.sh:80`, `scale.sh` awk `END`, edge + feature, read). `census.sh`'s `fail` counts only sweep failures, and `scale.sh` always exits 0. Round-1 item 8 asked for a printed flag, and no caller gates on these scripts' status.
- **`census.sh` arms MISSING by basename only** (`census.sh:18`, edge, RAN). `counters.patch` passed under another name (`/tmp/c.patch`) leaves `counted=0`, and a silent scenario prints nothing. Every committed stack uses the canonical name.
- **The `scale.sh` digest sed is single-digit** (`scale.sh:41`, edge, RAN `--runs 10`). It matches `run \([0-9]\)\/[0-9]:`, so `SCALE_RUNS>=10` passes the raw `bench … run` lines through. `state=` and `over10=` stay visible.
- **`13-5-clamber-over-…: backlog` is a plain board key** (`sprint-status.yaml:2765`, feature + acceptance, traced). create-story's first-`backlog` scan picks it once 13.4 leaves backlog. Only the epic heading "*(only if ruled)*" and a YAML comment carry Ruling 2. Wolf ruled (a) at run 1. This is the board-order-contradicts-ruling shape, so check it when 13.4 closes.
- **Patch pass 1's "full gate green at `b3a4bf74` (3902 s)" has no pasted block** (story Change Log, acceptance, read; not re-run). M3-4's one full gate at PR is the binding one.

## Deferred from: code review of 13-3-the-pile-remembers-pile-memo (2026-10-25)

- **Test fixtures assign `Terrain.tiles` directly, bypassing `set_tile`** (`crates/sim-core/src/lib.rs:5290`, `:5369`, `:5446`, `:6862`, blind + feature + acceptance, read). Pre-existing for the `open` cache; the 13.3 memo widens it. A future test that rewrites `.tiles` after a `pile_targets` call gets a stale depth map. No current instance: each fixture writes before any tick. Production writes go through `set_tile` only.
- **`launch-gui.ps1` accepts a non-hex stamp that git resolves** (`scripts/launch-gui.ps1:212`, edge, RAN git). `gui build HEAD` or `gui build main` resolves and verifies; a stamp starting with `-` (other than `-dirty`) reaches git as an option. Unreachable from `crates/gui/build.rs`, which emits only hex, `unknown` or a suffixed hex form. Guard if ever needed: `$stamp -notmatch '^[0-9a-f]{4,40}$'`.

## Deferred from: code review of 13-4-squeeze-past-two-dwarves-trade-tiles (2026-10-26)

- **A `Squeeze` whose `since`/`last` is ahead of the tick panics in debug** (`crates/sim-core/src/lib.rs:1694`, `:1700`, blind, RAN). `now - squeeze.last` overflows; release wraps and restarts the wait. Only a hand-edited save reaches it (`from_save` copies the fields unchecked). Fix if ever needed: `saturating_sub`.
- **A leftover `Squeeze` is reused if the same pair meets again within 20 ticks** (`lib.rs:1689-1697`, blind read + feature RAN). Removed only by the holder's swap; the partner keeps his, and an unswapped stand-off keeps the holder's. Never observed: all 63 swaps over the 10 scenarios waited 11 ticks.
- **The #185 chain shift and the squeeze race on long idle chains** (`lib.rs:1836-1850`, blind, read). The swap at the second look drops the idle blocker's `Path` even if `make_room` had just sent him. B's semantics, pre-dates e9712e5f; pinned only by `tile_trades <= 2`.
- **`try_squeeze` finds the holder by an O(n) unfiltered `iter_entities()` scan** (`lib.rs:1679-1683`, blind, read). Correct while ids share one allocator; the caller could pass the entity.
- **The saved `since` and `last` are not told apart by any test** (`crates/sim-core/tests/save_load.rs:931`, edge, RAN: four field-swap sabotages SURVIVED). Equivalent today: `since == last` until the swap.
- **The wait length is pinned only by a test that reads the constant** (`lib.rs:7233`, `:7290`, edge, RAN). `SQUEEZE_WAIT_TICKS = STEP_REST_TICKS + 1` SURVIVED; comparison off-by-ones are KILLED. Ruling 1 fixes the value.
- **The stale-timer window and the blocker-id check are killed only by the cage sweep** (`crates/sim-core/tests/scenario.rs:3171`, `:3180`, edge, RAN). No `13-4.sh` row for either.
- **No mutation row pins AC 2's one-write sabotage against `step_and_watch`** (`mutations/13-4.sh` row 2, acceptance, RAN). The payload does fail `step_and_watch` (`scenario.rs:4813`), but the row selects only the lib `watch` test.
- **The `UNFINISHED_LATE` comment cites traces holding only 2 of its 4 runs** (`scenario.rs` `UNFINISHED_LATE`; `13-4-signoff/diag-traces-waits-10-20-30.txt`, acceptance, RAN). Seeds 9 and 13 (shape B) are absent; `probe187-extended.rs CASES=9:6,13:6` on HEAD confirms the shape.

## Deferred from: code review of 13-4-squeeze-past-two-dwarves-trade-tiles, run 2 (2026-10-27)

- **The new idle-exit-ahead test jumps the clock by `SQUEEZE_WAIT_TICKS` in one hop** (`crates/sim-core/src/lib.rs:7344`, blind, read). It passes only while the wait is at most the 20-tick `last` window. Raising the wait would make it fail loudly.
- **The new test does not assert the holder's `Squeeze` is gone after the swap** (`lib.rs:7344-7351`, blind, read). `occupied` is never read back either.
- **The new test's fixture is not a live shape** (`lib.rs:7309-7354`, feature, RAN). Live, an idle blocker walks a free exit within 10 ticks (30 of 30 looks). The branch is reached only through a timer carried over from a head-on stand-off (a cancel mid-stand-off). A tick-driven cancel case would pin the real route; it waits on 13.4 run-2 decision 1.

## Deferred from: code review of 13-6-two-hundred-on-256 (2026-11-01)

- **`generate_world` reports any worldgen panic as "crew N does not fit the camp's ground"** (`crates/simd/src/main.rs:107-118`, edge + feature, RAN). `--crew 18446744073709551615` panics with `capacity overflow` and is mislabelled, although the true panic prints on the line above. Fix if ever needed: carry the panic payload's message, or bound `--crew`.
- **After a later snapshot shrinks the world, the gui focus stays outside the new ceiling until the next pan or place** (`crates/gui/src/camera.rs` `fit_world`, `ingest.rs` `follow_snapshot(first=false)`, edge, read). This is by design per the doc comment. Only a Load or reconnect onto a smaller world reaches it.
- **The fog-volume fix `27fc5c0b` (`fog_volume_transform`) has no row in `mutations/13-6.sh`** (`crates/gui/src/ingest.rs`, acceptance, read). Only a hand sabotage is recorded. The 128² box is pinned exactly by its test.

## Deferred from: code review of 13-7-the-long-way (2026-11-02)

- **`route_to_nearest`'s doc comment still says "Bounded by `MAX_ASTAR_NODES` expansions, like every other search"** (`crates/sim-core/src/lib.rs:1246`, acceptance, read). It has been false since 13.7: two sites now size their budget to the world, `claim_jobs` and (review run 1, decision 1) the `execute_jobs` re-plan.
- **AC 3's tick-120 retry is done by the four one-cell-pocket miners, not by the dwarf in the area over 50,000 cells** (`crates/sim-core/src/lib.rs:5658-5729`, acceptance, read). Miner 0 holds dig 10 from tick 100, and `claim_jobs` skips busy dwarves. The tick-100 half is pinned by row 2. The large-area re-flood on retry is not.
- **The claim's `unreachable!` arms rest on a consistent heuristic and unit step cost, unpinned** (`crates/sim-core/src/lib.rs:656-668`, blind, RAN). Blind's probe: 135 random searches with `budget = tiles.len()` never exhausted, and budget used equalled `explored.len()` on every failure. A future weighted tile or non-unit move would turn this into a daemon panic. Hardening, if ever needed: a test pinning budget used ≤ distinct cells, or demote the arms to `continue`.
- **No scenario file carries the #159 shape** (`scenarios/`, feature, RAN). A far-only variant (6 far 3×3 dig columns, 110 commands) reads identical on `main` and HEAD (`state=a6d36685fc5e9cbc`, `done=dig:8`). Only AC 1's sim-core test exercises a reachable job behind unreachable ones on 256².

## Deferred from: code review of 13-7-the-long-way, run 2 (2026-11-03)

- **An unreachable `execute_jobs` re-plan now floods the claimant's whole component, with no per-tick cache** (`crates/sim-core/src/lib.rs:2250-2258`, blind + feature, read; cost measured by patch pass 1). On the 64,300-cell valley this is the recorded +2.6-3.9% mean and +21% max tick against `35c6d6f4`. The cost grows with the dug-out area. Inferred at about 35 ms per 64k-cell flood in release, a 300k-cell colony would pay about 160 ms per unreachable re-plan, once per affected dwarf on the same tick: `claim_jobs`' `components` cache does not reach this site, and `astar_with_budget`'s returned component (`.2`) is discarded here. No scenario reaches that size: the 2,500-tick bench digs 2,146 cells. Revisit with NFR12 (#224) or when a scenario digs out a large area.
- **`resolve_blocked_step`'s reroute is still capped, so a far walker on open ground over 50,000 cells waits behind a parked job-holder even when a detour exists** (`crates/sim-core/src/lib.rs:1871`, `:2283-2297`, blind + feature, read; no repro). He keeps his claim, and a worker clears in `DIG_WORK_TICKS`, so this is normally a delay. It becomes a permanent silent stall only behind a holder parked for good (a carrying miner waiting at `:2229-2232`, or an undetected wait ring, `:1794`). The `MAX_ASTAR_NODES` NOTE (`:52-58`) states it, and AC 4 as amended rules it.
- **`a_far_claim_is_kept_through_terrain_churn_past_the_node_cap` proves the claim is kept for 200 ticks, not that the dig completes** (`crates/sim-core/src/lib.rs:5773-5880`, blind, read). Feature ran the same fixture and churn to completion in release on a private copy: `dug_at=Some(11140)`, `claims=1 releases=1` (the release is the completion), through about 1,390 path wipes. 11k ticks is too slow for a debug unit test. The fixture is a hand-built geometry class (a 50,800-cell hollowed plate with the goal 2 cells away by heuristic and about 1,000 by path) that the fresh valley does not produce. It belongs with run 1's "no scenario carries the #159 shape".

## Deferred from: code review of 13-8-they-keep-coming (2026-11-10)

- **`Arriving` is kept while the dwarf holds a job** (`crates/sim-core/src/lib.rs:1707`, blind + feature). It is removed only at `release_claim`, so `World::arriving_count()` and the bench end line's `arriving=K` count working dwarves mid-run (seat-like: 104 job-takes while `Arriving`). The end-of-run reading is unaffected.
- **Tick-bench rows BEYOND FLOOR without a ruling** (13.8 Task 7, acceptance). At `94968b93`, plan-compact-piles, plan-spread-piles, plan and seat-slow read +2.5–4.9% and were dismissed as "under |control|×2". Task 11 then made them 46–69% faster (99440a2a→4a197a50), but no `main`→HEAD table was re-run.
- **Orphaned comment in `claim_jobs`** (acceptance). "Before `attempted`: a dwarf of another trade must not stamp a cooldown on this job." now sits above a `debug_assert!`; the `continue` it described was folded into `can_try`.
- **`reach_from` duplicates `spawn_dwarves`' BFS spill** (acceptance). They use the same neighbour order, so they agree today; the Dev Notes asked for reuse.
- **Arrival streams mixed with XOR** (`crates/sim-core/src/lib.rs:3978`, blind + acceptance). `seed ^ STREAM_ARRIVAL ^ tick` lets seeds S and S^Δ share draws at swapped ticks. No same-seed AC is affected.
- **`arrive` hitch at 256²** (`crates/sim-core/src/lib.rs:3963`, feature, measured). About 35–65 ms on the firing tick (two whole-component BFS walks plus `world_blocked`); `they-keep-coming` max 53.5 ms, 29 ticks over 10 ms. It is a one-frame hitch about every 5 s at fast4x and is not the run-3 stops (#231).
- **Entry cell may be underground** (`crates/sim-core/src/lib.rs:3990`, blind). Any edge cell in the camp's walkable component qualifies at any z, so a tunnel dug to the border can host a group. The spec's wording allows it.
- **No simd test sees the crew grow over a live delta** (`crates/simd/tests/serve.rs`, edge). Only the first snapshot is read; the gui mirror test covers the client side.
- **TUI never names an arrival at a normal width** (`crates/tui/src/view.rs:470`, feature). One roster row, ordered by id: the five embark dwarves fill 100 columns. Tracked as #230.
- **Arrivals give up their walk-in: 77 of 195 at 256² end at `ARRIVAL_PATIENCE_TICKS`, 3–13 cells from `to`** (acceptance, MED, measured; Wolf 2026-11-10: "2", own story, AC 3 (i) not met). Seat-like: 81 near / 10 give-up / 104 job. The blocker is #227's camp crowd. `arriving=0` holds by construction under the wait limit, so the fixing story must measure give-ups. THE ISSUE IS THE STATE: #232.

## Deferred from: code review round 2 of 13-8-they-keep-coming (2026-11-11)

- **`a_crew_too_big_for_the_camp_is_an_error_naming_the_crew` pins an unreachable panic** (`crates/simd/src/main.rs:1263`, feature, measured). Crew 1,000,000 hits the epithet `expect` (`lib.rs:3099`), which the new `check_crew` ceiling makes unreachable for users. No test exercises a camp that is really too small; on DEFAULT_SEED 256 dwarves fit even at 128², so the "does not fit the camp's ground" message has no shown trigger.

## Deferred from: code review of 13-8b-after-the-big-dig (2026-11-18)

- **The daemon's log names no build** (`crates/simd/src/main.rs`, startup; feature, read). Seat run 4's build had to be inferred from its step means ("`cde6e93f` or later"). One line at startup giving the build SHA would close this for every future seat run. The gui already stamps its build; simd does not.
- **`wire_tap.py` fails ungracefully on a dropped connection** (`scripts/bench/wire_tap.py`; edge, RAN). It gives an uncaught `ConnectionResetError` traceback when the daemon dies. `create_connection` has no timeout or retry, so it dies if the daemon is not up yet. A truncated final line is written as a short row with `tick=-1`. The CSV stays intact, because it is line-buffered.
- **The pile-cell exclusion in `resolve_blocked_step` covers every zoned cell, occupied or not** (`crates/sim-core/src/lib.rs:2151-2166`; blind, read). In a one-wide corridor that is zoned end to end, case 1's step-aside and exit never fire, so the idle blocker waits for the squeeze after `SQUEEZE_WAIT_TICKS`. This is slower, not a deadlock. `make_room_down_the_idle_chain` still does not apply the exclusion (its NOTE says so).

## Deferred from: code review round 2 of 13-8b-after-the-big-dig (2026-11-19)

- **The tick timer times a client's connect snapshot as neither step nor send** (`crates/simd/src/main.rs:463-484`; feature, RAN). The snapshot is encoded inside the iteration, so the window where a client joins carries one `over` with small step/send maxes, which AC 18's doc comment reads as "the machine". Seat-like at Normal: a mid-window connect stalled the stream 152 ms against a 100 ms period. This is pre-existing (AC 18's original code). A reading note is enough unless connects become frequent.

## Deferred from: code review of 13-9-forage (2026-11-24)

- **`tend_plants` walks every plant every tick** (`crates/sim-core/src/lib.rs:585`; blind, read). Two O(P) passes, about 1.9k plants at 256². The sim tick is measured equal to main on seat-like (`13-9-signoff/tick-bench-seatlike-main-vs-4251c099.txt`). A pass driven by `changed` or by dirty terrain would make it free.
- **`next_trip_job` scans every entity and every job per bush picked** (`crates/sim-core/src/lib.rs:1964`; blind, read). Once per forage; it grows with the number of marks.
- **The simd load validator accepts a plant on a non-standable cell** (`crates/simd/src/main.rs:673`; edge, RAN). `tend_plants` removes it on tick 1, so it is a one-snapshot phantom bush. Self-healing, like the carried-stone position note at `:908`.
- **A rect spanning `i32::MIN..i32::MAX` is refused although it holds ripe bushes** (`crates/sim-core/src/lib.rs` `apply_command`; edge, RAN). ±100000 marks all of them. Crafted input only; the refusal text is misleading.
- **A multi-level, inverted or bad-kind client command is dropped with only a daemon stderr line** (`crates/simd/src/main.rs` `read_inbound`; edge, RAN). Pre-existing (memory `wire-rect-single-level`). The client gets nothing; only the gui forage drag was made to avoid it (`9d252bee`).

## Deferred from: code review round 2 of 13-9-forage (2026-11-25)

- **The simd load validator's `forage_trip` excuse does not check the carrier's profession** (`crates/simd/src/main.rs:942`; edge, read). A Miner or Woodcutter carrying berries while holding a Forage job is accepted. Hand-edit only: `set_profession` releases the claim, so the sim cannot write it, and the Forage-job arm has no profession check either. Pre-existing gap.

## Deferred from: code review of 13-10-hungry-and-miserable (2026-11-28)

- **The tui roster at 80 columns hides the need word past the second dwarf** (`crates/tui/src/view.rs:559-590`; edge+feature, RAN). Pre-existing roster truncation, #230. The need word adds 7–10 characters a dwarf. The status counts still show.
- **Every delta carries `hungry` and `miserable` for every dwarf, every tick, on hunger-off worlds too** (`crates/simd/src/bridge.rs:241-250`; edge, read). The delta resends every entity every tick by design. About 34 B a dwarf a tick, not measured.
- **The gui misery line is silent for a dwarf already miserable when first seen, or after a Load** (`crates/gui/src/ingest.rs:1884-1900`; edge, read). Q5 asks for a line at each change, and a first sight is not a change.
- **An `Eat` job's saved `target` cell is only bounds-checked against its item** (`crates/simd/src/main.rs:1417-1427`; edge, read). A hand-edited save only. Only the displayed job target is wrong.
- **`find_meal` is costly per hungry dwarf** (`crates/sim-core/src/lib.rs:788-875`; blind, read). `item_entity` scans every entity once per stored item. With no stored food, `cells_of` runs for every ripe unmarked bush. Measured +1.3% at 200 dwarves, hunger on against off. Revisit if the bench grows.
- **A miserable dwarf on a crowded tui cell loses the cold colour** (`crates/tui/src/view.rs:443`; feature, read). Pre-existing: `crowd_cell` wins.
- **A frozen carrier can never be released by misery** (`crates/sim-core/src/lib.rs:912-919`; feature, RAN). The carry exemption waits on a carry that, for seat-slow's Bifur (stone 138, job 128), never ends. Pre-existing frozen carrier (memory `stuck-tunnel-seat-confirmed`).

## Deferred from: code review round 2 of 13-10-hungry-and-miserable (2026-11-28)

- **Four of five designate refusals clip on the tui status line at 80 columns** (`crates/tui/src/view.rs:529-537`; edge, RAN). With the 44-character prefix, the dig, forage, cut and channel refusals lose their cause text ("or the mark limit is reached"). Only the stockpile and trade refusals fit. Pre-existing, before 13.10.
- **COVERAGE HOLE: round 2's Feature Auditor was stopped before it reported.** No live re-drive of the patches (arrivals to t9000, a mark during a meal, a hunger-off Load, the card walk) ran in round 2. The seat run (AC 12) is the remaining live check.

## Deferred from: code review of 13-11-idle-at-the-fire (2026-12-11)

- **simd's load validator accepts an arriving or miserable dwarf in a rest state** (`crates/simd/src/main.rs:1129-1174`; edge, read). The first snapshot after Load sends `nap` or `gather` for one tick, then `wander` resets him. A hand-edited save for an arrival; a miserable one can be sim-written, if hunger runs after `wander` in a tick.
- **The gui idle stderr line is silent for a dwarf already napping or gathering when first seen** (`crates/gui/src/ingest.rs` `idle_change_lines`; edge, read). This matches the misery line (13.10 deferral).
- **Two AC proxies** (auditor, read). AC 11's `moved=0` world is a crew held in `Nap{u64::MAX}`, not a crew boxed in. AC 3's meal half compares Nap with Wander only, not AtFire.
- **A doc comment for `reach_from` sits above `home_spot`** (`crates/sim-core/src/lib.rs:5640`; feature, read). Inserting `home_spot` split it.

## Deferred from: code review round 2 of 13-11-idle-at-the-fire (2026-12-14)

- **AC 9's reason is still "untraced"** (story patch-pass record; auditor, read). `stored` is 52 against `main`'s 60 on `two-hundred-on-256`. The 256² floors hold, and the record says honestly that the cause is not traced. This is P10's rework, left as recorded.
- **Round-1 closure gaps with no named row** (`crates/sim-core/src/lib.rs:4067`; auditor, read). P1's item-on-route give-up line has no row. P12's push of a `ToFire`, `ToHome` or `Stroll` dwarf is not fixtured.
- **After P2's drop, `gathering` is stale for the rest of the tick** (`lib.rs:4029-4037`; blind, read). It counts one dwarf too many, which is the safe direction, and it is right again the next tick.
- **P2's path drop also covers `ToHome` and `Stroll`, but its comment and test name only the fire** (`lib.rs:4020-4037`; blind, read).
- **A walking-in arrival or an exit-path walker reads `idle` on wait ticks** (`lib.rs:4055-4057`; blind, read). Pre-existing. P1 fixed this flicker for walks to the fire only.
- **`reach_from` is an unbudgeted BFS that now runs in every `World::generate`** (`lib.rs:5629`, `:5716`; blind, read). It runs once per world, and `arrive` already ran the same BFS. Not timed.
- **P8 is tested at one boundary only, and `hungry` can now show without `miserable`** (`crates/tui/src/view.rs:587-594`; edge, read). A refusal wider than `w` breaks out safely. `chars().count()` stands in for display width.
- **`spawn_with_the_crew_held` drops saved paths but not jobs** (`crates/gui/tests/pixel_guard.rs:246-259`; edge, read). It holds only because no guard scenario has a job at tick 3. The full gate is green at `7833c713`.
- **A fire stander pushed aside finishes his stand where the push leaves him, and reads `idle` while moved** (`lib.rs:4057`, `:4184`; feature, RAN). Dwarf 33 in the default fresh game was moved one cell and one level. This is the existing "pushed onto an exit path" NOTE, and it is cosmetic.
