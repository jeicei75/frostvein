#![forbid(unsafe_code)]

mod bridge;
mod scenario;

use anyhow::{Context, bail};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};

const TICK_PERIOD: Duration = Duration::from_millis(100);
const FAST_TICK_PERIOD: Duration = Duration::from_millis(20);
const FAST2X_TICK_PERIOD: Duration = Duration::from_millis(10);
const FAST4X_TICK_PERIOD: Duration = Duration::from_millis(5);
const CLIENT_QUEUE: usize = 16;
const SAVE_PATH: &str = "frostvein.save";
/// Must exceed the largest *legal* world, not merely a typical one. Story 3.1 added
/// designations and zones, and a designate command clips to the whole world — 128x128x32
/// = 524,288 marks encode to ~23.2 MB, over the previous 16 MB cap, so a legal action made
/// the world unsaveable. Matches the client's `MAX_SNAPSHOT_BYTES` so both ends of the wire
/// bound at the same number.
const MAX_SAVE_BYTES: u64 = 64 * 1024 * 1024;
/// Leaves more than 29 billion years of 10 Hz ticks before arithmetic can overflow.
const MAX_LOAD_TICK: u64 = u64::MAX / 2;

/// Caps on what one misbehaving local client can cost the daemon. Phase one is
/// localhost-only (NFR1), so these bound accidents — a buggy client — not attacks.
const MAX_CONNECTIONS: usize = 256;
const MAX_LINE_BYTES: u64 = 64 * 1024;
const LOG_EXCERPT_CHARS: usize = 200;
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// Sticky `accept` errors (EMFILE/ENFILE) repeat immediately; without a pause the
/// loop spins at 100% CPU emitting log lines until the disk fills.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// Decrements the live-connection count when a connection's thread ends.
struct ConnectionGuard(Arc<AtomicUsize>);

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

struct Client {
    tx: SyncSender<Arc<String>>,
    /// Cloned purely so eviction can force the socket shut. Dropping `tx` alone ends
    /// the write thread only once it unblocks, and a client that has stopped reading
    /// leaves `serve` parked in `write_all` for up to two `WRITE_TIMEOUT` windows —
    /// squatting a `MAX_CONNECTIONS` slot for ~60s after the daemon declared it gone.
    stream: TcpStream,
}

/// What the command line asked for.
#[derive(Debug, PartialEq)]
struct Args {
    port: u16,
    pause_at: Option<u64>,
    /// `--scenario FILE`: serve, replaying the file's commands on their ticks (13.1).
    scenario: Option<PathBuf>,
    /// `--bench FILE`: replay the file headless, time every step and exit; no TCP (13.1).
    bench: Option<PathBuf>,
    /// `--runs N`, for `--bench` only.
    runs: usize,
    /// `--dims X,Y,Z`: the fresh game's world (13.6). 256x256x32 unless given.
    dims: sim_core::Dims,
    /// `--crew N`: the fresh game's dwarves (13.6). 5 unless given.
    crew: usize,
}

/// Dims a world can be generated at (13.6): worldgen is proven from 128² (`Dims::DEFAULT`) to
/// 256² (`Dims::FRESH`), at the one height both use. `label` names the field in the refusal.
fn check_dims(label: &str, dims: sim_core::Dims) -> anyhow::Result<()> {
    let wide = 128..=256;
    if !wide.contains(&dims.x) || !wide.contains(&dims.y) || dims.z != 32 {
        bail!(
            "{label} {},{},{}: x and y must be 128..=256 and z must be 32",
            dims.x,
            dims.y,
            dims.z
        );
    }
    Ok(())
}

fn check_crew(label: &str, crew: usize) -> anyhow::Result<()> {
    if crew < 3 {
        bail!("{label} must be at least 3: the first group holds one of each trade");
    }
    let full_names = sim_core::DwarfName::ALL.len() * sim_core::Epithet::ALL.len();
    if crew > full_names {
        bail!("{label} must be at most {full_names}: there are {full_names} full names");
    }
    Ok(())
}

/// `World::generate_with_crew` (or `generate_with_arrivals`, and `with_hunger` when `hunger`), with a crew the camp's ground cannot hold refused by name instead
/// of as a backtrace. NOTE: caught where it is built, not counted beforehand, because sim-core has
/// no public way to count the camp's ground; the panic hook still prints the sim's own message.
fn generate_world(
    seed: u64,
    dims: sim_core::Dims,
    crew: usize,
    arrivals: bool,
    hunger: bool,
) -> anyhow::Result<sim_core::World> {
    std::panic::catch_unwind(|| {
        let world = if arrivals {
            sim_core::World::generate_with_arrivals(seed, dims, crew)
        } else {
            sim_core::World::generate_with_crew(seed, dims, crew)
        };
        if hunger { world.with_hunger() } else { world }
    })
    .map_err(|_| {
        anyhow::anyhow!(
            "crew {crew} does not fit the camp's ground at {}x{}x{}",
            dims.x,
            dims.y,
            dims.z
        )
    })
}

/// The game `simd` starts with no scenario: arrivals on (13.8) and hunger on (13.10). A scenario
/// decides for itself.
fn fresh_world(dims: sim_core::Dims, crew: usize) -> anyhow::Result<sim_core::World> {
    generate_world(sim_core::DEFAULT_SEED, dims, crew, true, true)
}

/// `simd [port] [--pause-at TICK | --scenario FILE] [--dims X,Y,Z] [--crew N]`, or
/// `simd --bench FILE [--runs N]`.
///
/// `--pause-at` lets the DAEMON freeze its own world on a chosen tick. A `gui --static-world`
/// client schedules the same pause (tick 120), but only if it connects before that tick -- 12 s
/// after the daemon starts. A script starts the client within a second; a person at the vehicle,
/// switching windows and running `launch-gui.ps1`, connected at tick 230 and every capture was
/// refused. With `--pause-at 120` the world stops on 120 however late the client arrives.
fn parse_args(args: impl IntoIterator<Item = std::ffi::OsString>) -> anyhow::Result<Args> {
    let mut port = None;
    let mut pause_at = None;
    let mut scenario = None;
    let mut bench = None;
    let mut runs = None;
    let mut dims = None;
    let mut crew = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        // NOTE: OsString, not String — std::env::args panics on non-UTF-8 argv during
        // iteration, which would bypass anyhow and print a raw backtrace.
        let text = arg
            .to_str()
            .with_context(|| format!("argument is not valid UTF-8: {arg:?}"))?
            .to_owned();
        if text == "--pause-at" {
            let value = args.next().context("--pause-at requires a tick")?;
            let value = value.to_string_lossy();
            pause_at = Some(
                value
                    .parse()
                    .with_context(|| format!("invalid --pause-at tick {value:?}"))?,
            );
        } else if text == "--scenario" || text == "--bench" {
            let value = PathBuf::from(
                args.next()
                    .with_context(|| format!("{text} requires a scenario file"))?,
            );
            if text == "--scenario" {
                scenario = Some(value);
            } else {
                bench = Some(value);
            }
        } else if text == "--runs" {
            let value = args.next().context("--runs requires a count")?;
            let value = value.to_string_lossy();
            let count: usize = value
                .parse()
                .with_context(|| format!("invalid --runs count {value:?}"))?;
            if count == 0 {
                bail!("--runs must be at least 1");
            }
            runs = Some(count);
        } else if text == "--dims" {
            let value = args.next().context("--dims requires X,Y,Z")?;
            let value = value.to_string_lossy();
            let parts: Vec<u32> = value
                .split(',')
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()
                .filter(|parts: &Vec<u32>| parts.len() == 3)
                .with_context(|| format!("invalid --dims {value:?}: expected X,Y,Z"))?;
            let parsed = sim_core::Dims {
                x: parts[0],
                y: parts[1],
                z: parts[2],
            };
            check_dims("--dims", parsed)?;
            dims = Some(parsed);
        } else if text == "--crew" {
            let value = args.next().context("--crew requires a count")?;
            let value = value.to_string_lossy();
            let count: usize = value
                .parse()
                .with_context(|| format!("invalid --crew count {value:?}"))?;
            check_crew("--crew", count)?;
            crew = Some(count);
        } else {
            port = Some(text.parse().with_context(|| {
                format!("invalid port argument {text:?}: expected 0-65535 (0 = OS-assigned)")
            })?);
        }
    }
    if bench.is_some() && (port.is_some() || pause_at.is_some() || scenario.is_some()) {
        bail!("--bench runs headless: it takes no port, --pause-at or --scenario");
    }
    // A scenario's end pause IS its freeze point, and the first connect's release would run the
    // world past a `--pause-at` anyway: silently defeated, so refused.
    if scenario.is_some() && pause_at.is_some() {
        bail!("--scenario pauses at its own end tick: it takes no --pause-at");
    }
    if bench.is_none() && runs.is_some() {
        bail!("--runs is for --bench only");
    }
    if (dims.is_some() || crew.is_some()) && (scenario.is_some() || bench.is_some()) {
        bail!("--dims and --crew are for the fresh game: a scenario names its own in its start");
    }
    Ok(Args {
        port: port.unwrap_or(protocol::DEFAULT_PORT),
        pause_at,
        scenario,
        bench,
        runs: runs.unwrap_or(scenario::DEFAULT_RUNS),
        dims: dims.unwrap_or(sim_core::Dims::FRESH),
        crew: crew.unwrap_or(5),
    })
}

fn main() -> anyhow::Result<()> {
    let Args {
        port,
        pause_at,
        scenario,
        bench,
        runs,
        dims,
        crew,
    } = parse_args(std::env::args_os().skip(1))?;
    if let Some(path) = bench {
        return scenario::bench(&path, runs);
    }
    // Loaded before binding, so a bad file never leaves a listening daemon behind it.
    let scenario = scenario
        .map(|path| scenario::Scenario::load(&path))
        .transpose()?;
    let (world, scenario_live) = match scenario {
        Some(scenario) => {
            let world = scenario.world()?;
            let live = scenario::Live::new(scenario, world.tick());
            (world, Some(live))
        }
        None => (fresh_world(dims, crew)?, None),
    };
    let listener = TcpListener::bind(("127.0.0.1", port))
        .with_context(|| format!("could not bind 127.0.0.1:{port}"))?;
    println!("listening on 127.0.0.1:{}", listener.local_addr()?.port());

    let live = Arc::new(AtomicUsize::new(0));
    let (new_tx, new_rx) = mpsc::channel();
    let accept_live = Arc::clone(&live);
    thread::Builder::new()
        .name("accept".to_string())
        .spawn(move || accept_connections(listener, new_tx, accept_live))
        .context("could not spawn accept thread")?;

    let (command_tx, command_rx) = mpsc::channel();
    if let Some(tick) = pause_at {
        // The same scheduled pause a client sends, queued before the first tick is drained.
        command_tx
            .send(protocol::Command::SetSpeed {
                speed: protocol::Speed::Paused,
                at_tick: Some(tick),
            })
            .context("could not queue --pause-at")?;
        println!("pausing at tick {tick} (--pause-at)");
    }
    tick(world, scenario_live, new_rx, live, command_tx, command_rx)
}

fn accept_connections(
    listener: TcpListener,
    new_tx: mpsc::Sender<TcpStream>,
    live: Arc<AtomicUsize>,
) {
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                if live.load(Ordering::Relaxed) >= MAX_CONNECTIONS {
                    eprintln!("connection limit ({MAX_CONNECTIONS}) reached; dropping client");
                    continue;
                }
                live.fetch_add(1, Ordering::Relaxed);
                if new_tx.send(stream).is_err() {
                    live.fetch_sub(1, Ordering::Relaxed);
                    break;
                }
            }
            Err(error) => {
                eprintln!("accept error: {error}");
                thread::sleep(ACCEPT_BACKOFF);
            }
        }
    }
}

fn tick(
    mut world: sim_core::World,
    mut scenario: Option<scenario::Live>,
    new_rx: Receiver<TcpStream>,
    live: Arc<AtomicUsize>,
    command_tx: mpsc::Sender<protocol::Command>,
    command_rx: Receiver<protocol::Command>,
) -> anyhow::Result<()> {
    let mut clients = Vec::new();
    // A scenario holds its start tick until the first client connects (13.1 Task 0 Q2), so a
    // `--perf-log` at the seat covers the whole run however long the launch takes.
    let mut speed = match &scenario {
        Some(live) => {
            // A debug daemon misses fast4x's period, so a seat run stretches while its hash matches.
            if cfg!(debug_assertions) {
                eprintln!("DEBUG BUILD: figures are not a measurement");
            }
            println!(
                "scenario {}: holding tick {} until a client connects",
                live.name(),
                world.tick()
            );
            protocol::Speed::Paused
        }
        None => protocol::Speed::Normal,
    };
    // A `SetSpeed` that named a future tick, held until the world reaches it. See
    // `protocol::Command::SetSpeed::at_tick`: applying one on arrival makes the freeze point
    // latency-bound, which is issue #111.
    let mut scheduled_speed: Option<(u64, protocol::Speed)> = None;
    let mut timer = TickTimer::default();
    loop {
        let started = Instant::now();
        let mut refusals = Vec::new();
        for command in command_rx.try_iter() {
            match command {
                protocol::Command::SetSpeed {
                    speed: next,
                    at_tick: None,
                } => {
                    // An unscheduled command is an explicit "now", so it also cancels anything
                    // still waiting -- otherwise a stale schedule fires later over the top of it.
                    scheduled_speed = None;
                    speed = next;
                }
                protocol::Command::SetSpeed {
                    speed: next,
                    at_tick: Some(target),
                } => {
                    if world.tick() == target && speed == next {
                        // Already there -- typically `--pause-at` froze the world on the very
                        // tick this client asks for. Nothing to apply and nothing to warn about.
                        scheduled_speed = None;
                    } else if world.tick() >= target {
                        // LOUD, because the daemon cannot rewind: the caller asked to freeze a
                        // world that is already gone. Silence here is what made the freeze point
                        // read as an instrument noise floor for three stories.
                        eprintln!(
                            "SetSpeed at_tick {target} arrived at tick {} -- already past, \
                             applying {next:?} now; the freeze point is NOT the one requested",
                            world.tick()
                        );
                        scheduled_speed = None;
                        speed = next;
                    } else {
                        scheduled_speed = Some((target, next));
                    }
                }
                // NOTE: encoding ~524k tiles stalls this iteration by roughly the same
                // amount as a connect snapshot. Save is an explicit operator action, so
                // no worker thread or async write is warranted yet.
                protocol::Command::Save => save_world(&world),
                protocol::Command::Load => {
                    // NOTE: speed belongs to the daemon, not the saved sim. Loading while
                    // paused therefore leaves the loop paused on the restored tick.
                    if let Some(loaded) = load_world() {
                        world = loaded;
                        if let Some(live) = scenario.take() {
                            println!(
                                "scenario {}: abandoned at tick {}: a client loaded a save",
                                live.name(),
                                world.tick()
                            );
                        }
                        let line = Arc::new(format!(
                            "{}\n",
                            serde_json::to_string(&bridge::snapshot(&world, speed))?
                        ));
                        broadcast(&mut clients, &line);
                    }
                }
                protocol::Command::Quit => {
                    eprintln!("shutting down on client quit");
                    return Ok(());
                }
                command @ (protocol::Command::Designate { .. }
                | protocol::Command::CancelDesignation { .. }
                | protocol::Command::PlaceStockpile { .. }
                | protocol::Command::RemoveStockpile { .. }
                | protocol::Command::SetProfession { .. }) => {
                    if let Some(live) = &mut scenario {
                        live.client_command();
                    }
                    refusals.extend(apply_sim_command(&mut world, command));
                }
            }
        }
        if let Some(live) = &mut scenario {
            // Due commands land here, after the clients' and before the step: the same place in
            // the tick as `scenario::bench` applies them, which is what makes the two hashes agree.
            for command in live.due(world.tick()) {
                refusals.extend(apply_sim_command(&mut world, command));
            }
            if live.finish(&world) {
                speed = protocol::Speed::Paused;
                scheduled_speed = None;
            }
        }
        // Fire a scheduled speed change the moment the world stands on its tick, BEFORE the step
        // below, so a scheduled `Paused` stops the world ON that tick rather than one past it.
        if let Some((target, next)) = scheduled_speed
            && world.tick() >= target
        {
            speed = next;
            scheduled_speed = None;
            eprintln!(
                "SetSpeed at_tick {target} applied: speed {next:?} at tick {}",
                world.tick()
            );
        }

        let deadline = Instant::now() + period(speed);

        // Encode the connect snapshot at most once per iteration and share it — every
        // client admitted here connects at the same tick, so one encoding serves them
        // all. Encoding per stream let a burst of connects stall the timestep (measured
        // 1.4s for 8 simultaneous connects, and `deadline` never catches the loss back).
        // NOTE: stays lazy on purpose. Hoisting this unconditionally would serialize the
        // whole world every tick even with nobody connected.
        let mut snapshot_line: Option<Arc<String>> = None;
        for stream in new_rx.try_iter() {
            let line = match &snapshot_line {
                Some(line) => Arc::clone(line),
                None => {
                    let encoded = Arc::new(format!(
                        "{}\n",
                        serde_json::to_string(&bridge::snapshot(&world, speed))?
                    ));
                    snapshot_line = Some(Arc::clone(&encoded));
                    encoded
                }
            };
            if let Some(client) =
                connect_client(stream, line, Arc::clone(&live), command_tx.clone())
            {
                clients.push(client);
                if let Some(run) = scenario.as_mut().and_then(scenario::Live::release) {
                    speed = run;
                }
            }
        }

        // NOTE: commands apply above while paused. The schedule remains entirely
        // world-advancing; Story 3.2's job conversion and reaction delays belong there.
        let mut step = None;
        if speed != protocol::Speed::Paused {
            let at = Instant::now();
            world.step();
            step = Some(at.elapsed());
        }
        let send = Instant::now();
        let delta_line = Arc::new(format!(
            "{}\n",
            serde_json::to_string(&bridge::delta(&mut world, speed, refusals))?
        ));
        broadcast(&mut clients, &delta_line);
        let send = send.elapsed();
        let overran = started.elapsed() > period(speed);

        thread::sleep(deadline.saturating_duration_since(Instant::now()));
        if let Some(line) = timer.record(started, world.tick(), speed, step, send, overran) {
            eprintln!("{line}");
        }
    }
}

/// The sim half of a command: what the live loop does with a client's command and what a scenario
/// does with its own (13.1 AC 2). One function, so a scenario run IS the daemon's code path.
fn apply_sim_command(
    world: &mut sim_core::World,
    command: protocol::Command,
) -> Option<protocol::Refusal> {
    match command {
        protocol::Command::Designate { kind, rect } => world
            .apply_command(sim_core::SimCommand::Designate {
                kind: bridge::designation_kind_in(kind),
                rect: bridge::rect_in(rect),
            })
            .map(bridge::refusal_out),
        protocol::Command::CancelDesignation { rect } => {
            world.apply_command(sim_core::SimCommand::CancelDesignation {
                rect: bridge::rect_in(rect),
            });
            None
        }
        protocol::Command::PlaceStockpile { rects } => {
            let rects: Vec<_> = rects.into_iter().map(bridge::rect_in).collect();
            world.place_stockpile(&rects).map(bridge::refusal_out)
        }
        protocol::Command::RemoveStockpile { rect } => {
            world.apply_command(sim_core::SimCommand::RemoveStockpile {
                rect: bridge::rect_in(rect),
            });
            None
        }
        protocol::Command::SetProfession { dwarf, profession } => world
            .apply_command(sim_core::SimCommand::SetProfession {
                dwarf: sim_core::Id(dwarf),
                profession: bridge::profession_in(profession),
            })
            .map(bridge::refusal_out),
        // The loop handles these before calling here, and a scenario refuses them at load.
        protocol::Command::SetSpeed { .. }
        | protocol::Command::Save
        | protocol::Command::Load
        | protocol::Command::Quit => {
            unreachable!("daemon command {command:?} reached the sim")
        }
    }
}

fn save_world(world: &sim_core::World) {
    let tick = world.tick();
    let result = (|| -> anyhow::Result<()> {
        let encoded = serde_json::to_vec(&world.to_save()).context("could not encode world")?;
        if encoded.len() as u64 > MAX_SAVE_BYTES {
            bail!(
                "encoded save is {} bytes; limit is {MAX_SAVE_BYTES}",
                encoded.len()
            );
        }
        let temporary = format!("{SAVE_PATH}.tmp");
        fs::write(&temporary, encoded)
            .with_context(|| format!("could not write temporary save {temporary}"))?;
        fs::rename(&temporary, SAVE_PATH)
            .with_context(|| format!("could not rename {temporary} to {SAVE_PATH}"))?;
        Ok(())
    })();

    match result {
        Ok(()) => eprintln!("saved tick {tick} to {SAVE_PATH}"),
        Err(error) => eprintln!("could not save {SAVE_PATH}: {error:#}"),
    }
}

fn load_world() -> Option<sim_core::World> {
    load_world_from(SAVE_PATH)
}

fn load_world_from(path: &str) -> Option<sim_core::World> {
    match try_load_world_from(path) {
        Ok(world) => Some(world),
        Err(error) => {
            eprintln!("could not load {path}: {error:#}");
            None
        }
    }
}

/// Every check the live `Load` makes, returning the cause, so a scenario's save fails as loudly.
fn try_load_world_from(path: &str) -> anyhow::Result<sim_core::World> {
    (|| -> anyhow::Result<sim_core::World> {
        let file = fs::File::open(path).with_context(|| format!("could not open {path}"))?;
        let mut encoded = Vec::new();
        file.take(MAX_SAVE_BYTES + 1)
            .read_to_end(&mut encoded)
            .with_context(|| format!("could not read {path}"))?;
        if encoded.len() as u64 > MAX_SAVE_BYTES {
            bail!("save exceeds {MAX_SAVE_BYTES}-byte limit");
        }
        let save: sim_core::SaveState =
            serde_json::from_slice(&encoded).with_context(|| format!("could not decode {path}"))?;
        let tile_count = u64::from(save.dims.x)
            .checked_mul(u64::from(save.dims.y))
            .and_then(|area| area.checked_mul(u64::from(save.dims.z)))
            .context("save dimensions overflow the tile count")?;
        if save.tiles.len() as u64 != tile_count {
            bail!(
                "save has {} tiles but dims {}x{}x{} need {tile_count}",
                save.tiles.len(),
                save.dims.x,
                save.dims.y,
                save.dims.z
            );
        }
        if save.tick > MAX_LOAD_TICK {
            bail!(
                "save tick {} exceeds supported maximum {MAX_LOAD_TICK}",
                save.tick
            );
        }
        if save.goals_completed as usize > sim_core::GOALS.len() {
            bail!(
                "save has {} goals completed; the chain has {}",
                save.goals_completed,
                sim_core::GOALS.len()
            );
        }
        let in_bounds = |pos: sim_core::Pos| {
            pos.x >= 0
                && pos.y >= 0
                && pos.z >= 0
                && (pos.x as u32) < save.dims.x
                && (pos.y as u32) < save.dims.y
                && (pos.z as u32) < save.dims.z
        };
        if save.designations.len() > sim_core::MAX_DESIGNATIONS {
            bail!(
                "save has {} designations; limit is {}",
                save.designations.len(),
                sim_core::MAX_DESIGNATIONS
            );
        }
        for (pos, _) in &save.designations {
            if !in_bounds(*pos) {
                bail!(
                    "save designation position {},{},{} is outside dims {}x{}x{}",
                    pos.x,
                    pos.y,
                    pos.z,
                    save.dims.x,
                    save.dims.y,
                    save.dims.z
                );
            }
        }
        for (pos, _) in &save.plants {
            if !in_bounds(*pos) {
                bail!(
                    "save plant position {},{},{} is outside dims {}x{}x{}",
                    pos.x,
                    pos.y,
                    pos.z,
                    save.dims.x,
                    save.dims.y,
                    save.dims.z
                );
            }
        }
        let mut plant_cells = BTreeSet::new();
        for (pos, _) in &save.plants {
            if !plant_cells.insert(*pos) {
                bail!("save reuses plant cell {},{},{}", pos.x, pos.y, pos.z);
            }
        }
        let designation_kinds: BTreeMap<_, _> = save.designations.iter().copied().collect();
        for (pos, kind) in &designation_kinds {
            if *kind == sim_core::DesignationKind::Forage && !plant_cells.contains(pos) {
                bail!(
                    "save forage mark at {},{},{} has no plant",
                    pos.x,
                    pos.y,
                    pos.z
                );
            }
        }
        // Tile jobs (a forage job among them: it comes from a mark) come from designations and are
        // bounded by the designation budget. Haul jobs
        // name a stone instead, so their bound is the number of stones in the save. Counting
        // first means an absurd haul count is refused as a count rather than as the first
        // missing item it happens to name.
        let tile_jobs = save
            .jobs
            .iter()
            .filter(|job| {
                matches!(
                    job.kind,
                    sim_core::JobKind::Dig
                        | sim_core::JobKind::Channel
                        | sim_core::JobKind::Cut
                        | sim_core::JobKind::Forage
                )
            })
            .count();
        if tile_jobs > sim_core::MAX_DESIGNATIONS {
            bail!(
                "save has {tile_jobs} jobs; limit is {}",
                sim_core::MAX_DESIGNATIONS
            );
        }
        // 13.10: meals name an item or a bush the dwarf holding them eats, bounded by the crew.
        let meal_jobs = save
            .jobs
            .iter()
            .filter(|job| {
                matches!(
                    job.kind,
                    sim_core::JobKind::Eat { .. } | sim_core::JobKind::EatPlant
                )
            })
            .count();
        let haul_jobs = save.jobs.len() - tile_jobs - meal_jobs;
        // MESSAGE QUALITY ONLY, not the real bound — raised at 3.3's review. Unique-by-item plus
        // item-exists below already imply this by pigeonhole, so this check can never reject a save
        // those two would accept; it only decides WHICH complaint the log carries. Do not read its
        // test as proving an outcome bound. The real bound on haul jobs is the save's item count,
        // which nothing caps but MAX_SAVE_BYTES (recorded in deferred-work.md).
        if haul_jobs > save.items.len() {
            bail!(
                "save has {haul_jobs} haul jobs; limit is {} item(s)",
                save.items.len()
            );
        }
        let item_ids: BTreeSet<_> = save.items.iter().map(|(id, ..)| *id).collect();
        let berries_ids: BTreeSet<_> = save
            .items
            .iter()
            .filter(|(_, _, kind, _)| *kind == sim_core::ItemKind::Berries)
            .map(|(id, ..)| *id)
            .collect();
        // 13.10: the STORED items by 3.3's rule (`split_stored`): uncarried, on a stockpile cell,
        // the lowest id on its cell. A meal of an item eats a stored berries item, or (seat
        // amendment) a miserable dwarf's eats an uncarried one that no haul job names.
        let desperate_meals: BTreeSet<u32> = save
            .dwarves
            .iter()
            .filter(|d| d.hunger >= sim_core::MISERABLE_AT)
            .filter_map(|d| d.current_job)
            .collect();
        let carried: BTreeSet<u32> = save.dwarves.iter().filter_map(|d| d.carrying).collect();
        let zone_cells: BTreeSet<_> = save.zones.iter().copied().collect();
        let mut by_id: Vec<_> = save.items.iter().collect();
        by_id.sort_by_key(|(id, ..)| *id);
        let mut stored_cells = BTreeSet::new();
        let stored_items: BTreeSet<u32> = by_id
            .into_iter()
            .filter(|(id, pos, ..)| {
                !carried.contains(id) && zone_cells.contains(pos) && stored_cells.insert(*pos)
            })
            .map(|(id, ..)| *id)
            .collect();
        let ripe_plants: BTreeSet<_> = save
            .plants
            .iter()
            .filter(|(_, ripe_at)| save.tick >= *ripe_at)
            .map(|(pos, _)| *pos)
            .collect();
        let mut seen_eat_items = BTreeSet::new();
        let mut seen_job_ids = BTreeSet::new();
        let mut seen_job_targets = BTreeSet::new();
        let mut seen_haul_items = BTreeSet::new();
        let mut haul_job_for_item = BTreeMap::new();
        for job in &save.jobs {
            if !in_bounds(job.target) {
                bail!(
                    "save job target {},{},{} is outside dims {}x{}x{}",
                    job.target.x,
                    job.target.y,
                    job.target.z,
                    save.dims.x,
                    save.dims.y,
                    save.dims.z
                );
            }
            if !seen_job_ids.insert(job.id) {
                bail!("save reuses job id {}", job.id.0);
            }
            // 13.10 review: with hunger off nothing tends a meal, so one would be eaten silently.
            if !save.hunger
                && matches!(
                    job.kind,
                    sim_core::JobKind::Eat { .. } | sim_core::JobKind::EatPlant
                )
            {
                bail!("save meal job {} on a world with hunger off", job.id.0);
            }
            match job.kind {
                sim_core::JobKind::Dig | sim_core::JobKind::Channel | sim_core::JobKind::Cut => {
                    if !seen_job_targets.insert(job.target) {
                        bail!(
                            "save reuses job target {},{},{}",
                            job.target.x,
                            job.target.y,
                            job.target.z
                        );
                    }
                }
                // Shares `seen_job_targets` with the tile jobs: the sim keeps one target per job. A
                // forage job stands on a bush and its forage mark, or on a channel mark that took
                // the cell after the job stood (`remove_forage_mark` leaves the channel).
                sim_core::JobKind::Forage => {
                    if !seen_job_targets.insert(job.target) {
                        bail!(
                            "save reuses job target {},{},{}",
                            job.target.x,
                            job.target.y,
                            job.target.z
                        );
                    }
                    if !plant_cells.contains(&job.target) {
                        bail!(
                            "save forage job {} has no plant at {},{},{}",
                            job.id.0,
                            job.target.x,
                            job.target.y,
                            job.target.z
                        );
                    }
                    if !matches!(
                        designation_kinds.get(&job.target),
                        Some(
                            sim_core::DesignationKind::Forage | sim_core::DesignationKind::Channel
                        )
                    ) {
                        bail!(
                            "save forage job {} has no forage or channel mark at {},{},{}",
                            job.id.0,
                            job.target.x,
                            job.target.y,
                            job.target.z
                        );
                    }
                }
                sim_core::JobKind::Haul { item } => {
                    if !item_ids.contains(&item) {
                        bail!("save haul job {} names missing item {item}", job.id.0);
                    }
                    if !seen_haul_items.insert(item) {
                        bail!("save reuses haul item {item}");
                    }
                    haul_job_for_item.insert(item, job.id.0);
                }
                // 13.10: a meal of one berry from a stored berries item, one meal per item.
                sim_core::JobKind::Eat { item } => {
                    let loose_meal =
                        desperate_meals.contains(&job.id.0) && !carried.contains(&item);
                    if !(berries_ids.contains(&item)
                        && (stored_items.contains(&item) || loose_meal))
                    {
                        bail!(
                            "save eat job {} names item {item}, not a stored berries item",
                            job.id.0
                        );
                    }
                    if !seen_eat_items.insert(item) {
                        bail!("save has two eat jobs on item {item}");
                    }
                }
                // 13.10: a meal at a ripe bush. Shares `seen_job_targets`, so a bush with a forage
                // job or a second meal is refused as a reused target.
                sim_core::JobKind::EatPlant => {
                    if !seen_job_targets.insert(job.target) {
                        bail!(
                            "save reuses job target {},{},{}",
                            job.target.x,
                            job.target.y,
                            job.target.z
                        );
                    }
                    if !ripe_plants.contains(&job.target) {
                        bail!(
                            "save eat-plant job {} has no ripe plant at {},{},{}",
                            job.id.0,
                            job.target.x,
                            job.target.y,
                            job.target.z
                        );
                    }
                }
            }
        }
        // 13.10 seat amendment: an eaten item is not hauled (the sim spends or never makes the job),
        // so a meal's last berry never leaves a haul job naming a missing item.
        if let Some(item) = seen_eat_items.intersection(&seen_haul_items).next() {
            bail!("save item {item} has both an eat job and a haul job");
        }
        if save.next_job_id == u32::MAX {
            bail!("save next_job_id {} is exhausted", save.next_job_id);
        }
        if let Some(id) = seen_job_ids.last()
            && id.0 >= save.next_job_id
        {
            bail!(
                "save next_job_id {} does not exceed job id {}",
                save.next_job_id,
                id.0
            );
        }
        for (id, pos, kind, count) in &save.items {
            // 13.9 Amendment 1 (Q11): every item has a count, 1 unless it is a berries load.
            if *count == 0 {
                bail!("save item {id} has a count of 0");
            }
            if *kind != sim_core::ItemKind::Berries && *count != 1 {
                bail!("save item {id} is not berries but has a count of {count}");
            }
            if *count > sim_core::FORAGE_TRIP_BUSHES {
                bail!(
                    "save item {id} has a count of {count}; a trip carries at most {}",
                    sim_core::FORAGE_TRIP_BUSHES
                );
            }
            if !in_bounds(*pos) {
                bail!(
                    "save item {id} position {},{},{} is outside dims {}x{}x{}",
                    pos.x,
                    pos.y,
                    pos.z,
                    save.dims.x,
                    save.dims.y,
                    save.dims.z
                );
            }
        }
        for pos in &save.zones {
            if !in_bounds(*pos) {
                bail!(
                    "save zone position {},{},{} is outside dims {}x{}x{}",
                    pos.x,
                    pos.y,
                    pos.z,
                    save.dims.x,
                    save.dims.y,
                    save.dims.z
                );
            }
        }
        if !in_bounds(save.camp_origin) {
            bail!(
                "save camp origin {},{},{} is outside dims {}x{}x{}",
                save.camp_origin.x,
                save.camp_origin.y,
                save.camp_origin.z,
                save.dims.x,
                save.dims.y,
                save.dims.z
            );
        }
        let mut seen_ids = BTreeSet::new();
        let mut claimed_job_ids = BTreeSet::new();
        let mut carried_items = BTreeSet::new();
        let mut seen_names = BTreeSet::new();
        // NOTE: colours may repeat (13.6, #226), and so may a base name past 16 dwarves; the FULL
        // name (name + epithet) must be unique (13.8).
        for dwarf in &save.dwarves {
            if !seen_ids.insert(dwarf.id) {
                bail!("save reuses dwarf id {}", dwarf.id);
            }
            if !save.hunger && dwarf.hunger > 0 {
                bail!(
                    "save dwarf {} has hunger {} on a world with hunger off",
                    dwarf.id,
                    dwarf.hunger
                );
            }
            if !seen_names.insert((dwarf.identity.name, dwarf.identity.epithet)) {
                bail!(
                    "save reuses dwarf name {:?} {:?}",
                    dwarf.identity.name,
                    dwarf.identity.epithet
                );
            }
            if let Some(job_id) = dwarf.current_job {
                let job_id = sim_core::JobId(job_id);
                if !seen_job_ids.contains(&job_id) {
                    bail!("save dwarf {} claims missing job {}", dwarf.id, job_id.0);
                }
                if !claimed_job_ids.insert(job_id) {
                    bail!("save job {} has multiple claimants", job_id.0);
                }
                // NOTE: bounded by the LONGEST run (a dig), not by this dwarf's job kind. A hauler
                // loaded with progress past his 5 ticks just finishes on the next tick.
                if dwarf.work_progress > sim_core::DIG_WORK_TICKS {
                    bail!(
                        "save dwarf {} work progress {} exceeds {}",
                        dwarf.id,
                        dwarf.work_progress,
                        sim_core::DIG_WORK_TICKS
                    );
                }
            }
            let digs_or_channels = dwarf.profession == sim_core::Profession::Miner
                && save.jobs.iter().any(|job| {
                    dwarf.current_job == Some(job.id.0)
                        && matches!(
                            job.kind,
                            sim_core::JobKind::Dig | sim_core::JobKind::Channel
                        )
                });
            if let Some(clear) = dwarf.clearing
                && !digs_or_channels
            {
                bail!(
                    "save dwarf {} clears item {} without holding a miner's dig or channel job",
                    dwarf.id,
                    clear.item
                );
            }
            if let Some(item) = dwarf.carrying {
                if !item_ids.contains(&item) {
                    bail!("save dwarf {} carries missing item {item}", dwarf.id);
                }
                if !carried_items.insert(item) {
                    bail!("save item {item} has multiple carriers");
                }
                // A miner may carry a stone aside while retaining his dig or channel job.
                // NOTE: the carried stone's saved POSITION is deliberately not checked against
                // its carrier's — `carry_items` re-establishes that on the next tick, so
                // rejecting the file would refuse it over something self-healing.
                let miner_clearing =
                    digs_or_channels && dwarf.clearing.is_some_and(|clear| clear.item == item);
                let holds_haul = matches!(
                    haul_job_for_item.get(&item),
                    Some(job_id) if dwarf.current_job == Some(*job_id)
                );
                // 13.9 #244: a hauler mid-trip carries his berries load while holding the next
                // bush's Forage job. The load has no haul job until the trip ends.
                let forage_trip = berries_ids.contains(&item)
                    && !haul_job_for_item.contains_key(&item)
                    && save.jobs.iter().any(|job| {
                        dwarf.current_job == Some(job.id.0) && job.kind == sim_core::JobKind::Forage
                    });
                if !holds_haul && !miner_clearing && !forage_trip {
                    bail!(
                        "save dwarf {} carries item {item} without holding its haul job",
                        dwarf.id
                    );
                }
                // One holder per item (D6): the lift releases any hauler holding its haul job.
                if miner_clearing
                    && haul_job_for_item.get(&item).is_some_and(|job_id| {
                        save.dwarves
                            .iter()
                            .any(|other| other.current_job == Some(*job_id))
                    })
                {
                    bail!(
                        "save item {item} is carried aside by dwarf {} while another holds its haul job",
                        dwarf.id
                    );
                }
            }
            if !in_bounds(dwarf.pos) {
                bail!(
                    "save dwarf {} position {},{},{} is outside dims {}x{}x{}",
                    dwarf.id,
                    dwarf.pos.x,
                    dwarf.pos.y,
                    dwarf.pos.z,
                    save.dims.x,
                    save.dims.y,
                    save.dims.z
                );
            }
            if !in_bounds(dwarf.home) {
                bail!(
                    "save dwarf {} home {},{},{} is outside dims {}x{}x{}",
                    dwarf.id,
                    dwarf.home.x,
                    dwarf.home.y,
                    dwarf.home.z,
                    save.dims.x,
                    save.dims.y,
                    save.dims.z
                );
            }
            if let Some(tile) = dwarf.path.iter().find(|tile| !in_bounds(**tile)) {
                bail!(
                    "save dwarf {} path tile {},{},{} is outside dims {}x{}x{}",
                    dwarf.id,
                    tile.x,
                    tile.y,
                    tile.z,
                    save.dims.x,
                    save.dims.y,
                    save.dims.z
                );
            }
            if let Some(to) = dwarf.arriving.map(|arriving| arriving.to)
                && !in_bounds(to)
            {
                bail!(
                    "save dwarf {} arrival target {},{},{} is outside dims {}x{}x{}",
                    dwarf.id,
                    to.x,
                    to.y,
                    to.z,
                    save.dims.x,
                    save.dims.y,
                    save.dims.z
                );
            }
            if let Some(waited) = dwarf.arriving.map(|arriving| arriving.waited)
                && waited >= sim_core::ARRIVAL_PATIENCE_TICKS
            {
                bail!(
                    "save dwarf {} arrival waited {} ticks, not below the patience {}",
                    dwarf.id,
                    waited,
                    sim_core::ARRIVAL_PATIENCE_TICKS
                );
            }
            // 13.11: a walk to the fire names a campfire and has waited less than the patience, and
            // a job holder's idle activity is a wander spell (any job ends the activity).
            match dwarf.idle {
                sim_core::Idle::ToFire { fire, .. }
                    if !save.emitters.iter().any(|(_, pos, light)| {
                        *pos == fire && *light == sim_core::LightKind::Campfire
                    }) =>
                {
                    bail!(
                        "save dwarf {} walks to a fire at {},{},{} where no campfire stands",
                        dwarf.id,
                        fire.x,
                        fire.y,
                        fire.z
                    );
                }
                sim_core::Idle::ToFire { waited, .. }
                    if waited >= sim_core::ARRIVAL_PATIENCE_TICKS =>
                {
                    bail!(
                        "save dwarf {} waited {} ticks on his walk to the fire, not below the \
                         patience {}",
                        dwarf.id,
                        waited,
                        sim_core::ARRIVAL_PATIENCE_TICKS
                    );
                }
                sim_core::Idle::ToHome { waited } if waited >= sim_core::ARRIVAL_PATIENCE_TICKS => {
                    bail!(
                        "save dwarf {} waited {} ticks on his walk home, not below the patience {}",
                        dwarf.id,
                        waited,
                        sim_core::ARRIVAL_PATIENCE_TICKS
                    );
                }
                sim_core::Idle::Wander { .. } => {}
                _ if dwarf.current_job.is_some() => {
                    bail!(
                        "save dwarf {} holds job {} while idle ({:?})",
                        dwarf.id,
                        dwarf.current_job.unwrap_or_default(),
                        dwarf.idle
                    );
                }
                _ => {}
            }
        }
        // 13.10: a meal is personal, handed to its eater, so one nobody holds is refused.
        for job in &save.jobs {
            if matches!(
                job.kind,
                sim_core::JobKind::Eat { .. } | sim_core::JobKind::EatPlant
            ) && !claimed_job_ids.contains(&job.id)
            {
                bail!("save meal job {} is held by no dwarf", job.id.0);
            }
        }
        for (id, ..) in &save.items {
            if !seen_ids.insert(*id) {
                bail!("save reuses entity id {id}");
            }
        }
        for (id, pos, light) in &save.emitters {
            if *light == sim_core::LightKind::Lantern {
                bail!("save emitter {id} uses unsupported lantern kind");
            }
            if !in_bounds(*pos) {
                bail!(
                    "save emitter {id} position {},{},{} is outside dims {}x{}x{}",
                    pos.x,
                    pos.y,
                    pos.z,
                    save.dims.x,
                    save.dims.y,
                    save.dims.z
                );
            }
            if !seen_ids.insert(*id) {
                bail!("save reuses entity id {id}");
            }
        }
        if save.next_id == u32::MAX {
            bail!("save next_id {} is exhausted", save.next_id);
        }
        if let Some(id) = seen_ids.last()
            && *id >= save.next_id
        {
            bail!(
                "save next_id {} does not exceed entity id {id}",
                save.next_id
            );
        }
        for job in &save.jobs {
            let (expected_designation, kind_name) = match job.kind {
                sim_core::JobKind::Dig => (sim_core::DesignationKind::Dig, "dig"),
                sim_core::JobKind::Channel => (sim_core::DesignationKind::Channel, "channel"),
                sim_core::JobKind::Cut => (sim_core::DesignationKind::Cut, "cut"),
                // A haul job names a stone, not a tile: it has no designation and never had
                // one. Its own rules live with the haul validation below.
                sim_core::JobKind::Haul { .. } => continue,
                // A forage job names a plant, not a designation: validated with the jobs above.
                sim_core::JobKind::Forage => continue,
                // 13.10: a meal is never designated: validated with the jobs above.
                sim_core::JobKind::Eat { .. } | sim_core::JobKind::EatPlant => continue,
            };
            if designation_kinds.get(&job.target) != Some(&expected_designation) {
                bail!(
                    "save job {} has no matching {kind_name} designation at {},{},{}",
                    job.id.0,
                    job.target.x,
                    job.target.y,
                    job.target.z
                );
            }
        }
        Ok(sim_core::World::from_save(save))
    })()
}

/// 13.8b AC 18: what each 1,000 stepped ticks cost, so a daemon that falls behind real time shows
/// whether the time went to `world.step()`, to the delta's encoding and broadcast (`send`), or to
/// the machine (`wall_s` far above the ticks' periods with both small). `wall_s` spans whole
/// iterations, sleeps included; `over` counts iterations whose work outran their period. A pause, a
/// speed change or a jump in the tick (a client's Load) cuts the window: the part so far is logged
/// with `cut=pause|speed|load`, its `wall_s` ending where the cutting iteration began, and a new
/// window starts. A window with no stepped tick logs nothing.
// NOTE: a Load of a save of the tick the world is on (Save then Load in one batch) is not a jump,
// so it is not seen. A Load that is seen starts the new window at its iteration's start, taken
// before the commands are read, so the new window keeps the load's stall, which the daemon spent.
#[derive(Default)]
struct TickTimer {
    /// The first counted iteration's start, the tick it stepped from, and the speed it ran at.
    start: Option<(Instant, u64, protocol::Speed)>,
    ticks: u32,
    /// (sum, max) of each part.
    step: (Duration, Duration),
    send: (Duration, Duration),
    over: u32,
}

const TIMER_WINDOW: u32 = 1000;

impl TickTimer {
    /// One iteration, recorded after its sleep; `step` is `None` when paused. Returns the line
    /// every `TIMER_WINDOW` stepped ticks, or the part-window this iteration cuts.
    fn record(
        &mut self,
        started: Instant,
        tick: u64,
        speed: protocol::Speed,
        step: Option<Duration>,
        send: Duration,
        overran: bool,
    ) -> Option<String> {
        // A pause would put its seconds in `wall_s`, a speed change would mix two periods there,
        // and a Load (the tick does not follow the window's last) would make `ticks=` jump.
        let cut = self.start.and_then(|(_, from, window_speed)| match step {
            None => Some("pause"),
            Some(_) if speed != window_speed => Some("speed"),
            Some(_) if tick != from + u64::from(self.ticks) + 1 => Some("load"),
            Some(_) => None,
        });
        let cut = cut.map(|cut| {
            let line = self.line(started, Some(cut));
            *self = Self::default();
            line
        });
        let Some(step) = step else {
            return cut;
        };
        self.start.get_or_insert((started, tick - 1, speed));
        self.ticks += 1;
        self.step = (self.step.0 + step, self.step.1.max(step));
        self.send = (self.send.0 + send, self.send.1.max(send));
        self.over += u32::from(overran);
        if self.ticks < TIMER_WINDOW {
            return cut;
        }
        let line = self.line(Instant::now(), None);
        *self = Self::default();
        Some(line)
    }

    /// The window's line, its `wall_s` ending at `end`.
    fn line(&self, end: Instant, cut: Option<&str>) -> String {
        let (start, from, _) = self
            .start
            .expect("a line is only written for an open window");
        let ms = |time: Duration| time.as_secs_f64() * 1000.0;
        let n = f64::from(self.ticks);
        format!(
            "tick-timer ticks={from}-{} wall_s={:.3} step_ms_mean={:.4} step_ms_max={:.4} \
             send_ms_mean={:.4} send_ms_max={:.4} over={}{}",
            from + u64::from(self.ticks),
            end.saturating_duration_since(start).as_secs_f64(),
            ms(self.step.0) / n,
            ms(self.step.1),
            ms(self.send.0) / n,
            ms(self.send.1),
            self.over,
            cut.map(|cut| format!(" cut={cut}")).unwrap_or_default()
        )
    }
}

fn period(speed: protocol::Speed) -> Duration {
    match speed {
        protocol::Speed::Paused | protocol::Speed::Normal => TICK_PERIOD,
        protocol::Speed::Fast => FAST_TICK_PERIOD,
        protocol::Speed::Fast2x => FAST2X_TICK_PERIOD,
        protocol::Speed::Fast4x => FAST4X_TICK_PERIOD,
    }
}

fn broadcast(clients: &mut Vec<Client>, line: &Arc<String>) {
    clients.retain(|client| match client.tx.try_send(Arc::clone(line)) {
        Ok(()) => true,
        Err(TrySendError::Full(_)) => {
            eprintln!("client delta queue full; disconnecting client");
            // AC9 says disconnected AND removed. Removing it from the registry is the
            // cheap half; without this shutdown the socket lingers ESTAB until
            // `write_all` times out, so force it now.
            let _ = client.stream.shutdown(Shutdown::Both);
            false
        }
        // Its write thread has already ended, so the socket is closed with it.
        Err(TrySendError::Disconnected(_)) => false,
    });
}

fn connect_client(
    stream: TcpStream,
    snapshot_line: Arc<String>,
    live: Arc<AtomicUsize>,
    command_tx: mpsc::Sender<protocol::Command>,
) -> Option<Client> {
    // Built first so every early return below still releases the connection slot that
    // `accept_connections` reserved.
    let guard = ConnectionGuard(live);
    // #200: one small line per tick; with Nagle on, fast2x lines arrived in ~45 ms clumps.
    if let Err(error) = stream.set_nodelay(true) {
        eprintln!("could not set TCP_NODELAY: {error}");
        return None;
    }
    let evict_handle = match stream.try_clone() {
        Ok(handle) => handle,
        Err(error) => {
            eprintln!("could not clone client socket for eviction: {error}");
            return None;
        }
    };
    let (tx, rx) = mpsc::sync_channel(CLIENT_QUEUE);
    tx.try_send(snapshot_line)
        .expect("a new client queue must have room for its snapshot");
    if let Err(error) = thread::Builder::new()
        .name("client-write".to_string())
        .spawn(move || serve(stream, rx, guard, command_tx))
    {
        eprintln!("could not spawn connection thread: {error}");
        return None;
    }
    Some(Client {
        tx,
        stream: evict_handle,
    })
}

fn serve(
    mut stream: TcpStream,
    lines: Receiver<Arc<String>>,
    _guard: ConnectionGuard,
    command_tx: mpsc::Sender<protocol::Command>,
) {
    if let Err(error) = stream.set_write_timeout(Some(WRITE_TIMEOUT)) {
        eprintln!("could not set write timeout: {error}");
        return;
    }

    let read_stream = match stream.try_clone() {
        Ok(read_stream) => read_stream,
        Err(error) => {
            eprintln!("could not clone client socket for reads: {error}");
            return;
        }
    };
    if let Err(error) = thread::Builder::new()
        .name("client-read".to_string())
        .spawn(move || read_inbound(read_stream, command_tx))
    {
        eprintln!("could not spawn client reader thread: {error}");
        return;
    }

    for line in lines {
        if let Err(error) = stream.write_all(line.as_bytes()) {
            eprintln!("client write error: {error}");
            break;
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

fn read_inbound(stream: TcpStream, command_tx: mpsc::Sender<protocol::Command>) {
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut reader)
            .take(MAX_LINE_BYTES)
            .read_until(b'\n', &mut line)
        {
            Ok(0) => break,
            Ok(_) => {
                if !line.ends_with(b"\n") {
                    if line.len() as u64 >= MAX_LINE_BYTES {
                        eprintln!(
                            "client line exceeded {MAX_LINE_BYTES} bytes; closing connection"
                        );
                        let _ = reader.get_ref().shutdown(Shutdown::Both);
                    }
                    break;
                }
                // NOTE: lossy, not a UTF-8 error — a single stray byte must not cost the
                // client its connection, since Story 2.1 streams deltas down it.
                let text = String::from_utf8_lossy(&line);
                let text = text.trim_end();
                match serde_json::from_str::<protocol::Command>(text) {
                    Ok(command) => {
                        if let Some(rects) = command_rects(&command)
                            && (rects.is_empty() || !rects.iter().all(rect_is_valid))
                        {
                            eprintln!("invalid client rect: {}", excerpt(text));
                            continue;
                        }
                        if command_tx.send(command).is_err() {
                            break;
                        }
                    }
                    Err(_) => {
                        eprintln!("unrecognized client message: {}", excerpt(text));
                    }
                }
            }
            Err(error) => {
                eprintln!("client read error: {error}");
                let _ = reader.get_ref().shutdown(Shutdown::Both);
                break;
            }
        }
    }
}

fn command_rects(command: &protocol::Command) -> Option<&[protocol::Rect]> {
    match command {
        protocol::Command::Designate { rect, .. }
        | protocol::Command::CancelDesignation { rect }
        | protocol::Command::RemoveStockpile { rect } => Some(std::slice::from_ref(rect)),
        protocol::Command::PlaceStockpile { rects } => Some(rects),
        protocol::Command::SetSpeed { .. }
        | protocol::Command::SetProfession { .. }
        | protocol::Command::Save
        | protocol::Command::Load
        | protocol::Command::Quit => None,
    }
}

fn rect_is_valid(rect: &protocol::Rect) -> bool {
    rect.min[2] == rect.max[2] && (0..3).all(|axis| rect.min[axis] <= rect.max[axis])
}

/// Client bytes are echoed to the log; without a cap the daemon amplifies whatever
/// a client sends into stderr roughly 1:1.
fn excerpt(line: &str) -> String {
    match line.char_indices().nth(LOG_EXCERPT_CHARS) {
        Some((cut, _)) => format!("{}… ({} bytes total)", &line[..cut], line.len()),
        None => line.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    /// The value of each `key=value` field of a tick-timer line, in order.
    fn timer_fields(line: &str) -> Vec<(String, String)> {
        line.strip_prefix("tick-timer ")
            .expect("a tick-timer line")
            .split(' ')
            .map(|field| {
                let (key, value) = field.split_once('=').expect("key=value");
                (key.to_owned(), value.to_owned())
            })
            .collect()
    }

    fn timer_line_without_wall(line: &str) -> Vec<(String, String)> {
        let mut fields = timer_fields(line);
        fields.retain(|(key, _)| key != "wall_s");
        fields
    }

    fn expected(fields: [(&str, &str); 6]) -> Vec<(String, String)> {
        fields
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// 13.8b review P2: `over`, `send`, `from` and the per-window max reset, from known inputs.
    #[test]
    fn the_tick_timer_reports_what_it_was_fed_and_starts_each_window_afresh() {
        let mut timer = super::TickTimer::default();
        let now = Instant::now();
        let ms = |n: u64| Duration::from_millis(n);
        let mut lines = Vec::new();
        for tick in 501..=2500u64 {
            let (step, send, overran) = if tick <= 1500 {
                // One slow step, one slow send, an overrun on every hundredth tick.
                let step = if tick == 700 { ms(12) } else { ms(2) };
                let send = if tick == 800 { ms(5) } else { ms(1) };
                (step, send, tick % 100 == 0)
            } else {
                (ms(1), ms(1), false)
            };
            lines.extend(timer.record(now, tick, FAST, Some(step), send, overran));
        }
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(
            timer_line_without_wall(&lines[0]),
            expected([
                ("ticks", "500-1500"),
                ("step_ms_mean", "2.0100"),
                ("step_ms_max", "12.0000"),
                ("send_ms_mean", "1.0040"),
                ("send_ms_max", "5.0000"),
                ("over", "10"),
            ])
        );
        // The second window's maxes are its own: the first window's 12 ms and 5 ms are gone.
        assert_eq!(
            timer_line_without_wall(&lines[1]),
            expected([
                ("ticks", "1500-2500"),
                ("step_ms_mean", "1.0000"),
                ("step_ms_max", "1.0000"),
                ("send_ms_mean", "1.0000"),
                ("send_ms_max", "1.0000"),
                ("over", "0"),
            ])
        );
    }

    /// The value of a tick-timer line's `key`, if the line has one.
    fn timer_field(line: &str, key: &str) -> Option<String> {
        timer_fields(line)
            .into_iter()
            .find(|(field, _)| field == key)
            .map(|(_, value)| value)
    }

    const FAST: protocol::Speed = protocol::Speed::Fast4x;

    /// 13.8b review P1 and run 2's D1 (b): a client's Load moves the tick (forward or back). The
    /// part-window it cuts is logged with `cut=load`, its `wall_s` ending where the Load's
    /// iteration began, and the window after it spans 1,000 consecutive ticks.
    #[test]
    fn a_load_inside_a_tick_timer_window_starts_a_new_one() {
        for loaded in [9001u64, 101] {
            let mut timer = super::TickTimer::default();
            let before = Instant::now()
                .checked_sub(Duration::from_secs(2))
                .expect("the clock has run two seconds");
            let after = before + Duration::from_secs(1);
            let step = Some(Duration::from_millis(1));
            let mut lines = Vec::new();
            for tick in 1..=400 {
                lines.extend(timer.record(before, tick, FAST, step, Duration::ZERO, false));
            }
            for tick in loaded..loaded + 1000 {
                lines.extend(timer.record(after, tick, FAST, step, Duration::ZERO, false));
            }
            assert_eq!(lines.len(), 2, "a load to tick {loaded}: {lines:?}");
            assert_eq!(
                timer_field(&lines[0], "cut").as_deref(),
                Some("load"),
                "{lines:?}"
            );
            assert_eq!(timer_field(&lines[0], "ticks").as_deref(), Some("0-400"));
            assert_eq!(timer_field(&lines[0], "wall_s").as_deref(), Some("1.000"));
            assert_eq!(timer_field(&lines[1], "cut"), None, "{lines:?}");
            assert_eq!(
                timer_field(&lines[1], "ticks"),
                Some(format!("{}-{}", loaded - 1, loaded + 999)),
                "a load to tick {loaded}"
            );
        }
    }

    /// 13.8b review P1 and run 2's D1 (b): a paused iteration cuts the window. The part so far is
    /// logged with `cut=pause`, its `wall_s` ending where the pause began, and the next window
    /// starts afresh, so no line carries paused seconds (an 8 s pause once read `wall_s=13.278`).
    /// A paused iteration with no window open writes nothing.
    #[test]
    fn a_pause_inside_a_tick_timer_window_starts_a_new_one() {
        let mut timer = super::TickTimer::default();
        let step = Some(Duration::from_millis(1));
        let paused = protocol::Speed::Paused;
        // Paused at the start, 400 ticks stepped from three seconds ago, paused for two seconds
        // from one second after that, then 1,000 ticks now.
        let before = Instant::now()
            .checked_sub(Duration::from_secs(3))
            .expect("the clock has run three seconds");
        let mut lines = Vec::new();
        lines.extend(timer.record(before, 0, paused, None, Duration::ZERO, false));
        for tick in 1..=400 {
            lines.extend(timer.record(before, tick, FAST, step, Duration::ZERO, false));
        }
        for second in [1, 2] {
            let at = before + Duration::from_secs(second);
            lines.extend(timer.record(at, 400, paused, None, Duration::ZERO, false));
        }
        let now = Instant::now();
        for tick in 401..=1400 {
            lines.extend(timer.record(now, tick, FAST, step, Duration::ZERO, false));
        }
        let full = lines
            .iter()
            .find(|line| timer_field(line, "cut").is_none())
            .expect("a full window");
        let wall_s: f64 = timer_field(full, "wall_s")
            .unwrap()
            .parse()
            .expect("a number");
        assert!(
            wall_s < 1.0,
            "the paused seconds stayed in the window: {lines:?}"
        );
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(timer_field(full, "ticks").as_deref(), Some("400-1400"));
        assert_eq!(
            timer_field(&lines[0], "cut").as_deref(),
            Some("pause"),
            "{lines:?}"
        );
        assert_eq!(timer_field(&lines[0], "ticks").as_deref(), Some("0-400"));
        assert_eq!(timer_field(&lines[0], "wall_s").as_deref(), Some("1.000"));
        assert_eq!(
            timer_field(&lines[0], "step_ms_mean").as_deref(),
            Some("1.0000")
        );
    }

    /// 13.8b review run 2: a speed change cuts the window, so `wall_s` never mixes two periods
    /// (measured before: 3 s at Normal inside a Fast4x window read `wall_s=8.009`).
    #[test]
    fn a_speed_change_inside_a_tick_timer_window_starts_a_new_one() {
        let mut timer = super::TickTimer::default();
        let step = Some(Duration::from_millis(1));
        let normal = protocol::Speed::Normal;
        let before = Instant::now()
            .checked_sub(Duration::from_secs(3))
            .expect("the clock has run three seconds");
        let mut lines = Vec::new();
        for tick in 1..=400 {
            lines.extend(timer.record(before, tick, FAST, step, Duration::ZERO, false));
        }
        let at = before + Duration::from_secs(1);
        for tick in 401..=1400 {
            lines.extend(timer.record(at, tick, normal, step, Duration::ZERO, false));
        }
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(
            timer_field(&lines[0], "cut").as_deref(),
            Some("speed"),
            "{lines:?}"
        );
        assert_eq!(timer_field(&lines[0], "ticks").as_deref(), Some("0-400"));
        assert_eq!(timer_field(&lines[0], "wall_s").as_deref(), Some("1.000"));
        assert_eq!(timer_field(&lines[1], "cut"), None, "{lines:?}");
        assert_eq!(timer_field(&lines[1], "ticks").as_deref(), Some("400-1400"));
    }

    #[test]
    fn pause_at_is_parsed_beside_the_port_and_rejects_garbage() {
        let parse = |args: &[&str]| {
            super::parse_args(args.iter().map(std::ffi::OsString::from))
                .map(|args| (args.port, args.pause_at))
        };
        assert_eq!(parse(&[]).unwrap(), (protocol::DEFAULT_PORT, None));
        assert_eq!(parse(&["7451"]).unwrap(), (7451, None));
        assert_eq!(
            parse(&["7451", "--pause-at", "120"]).unwrap(),
            (7451, Some(120))
        );
        assert_eq!(
            parse(&["--pause-at", "120"]).unwrap(),
            (protocol::DEFAULT_PORT, Some(120))
        );
        assert!(
            parse(&["--pause-at"]).is_err(),
            "a missing tick must not be silently dropped"
        );
        assert!(parse(&["--pause-at", "soon"]).is_err());
        assert!(parse(&["nope"]).is_err());
    }

    #[test]
    fn bench_takes_a_file_and_runs_and_refuses_the_daemon_flags() {
        let parse = |args: &[&str]| super::parse_args(args.iter().map(std::ffi::OsString::from));
        let bench = parse(&["--bench", "plan.json"]).unwrap();
        assert_eq!(bench.bench, Some(PathBuf::from("plan.json")));
        assert_eq!(bench.runs, scenario::DEFAULT_RUNS);
        assert_eq!(
            parse(&["--bench", "plan.json", "--runs", "3"])
                .unwrap()
                .runs,
            3
        );
        let live = parse(&["7451", "--scenario", "plan.json"]).unwrap();
        assert_eq!(
            (live.port, live.scenario),
            (7451, Some(PathBuf::from("plan.json")))
        );
        assert!(parse(&["--bench"]).is_err(), "a missing file");
        assert!(parse(&["--bench", "plan.json", "--runs", "0"]).is_err());
        assert!(parse(&["--bench", "plan.json", "7451"]).is_err());
        assert!(parse(&["--bench", "plan.json", "--pause-at", "120"]).is_err());
        assert!(parse(&["--bench", "a.json", "--scenario", "b.json"]).is_err());
        assert!(
            parse(&["7451", "--scenario", "plan.json", "--pause-at", "120"]).is_err(),
            "a scenario's end pause is its freeze point"
        );
        assert!(
            parse(&["7451", "--runs", "3"]).is_err(),
            "--runs without --bench"
        );
    }

    #[test]
    fn dims_and_crew_default_to_the_fresh_game_and_refuse_what_worldgen_cannot_build() {
        let parse = |args: &[&str]| super::parse_args(args.iter().map(std::ffi::OsString::from));
        let fresh = parse(&[]).unwrap();
        assert_eq!((fresh.dims, fresh.crew), (sim_core::Dims::FRESH, 5));
        assert_eq!(parse(&["--crew", "3"]).unwrap().crew, 3);
        let custom = parse(&["--dims", "160,128,32", "--crew", "7"]).unwrap();
        assert_eq!(
            (custom.dims, custom.crew),
            (
                sim_core::Dims {
                    x: 160,
                    y: 128,
                    z: 32
                },
                7
            )
        );
        for bad in [
            &["--dims", "127,128,32"][..],
            &["--dims", "128,257,32"],
            &["--dims", "128,128,31"],
            &["--dims", "128,128"],
            &["--dims", "a,b,c"],
            &["--dims"],
            &["--crew", "0"],
            &["--crew", "2"],
            &["--crew", "many"],
            &["--crew"],
        ] {
            let error = parse(bad).unwrap_err().to_string();
            assert!(
                error.contains(bad[0]),
                "{bad:?} must name its flag: {error}"
            );
        }
        for refused in [
            &["--scenario", "plan.json", "--dims", "128,128,32"][..],
            &["--scenario", "plan.json", "--crew", "5"],
            &["--bench", "plan.json", "--dims", "128,128,32"],
            &["--bench", "plan.json", "--crew", "5"],
        ] {
            assert!(parse(refused).is_err(), "{refused:?}");
        }
    }

    /// 13.8 review: a crew past the 256 full names was refused as "does not fit the camp's
    /// ground", because `generate_world`'s `catch_unwind` relabels the sim's epithet panic.
    #[test]
    fn a_crew_past_the_full_names_is_refused_by_name() {
        let parse = |args: &[&str]| super::parse_args(args.iter().map(std::ffi::OsString::from));
        assert_eq!(parse(&["--crew", "256"]).unwrap().crew, 256);
        let error = parse(&["--crew", "257"]).unwrap_err().to_string();
        assert!(
            error.contains("--crew") && error.contains("256 full names"),
            "{error}"
        );
    }

    #[test]
    fn a_crew_too_big_for_the_camp_is_an_error_naming_the_crew() {
        let error = generate_world(
            sim_core::DEFAULT_SEED,
            sim_core::Dims::DEFAULT,
            1_000_000,
            false,
            false,
        )
        .err()
        .expect("a million dwarves cannot stand at the camp");
        assert!(error.to_string().contains("crew 1000000"), "{error}");
        assert!(
            generate_world(
                sim_core::DEFAULT_SEED,
                sim_core::Dims::DEFAULT,
                5,
                false,
                false
            )
            .is_ok()
        );
    }

    use super::*;

    /// 13.10 Q1: the fresh game has hunger on; any other generated world has it off.
    #[test]
    fn a_fresh_game_is_hungry_and_a_plain_world_is_not() {
        assert!(fresh_world(sim_core::Dims::DEFAULT, 5).unwrap().hunger_on());
        let plain = generate_world(
            sim_core::DEFAULT_SEED,
            sim_core::Dims::DEFAULT,
            5,
            true,
            false,
        )
        .unwrap();
        assert!(!plain.hunger_on());
    }

    /// 13.8 AC 8: the fresh game has arrivals on. 128x128 so the debug run stays cheap.
    #[test]
    fn a_fresh_game_grows_its_crew() {
        let mut world = fresh_world(sim_core::Dims::DEFAULT, 5).unwrap();
        for _ in 0..sim_core::ARRIVAL_PERIOD + 10 {
            world.step();
        }
        assert!(world.dwarves().len() > 5, "{}", world.dwarves().len());
    }

    #[test]
    fn tick_period_is_exactly_ten_hertz() {
        assert_eq!(TICK_PERIOD, Duration::from_millis(100));
    }

    #[test]
    fn speed_periods_are_pinned() {
        assert_eq!(period(protocol::Speed::Paused), Duration::from_millis(100));
        assert_eq!(period(protocol::Speed::Normal), Duration::from_millis(100));
        assert_eq!(period(protocol::Speed::Fast), Duration::from_millis(20));
        assert_eq!(period(protocol::Speed::Fast2x), Duration::from_millis(10));
        assert_eq!(period(protocol::Speed::Fast4x), Duration::from_millis(5));
    }

    /// 12.5: a dig is `DIG_WORK_TICKS` (50) of work, so a save taken mid-dig carries progress far
    /// past a haul's `WORK_TICKS` (5). Bounding the load by `WORK_TICKS` refused every such save.
    #[test]
    fn a_save_taken_mid_dig_loads() {
        // DEFAULT_SEED, whose camp floor is z 9: the channel block east of the fire that
        // `12-5-signoff/work_wire.py` designates.
        let mut world = sim_core::World::generate(sim_core::DEFAULT_SEED, sim_core::Dims::DEFAULT);
        world.apply_command(sim_core::SimCommand::Designate {
            kind: sim_core::DesignationKind::Channel,
            rect: sim_core::Rect {
                min: sim_core::Pos { x: 65, y: 61, z: 9 },
                max: sim_core::Pos { x: 68, y: 67, z: 9 },
            },
        });
        let mut save = None;
        for _ in 0..3000 {
            world.step();
            let state = world.to_save();
            if state
                .dwarves
                .iter()
                .any(|dwarf| dwarf.work_progress > sim_core::WORK_TICKS)
            {
                save = Some(state);
                break;
            }
        }
        let save = save.expect("a miner gets more than WORK_TICKS into a dig within 3000 ticks");
        let path = std::env::temp_dir().join(format!(
            "frostvein-12-5-mid-dig-save-{}.json",
            std::process::id()
        ));
        std::fs::write(&path, serde_json::to_vec(&save).unwrap()).unwrap();
        let loaded = load_world_from(path.to_str().unwrap());
        let _ = std::fs::remove_file(&path);
        assert!(loaded.is_some(), "a save taken mid-dig must load");
    }

    #[test]
    fn loading_rejects_static_lantern_emitters_before_the_wire_bridge() {
        let path = std::env::temp_dir().join(format!(
            "frostvein-5-1-lantern-save-{}.json",
            std::process::id()
        ));
        let mut save = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
        save.emitters[0].2 = sim_core::LightKind::Lantern;
        fs::write(&path, serde_json::to_vec(&save).unwrap()).expect("write lantern save fixture");

        let loaded = load_world_from(path.to_str().expect("temporary path is UTF-8"));
        fs::remove_file(&path).expect("remove lantern save fixture");

        assert!(loaded.is_none(), "lantern save reached the live world");
    }

    /// 12.9 Task 0 Q2: `SavedDwarf.path` has no serde default, so a pre-12.9 save (no `path` on
    /// its dwarves) fails to decode and is refused rather than loaded with every path empty.
    #[test]
    fn loading_refuses_a_pre_12_9_save_without_dwarf_paths() {
        let path = std::env::temp_dir().join(format!(
            "frostvein-12-9-pre-path-save-{}.json",
            std::process::id()
        ));
        let save = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
        let mut json = serde_json::to_value(&save).unwrap();
        let dwarves = json["dwarves"].as_array_mut().unwrap();
        assert!(!dwarves.is_empty());
        for dwarf in dwarves {
            assert!(dwarf.as_object_mut().unwrap().remove("path").is_some());
        }
        fs::write(&path, serde_json::to_vec(&json).unwrap()).expect("write old save fixture");
        let old = load_world_from(path.to_str().expect("temporary path is UTF-8"));
        // Positive control: the same save with its paths loads.
        fs::write(&path, serde_json::to_vec(&save).unwrap()).expect("write current save fixture");
        let current = load_world_from(path.to_str().expect("temporary path is UTF-8"));
        fs::remove_file(&path).expect("remove save fixture");

        assert!(old.is_none(), "a pre-12.9 save without paths was loaded");
        assert!(current.is_some(), "a current save must load");
    }

    /// 12.11 review run 1 (Wolf): `SavedDwarf.clearing` has no serde default, so a pre-12.11 save
    /// (no `clearing` on its dwarves) fails to decode and is refused.
    #[test]
    fn loading_refuses_a_pre_12_11_save_without_dwarf_clearing() {
        let path = std::env::temp_dir().join(format!(
            "frostvein-12-11-pre-clearing-save-{}.json",
            std::process::id()
        ));
        let save = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
        let mut json = serde_json::to_value(&save).unwrap();
        let dwarves = json["dwarves"].as_array_mut().unwrap();
        assert!(!dwarves.is_empty());
        for dwarf in dwarves {
            assert!(dwarf.as_object_mut().unwrap().remove("clearing").is_some());
        }
        fs::write(&path, serde_json::to_vec(&json).unwrap()).expect("write old save fixture");
        let old = load_world_from(path.to_str().expect("temporary path is UTF-8"));
        // Positive control: the same save with its clearing fields loads.
        fs::write(&path, serde_json::to_vec(&save).unwrap()).expect("write current save fixture");
        let current = load_world_from(path.to_str().expect("temporary path is UTF-8"));
        fs::remove_file(&path).expect("remove save fixture");

        assert!(
            old.is_none(),
            "a pre-12.11 save without clearing was loaded"
        );
        assert!(current.is_some(), "a current save must load");
    }

    /// 12.12 D3: `SaveState.goals_completed` has no serde default, so a pre-12.12 save (no count)
    /// fails to decode and is refused.
    #[test]
    fn loading_refuses_a_pre_12_12_save_without_goals_completed() {
        let path = std::env::temp_dir().join(format!(
            "frostvein-12-12-pre-goals-save-{}.json",
            std::process::id()
        ));
        let save = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
        let mut json = serde_json::to_value(&save).unwrap();
        assert!(
            json.as_object_mut()
                .unwrap()
                .remove("goals_completed")
                .is_some()
        );
        fs::write(&path, serde_json::to_vec(&json).unwrap()).expect("write old save fixture");
        let old = load_world_from(path.to_str().expect("temporary path is UTF-8"));
        // Positive control: the same save with its count loads.
        fs::write(&path, serde_json::to_vec(&save).unwrap()).expect("write current save fixture");
        let current = load_world_from(path.to_str().expect("temporary path is UTF-8"));
        fs::remove_file(&path).expect("remove save fixture");

        assert!(old.is_none(), "a pre-12.12 save without goals was loaded");
        assert!(current.is_some(), "a current save must load");
    }

    /// 12.12 D3: a save that claims more goals done than the chain has is refused.
    #[test]
    fn loading_refuses_goals_completed_beyond_the_chain() {
        let path = std::env::temp_dir().join(format!(
            "frostvein-12-12-goals-bound-save-{}.json",
            std::process::id()
        ));
        let mut save = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
        // Positive control: the whole chain done is a valid save.
        save.goals_completed = sim_core::GOALS.len() as u32;
        fs::write(&path, serde_json::to_vec(&save).unwrap()).expect("write chain-done fixture");
        let whole = load_world_from(path.to_str().expect("temporary path is UTF-8"));
        save.goals_completed += 1;
        fs::write(&path, serde_json::to_vec(&save).unwrap()).expect("write beyond-chain fixture");
        let beyond = load_world_from(path.to_str().expect("temporary path is UTF-8"));
        fs::remove_file(&path).expect("remove save fixture");

        assert!(whole.is_some(), "a save with the chain done must load");
        assert!(beyond.is_none(), "a save beyond the chain was loaded");
    }

    /// 12.9 review: `SavedDwarf.path` is range-checked like every other saved position. A path
    /// tile off the map was loaded, and `wander` walked the dwarf onto it, off the map on the wire.
    #[test]
    fn loading_refuses_a_dwarf_path_tile_outside_the_map() {
        let path = std::env::temp_dir().join(format!(
            "frostvein-12-9-path-bounds-save-{}.json",
            std::process::id()
        ));
        let mut save = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
        // Positive control: an in-bounds, non-empty path (the dwarf's own tile and its home) loads.
        save.dwarves[0].path = vec![save.dwarves[0].pos, save.dwarves[0].home];
        fs::write(&path, serde_json::to_vec(&save).unwrap()).expect("write in-bounds save fixture");
        let in_bounds = load_world_from(path.to_str().expect("temporary path is UTF-8"));
        save.dwarves[0].path.push(sim_core::Pos {
            x: 9000,
            y: 9000,
            z: 9000,
        });
        fs::write(&path, serde_json::to_vec(&save).unwrap()).expect("write off-map save fixture");
        let off_map = load_world_from(path.to_str().expect("temporary path is UTF-8"));
        fs::remove_file(&path).expect("remove save fixture");

        assert!(
            in_bounds.is_some(),
            "a save with an in-bounds path must load"
        );
        assert!(
            off_map.is_none(),
            "a save with an off-map path tile was loaded"
        );
    }

    /// 13.8 review: `SavedDwarf.arriving.to` is range-checked like `path`. An off-map walk-in
    /// target was loaded and overflowed the goal-set arithmetic (debug panic, release stranding).
    #[test]
    fn loading_refuses_an_arrival_target_outside_the_map() {
        let path = std::env::temp_dir().join(format!(
            "frostvein-13-8-arriving-bounds-save-{}.json",
            std::process::id()
        ));
        let mut world = fresh_world(sim_core::Dims::DEFAULT, 5).unwrap();
        for _ in 0..=sim_core::ARRIVAL_PERIOD {
            world.step();
        }
        let mut save = world.to_save();
        let arrival = save
            .dwarves
            .iter()
            .position(|dwarf| dwarf.arriving.is_some())
            .expect("a group arrived at ARRIVAL_PERIOD and is still walking in");
        // Positive control: the save as the sim wrote it, mid walk-in, loads.
        fs::write(&path, serde_json::to_vec(&save).unwrap()).expect("write walk-in save fixture");
        let in_bounds = load_world_from(path.to_str().expect("temporary path is UTF-8"));
        save.dwarves[arrival].arriving.as_mut().unwrap().to = sim_core::Pos {
            x: i32::MIN,
            y: i32::MIN,
            z: 0,
        };
        fs::write(&path, serde_json::to_vec(&save).unwrap()).expect("write off-map save fixture");
        let off_map = load_world_from(path.to_str().expect("temporary path is UTF-8"));
        fs::remove_file(&path).expect("remove save fixture");

        assert!(in_bounds.is_some(), "a save mid walk-in must load");
        assert!(
            off_map.is_none(),
            "a save with an off-map arrival target was loaded"
        );
    }

    /// 13.8 review round 2: `SavedDwarf.arriving.waited` is range-checked like `to`. A saved
    /// `u32::MAX` overflowed the first blocked step (debug panic, release wrap to 0). The sim
    /// ends the walk the step `waited` reaches `ARRIVAL_PATIENCE_TICKS`, so it never saves more
    /// than one below it.
    #[test]
    fn loading_refuses_an_arrival_wait_at_the_patience_limit() {
        let path = std::env::temp_dir().join(format!(
            "frostvein-13-8-arriving-waited-save-{}.json",
            std::process::id()
        ));
        let mut world = fresh_world(sim_core::Dims::DEFAULT, 5).unwrap();
        for _ in 0..=sim_core::ARRIVAL_PERIOD {
            world.step();
        }
        let mut save = world.to_save();
        let arrival = save
            .dwarves
            .iter()
            .position(|dwarf| dwarf.arriving.is_some())
            .expect("a group arrived at ARRIVAL_PERIOD and is still walking in");
        // Positive control: the most a sim-written save can hold loads.
        save.dwarves[arrival].arriving.as_mut().unwrap().waited =
            sim_core::ARRIVAL_PATIENCE_TICKS - 1;
        fs::write(&path, serde_json::to_vec(&save).unwrap()).expect("write walk-in save fixture");
        let below = load_world_from(path.to_str().expect("temporary path is UTF-8"));
        save.dwarves[arrival].arriving.as_mut().unwrap().waited = sim_core::ARRIVAL_PATIENCE_TICKS;
        fs::write(&path, serde_json::to_vec(&save).unwrap()).expect("write over-wait save fixture");
        let at_limit = load_world_from(path.to_str().expect("temporary path is UTF-8"));
        fs::remove_file(&path).expect("remove save fixture");

        assert!(
            below.is_some(),
            "a save waiting one below the limit must load"
        );
        assert!(
            at_limit.is_none(),
            "a save whose arrival waited the whole patience was loaded"
        );
    }

    /// A real loopback pair: the daemon's end goes into `Client`, the peer end stands in
    /// for the client program and observes whether eviction really shut the socket.
    fn socket_pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback listener");
        let addr = listener.local_addr().expect("read loopback address");
        let peer = TcpStream::connect(addr).expect("connect to loopback listener");
        let (daemon_side, _) = listener.accept().expect("accept loopback connection");
        (daemon_side, peer)
    }

    /// #200: at fast2x Nagle held the per-tick delta lines and released them in ~45 ms clumps on
    /// about half of all connections, which the gui's fixed-speed walker drew as move-stop.
    #[test]
    fn a_connected_client_socket_sends_without_nagle_delay() {
        let (daemon_side, _peer) = socket_pair();
        assert!(
            !daemon_side.nodelay().expect("read TCP_NODELAY"),
            "an accepted socket starts with Nagle on, or this test proves nothing"
        );
        let (command_tx, _command_rx) = mpsc::channel();
        let client = connect_client(
            daemon_side,
            Arc::new("{}\n".to_string()),
            Arc::new(AtomicUsize::new(1)),
            command_tx,
        )
        .expect("the client connects");
        assert!(
            client.stream.nodelay().expect("read TCP_NODELAY"),
            "the daemon's client socket has TCP_NODELAY set"
        );
    }

    #[test]
    fn full_client_queue_is_removed_from_the_registry_at_sixteen_lines() {
        let (daemon_side, mut peer) = socket_pair();
        // Stands in for the handle `serve` owns while parked in `write_all`. Without it
        // this test is a false positive: dropping the evicted `Client` would close the
        // socket by itself and the peer would see EOF with or without the shutdown.
        let held_by_write_thread = daemon_side.try_clone().expect("clone the daemon side");
        let (sender, _receiver) = std::sync::mpsc::sync_channel(CLIENT_QUEUE);

        // Hardcoded 16, deliberately not CLIENT_QUEUE: widening the constant must leave
        // room here and turn this test red rather than silently still filling the queue.
        for line in 0..16 {
            assert!(sender.try_send(Arc::new(line.to_string())).is_ok());
        }
        let mut clients = vec![Client {
            tx: sender,
            stream: daemon_side,
        }];

        broadcast(&mut clients, &Arc::new("overflow".to_string()));

        assert!(clients.is_empty());

        // AC9's other half: deregistering is not disconnecting. Without the shutdown the
        // peer stays ESTAB until `write_all` times out ~60s later, holding a slot.
        peer.set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set peer read timeout");
        let mut buf = [0u8; 1];
        assert_eq!(
            peer.read(&mut buf).expect("peer read after eviction"),
            0,
            "evicting a client must shut its socket, not leave it open until write timeout"
        );
        drop(held_by_write_thread);
    }

    #[test]
    fn disconnected_client_queue_is_removed_from_the_registry() {
        let (daemon_side, _peer) = socket_pair();
        let (sender, receiver) = std::sync::mpsc::sync_channel(CLIENT_QUEUE);
        drop(receiver);
        let mut clients = vec![Client {
            tx: sender,
            stream: daemon_side,
        }];

        broadcast(&mut clients, &Arc::new("delta".to_string()));

        assert!(clients.is_empty());
    }
}
