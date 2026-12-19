# 13.11 seat card: idle at the fire (AC 13)

One run on the branch `story-13-11-idle-at-the-fire`: a fresh game with no orders.

## What changed

A dwarf with no job now has an idle life. Your Q2 numbers ship as written, and the timing gets tuned later.

- **Wander.** Every dwarf, the first five included, has his own home spot 10 to 40 cells round the camp, and
  strolls within 8 cells of it. He takes ramps up and down like any walk (#186). A stroll is 2 to 25 cells, then
  he lingers 1 to 40 s (at Normal); both lengths are his own each time, mostly short, some long.
- **Gather at the fire.** Now and then (25% of the choices, every 300 ticks) a dwarf within 48 cells of the
  campfire walks to it and stands near it for 300 ticks. At most 8 walk to or stand by the fire at once; when it
  is full, a dwarf who would have gone wanders instead. One blocked on his way waits up to 100 ticks, then walks
  round the dwarves in his way, and stands where he got to only if there is no way round.
- **Nap.** Now and then (15%) he naps where he stands for 300 ticks.
- After a stand by the fire or a nap he always wanders a full spell, so he never rests twice in a row.
- **Work comes first.** Any job ends the activity on the tick he would have taken it anyway: a napper wakes for a
  dig or a meal exactly when a wanderer would. A miserable dwarf stands, as 13.10 left him.
- With 200 dwarves (the 256² bench) every one of them moves; before this story none did (#227).

The look, plain (your Q5 and Q6 rulings):

- **gui:** a napping dwarf lies on his back (tilted back 85°) where he stands. It pops on and off with no ease.
  A dwarf standing by the fire turns to face it; one walking there looks like any walker. Click him and the panel
  reads `miner napping` or `miner by the fire`, after any need. The gui's terminal prints
  `gui dwarf N idle gather` / `nap` / `off` at each change.
- **tui:** a napping dwarf is drawn `z` in his tunic colour; one by the fire keeps his `☻`. The roster adds
  `napping` or `by the fire` after the trade and any need. The status line ends `fire F  nap N`, last, so at 80
  columns it is the first thing clipped.

## Run: the fresh game, no orders

```bash
# WSL, from the repo, at the branch HEAD
cargo build --release -p simd
target/release/simd 7451
```

```powershell
# PowerShell, from D:\Workspace\frostvein
.\scripts\launch-gui.ps1 -GuiArgs @('--subdiv','4','--perf-log','D:\Workspace\frostvein\.bin\13-11-seat-fresh.csv')
```

Give no orders. Speed up to fast4x and watch for two or three minutes.

1. **Wanderers.** Each dwarf drifts about his own spot with small irregular pauses. Look for one on a slope
   taking a ramp up or down a level.
2. **The ring at the fire.** Within the first minute dwarves walk to the campfire one or two at a time and stand
   round it, facing it, then wander off again.
3. **Nappers.** Now and then one lies down on his back where he is, then gets up and walks on.
4. **The crew growing.** New groups walk in at the edge as before. Each wanders about where his walk ended,
   then joins the same life.

Optional, the tui in a second WSL window during the run: `cargo run --release -p tui`. Look for `z` among the
`☻`, the roster words and the `fire F  nap N` counts at the end of the status line.

The perf log sits beside 13.10's for NFR13.

## Run 2: the spread crew (Amendment 1 trial)

After run 1 ("a big mass of dwarves together"), a trial of four changes:

- **Every arrival has his own home spot**, 10 to 40 cells from the camp, and walks in to it. The first five keep their spots by the fire.
- **Wider wander:** 8 cells round his home, was 3.
- **The fire holds at most 8**, walking there or standing. When it is full, a dwarf who would have gone wanders instead.
- **A dwarf's home never moves to the fire.** After his stand he walks back to his own spot.

Same commands as run 1 (rebuild simd and the gui from the branch first). Give no orders, fast4x, and watch while the crew grows past 50 or so.

**R1. Does the crew read spread out: dwarves living round the valley, a small ring at the fire, and dwarves walking between?**

**R2. Can you now pick out one dwarf napping, one by the fire, and one wandering?**

**R3. Keep it, change it, or drop it? Your words decide Amendment 1.**

## Run 3: stroll and linger

After run 2 ("they walk maybe 4s stop and continue and stop again"), one change on top of run 2:

- **A wanderer strolls 2 to 6 cells in one go**, at walking pace, then **lingers 2 to 25 seconds** (at Normal) before the next stroll. Each dwarf draws his own lengths every time, so no two keep one tempo.

Same commands, no orders, fast4x and Normal, while the crew grows past 50 or so.

**S1. Does the idle crew still read as one tempo, or does each dwarf keep his own?**

**S2. Do the lingers feel right: too long (a still crowd), too short, or about right?**

**S3. Keep it, change it, or drop it?**

## Run 4: walks and stops of any length

After run 3 ("walking and stopping takes always as long time for all dwarves ... especially for walking sometimes much longer"), one change on top of run 3:

- **A stroll is 2 to 25 cells**, most of them short and some long (about one in four 15 or more).
- **A linger is 1 to 40 seconds** (at Normal), most of them short and some long. On average the crowd stands as long as in run 3.

Same commands, no orders, fast4x and Normal, while the crew grows past 50 or so.

**T1. Do the walks and the stops now read as different lengths, dwarf to dwarf and stroll to stroll?**

**T2. Are the long walks long enough, or too long (a crowd always on the move)?**

**T3. Keep it, change it, or drop it?**

## Run 5: after the review (D5, AC 13)

The review patches, on top of run 4:

- **The first five get home spots too** (round 1's D4). A fresh game starts with them walking out from the camp
  to their spots, 10 to 40 cells away; they are no longer the starting party by the fire.
- **A dwarf walking to the fire reads as walking**, never `idle`, so he does not turn to the fire mid-walk.
- **A dwarf blocked on his way to the fire walks round** the dwarves in his way before he gives up (round 1's D1).
- **A resting or walking dwarf pushed aside keeps his home**; only a wanderer's moves.
- **The tui status counts show whole or not at all** at narrow widths (`nap 12` never reads `nap 1`).

Same commands as run 1, with the perf log named for this run:

```bash
# WSL, from the repo, at the branch HEAD
cargo build --release -p simd
target/release/simd 7451
```

```powershell
# PowerShell, from D:\Workspace\frostvein
.\scripts\launch-gui.ps1 -GuiArgs @('--subdiv','4','--perf-log','D:\Workspace\frostvein\.bin\13-11-seat-run5.csv')
```

Give no orders. fast4x and Normal, while the crew grows past 50 or so. The tui in a second WSL window:
`cargo run --release -p tui`, once at your usual width and once at 80 columns.

**U1. The fire-facing pose. Do the dwarves standing by the fire face it, and does one walking there look like any
walker?** (Run 1's Q3 was "no idea": it was never seen in a crowd.)

**U2. The nap pose. Can you tell a napping dwarf, lying on his back, at your usual zoom?**

**U3. The tui. Do the `z`, the roster words (`napping`, `by the fire`) and the `fire F  nap N` counts read? The
counts always show while the map holds a dwarf, `fire 0  nap 0` included: keep that, or show them only when
someone is idle?**

**U4. The ring at the fire (round 2's D7).** By measurement about 2 to 3 dwarves stand at the fire at once
(mean 2.6 at crew 200, 1.9 in the fresh game; at most 6), because most of the 8 places are held by dwarves still
walking there from homes 10 to 40 cells out. The tui `fire F` count reads 2 to 3. **Does that read as a crowd at
the fire, or too few?** Numbers are tuned later (your Q2 ruling); this asks only whether the look is right.

**U5. The gui frame rate.** The perf log `.bin\13-11-seat-run5.csv` goes beside 13.10's `.bin\13-10-seat-fresh.csv`
(NFR13). Did the frame rate feel any different from 13.10's fresh game?

## Run 6: a fuller ring (U4)

Your run 5 ruling, on top of run 5:

- **Walking to the fire and standing by it count apart.** 8 may walk there and 8 more may stand; a dwarf who
  arrives at a full ring wanders off.
- **A stand by the fire lasts 60 s at Normal** (was 30 s).
- The stand stays 3 cells out: 2 put the ring on a stockpile laid round the camp and jammed its haulers.

By measurement about 6 to 7 stand at the fire at crew 200 (was 2 to 3), at most 8.

Same commands as run 5, with the perf log named for this run:

```bash
# WSL, from the repo, at the branch HEAD
cargo build --release -p simd
target/release/simd 7451
```

```powershell
# PowerShell, from D:\Workspace\frostvein
.\scripts\launch-gui.ps1 -GuiArgs @('--subdiv','4','--perf-log','D:\Workspace\frostvein\.bin\13-11-seat-run6.csv')
```

Give no orders, and let the crew grow past 100 or so.

**V1. The ring at the fire. Does it read as a crowd at the fire now?**

**V2 (optional). The tui, not seen at run 5:** `cargo run --release -p tui`. Do the `z`, the roster words and the
`fire F  nap N` counts read, and should the counts show only when someone is idle?

## Questions

**Q1. Is the idle crew alive and not boring at fast4x: wandering, gathering and napping in a mix you can see?**

**Q2. Does the nap pose read: can you tell a napping dwarf at your usual zoom?**

**Q3. Does the stand by the fire read: do the dwarves there face the fire?**

**Q4. The tui (optional): do the `z`, the roster words and the status counts read?**

Your answers in your own words, please. They go into the story as you say them. A concrete look defect named
here is fixed in this story; anything else goes to an issue.

## Sitting

**2026-12-07, run 1 (the fresh game, no orders), branch at `a19d5071`.** Wolf's words:

- Q1: "well it's a big mass of dwarves together so hard to say who is doing and what and when"
- Q2: "i did once in the start when there were just few dwarves"
- Q3: "no idea"
- Q4: not sat.

**2026-12-07, run 2 (the spread crew), branch at `b554e0cc`.** Wolf's words: "ok better.. but maybe one of the issues is that all dwarves are kind of in sync... they walk maybe 4s stop and continue and stop again .. so it doesn't look natural". On the rhythm: "Same rhythm, each his own". R1-R3 not answered one by one.

**2026-12-08, run 3 (stroll and linger), branch at `94e06fe6`.** Wolf's words: "Well now they have their own tempo except walking and stopping takes always as long time for all dwarves so length for walking and waiting could be random and especially for walking sometimes much longer". S1: each his own tempo. S2/S3 not answered one by one.

**2026-12-09, run 4 (walks and stops of any length), branch at `0519b28a`.** Wolf's words: "T1 yes T2 yes now..we can tweak it later on T3 yes ... now it feels more natural already so I am happy atm". Kept; lengths tuning deferred.

**2026-12-19, run 5 (after the review: D5, D7, AC 13), branch at `6b676525`.** Wolf's words: "csv is in signoff folder.. still perf issues but need to probably have another story for fixing those"; "yes.. also digging large areas are still a big issue"; then, one by one: "U1 yes U2 yes U3 did not check tui U4 too few I think". So U1 (the fire-facing pose) and U2 (the nap pose) pass; U3 (the tui, and whether the counts always show) was not sat; U4 (the ring of 2 to 3 at the fire, D7) reads too few, and that is open for Wolf's ruling. Round 3 of the review skipped.

U5, the perf log `13-11-signoff/13-11-seat-run5.csv` (vsync on, subdiv 4, 10,971 frames over 203 s, crew 5 to 200, no edit frames). Steady frametime by crew:

| crew | p50 | p95 | frames >= 50 ms |
|---|---|---|---|
| 5-19 | 16.2 ms | 21.4 | 4 |
| 50-99 | 15.7 | 29.5 | 2 |
| 100-149 | 18.4 | 40.6 | 15 |
| 150-198 | 18.5 | 50.2 | 52 |
| 200 (66 s) | 19.6 | 61.8 | 329 |

The median barely moves (13.8 run 3 read 19.8 ms at crew 198 before its big dig); the stutter does: p95 62 ms against 13.8's 21.8, and a frame of 50 ms or more every 135 ms (median gap) at crew 200. A likely contributor is the whole crew now moving where idle dwarves used to stand; not traced. 13.10's `.bin\13-10-seat-fresh.csv` stays on the Windows side and is not compared. Wolf: perf goes to a follow-up story, digging large areas with it; the open issues are #224 (crowd frame cost), #245 (dig frame cost), #225 and #236 (the sim after a big dig).
