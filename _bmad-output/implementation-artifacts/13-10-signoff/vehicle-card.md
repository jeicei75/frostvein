# 13.10 seat card: hungry and miserable (AC 12)

Two short runs on the branch `story-13-10-hungry-and-miserable`: a fresh game, then a world with no food.

## What changed

Dwarves get hungry. In the fresh game hunger is on, and it rises one point a tick from a staggered start.

- **Hungry** (from 12,000: 20 min at Normal, 60 s at fast4x). A dwarf with empty hands leaves his work to eat.
  He eats a stored berries item on the pile first. With none stored, he eats at the nearest ripe bush that
  nobody has marked. He stands at it for 20 ticks and then goes back to work. A bush he ate from regrows,
  like a foraged one. His left job stays queued, and someone does it later. A dwarf carrying something
  finishes the carry first.
- **Miserable** (from 18,000: 10 min later at Normal, 30 s later at fast4x). Only when no food can be reached.
  A miserable dwarf drops his trade work and takes no new work until he has eaten.
- **One berry is one meal.** A berries load of 5 feeds five dwarves, one at a time, and is gone at 0.

Every committed scenario ends as it does on `main`. Hunger is off there, and it is on only in the fresh game and
the 256² bench.

The look, plain (your Q5 and Q6 rulings):

- **gui:** a miserable dwarf is drawn leaning forward (20°) and a little sunk (0.05 cells), over any animation. It
  pops on and off with no ease. Click him and the panel reads `miner miserable` (or `miner hungry`). The gui's
  terminal prints `gui dwarf N miserable on` / `off` at each change.
- **tui:** a miserable dwarf's `☻` turns cold grey-blue instead of his tunic colour, and a hungry one keeps his
  tunic. The roster adds `hungry` or `miserable` after the trade. The status line always ends
  `hungry H  miserable M`, after any refusal, so the counts never push a refusal off.

## Run 1: the fresh game (hungry dwarves eat)

```bash
# WSL, from the repo, at the branch HEAD
cargo build --release -p simd
target/release/simd 7451
```

```powershell
# PowerShell, from D:\Workspace\frostvein
.\scripts\launch-gui.ps1 -GuiArgs @('--subdiv','4','--perf-log','D:\Workspace\frostvein\.bin\13-10-seat-fresh.csv')
```

1. Make a pile near the camp (key 3), and drag a dig (key 1) over a patch of ground beside it, so the miners have
   work to leave. Mark no bushes yet.
2. Speed up to fast4x. Within about a minute every dwarf turns hungry one by one. Each walks to a ripe
   bush, stands there a moment, and goes back to his work. A miner digs, eats, and digs again. A dwarf carrying a
   stone sets it down first. That bush loses its berries and regrows about 15 s later.
3. Press 6 and drag over a few ripe bushes near the pile. Haulers carry the berries to the pile. When the next
   dwarves get hungry, they eat at the pile instead, and the load shrinks and then goes.

## Run 2: no food anywhere (miserable dwarves)

```bash
# WSL: Ctrl+C run 1's daemon first
target/release/simd 7451 --scenario _bmad-output/implementation-artifacts/13-10-signoff/no-food.json
```

```powershell
.\scripts\launch-gui.ps1 -GuiArgs @('--subdiv','4','--perf-log','D:\Workspace\frostvein\.bin\13-10-seat-nofood.csv')
```

The world is your 12.12 seat-slow save with no bushes and no berries. Its five dwarves are a few hundred ticks short
of miserable. It runs at fast4x once the gui connects. Within about 3 to 11 s each dwarf turns miserable, one at a
time: he leans forward and stays that way. There is nothing to eat. Only Ori and Frar, the two haulers, have work to
stop: they drop their hauls. Nain and Dori have no work in this save from the start. Bifur keeps the stone he carries:
he is the known frozen carrier (13.4), and hunger never interrupts a carry.

The perf logs sit beside 13.9's seat reading for NFR13.

## Run 3: the misery half again (after the 2026-12-06 sitting)

Same commands as run 2, on the build that carries the fix (pull the Windows checkout, rebuild simd). What changed
since your sitting:

- A miserable dwarf with no job now **stands where he is**, slumped. He no longer roams. He still steps out of
  another dwarf's way.
- A miserable dwarf with food in reach still walks to it. He now also eats berries lying off a pile, and a ripe bush
  you marked for forage when nobody is fetching it (the mark is spent). Run 2's world has no food, so here all five
  just stand.

- The crew list (top right, nothing selected) now opens each line with a face: `:)` fed, `:|` hungry, `:(`
  miserable. The faces are green, yellow and red; a miserable dwarf's name turns a cold grey-blue. Run 1's fresh
  game shows a green `:)` turning a yellow `:|` and back as dwarves eat.

Devpod check on the real daemon, this scenario: all five miserable, and the dwarves in view on z 10 and z 15 held
their cells across four tui frames 25 s apart (ticks 58,668 to 73,534).

**Q1 again: with the dwarves standing, does the slump read?**

**Q3. Do the green, yellow and red faces in the crew list read by day and by night, and is the cold name still
readable?**

## Questions

**Q1. Does the slump read: can you tell a miserable dwarf from a working one at your usual zoom?**

**Q2. The tui (optional, `cargo run --release -p tui -- --z 10` in a second WSL window during run 2, the dwarves stand at
z 10 and 15): does the cold `☻` and the status count read?**

Your answers in your own words, please. They go into the story as you say them. A concrete look defect named
here is fixed in this story; anything else goes to an issue.

## Sitting

**2026-12-06 (Wolf), branch head `64d91dd4`.** His words: "Q1 well not really .. dwarves just move around recklessly
with high speed Q2 yes... no need to file issues that were fixed".

- **Q1: no.** The slump does not read. Read from the code, not yet ruled: misery only drops trade work, and
  `wander` (`sim-core/src/lib.rs:3809`) never looks at hunger, so a miserable dwarf with no job roams like any idle
  dwarf, and `no-food.json` runs at fast4x. A 20° lean on a dwarf roaming at four times speed is what he saw.
- **Q2: yes.** The cold `☻` and the status counts read.
- The three run-found bugs of review round 1 get no issues: all were fixed on this branch before merge.

**2026-12-06 (Wolf), second sitting, branch head `46605747`.** His words: "yes now it's clear enough".

- **Q3: yes.** The green, yellow and red faces read. Before the colours he had said of the grey faces: "hard to see
  otherwise during day at least".
- **Q1 again: yes.** Asked whether the slump reads now that the miserable dwarves stand still, his words: "yes it is as readable as it can be without animations.. so yes I can accept the story done".
- **The story is accepted as done.** A slump animation is not part of this story.
