use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

/// Every blocking read in this harness is bounded. A daemon that binds but never
/// writes, or never logs, must fail the test rather than hang `cargo test` forever.
const IO_TIMEOUT: Duration = Duration::from_secs(10);
static DAEMON_TEST_LOCK: Mutex<()> = Mutex::new(());

struct Daemon {
    _serial: MutexGuard<'static, ()>,
    child: Child,
    address: SocketAddr,
    stderr: Receiver<String>,
    dir: PathBuf,
}

/// Drains a child pipe on its own thread, so the daemon can never block writing to
/// a pipe nobody is reading, and so every read here can carry a deadline.
fn line_channel<R: Read + Send + 'static>(reader: R) -> Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(reader).lines() {
            match line {
                Ok(line) => {
                    if sender.send(line).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    receiver
}

impl Daemon {
    /// On the 128² world every pinned test was written against (13.6 Q3 (a)): a bare `simd` is
    /// now the 256² fresh game.
    fn spawn() -> Self {
        Self::spawn_with(&["--dims", "128,128,32"])
    }

    fn spawn_with(extra: &[&str]) -> Self {
        // These tests assert wall-clock cadence and command visibility within a small number of
        // ticks. Running dozens of daemon processes concurrently lets queued startup deltas make
        // those assertions measure scheduler contention instead of the daemon under test.
        let serial = DAEMON_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // NOTE: let the daemon bind port 0 itself rather than reserving a port here and passing
        // the number on. Reserving meant dropping the listener before the child could bind it,
        // and with this many daemon tests running in parallel another test claimed that port in
        // the gap often enough to turn the gate red about one run in four. The listening line is
        // parsed below either way, so nothing here needs to know the port in advance.
        static NEXT_DAEMON: AtomicUsize = AtomicUsize::new(0);
        let unique = NEXT_DAEMON.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("frostvein-simd-{}-{unique}", std::process::id()));
        fs::create_dir(&dir).expect("create unique daemon working directory");

        let mut child = Command::new(env!("CARGO_BIN_EXE_simd"))
            .arg("0")
            .args(extra)
            .current_dir(&dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("simd must start");
        let stdout = line_channel(child.stdout.take().expect("simd stdout must be piped"));
        let stderr = line_channel(child.stderr.take().expect("simd stderr must be piped"));

        let listening_line = match stdout.recv_timeout(IO_TIMEOUT) {
            Ok(line) => line,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("simd never printed its listening line: {error:?}");
            }
        };
        let port = listening_line
            .trim_end()
            .strip_prefix("listening on 127.0.0.1:")
            .expect("simd must print the expected listening line")
            .parse()
            .expect("simd must print a numeric port");

        Self {
            _serial: serial,
            child,
            address: SocketAddr::from(([127, 0, 0, 1], port)),
            stderr,
            dir,
        }
    }

    fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(self.address).expect("client must connect to simd");
        stream
            .set_read_timeout(Some(IO_TIMEOUT))
            .expect("read timeout must be settable");
        stream
    }

    /// Blocks until the daemon logs a line, proving it actually processed the input —
    /// without this, an inbound-handling test passes whether or not the daemon read.
    /// The tick timer's lines are skipped: since 13.8b's review run 2, a pause or a speed change
    /// writes one (`cut=`), so it can land ahead of the line a test is waiting for.
    fn next_log(&self) -> String {
        let deadline = Instant::now() + IO_TIMEOUT;
        loop {
            match self
                .stderr
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(line) if line.starts_with("tick-timer ") => {}
                Ok(line) => return line,
                Err(RecvTimeoutError::Timeout) => {
                    panic!("daemon logged nothing within {IO_TIMEOUT:?}")
                }
                Err(RecvTimeoutError::Disconnected) => panic!("daemon stderr closed unexpectedly"),
            }
        }
    }

    fn save_path(&self) -> PathBuf {
        self.dir.join("frostvein.save")
    }

    fn wait_for_exit(&mut self) -> std::process::ExitStatus {
        let deadline = Instant::now() + IO_TIMEOUT;
        loop {
            match self.child.try_wait().expect("query simd exit status") {
                Some(status) => return status,
                None if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                None => panic!("simd did not exit within {IO_TIMEOUT:?}"),
            }
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn read_snapshot(reader: &mut BufReader<TcpStream>) -> protocol::Snapshot {
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .expect("daemon must send a snapshot line");
    serde_json::from_str(&line).expect("snapshot line must match the protocol")
}

fn read_delta(reader: &mut BufReader<TcpStream>) -> protocol::Delta {
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .expect("daemon must send a delta line");
    serde_json::from_str(&line).expect("delta line must match the protocol")
}

fn send_speed(stream: &mut TcpStream, speed: protocol::Speed) {
    let line = match speed {
        protocol::Speed::Paused => b"{\"type\":\"set_speed\",\"speed\":\"paused\"}\n".as_slice(),
        protocol::Speed::Normal => b"{\"type\":\"set_speed\",\"speed\":\"normal\"}\n".as_slice(),
        protocol::Speed::Fast => b"{\"type\":\"set_speed\",\"speed\":\"fast\"}\n".as_slice(),
        protocol::Speed::Fast2x => b"{\"type\":\"set_speed\",\"speed\":\"fast2x\"}\n".as_slice(),
        protocol::Speed::Fast4x => b"{\"type\":\"set_speed\",\"speed\":\"fast4x\"}\n".as_slice(),
    };
    stream.write_all(line).expect("speed command must write");
    stream.flush().expect("speed command must flush");
}

fn send_literal(stream: &mut TcpStream, line: &[u8]) {
    stream.write_all(line).expect("command must write");
    stream.flush().expect("command must flush");
}

fn parse_saved_tick(line: &str) -> u64 {
    line.strip_prefix("saved tick ")
        .and_then(|rest| rest.split_once(" to "))
        .expect("save log must name its tick and path")
        .0
        .parse()
        .expect("saved tick must be numeric")
}

/// Reads past the deltas already in flight until the load snapshot arrives.
///
/// FLAKY UNTIL 2026-08-27: the budget here was FOUR LINES, which is not a budget at all but a
/// timing assumption wearing one. The daemon ticks at 10 Hz and keeps broadcasting while the load
/// command is in flight, so the number of deltas that arrive first is set by how long the daemon
/// takes to pick the command up — i.e. by machine load, not by anything the test controls. On a
/// busy box more than four arrive and the test fails having observed nothing wrong.
///
/// Seen twice on 2026-08-27, once in a full gate and once alone, and a gate that goes red one run
/// in N is a gate nobody trusts. This is the SAME unit error as M2-15 (`--frames` is a render-rate
/// quantity feeding assertions denominated in ticks): the semantic is "wait for the snapshot", so
/// the bound is a DEADLINE, with a generous line cap left only as a runaway backstop.
fn read_snapshot_after_load(reader: &mut BufReader<TcpStream>) -> protocol::Snapshot {
    const MAX_LINES_BEFORE_LOAD_SNAPSHOT: usize = 1_000;
    let deadline = Instant::now() + IO_TIMEOUT;
    let mut deltas = 0usize;
    for _ in 0..MAX_LINES_BEFORE_LOAD_SNAPSHOT {
        if Instant::now() >= deadline {
            break;
        }
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .expect("daemon must keep streaming after load");
        let value: serde_json::Value = serde_json::from_str(&line).expect("valid daemon line");
        match value["type"].as_str() {
            Some("snapshot") => {
                return serde_json::from_value(value).expect("load snapshot must match protocol");
            }
            Some("delta") => deltas += 1,
            other => panic!("unexpected daemon message before load snapshot: {other:?}"),
        }
    }
    panic!(
        "daemon did not broadcast a load snapshot within {IO_TIMEOUT:?}; {deltas} deltas arrived \
         first"
    );
}

fn read_save_state(path: &Path) -> sim_core::SaveState {
    const MAX_TEST_SAVE_BYTES: u64 = 16 * 1024 * 1024;

    let file = fs::File::open(path).expect("saved file must exist");
    let mut bytes = Vec::new();
    file.take(MAX_TEST_SAVE_BYTES + 1)
        .read_to_end(&mut bytes)
        .expect("saved file must be readable");
    assert!(
        bytes.len() as u64 <= MAX_TEST_SAVE_BYTES,
        "saved file exceeded the test read bound"
    );
    serde_json::from_slice(&bytes).expect("saved file must decode as SaveState")
}

fn assert_save_is_rejected_without_stopping_ticks(state: sim_core::SaveState, expected: &str) {
    let daemon = Daemon::spawn();
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode invalid save fixture"),
    )
    .expect("write invalid save fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    assert!(log.contains(expected), "unexpected invalid-save log: {log}");

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

fn read_delta_with_speed(
    reader: &mut BufReader<TcpStream>,
    expected: protocol::Speed,
) -> protocol::Delta {
    let mut observed = Vec::new();
    for _ in 0..50 {
        let update = read_delta(reader);
        observed.push((update.tick, update.speed));
        if update.speed == expected {
            return update;
        }
    }
    panic!("daemon never reported {expected:?}; observed {observed:?}");
}

/// Bounded at 50 deltas, matching [`read_delta_with_speed`] above.
///
/// It was 10, and that was not a considered bound -- it was tight enough to fail under load. A
/// designation lands about 4 ticks after it is sent on an idle box, but the SEND is what the load
/// delays: a starved client gets its command to the daemon later, so more ticks pass before the
/// mark appears. The assertion here is "designations and stockpiles reach both clients", not
/// "within ten ticks" -- there is no tick contract to pin, and pinning one measured scheduler
/// contention. Same shape as issue #111, one level down: a latency-bound arrival judged against a
/// fixed tick window. Still bounded, so a daemon that never applies the command still fails loudly.
fn read_delta_with_marks(
    reader: &mut BufReader<TcpStream>,
    designations: &[protocol::Designation],
    zones: &[protocol::Zone],
) -> protocol::Delta {
    let mut observed = Vec::new();
    for _ in 0..50 {
        let update = read_delta(reader);
        observed.push((
            update.tick,
            update.designations.clone(),
            update.zones.clone(),
        ));
        if update.designations == designations && update.zones == zones {
            return update;
        }
    }
    panic!("daemon never emitted expected marks; observed {observed:?}");
}

/// AC10 END TO END, and the coverage hole that let two dead modes survive a full code review.
///
/// Every `gui` test asserts what the CLIENT queues. Not one of them ever asked the daemon whether
/// it KEPT anything — and that is exactly where channel and stockpile were being thrown away.
/// Picking can only ever resolve a SOLID cell, `sim-core` filters both of those commands on
/// standability, and the remainder is dropped in silence: no error, no ack, no log. So the client
/// sent well-formed commands that the daemon accepted and discarded, and every layer above was
/// green. Measured 2026-08-27 against this binary: a channel rect at a solid cell yields 0
/// designations, the same rect one cell up yields 9.
///
/// The oracle here is `client_core::is_standable` — the predicate the CLIENT uses to choose a
/// cell — judged by the real daemon. If either rule ever moves, this goes red instead of the two
/// silently disagreeing again.
#[test]
fn the_daemon_keeps_channels_and_stockpiles_only_at_standable_cells() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);
    let mirror =
        client_core::Mirror::from_snapshot(snapshot).expect("the snapshot must build a mirror");
    let dims = mirror.dims();

    // A solid cell with a standable cell directly above it: what a top-face pick resolves, and
    // the neighbour the client now targets for channel and stockpile.
    let (solid, standable) = (0..dims.z as i32)
        .flat_map(|z| {
            (0..dims.y as i32).flat_map(move |y| (0..dims.x as i32).map(move |x| [x, y, z]))
        })
        .find_map(|cell| {
            let above = [cell[0], cell[1], cell[2] + 1];
            (matches!(mirror.tile(cell), Some(protocol::Tile::Solid(_)))
                && client_core::is_standable(&mirror, above))
            .then_some((cell, above))
        })
        .expect("the generated world must hold a solid cell with standable air above it");
    assert!(
        !client_core::is_standable(&mirror, solid),
        "the cell the ray hits must NOT be standable — that is the whole defect"
    );

    let rect = |cell: [i32; 3]| format!("{{\"min\":{cell:?},\"max\":{cell:?}}}");
    let designation = |cell: [i32; 3], kind| protocol::Designation { pos: cell, kind };

    // A channel at the cell the ray hit, followed by a dig at the SAME cell. The dig is a
    // positive control: commands on one connection are ordered, so when the dig's mark arrives
    // the channel has certainly been processed. Without it, "no channel mark" is indistinguishable
    // from "the daemon has not read the command yet" — and would pass on an empty first delta.
    send_literal(
        &mut writer,
        format!(
            "{{\"type\":\"designate\",\"kind\":\"channel\",\"rect\":{}}}\n",
            rect(solid)
        )
        .as_bytes(),
    );
    send_literal(
        &mut writer,
        format!(
            "{{\"type\":\"designate\",\"kind\":\"dig\",\"rect\":{}}}\n",
            rect(solid)
        )
        .as_bytes(),
    );
    let applied = read_delta_with_marks(
        &mut reader,
        &[designation(solid, protocol::DesignationKind::Dig)],
        &[],
    );
    assert!(
        !applied
            .designations
            .iter()
            .any(|mark| mark.kind == protocol::DesignationKind::Channel),
        "a channel at the picked (solid) cell must be dropped; the daemon kept {:?}",
        applied.designations
    );

    send_literal(
        &mut writer,
        format!(
            "{{\"type\":\"cancel_designation\",\"rect\":{}}}\n",
            rect(solid)
        )
        .as_bytes(),
    );
    let _ = read_delta_with_marks(&mut reader, &[], &[]);

    // The same rect one cell across the entered face IS kept.
    send_literal(
        &mut writer,
        format!(
            "{{\"type\":\"designate\",\"kind\":\"channel\",\"rect\":{}}}\n",
            rect(standable)
        )
        .as_bytes(),
    );
    let _ = read_delta_with_marks(
        &mut reader,
        &[designation(standable, protocol::DesignationKind::Channel)],
        &[],
    );
    send_literal(
        &mut writer,
        format!(
            "{{\"type\":\"cancel_designation\",\"rect\":{}}}\n",
            rect(standable)
        )
        .as_bytes(),
    );
    let _ = read_delta_with_marks(&mut reader, &[], &[]);

    // Stockpiles run through the same filter. Send the rejected one FIRST so the accepted one
    // that follows proves both were processed.
    let mut observer = BufReader::new(daemon.connect());
    let _ = read_snapshot(&mut observer);
    send_literal(
        &mut writer,
        format!(
            "{{\"type\":\"place_stockpile\",\"rects\":[{}]}}\n",
            rect(solid)
        )
        .as_bytes(),
    );
    send_literal(
        &mut writer,
        format!(
            "{{\"type\":\"place_stockpile\",\"rects\":[{}]}}\n",
            rect(standable)
        )
        .as_bytes(),
    );
    let zoned = read_delta_with_marks(&mut reader, &[], &[protocol::Zone { pos: standable }]);
    assert_eq!(
        zoned.refusals,
        vec![protocol::Refusal::PlaceStockpile {
            rect: protocol::Rect {
                min: solid,
                max: solid
            }
        }],
        "the rejected stockpile must be broadcast in the next delta"
    );
    let observed = read_delta_with_marks(&mut observer, &[], &[protocol::Zone { pos: standable }]);
    assert_eq!(
        observed.refusals, zoned.refusals,
        "every attached client sees the refusal"
    );
    assert!(
        !zoned.zones.iter().any(|zone| zone.pos == solid),
        "a stockpile at the picked (solid) cell must be dropped; the daemon kept {:?}",
        zoned.zones
    );
}

/// The coverage claim, judged by the daemon rather than asserted by the client.
///
/// MEASURED 2026-08-27: with AC4's single-z rect, a 6x6 stockpile drag on natural terrain kept a
/// MEDIAN 19.4% of its footprint — because standable cells exist only where the surface IS the
/// anchor's height, and a fixed z crosses a hillside in a thin band. That is Wolf's "stockpiling
/// does pretty much nothing usually". Following the ground instead must land the WHOLE footprint,
/// and must land NOTHING ELSE: a bounding box would also cover cells the drag never chose, and
/// the sim would silently keep any cave floor among them — zoned underground, out of sight, the
/// same silent-wrong-cell class this round exists to close.
#[test]
fn a_surface_following_drag_lands_its_whole_footprint_and_nothing_else() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);
    let mirror =
        client_core::Mirror::from_snapshot(snapshot).expect("the snapshot must build a mirror");
    let dims = mirror.dims();
    let top = dims.z as i32 - 1;

    // A 6x6 footprint over rolling ground, chosen for genuine height variation so the single-z
    // rule would demonstrably lose most of it.
    let (corner, cells) = (0..dims.y as i32 - 6)
        .flat_map(|y| (0..dims.x as i32 - 6).map(move |x| [x, y, top]))
        .find_map(|corner| {
            let far = [corner[0] + 5, corner[1] + 5, corner[2]];
            let cells = client_core::surface_targets(&mirror, top, corner, far);
            let heights: std::collections::BTreeSet<i32> =
                cells.iter().map(|cell| cell[2]).collect();
            (cells.len() == 36 && heights.len() >= 3).then_some((corner, cells))
        })
        .expect("the world must hold a 6x6 patch of rolling standable ground");

    let flat_z = cells[0][2];
    let single_z_would_keep = cells.iter().filter(|cell| cell[2] == flat_z).count();
    assert!(
        single_z_would_keep < cells.len(),
        "this patch must actually be sloped, or the test proves nothing"
    );

    let rects = client_core::rects_for_cells(&cells);
    assert!(
        rects.len() < cells.len(),
        "runs of same-height neighbours must merge; {} cells became {} rects",
        cells.len(),
        rects.len()
    );
    // The gui sends the whole drag as one command.
    let line = serde_json::to_string(&protocol::Command::PlaceStockpile { rects })
        .expect("a stockpile command encodes");
    send_literal(&mut writer, format!("{line}\n").as_bytes());

    let mut expected: Vec<protocol::Zone> = cells
        .iter()
        .map(|cell| protocol::Zone { pos: *cell })
        .collect();
    expected.sort_by_key(|zone| zone.pos);
    let observed = read_delta_with_marks(&mut reader, &[], &expected);
    assert_eq!(
        observed.zones.len(),
        36,
        "following the ground must land the whole 6x6 footprint; the single-z rect would have \
         kept only {single_z_would_keep} of 36 here, at corner {corner:?}"
    );
}

fn dwarf_identities(snapshot: &protocol::Snapshot) -> Vec<(u32, protocol::Identity)> {
    let mut identities: Vec<_> = snapshot
        .entities
        .iter()
        .filter(|entity| entity.kind == protocol::EntityKind::Dwarf)
        .map(|entity| {
            (
                entity.id,
                entity.identity.expect("every dwarf carries an identity"),
            )
        })
        .collect();
    identities.sort_by_key(|(id, _)| *id);
    identities
}

fn dwarf_professions(snapshot: &protocol::Snapshot) -> Vec<(u32, protocol::Profession)> {
    let mut professions: Vec<_> = snapshot
        .entities
        .iter()
        .filter(|entity| entity.kind == protocol::EntityKind::Dwarf)
        .map(|entity| {
            (
                entity.id,
                entity.profession.expect("every dwarf carries a profession"),
            )
        })
        .collect();
    professions.sort_by_key(|(id, _)| *id);
    professions
}

/// 12.5 AC1 END TO END: the daemon labels what a dwarf is doing, and what he carries.
///
/// `state: work` alone cannot tell a pick swing from a hauler bending for a stone, so the delta
/// carries `job`, and `carrying` names the stone he holds (which is also in `items`, at his cell).
/// The designation is `first_delivery.py`'s known-good one, pinned to DEFAULT_SEED's camp. Every
/// check is judged on a delta the daemon really sent, and each is positive: at least one miner at
/// work, one hauler on a haul, one carrier, or the test fails.
///
/// It also closes 12.4's deferral: deltas carry a `profession`, and nothing tested it.
#[test]
fn deltas_label_a_miners_dig_a_haulers_haul_and_the_stone_he_carries() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);
    let camp = snapshot
        .entities
        .iter()
        .find(|entity| entity.kind == protocol::EntityKind::Campfire)
        .expect("the camp has a campfire")
        .pos;
    assert_eq!(
        camp,
        [64, 64, 9],
        "the recipe is pinned to DEFAULT_SEED's camp"
    );
    let mirror =
        client_core::Mirror::from_snapshot(snapshot).expect("the snapshot must build a mirror");
    let [cx, cy, cz] = camp;
    // The first fully standable 3x3 a few cells from the fire.
    let pile = (3..12)
        .flat_map(|r| {
            [
                (cx + r, cy),
                (cx - r - 2, cy),
                (cx, cy + r),
                (cx, cy - r - 2),
            ]
        })
        .find(|&(px, py)| {
            (px..px + 3)
                .all(|x| (py..py + 3).all(|y| client_core::is_standable(&mirror, [x, y, cz])))
        })
        .expect("a 3x3 standable pile near the camp");
    send_literal(
        &mut writer,
        br#"{"type":"designate","kind":"channel","rect":{"min":[65,61,9],"max":[68,67,9]}}
"#,
    );
    send_literal(
        &mut writer,
        format!(
            "{{\"type\":\"place_stockpile\",\"rects\":[{{\"min\":[{},{},{cz}],\"max\":[{},{},{cz}]}}]}}\n",
            pile.0,
            pile.1,
            pile.0 + 2,
            pile.1 + 2
        )
        .as_bytes(),
    );
    send_speed(&mut writer, protocol::Speed::Fast4x);

    let (mut digging, mut hauling, mut carriers) = (0, 0, 0);
    for _ in 0..1500 {
        let delta = read_delta(&mut reader);
        for dwarf in delta
            .entities
            .iter()
            .filter(|entity| entity.kind == protocol::EntityKind::Dwarf)
        {
            let profession = dwarf
                .profession
                .expect("every dwarf delta carries a profession");
            match (profession, dwarf.state, dwarf.job) {
                (protocol::Profession::Miner, protocol::JobState::Work, job) => {
                    assert!(
                        matches!(
                            job,
                            Some(
                                protocol::DwarfJob::Dig { .. } | protocol::DwarfJob::Channel { .. }
                            )
                        ),
                        "tick {}: miner {} works with job {job:?}",
                        delta.tick,
                        dwarf.id
                    );
                    if let Some(protocol::DwarfJob::Channel { target }) = job {
                        // 12.9 AC13: he channels from the next tile, never from the target.
                        // 12.10b re-pin (was: same z): the next tile may be one level up or down
                        // across a ramp step.
                        let apart =
                            target[0].abs_diff(dwarf.pos[0]) + target[1].abs_diff(dwarf.pos[1]);
                        assert!(
                            target[2].abs_diff(dwarf.pos[2]) <= 1 && apart == 1,
                            "a channel is worked from the next tile: miner {} at {:?}, target {target:?}",
                            dwarf.id,
                            dwarf.pos
                        );
                    }
                    digging += 1;
                }
                (protocol::Profession::Hauler, _, Some(protocol::DwarfJob::Haul)) => hauling += 1,
                (protocol::Profession::Hauler, _, Some(job)) => {
                    panic!("tick {}: hauler {} holds {job:?}", delta.tick, dwarf.id)
                }
                _ => {}
            }
            if let Some(stone) = dwarf.carrying {
                let item = delta
                    .items
                    .iter()
                    .find(|item| item.id == stone)
                    .unwrap_or_else(|| {
                        panic!("tick {}: carried item {stone} not in items", delta.tick)
                    });
                assert_eq!(
                    item.pos, dwarf.pos,
                    "tick {}: dwarf {} is not on the cell of the stone he carries",
                    delta.tick, dwarf.id
                );
                carriers += 1;
            }
        }
        if digging > 0 && hauling > 0 && carriers > 0 {
            return;
        }
    }
    panic!(
        "1500 deltas: digging {digging}, hauling {hauling}, carrying {carriers}; need all three"
    );
}

/// 12.6 AC1 and AC3 END TO END, judged on the deltas the daemon really sent: a miner who holds a
/// channel job is reassigned to hauler. His `profession` reads `hauler`, he never again holds a
/// dig or channel job, the other miner later holds the target he let go of, and a command for dwarf
/// 999 comes back as a refusal. Every check is positive: each must be seen or the test fails.
#[test]
fn a_reassigned_miner_lets_go_on_the_wire_and_an_unknown_dwarf_is_refused() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);
    let camp = snapshot
        .entities
        .iter()
        .find(|entity| entity.kind == protocol::EntityKind::Campfire)
        .expect("the camp has a campfire")
        .pos;
    assert_eq!(
        camp,
        [64, 64, 9],
        "the recipe is pinned to DEFAULT_SEED's camp"
    );
    let miners: Vec<u32> = dwarf_professions(&snapshot)
        .into_iter()
        .filter(|(_, profession)| *profession == protocol::Profession::Miner)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(miners.len(), 2, "the spawn pool has two miners");
    let mirror =
        client_core::Mirror::from_snapshot(snapshot).expect("the snapshot must build a mirror");
    let [cx, cy, cz] = camp;
    let pile = (3..12)
        .flat_map(|r| {
            [
                (cx + r, cy),
                (cx - r - 2, cy),
                (cx, cy + r),
                (cx, cy - r - 2),
            ]
        })
        .find(|&(px, py)| {
            (px..px + 3)
                .all(|x| (py..py + 3).all(|y| client_core::is_standable(&mirror, [x, y, cz])))
        })
        .expect("a 3x3 standable pile near the camp");
    send_literal(
        &mut writer,
        br#"{"type":"designate","kind":"channel","rect":{"min":[65,61,9],"max":[68,67,9]}}
"#,
    );
    send_literal(
        &mut writer,
        format!(
            "{{\"type\":\"place_stockpile\",\"rects\":[{{\"min\":[{},{},{cz}],\"max\":[{},{},{cz}]}}]}}\n",
            pile.0,
            pile.1,
            pile.0 + 2,
            pile.1 + 2
        )
        .as_bytes(),
    );
    send_speed(&mut writer, protocol::Speed::Fast4x);

    let reassigned = miners[0];
    let other = miners[1];
    let mut released = None;
    let (mut hauler_seen, mut reclaimed, mut refused) = (false, false, false);
    for _ in 0..1500 {
        let delta = read_delta(&mut reader);
        let dwarf = |id: u32| delta.entities.iter().find(|entity| entity.id == id);
        refused |= delta
            .refusals
            .contains(&protocol::Refusal::SetProfession { dwarf: 999 });
        match released {
            None => {
                if let Some(protocol::DwarfJob::Channel { target }) =
                    dwarf(reassigned).and_then(|entity| entity.job)
                {
                    released = Some(target);
                    send_literal(
                        &mut writer,
                        format!(
                            "{{\"type\":\"set_profession\",\"dwarf\":{reassigned},\"profession\":\"hauler\"}}\n"
                        )
                        .as_bytes(),
                    );
                    send_literal(
                        &mut writer,
                        br#"{"type":"set_profession","dwarf":999,"profession":"miner"}
"#,
                    );
                }
            }
            Some(target) => {
                let me = dwarf(reassigned).expect("the reassigned dwarf is in every delta");
                if me.profession == Some(protocol::Profession::Hauler) {
                    hauler_seen = true;
                }
                if hauler_seen {
                    assert!(
                        !matches!(
                            me.job,
                            Some(
                                protocol::DwarfJob::Dig { .. } | protocol::DwarfJob::Channel { .. }
                            )
                        ),
                        "tick {}: the reassigned hauler holds {:?}",
                        delta.tick,
                        me.job
                    );
                    reclaimed |= dwarf(other).and_then(|entity| entity.job)
                        == Some(protocol::DwarfJob::Channel { target });
                }
            }
        }
        if hauler_seen && reclaimed && refused {
            return;
        }
    }
    panic!(
        "1500 deltas: released {released:?}, profession hauler {hauler_seen}, target reclaimed \
         {reclaimed}, refusal for 999 {refused}; need all"
    );
}

#[test]
fn save_then_load_rewinds_every_client() {
    let daemon = Daemon::spawn();
    let first_stream = daemon.connect();
    let mut first_writer = first_stream
        .try_clone()
        .expect("first client write half must clone");
    let mut first = BufReader::new(first_stream);
    let mut second = BufReader::new(daemon.connect());
    let connect_snapshot = read_snapshot(&mut first);
    let _ = read_snapshot(&mut second);
    let connect_identities = dwarf_identities(&connect_snapshot);
    assert_eq!(
        connect_identities
            .iter()
            .map(|(_, identity)| identity.name as u8)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        5
    );
    assert_eq!(
        connect_identities
            .iter()
            .map(|(_, identity)| identity.colour as u8)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        5
    );

    let connect_professions = dwarf_professions(&connect_snapshot);
    assert_eq!(connect_professions.len(), 5);
    for trade in [
        protocol::Profession::Miner,
        protocol::Profession::Hauler,
        protocol::Profession::Woodcutter,
    ] {
        assert!(
            connect_professions.iter().any(|(_, p)| *p == trade),
            "no {trade:?} among {connect_professions:?}"
        );
    }

    send_literal(&mut first_writer, b"{\"type\":\"save\"}\n");
    let saved_tick = parse_saved_tick(&daemon.next_log());

    let target = saved_tick + 10;
    let mut first_tick = 0;
    let mut second_tick = 0;
    while first_tick <= target || second_tick <= target {
        if first_tick <= target {
            first_tick = read_delta(&mut first).tick;
        }
        if second_tick <= target {
            second_tick = read_delta(&mut second).tick;
        }
    }

    send_literal(&mut first_writer, b"{\"type\":\"load\"}\n");
    let first_loaded = read_snapshot_after_load(&mut first);
    let second_loaded = read_snapshot_after_load(&mut second);

    assert_eq!(first_loaded.tick, saved_tick);
    assert_eq!(second_loaded.tick, saved_tick);
    assert_eq!(dwarf_identities(&first_loaded), connect_identities);
    assert_eq!(dwarf_identities(&second_loaded), connect_identities);
    assert_eq!(dwarf_professions(&first_loaded), connect_professions);
    assert_eq!(dwarf_professions(&second_loaded), connect_professions);
    assert!(first_loaded.tick < first_tick);
    assert!(second_loaded.tick < second_tick);
}

#[test]
fn saved_file_decodes_as_a_save_state() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let _ = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"save\"}\n");
    let saved_tick = parse_saved_tick(&daemon.next_log());
    let state = read_save_state(&daemon.save_path());

    assert_eq!(state.tick, saved_tick);
}

#[test]
fn load_without_a_save_file_is_logged_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    assert!(
        log.starts_with("could not load frostvein.save:"),
        "unexpected load error log: {log}"
    );

    let ticks = [
        read_delta(&mut reader).tick,
        read_delta(&mut reader).tick,
        read_delta(&mut reader).tick,
    ];
    assert!(ticks[0] > snapshot.tick);
    assert!(ticks[0] < ticks[1] && ticks[1] < ticks[2], "{ticks:?}");
}

#[test]
fn undecodable_save_is_logged_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    fs::write(daemon.save_path(), b"not json").expect("write corrupt save fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    assert!(
        log.contains("could not decode frostvein.save"),
        "unexpected corrupt-save log: {log}"
    );

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

#[test]
fn save_without_a_profession_is_logged_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    let state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    let mut value = serde_json::to_value(&state).expect("encode save fixture");
    assert!(
        serde_json::from_value::<sim_core::SaveState>(value.clone()).is_ok(),
        "positive control: the save with professions must decode"
    );
    let dwarves = value["dwarves"].as_array_mut().expect("dwarves array");
    assert_eq!(dwarves.len(), 5);
    for dwarf in dwarves {
        let removed = dwarf.as_object_mut().unwrap().remove("profession");
        assert!(
            removed.is_some(),
            "the save must carry profession per dwarf"
        );
    }
    assert!(serde_json::from_value::<sim_core::SaveState>(value.clone()).is_err());
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&value).expect("encode profession-less save fixture"),
    )
    .expect("write profession-less save fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    assert!(
        log.contains("could not decode frostvein.save"),
        "unexpected profession-less save log: {log}"
    );

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

#[test]
fn inconsistent_save_is_logged_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.tiles.pop();
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode inconsistent save fixture"),
    )
    .expect("write inconsistent save fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    assert!(
        log.contains("save has 524287 tiles but dims 128x128x32 need 524288"),
        "unexpected inconsistent-save log: {log}"
    );

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

#[test]
fn duplicate_dwarf_id_save_is_logged_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.dwarves[1].id = state.dwarves[0].id;
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode duplicate-id save fixture"),
    )
    .expect("write duplicate-id save fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    assert!(
        log.contains("save reuses dwarf id 0"),
        "unexpected duplicate-id log: {log}"
    );

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

/// 13.6 #226: a crew past five repeats colours (from dwarf 6) and names (from dwarf 17), and the
/// live Load takes such a save. Until 13.6 the validator refused both (`6a56a894`).
#[test]
fn the_live_load_takes_a_save_whose_crew_repeats_names_and_colours() {
    let daemon = Daemon::spawn();
    let state = sim_core::World::generate_with_crew(42, sim_core::Dims::DEFAULT, 17).to_save();
    let names: std::collections::BTreeSet<_> =
        state.dwarves.iter().map(|d| d.identity.name).collect();
    let colours: std::collections::BTreeSet<_> =
        state.dwarves.iter().map(|d| d.identity.colour).collect();
    assert!(names.len() < 17, "the fixture repeats a name");
    assert!(colours.len() < 17, "the fixture repeats a colour");
    let full_names: std::collections::BTreeSet<_> = state
        .dwarves
        .iter()
        .map(|d| (d.identity.name, d.identity.epithet))
        .collect();
    assert_eq!(full_names.len(), 17, "the fixture's full names are unique");
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode repeated-identity save fixture"),
    )
    .expect("write repeated-identity save fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let _ = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let loaded = read_snapshot_after_load(&mut reader);
    assert_eq!(loaded.tick, state.tick);
    assert_eq!(
        dwarf_identities(&loaded).len(),
        17,
        "every saved dwarf loads"
    );
}

/// 13.8 AC 5: the live Load refuses a save whose crew repeats a full name, naming the cause, and
/// the daemon keeps ticking.
#[test]
fn the_live_load_refuses_a_save_that_repeats_a_full_name() {
    let daemon = Daemon::spawn();
    let mut state = sim_core::World::generate_with_crew(42, sim_core::Dims::DEFAULT, 17).to_save();
    state.dwarves[1].identity.name = state.dwarves[0].identity.name;
    state.dwarves[1].identity.epithet = state.dwarves[0].identity.epithet;
    let (name, epithet) = (
        state.dwarves[0].identity.name,
        state.dwarves[0].identity.epithet,
    );
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode repeated-full-name save fixture"),
    )
    .expect("write repeated-full-name save fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    let want = format!("save reuses dwarf name {name:?} {epithet:?}");
    assert!(log.contains(&want), "unexpected full-name log: {log}");

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

#[test]
fn boundary_tick_save_is_logged_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.tick = u64::MAX - 1;
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode boundary-tick save fixture"),
    )
    .expect("write boundary-tick save fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    assert!(
        log.contains(
            "save tick 18446744073709551614 exceeds supported maximum 9223372036854775807"
        ),
        "unexpected boundary-tick log: {log}"
    );

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

#[test]
fn out_of_bounds_dwarf_save_is_logged_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.dwarves[0].pos.x = i32::MAX;
    state.dwarves[0].cooldown = 0;
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode out-of-bounds dwarf save fixture"),
    )
    .expect("write out-of-bounds dwarf save fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    assert!(
        log.contains("save dwarf 0 position 2147483647,65,25 is outside dims 128x128x32"),
        "unexpected out-of-bounds dwarf log: {log}"
    );

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

#[test]
fn out_of_bounds_dwarf_home_is_logged_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.dwarves[0].home.x = i32::MIN;
    state.dwarves[0].cooldown = 0;
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode out-of-bounds dwarf-home fixture"),
    )
    .expect("write out-of-bounds dwarf-home fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    // 13.11 re-pin (was y 64, the camp): a home is the dwarf's own spawn cell (#227).
    // 13.11 review P13 re-pin (was 65,25, his spawn cell): his home is his spot round the camp.
    assert!(
        log.contains("save dwarf 0 home -2147483648,50,19 is outside dims 128x128x32"),
        "unexpected out-of-bounds dwarf-home log: {log}"
    );

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

#[test]
fn out_of_bounds_designation_save_is_logged_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.designations.push((
        sim_core::Pos { x: -1, y: 0, z: 0 },
        sim_core::DesignationKind::Dig,
    ));
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode out-of-bounds designation fixture"),
    )
    .expect("write out-of-bounds designation fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    assert!(
        log.contains("save designation position -1,0,0 is outside dims 128x128x32"),
        "unexpected out-of-bounds designation log: {log}"
    );

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

#[test]
fn over_budget_designation_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.designations = (0..=4096)
        .map(|index| {
            (
                sim_core::Pos {
                    x: index % 128,
                    y: index / 128,
                    z: 0,
                },
                sim_core::DesignationKind::Dig,
            )
        })
        .collect();

    assert_save_is_rejected_without_stopping_ticks(
        state,
        "save has 4097 designations; limit is 4096",
    );
}

#[test]
fn over_budget_job_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.jobs = (0..=4096)
        .map(|index| sim_core::Job {
            id: sim_core::JobId(index),
            kind: sim_core::JobKind::Dig,
            target: sim_core::Pos {
                x: (index % 128) as i32,
                y: (index / 128) as i32,
                z: 0,
            },
            created_tick: 0,
            retry_after: 0,
        })
        .collect();
    state.next_job_id = 4097;

    assert_save_is_rejected_without_stopping_ticks(state, "save has 4097 jobs; limit is 4096");
}

#[test]
fn out_of_bounds_job_save_is_logged_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.jobs.push(sim_core::Job {
        id: sim_core::JobId(0),
        kind: sim_core::JobKind::Dig,
        target: sim_core::Pos { x: -1, y: 0, z: 0 },
        created_tick: 0,
        retry_after: 0,
    });
    state.next_job_id = 1;
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode out-of-bounds job fixture"),
    )
    .expect("write out-of-bounds job fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    assert!(
        log.contains("save job target -1,0,0 is outside dims 128x128x32"),
        "unexpected out-of-bounds job log: {log}"
    );

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

#[test]
fn out_of_bounds_item_save_is_logged_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.items.push((
        10,
        sim_core::Pos { x: 0, y: -1, z: 0 },
        sim_core::ItemKind::Stone,
        1,
    ));
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode out-of-bounds item fixture"),
    )
    .expect("write out-of-bounds item fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    assert!(
        log.contains("save item 10 position 0,-1,0 is outside dims 128x128x32"),
        "unexpected out-of-bounds item log: {log}"
    );

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

#[test]
fn duplicate_item_entity_id_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.items.push((
        state.dwarves[0].id,
        state.dwarves[0].pos,
        sim_core::ItemKind::Stone,
        1,
    ));

    assert_save_is_rejected_without_stopping_ticks(state, "save reuses entity id 0");
}

#[test]
fn duplicate_emitter_entity_id_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.emitters[0].0 = state.dwarves[0].id;

    assert_save_is_rejected_without_stopping_ticks(state, "save reuses entity id 0");
}

#[test]
fn emitter_id_at_next_id_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.emitters[0].0 = state.next_id;

    assert_save_is_rejected_without_stopping_ticks(
        state,
        "save next_id 10 does not exceed entity id 10",
    );
}

#[test]
fn item_id_at_next_id_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.items.push((
        state.next_id,
        state.dwarves[0].pos,
        sim_core::ItemKind::Stone,
        1,
    ));

    assert_save_is_rejected_without_stopping_ticks(
        state,
        "save next_id 10 does not exceed entity id 10",
    );
}

#[test]
fn exhausted_next_entity_id_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.next_id = u32::MAX;

    assert_save_is_rejected_without_stopping_ticks(state, "save next_id 4294967295 is exhausted");
}

#[test]
fn duplicate_job_id_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.jobs = vec![
        sim_core::Job {
            id: sim_core::JobId(0),
            kind: sim_core::JobKind::Dig,
            target: sim_core::Pos { x: 20, y: 20, z: 8 },
            created_tick: 0,
            retry_after: 0,
        },
        sim_core::Job {
            id: sim_core::JobId(0),
            kind: sim_core::JobKind::Channel,
            target: sim_core::Pos { x: 21, y: 20, z: 8 },
            created_tick: 0,
            retry_after: 0,
        },
    ];
    state.next_job_id = 1;

    assert_save_is_rejected_without_stopping_ticks(state, "save reuses job id 0");
}

#[test]
fn job_without_matching_designation_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.jobs.push(sim_core::Job {
        id: sim_core::JobId(0),
        kind: sim_core::JobKind::Dig,
        target: sim_core::Pos { x: 20, y: 20, z: 8 },
        created_tick: 0,
        retry_after: 0,
    });
    state.next_job_id = 1;

    assert_save_is_rejected_without_stopping_ticks(
        state,
        "save job 0 has no matching dig designation at 20,20,8",
    );
}

#[test]
fn job_with_mismatched_designation_kind_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    let target = sim_core::Pos { x: 20, y: 20, z: 8 };
    state
        .designations
        .push((target, sim_core::DesignationKind::Channel));
    state.jobs.push(sim_core::Job {
        id: sim_core::JobId(0),
        kind: sim_core::JobKind::Dig,
        target,
        created_tick: 0,
        retry_after: 0,
    });
    state.next_job_id = 1;

    assert_save_is_rejected_without_stopping_ticks(
        state,
        "save job 0 has no matching dig designation at 20,20,8",
    );
}

#[test]
fn duplicate_job_target_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    let target = sim_core::Pos { x: 20, y: 20, z: 8 };
    state.jobs = vec![
        sim_core::Job {
            id: sim_core::JobId(0),
            kind: sim_core::JobKind::Dig,
            target,
            created_tick: 0,
            retry_after: 0,
        },
        sim_core::Job {
            id: sim_core::JobId(1),
            kind: sim_core::JobKind::Channel,
            target,
            created_tick: 0,
            retry_after: 0,
        },
    ];
    state.next_job_id = 2;

    assert_save_is_rejected_without_stopping_ticks(state, "save reuses job target 20,20,8");
}

/// A save with `count` stones, all parked on dwarf zero's tile, and `next_id` moved past them.
fn save_with_items(count: u32) -> sim_core::SaveState {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    let pos = state.dwarves[0].pos;
    state.items = (0..count)
        .map(|index| (10 + index, pos, sim_core::ItemKind::Stone, 1))
        .collect();
    state.next_id = 10 + count;
    state
}

fn haul_job(id: u32, item: u32, target: sim_core::Pos) -> sim_core::Job {
    sim_core::Job {
        id: sim_core::JobId(id),
        kind: sim_core::JobKind::Haul { item },
        target,
        created_tick: 0,
        retry_after: 0,
    }
}

/// The positive half of the haul load rules: a haul job has no designation and never had one, so
/// the tile-job rules must not be applied to it. Without this the whole gauntlet could reject
/// every legitimate mid-haul save and only the rejection tests below would notice — they would
/// all still pass.
#[test]
fn a_mid_haul_save_loads_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    let mut state = save_with_items(1);
    let pos = state.dwarves[0].pos;
    state.jobs = vec![haul_job(0, 10, pos)];
    state.next_job_id = 1;
    state.dwarves[0].current_job = Some(0);
    state.dwarves[0].carrying = Some(10);
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode mid-haul save"),
    )
    .expect("write mid-haul save");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let _ = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let loaded = read_snapshot_after_load(&mut reader);

    assert!(loaded.items.iter().any(|item| item.id == 10));
    assert_eq!(loaded.tick, state.tick);
    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(first < second, "the loaded world stopped ticking");
}

#[test]
fn haul_job_naming_an_absent_item_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = save_with_items(1);
    let target = state.dwarves[0].pos;
    state.jobs = vec![haul_job(0, 99, target)];
    state.next_job_id = 1;

    assert_save_is_rejected_without_stopping_ticks(state, "save haul job 0 names missing item 99");
}

#[test]
fn two_haul_jobs_on_one_item_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = save_with_items(2);
    let target = state.dwarves[0].pos;
    state.jobs = vec![haul_job(0, 10, target), haul_job(1, 10, target)];
    state.next_job_id = 2;

    assert_save_is_rejected_without_stopping_ticks(state, "save reuses haul item 10");
}

/// Pins the LOG LINE, not an outcome bound: unique-by-item and item-exists already reject this
/// save, so what is asserted here is that the count complaint is the one that fires first. Raised
/// at 3.3's review, where this test read as stronger than it is.
#[test]
fn more_haul_jobs_than_items_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = save_with_items(1);
    let target = state.dwarves[0].pos;
    state.jobs = vec![haul_job(0, 10, target), haul_job(1, 11, target)];
    state.next_job_id = 2;

    assert_save_is_rejected_without_stopping_ticks(
        state,
        "save has 2 haul jobs; limit is 1 item(s)",
    );
}

#[test]
fn dwarf_carrying_an_absent_item_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.dwarves[0].carrying = Some(99);

    assert_save_is_rejected_without_stopping_ticks(state, "save dwarf 0 carries missing item 99");
}

#[test]
fn two_dwarves_carrying_one_item_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = save_with_items(1);
    let target = state.dwarves[0].pos;
    state.jobs = vec![haul_job(0, 10, target)];
    state.next_job_id = 1;
    state.dwarves[0].carrying = Some(10);
    state.dwarves[0].current_job = Some(0);
    // No claim of its own: `save job 0 has multiple claimants` would otherwise fire first and
    // this test would prove that rule instead of this one.
    state.dwarves[1].carrying = Some(10);

    assert_save_is_rejected_without_stopping_ticks(state, "save item 10 has multiple carriers");
}

#[test]
fn carrying_dwarf_without_the_matching_haul_job_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = save_with_items(1);
    let target = state.dwarves[0].pos;
    state.jobs = vec![haul_job(0, 10, target)];
    state.next_job_id = 1;
    state.dwarves[0].carrying = Some(10);

    assert_save_is_rejected_without_stopping_ticks(
        state,
        "save dwarf 0 carries item 10 without holding its haul job",
    );
}

/// 12.11 review run 1: a save of DEFAULT_SEED in which a miner holds his channel job and carries
/// the stone that lay on its target aside (a `clearing` naming it, no haul job). Returns the save,
/// the carrier's index in `dwarves`, and the stone.
fn mid_clear_save() -> (sim_core::SaveState, usize, u32) {
    let mut state =
        sim_core::World::generate(sim_core::DEFAULT_SEED, sim_core::Dims::DEFAULT).to_save();
    let site = sim_core::Pos { x: 61, y: 62, z: 9 };
    let stone = state.next_id;
    state.next_id += 1;
    state
        .items
        .push((stone, site, sim_core::ItemKind::Stone, 1));
    let mut world = sim_core::World::from_save(state);
    world.apply_command(sim_core::SimCommand::Designate {
        kind: sim_core::DesignationKind::Channel,
        rect: sim_core::Rect {
            min: site,
            max: site,
        },
    });
    while !world
        .carrying()
        .iter()
        .any(|(_, item)| *item == Some(stone))
    {
        assert!(
            world.tick() < 500,
            "no miner lifted the stone within 500 ticks"
        );
        world.step();
    }
    let state = world.to_save();
    let carrier = state
        .dwarves
        .iter()
        .position(|dwarf| dwarf.carrying == Some(stone))
        .expect("the carrier is saved");
    assert_eq!(
        state.dwarves[carrier].clearing.map(|clear| clear.item),
        Some(stone),
        "the carrier is saved clearing the stone"
    );
    (state, carrier, stone)
}

#[test]
fn a_clearing_save_whose_carrier_is_a_hauler_is_logged_and_the_daemon_keeps_ticking() {
    let (mut state, carrier, stone) = mid_clear_save();
    state.dwarves[carrier].profession = sim_core::Profession::Hauler;
    let id = state.dwarves[carrier].id;

    assert_save_is_rejected_without_stopping_ticks(
        state,
        &format!(
            "save dwarf {id} clears item {stone} without holding a miner's dig or channel job"
        ),
    );
}

#[test]
fn a_clearing_save_whose_miner_holds_a_cut_job_is_logged_and_the_daemon_keeps_ticking() {
    let (mut state, carrier, stone) = mid_clear_save();
    let job = state.dwarves[carrier]
        .current_job
        .expect("the carrier holds his channel");
    state
        .jobs
        .iter_mut()
        .find(|held| held.id.0 == job)
        .expect("the channel job is saved")
        .kind = sim_core::JobKind::Cut;
    let id = state.dwarves[carrier].id;

    assert_save_is_rejected_without_stopping_ticks(
        state,
        &format!(
            "save dwarf {id} clears item {stone} without holding a miner's dig or channel job"
        ),
    );
}

#[test]
fn a_clearing_save_carrying_another_stone_than_it_clears_is_logged_and_the_daemon_keeps_ticking() {
    let (mut state, carrier, stone) = mid_clear_save();
    let other = state.next_id;
    state.next_id += 1;
    state.items.push((
        other,
        state.dwarves[carrier].pos,
        sim_core::ItemKind::Stone,
        1,
    ));
    state.dwarves[carrier]
        .clearing
        .as_mut()
        .expect("clearing")
        .item = other;
    let id = state.dwarves[carrier].id;

    assert_save_is_rejected_without_stopping_ticks(
        state,
        &format!("save dwarf {id} carries item {stone} without holding its haul job"),
    );
}

/// D6: one holder per item. A hauler holding the haul job of the stone a clearing miner carries is
/// the two-holders state the lift's `release_claim` exists to prevent.
#[test]
fn a_clearing_save_whose_stone_has_a_held_haul_job_is_logged_and_the_daemon_keeps_ticking() {
    let (mut state, carrier, stone) = mid_clear_save();
    let hauler = state
        .dwarves
        .iter()
        .position(|dwarf| {
            dwarf.profession == sim_core::Profession::Hauler && dwarf.current_job.is_none()
        })
        .expect("an idle hauler");
    let job = state.next_job_id;
    state.next_job_id += 1;
    state
        .jobs
        .push(haul_job(job, stone, state.dwarves[carrier].pos));
    state.dwarves[hauler].current_job = Some(job);
    // 13.11 Amendment 1 re-pin: the idle hauler was caught mid-stroll, and a job holder's idle is a
    // wander spell (a job ends any other), so the save fails on the haul job, not on his stroll.
    state.dwarves[hauler].idle = sim_core::Idle::Wander { until: u64::MAX };
    let id = state.dwarves[carrier].id;

    assert_save_is_rejected_without_stopping_ticks(
        state,
        &format!(
            "save item {stone} is carried aside by dwarf {id} while another holds its haul job"
        ),
    );
}

#[test]
fn job_id_at_next_job_id_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.jobs = vec![sim_core::Job {
        id: sim_core::JobId(1),
        kind: sim_core::JobKind::Dig,
        target: sim_core::Pos { x: 20, y: 20, z: 8 },
        created_tick: 0,
        retry_after: 0,
    }];
    state.next_job_id = 1;

    assert_save_is_rejected_without_stopping_ticks(
        state,
        "save next_job_id 1 does not exceed job id 1",
    );
}

#[test]
fn exhausted_next_job_id_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.next_job_id = u32::MAX;

    assert_save_is_rejected_without_stopping_ticks(
        state,
        "save next_job_id 4294967295 is exhausted",
    );
}

#[test]
fn missing_claimed_job_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.dwarves[0].current_job = Some(99);

    assert_save_is_rejected_without_stopping_ticks(state, "save dwarf 0 claims missing job 99");
}

#[test]
fn multiply_claimed_job_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.jobs.push(sim_core::Job {
        id: sim_core::JobId(0),
        kind: sim_core::JobKind::Dig,
        target: sim_core::Pos { x: 20, y: 20, z: 8 },
        created_tick: 0,
        retry_after: 0,
    });
    state.next_job_id = 1;
    state.dwarves[0].current_job = Some(0);
    state.dwarves[1].current_job = Some(0);

    assert_save_is_rejected_without_stopping_ticks(state, "save job 0 has multiple claimants");
}

#[test]
fn overflowing_work_progress_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.jobs.push(sim_core::Job {
        id: sim_core::JobId(0),
        kind: sim_core::JobKind::Dig,
        target: sim_core::Pos { x: 20, y: 20, z: 8 },
        created_tick: 0,
        retry_after: 0,
    });
    state.next_job_id = 1;
    state.dwarves[0].current_job = Some(0);
    state.dwarves[0].work_progress = u32::MAX;

    assert_save_is_rejected_without_stopping_ticks(
        state,
        "save dwarf 0 work progress 4294967295 exceeds 50",
    );
}

/// A default world with forage marks on its two nearest plants, stepped until a forage job
/// stands, so its save holds plants, forage marks and a Forage job (and no item).
fn forage_save() -> sim_core::SaveState {
    let state = forage_world().to_save();
    assert!(state.plants.len() > 1);
    assert_eq!(state.designations.len(), 2);
    assert!(state.items.is_empty(), "the fixture holds no item");
    state
}

/// `forage_save`'s world, before it is saved.
fn forage_world() -> sim_core::World {
    let mut world = sim_core::World::generate(sim_core::DEFAULT_SEED, sim_core::Dims::DEFAULT);
    let camp = world.camp_origin();
    let mut plants: Vec<_> = world.plants().into_iter().map(|(pos, _)| pos).collect();
    plants.sort_by_key(|pos| ((pos.x - camp.x).abs() + (pos.y - camp.y).abs(), *pos));
    for pos in &plants[..2] {
        assert_eq!(
            world.apply_command(sim_core::SimCommand::Designate {
                kind: sim_core::DesignationKind::Forage,
                rect: sim_core::Rect {
                    min: *pos,
                    max: *pos,
                },
            }),
            None
        );
    }
    while !world
        .jobs()
        .iter()
        .any(|job| job.kind == sim_core::JobKind::Forage)
    {
        assert!(world.tick() < 100, "no forage job ever stood");
        world.step();
    }
    world
}

/// 13.10: a save the SIM wrote with a meal under way: hunger on, a one-cell pile beside the camp,
/// and dwarf 0 hungry while the rest are fed. With `stored` the pile holds a berries item of 2 and
/// he eats there (`Eat`); without it he eats a bush (`EatPlant`). Stepped until he holds it.
fn meal_save(stored: bool) -> (sim_core::SaveState, sim_core::Job) {
    let mut world =
        sim_core::World::generate(sim_core::DEFAULT_SEED, sim_core::Dims::DEFAULT).with_hunger();
    let tile = sim_core::Pos { x: 66, y: 64, z: 9 };
    assert_eq!(
        world.apply_command(sim_core::SimCommand::PlaceStockpile {
            rect: sim_core::Rect {
                min: tile,
                max: tile
            },
        }),
        None
    );
    let mut save = world.to_save();
    if stored {
        save.items
            .push((save.next_id, tile, sim_core::ItemKind::Berries, 2));
        save.next_id += 1;
    }
    for dwarf in &mut save.dwarves {
        dwarf.hunger = if dwarf.id == 0 { sim_core::EAT_AT } else { 0 };
    }
    world = sim_core::World::from_save(save);
    let meal = |world: &sim_core::World| {
        let held = world.claims().into_iter().find(|(id, _)| id.0 == 0)?.1?;
        world.jobs().into_iter().find(|job| {
            job.id == held
                && matches!(
                    job.kind,
                    sim_core::JobKind::Eat { .. } | sim_core::JobKind::EatPlant
                )
        })
    };
    while meal(&world).is_none() {
        assert!(world.tick() < 40, "dwarf 0 took no meal");
        world.step();
    }
    let job = meal(&world).expect("a meal");
    assert_eq!(
        matches!(job.kind, sim_core::JobKind::Eat { .. }),
        stored,
        "{job:?}"
    );
    (world.to_save(), job)
}

/// 13.10 AC 6, positive control: the live Load takes a sim-written save with each kind of meal
/// under way.
#[test]
fn the_live_load_takes_a_save_holding_a_meal_of_either_kind() {
    for stored in [true, false] {
        let daemon = Daemon::spawn();
        let (state, _) = meal_save(stored);
        fs::write(
            daemon.save_path(),
            serde_json::to_vec(&state).expect("encode meal save"),
        )
        .expect("write meal save");
        let stream = daemon.connect();
        let mut writer = stream.try_clone().expect("client write half must clone");
        let mut reader = BufReader::new(stream);
        let _ = read_snapshot(&mut reader);
        send_literal(&mut writer, b"{\"type\":\"load\"}\n");
        let loaded = read_snapshot_after_load(&mut reader);
        assert_eq!(loaded.tick, state.tick);
    }
}

/// 13.10 AC 6: a meal nobody holds is refused.
#[test]
fn a_meal_nobody_holds_save_is_logged_and_the_daemon_keeps_ticking() {
    let (mut state, job) = meal_save(true);
    state.dwarves[0].current_job = None;
    state.dwarves[0].work_progress = 0;
    state.dwarves[0].path.clear();
    assert_save_is_rejected_without_stopping_ticks(
        state,
        &format!("save meal job {} is held by no dwarf", job.id.0),
    );
}

/// 13.10 AC 6: a meal of an item that is not a stored berries item is refused: off the pile, or
/// not berries.
#[test]
fn a_meal_of_no_stored_berries_save_is_logged_and_the_daemon_keeps_ticking() {
    let (state, job) = meal_save(true);
    let sim_core::JobKind::Eat { item } = job.kind else {
        unreachable!("a stored meal")
    };
    let cause = format!(
        "save eat job {} names item {item}, not a stored berries item",
        job.id.0
    );
    let mut off_pile = state.clone();
    off_pile.zones.clear();
    assert_save_is_rejected_without_stopping_ticks(off_pile, &cause);
    let mut stone = state;
    let entry = stone
        .items
        .iter_mut()
        .find(|(id, ..)| *id == item)
        .expect("the meal's item");
    entry.2 = sim_core::ItemKind::Stone;
    entry.3 = 1;
    assert_save_is_rejected_without_stopping_ticks(stone, &cause);
}

/// 13.10 seat amendment: a save the SIM wrote with a miserable dwarf eating berries that lie
/// loose: hunger on, no stockpile, no plant, dwarf 0 miserable and the rest fed.
fn loose_meal_save() -> (sim_core::SaveState, sim_core::Job, u32) {
    let world =
        sim_core::World::generate(sim_core::DEFAULT_SEED, sim_core::Dims::DEFAULT).with_hunger();
    let mut save = world.to_save();
    let item = save.next_id;
    let tile = sim_core::Pos { x: 66, y: 64, z: 9 };
    save.items
        .push((item, tile, sim_core::ItemKind::Berries, 2));
    save.next_id += 1;
    save.plants.clear();
    for dwarf in &mut save.dwarves {
        dwarf.hunger = if dwarf.id == 0 {
            sim_core::MISERABLE_AT
        } else {
            0
        };
    }
    let mut world = sim_core::World::from_save(save);
    let meal = |world: &sim_core::World| {
        let held = world.claims().into_iter().find(|(id, _)| id.0 == 0)?.1?;
        world
            .jobs()
            .into_iter()
            .find(|job| job.id == held && job.kind == sim_core::JobKind::Eat { item })
    };
    while meal(&world).is_none() {
        assert!(world.tick() < 40, "dwarf 0 took no loose meal");
        world.step();
    }
    let job = meal(&world).expect("a meal");
    (world.to_save(), job, item)
}

/// 13.10 seat amendment, positive control: the live Load takes a sim-written save with a
/// miserable dwarf's meal of loose berries under way.
#[test]
fn the_live_load_takes_a_save_holding_a_miserable_dwarfs_loose_meal() {
    let daemon = Daemon::spawn();
    let (state, ..) = loose_meal_save();
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode meal save"),
    )
    .expect("write meal save");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let _ = read_snapshot(&mut reader);
    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let loaded = read_snapshot_after_load(&mut reader);
    assert_eq!(loaded.tick, state.tick);
}

/// 13.10 seat amendment: the same loose meal is refused when its eater is hungry but not
/// miserable, and when a haul job names the eaten item too.
#[test]
fn a_loose_meal_of_a_merely_hungry_dwarf_or_a_hauled_item_save_is_logged_and_the_daemon_keeps_ticking()
 {
    let (state, job, item) = loose_meal_save();
    let mut hungry = state.clone();
    hungry.dwarves[0].hunger = sim_core::MISERABLE_AT - 1;
    assert_save_is_rejected_without_stopping_ticks(
        hungry,
        &format!(
            "save eat job {} names item {item}, not a stored berries item",
            job.id.0
        ),
    );
    let mut hauled = state;
    hauled.jobs.push(sim_core::Job {
        id: sim_core::JobId(hauled.next_job_id),
        kind: sim_core::JobKind::Haul { item },
        ..job
    });
    hauled.next_job_id += 1;
    assert_save_is_rejected_without_stopping_ticks(
        hauled,
        &format!("save item {item} has both an eat job and a haul job"),
    );
}

/// 13.10 AC 6: two meals on one item, or two on one bush, are refused.
#[test]
fn two_meals_on_one_item_or_bush_save_is_logged_and_the_daemon_keeps_ticking() {
    for stored in [true, false] {
        let (mut state, job) = meal_save(stored);
        let twin = sim_core::Job {
            id: sim_core::JobId(state.next_job_id),
            ..job
        };
        state.next_job_id += 1;
        state.jobs.push(twin);
        state.dwarves[1].current_job = Some(twin.id.0);
        let cause = match job.kind {
            sim_core::JobKind::Eat { item } => format!("save has two eat jobs on item {item}"),
            _ => format!(
                "save reuses job target {},{},{}",
                job.target.x, job.target.y, job.target.z
            ),
        };
        assert_save_is_rejected_without_stopping_ticks(state, &cause);
    }
}

/// 13.10 AC 6: a bush meal over no ripe plant, or over a bush that has a forage job, is refused.
#[test]
fn a_bush_meal_over_no_ripe_plant_or_a_forage_job_save_is_logged_and_the_daemon_keeps_ticking() {
    let (state, job) = meal_save(false);
    let target = job.target;
    let mut growing = state.clone();
    growing
        .plants
        .iter_mut()
        .find(|(pos, _)| *pos == target)
        .expect("the meal's bush")
        .1 = state.tick + 100;
    assert_save_is_rejected_without_stopping_ticks(
        growing,
        &format!(
            "save eat-plant job {} has no ripe plant at {},{},{}",
            job.id.0, target.x, target.y, target.z
        ),
    );
    let mut foraged = state;
    foraged
        .designations
        .push((target, sim_core::DesignationKind::Forage));
    foraged.jobs.push(sim_core::Job {
        id: sim_core::JobId(foraged.next_job_id),
        kind: sim_core::JobKind::Forage,
        ..job
    });
    foraged.next_job_id += 1;
    assert_save_is_rejected_without_stopping_ticks(
        foraged,
        &format!(
            "save reuses job target {},{},{}",
            target.x, target.y, target.z
        ),
    );
}

/// 13.10 AC 6: a dwarf with hunger on a world with hunger off is refused.
#[test]
fn hunger_on_a_world_with_hunger_off_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.dwarves[0].hunger = 1;
    assert_save_is_rejected_without_stopping_ticks(
        state,
        "save dwarf 0 has hunger 1 on a world with hunger off",
    );
}

/// 13.10 review: a meal on a world with hunger off is refused, of either kind. The fixture is a
/// sim-written mid-meal save turned off with every hunger at 0, which loaded before and was then
/// eaten with no meal counted; `the_live_load_takes_a_save_holding_a_meal_of_either_kind` is its
/// positive control.
#[test]
fn a_meal_on_a_world_with_hunger_off_save_is_logged_and_the_daemon_keeps_ticking() {
    for stored in [true, false] {
        let (mut state, job) = meal_save(stored);
        state.hunger = false;
        for dwarf in &mut state.dwarves {
            dwarf.hunger = 0;
        }
        assert_save_is_rejected_without_stopping_ticks(
            state,
            &format!("save meal job {} on a world with hunger off", job.id.0),
        );
    }
}

/// 13.9 AC 8, positive control (13.6 #226's lesson: the validator can be tighter than the sim):
/// the live Load takes a save holding plants, forage marks and a Forage job, and no item.
#[test]
fn the_live_load_takes_a_save_holding_a_forage_job() {
    let daemon = Daemon::spawn();
    let state = forage_save();
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode forage save fixture"),
    )
    .expect("write forage save fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let _ = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let loaded = read_snapshot_after_load(&mut reader);
    assert_eq!(loaded.tick, state.tick);
}

#[test]
fn out_of_bounds_plant_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = forage_save();
    state.plants.push((sim_core::Pos { x: -1, y: 0, z: 1 }, 0));

    assert_save_is_rejected_without_stopping_ticks(
        state,
        "save plant position -1,0,1 is outside dims",
    );
}

#[test]
fn a_forage_job_over_no_plant_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = forage_save();
    let target = state
        .jobs
        .iter()
        .find(|job| job.kind == sim_core::JobKind::Forage)
        .expect("a forage job")
        .target;
    state.plants.retain(|(pos, _)| *pos != target);
    // A channel took the cell's mark (the sim allows it), so only the JOB lacks its plant; a
    // forage mark there would be refused first, as a mark over no plant.
    state
        .designations
        .iter_mut()
        .find(|(pos, _)| *pos == target)
        .expect("the job's mark")
        .1 = sim_core::DesignationKind::Channel;

    assert_save_is_rejected_without_stopping_ticks(
        state,
        &format!("has no plant at {},{},{}", target.x, target.y, target.z),
    );
}

#[test]
fn a_forage_job_over_no_forage_mark_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = forage_save();
    let target = state
        .jobs
        .iter()
        .find(|job| job.kind == sim_core::JobKind::Forage)
        .expect("a forage job")
        .target;
    // Gone, and then a mark of another kind in its place: both are refused by name.
    state.designations.retain(|(pos, _)| *pos != target);
    assert_save_is_rejected_without_stopping_ticks(
        state.clone(),
        &format!(
            "has no forage or channel mark at {},{},{}",
            target.x, target.y, target.z
        ),
    );
    state
        .designations
        .push((target, sim_core::DesignationKind::Cut));
    assert_save_is_rejected_without_stopping_ticks(
        state,
        &format!(
            "has no forage or channel mark at {},{},{}",
            target.x, target.y, target.z
        ),
    );
}

#[test]
fn a_reused_forage_target_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = forage_save();
    let mut twin = *state
        .jobs
        .iter()
        .find(|job| job.kind == sim_core::JobKind::Forage)
        .expect("a forage job");
    let target = twin.target;
    twin.id = sim_core::JobId(state.next_job_id);
    state.next_job_id += 1;
    state.jobs.push(twin);

    assert_save_is_rejected_without_stopping_ticks(
        state,
        &format!(
            "save reuses job target {},{},{}",
            target.x, target.y, target.z
        ),
    );
}

/// Loads `state` through the live `Load`, which must take it.
fn assert_live_load_takes(state: &sim_core::SaveState) {
    let daemon = Daemon::spawn();
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(state).expect("encode save fixture"),
    )
    .expect("write save fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let _ = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let loaded = read_snapshot_after_load(&mut reader);
    assert_eq!(loaded.tick, state.tick);
}

/// 13.9 #244: a save the SIM wrote mid-trip. Dwarf 0, a hauler, has picked at least one of three
/// marked bushes in reach of each other, so he carries a berries load and already holds the
/// Forage job of his next bush. Returns the save and that dwarf's index in `dwarves`.
fn mid_trip_save() -> (sim_core::SaveState, usize) {
    let mut world = sim_core::World::generate(sim_core::DEFAULT_SEED, sim_core::Dims::DEFAULT);
    let camp = world.camp_origin();
    let mut plants: Vec<_> = world.plants().into_iter().map(|(pos, _)| pos).collect();
    plants.sort_by_key(|pos| ((pos.x - camp.x).abs() + (pos.y - camp.y).abs(), *pos));
    let near = |a: &sim_core::Pos, b: &sim_core::Pos| {
        a.x.abs_diff(b.x) + a.y.abs_diff(b.y) + a.z.abs_diff(b.z) <= 8
    };
    let group: Vec<_> = plants
        .iter()
        .find_map(|first| {
            let group: Vec<_> = plants
                .iter()
                .filter(|other| near(first, other))
                .copied()
                .take(3)
                .collect();
            (group.len() == 3 && group.iter().all(|a| group.iter().all(|b| near(a, b))))
                .then_some(group)
        })
        .expect("three bushes in reach of each other");
    // Dwarf 0 is the only hauler, so no other hauler takes the trip's next bush.
    for (index, (dwarf, ..)) in world.dwarves().into_iter().enumerate() {
        let profession = if index == 0 {
            sim_core::Profession::Hauler
        } else {
            sim_core::Profession::Miner
        };
        assert_eq!(
            world.apply_command(sim_core::SimCommand::SetProfession { dwarf, profession }),
            None
        );
    }
    for pos in &group {
        assert_eq!(
            world.apply_command(sim_core::SimCommand::Designate {
                kind: sim_core::DesignationKind::Forage,
                rect: sim_core::Rect {
                    min: *pos,
                    max: *pos,
                },
            }),
            None
        );
    }
    let mid_trip = |world: &sim_core::World| {
        let forage: std::collections::BTreeSet<_> = world
            .jobs()
            .into_iter()
            .filter(|job| job.kind == sim_core::JobKind::Forage)
            .map(|job| job.id)
            .collect();
        let claims: std::collections::BTreeMap<_, _> = world.claims().into_iter().collect();
        world.carrying().into_iter().any(|(dwarf, item)| {
            item.is_some() && claims[&dwarf].is_some_and(|job| forage.contains(&job))
        })
    };
    while !mid_trip(&world) {
        assert!(
            world.tick() < 3_000,
            "the hauler never carried and held a forage"
        );
        world.step();
    }
    let state = world.to_save();
    let index = state
        .dwarves
        .iter()
        .position(|dwarf| dwarf.carrying.is_some() && dwarf.current_job.is_some())
        .expect("the mid-trip dwarf");
    let item = state.dwarves[index].carrying.expect("carrying");
    assert!(
        state
            .items
            .iter()
            .any(|(id, _, kind, _)| *id == item && *kind == sim_core::ItemKind::Berries),
        "the load is berries"
    );
    (state, index)
}

/// 13.9 #244, the side the fix was written for: simd takes the mid-trip save the sim wrote.
#[test]
fn the_live_load_takes_a_save_the_sim_wrote_mid_forage_trip() {
    let (state, _) = mid_trip_save();
    assert_live_load_takes(&state);
}

/// 13.9 #244, the other side: a forage trip excuses only a BERRIES load, only one no haul job
/// names, and only while its carrier holds a Forage job. Otherwise the old refusal stands.
#[test]
fn a_forage_trip_carrying_stone_or_a_hauled_load_save_is_logged_and_the_daemon_keeps_ticking() {
    let (state, index) = mid_trip_save();
    let dwarf = state.dwarves[index].id;
    let item = state.dwarves[index].carrying.expect("carrying");
    let expected = format!("save dwarf {dwarf} carries item {item} without holding its haul job");

    let mut stone = state.clone();
    stone
        .items
        .iter_mut()
        .find(|(id, ..)| *id == item)
        .expect("the load")
        .2 = sim_core::ItemKind::Tetrahedrite;
    stone
        .items
        .iter_mut()
        .find(|(id, ..)| *id == item)
        .expect("the load")
        .3 = 1;
    assert_save_is_rejected_without_stopping_ticks(stone, &expected);

    // Round 2 (rework): the berries carrier holds no job at all.
    let mut jobless = state.clone();
    jobless.dwarves[index].current_job = None;
    assert_save_is_rejected_without_stopping_ticks(jobless, &expected);

    // Round 2 (rework): the berries carrier holds a non-Forage job, the haul of a loose stone.
    let mut other_job = state.clone();
    let stone_id = other_job.next_id;
    other_job.next_id += 1;
    let at = other_job.dwarves[index].pos;
    other_job
        .items
        .push((stone_id, at, sim_core::ItemKind::Tetrahedrite, 1));
    let haul = other_job.next_job_id;
    other_job.next_job_id += 1;
    other_job.jobs.push(sim_core::Job {
        id: sim_core::JobId(haul),
        kind: sim_core::JobKind::Haul { item: stone_id },
        target: at,
        created_tick: other_job.tick,
        retry_after: 0,
    });
    other_job.dwarves[index].current_job = Some(haul);
    assert_save_is_rejected_without_stopping_ticks(other_job, &expected);

    let mut hauled = state;
    hauled.jobs.push(sim_core::Job {
        id: sim_core::JobId(hauled.next_job_id),
        kind: sim_core::JobKind::Haul { item },
        target: hauled.dwarves[index].pos,
        created_tick: hauled.tick,
        retry_after: 0,
    });
    hauled.next_job_id += 1;
    assert_save_is_rejected_without_stopping_ticks(hauled, &expected);
}

/// 13.9 review (MED): the sim lets a channel mark take a bush cell whose Forage job stands, and the
/// job stays (`remove_forage_mark` keeps the channel). simd takes the save the sim wrote.
#[test]
fn the_live_load_takes_a_save_with_a_channel_marked_over_a_standing_forage_job() {
    let mut world = forage_world();
    let target = world
        .jobs()
        .into_iter()
        .find(|job| job.kind == sim_core::JobKind::Forage)
        .expect("a forage job")
        .target;
    assert_eq!(
        world.apply_command(sim_core::SimCommand::Designate {
            kind: sim_core::DesignationKind::Channel,
            rect: sim_core::Rect {
                min: target,
                max: target,
            },
        }),
        None
    );
    let state = world.to_save();
    assert!(
        state
            .designations
            .contains(&(target, sim_core::DesignationKind::Channel)),
        "the channel took the bush's cell"
    );
    assert!(
        state
            .jobs
            .iter()
            .any(|job| job.kind == sim_core::JobKind::Forage && job.target == target),
        "the forage job stands under the channel"
    );
    assert_live_load_takes(&state);
}

#[test]
fn a_reused_plant_cell_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = forage_save();
    let (pos, ripe_at) = state.plants[0];
    state.plants.push((pos, ripe_at + 1));

    assert_save_is_rejected_without_stopping_ticks(
        state,
        &format!("save reuses plant cell {},{},{}", pos.x, pos.y, pos.z),
    );
}

#[test]
fn a_forage_mark_over_no_plant_save_is_logged_and_the_daemon_keeps_ticking() {
    let mut state = forage_save();
    let mark = state.designations[0].0;
    state.plants.retain(|(pos, _)| *pos != mark);
    // Round 2 (rework): drop the mark's job and its claim too, so the plantless MARK is the only
    // thing left to refuse (the job arm's own no-plant check would otherwise refuse it first).
    let dropped: Vec<_> = state
        .jobs
        .iter()
        .filter(|job| job.target == mark)
        .map(|job| job.id.0)
        .collect();
    state.jobs.retain(|job| job.target != mark);
    for dwarf in &mut state.dwarves {
        if dwarf.current_job.is_some_and(|job| dropped.contains(&job)) {
            dwarf.current_job = None;
            dwarf.work_progress = 0;
        }
    }

    assert_save_is_rejected_without_stopping_ticks(
        state,
        &format!(
            "save forage mark at {},{},{} has no plant",
            mark.x, mark.y, mark.z
        ),
    );
}

/// 13.9 AC 8 (amended): one stone-or-berries save, so the count is the only thing that differs.
fn counted_item_save(kind: sim_core::ItemKind, count: u32) -> sim_core::SaveState {
    let mut state = save_with_items(1);
    state.items[0].2 = kind;
    state.items[0].3 = count;
    state
}

/// Positive control for the three count refusals: a full trip's load of berries loads, so none of
/// the refusals below is the validator being tighter than the sim.
#[test]
fn the_live_load_takes_a_berries_load_of_a_full_trip() {
    let daemon = Daemon::spawn();
    let state = counted_item_save(sim_core::ItemKind::Berries, sim_core::FORAGE_TRIP_BUSHES);
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode berries save fixture"),
    )
    .expect("write berries save fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let _ = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let loaded = read_snapshot_after_load(&mut reader);
    assert_eq!(loaded.tick, state.tick);
}

#[test]
fn an_item_count_of_zero_save_is_logged_and_the_daemon_keeps_ticking() {
    assert_save_is_rejected_without_stopping_ticks(
        counted_item_save(sim_core::ItemKind::Berries, 0),
        "save item 10 has a count of 0",
    );
}

#[test]
fn a_stone_with_a_count_save_is_logged_and_the_daemon_keeps_ticking() {
    assert_save_is_rejected_without_stopping_ticks(
        counted_item_save(sim_core::ItemKind::Stone, 2),
        "save item 10 is not berries but has a count of 2",
    );
}

#[test]
fn a_berries_count_over_a_trip_save_is_logged_and_the_daemon_keeps_ticking() {
    assert_save_is_rejected_without_stopping_ticks(
        counted_item_save(
            sim_core::ItemKind::Berries,
            sim_core::FORAGE_TRIP_BUSHES + 1,
        ),
        &format!(
            "save item 10 has a count of {}; a trip carries at most {}",
            sim_core::FORAGE_TRIP_BUSHES + 1,
            sim_core::FORAGE_TRIP_BUSHES
        ),
    );
}

/// 13.9 AC 8 (amended): an item saved without its count is refused at decode.
#[test]
fn a_save_with_an_uncounted_item_is_logged_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    let state = counted_item_save(sim_core::ItemKind::Berries, 2);
    let mut value = serde_json::to_value(&state).expect("encode save fixture");
    assert!(
        serde_json::from_value::<sim_core::SaveState>(value.clone()).is_ok(),
        "positive control: the counted save must decode"
    );
    for item in value["items"].as_array_mut().expect("items array") {
        item.as_array_mut().unwrap().pop();
    }
    assert!(serde_json::from_value::<sim_core::SaveState>(value.clone()).is_err());
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&value).expect("encode uncounted save fixture"),
    )
    .expect("write uncounted save fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    assert!(
        log.contains("could not decode frostvein.save"),
        "unexpected uncounted save log: {log}"
    );

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

#[test]
fn out_of_bounds_zone_save_is_logged_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    state.zones.push(sim_core::Pos {
        x: i32::MAX,
        y: 0,
        z: 0,
    });
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode out-of-bounds zone fixture"),
    )
    .expect("write out-of-bounds zone fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    assert!(
        log.contains("save zone position 2147483647,0,0 is outside dims 128x128x32"),
        "unexpected out-of-bounds zone log: {log}"
    );

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

#[test]
fn oversized_save_is_logged_and_the_daemon_keeps_ticking() {
    // Tracks `MAX_SAVE_BYTES`, raised from 16 MB to 64 MB at story 3.1's review because a legal
    // whole-world designation encodes to ~23.2 MB and made the world unsaveable. If this fixture
    // drifts below the real cap the test stops exercising the refusal and silently checks the
    // JSON decoder instead — which is exactly how it failed when the cap moved.
    const OVERSIZED: usize = 64 * 1024 * 1024 + 1;

    let daemon = Daemon::spawn();
    fs::write(daemon.save_path(), vec![b' '; OVERSIZED]).expect("write oversized save fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    assert!(
        log.contains("save exceeds 67108864-byte limit"),
        "unexpected oversized-save log: {log}"
    );

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

#[test]
fn unwritable_save_is_logged_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    fs::create_dir(daemon.dir.join("frostvein.save.tmp"))
        .expect("make the temporary save path unwritable as a file");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"save\"}\n");
    let log = daemon.next_log();
    assert!(
        log.starts_with("could not save frostvein.save:"),
        "unexpected save error log: {log}"
    );

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

#[test]
fn quit_exits_the_daemon_cleanly() {
    let mut daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let _ = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"quit\"}\n");
    assert_eq!(daemon.next_log(), "shutting down on client quit");
    let status = daemon.wait_for_exit();
    assert!(status.success(), "simd exited with {status}");

    let deadline = Instant::now() + IO_TIMEOUT;
    let mut buffer = [0u8; 8192];
    loop {
        match reader.read(&mut buffer).expect("read client socket to EOF") {
            0 => break,
            _ if Instant::now() < deadline => {}
            _ => panic!("client socket did not reach EOF within {IO_TIMEOUT:?}"),
        }
    }
}

#[test]
fn streams_three_strictly_increasing_deltas() {
    let daemon = Daemon::spawn();
    let mut reader = BufReader::new(daemon.connect());

    let snapshot = read_snapshot(&mut reader);
    assert_eq!(snapshot.tiles.len(), 524_288);
    assert_eq!(snapshot.entities.len(), 10);

    let ticks = [
        read_delta(&mut reader).tick,
        read_delta(&mut reader).tick,
        read_delta(&mut reader).tick,
    ];
    assert_eq!(
        ticks,
        [snapshot.tick + 1, snapshot.tick + 2, snapshot.tick + 3]
    );
}

#[test]
fn paused_daemon_freezes_tick_and_entities_then_resumes() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);

    let _ = read_snapshot(&mut reader);
    let _ = read_delta(&mut reader);
    let normal_started = Instant::now();
    for _ in 0..9 {
        let _ = read_delta(&mut reader);
    }
    let normal_span = normal_started.elapsed();
    send_speed(&mut writer, protocol::Speed::Paused);

    let first_paused = read_delta_with_speed(&mut reader, protocol::Speed::Paused);
    let paused_started = Instant::now();
    let mut updates = vec![first_paused];
    updates.extend((1..10).map(|_| read_delta(&mut reader)));
    let paused_span = paused_started.elapsed();
    let frozen_tick = updates[0].tick;
    let frozen_positions: Vec<_> = updates[0]
        .entities
        .iter()
        .map(|entity| (entity.id, entity.pos))
        .collect();
    assert!(
        updates
            .iter()
            .all(|update| update.speed == protocol::Speed::Paused),
        "every observed delta after the command must acknowledge paused: {:?}",
        updates
            .iter()
            .map(|update| (update.tick, update.speed))
            .collect::<Vec<_>>()
    );
    assert!(
        updates.iter().all(|update| update.tick == frozen_tick),
        "paused ticks changed: {:?}",
        updates.iter().map(|update| update.tick).collect::<Vec<_>>()
    );
    assert!(updates.iter().all(|update| {
        update
            .entities
            .iter()
            .map(|entity| (entity.id, entity.pos))
            .collect::<Vec<_>>()
            == frozen_positions
    }));
    assert!(
        paused_span > normal_span / 2 && paused_span < normal_span * 2,
        "paused span {paused_span:?} did not keep normal cadence relative to {normal_span:?}"
    );

    send_speed(&mut writer, protocol::Speed::Normal);
    let resumed = read_delta_with_speed(&mut reader, protocol::Speed::Normal);
    assert_eq!(resumed.speed, protocol::Speed::Normal);
    assert_eq!(resumed.tick, frozen_tick + 1);
}

#[test]
fn client_connecting_while_paused_receives_paused_snapshot() {
    let daemon = Daemon::spawn();
    let first_stream = daemon.connect();
    let mut writer = first_stream
        .try_clone()
        .expect("client write half must clone");
    let mut first = BufReader::new(first_stream);
    let _ = read_snapshot(&mut first);
    let _ = read_delta(&mut first);

    send_speed(&mut writer, protocol::Speed::Paused);
    let paused = read_delta_with_speed(&mut first, protocol::Speed::Paused);

    let mut second = BufReader::new(daemon.connect());
    let snapshot = read_snapshot(&mut second);
    assert_eq!(snapshot.speed, protocol::Speed::Paused);
    assert_eq!(snapshot.tick, paused.tick);
}

#[test]
fn speed_change_from_either_client_reaches_both_on_the_same_delta() {
    let daemon = Daemon::spawn();
    let first_stream = daemon.connect();
    let mut first = BufReader::new(first_stream);
    let _ = read_snapshot(&mut first);
    let mut first_current = read_delta(&mut first);

    let second_stream = daemon.connect();
    let mut second_writer = second_stream
        .try_clone()
        .expect("second client write half must clone");
    let mut second = BufReader::new(second_stream);
    let _ = read_snapshot(&mut second);
    let second_current = read_delta(&mut second);
    while first_current.tick < second_current.tick {
        first_current = read_delta(&mut first);
    }
    assert_eq!(first_current.tick, second_current.tick);

    send_speed(&mut second_writer, protocol::Speed::Paused);
    let second_update = read_delta_with_speed(&mut second, protocol::Speed::Paused);
    let first_update = read_delta_with_speed(&mut first, protocol::Speed::Paused);

    assert_eq!(first_update.speed, protocol::Speed::Paused);
    assert_eq!(second_update.speed, protocol::Speed::Paused);
    assert_eq!(first_update.tick, second_update.tick);
}

#[test]
fn designation_and_stockpile_changes_reach_both_clients() {
    let daemon = Daemon::spawn();
    let first_stream = daemon.connect();
    let mut writer = first_stream
        .try_clone()
        .expect("first client write half must clone");
    let mut first = BufReader::new(first_stream);
    let first_snapshot = read_snapshot(&mut first);
    let mut second = BufReader::new(daemon.connect());
    let _ = read_snapshot(&mut second);

    send_literal(
        &mut writer,
        b"{\"type\":\"designate\",\"kind\":\"dig\",\"rect\":{\"min\":[1,2,3],\"max\":[2,3,3]}}\n",
    );
    let designated = vec![
        protocol::Designation {
            pos: [1, 2, 3],
            kind: protocol::DesignationKind::Dig,
        },
        protocol::Designation {
            pos: [1, 3, 3],
            kind: protocol::DesignationKind::Dig,
        },
        protocol::Designation {
            pos: [2, 2, 3],
            kind: protocol::DesignationKind::Dig,
        },
        protocol::Designation {
            pos: [2, 3, 3],
            kind: protocol::DesignationKind::Dig,
        },
    ];
    let _ = read_delta_with_marks(&mut first, &designated, &[]);
    let _ = read_delta_with_marks(&mut second, &designated, &[]);

    let stockpile_pos = first_snapshot.entities[0].pos;
    let stockpile = format!(
        "{{\"type\":\"place_stockpile\",\"rects\":[{{\"min\":{stockpile_pos:?},\"max\":{stockpile_pos:?}}}]}}\n"
    );
    send_literal(&mut writer, stockpile.as_bytes());
    let zones = vec![protocol::Zone { pos: stockpile_pos }];
    let _ = read_delta_with_marks(&mut first, &designated, &zones);
    let _ = read_delta_with_marks(&mut second, &designated, &zones);

    send_literal(
        &mut writer,
        b"{\"type\":\"cancel_designation\",\"rect\":{\"min\":[1,2,3],\"max\":[1,3,3]}}\n",
    );
    let remaining = vec![
        protocol::Designation {
            pos: [2, 2, 3],
            kind: protocol::DesignationKind::Dig,
        },
        protocol::Designation {
            pos: [2, 3, 3],
            kind: protocol::DesignationKind::Dig,
        },
    ];
    let _ = read_delta_with_marks(&mut first, &remaining, &zones);
    let _ = read_delta_with_marks(&mut second, &remaining, &zones);

    let remove = format!(
        "{{\"type\":\"remove_stockpile\",\"rect\":{{\"min\":{stockpile_pos:?},\"max\":{stockpile_pos:?}}}}}\n"
    );
    send_literal(&mut writer, remove.as_bytes());
    let _ = read_delta_with_marks(&mut first, &remaining, &[]);
    let _ = read_delta_with_marks(&mut second, &remaining, &[]);
}

#[test]
fn designation_is_applied_while_tick_is_paused() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);
    let designation_pos = snapshot.entities[0].pos;

    send_speed(&mut writer, protocol::Speed::Paused);
    let first_paused = read_delta_with_speed(&mut reader, protocol::Speed::Paused);
    let second_paused = read_delta(&mut reader);
    assert_eq!(second_paused.tick, first_paused.tick);
    let frozen_tick = first_paused.tick;

    let command = format!(
        "{{\"type\":\"designate\",\"kind\":\"channel\",\"rect\":{{\"min\":{designation_pos:?},\"max\":{designation_pos:?}}}}}\n"
    );
    send_literal(&mut writer, command.as_bytes());
    let expected = [protocol::Designation {
        pos: designation_pos,
        kind: protocol::DesignationKind::Channel,
    }];
    let mut carrying = None;
    for _ in 0..10 {
        let update = read_delta(&mut reader);
        assert_eq!(
            update.tick, frozen_tick,
            "every delta from pause onward must carry the frozen tick"
        );
        if update.designations == expected {
            carrying = Some(update);
            break;
        }
    }
    assert!(carrying.is_some(), "paused daemon discarded designation");
}

#[test]
fn invalid_rects_are_logged_dropped_and_leave_the_client_connected() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let _ = read_snapshot(&mut reader);

    send_speed(&mut writer, protocol::Speed::Paused);
    let paused = read_delta_with_speed(&mut reader, protocol::Speed::Paused);

    send_literal(
        &mut writer,
        b"{\"type\":\"designate\",\"kind\":\"dig\",\"rect\":{\"min\":[2,2,3],\"max\":[1,2,3]}}\n",
    );
    let inverted_log = daemon.next_log();
    assert!(
        inverted_log.contains("invalid client rect"),
        "unexpected rect-rejection log: {inverted_log}"
    );
    let after_inverted = read_delta(&mut reader);
    assert_eq!(after_inverted.tick, paused.tick);
    assert!(after_inverted.designations.is_empty());
    assert!(after_inverted.zones.is_empty());

    send_literal(
        &mut writer,
        b"{\"type\":\"place_stockpile\",\"rects\":[{\"min\":[1,2,3],\"max\":[1,2,4]}]}\n",
    );
    let two_z_log = daemon.next_log();
    assert!(
        two_z_log.contains("invalid client rect"),
        "unexpected rect-rejection log: {two_z_log}"
    );
    let after_two_z = read_delta(&mut reader);
    assert_eq!(after_two_z.tick, paused.tick);
    assert!(after_two_z.designations.is_empty());
    assert!(after_two_z.zones.is_empty());

    send_literal(
        &mut writer,
        b"{\"type\":\"place_stockpile\",\"rects\":[]}\n",
    );
    let empty_log = daemon.next_log();
    assert!(
        empty_log.contains("invalid client rect"),
        "an empty stockpile drag must be rejected: {empty_log}"
    );

    send_literal(
        &mut writer,
        b"{\"type\":\"designate\",\"kind\":\"dig\",\"rect\":{\"min\":[1,2,3],\"max\":[1,2,3]}}\n",
    );
    let valid = read_delta_with_marks(
        &mut reader,
        &[protocol::Designation {
            pos: [1, 2, 3],
            kind: protocol::DesignationKind::Dig,
        }],
        &[],
    );
    assert_eq!(valid.tick, paused.tick);
}

#[test]
fn completed_dig_streams_dirty_tile_and_item_in_the_same_delta() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);
    let dims = snapshot.dims;
    let tile_at = |x: i32, y: i32, z: i32| {
        if x < 0 || y < 0 || z < 0 || x >= dims.x as i32 || y >= dims.y as i32 || z >= dims.z as i32
        {
            return None;
        }
        let index = (x as u32 + y as u32 * dims.x + z as u32 * dims.x * dims.y) as usize;
        snapshot.tiles.get(index).copied()
    };
    let mut target = None;
    'search: for z in 1..dims.z as i32 {
        for y in 0..dims.y as i32 {
            for x in 0..dims.x as i32 {
                if !matches!(tile_at(x, y, z), Some(protocol::Tile::Solid(_))) {
                    continue;
                }
                for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    if matches!(tile_at(x + dx, y + dy, z), Some(protocol::Tile::Empty))
                        && matches!(
                            tile_at(x + dx, y + dy, z - 1),
                            Some(protocol::Tile::Solid(_) | protocol::Tile::Ramp(_))
                        )
                    {
                        target = Some([x, y, z]);
                        break 'search;
                    }
                }
            }
        }
    }
    let target = target.expect("generated world has an exposed solid face");

    send_speed(&mut writer, protocol::Speed::Fast);
    let mut saw_fast = false;
    for _ in 0..50 {
        if read_delta(&mut reader).speed == protocol::Speed::Fast {
            saw_fast = true;
            break;
        }
    }
    assert!(saw_fast, "daemon never applied the fast command");
    let designate = format!(
        "{{\"type\":\"designate\",\"kind\":\"dig\",\"rect\":{{\"min\":{target:?},\"max\":{target:?}}}}}\n"
    );
    send_literal(&mut writer, designate.as_bytes());

    let mut completed = None;
    // Scaled by the movement pacing, not raised until it passed: `sim-core` rests
    // STEP_REST_TICKS between steps, so every walk in this scenario costs eleven times the ticks
    // it used to, and the old 400 ran out before the dwarf reached the face.
    for _ in 0..4400 {
        let update = read_delta(&mut reader);
        if !update.tiles.is_empty() && !update.items.is_empty() {
            completed = Some(update);
            break;
        }
    }
    let completed = completed.expect("dig never emitted dirty terrain and an item together");
    assert!(completed.tiles.contains(&protocol::TileChange {
        pos: target,
        tile: protocol::Tile::Empty,
    }));
    assert!(
        completed
            .items
            .iter()
            .any(|item| item.pos == target && item.id >= 5)
    );
    let mut later = BufReader::new(daemon.connect());
    let later = read_snapshot(&mut later);
    assert!(
        later
            .items
            .iter()
            .any(|item| item.pos == target && item.id >= 5)
    );
}

#[test]
fn a_designated_dig_and_a_stockpile_stream_a_stone_onto_a_zone_tile() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);
    let dims = snapshot.dims;
    let tile_at = |x: i32, y: i32, z: i32| {
        if x < 0 || y < 0 || z < 0 || x >= dims.x as i32 || y >= dims.y as i32 || z >= dims.z as i32
        {
            return None;
        }
        let index = (x as u32 + y as u32 * dims.x + z as u32 * dims.x * dims.y) as usize;
        snapshot.tiles.get(index).copied()
    };
    // A solid tile whose OWN floor is solid, so the stone stays at the dig site beside a
    // standable tile that serves as both work position and stockpile.
    let mut face = None;
    'search: for z in 1..dims.z as i32 {
        for y in 0..dims.y as i32 {
            for x in 0..dims.x as i32 {
                if !matches!(tile_at(x, y, z), Some(protocol::Tile::Solid(_)))
                    || !matches!(
                        tile_at(x, y, z - 1),
                        Some(protocol::Tile::Solid(_) | protocol::Tile::Ramp(_))
                    )
                {
                    continue;
                }
                for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    if matches!(tile_at(x + dx, y + dy, z), Some(protocol::Tile::Empty))
                        && matches!(
                            tile_at(x + dx, y + dy, z - 1),
                            Some(protocol::Tile::Solid(_) | protocol::Tile::Ramp(_))
                        )
                    {
                        face = Some(([x, y, z], [x + dx, y + dy, z]));
                        break 'search;
                    }
                }
            }
        }
    }
    let (target, pile) = face.expect("generated world has a floored solid face");

    send_speed(&mut writer, protocol::Speed::Fast);
    let mut saw_fast = false;
    for _ in 0..50 {
        if read_delta(&mut reader).speed == protocol::Speed::Fast {
            saw_fast = true;
            break;
        }
    }
    assert!(saw_fast, "daemon never applied the fast command");
    let stockpile = format!(
        "{{\"type\":\"place_stockpile\",\"rects\":[{{\"min\":{pile:?},\"max\":{pile:?}}}]}}\n"
    );
    send_literal(&mut writer, stockpile.as_bytes());
    let designate = format!(
        "{{\"type\":\"designate\",\"kind\":\"dig\",\"rect\":{{\"min\":{target:?},\"max\":{target:?}}}}}\n"
    );
    send_literal(&mut writer, designate.as_bytes());

    let mut stored = None;
    // Same pacing scale as the dig scenario above: a haul is two walks, and both got eleven
    // times longer when dwarves stopped crossing a cell every tick.
    for _ in 0..9900 {
        let update = read_delta(&mut reader);
        if let Some(item) = update
            .items
            .iter()
            .find(|item| update.zones.iter().any(|zone| zone.pos == item.pos))
        {
            stored = Some(*item);
            break;
        }
    }
    let stored = stored.expect("no stone ever reached a stockpile tile");
    assert_eq!(stored.pos, pile);
    assert!(stored.id >= 5);

    // A client connecting afterwards sees the stone on the pile, not just the delta that moved it.
    let mut later = BufReader::new(daemon.connect());
    let later = read_snapshot(&mut later);
    assert!(
        later
            .items
            .iter()
            .any(|item| item.pos == pile && item.id == stored.id),
        "the stored stone is missing from a fresh snapshot"
    );
    assert!(later.zones.iter().any(|zone| zone.pos == pile));
}

#[test]
fn streamed_deltas_show_wandering_positions_and_states() {
    let daemon = Daemon::spawn();
    let mut reader = BufReader::new(daemon.connect());
    let snapshot = read_snapshot(&mut reader);
    let mut previous = snapshot.entities;
    let mut moved = false;
    let mut saw_idle = false;
    let mut saw_walk = false;

    for _ in 0..30 {
        let update = read_delta(&mut reader);
        for entity in &update.entities {
            if let Some(old) = previous.iter().find(|old| old.id == entity.id) {
                moved |= old.pos != entity.pos;
            }
            saw_idle |= entity.state == protocol::JobState::Idle;
            saw_walk |= entity.state == protocol::JobState::Walk;
        }
        previous = update.entities;
    }

    assert!(
        moved,
        "no entity position changed across 30 consecutive deltas"
    );
    assert!(saw_idle, "no entity reported idle across 30 deltas");
    assert!(saw_walk, "no entity reported walk across 30 deltas");
}

#[test]
fn world_advances_before_any_client_connects() {
    let daemon = Daemon::spawn();
    thread::sleep(Duration::from_millis(350));

    let mut reader = BufReader::new(daemon.connect());
    let snapshot = read_snapshot(&mut reader);

    assert!(
        snapshot.tick >= 2,
        "late snapshot tick was {}",
        snapshot.tick
    );
}

/// AC7's *rate*, which no unit test can reach. `tick_period_is_exactly_ten_hertz` pins
/// the constant against its own literal; only a running daemon shows the loop actually
/// sleeps to it. Deleting the `thread::sleep` in `tick` leaves that unit test green and
/// this one red.
#[test]
fn deltas_arrive_at_roughly_ten_per_second() {
    const SAMPLES: u64 = 20;

    let daemon = Daemon::spawn();
    let mut reader = BufReader::new(daemon.connect());
    let _ = read_snapshot(&mut reader);

    let first = read_delta(&mut reader).tick;
    let started = Instant::now();
    let mut last = first;
    for _ in 0..SAMPLES {
        last = read_delta(&mut reader).tick;
    }
    let elapsed = started.elapsed();

    assert_eq!(
        last - first,
        SAMPLES,
        "one delta per tick, no gaps or repeats"
    );
    // 20 ticks at 10Hz is 2.0s. The window is wide enough to survive a loaded CI box
    // and narrow enough that a TICK_PERIOD wrong by 5x either way fails.
    assert!(
        elapsed >= Duration::from_millis(1200) && elapsed <= Duration::from_millis(4500),
        "{SAMPLES} deltas took {elapsed:?}, expected ~2s at 10Hz"
    );
}

#[test]
fn fast_deltas_arrive_in_under_half_the_normal_span() {
    const SAMPLES: usize = 20;

    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let _ = read_snapshot(&mut reader);
    let _ = read_delta(&mut reader);

    let normal_started = Instant::now();
    for _ in 0..SAMPLES {
        let update = read_delta(&mut reader);
        assert_eq!(update.speed, protocol::Speed::Normal);
    }
    let normal_span = normal_started.elapsed();

    send_speed(&mut writer, protocol::Speed::Fast);
    let _ = read_delta_with_speed(&mut reader, protocol::Speed::Fast);
    let fast_started = Instant::now();
    for _ in 0..SAMPLES {
        let update = read_delta(&mut reader);
        assert_eq!(update.speed, protocol::Speed::Fast);
    }
    let fast_span = fast_started.elapsed();

    assert!(
        fast_span < normal_span / 2,
        "fast span {fast_span:?} was not under half normal span {normal_span:?}"
    );
}

#[test]
fn client_connecting_later_gets_current_snapshot_then_tracks() {
    let daemon = Daemon::spawn();
    let mut first = BufReader::new(daemon.connect());
    let _: protocol::Snapshot = read_snapshot(&mut first);
    let first_tick = read_delta(&mut first).tick;
    assert!(first_tick > 0);

    let mut later = BufReader::new(daemon.connect());
    let snapshot = read_snapshot(&mut later);
    assert!(snapshot.tick > 0);
    let update = read_delta(&mut later);
    assert!(update.tick > snapshot.tick);
}

#[test]
fn half_closed_client_keeps_receiving() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    stream
        .shutdown(Shutdown::Write)
        .expect("client write half must close");
    let mut reader = BufReader::new(stream);

    let snapshot = read_snapshot(&mut reader);
    let update = read_delta(&mut reader);

    assert_eq!(update.tick, snapshot.tick + 1);
}

#[test]
fn dropped_client_does_not_stop_another_clients_stream() {
    let daemon = Daemon::spawn();
    let mut dropped = BufReader::new(daemon.connect());
    let mut survivor = BufReader::new(daemon.connect());
    let _: protocol::Snapshot = read_snapshot(&mut dropped);
    let survivor_snapshot = read_snapshot(&mut survivor);
    let _: protocol::Delta = read_delta(&mut dropped);
    drop(dropped);

    let ticks = [
        read_delta(&mut survivor).tick,
        read_delta(&mut survivor).tick,
        read_delta(&mut survivor).tick,
    ];
    assert!(ticks[0] > survivor_snapshot.tick);
    assert!(ticks[0] < ticks[1] && ticks[1] < ticks[2], "{ticks:?}");
}

#[test]
fn malformed_input_is_dropped_and_daemon_survives() {
    let daemon = Daemon::spawn();
    let mut first = BufReader::new(daemon.connect());

    let _: protocol::Snapshot = read_snapshot(&mut first);
    first.get_mut().write_all(b"not json\n").unwrap();
    first
        .get_mut()
        .write_all(b"{\"type\":\"bogus\"}\n")
        .unwrap();

    // AC6 requires the daemon to LOG the unrecognized input, not merely tolerate it.
    // Waiting for both log lines also synchronises: without it this test could pass
    // on the second connection alone, having never proven the first was read.
    assert_eq!(daemon.next_log(), "unrecognized client message: not json");
    assert_eq!(
        daemon.next_log(),
        "unrecognized client message: {\"type\":\"bogus\"}"
    );

    drop(first);

    let mut second = BufReader::new(daemon.connect());
    let _: protocol::Snapshot = read_snapshot(&mut second);
}

#[test]
fn non_utf8_input_does_not_close_the_connection() {
    let daemon = Daemon::spawn();
    let mut client = BufReader::new(daemon.connect());

    let _: protocol::Snapshot = read_snapshot(&mut client);
    client.get_mut().write_all(b"\xff\xfe\n").unwrap();
    assert!(
        daemon
            .next_log()
            .starts_with("unrecognized client message:"),
        "a non-UTF-8 line must be logged and dropped like any other unrecognized input"
    );

    let update = read_delta(&mut client);
    assert!(update.tick > 0);
}

#[test]
fn oversized_line_is_refused_without_killing_the_daemon() {
    let daemon = Daemon::spawn();
    let mut client = BufReader::new(daemon.connect());
    let _: protocol::Snapshot = read_snapshot(&mut client);

    // No newline: without a cap the daemon would buffer this until it ran out of memory.
    let flood = vec![b'a'; 128 * 1024];
    let _ = client.get_mut().write_all(&flood);
    assert!(
        daemon.next_log().contains("exceeded"),
        "daemon must refuse an unbounded line rather than buffer it"
    );

    let mut next = BufReader::new(daemon.connect());
    let _: protocol::Snapshot = read_snapshot(&mut next);
}

#[test]
fn unterminated_partial_line_is_not_reported_as_overflow() {
    let daemon = Daemon::spawn();
    let mut client = BufReader::new(daemon.connect());
    let _: protocol::Snapshot = read_snapshot(&mut client);

    client
        .get_mut()
        .write_all(b"{\"type\":\"designate\"")
        .expect("partial command must write");
    client
        .get_mut()
        .shutdown(Shutdown::Write)
        .expect("close client write half");

    match daemon.stderr.recv_timeout(Duration::from_millis(500)) {
        Err(RecvTimeoutError::Timeout) => {}
        Err(RecvTimeoutError::Disconnected) => panic!("daemon stderr closed unexpectedly"),
        Ok(line) => assert!(
            !line.contains("exceeded 65536 bytes"),
            "partial line was falsely reported as overflow: {line}"
        ),
    }

    let mut next = BufReader::new(daemon.connect());
    let _: protocol::Snapshot = read_snapshot(&mut next);
}

#[test]
fn client_disconnect_does_not_kill_daemon() {
    let daemon = Daemon::spawn();

    drop(daemon.connect());

    let mut next = BufReader::new(daemon.connect());
    let _: protocol::Snapshot = read_snapshot(&mut next);
}

#[test]
fn client_disconnect_mid_snapshot_does_not_kill_daemon() {
    let daemon = Daemon::spawn();

    // Read a fraction of the ~6.9 MB line, then vanish — this is the case where
    // write_all is mid-flight and the partial-write/BrokenPipe path actually runs.
    let mut early = daemon.connect();
    let mut buffer = vec![0u8; 64 * 1024];
    let prefix = early.read(&mut buffer).expect("client must read a prefix");
    assert!(prefix > 0, "client must receive part of the snapshot");
    drop(early);

    let mut next = BufReader::new(daemon.connect());
    let snapshot = read_snapshot(&mut next);
    assert_eq!(snapshot.tiles.len(), 524_288);
}

/// Reads deltas until the daemon reports itself paused, returning the tick it stopped on.
///
/// Bounded by `limit` deltas rather than by wall clock: a daemon that never pauses must fail the
/// assertion below with the tick it reached, not hang until the harness timeout and say nothing.
fn read_until_paused(reader: &mut BufReader<TcpStream>, limit: usize) -> u64 {
    let mut last = 0;
    for _ in 0..limit {
        let delta = read_delta(reader);
        last = delta.tick;
        if delta.speed == protocol::Speed::Paused {
            return delta.tick;
        }
    }
    panic!("daemon never reported itself paused; reached tick {last}");
}

/// THE REGRESSION TEST FOR #111. A bare `set_speed` applies when it arrives, so the freeze point
/// tracked round-trip latency: measured on one devpod with one fresh daemon per capture, the same
/// recipe froze at tick 39-40 idle, 80 under CPU load, and 225 against a daemon given a 15 s head
/// start. Two captures meant to differ only by a camera effect therefore froze two DIFFERENT
/// worlds, and the resulting 0.3636 pp swing in camp near-white was read for three stories as an
/// instrument noise floor. Naming the tick is what makes a capture pair comparable.
#[test]
fn a_scheduled_pause_freezes_the_world_on_exactly_its_tick() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    // Far enough ahead that the command lands first even on a loaded machine; the daemon ticks
    // every 100 ms, so this is ~3 s.
    let target = snapshot.tick + 30;
    send_literal(
        &mut writer,
        format!("{{\"type\":\"set_speed\",\"speed\":\"paused\",\"at_tick\":{target}}}\n")
            .as_bytes(),
    );

    let landed = read_until_paused(&mut reader, 200);
    assert_eq!(
        landed, target,
        "a scheduled pause must stop the world ON its tick, not wherever the command arrived"
    );

    // And it STAYS there: a freeze that drifts afterwards is the same defect one step later.
    for _ in 0..5 {
        let delta = read_delta(&mut reader);
        assert_eq!(delta.tick, target, "the frozen world must not advance");
        assert_eq!(delta.speed, protocol::Speed::Paused);
    }
}

/// The daemon cannot rewind, so the one thing it must never do is freeze somewhere else quietly.
#[test]
fn a_scheduled_pause_whose_tick_has_already_passed_applies_now_and_says_so() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    // Let the world move past tick 0, then ask for a tick that is certainly gone.
    let _ = read_delta(&mut reader);
    assert!(snapshot.tick < 1_000_000);
    send_literal(
        &mut writer,
        b"{\"type\":\"set_speed\",\"speed\":\"paused\",\"at_tick\":0}\n",
    );

    let log = daemon.next_log();
    assert!(
        log.contains("already past") && log.contains("NOT the one requested"),
        "a late schedule must name itself on stderr; got: {log}"
    );
    let landed = read_until_paused(&mut reader, 50);
    assert!(
        landed > 0,
        "a late schedule still pauses, just not where it was asked to"
    );
}

/// An explicit "now" must win over a schedule still waiting, or a stale pause fires later over
/// the top of a running world and nothing explains it.
#[test]
fn an_unscheduled_command_cancels_a_pending_schedule() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    let target = snapshot.tick + 10;
    send_literal(
        &mut writer,
        format!("{{\"type\":\"set_speed\",\"speed\":\"paused\",\"at_tick\":{target}}}\n")
            .as_bytes(),
    );
    send_speed(&mut writer, protocol::Speed::Normal);

    // Run well past the cancelled target: the world must still be moving there.
    let mut last = snapshot.tick;
    for _ in 0..(target - snapshot.tick + 10) {
        let delta = read_delta(&mut reader);
        assert_eq!(
            delta.speed,
            protocol::Speed::Normal,
            "a cancelled schedule must not fire at tick {}",
            delta.tick
        );
        last = delta.tick;
    }
    assert!(last > target, "test must run past the cancelled tick");
}

/// Story 12.7's live recipe (`12-7-signoff/timber_wire.py`) as a test: the same commands, judged
/// from the daemon's own deltas. Pinned to DEFAULT_SEED's trees: A's trunk column is (73,59) and
/// B's is (73,56), and their crowns touch; D's is (65,56). Each effect is judged from the first
/// delta that shows it, never from the send tick (a command lands a few ticks after the send).
#[test]
fn a_cut_fells_one_whole_tree_into_wood_and_a_cut_over_nothing_is_refused() {
    use protocol::{DesignationKind, DwarfJob, ItemKind, Material, Tile};
    use std::collections::BTreeSet;

    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);
    let camp = snapshot
        .entities
        .iter()
        .find(|entity| entity.kind == protocol::EntityKind::Campfire)
        .expect("the camp has a campfire")
        .pos;
    assert_eq!(
        camp,
        [64, 64, 9],
        "the recipe is pinned to DEFAULT_SEED's camp"
    );
    let woodcutter = dwarf_professions(&snapshot)
        .into_iter()
        .find_map(|(id, profession)| (profession == protocol::Profession::Woodcutter).then_some(id))
        .expect("the spawn pool has a woodcutter");
    let mut mirror =
        client_core::Mirror::from_snapshot(snapshot).expect("the snapshot must build a mirror");

    // The tree rule restated from the story's wording, over the wire's tiles.
    let dims = mirror.dims();
    let tree = |mirror: &client_core::Mirror, x: i32, y: i32| {
        let trunk: Vec<i32> = (0..dims.z as i32)
            .filter(|z| mirror.tile([x, y, *z]) == Some(Tile::Solid(Material::TreeTrunk)))
            .collect();
        assert!(
            !trunk.is_empty(),
            "no trunk at {x},{y}: pinned to DEFAULT_SEED"
        );
        let (base, top) = (trunk[0], *trunk.last().unwrap());
        let mut cells: BTreeSet<[i32; 3]> = trunk.iter().map(|z| [x, y, *z]).collect();
        for z in base..=top + 1 {
            for fx in x - 1..=x + 1 {
                for fy in y - 1..=y + 1 {
                    if mirror.tile([fx, fy, z]) == Some(Tile::Solid(Material::TreeFoliage)) {
                        cells.insert([fx, fy, z]);
                    }
                }
            }
        }
        ([x, y, base], cells)
    };
    let (a_base, a_cells) = tree(&mirror, 73, 59);
    let (b_base, b_cells) = tree(&mirror, 73, 56);
    let (d_base, d_cells) = tree(&mirror, 65, 56);
    assert_eq!(
        (a_base, b_base, d_base),
        ([73, 59, 12], [73, 56, 13], [65, 56, 10])
    );
    assert!(a_cells.is_disjoint(&b_cells));
    let a_trunk = a_cells
        .iter()
        .filter(|p| mirror.tile(**p) == Some(Tile::Solid(Material::TreeTrunk)))
        .count();
    assert_eq!(a_trunk, 4, "tree A has four trunk cells");
    let tiles_of = |mirror: &client_core::Mirror, cells: &BTreeSet<[i32; 3]>| -> Vec<_> {
        cells.iter().map(|p| (*p, mirror.tile(*p))).collect()
    };
    let (b_before, d_before) = (tiles_of(&mirror, &b_cells), tiles_of(&mirror, &d_cells));

    let [cx, cy, cz] = camp;
    let pile = (3..12)
        .flat_map(|r| {
            [
                (cx - r - 2, cy),
                (cx, cy + r),
                (cx, cy - r - 2),
                (cx + r, cy),
            ]
        })
        .find(|&(px, py)| {
            (px..px + 3)
                .all(|x| (py..py + 3).all(|y| client_core::is_standable(&mirror, [x, y, cz])))
        })
        .expect("a 3x3 standable pile near the camp");
    let pile_cells: BTreeSet<[i32; 3]> = (pile.0..pile.0 + 3)
        .flat_map(|x| (pile.1..pile.1 + 3).map(move |y| [x, y, cz]))
        .collect();
    let cell = |p: [i32; 3]| {
        format!(
            "{{\"min\":[{},{},{}],\"max\":[{},{},{}]}}",
            p[0], p[1], p[2], p[0], p[1], p[2]
        )
    };
    let no_tree = protocol::Rect {
        min: [cx - 2, cy - 2, cz],
        max: [cx - 1, cy - 1, cz],
    };
    send_literal(
        &mut writer,
        format!(
            "{{\"type\":\"designate\",\"kind\":\"cut\",\"rect\":{}}}\n",
            cell(a_base)
        )
        .as_bytes(),
    );
    send_literal(
        &mut writer,
        br#"{"type":"designate","kind":"cut","rect":{"min":[62,62,9],"max":[63,63,9]}}
"#,
    );
    send_literal(
        &mut writer,
        format!(
            "{{\"type\":\"designate\",\"kind\":\"dig\",\"rect\":{}}}\n",
            cell(d_base)
        )
        .as_bytes(),
    );
    send_literal(
        &mut writer,
        format!(
            "{{\"type\":\"place_stockpile\",\"rects\":[{{\"min\":[{},{},{cz}],\"max\":[{},{},{cz}]}}]}}\n",
            pile.0,
            pile.1,
            pile.0 + 2,
            pile.1 + 2
        )
        .as_bytes(),
    );
    send_speed(&mut writer, protocol::Speed::Fast4x);

    let (mut cut_mark, mut cut_held, mut felled, mut wood_on_pile) = (None, None, None, None);
    let (mut refused, mut dig_on_tree, mut b_changed, mut d_changed) = (None, None, None, None);
    let mut logs_at_base = 0;
    for _ in 0..3000 {
        let delta = read_delta(&mut reader);
        let tick = delta.tick;
        mirror.apply_delta(delta.clone());
        for mark in &delta.designations {
            if mark.kind == DesignationKind::Cut && mark.pos == a_base {
                cut_mark.get_or_insert(tick);
            }
            if mark.kind == DesignationKind::Dig && d_cells.contains(&mark.pos) {
                dig_on_tree.get_or_insert(tick);
            }
        }
        for entity in &delta.entities {
            if entity.profession == Some(protocol::Profession::Woodcutter)
                && entity.job == Some(DwarfJob::Cut { target: a_base })
            {
                cut_held.get_or_insert((entity.id, tick));
            }
        }
        let wood: Vec<_> = delta
            .items
            .iter()
            .filter(|item| item.kind == ItemKind::Wood)
            .collect();
        if felled.is_none() && a_cells.iter().all(|p| mirror.tile(*p) == Some(Tile::Empty)) {
            felled = Some(tick);
            // The same delta that empties the tree carries its logs: one per trunk cell.
            logs_at_base = wood.iter().filter(|item| item.pos == a_base).count();
            assert!(
                delta.items.iter().all(|item| item.kind == ItemKind::Wood),
                "tick {tick}: a cut leaves no stone"
            );
        }
        if wood_on_pile.is_none() && wood.iter().any(|item| pile_cells.contains(&item.pos)) {
            wood_on_pile = Some(tick);
        }
        let want = protocol::Refusal::Designate {
            kind: DesignationKind::Cut,
            rect: no_tree,
        };
        if delta.refusals.contains(&want) {
            refused.get_or_insert(tick);
        }
        if b_changed.is_none() && tiles_of(&mirror, &b_cells) != b_before {
            b_changed = Some(tick);
        }
        if d_changed.is_none() && tiles_of(&mirror, &d_cells) != d_before {
            d_changed = Some(tick);
        }
        if wood_on_pile.is_some() && refused.is_some() {
            break;
        }
    }

    assert!(cut_mark.is_some(), "no cut mark at A's base");
    let (holder, _) = cut_held.expect("no woodcutter ever held the cut");
    assert_eq!(holder, woodcutter, "only the woodcutter holds a cut");
    assert!(felled.is_some(), "tree A never came down");
    assert_eq!(logs_at_base, 4, "one log per trunk cell, at A's base");
    assert!(wood_on_pile.is_some(), "no log ever reached the pile");
    assert!(refused.is_some(), "a cut over no tree was never refused");
    assert_eq!(b_changed, None, "tree B changed with A's fall");
    assert_eq!(dig_on_tree, None, "a dig mark landed on tree D");
    assert_eq!(d_changed, None, "tree D changed");
}

#[test]
fn a_save_from_before_item_kinds_is_logged_and_the_daemon_keeps_ticking() {
    let daemon = Daemon::spawn();
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    let pos = state.dwarves[0].pos;
    state.next_id = 13;
    state.items = vec![(12, pos, sim_core::ItemKind::Stone, 1)];
    let mut value = serde_json::to_value(&state).expect("encode save fixture");
    assert!(
        serde_json::from_value::<sim_core::SaveState>(value.clone()).is_ok(),
        "positive control: the save with item kinds must decode"
    );
    // A pre-12.7 item is `[id, pos]`: drop the kind and the count from every entry.
    for item in value["items"].as_array_mut().expect("items array") {
        item.as_array_mut().unwrap().pop();
        item.as_array_mut().unwrap().pop();
    }
    assert!(serde_json::from_value::<sim_core::SaveState>(value.clone()).is_err());
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&value).expect("encode kind-less save fixture"),
    )
    .expect("write kind-less save fixture");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let log = daemon.next_log();
    assert!(
        log.contains("could not decode frostvein.save"),
        "unexpected kind-less save log: {log}"
    );

    let first = read_delta(&mut reader).tick;
    let second = read_delta(&mut reader).tick;
    assert!(snapshot.tick < first && first < second);
}

#[test]
fn the_default_world_holds_tetrahedrite_and_bloodstone_on_the_wire() {
    let daemon = Daemon::spawn();
    let mut reader = BufReader::new(daemon.connect());
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .expect("daemon must send a snapshot line");
    // The names as they cross the wire, not as Rust spells them.
    for wire in [r#"{"solid":"tetrahedrite"}"#, r#"{"solid":"bloodstone"}"#] {
        assert!(line.contains(wire), "the snapshot never carries {wire}");
    }
    let snapshot: protocol::Snapshot =
        serde_json::from_str(&line).expect("snapshot line must match the protocol");

    let dims = snapshot.dims;
    let (nx, ny, nz) = (dims.x as usize, dims.y as usize, dims.z as usize);
    let at = |x: usize, y: usize, z: usize| snapshot.tiles[x + y * nx + z * nx * ny];
    let (mut tetrahedrite, mut bloodstone) = (0, 0);
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                let tile = at(x, y, z);
                match tile {
                    protocol::Tile::Solid(protocol::Material::Tetrahedrite) => tetrahedrite += 1,
                    protocol::Tile::Solid(protocol::Material::Bloodstone) => bloodstone += 1,
                    protocol::Tile::Ramp(
                        protocol::Material::Tetrahedrite | protocol::Material::Bloodstone,
                    ) => panic!("worldgen produced a ramp of ore at ({x}, {y}, {z})"),
                    _ => continue,
                }
                // Never exposed: no open air beside an ore cell, and the world edge counts as air
                // (the bench counts an edge face as exposed).
                for (dx, dy, dz) in [
                    (-1_i32, 0_i32, 0_i32),
                    (1, 0, 0),
                    (0, -1, 0),
                    (0, 1, 0),
                    (0, 0, -1),
                    (0, 0, 1),
                ] {
                    let (bx, by, bz) = (x as i32 + dx, y as i32 + dy, z as i32 + dz);
                    assert!(
                        (0..nx as i32).contains(&bx)
                            && (0..ny as i32).contains(&by)
                            && (0..nz as i32).contains(&bz),
                        "{tile:?} at ({x}, {y}, {z}) is on the world edge"
                    );
                    assert_ne!(
                        at(bx as usize, by as usize, bz as usize),
                        protocol::Tile::Empty,
                        "{tile:?} at ({x}, {y}, {z}) is exposed to open air"
                    );
                }
            }
        }
    }
    assert!(
        tetrahedrite > 0 && bloodstone > 0 && bloodstone * 10 <= tetrahedrite,
        "the default world holds {tetrahedrite} tetrahedrite and {bloodstone} bloodstone cells"
    );
}

/// 12.11 D7, judged on the deltas the daemon really sent: with one miner and two channel marks, a
/// stone lying on the second, he reads `channel` on the first, then `haul` (profession still
/// `miner`, the stone in `carrying`) from the lift to the set-down, then `channel` on the second.
/// Every stretch must be seen, in that order, or the test fails.
#[test]
fn a_clearing_miner_reads_haul_on_the_wire_and_his_own_job_before_and_after() {
    let daemon = Daemon::spawn();
    let mut state =
        sim_core::World::generate(sim_core::DEFAULT_SEED, sim_core::Dims::DEFAULT).to_save();
    // One miner: dwarf 4 becomes a hauler, so dwarf 2 takes both marks, the nearer one first.
    state.dwarves[4].profession = sim_core::Profession::Hauler;
    let (first, second) = ([61, 62, 9], [62, 62, 9]);
    let stone = state.next_id;
    state.next_id += 1;
    state.items.push((
        stone,
        sim_core::Pos {
            x: second[0],
            y: second[1],
            z: second[2],
        },
        sim_core::ItemKind::Stone,
        1,
    ));
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode stone save"),
    )
    .expect("write stone save");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let _ = read_snapshot(&mut reader);
    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let _ = read_snapshot_after_load(&mut reader);
    send_literal(
        &mut writer,
        br#"{"type":"designate","kind":"channel","rect":{"min":[61,62,9],"max":[62,62,9]}}
"#,
    );
    send_speed(&mut writer, protocol::Speed::Fast4x);

    let (mut before, mut during, mut after) = (false, false, false);
    for _ in 0..2000 {
        let delta = read_delta(&mut reader);
        for dwarf in delta
            .entities
            .iter()
            .filter(|entity| entity.kind == protocol::EntityKind::Dwarf)
        {
            match dwarf.job {
                Some(protocol::DwarfJob::Channel { target }) if target == first => before = true,
                Some(protocol::DwarfJob::Channel { target }) if target == second => {
                    after |= during;
                }
                Some(protocol::DwarfJob::Haul) if before && dwarf.carrying == Some(stone) => {
                    assert_eq!(
                        dwarf.profession,
                        Some(protocol::Profession::Miner),
                        "tick {}: the clearing dwarf is not a miner",
                        delta.tick
                    );
                    during = true;
                }
                _ => {}
            }
        }
        if before && during && after {
            return;
        }
    }
    panic!("channel first {before}, haul while carrying {during}, channel second {after}");
}

/// 12.11 Task 3: a save taken while a miner carries a stone aside (he still holds his channel job,
/// and there is no haul job for the stone) loads in the daemon and the clear finishes: the channel
/// target opens, the miner reads `haul` first and no stone is left on the target.
#[test]
fn a_save_taken_mid_clear_loads_and_the_clear_finishes() {
    let mut world = sim_core::World::generate(sim_core::DEFAULT_SEED, sim_core::Dims::DEFAULT);
    let site = sim_core::Pos { x: 61, y: 62, z: 9 };
    let mut state = world.to_save();
    let stone = state.next_id;
    state.next_id += 1;
    state
        .items
        .push((stone, site, sim_core::ItemKind::Stone, 1));
    world = sim_core::World::from_save(state);
    world.apply_command(sim_core::SimCommand::Designate {
        kind: sim_core::DesignationKind::Channel,
        rect: sim_core::Rect {
            min: site,
            max: site,
        },
    });
    let mut carrier = None;
    for _ in 0..500 {
        world.step();
        carrier = world
            .carrying()
            .into_iter()
            .find(|(_, item)| *item == Some(stone))
            .map(|(dwarf, _)| dwarf);
        if carrier.is_some() {
            break;
        }
    }
    let carrier = carrier.expect("a miner lifted the stone within 500 ticks");
    assert!(
        world.clearing().iter().any(|(dwarf, _)| *dwarf == carrier),
        "the carrier is clearing"
    );
    let state = world.to_save();

    let daemon = Daemon::spawn();
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode mid-clear save"),
    )
    .expect("write mid-clear save");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let _ = read_snapshot(&mut reader);
    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let loaded = read_snapshot_after_load(&mut reader);
    assert_eq!(loaded.tick, state.tick, "the mid-clear save did not load");
    send_speed(&mut writer, protocol::Speed::Fast4x);

    let target = [site.x, site.y, site.z];
    let (mut hauling, mut opened) = (false, false);
    for _ in 0..1500 {
        let delta = read_delta(&mut reader);
        hauling |= delta.entities.iter().any(|entity| {
            entity.id == carrier.0
                && entity.carrying == Some(stone)
                && entity.job == Some(protocol::DwarfJob::Haul)
        });
        opened |= delta.tiles.iter().any(|change| {
            change.pos == [target[0], target[1], target[2] - 1]
                && change.tile == protocol::Tile::Empty
        });
        if hauling && opened {
            return;
        }
    }
    panic!("after the load: reads haul {hauling}, channel opened {opened}");
}

/// The stored count of `kind` as 3.3's rule reads it from ONE message's own `items`, `zones` and
/// `carrying`: uncarried, on a zone cell, and the lowest id on that cell. Independent of the sim.
fn stored_count(
    items: &[protocol::Item],
    zones: &[protocol::Zone],
    entities: &[protocol::Entity],
    kind: protocol::ItemKind,
) -> u32 {
    let carried: Vec<u32> = entities
        .iter()
        .filter_map(|entity| entity.carrying)
        .collect();
    let mut lowest: std::collections::BTreeMap<[i32; 3], &protocol::Item> = Default::default();
    for item in items {
        if carried.contains(&item.id) || !zones.iter().any(|zone| zone.pos == item.pos) {
            continue;
        }
        let slot = lowest.entry(item.pos).or_insert(item);
        if item.id < slot.id {
            *slot = item;
        }
    }
    lowest.values().filter(|item| item.kind == kind).count() as u32
}

fn progress(goals: &[protocol::Goal], kind: protocol::ItemKind) -> u32 {
    goals
        .iter()
        .find(|goal| goal.kind == kind)
        .unwrap()
        .progress
}

/// AC 5 on a real daemon: a loaded world with items on a pile sends `progress` above 0, and it is
/// the stored count of that same message. A stacked pair on one cell counts once.
#[test]
fn a_loaded_pile_reports_its_stored_count_as_goal_progress_in_the_snapshot_and_the_next_delta() {
    let daemon = Daemon::spawn();
    let mut state = sim_core::World::generate(42, sim_core::Dims::DEFAULT).to_save();
    let (first, second) = (state.dwarves[0].pos, state.dwarves[1].pos);
    assert_ne!(first, second, "the fixture needs two distinct pile cells");
    state.zones = vec![first, second];
    // Wood 10 and 11 are a stacked pair on `first`; tetrahedrite 12 is alone on `second`.
    state.items = vec![
        (10, first, sim_core::ItemKind::Wood, 1),
        (11, first, sim_core::ItemKind::Wood, 1),
        (12, second, sim_core::ItemKind::Tetrahedrite, 1),
    ];
    state.next_id = 13;
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode pile save"),
    )
    .expect("write pile save");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let _ = read_snapshot(&mut reader);

    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let loaded = read_snapshot_after_load(&mut reader);

    use protocol::ItemKind::{Tetrahedrite, Wood};
    assert_eq!(loaded.goals.len(), 4);
    assert_eq!(
        progress(&loaded.goals, Wood),
        1,
        "the stacked pair counts once"
    );
    assert_eq!(progress(&loaded.goals, Tetrahedrite), 1);
    for kind in [Wood, Tetrahedrite] {
        assert_eq!(
            progress(&loaded.goals, kind),
            stored_count(&loaded.items, &loaded.zones, &loaded.entities, kind)
        );
    }
    let delta = read_delta(&mut reader);
    let wood = progress(&delta.goals, Wood);
    let tetrahedrite = progress(&delta.goals, Tetrahedrite);
    assert!(wood + tetrahedrite > 0, "the delta lost the stored stock");
    assert_eq!(
        wood,
        stored_count(&delta.items, &delta.zones, &delta.entities, Wood)
    );
    assert_eq!(
        tetrahedrite,
        stored_count(&delta.items, &delta.zones, &delta.entities, Tetrahedrite)
    );
}

fn dwarf_count(snapshot: &protocol::Snapshot) -> usize {
    snapshot
        .entities
        .iter()
        .filter(|entity| entity.kind == protocol::EntityKind::Dwarf)
        .count()
}

/// 13.6 AC 1: a bare `simd` is the fresh game, 256x256x32 with five dwarves; `--dims` and `--crew`
/// change both. (The ~28 MB debug snapshot is read once, so this is one slow test.)
#[test]
fn a_fresh_game_serves_a_256_valley_with_five_dwarves() {
    let fresh = Daemon::spawn_with(&[]);
    let snapshot = read_snapshot(&mut BufReader::new(fresh.connect()));
    drop(fresh);
    assert_eq!(
        (snapshot.dims.x, snapshot.dims.y, snapshot.dims.z),
        (256, 256, 32)
    );
    assert_eq!(snapshot.tiles.len(), 256 * 256 * 32);
    assert_eq!(dwarf_count(&snapshot), 5);

    let custom = Daemon::spawn_with(&["--dims", "160,160,32", "--crew", "7"]);
    let snapshot = read_snapshot(&mut BufReader::new(custom.connect()));
    assert_eq!(
        (snapshot.dims.x, snapshot.dims.y, snapshot.dims.z),
        (160, 160, 32)
    );
    assert_eq!(dwarf_count(&snapshot), 7);
}

/// 13.6 NFR11: a bad flag is refused before the daemon binds, naming the flag.
#[test]
fn a_bad_dims_or_crew_flag_is_refused_naming_the_flag() {
    for (args, flag) in [
        (["--dims", "64,64,32"], "--dims"),
        (["--dims", "128,128,31"], "--dims"),
        (["--crew", "0"], "--crew"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_simd"))
            .arg("0")
            .args(args)
            .output()
            .expect("simd must run");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{args:?} exited 0");
        assert!(
            stderr.contains(flag),
            "{args:?}: stderr must name {flag}: {stderr}"
        );
        assert!(
            output.stdout.is_empty(),
            "{args:?} printed {:?}",
            output.stdout
        );
    }
}

/// 13.8b AC 18: every 1,000 stepped ticks the daemon logs what they cost, so a seat that falls
/// behind real time shows whether the step, the delta's encoding and broadcast, or the machine
/// took the time.
#[test]
fn the_daemon_logs_its_tick_times_every_thousand_stepped_ticks() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let _ = read_snapshot(&mut reader);
    send_speed(&mut writer, protocol::Speed::Fast4x);
    // Drained on a thread so the daemon never evicts this client while 1,000 ticks pass.
    thread::spawn(move || for _ in reader.lines().map_while(Result::ok) {});

    // 1,000 ticks at fast4x's 5 ms are about 5 s. The few normal ticks before it are logged as a
    // part-window (`cut=speed`) and skipped here.
    let deadline = Instant::now() + Duration::from_secs(30);
    let line = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match daemon.stderr.recv_timeout(left) {
            Ok(line) if line.starts_with("tick-timer ") && !line.contains(" cut=") => break line,
            Ok(_) => {}
            Err(error) => panic!("no tick-timer line within 30 s: {error:?}"),
        }
    };
    let fields: Vec<(&str, &str)> = line
        .split(' ')
        .skip(1)
        .map(|field| field.split_once('=').expect("key=value"))
        .collect();
    let keys: Vec<&str> = fields.iter().map(|(key, _)| *key).collect();
    assert_eq!(
        keys,
        [
            "ticks",
            "wall_s",
            "step_ms_mean",
            "step_ms_max",
            "send_ms_mean",
            "send_ms_max",
            "over"
        ],
        "{line}"
    );
    let (from, to) = fields[0].1.split_once('-').expect("ticks=FROM-TO");
    let (from, to): (u64, u64) = (from.parse().unwrap(), to.parse().unwrap());
    assert_eq!(to - from, 1000, "{line}");
    let number = |i: usize| -> f64 { fields[i].1.parse().expect("a number") };
    // No tick finishes before its period: 1,000 of them take at least fast4x's 5 s.
    assert!(number(1) >= 5.0, "{line}");
    assert!(number(2) > 0.0, "the step took no time: {line}");
    assert!(number(3) >= number(2), "{line}");
    assert!(number(4) > 0.0, "the encoding took no time: {line}");
    assert!(number(5) >= number(4), "{line}");
    let over: u32 = fields[6].1.parse().expect("a count");
    assert!(over <= 1000, "{line}");
}

/// `designate forage` over the wire: one single-cell rect per bush.
fn send_forage_marks(writer: &mut TcpStream, cells: &[[i32; 3]]) {
    for p in cells {
        send_literal(
            writer,
            format!(
                "{{\"type\":\"designate\",\"kind\":\"forage\",\"rect\":{{\"min\":[{},{},{}],\"max\":[{},{},{}]}}}}\n",
                p[0], p[1], p[2], p[0], p[1], p[2]
            )
            .as_bytes(),
        );
    }
}

/// 13.9 AC 9 end to end: forage marks, a hauler's forage trip and its counted berries all cross the
/// wire.
///
/// The plants are read from the snapshot, never hardcoded: the five nearest the camp are marked,
/// because any one of them may be unreachable and the test is about the wire, not the path. The
/// pile is the standable cell two east of the campfire, found through the mirror.
#[test]
fn forage_marks_reach_the_client_and_a_hauler_streams_a_growing_plant_and_counted_berries() {
    use protocol::{DesignationKind, DwarfJob, ItemKind, PlantState};

    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);
    let camp = snapshot
        .entities
        .iter()
        .find(|entity| entity.kind == protocol::EntityKind::Campfire)
        .expect("the camp has a campfire")
        .pos;
    assert!(!snapshot.plants.is_empty(), "the world grows plants");
    assert!(
        snapshot
            .plants
            .iter()
            .all(|plant| plant.state == PlantState::Ripe),
        "every plant is ripe at tick 0"
    );
    let mut mirror =
        client_core::Mirror::from_snapshot(snapshot.clone()).expect("the snapshot builds a mirror");
    let pile = [[2, 0], [-2, 0], [0, 2], [0, -2], [3, 0], [0, 3]]
        .into_iter()
        .map(|[dx, dy]| [camp[0] + dx, camp[1] + dy, camp[2]])
        .find(|&cell| client_core::is_standable(&mirror, cell))
        .expect("a standable cell near the camp");
    let mut nearest: Vec<[i32; 3]> = snapshot.plants.iter().map(|plant| plant.pos).collect();
    nearest
        .sort_by_key(|p| (p[0] - camp[0]).abs() + (p[1] - camp[1]).abs() + (p[2] - camp[2]).abs());
    nearest.truncate(5);

    send_literal(
        &mut writer,
        format!(
            "{{\"type\":\"place_stockpile\",\"rects\":[{{\"min\":{pile:?},\"max\":{pile:?}}}]}}\n"
        )
        .as_bytes(),
    );
    send_forage_marks(&mut writer, &nearest);
    send_speed(&mut writer, protocol::Speed::Fast4x);

    let (mut marked, mut held, mut growing, mut load, mut stored) =
        (false, None, None, None::<(u64, u32)>, false);
    let mut biggest = 0;
    for _ in 0..6000 {
        let delta = read_delta(&mut reader);
        let tick = delta.tick;
        mirror.apply_delta(delta.clone());
        // `plants` is changes only: a full resend would carry every plant in the world.
        for change in &delta.plants {
            assert!(
                nearest.contains(&change.pos),
                "tick {tick}: a plant outside the marks changed: {change:?}"
            );
        }
        for mark in &delta.designations {
            assert_eq!(mark.kind, DesignationKind::Forage, "tick {tick}: {mark:?}");
            assert!(nearest.contains(&mark.pos), "tick {tick}: {mark:?}");
            marked = true;
        }
        for entity in &delta.entities {
            if entity.profession == Some(protocol::Profession::Hauler)
                && let Some(DwarfJob::Forage { target }) = entity.job
            {
                assert!(nearest.contains(&target));
                held.get_or_insert((entity.id, target));
            }
        }
        if growing.is_none()
            && let Some(change) = delta
                .plants
                .iter()
                .find(|change| change.state == Some(PlantState::Growing))
        {
            growing = Some((tick, change.pos));
            assert_eq!(mirror.plant(change.pos), Some(PlantState::Growing));
        }
        for item in delta
            .items
            .iter()
            .filter(|item| item.kind == ItemKind::Berries && item.count >= 1)
        {
            load.get_or_insert((tick, item.count));
            biggest = biggest.max(item.count);
            if item.pos == pile {
                stored = true;
            }
        }
        if stored {
            break;
        }
    }

    assert!(marked, "a forage designation never reached the client");
    let (holder, _) = held.expect("no hauler ever held a forage job");
    assert!(
        dwarf_professions(&snapshot).contains(&(holder, protocol::Profession::Hauler)),
        "only a hauler forages"
    );
    assert!(
        growing.is_some(),
        "no plant ever turned growing on the wire"
    );
    assert!(load.is_some(), "no berries item with a count ever appeared");
    assert!(stored, "the berries never lay on the pile cell {pile:?}");
    assert!(
        biggest >= 2,
        "five marked bushes and two haulers make a trip of two or more: the count is {biggest}"
    );
    assert!(
        mirror
            .items()
            .any(|item| item.kind == ItemKind::Berries && item.pos == pile && item.count >= 1),
        "the mirror holds the stored berries with their count"
    );
}

/// A forage drag over no ripe bush comes back as `Refusal::Designate { kind: Forage, rect }`: an
/// air rect (no cell) and a camp rect (standable, but the camp box grows no bush).
#[test]
fn a_forage_drag_over_no_ripe_bush_is_refused_on_the_wire_and_marks_nothing() {
    let daemon = Daemon::spawn();
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("write half must clone");
    let mut reader = BufReader::new(stream);
    let snapshot = read_snapshot(&mut reader);
    let camp = snapshot
        .entities
        .iter()
        .find(|entity| entity.kind == protocol::EntityKind::Campfire)
        .expect("the camp has a campfire")
        .pos;
    send_speed(&mut writer, protocol::Speed::Paused);
    let _ = read_delta_with_speed(&mut reader, protocol::Speed::Paused);

    let air = protocol::Rect {
        min: [10, 10, 31],
        max: [10, 10, 31],
    };
    let near_camp = protocol::Rect {
        min: [camp[0] - 1, camp[1] - 1, camp[2]],
        max: [camp[0] + 1, camp[1] + 1, camp[2]],
    };
    for rect in [air, near_camp] {
        send_literal(
            &mut writer,
            format!(
                "{{\"type\":\"designate\",\"kind\":\"forage\",\"rect\":{}}}\n",
                serde_json::to_string(&rect).unwrap()
            )
            .as_bytes(),
        );
        let mut refused = false;
        for _ in 0..50 {
            let delta = read_delta(&mut reader);
            assert!(delta.designations.is_empty(), "a refused drag marked cells");
            if delta.refusals
                == vec![protocol::Refusal::Designate {
                    kind: protocol::DesignationKind::Forage,
                    rect,
                }]
            {
                refused = true;
                break;
            }
        }
        assert!(refused, "no forage refusal for {rect:?}");
    }
}

/// 13.11: a sim-written save with a dwarf walking to the fire, and that dwarf's index.
fn gather_save() -> (sim_core::SaveState, usize) {
    let mut world = sim_core::World::generate(sim_core::DEFAULT_SEED, sim_core::Dims::DEFAULT);
    loop {
        assert!(world.tick() < 3_000, "nobody walked to the fire");
        world.step();
        let save = world.to_save();
        if let Some(walker) = save
            .dwarves
            .iter()
            .position(|dwarf| matches!(dwarf.idle, sim_core::Idle::ToFire { .. }))
        {
            return (save, walker);
        }
    }
}

/// 13.11 AC 7, positive control: the live Load takes a sim-written save with a dwarf walking to
/// the fire, and the walk shows on the wire.
#[test]
fn the_live_load_takes_a_save_with_a_dwarf_walking_to_the_fire() {
    let daemon = Daemon::spawn();
    let (state, walker) = gather_save();
    fs::write(
        daemon.save_path(),
        serde_json::to_vec(&state).expect("encode gather save"),
    )
    .expect("write gather save");
    let stream = daemon.connect();
    let mut writer = stream.try_clone().expect("client write half must clone");
    let mut reader = BufReader::new(stream);
    let _ = read_snapshot(&mut reader);
    send_literal(&mut writer, b"{\"type\":\"load\"}\n");
    let loaded = read_snapshot_after_load(&mut reader);
    assert_eq!(loaded.tick, state.tick);
    let id = state.dwarves[walker].id;
    let entity = loaded
        .entities
        .iter()
        .find(|e| e.id == id)
        .expect("the walker");
    assert_eq!(entity.idle, Some(protocol::IdleKind::Gather));
}

/// 13.11 AC 7: a walk to a fire where no campfire stands is refused.
#[test]
fn a_walk_to_no_campfire_save_is_logged_and_the_daemon_keeps_ticking() {
    let (mut state, walker) = gather_save();
    let fire = sim_core::Pos { x: 1, y: 2, z: 3 };
    state.dwarves[walker].idle = sim_core::Idle::ToFire { fire, waited: 0 };
    let id = state.dwarves[walker].id;
    assert_save_is_rejected_without_stopping_ticks(
        state,
        &format!("save dwarf {id} walks to a fire at 1,2,3 where no campfire stands"),
    );
}

/// 13.11 AC 7: a walk to the fire that has waited out its patience is refused.
#[test]
fn a_walk_to_the_fire_past_its_patience_save_is_logged_and_the_daemon_keeps_ticking() {
    let (mut state, walker) = gather_save();
    let sim_core::Idle::ToFire { fire, .. } = state.dwarves[walker].idle else {
        unreachable!("gather_save returns a walker");
    };
    state.dwarves[walker].idle = sim_core::Idle::ToFire {
        fire,
        waited: sim_core::ARRIVAL_PATIENCE_TICKS,
    };
    let id = state.dwarves[walker].id;
    assert_save_is_rejected_without_stopping_ticks(
        state,
        &format!(
            "save dwarf {id} waited 100 ticks on his walk to the fire, not below the patience"
        ),
    );
}

/// 13.11 Amendment 1 (A1): a walk home at the patience is refused, as a walk to the fire is.
#[test]
fn a_walk_home_past_its_patience_save_is_logged_and_the_daemon_keeps_ticking() {
    let (mut state, walker) = gather_save();
    state.dwarves[walker].idle = sim_core::Idle::ToHome {
        waited: sim_core::ARRIVAL_PATIENCE_TICKS,
    };
    let id = state.dwarves[walker].id;
    assert_save_is_rejected_without_stopping_ticks(
        state,
        &format!("save dwarf {id} waited 100 ticks on his walk home, not below the patience"),
    );
}

/// 13.11 AC 7: a dwarf holding a job while napping is refused; the sim-written save with the job
/// held loads (`the_live_load_takes_a_save_holding_a_meal_of_either_kind` is a job holder's).
#[test]
fn a_job_holder_napping_save_is_logged_and_the_daemon_keeps_ticking() {
    let (mut state, _) = meal_save(true);
    assert!(
        state.dwarves[0].current_job.is_some(),
        "dwarf 0 holds his meal"
    );
    let job = state.dwarves[0].current_job.unwrap();
    state.dwarves[0].idle = sim_core::Idle::Nap { until: 0 };
    assert_save_is_rejected_without_stopping_ticks(
        state,
        &format!("save dwarf 0 holds job {job} while idle (Nap {{ until: 0 }})"),
    );
}
