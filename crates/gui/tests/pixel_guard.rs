//! The only tests in this workspace that assert what the client actually DREW.
//!
//! Every other guard here stops one level short of the picture: `bench_contract.rs` greps source
//! text, `a_mesh_drawn_tree_hides_no_terrain_face` reads emitted mesh masks, and
//! `lighting_keys_change_the_live_scene_and_its_readout` reads the values handed to the renderer.
//! Each is the right test for its own question, and none of them can see a frame. Story 10.7 shipped
//! three findings that only a picture could catch -- black quads at trunk bases that every geometry
//! count called healthy, a campfire still glowing with its light switched off, and an "after the fix"
//! artifact that was really the rejected fix -- so the gap is measured, not theoretical.
//!
//! These run the REAL binaries: a real daemon, the real client, a real Vulkan device (lavapipe in the
//! devpod), and a decoded PNG. That costs about a minute each, which is why every test here is
//! `#[ignore]`d and `scripts/gate.sh` runs them explicitly in its FULL tier only. The fast tier names
//! them in its SKIPPED list, exactly as it names `serve.rs`: a check that did not run is a coverage
//! hole, never a clean result.
//!
//! ORACLES ARE HAND-WRITTEN AND DELIBERATELY NOT DERIVED from the constants they guard, in the style
//! of `APPROVED_PEAK` and `APPROVED_DOWNWARD_FLOOR`. Each names the measurement it was set from and
//! the states it must separate.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// `--frames 160` is the story's own capture recipe. It is not arbitrary: the capture's motion
/// health floor panics if too few ticks are observed, and software rendering observes roughly a
/// third of them.
const FRAMES: &str = "160";
/// A `--static-world` capture has no ticks to wait for: the world is paused before the countdown
/// starts and the motion floor does not apply. Measured 2026-11-12 on lavapipe, fresh daemon per
/// capture: every static flag set this file uses gave the same PNG, byte for byte, at 160, 20 and
/// 10 frames (the two noon `--select` close-ups vary run to run, equally at 160 and at 10). A
/// frame is ~0.58 s here, so 160 of them cost ~95 s per capture against ~20 s for 10.
const STATIC_FRAMES: &str = "10";
const DAEMON_TIMEOUT: Duration = Duration::from_secs(30);

/// The luminance the story's `lumstats.py` computes, integer arithmetic and all, so a figure printed
/// by this guard can be compared directly against every figure in the story record.
fn mean_luminance(pixels: &[[u8; 4]]) -> f32 {
    let total: u64 = pixels
        .iter()
        .map(|p| (p[0] as u64 * 299 + p[1] as u64 * 587 + p[2] as u64 * 114) / 1000)
        .sum();
    total as f32 / pixels.len() as f32
}

/// Mean Rec.601 luminance for a fixed screen rectangle, matching `11-1-signoff/creases.py`.
/// The literal windows and expected values are the hand-measured instrument contract, rather than
/// values derived from the camera's components: this test has to notice when Bevy silently skips
/// SSAO because MSAA was re-enabled.
fn rec601_mean(pixels: &[[u8; 4]], width: usize, rect: (usize, usize, usize, usize)) -> f32 {
    let (x0, y0, x1, y1) = rect;
    let mut total = 0_u64;
    for y in y0..y1 {
        for x in x0..x1 {
            let [r, g, b, _] = pixels[y * width + x];
            total += (r as u64 * 299 + g as u64 * 587 + b as u64 * 114) / 1000;
        }
    }
    total as f32 / ((x1 - x0) * (y1 - y0)) as f32
}

/// Fraction of a rectangle at or above near-white, as a percentage. `Bloom`'s composite mode is
/// what this separates: `EnergyConserving` moves energy OUT of bright cores, so it LOWERS this;
/// `Additive` adds energy and raises it. Nothing else in the frame distinguishes the two presets.
fn rec601_near_white_percent(
    pixels: &[[u8; 4]],
    width: usize,
    rect: (usize, usize, usize, usize),
) -> f32 {
    const NEAR_WHITE: u32 = 230;
    let (x0, y0, x1, y1) = rect;
    let mut hits = 0_u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let [r, g, b, _] = pixels[y * width + x];
            if (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000 >= NEAR_WHITE {
                hits += 1;
            }
        }
    }
    100.0 * hits as f32 / ((x1 - x0) * (y1 - y0)) as f32
}

fn rec601_median(pixels: &[[u8; 4]], width: usize, rect: (usize, usize, usize, usize)) -> u8 {
    let (x0, y0, x1, y1) = rect;
    let mut values = Vec::with_capacity((x1 - x0) * (y1 - y0));
    for y in y0..y1 {
        for x in x0..x1 {
            let [r, g, b, _] = pixels[y * width + x];
            values.push(((r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000) as u8);
        }
    }
    values.sort_unstable();
    values[values.len() / 2]
}

/// Mean four-neighbour Laplacian of Rec.601 luma, matching 11.2's `sharpness.py` instrument.
fn rec601_lap_mean(pixels: &[[u8; 4]], width: usize, rect: (usize, usize, usize, usize)) -> f32 {
    let luma = |x: usize, y: usize| {
        let [r, g, b, _] = pixels[y * width + x];
        (r as i32 * 299 + g as i32 * 587 + b as i32 * 114) / 1000
    };
    let (x0, y0, x1, y1) = rect;
    let mut total = 0_i64;
    let mut count = 0_i64;
    for y in (y0 + 1)..(y1 - 1) {
        for x in (x0 + 1)..(x1 - 1) {
            total += i64::from(
                (4 * luma(x, y)
                    - luma(x - 1, y)
                    - luma(x + 1, y)
                    - luma(x, y - 1)
                    - luma(x, y + 1))
                .abs(),
            );
            count += 1;
        }
    }
    total as f32 / count as f32
}

fn rec601_peak(pixels: &[[u8; 4]], width: usize, rect: (usize, usize, usize, usize)) -> u8 {
    let (x0, y0, x1, y1) = rect;
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| pixels[y * width + x]))
        .map(|[r, g, b, _]| ((r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000) as u8)
        .max()
        .expect("a non-empty measurement window")
}

fn rec601_count_at_least(
    pixels: &[[u8; 4]],
    width: usize,
    rect: (usize, usize, usize, usize),
    threshold: u8,
) -> usize {
    let (x0, y0, x1, y1) = rect;
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| pixels[y * width + x]))
        .filter(|[r, g, b, _]| {
            ((u32::from(*r) * 299 + u32::from(*g) * 587 + u32::from(*b) * 114) / 1000)
                >= u32::from(threshold)
        })
        .count()
}

struct Daemon {
    child: Child,
    port: u16,
}

impl Daemon {
    /// Binds port 0 and reports what it got, following `simd/tests/serve.rs`: reserving a port here
    /// and handing the number on loses races against sibling agents holding the fixed port.
    fn spawn() -> Self {
        Self::spawn_in(None)
    }

    /// `spawn`, with the daemon's working directory (where it writes `frostvein.save`) set.
    fn spawn_in(dir: Option<&std::path::Path>) -> Self {
        let simd = PathBuf::from(env!("CARGO_BIN_EXE_gui"))
            .parent()
            .expect("the gui binary must sit in a directory")
            .join("simd");
        assert!(
            simd.exists(),
            "the daemon binary is missing at {simd:?}. `cargo test -p gui` alone does not build \
             simd; scripts/gate.sh runs the full `cargo test` first, which does. A missing daemon \
             is a COVERAGE HOLE and must fail loudly rather than skip."
        );
        let mut command = Command::new(&simd);
        command
            .args(["0", "--dims", "128,128,32"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(dir) = dir {
            command.current_dir(dir);
        }
        let mut child = command.spawn().expect("simd must start");
        let stdout = child.stdout.take().expect("simd stdout must be piped");
        let (sender, receiver): (_, Receiver<String>) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let line = match receiver.recv_timeout(DAEMON_TIMEOUT) {
            Ok(line) => line,
            Err(error) => {
                let _ = child.kill();
                panic!("simd never printed its listening line: {error:?}");
            }
        };
        let port = line
            .trim_end()
            .strip_prefix("listening on 127.0.0.1:")
            .expect("simd must print the expected listening line")
            .parse()
            .expect("simd must print a numeric port");
        Self { child, port }
    }

    /// 13.11 (Wolf, 2026-12-07: freeze the dwarves): a fresh daemon whose every dwarf stands by
    /// the fire for good, so idle life moves nobody before the tick-120 freeze and a lens guard
    /// reads the lens, not where the crew wandered. Done through the daemon's own save and load,
    /// editing only each dwarf's `idle`, in a scratch directory of its own.
    fn spawn_with_the_crew_held() -> Self {
        static RUN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "frostvein-pixel-guard-held-{}-{}",
            std::process::id(),
            RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("a scratch directory for the save");
        let daemon = Self::spawn_in(Some(&dir));
        let stream = TcpStream::connect(("127.0.0.1", daemon.port)).expect("connect to simd");
        stream
            .set_read_timeout(Some(DAEMON_TIMEOUT))
            .expect("a read timeout");
        let mut writer = stream.try_clone().expect("a write half");
        let mut lines = BufReader::new(stream).lines();
        let _snapshot = lines.next().expect("the first snapshot");
        let save = dir.join("frostvein.save");
        writer
            .write_all(b"{\"type\":\"save\"}\n")
            .expect("send save");
        let started = std::time::Instant::now();
        let mut state: serde_json::Value = loop {
            assert!(started.elapsed() < DAEMON_TIMEOUT, "simd wrote no save");
            if let Ok(text) = std::fs::read_to_string(&save)
                && let Ok(state) = serde_json::from_str(&text)
            {
                break state;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        for dwarf in state["dwarves"].as_array_mut().expect("saved dwarves") {
            dwarf["idle"] = serde_json::json!({"AtFire": {"until": u64::MAX}});
            // 13.11 review patch pass: a loaded dwarf walks out any path he was saved with, at the
            // fire or not. The save lands on tick 3, mid-walk for dwarves 0-2; once the crew walks
            // out to home spots (P13), they walked 7 cells off by tick 80 and the bloom and select
            // guards read a moving crew. With the path dropped, all five stand still to tick 80.
            dwarf["path"] = serde_json::json!([]);
        }
        std::fs::write(&save, state.to_string()).expect("write the held save");
        writer
            .write_all(b"{\"type\":\"load\"}\n")
            .expect("send load");
        // Positive: the loaded world sends every dwarf standing by the fire.
        let held = lines
            .map_while(Result::ok)
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(&line).ok())
            .find(|message| message["type"] == "snapshot")
            .expect("the snapshot after the load");
        let dwarves: Vec<&serde_json::Value> = held["entities"]
            .as_array()
            .expect("entities")
            .iter()
            .filter(|entity| entity["kind"] == "dwarf")
            .collect();
        assert!(
            !dwarves.is_empty() && dwarves.iter().all(|dwarf| dwarf["idle"] == "gather"),
            "the held crew must load standing by the fire: {dwarves:?}"
        );
        daemon
    }

    /// One real client run, decoded. The exit status is deliberately NOT asserted: the all-off
    /// capture always exits 101 because its intentional darkness trips `WARM_PIXEL_FLOOR`
    /// ("capture contains fewer than 3000 warm-lit pixels"), not the near-white ceiling.
    /// `write_png_before_validate` leaves its PNG on disk first. Asserting success here would make
    /// this guard fail for a reason that has nothing to do with the pixels it came to read -- and
    /// "raise the ceiling so my run goes green" is exactly what 10.7's AC7 forbids.
    fn capture(&self, label: &str, extra: &[&str]) -> (Vec<[u8; 4]>, usize, usize) {
        let out = std::env::temp_dir().join(format!(
            "frostvein-pixel-guard-{}-{label}.png",
            std::process::id()
        ));
        let frames = if extra.contains(&"--static-world") {
            STATIC_FRAMES
        } else {
            FRAMES
        };
        let mut command = Command::new(env!("CARGO_BIN_EXE_gui"));
        command
            .arg(self.port.to_string())
            .args(["--headless", "--frames", frames])
            .args(["--capture", out.to_str().expect("a utf-8 scratch path")])
            .args(extra)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let status = command.status().expect("the client must run");
        assert!(
            out.exists(),
            "the client wrote no PNG for {label} (exit {status:?}); every capture in this project \
             saves before it validates, so a missing file is a real failure, not the expected 101"
        );
        let image = image::open(&out)
            .unwrap_or_else(|error| panic!("the {label} capture must decode: {error}"))
            .to_rgba8();
        let (width, height) = (image.width() as usize, image.height() as usize);
        let pixels = image.pixels().map(|pixel| pixel.0).collect::<Vec<_>>();
        let _ = std::fs::remove_file(&out);
        (pixels, width, height)
    }
}

/// AC2 and AC3, on the rendered frame rather than on the camera components.
///
/// A DELTA between an AO-on and an AO-off capture, not a level against a fixed ceiling. The level
/// version shipped first and the code review measured what was wrong with it: bloom brightens this
/// same window by +1.77 Rec.601 while AO darkens it by only -0.62, so the AO-off case cleared the
/// 69.75 ceiling by 0.38 only because bloom was holding it up. With `--fx-off ao,bloom` the terrace
/// reads 68.403 -- under the ceiling with SSAO ABSENT. The guard survived that state only through
/// its open-snow clause, which the story describes as an unrelated control; any later change that
/// darkens this window by more than 0.38 would have taken the stated mechanism out entirely, and
/// 11.2 (fog) and 11.3 (day/night) are the next two stories. A delta cannot be propped up by an
/// effect it does not measure.
///
/// Measured on `6140ca3`, fresh daemon per capture, Rec.601 integer luma:
///   AO on   terrace mean 69.499 / 69.511   (same-build floor 0.012)
///   AO off  terrace mean 70.142 / 70.125   (same-build floor 0.017)
///   delta   0.62-0.64 against a floor of 0.017 -- about 36x
/// The 0.30 floor below sits roughly halfway, ~18x the noise and ~half the signal.
///
/// Re-enabling MSAA makes Bevy's SSAO extractor `return` out of its whole loop and skip EVERY
/// camera while the frame still renders and the process still exits 0. That restores the AO-off
/// reading on the AO-ON capture, collapsing the delta; this oracle is what notices.
#[test]
#[ignore = "renders two real frames; scripts/gate.sh runs it in the full tier"]
fn ambient_occlusion_darkens_terrace_creases_and_msaa_cannot_silently_disable_it() {
    const TERRACE: (usize, usize, usize, usize) = (860, 190, 1060, 290);
    const OPEN_SNOW_LL: (usize, usize, usize, usize) = (180, 620, 380, 700);
    const OPEN_SNOW_LR: (usize, usize, usize, usize) = (950, 590, 1150, 670);
    /// Minimum Rec.601 darkening SSAO must produce in the terrace window.
    const SSAO_TERRACE_DARKENING_FLOOR: f32 = 0.30;
    /// The two open-snow windows are CONTROLS: expected post-stack values, asserted by equality,
    /// so a re-baseline is neither weaker nor stronger than the value it replaces. They track
    /// deliberate changes to the frame and would catch drift that is not one.
    ///
    /// Both were 116 until 2026-09-19, then 93 when Wolf ruled the camera exposure 9.7 -> 10.5
    /// EV100 at 11.1a's code review. 11.2's haze now splits them: LL is inside the fog volume's
    /// depth and reads 91, LR is not and holds at 93. THE TWO WINDOWS NO LONGER SHARE A VALUE,
    /// which is why this is two constants -- a single one would have to be wrong about one of them.
    ///
    /// LL 93 -> 91 is Wolf's ruling on issue #119, the haze being a deliberate frame change. The
    /// alternative -- tuning `FOG_DENSITY_FACTOR` until the old control passed -- was rejected:
    /// that lets a validity figure drive the art. Attribution is measured, not assumed: with
    /// `--fx-off dof` LL still reads 91, with `--fx-off haze` it returns to 93.
    /// Measured on the guard's own flags (`--static-world --lights-steady --subdiv 4`), one fresh
    /// daemon per capture, FOUR same-build captures: LL 91/91/91/91, spread 0.
    /// AO's terrace darkening still clears its floor at 0.431 (floor 0.30).
    ///
    /// RE-BASELINED 91 -> 55 (LR 93 -> 57) by 11.3's moon ruling (7,000 -> 750 lux, 2026-09-25):
    /// the open snow darkened with the key, which is what the ruling asked for. Measured on the
    /// guard's own run; darkening then read 0.561, still clear of 0.30. Two boot captures of that
    /// build were `cmp`-identical, so the same-build spread is still 0.
    ///
    /// RE-BASELINED 55 -> 60 (LR 57 -> 59) by 11.3's night haze ruling (gain 14, 2026-09-26): the
    /// haze now scatters the moon 14x and lifts open snow in BOTH windows, so LR is no longer
    /// outside its reach. Measured on the full gate's own run of `b4a4b9d`; darkening 0.451.
    ///
    /// RE-BASELINED 60 -> 59 (LR 59 -> 57) by 13.9's berry bushes (Task 0 Q1/Q5 ruled, Wolf ruled
    /// the re-baseline 2026-11-22). Four bushes now stand in the LL window, so these windows pin
    /// the bush look too: a later bush change moves them. Attributed, not assumed: the same build
    /// (`f80e6e62`) with bush drawing switched off reads 60/59, with bushes 59/57 on the full
    /// gate's own run and on a fresh capture. Masking the bush pixels alone leaves LL at 59, so the
    /// shift includes the shading round the bushes. Darkening 0.498.
    const CONTROL_OPEN_SNOW_LL_MEDIAN: u8 = 59;
    /// Was outside the haze's reach until the night gain -- see `CONTROL_OPEN_SNOW_LL_MEDIAN`.
    const CONTROL_OPEN_SNOW_LR_MEDIAN: u8 = 57;

    // ONE DAEMON PER CAPTURE, and this is load-bearing for a delta. `--static-world` freezes the
    // world at whatever tick it has reached when the client connects, so a second capture against
    // a daemon that has been running through the first freezes a LATER world -- different dwarf
    // positions, measured as if they were the effect. A freshly spawned daemon lands on the same
    // tick every time (measured: tick 40, four runs in a row).
    let (on, width, _height) = Daemon::spawn().capture(
        "ambient-occlusion-on",
        &["--static-world", "--lights-steady", "--subdiv", "4"],
    );
    let (off, _width, _height) = Daemon::spawn().capture(
        "ambient-occlusion-off",
        &[
            "--static-world",
            "--lights-steady",
            "--subdiv",
            "4",
            "--fx-off",
            "ao",
        ],
    );

    let on_terrace = rec601_mean(&on, width, TERRACE);
    let off_terrace = rec601_mean(&off, width, TERRACE);
    let darkening = off_terrace - on_terrace;
    let open_snow_ll_median = rec601_median(&on, width, OPEN_SNOW_LL);
    let open_snow_lr_median = rec601_median(&on, width, OPEN_SNOW_LR);
    println!(
        "AC2/AC3 pixel guard (Rec.601): terrace mean AO-on={on_terrace:.3} AO-off={off_terrace:.3} \
         darkening={darkening:.3}; open-snow LL/LR median={open_snow_ll_median}/{open_snow_lr_median}"
    );

    assert!(
        darkening >= SSAO_TERRACE_DARKENING_FLOOR,
        "SSAO must darken the terrace creases: AO-on mean={on_terrace:.3}, AO-off mean={off_terrace:.3}, \
         darkening={darkening:.3}, below the {SSAO_TERRACE_DARKENING_FLOOR:.2} floor. Either SSAO is \
         not reaching the camera, or MSAA is silently disabling Bevy's SSAO extractor."
    );
    // NOT an AO-independent control, and the review measured that: AO moves these medians 117 -> 116
    // on its own, by the same ~0.6 Rec.601 it moves the terrace. What they pin is the POST-STACK
    // state of a window with no emitter in it, so a change that brightens flat snow is caught. The
    // "AO acts on creases, not globally" reading this clause once carried is NOT supported --
    // issue #106 carries that AC-bar defect.
    assert_eq!(
        open_snow_ll_median, CONTROL_OPEN_SNOW_LL_MEDIAN,
        "the all-effects-on open-snow-LL median must hold at its post-stack control"
    );
    assert_eq!(
        open_snow_lr_median, CONTROL_OPEN_SNOW_LR_MEDIAN,
        "the all-effects-on open-snow-LR median must hold at its post-stack control"
    );
}

/// AC4, on the rendered frame. The guard the Project Structure table promised and the story never
/// wrote: before this, bloom's only regression net was a component-presence assertion, so a preset
/// change or a silent post-process skip was caught by no pixel anywhere.
///
/// `--fx-off bloom` is the control, and it is a control for BLOOM'S MARGINAL contribution only:
/// removing the `Bloom` component does not remove the `Hdr` it `#[require]`s, so `Hdr` is on in
/// both halves. That is deliberate and is why `--fx-off bloom` uses a plain `remove` while
/// `--fx-off ao` also drops its prepasses.
///
/// Measured on `6140ca3`, fresh daemon per capture, camp window (500,400)-(760,620), Rec.601:
///   bloom on   median 95 / 95     mean 120.334 / 120.288   (floors 0 and 0.046)
///   bloom off  median 82 / 82     mean 113.427 / 113.435   (floors 0 and 0.008)
///   delta      median +13, mean +6.88
/// The floors below are ~half the signal and orders above the noise.
///
/// The HALO, not the bright tail. `Bloom::default()` is `NATURAL`/`EnergyConserving`, which
/// REDISTRIBUTES energy out of bright cores rather than adding any, so p90 actually FALLS by a
/// level or two. An AC asking the bright tail to rise was unsatisfiable by construction; this
/// measures the signature the chosen composite mode actually has.
#[test]
#[ignore = "renders two real frames; scripts/gate.sh runs it in the full tier"]
fn bloom_lifts_the_camp_halo_without_brightening_open_snow() {
    const CAMP: (usize, usize, usize, usize) = (500, 400, 760, 620);
    const OPEN_SNOW_LL: (usize, usize, usize, usize) = (180, 620, 380, 700);
    const OPEN_SNOW_LR: (usize, usize, usize, usize) = (950, 590, 1150, 670);
    /// Minimum Rec.601 rise bloom must produce in the camp halo.
    const BLOOM_HALO_MEDIAN_FLOOR: i32 = 6;
    const BLOOM_HALO_MEAN_FLOOR: f32 = 3.0;
    /// Minimum near-white FALL separating `EnergyConserving` from `Additive`.
    ///
    /// RE-BASELINED 0.10 -> 0.00 on 2026-09-20, from two measured distributions rather than from
    /// a number that happens to pass. This guard's own flags, one fresh daemon per capture, all
    /// frozen at tick 120:
    ///
    ///   EnergyConserving (shipped), n=18: fall +0.0490 .. +0.1451, mean +0.1040, range 0.0961
    ///   Additive (`OLD_SCHOOL`),    n=4:  fall -0.3147 .. -0.2448, mean -0.2736, range 0.0699
    ///
    /// The two modes sit on OPPOSITE SIDES OF ZERO with a 0.29 pp gap, so the statistic separates
    /// them well; the old bar was simply in the wrong place. 0.10 sat BELOW the mean of the real
    /// distribution, which is why it failed about one run in four no matter how deterministic the
    /// capture became -- a bar inside its own signal's spread is a coin flip, not a guard.
    ///
    /// WHY ZERO, AND WHY THE FIRST ANSWER WAS WRONG. This was first set to 0.02, one noise spread
    /// below the lowest fall in an EIGHT-pair sample (min 0.0822, spread 0.0577). Ten further runs
    /// put the minimum at 0.0490 and the range at 0.0961 -- the tail ran well below what eight
    /// samples showed, and 0.02 was left carrying 0.30 spreads of margin rather than the ~1.0 it
    /// was chosen for. Eight samples were not a floor either.
    ///
    /// Zero is not a weaker bar here, because THIS CLAUSE GUARDS THE MODE, NOT THE STRENGTH.
    /// `Additive` RAISES near-white, so the sign alone separates the modes and zero still kills
    /// `OLD_SCHOOL` by 0.2448 pp. A bloom that is merely weak is caught by
    /// [`BLOOM_HALO_MEDIAN_FLOOR`] and [`BLOOM_HALO_MEAN_FLOOR`] in this same test, which ran at
    /// 12 and 6.3 against bars of 6 and 3.0. Requiring a specific fall MAGNITUDE here bought
    /// nothing those two do not already cover, and cost the margin twice over.
    ///
    /// NOT a bar loosened to pass a failing run. The signal shrank ~3x (0.32 pp on `6140ca3`)
    /// because Wolf ruled the exposure 9.7 -> 10.5 EV100 at 11.1a's review -- a deliberate change
    /// to the frame, exactly as the `CONTROL_OPEN_SNOW_*` medians tracked it 116 -> 93. Those
    /// controls were tracked and this floor was not, which is the whole of the second half of
    /// issue #111.
    const BLOOM_NEAR_WHITE_FALL_FLOOR: f32 = 0.00;

    // One daemon per capture: the camp window is where the lantern-carrying dwarves walk, so a
    // shared daemon's later freeze tick lands them somewhere else and the delta measures that
    // instead of bloom. This is issue #105's mechanism, one level down.
    // 13.11 Amendment 1: the crew is held still, as the DoF guard's is (Wolf, 2026-12-07). The
    // strolls and the wider leash walked lanterns out of `CAMP` by the freeze: the median rise
    // read 5 unheld, 7 held (mean rise 4.10 and 4.06, both over its bar either way).
    // Review patch pass: that hold leaked (saved paths walked on, see `spawn_with_the_crew_held`).
    // After P13 the leak read 5 again (mean 3.82); held for real it reads 11 (mean 4.41).
    let (on, width, _height) = Daemon::spawn_with_the_crew_held().capture(
        "bloom-on",
        &["--static-world", "--lights-steady", "--subdiv", "4"],
    );
    let (off, _width, _height) = Daemon::spawn_with_the_crew_held().capture(
        "bloom-off",
        &[
            "--static-world",
            "--lights-steady",
            "--subdiv",
            "4",
            "--fx-off",
            "bloom",
        ],
    );

    let on_median = i32::from(rec601_median(&on, width, CAMP));
    let off_median = i32::from(rec601_median(&off, width, CAMP));
    let on_mean = rec601_mean(&on, width, CAMP);
    let off_mean = rec601_mean(&off, width, CAMP);
    let median_rise = on_median - off_median;
    let mean_rise = on_mean - off_mean;
    println!(
        "AC4 pixel guard (Rec.601): camp median bloom-on={on_median} bloom-off={off_median} \
         rise={median_rise}; camp mean bloom-on={on_mean:.3} bloom-off={off_mean:.3} rise={mean_rise:.3}"
    );

    assert!(
        median_rise >= BLOOM_HALO_MEDIAN_FLOOR,
        "bloom must lift the camp halo: median rose {median_rise} (on={on_median}, off={off_median}), \
         below the {BLOOM_HALO_MEDIAN_FLOOR} floor. Bloom is not reaching the camera, or the post-process \
         stack is being skipped."
    );
    assert!(
        mean_rise >= BLOOM_HALO_MEAN_FLOOR,
        "bloom must lift the camp halo: mean rose {mean_rise:.3} (on={on_mean:.3}, off={off_mean:.3}), \
         below the {BLOOM_HALO_MEAN_FLOOR:.1} floor."
    );
    // THE PRESET, not just the presence. A swap to `OLD_SCHOOL` leaves the component in place and
    // still lifts the halo -- it is `Additive`, so it ADDS energy rather than redistributing it --
    // and it SURVIVED this guard's first version, which is how this assertion came to exist. The
    // near-white fraction is what separates the two composite modes: `EnergyConserving` moves
    // energy out of the bright cores and LOWERS it, `Additive` raises it.
    // Measured on `6140ca3` WITH `--lights-steady`: bloom-on 5.1573 / 5.1766 %, bloom-off
    // 5.4930 / 5.4738 % -- a fall of about 0.32 pp against a same-build floor of 0.019. THOSE
    // FIGURES ARE SUPERSEDED: they predate the 9.7 -> 10.5 EV100 exposure ruling, which cut the
    // fall to ~0.1084 pp. See BLOOM_NEAR_WHITE_FALL_FLOOR for the current distributions.
    // THE FLAG IS REQUIRED FOR THIS CLAUSE and the guard's first version omitted it. The camp is
    // the emitter window: its near-white swings about 1.44 pp between same-build captures while
    // the flicker runs free, which is FOUR TIMES this signal. Run unpinned once, this assertion
    // read bloom-on 5.5839 % against bloom-off 4.5577 % -- bloom apparently RAISING near-white by
    // 1.03 pp -- and failed. It was measuring the flicker phase, not the composite mode.
    let on_near_white = rec601_near_white_percent(&on, width, CAMP);
    let off_near_white = rec601_near_white_percent(&off, width, CAMP);
    println!(
        "AC4 pixel guard (Rec.601): camp near-white bloom-on={on_near_white:.4}% \
         bloom-off={off_near_white:.4}%"
    );
    let near_white_fall = off_near_white - on_near_white;
    assert!(
        near_white_fall >= BLOOM_NEAR_WHITE_FALL_FLOOR,
        "bloom must REDISTRIBUTE energy out of the bright cores, not add it: camp near-white went \
         {off_near_white:.4}% -> {on_near_white:.4}%, a fall of {near_white_fall:+.4} pp against \
         the {BLOOM_NEAR_WHITE_FALL_FLOOR} floor. A RISE (negative) means the composite mode is \
         no longer EnergyConserving -- check the preset. A fall that is merely SMALL means bloom \
         has weakened or the frame moved under this floor -- measure both distributions before \
         touching the number."
    );

    // Only emitters and their halo may BRIGHTEN. These windows hold no emitter; bloom darkens them
    // by a level, which is the EnergyConserving signature, and the bar is that they do not rise.
    // Measured with the haze OFF (Wolf, 2026-09-26): 11.3's 14x night haze lights the LL window,
    // and bloom spread that veil into it, 59 -> 60, on every run. The lit haze is not an emitter
    // this claim is about, so the pair removes it rather than loosening the bar.
    let (on_clear, _width, _height) = Daemon::spawn().capture(
        "bloom-on-haze-off",
        &[
            "--static-world",
            "--lights-steady",
            "--subdiv",
            "4",
            "--fx-off",
            "haze",
        ],
    );
    let (off_clear, _width, _height) = Daemon::spawn().capture(
        "bloom-off-haze-off",
        &[
            "--static-world",
            "--lights-steady",
            "--subdiv",
            "4",
            "--fx-off",
            "bloom,haze",
        ],
    );
    for (name, rect) in [("LL", OPEN_SNOW_LL), ("LR", OPEN_SNOW_LR)] {
        let on_snow = i32::from(rec601_median(&on_clear, width, rect));
        let off_snow = i32::from(rec601_median(&off_clear, width, rect));
        println!(
            "AC4 pixel guard (Rec.601): open-snow {name} haze-off bloom-on={on_snow} bloom-off={off_snow}"
        );
        assert!(
            on_snow <= off_snow,
            "bloom must not brighten emitter-free open snow: {name} median went {off_snow} -> {on_snow}"
        );
    }
}

/// AC1/AC2/AC5/AC6: a physical-looking aperture is a silent no-op at this world scale, so this
/// guard reads the frame rather than only checking that the component exists.
#[test]
#[ignore = "renders two real frames; scripts/gate.sh runs it in the full tier"]
fn dof_softens_the_far_ridge_while_retaining_camp_focus_and_stars() {
    const FAR_RIDGE: (usize, usize, usize, usize) = (450, 120, 900, 250);
    const CAMP: (usize, usize, usize, usize) = (500, 400, 760, 620);
    const SKY: (usize, usize, usize, usize) = (60, 10, 460, 110);
    let (on, width, _) = Daemon::spawn().capture(
        "dof-on",
        &["--static-world", "--lights-steady", "--subdiv", "4"],
    );
    let (off, _, _) = Daemon::spawn().capture(
        "dof-off",
        &[
            "--static-world",
            "--lights-steady",
            "--subdiv",
            "4",
            "--fx-off",
            "dof",
        ],
    );
    let far_on = rec601_lap_mean(&on, width, FAR_RIDGE);
    let far_off = rec601_lap_mean(&off, width, FAR_RIDGE);
    let camp_on = rec601_lap_mean(&on, width, CAMP);
    let camp_off = rec601_lap_mean(&off, width, CAMP);
    let far_fall = (far_off - far_on) / far_off;
    let camp_fall = (camp_off - camp_on) / camp_off;
    let ratio = far_fall / camp_fall.max(0.0001);
    let on_peak = rec601_peak(&on, width, SKY);
    let off_peak = rec601_peak(&off, width, SKY);
    println!(
        "AC1/AC2/AC5 pixel guard (Rec.601): far {far_off:.4}->{far_on:.4} ({far_fall:.3}), \
         camp {camp_off:.4}->{camp_on:.4} ({camp_fall:.3}), ratio={ratio:.3}, sky peak {off_peak}->{on_peak}"
    );
    assert!(
        far_off - far_on > 0.0182,
        "far-ridge fall must exceed its 0.0182 same-build floor"
    );
    assert!(
        ratio >= 3.0,
        "far-ridge fractional fall {far_fall:.3} must be >=3x camp {camp_fall:.3}"
    );
    assert!(
        camp_on >= camp_off * 0.90,
        "camp focus retained {camp_on:.4}/{camp_off:.4}"
    );
    assert!(
        on_peak.abs_diff(off_peak) <= 3,
        "sky peak moved {off_peak}->{on_peak}; max is 3"
    );
}

/// AC4 repeats the depth separation at the working zoom instead of treating boot framing as a
/// universal proof. A focal value derived from the transform follows this change without a second
/// framing formula.
#[test]
#[ignore = "renders two real frames; scripts/gate.sh runs it in the full tier"]
fn dof_keeps_depth_separation_at_distance_40() {
    const FAR_RIDGE: (usize, usize, usize, usize) = (450, 120, 900, 250);
    const CAMP: (usize, usize, usize, usize) = (500, 400, 760, 620);
    let flags = [
        "--static-world",
        "--lights-steady",
        "--subdiv",
        "4",
        "--distance",
        "40",
    ];
    // 13.11 (Wolf, 2026-12-07): the crew is held still. On `main` all five stood on the camp
    // floor at the freeze; idle life walked some onto the terraces at the back of `CAMP`, out of
    // focus, and the ratio fell 3.30 to 2.93 with the far-ridge fall unchanged (0.521).
    let (on, width, _) = Daemon::spawn_with_the_crew_held().capture("dof-distance-40-on", &flags);
    let (off, _, _) = Daemon::spawn_with_the_crew_held().capture(
        "dof-distance-40-off",
        &[
            "--static-world",
            "--lights-steady",
            "--subdiv",
            "4",
            "--distance",
            "40",
            "--fx-off",
            "dof",
        ],
    );
    let far_on = rec601_lap_mean(&on, width, FAR_RIDGE);
    let far_off = rec601_lap_mean(&off, width, FAR_RIDGE);
    let camp_on = rec601_lap_mean(&on, width, CAMP);
    let camp_off = rec601_lap_mean(&off, width, CAMP);
    let far_fall = (far_off - far_on) / far_off;
    let camp_fall = (camp_off - camp_on) / camp_off;
    let ratio = far_fall / camp_fall.max(0.0001);
    println!(
        "AC4 pixel guard (Rec.601): far {far_off:.4}->{far_on:.4} ({far_fall:.3}), \
         camp {camp_off:.4}->{camp_on:.4} ({camp_fall:.3}), ratio={ratio:.3}"
    );
    assert!(
        far_off - far_on > 0.0182,
        "far-ridge fall must exceed the same-build floor"
    );
    // 13.11 (Wolf, 2026-12-07, option 1): the bar is 2.5, set from the held-crew reading. The
    // ratio follows where the five dwarf sprites sit inside `CAMP` (they carry much of its fine
    // detail): 3.49 at 11.2, 3.30 on `main` at 13.11's start, 2.93 with idle life unheld, 2.775
    // with the crew held on their spawn cells. Focus pushed to twice the distance reads 0.651
    // (a scratch build of that sabotage, crew held). Review patch pass: with saved paths dropped
    // too (the hold had let a dwarf saved mid-walk walk on), 2.891.
    assert!(
        ratio >= 2.5,
        "distance-40 far/camp fractional ratio {ratio:.3} is below 2.5"
    );
}

/// Mean absolute per-channel difference of one rectangle between two frames of the same size.
fn window_diff(
    a: &[[u8; 4]],
    b: &[[u8; 4]],
    width: usize,
    rect: (usize, usize, usize, usize),
) -> f32 {
    let (x0, y0, x1, y1) = rect;
    let mut total = 0_u64;
    for y in y0..y1 {
        for x in x0..x1 {
            for c in 0..3 {
                total += u64::from(a[y * width + x][c].abs_diff(b[y * width + x][c]));
            }
        }
    }
    total as f32 / (3 * (x1 - x0) * (y1 - y0)) as f32
}

/// Mean colour of a rectangle as CHROMATICITY (each channel over the channel sum). Lighting
/// scales a tunic's brightness and the warm sun pulls every chromaticity toward orange, so a
/// distance in RGB or a hue angle calls a lit purple "red"; what survives is which of two frames'
/// windows lies nearer a given table colour.
fn chromaticity_mean(
    pixels: &[[u8; 4]],
    width: usize,
    rect: (usize, usize, usize, usize),
) -> [f32; 3] {
    let (x0, y0, x1, y1) = rect;
    let mut sum = [0_u64; 3];
    for y in y0..y1 {
        for x in x0..x1 {
            for c in 0..3 {
                sum[c] += u64::from(pixels[y * width + x][c]);
            }
        }
    }
    let total = (sum[0] + sum[1] + sum[2]) as f32;
    sum.map(|c| c as f32 / total)
}

fn chromaticity_of_hex(rgb: [u8; 3]) -> [f32; 3] {
    let total = rgb.iter().map(|c| f32::from(*c)).sum::<f32>();
    rgb.map(|c| f32::from(c) / total)
}

fn chromaticity_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f32>()
        .sqrt()
}

impl Daemon {
    /// The colour id the daemon's snapshot gives dwarf `id`, read off the wire the client reads.
    fn dwarf_colour(&self, id: u64) -> String {
        let stream = std::net::TcpStream::connect(("127.0.0.1", self.port))
            .expect("the daemon must accept a probe connection");
        let mut line = String::new();
        BufReader::new(stream)
            .read_line(&mut line)
            .expect("the daemon must send its snapshot first");
        let snapshot: serde_json::Value = serde_json::from_str(&line).expect("a json snapshot");
        snapshot["entities"]
            .as_array()
            .expect("entities")
            .iter()
            .find(|entity| entity["kind"] == "dwarf" && entity["id"] == id)
            .and_then(|entity| entity["identity"]["colour"].as_str())
            .expect("the dwarf must carry an identity colour")
            .to_owned()
    }
}

/// The approved tunic hexes (`12-2-signoff/draft.md`), by wire name. Written out here, not read from
/// the client, so the guard is an independent oracle for what the client paints.
fn tunic_hex(colour: &str) -> [u8; 3] {
    match colour {
        "red" => [0xB2, 0x3A, 0x34],
        "gold" => [0xD6, 0xA4, 0x2C],
        "green" => [0x3E, 0x92, 0x4C],
        "blue" => [0x3C, 0x62, 0xBA],
        "purple" => [0x80, 0x4C, 0xA8],
        other => panic!("unknown colour id {other}"),
    }
}

/// The instrument test for `--select`, and AC5 on the rendered model: two captures that select
/// different dwarves must frame different dwarves, so the centre window changes, and each dwarf's
/// tunic window must lie nearer his own approved tunic colour than the OTHER dwarf's window does.
///
/// That is a RELATIVE rule, weaker than Task 4's "nearer its own table colour than the other's",
/// and it is the one Wolf accepted (12.2 review, 2026-10-01): the absolute rule fails on the real
/// frame, where the red dwarf's window [0.4275, 0.2947, 0.2778] lies 0.2334 from red but 0.2129
/// from purple and 0.2128 from gold. The relative rule still kills an all-red sabotage (0.020).
///
/// Distance 4 and DoF off, so neither the selection zoom nor blur is in the comparison. One fresh
/// daemon per capture (the world is the same: a fresh daemon freezes at the same tick and seeds
/// the same identities); `--clock 8`, not the noon 12: at noon the exposure washes every tunic to about (195, 160, 165) and red and purple read alike (measured), while at 8 the two windows' chromaticities are 0.36/0.31/0.32 and 0.43/0.29/0.28.
#[test]
#[ignore = "renders two real frames; scripts/gate.sh runs it in the full tier"]
fn select_frames_a_different_dwarf_per_id_and_wears_his_own_colour() {
    const DWARF: (usize, usize, usize, usize) = (540, 170, 740, 390);
    /// Tunic-only windows (skirt cloth; no beard, skin or pack) at distance 4, read off the
    /// captures. NOTE: tied to `DEFAULT_SEED`'s dwarf positions and poses at the freeze.
    /// 13.11 re-pin (was (614,304,646,332) and (592,266,628,300)): idle dwarves now stand
    /// elsewhere when the world freezes, and both selected dwarves are framed from behind in the
    /// same pose, so one skirt window serves both; the old dwarf-2 window fell on his pack.
    /// 13.11 Amendment 1 re-pin (was (640,314,656,330) for both): the strolls moved both dwarves
    /// off it (margins 0.017 / -0.001 held, -0.003 / -0.0004 unheld). The crew is now held, so
    /// idle tuning no longer moves these windows: dwarf 0 faces the camera (his purple shoulder),
    /// dwarf 2 shows his back (red, below the shoulders). One shared window peaked at 0.026.
    /// Review patch pass re-pin (was (610,264,626,280) / (606,290,622,306)): that hold leaked.
    /// A dwarf saved mid-walk walked his path out after the load, so those windows were read off
    /// a crew still moving. Held for real (paths dropped), both dwarves stand at their tick-3 cells,
    /// framed from behind in one pose again, and the dev window serves both once more: it is the
    /// best of a scan of shared 16x16 windows over the torso and skirt.
    const TUNIC_A: (usize, usize, usize, usize) = (640, 314, 656, 330);
    const TUNIC_B: (usize, usize, usize, usize) = TUNIC_A;
    /// Chromaticity margin by which each tunic window must lie nearer its own table colour than
    /// the OTHER dwarf's window does (the relative rule; see the doc comment above).
    /// Measured 0.040 / 0.077 on the shipped tunics; with every dwarf painted red, dwarf 0 reads
    /// 0.020. The floor sits between. 13.11, in the new window: shipped 0.044 / 0.049, every
    /// tunic painted red -0.003 / -0.007 (a scratch build of the sabotage). Amendment 1, crew
    /// held, the windows above: shipped 0.039 / 0.056, every tunic painted red 0.005 / -0.0005.
    /// Review patch pass, crew held for real, the shared window: shipped 0.055 / 0.049, every
    /// tunic painted red 0.004 / -0.012 (a scratch build of the sabotage).
    const TUNIC_MARGIN_FLOOR: f32 = 0.03;
    /// Mean per-channel change the centre window must show between the two selections.
    const WINDOW_CHANGE_FLOOR: f32 = 5.0;
    let flags = |id: &'static str| {
        [
            "--static-world",
            "--lights-steady",
            "--subdiv",
            "4",
            "--clock",
            "8",
            "--fx-off",
            "dof",
            "--distance",
            "4",
            "--select",
            id,
        ]
    };
    let daemon_a = Daemon::spawn_with_the_crew_held();
    let colour_a = daemon_a.dwarf_colour(0);
    let (a, width, _) = daemon_a.capture("select-a", &flags("0"));
    let daemon_b = Daemon::spawn_with_the_crew_held();
    let colour_b = daemon_b.dwarf_colour(2);
    let (b, _, _) = daemon_b.capture("select-b", &flags("2"));
    assert_ne!(
        colour_a, colour_b,
        "the two selected dwarves must differ in colour"
    );
    let change = window_diff(&a, &b, width, DWARF);
    let (chroma_a, chroma_b) = (
        chromaticity_mean(&a, width, TUNIC_A),
        chromaticity_mean(&b, width, TUNIC_B),
    );
    let (table_a, table_b) = (
        chromaticity_of_hex(tunic_hex(&colour_a)),
        chromaticity_of_hex(tunic_hex(&colour_b)),
    );
    // How much nearer each window lies to its own dwarf's table colour than the OTHER window does.
    let margin_a =
        chromaticity_distance(chroma_b, table_a) - chromaticity_distance(chroma_a, table_a);
    let margin_b =
        chromaticity_distance(chroma_a, table_b) - chromaticity_distance(chroma_b, table_b);
    println!(
        "--select guard: window change {change:.3}; dwarf 0 ({colour_a}) chromaticity {chroma_a:?} \
         margin {margin_a:.4}; dwarf 2 ({colour_b}) {chroma_b:?} margin {margin_b:.4}"
    );
    assert!(
        change >= WINDOW_CHANGE_FLOOR,
        "--select 0 and --select 2 frame the same picture (window change {change:.3})"
    );
    assert!(
        margin_a >= TUNIC_MARGIN_FLOOR,
        "dwarf 0's tunic ({colour_a}) is not nearer {colour_a} than dwarf 2's is: margin {margin_a:.4}"
    );
    assert!(
        margin_b >= TUNIC_MARGIN_FLOOR,
        "dwarf 2's tunic ({colour_b}) is not nearer {colour_b} than dwarf 0's is: margin {margin_b:.4}"
    );
}

/// #136, on the rendered frame: a selected dwarf at the closest zoom must be sharp.
///
/// The same capture twice, DoF on and `--fx-off dof`, one fresh daemon each. The window is sized to
/// the dwarf's figure at distance 4 (the composition push puts him left of centre); the rest of it
/// is flat noon snow, so the Laplacian is his.
///
/// RED, measured on `5d0cacf` (before the fix): see the story's Debug Log for the ratio.
#[test]
#[ignore = "renders two real frames; scripts/gate.sh runs it in the full tier"]
fn a_selected_dwarf_at_the_closest_zoom_is_sharp_with_dof_on() {
    const DWARF: (usize, usize, usize, usize) = (540, 170, 740, 390);
    /// AC7: DoF-on sharpness must be at least this fraction of the DoF-off sharpness.
    const SHARPNESS_FLOOR: f32 = 0.8;
    let flags = [
        "--static-world",
        "--lights-steady",
        "--subdiv",
        "4",
        "--clock",
        "12",
        "--select",
        "0",
        "--distance",
        "4",
    ];
    let (on, width, _) = Daemon::spawn().capture("select-dof-on", &flags);
    let (off, _, _) = Daemon::spawn().capture(
        "select-dof-off",
        &[&flags[..], &["--fx-off", "dof"]].concat(),
    );
    let sharp_on = rec601_lap_mean(&on, width, DWARF);
    let sharp_off = rec601_lap_mean(&off, width, DWARF);
    let ratio = sharp_on / sharp_off;
    println!(
        "#136 pixel guard (Rec.601 Laplacian): dwarf window DoF-off {sharp_off:.4} DoF-on \
         {sharp_on:.4} ratio={ratio:.3}"
    );
    assert!(
        ratio >= SHARPNESS_FLOOR,
        "a selected dwarf at distance 4 blurs under DoF: sharpness ratio {ratio:.3} \
         ({sharp_on:.4}/{sharp_off:.4}) is below {SHARPNESS_FLOOR}"
    );
}

/// AC7/AC8: volume haze must raise distant level AND lower its local contrast without dimming sky.
#[test]
#[ignore = "renders two real frames; scripts/gate.sh runs it in the full tier"]
fn haze_lifts_and_softens_the_far_valley_without_swallowing_the_sky() {
    const FAR_RIDGE: (usize, usize, usize, usize) = (450, 120, 900, 250);
    const SKY: (usize, usize, usize, usize) = (60, 10, 460, 110);
    let (on, width, _) = Daemon::spawn().capture(
        "haze-on",
        &["--static-world", "--lights-steady", "--subdiv", "4"],
    );
    let (off, _, _) = Daemon::spawn().capture(
        "haze-off",
        &[
            "--static-world",
            "--lights-steady",
            "--subdiv",
            "4",
            "--fx-off",
            "haze",
        ],
    );
    let far_on = rec601_median(&on, width, FAR_RIDGE);
    let far_off = rec601_median(&off, width, FAR_RIDGE);
    let lap_on = rec601_lap_mean(&on, width, FAR_RIDGE);
    let lap_off = rec601_lap_mean(&off, width, FAR_RIDGE);
    let sky_on = rec601_median(&on, width, SKY);
    let sky_off = rec601_median(&off, width, SKY);
    let stars_on = rec601_count_at_least(&on, width, SKY, 150);
    let stars_off = rec601_count_at_least(&off, width, SKY, 150);
    let lap_fall = (lap_off - lap_on) / lap_off;
    println!(
        "AC7/AC8 pixel guard (Rec.601): far median {far_off}->{far_on}, lap {lap_off:.4}->{lap_on:.4} ({lap_fall:.3}), \
         sky median {sky_off}->{sky_on}, stars>=150 {stars_off}->{stars_on}"
    );
    assert!(
        far_on >= far_off + 10,
        "far-ridge median must rise >=10: {far_off}->{far_on}"
    );
    assert!(
        lap_fall >= 0.15,
        "far-ridge contrast must fall >=15%: {lap_fall:.3}"
    );
    // Non-empty FIRST: 0 == 0 would certify a sky with no stars in it at all.
    assert!(
        stars_off > 0,
        "no stars in the haze-off capture, so there is nothing for the haze to preserve"
    );
    assert_eq!(
        stars_on, stars_off,
        "haze must leave bright star count unchanged"
    );
    assert!(
        sky_on.abs_diff(sky_off) <= 1,
        "sky median moved {sky_off}->{sky_on}; max is 1"
    );
}

impl Daemon {
    /// One real client run, returning its `gui dwarves:` line. Stderr is captured rather than
    /// discarded, which is where the startup instrument prints.
    ///
    /// THE EXIT STATUS IS ASSERTED, NOT DISCARDED. It was discarded, and that hid a client which
    /// panicked on every run of both callers below: they passed `--frames 60` while the capture's
    /// own floor demands 100 delivered ticks, so the process died moments after printing the line
    /// these tests grep for. Every assertion passed on the output of a crashed process, which is
    /// manufactured evidence rather than a missing test -- the worse of the two.
    fn dwarf_report(&self, extra: &[&str]) -> String {
        // The scratch name is derived from `extra`, which carries an ABSOLUTE PATH under
        // `--assets`. Joining that raw put `/` inside the file NAME, so `PathBuf::join` addressed
        // directories that do not exist and the screenshot was silently never written.
        let slug = extra
            .join("_")
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>();
        let out = std::env::temp_dir().join(format!(
            "frostvein-dwarf-report-{}-{slug}.png",
            std::process::id(),
        ));
        let result = Command::new(env!("CARGO_BIN_EXE_gui"))
            .arg(self.port.to_string())
            .args([
                "--headless",
                "--capture",
                out.to_str().expect("a utf-8 path"),
            ])
            .args(extra)
            .stdout(Stdio::null())
            .output()
            .expect("the client must run");
        let _ = std::fs::remove_file(&out);
        let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
        assert!(
            result.status.success(),
            "the client must exit cleanly for its startup line to be evidence of anything; it \
             exited {:?} with args {extra:?}\n{stderr}",
            result.status.code()
        );
        stderr
            .lines()
            .find(|line| line.starts_with("gui dwarves:"))
            .unwrap_or("<no dwarf line printed>")
            .to_string()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// AC10: the dwarf's startup line, driven through the real binary and proved to MOVE.
///
/// A well-formedness assertion would pass against a hardcoded string. The state this varies is the
/// slice: the dwarves stand at z 9, so a run cut at z 5 draws none of them. Same binary, same
/// daemon, one flag apart.
///
/// The zero case is the one worth having. Reporting `meshes=0` is the instrument admitting it drew
/// nothing; going SILENT there is what it did before the tree and dwarf reports were given separate
/// readiness flags, and a line that only appears when things worked is not an instrument.
///
/// It costs a 600-frame run: below the cut there are no dwarves, so the report waits out
/// `TREE_REPORT_DEADLINE_FRAMES` rather than firing on success.
#[test]
#[ignore = "drives the real binary; scripts/gate.sh runs it in the full tier"]
fn the_dwarf_startup_line_reports_what_was_actually_drawn() {
    let daemon = Daemon::spawn();

    let above = daemon.dwarf_report(&["--subdiv", "1", "--z", "9", "--frames", FRAMES]);
    // Was 700 frames. Below the cut there is no dwarf to report on, so this run cannot fire on
    // success and must wait out the report deadline -- which used to be counted only in FRAMES and
    // so cost this software renderer over three minutes (0.313 s/frame, measured 2026-09-08). The
    // deadline now also trips on wall clock, so FRAMES is past it with room to spare.
    let below = daemon.dwarf_report(&["--subdiv", "1", "--z", "5", "--frames", FRAMES]);
    println!("AC10 dwarf line: above the cut {above:?} / below {below:?}");

    assert_eq!(
        above, "gui dwarves: meshes=5 scenes_loaded=true source=embedded",
        "with the slice at the dwarves' own level the line must name all five and say the \
         authored scene loaded"
    );
    assert_eq!(
        below, "gui dwarves: meshes=0 scenes_loaded=true source=embedded",
        "cut below them the line must still appear and report ZERO. Silence here would mean the \
         instrument only speaks when it has good news."
    );
    assert_ne!(
        above, below,
        "the line must change with the state it claims to report"
    );
}

/// AC8: a miner logs `clip dig` and a hauler logs `clip carry`, each followed by `clip walk`, from
/// the REAL daemon through the REAL gui binary. The deliberate RED is the bridge sending `job: None`.
///
/// The test's own client sends the three designation commands of `first_delivery.py` (a 4x7 channel
/// block east of the fire, a 3x3 stockpile near it) at Normal speed -- the speed a player has, and
/// the one where the dwarves still reach the work well inside the run -- and keeps its socket open
/// and drained for the whole gui run, because the daemon stops simulating for nobody.
///
/// Who is a miner and who a hauler comes off the wire snapshot, never a hardcoded id.
///
/// THE EXIT STATUS IS NOT THE RESULT HERE. The capture's own range checks may make the gui exit
/// non-zero (the exit was 0 in the measured run, but nothing here depends on it); the stderr lines
/// are what is read.
///
/// N = 100, measured on this devpod (lavapipe, 2026-10-03, debug build, Normal speed): the client
/// ran ~0.6 s/frame and a 100-frame run took ~60 s. Every required line (dig/walk for both miners,
/// carry/walk for both haulers) was already present with `--frames 20` and even `--frames 1`: the
/// run is bound by the capture waiting for its delivered-tick floor, not by the frame count, so the
/// lines arrive early and N=100 is a wide margin. N is wall-clock-coupled to the daemon (ticks are
/// delivered in real time), so a heavily loaded machine delivers fewer ticks per frame; the margin
/// is what absorbs that, and the failure message prints every clip line seen so a miss is legible.
///
/// N = 200 since the 12.5 review: a `clip` line is printed by the clip CHOICE, above the asset, so
/// those lines alone stay green when Dig or Carry never binds. `drive_dwarf_walk` reports a clip
/// that never loaded with `STALLED` at frame 180, so the run must outlast that check to read it.
#[test]
#[ignore = "drives the real binary; scripts/gate.sh runs it in the full tier"]
fn a_miner_logs_dig_and_a_hauler_logs_carry_from_a_real_daemon() {
    const WORK_FRAMES: &str = "200";
    let daemon = Daemon::spawn();
    let stream = TcpStream::connect(("127.0.0.1", daemon.port)).expect("test client must connect");
    let mut writer = stream.try_clone().expect("write half must clone");
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).expect("a snapshot line");
    let snapshot: protocol::Snapshot = serde_json::from_str(&line).expect("snapshot must parse");
    let professions: BTreeMap<u32, protocol::Profession> = snapshot
        .entities
        .iter()
        .filter(|e| e.kind == protocol::EntityKind::Dwarf)
        .map(|e| (e.id, e.profession.expect("every dwarf has a profession")))
        .collect();
    let ids_of = |wanted| {
        professions
            .iter()
            .filter(|(_, p)| **p == wanted)
            .map(|(id, _)| *id)
            .collect::<Vec<_>>()
    };
    let (miners, haulers, woodcutters) = (
        ids_of(protocol::Profession::Miner),
        ids_of(protocol::Profession::Hauler),
        ids_of(protocol::Profession::Woodcutter),
    );
    assert!(
        !miners.is_empty() && !haulers.is_empty() && !woodcutters.is_empty(),
        "the crew needs a miner, a hauler and a woodcutter: {professions:?}"
    );

    let camp = snapshot
        .entities
        .iter()
        .find(|e| e.kind == protocol::EntityKind::Campfire)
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
    // The first fully standable 3x3 a few cells from the fire (first_delivery.py's search).
    let (px, py) = (3..12)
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
    for command in [
        r#"{"type":"designate","kind":"channel","rect":{"min":[65,61,9],"max":[68,67,9]}}"#
            .to_string(),
        format!(
            r#"{{"type":"place_stockpile","rects":[{{"min":[{px},{py},{cz}],"max":[{},{},{cz}]}}]}}"#,
            px + 2,
            py + 2
        ),
        // 12.8 AC7: tree A of DEFAULT_SEED, the woodcutter's cut.
        r#"{"type":"designate","kind":"cut","rect":{"min":[73,59,12],"max":[73,59,12]}}"#
            .to_string(),
        r#"{"type":"set_speed","speed":"normal"}"#.to_string(),
    ] {
        writeln!(writer, "{command}").expect("command must write");
    }
    writer.flush().expect("commands must flush");
    // Drain the deltas so the daemon never blocks on a full socket while the gui runs. The drawn
    // woodcutter trails the wire, and a cut lasts 5 s: measured idle on this devpod, he was drawn at
    // the trunk 4.1 s into it (wire work 22.4 s, `clip cut` 26.5 s). Lavapipe's ~0.55 s frames are
    // clamped to Bevy's 0.25 s virtual delta, so his walk runs at under half speed, and under the
    // full gate's load he missed the cut entirely. So the sim pauses for HOLD while the wire says he
    // works the cut: a paused swing holds and the walker still catches up. Then it resumes, so his
    // `clip walk` follows.
    const HOLD: Duration = Duration::from_secs(30);
    let woodcutter_ids = woodcutters.clone();
    let mut resume = writer.try_clone().expect("write half must clone");
    let drain = std::thread::spawn(move || {
        let mut held = false;
        for line in reader.lines().map_while(Result::ok) {
            let cutting = !held
                && serde_json::from_str::<serde_json::Value>(&line).is_ok_and(|delta| {
                    delta["entities"].as_array().is_some_and(|entities| {
                        entities.iter().any(|e| {
                            e["id"]
                                .as_u64()
                                .is_some_and(|id| woodcutter_ids.contains(&(id as u32)))
                                && e["state"] == "work"
                                && e["job"].get("cut").is_some()
                        })
                    })
                });
            if cutting {
                held = true;
                let _ = writeln!(resume, r#"{{"type":"set_speed","speed":"paused"}}"#);
                let mut later = resume.try_clone().expect("write half must clone");
                std::thread::spawn(move || {
                    std::thread::sleep(HOLD);
                    let _ = writeln!(later, r#"{{"type":"set_speed","speed":"normal"}}"#);
                });
            }
        }
    });

    let out = std::env::temp_dir().join(format!(
        "frostvein-pixel-guard-{}-work-clips.png",
        std::process::id()
    ));
    let result = Command::new(env!("CARGO_BIN_EXE_gui"))
        .arg(daemon.port.to_string())
        .args(["--headless", "--frames", WORK_FRAMES])
        .args(["--capture", out.to_str().expect("a utf-8 scratch path")])
        .stdout(Stdio::null())
        .output()
        .expect("the client must run");
    let _ = std::fs::remove_file(&out);
    drop(writer);
    drop(daemon);
    let _ = drain.join();

    // `gui dwarf {id} clip {walk|dig|carry|cut}`, in print order.
    let stderr = String::from_utf8_lossy(&result.stderr);
    let clips: Vec<(u32, &str)> = stderr
        .lines()
        .filter_map(|l| {
            let rest = l.strip_prefix("gui dwarf ")?;
            let (id, clip) = rest.split_once(" clip ")?;
            Some((id.parse().ok()?, clip.trim()))
        })
        .collect();
    let lines_for = |id: u32| {
        clips
            .iter()
            .filter(|(i, _)| *i == id)
            .map(|(_, c)| *c)
            .collect::<Vec<_>>()
    };
    // True when `first` is logged and a `walk` is logged after it.
    let returns_to_walk = |id: u32, first: &str| {
        let seen = lines_for(id);
        seen.iter()
            .position(|c| *c == first)
            .is_some_and(|at| seen[at..].contains(&"walk"))
    };
    let counts = |ids: &[u32], clip: &str| {
        ids.iter()
            .map(|id| (*id, lines_for(*id).iter().filter(|c| **c == clip).count()))
            .collect::<Vec<_>>()
    };
    println!(
        "AC8 clip lines (gui exit {:?}): miners dig {:?} walk {:?}; haulers carry {:?} walk {:?}; woodcutters cut {:?} walk {:?}",
        result.status.code(),
        counts(&miners, "dig"),
        counts(&miners, "walk"),
        counts(&haulers, "carry"),
        counts(&haulers, "walk"),
        counts(&woodcutters, "cut"),
        counts(&woodcutters, "walk"),
    );
    let miner = miners.iter().find(|id| returns_to_walk(**id, "dig"));
    assert!(
        miner.is_some(),
        "no miner {miners:?} logged `clip dig` followed by `clip walk`; clip lines seen: {clips:?}"
    );
    let hauler = haulers.iter().find(|id| returns_to_walk(**id, "carry"));
    assert!(
        hauler.is_some(),
        "no hauler {haulers:?} logged `clip carry` followed by `clip walk`; clip lines seen: {clips:?}"
    );
    let woodcutter = woodcutters.iter().find(|id| returns_to_walk(**id, "cut"));
    assert!(
        woodcutter.is_some(),
        "no woodcutter {woodcutters:?} logged `clip cut` followed by `clip walk`; clip lines seen: {clips:?}"
    );
    assert!(
        stderr.contains("clips Walk, Dig, Carry, Cut"),
        "the startup line must name all four clips:\n{stderr}"
    );
    let stalled: Vec<&str> = stderr.lines().filter(|l| l.contains("STALLED")).collect();
    assert!(
        stalled.is_empty(),
        "the dwarf animation stalled -- a clip was chosen that never played: {stalled:?}"
    );
}

/// 8.3's haul instrument, through the real binary: a fresh world has no stockpile, so a capture
/// that says it is of a delivered haul must FAIL, and say why. Dropping the flag's wiring anywhere
/// between the parser and the assertion turns this green-exit, which this test refuses.
#[test]
#[ignore = "drives the real binary; scripts/gate.sh runs it in the full tier"]
fn expect_haul_fails_a_world_with_no_stone_on_a_stockpile() {
    let daemon = Daemon::spawn();
    let out =
        std::env::temp_dir().join(format!("frostvein-expect-haul-{}.png", std::process::id()));
    let output = Command::new(env!("CARGO_BIN_EXE_gui"))
        .arg(daemon.port.to_string())
        .args(["--headless", "--frames", FRAMES, "--expect-haul"])
        .args(["--capture", out.to_str().expect("a utf-8 scratch path")])
        .output()
        .expect("the client must run");
    let _ = std::fs::remove_file(&out);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stdout.contains("items on stockpile=0"),
        "the motion line must report the count it judged: {stdout}"
    );
    assert!(
        !output.status.success() && stderr.contains("capture observed no stone on a stockpile"),
        "a world with no delivered stone must fail --expect-haul by name (exit {:?}): {stderr}",
        output.status
    );
}

/// 12.6 AC9, through the real binary against a real daemon: `--select 2 --trade hauler` sends the
/// command, and the daemon's word comes back as a change in the MIRROR, which is what prints the
/// `trade` line. The `sent` line alone proves nothing (it is printed at send), and the `trade` line
/// alone could not be told from a stale dwarf, so the test needs both, in that order, once each.
///
/// Dwarf 2 is Bifur, a miner, at DEFAULT_SEED. The exit status is not the result: the lines are.
/// Deliberate RED (a scratch worktree, because `cargo test -p gui` does not rebuild `simd`): the
/// simd `SetProfession` arm doing nothing leaves the `sent` line and no `trade` line.
///
/// N = 100, measured on this devpod (lavapipe, 2026-10-05, debug build, fresh daemon per run): both
/// lines were already present with `--frames 1`, 5, 20 and 60, and every run took ~53 s. The run is
/// bound by the capture waiting for its delivered-tick floor, not by the frame count (as in
/// `a_miner_logs_dig_and_a_hauler_logs_carry_from_a_real_daemon`), so the round trip fits inside
/// that wait at any N. 100 is margin for a machine that delivers fewer ticks per frame.
#[test]
#[ignore = "drives the real binary; scripts/gate.sh runs it in the full tier"]
fn a_trade_set_from_the_gui_comes_back_on_the_wire() {
    const TRADE_FRAMES: &str = "100";
    let daemon = Daemon::spawn();
    let out = std::env::temp_dir().join(format!(
        "frostvein-pixel-guard-{}-trade.png",
        std::process::id()
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_gui"))
        .arg(daemon.port.to_string())
        .args([
            "--headless",
            "--subdiv",
            "4",
            "--select",
            "2",
            "--trade",
            "hauler",
        ])
        .args(["--frames", TRADE_FRAMES])
        .args(["--capture", out.to_str().expect("a utf-8 scratch path")])
        .stdout(Stdio::null())
        .output()
        .expect("the client must run");
    let _ = std::fs::remove_file(&out);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let lines: Vec<&str> = stderr.lines().collect();
    let position = |wanted: &str| {
        lines
            .iter()
            .enumerate()
            .filter(|(_, line)| **line == wanted)
            .map(|(index, _)| index)
            .collect::<Vec<_>>()
    };
    let sent = position("gui sent set_profession dwarf 2 hauler");
    let came_back = position("gui dwarf 2 trade hauler");
    assert_eq!(
        sent.len(),
        1,
        "--trade must send exactly one set_profession (exit {:?}):\n{stderr}",
        output.status
    );
    assert_eq!(
        came_back.len(),
        1,
        "the daemon's word must come back as exactly one `gui dwarf 2 trade hauler` line, printed \
         from the mirror (exit {:?}):\n{stderr}",
        output.status
    );
    assert!(
        sent[0] < came_back[0],
        "the trade line must follow the sent line:\n{stderr}"
    );
}

/// Issue #77: a capture cut below every dwarf must not demand motion its own slice cannot draw.
#[test]
#[ignore = "drives the real binary; scripts/gate.sh runs it in the full tier"]
fn a_capture_below_the_dwarves_skips_motion_but_still_writes_a_png() {
    let daemon = Daemon::spawn();
    let out = std::env::temp_dir().join(format!(
        "frostvein-below-dwarf-capture-{}.png",
        std::process::id()
    ));
    let result = Command::new(env!("CARGO_BIN_EXE_gui"))
        .arg(daemon.port.to_string())
        .args(["--headless", "--capture"])
        .arg(out.to_str().expect("a utf-8 scratch path"))
        // FRAMES, not 700: the report deadline now trips on wall clock too. See the note in
        // `the_dwarf_startup_line_reports_what_was_actually_drawn`.
        .args(["--subdiv", "1", "--z", "5", "--frames", FRAMES])
        .output()
        .expect("the client must run");
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        result.status.success(),
        "a capture below every dwarf must exit cleanly; it exited {:?}\n{stderr}",
        result.status.code()
    );
    assert!(
        out.exists(),
        "the below-dwarf capture must leave its requested PNG on disk"
    );
    std::fs::remove_file(out).expect("the temporary capture must be removable");
}

/// AC6: the startup line reports the RESOLVED asset source, and it MOVES.
///
/// `source=embedded` used to be a hardcoded word. It printed `embedded` with `--assets` pointed
/// anywhere, which is the same shape as 10.1's constant guard that stayed green while the bench
/// camera was rolled 110 degrees: text the mechanism cannot move.
///
/// THE ASSERTION THAT MATTERS IS `scenes_loaded=true` ON THE DISK RUN, not the changed label. A
/// label can be made to move by printing a different string; `scenes_loaded=true` can only be true
/// if the client actually resolved and decoded a `.glb` through the disk path. The directory is
/// this repo's own `assets/`, so the BYTES are identical to the embedded ones and the only thing
/// under test is where they were read from -- AC2 is the separate measurement that different bytes
/// produce a different frame.
#[test]
#[ignore = "drives the real binary; scripts/gate.sh runs it in the full tier"]
fn the_startup_line_reports_the_resolved_asset_source() {
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets")
        .canonicalize()
        .expect("the repo's own assets/ directory must exist");
    // 13.11 re-pin: one fresh daemon per run, as every capture here has. Idle dwarves now take
    // ramps (#186), so on one shared daemon the second run starts later and a dwarf had climbed
    // above `--z 9` (`meshes=4`): the count followed the daemon's uptime, not the asset source.
    let embedded = Daemon::spawn().dwarf_report(&["--subdiv", "1", "--z", "9", "--frames", FRAMES]);
    let from_disk = Daemon::spawn().dwarf_report(&[
        "--subdiv",
        "1",
        "--z",
        "9",
        "--frames",
        FRAMES,
        "--assets",
        assets.to_str().expect("a utf-8 path"),
    ]);
    println!("AC6 source line: embedded {embedded:?} / disk {from_disk:?}");

    assert_eq!(
        embedded, "gui dwarves: meshes=5 scenes_loaded=true source=embedded",
        "with no flag the client must read the blobs compiled into it, and say so"
    );
    assert_eq!(
        from_disk,
        format!(
            "gui dwarves: meshes=5 scenes_loaded=true source=disk:{}",
            assets.display()
        ),
        "under --assets the line must name the directory actually read -- and `scenes_loaded=true` \
         is the half that cannot be faked by printing a different string"
    );
    assert_ne!(
        embedded, from_disk,
        "the line must change when the source changes; it used to print `embedded` either way"
    );
}

/// AC11, on the frame rather than on the flag.
///
/// The permanent component test proves the toggles reach the values the renderer READS. It cannot
/// prove the renderer then draws differently, and it could not have caught what Wolf found from the
/// seat: with every source switched off the campfire still glowed, because a light-bearing entity
/// owns a `PointLight` AND a baked emissive face and only the light was being switched. `warm_lit`
/// is the instrument that sees it -- the emissive faces are `srgb_u8(255, 173, 92)`, unmistakably
/// warm -- and on the shipped build with everything off it must read exactly ZERO.
#[test]
#[ignore = "renders real frames; scripts/gate.sh runs it in the full tier"]
fn switching_every_light_off_darkens_the_frame_and_leaves_no_emitter_glowing() {
    let daemon = Daemon::spawn();
    let (lit, _, _) = daemon.capture("all-on", &["--subdiv", "1"]);
    let (dark, _, _) = daemon.capture(
        "all-off",
        &[
            "--subdiv",
            "1",
            "--lights-off",
            "sun,campfire,torches,lanterns,ambient",
        ],
    );

    let lit_mean = mean_luminance(&lit);
    let dark_mean = mean_luminance(&dark);
    let warm = gui::capture::warm_lit_pixels(&dark);
    println!(
        "AC11 pixel guard: all-on mean={lit_mean:.3} all-off mean={dark_mean:.3} \
         drop={:.3} warm-lit-when-dark={warm}",
        lit_mean - dark_mean
    );

    // Hand-written, NOT derived from any lighting constant. Measured 2026-09-03 on this build:
    // all-on 101.1, all-off 13.2, a drop of ~87.9, against a same-build noise floor of 0.16.
    // 40.0 sits far above the noise and far below the signal, so it separates "the lights do
    // work" from "the toggles are inert" without pinning today's exposure.
    // LOWERED 40 -> 20 by 11.3's moon ruling (7,000 -> 750 lux, 2026-09-25): all-on fell to 49.9,
    // all-off held 13.2, so the drop fell to 36.8. 20 keeps both properties: 125x the 0.16 noise,
    // and 16.8 under the signal.
    const ALL_OFF_DROP_FLOOR: f32 = 20.0;
    assert!(
        lit_mean - dark_mean > ALL_OFF_DROP_FLOOR,
        "switching every source off must visibly darken the frame: {lit_mean:.3} -> {dark_mean:.3} \
         is a drop of {:.3}, at or under the {ALL_OFF_DROP_FLOOR} floor. A toggle that moves the \
         renderer's inputs but not the picture is the inert mechanism this guard exists for.",
        lit_mean - dark_mean
    );
    assert_eq!(
        warm, 0,
        "with every light off NOTHING may still glow. Wolf found this from the seat: \"if I turn \
         all lights off there is still light emitter in the campfire's place\". A source owns a \
         point light AND a baked emissive face; switching only the light leaves the face lit, and \
         {warm} warm pixels is that defect returning."
    );
}

/// AC9: the approved candidate A must turn the same frozen valley from moonlit to daylight.
#[test]
#[ignore = "renders real frames; scripts/gate.sh runs it in the full tier"]
fn night_turns_into_day_on_the_rendered_frame() {
    let night_daemon = Daemon::spawn();
    let (night, width, height) = night_daemon.capture(
        "clock-night",
        &[
            "--static-world",
            "--lights-steady",
            "--subdiv",
            "4",
            "--clock",
            "22",
        ],
    );
    drop(night_daemon);
    let day_daemon = Daemon::spawn();
    let (day, day_width, day_height) = day_daemon.capture(
        "clock-noon",
        &[
            "--static-world",
            "--lights-steady",
            "--subdiv",
            "4",
            "--clock",
            "12",
        ],
    );
    assert_eq!((width, height), (day_width, day_height));
    let night_ground = gui::capture::median_ground_luminance(&night, width as u32, height as u32);
    let day_ground = gui::capture::median_ground_luminance(&day, width as u32, height as u32);
    let sky = (60, 10, 460, 110);
    let night_stars = rec601_lap_mean(&night, width, sky);
    let day_stars = rec601_lap_mean(&day, width, sky);
    println!(
        "AC9 clock frame: ground {night_ground} -> {day_ground}; sky-stars {night_stars:.4} -> {day_stars:.4}"
    );
    assert!(
        i16::from(day_ground) - i16::from(night_ground) > 10,
        "noon ground must exceed night by more than 10: {night_ground} -> {day_ground}"
    );
    assert!(
        day_stars <= 0.5 * night_stars,
        "noon sky-stars must lose at least half their edge energy: {night_stars:.4} -> {day_stars:.4}"
    );
}

// AC12's frame-level guard is RETIRED. Issue #108, Wolf's ruling 2026-09-19.
//
// `the_fine_mesher_leaves_no_sky_showing_through_the_terrain` resolved sky with an EXACT RGB match
// (`const SKY: [u8; 3] = [5, 12, 28]`). `Hdr` moved the rendered sky to `[7, 15, 31]`, so by 11.1b
// ZERO pixels in a frame classified as sky where 8,434 had pre-`Hdr`. The flood fill then had
// nothing to fill and the guard returned 0 holes / 0 blobs -- not because the terrain was sound,
// but because it could no longer SEE sky. It would have passed with the terrain entirely absent.
// That is worse than the vacuous ceiling it was first filed as: a green line asserting nothing.
//
// It is retired rather than repaired because repairing it is a story, not a re-baseline. The old
// oracle worked only because the night sky was a single exact colour over a large flat region, and
// the post-stack destroyed that property: dark shadowed terrain and night sky now OVERLAP in
// colour space. Measured attempts, both rejected -- a self-calibrated exact match fragments the
// fill's connectivity (the sky is dithered across many near-values), and a tolerant rule
// calibrated from the frame's own top rows reports ~21,000 false holes in ~790 blobs.
//
// WHAT IS STILL COVERED: the permanent mask tests, which prove the mesher emits the faces a
// mesh-drawn tree must not hide and that the ground under a trunk reaches the mesher at all. They
// are geometry, they are genuinely discriminating, and the whole-world face oracle still reports
// zero missing faces. WHAT IS NOT: a hole opened anywhere nothing was pointed at. That is the gap
// #108 carries, and nothing here should be read as covering it.

/// AC9's header clause, on the real binary.
///
/// This is also the ONLY thing pinning `--perf-log`'s wiring. The `PerfLog` resource was inserted
/// in `run()`, outside the extracted builder, so deleting the two lines left the entire suite
/// green while the flag parsed, validated and reached nothing — the project's own named
/// antipattern, ruled closed at the root after five Milestone 2 instances, and this was a sixth.
///
/// The preamble is asserted FIELD BY FIELD rather than as a whole line. A log is read on a
/// different day and a different machine than it was written on, and each of these is a fact the
/// numbers below it are meaningless without: which build, which asset tree, how much geometry per
/// cell, and whether a vsync cap meant the run measured the monitor rather than the scene.
#[test]
#[ignore = "drives the real binary; scripts/gate.sh runs it in the full tier"]
fn the_perf_log_names_the_run_that_produced_it() {
    let daemon = Daemon::spawn();
    let log = std::env::temp_dir().join(format!("frostvein-perf-run-{}.csv", std::process::id()));
    let out = std::env::temp_dir().join(format!("frostvein-perf-run-{}.png", std::process::id()));
    let _ = std::fs::remove_file(&log);

    let result = Command::new(env!("CARGO_BIN_EXE_gui"))
        .arg(daemon.port.to_string())
        .args([
            "--headless",
            "--capture",
            out.to_str().expect("a utf-8 path"),
            "--subdiv",
            "1",
            "--z",
            "9",
            "--frames",
            FRAMES,
            "--perf-log",
            log.to_str().expect("a utf-8 path"),
        ])
        .stdout(Stdio::null())
        .output()
        .expect("the client must run");
    let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
    let _ = std::fs::remove_file(&out);
    assert!(
        result.status.success(),
        "the client must exit cleanly; it exited {:?}\n{stderr}",
        result.status.code()
    );

    let written = std::fs::read_to_string(&log).expect("--perf-log must have written a file");
    let _ = std::fs::remove_file(&log);
    println!(
        "AC9 preamble: {:?}",
        written.lines().find(|line| line.starts_with("# run:"))
    );

    assert_eq!(
        written.lines().next(),
        Some(gui::perf::CSV_HEADER),
        "a file that exists must always be a file with a schema, on its very first line"
    );
    let preamble = written
        .lines()
        .find(|line| line.starts_with("# run:"))
        .expect("the log must name the run that produced it (AC9)");
    for field in [
        "build=",
        "assets=embedded",
        "subdiv=1",
        "vsync=off",
        "terrain=",
        "trees=",
        "dwarves=",
    ] {
        assert!(
            preamble.contains(field),
            "the run preamble must carry {field:?}; got {preamble:?}"
        );
    }
    let rows = written
        .lines()
        .filter(|line| !line.starts_with('#') && !line.starts_with("frame"))
        .count();
    assert!(
        rows > 1,
        "a {FRAMES}-frame run must leave more than one measured row; got {rows}"
    );
}

/// AC11's live half, and the seam the review found untested: the framing a capture failure names
/// must come off the RIG THAT TOOK IT.
///
/// `capture_after_frames` resolves it with
/// `cameras.iter().next().map_or_else(|| "camera: unavailable", camera_readout_line)`, and nothing
/// exercised that expression: `tests/capture.rs` hand-writes `NEAR_FRAMING` and the `src/capture.rs`
/// tests hand-write `TEST_FRAMING`, so replacing the whole expression with its literal fallback
/// left every capture reporting a framing it was not taken at, with the suite green. A broken
/// observability instrument is patched here regardless of severity — it manufactures false
/// evidence rather than merely missing true evidence.
///
/// Driven through the real binary because that is the only place the live query exists. The
/// framing is asserted in the rig's OWN formatting (`pitch=1`, not the `1` that was typed), which
/// is what makes this evidence that the line was built from the camera rather than echoed back
/// from argv.
///
/// The band that trips is the WARM-PIXEL FLOOR, not the near-white ceiling AC11 names: pointed up
/// and away from the camp, this framing has no warm light in it at all (`warm-lit pixels=0`).
/// That is the review's other finding in the same place — the ceiling asserts LAST, and for most
/// `--camera` framings one of the earlier bands fires first, so all five name the framing now.
#[test]
#[ignore = "drives the real binary; scripts/gate.sh runs it in the full tier"]
fn a_capture_failure_names_the_framing_the_live_rig_was_actually_at() {
    const FRAMING: &str = "--camera 2.5,1,40,20,100,12";
    let daemon = Daemon::spawn();
    let out = std::env::temp_dir().join(format!("frostvein-framing-{}.png", std::process::id()));
    let result = Command::new(env!("CARGO_BIN_EXE_gui"))
        .arg(daemon.port.to_string())
        .args([
            "--headless",
            "--static-world",
            "--subdiv",
            "4",
            "--frames",
            FRAMES,
            "--camera",
            "2.5,1,40,20,100,12",
            "--capture",
            out.to_str().expect("a utf-8 path"),
        ])
        .stdout(Stdio::null())
        .output()
        .expect("the client must run");
    let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
    assert!(
        out.exists(),
        "every capture in this project saves before it validates, so a missing PNG is a real \
         failure rather than the expected 101\n{stderr}"
    );
    let _ = std::fs::remove_file(&out);
    assert_eq!(
        result.status.code(),
        Some(101),
        "this framing has no warm light in it; the run must die on a band, or there is no failure \
         message to read\n{stderr}"
    );
    assert!(
        stderr.contains("fewer than"),
        "the warm-pixel floor must be the band that tripped; got\n{stderr}"
    );
    assert!(
        stderr.contains(FRAMING),
        "the failure must name the framing it was taken at, pasteable as {FRAMING}; got\n{stderr}"
    );
    // NOT the boot rig, and not the fallback: both would still be a string, and both would be a
    // lie about which view produced the frame.
    assert!(
        !stderr.contains("--camera 0.7,0.45,90,64,64,9") && !stderr.contains("camera: unavailable"),
        "the framing must be the live rig's, not the boot default or the unavailable fallback; \
         got\n{stderr}"
    );
}
