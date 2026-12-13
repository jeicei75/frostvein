use std::collections::BTreeMap;

use client_core::{Mirror, rect_on_level};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use protocol::{Command, DesignationKind, Dims, EntityKind, Speed, Tile};

use crate::palette::{
    BLANK, Cell, MISERY_COLOUR, NAP_GLYPH, PEEK_DEPTH, STATUS_TEXT, berries_item_cell,
    bloodstone_item_cell, carrier_cell, crowd_cell, cursor_cell, designation_cell, dim,
    dwarf_colour, entity_cell, growing_bush_cell, item_cell, marked_bush_cell, pending_rect_cell,
    ripe_bush_cell, stored_berries_item_cell, stored_bloodstone_item_cell, stored_item_cell,
    stored_tetrahedrite_item_cell, stored_wood_item_cell, tetrahedrite_item_cell, tile_cell,
    wood_item_cell, zone_cell,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Framebuffer {
    pub w: u16,
    pub h: u16,
    pub cells: Vec<Cell>,
}

impl Framebuffer {
    pub fn cell(&self, x: u16, y: u16) -> Cell {
        self.cells[usize::from(x) + usize::from(y) * usize::from(self.w)]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewState {
    pub camera: (i64, i64),
    pub z: i32,
    pub confirming_quit: bool,
    pub mode: Mode,
    pub cursor: (i64, i64),
    pub anchor: Option<(i64, i64)>,
    pub speed: Speed,
    pub refusal: Option<protocol::Refusal>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Dig,
    Channel,
    Stockpile,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Redraw,
    Quit,
    Command(Command),
    // NOTE: two is the only multi-command arity needed: `x` clears both mark kinds.
    Commands([Command; 2]),
    Ignore,
}

/// The opening view. Deterministic: the same world opens on the same frame on
/// every run, so a scripted capture aims where its author thought it did.
///
/// `z_override` is `--z`. It is clamped because it is operator input.
/// What a rendered frame actually SHOWS, against what the mirror holds at that cut.
///
/// The two numbers exist because they can disagree, and the disagreement is invisible without
/// them, and they disagree for two independent reasons. `screen_index` drops any mark outside the
/// viewport, and the cursor, entity and item layers are painted AFTER the marks, so a mark
/// beneath any of them is overwritten. Measured 2026-08-27: a 9-tile stockpile drawn dead centre
/// reported 7 glyphs, and an off-view one reported 0 — neither said a word. AC18 asks for a count
/// that is RANGE-CHECKED rather than assumed, and a bare glyph count cannot be: zero reads
/// identically as "the sim kept nothing" and "you were not looking at it".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkTally {
    pub z: i32,
    pub drawn_designations: usize,
    pub drawn_zones: usize,
    pub mirror_designations: usize,
    pub mirror_zones: usize,
    /// 13.9: ripe bushes, growing bushes and berries, as drawn on the map rows and
    /// as the mirror holds them at this cut. Like the marks, a plant under an item or a dwarf, or
    /// outside the viewport, is in the mirror count but not the drawn one. They stay out of
    /// `complete()`, which only the `marks:` line reads.
    pub drawn_forage: ForageTally,
    pub mirror_forage: ForageTally,
    /// The x/y bounding box of every mark the MIRROR holds at this cut, or `None` when there are
    /// none. Read from the mirror rather than the frame so it does not depend on what fitted on
    /// screen — it is the half of this readout that can be checked against the other client's
    /// cursor coordinates, which is the only orientation-free way to compare the two views.
    pub span: Option<([i32; 2], [i32; 2])>,
    /// `(z, designations, zones)` for every OTHER level that holds marks, lowest first.
    ///
    /// Without this, a reader at the wrong cut sees `0 of 0` and has no way to tell it from "the
    /// sim kept nothing" — the exact failure this readout was built to remove, one level along.
    /// It is easy to be at the wrong cut: a dig sits at the cell the ray hit while a channel or a
    /// stockpile sits one level up, so no single `--z` shows all four modes, and an interactive
    /// `tui` opens at `opening_z` rather than at whatever the operator passed to `--frame`.
    pub elsewhere: Vec<(i32, usize, usize)>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ForageTally {
    /// A marked bush counts here too: it is a ripe bush drawn as its mark.
    pub ripe: usize,
    pub growing: usize,
    pub berries: usize,
    /// Forage marks: drawn marked bushes against the forage designations the mirror holds.
    pub marked: usize,
}

impl MarkTally {
    /// Whether the frame showed everything the mirror holds at this cut.
    pub fn complete(&self) -> bool {
        self.drawn_designations == self.mirror_designations && self.drawn_zones == self.mirror_zones
    }
}

/// Rows reserved below the map: goal, roster, status, hint.
pub const FOOTER_ROWS: u16 = 4;

pub fn tally_marks(mirror: &Mirror, state: &ViewState, framebuffer: &Framebuffer) -> MarkTally {
    let designation_glyphs = [
        designation_cell(protocol::DesignationKind::Dig).glyph,
        designation_cell(protocol::DesignationKind::Channel).glyph,
        designation_cell(protocol::DesignationKind::Cut).glyph,
        // A marked bush is drawn by its mark (the plant pass skips it), like a cut tree.
        designation_cell(protocol::DesignationKind::Forage).glyph,
    ];
    let zone_glyph = zone_cell().glyph;
    // NOTE: the footer rows are goal, roster, status and hint text. The cut mark's ASCII `/` also
    // appears in the status row's `z 1/2`, so counting there would invent a mark.
    let map_cells =
        usize::from(framebuffer.w) * usize::from(framebuffer.h.saturating_sub(FOOTER_ROWS));
    let map_cells_slice = || framebuffer.cells.iter().take(map_cells);
    let count = |wanted: &[Cell]| {
        map_cells_slice()
            .filter(|cell| wanted.contains(cell))
            .count()
    };
    let at_cut = |pos: [i32; 3]| pos[2] == state.z;
    MarkTally {
        z: state.z,
        drawn_forage: ForageTally {
            ripe: count(&[ripe_bush_cell(), marked_bush_cell()]),
            growing: count(&[growing_bush_cell()]),
            berries: count(&[berries_item_cell(), stored_berries_item_cell()]),
            marked: count(&[marked_bush_cell()]),
        },
        mirror_forage: ForageTally {
            ripe: mirror
                .plants()
                .filter(|&(pos, plant)| at_cut(pos) && plant == protocol::PlantState::Ripe)
                .count(),
            growing: mirror
                .plants()
                .filter(|&(pos, plant)| at_cut(pos) && plant == protocol::PlantState::Growing)
                .count(),
            berries: mirror
                .items()
                .filter(|item| at_cut(item.pos) && item.kind == protocol::ItemKind::Berries)
                .count(),
            marked: mirror
                .designations()
                .iter()
                .filter(|mark| at_cut(mark.pos) && mark.kind == protocol::DesignationKind::Forage)
                .count(),
        },
        drawn_designations: framebuffer
            .cells
            .iter()
            .take(map_cells)
            .filter(|cell| designation_glyphs.contains(&cell.glyph))
            .count(),
        drawn_zones: framebuffer
            .cells
            .iter()
            .filter(|cell| cell.glyph == zone_glyph)
            .count(),
        mirror_designations: mirror
            .designations()
            .iter()
            .filter(|mark| mark.pos[2] == state.z)
            .count(),
        mirror_zones: mirror
            .zones()
            .iter()
            .filter(|zone| zone.pos[2] == state.z)
            .count(),
        span: mirror
            .designations()
            .iter()
            .map(|mark| mark.pos)
            .chain(mirror.zones().iter().map(|zone| zone.pos))
            .filter(|pos| pos[2] == state.z)
            .fold(None, |span, pos| {
                Some(match span {
                    None => ([pos[0], pos[1]], [pos[0], pos[1]]),
                    Some((min, max)) => (
                        [min[0].min(pos[0]), min[1].min(pos[1])],
                        [max[0].max(pos[0]), max[1].max(pos[1])],
                    ),
                })
            }),
        elsewhere: {
            let mut levels: std::collections::BTreeMap<i32, (usize, usize)> =
                std::collections::BTreeMap::new();
            for mark in mirror.designations() {
                levels.entry(mark.pos[2]).or_default().0 += 1;
            }
            for zone in mirror.zones() {
                levels.entry(zone.pos[2]).or_default().1 += 1;
            }
            levels.remove(&state.z);
            levels
                .into_iter()
                .map(|(z, (designations, zones))| (z, designations, zones))
                .collect()
        },
    }
}

pub fn initial(mirror: &Mirror, z_override: Option<i32>) -> ViewState {
    // NOTE: clamped because the dims are wire data.
    let dims = mirror.dims();
    let max_x = i64::from(dims.x.saturating_sub(1));
    let max_y = i64::from(dims.y.saturating_sub(1));
    let max_z = i32::try_from(dims.z.saturating_sub(1)).unwrap_or(i32::MAX);
    let camera = (
        i64::from(dims.x / 2).clamp(0, max_x),
        i64::from(dims.y / 2).clamp(0, max_y),
    );
    ViewState {
        camera,
        z: z_override
            .unwrap_or_else(|| opening_z(mirror))
            .clamp(0, max_z),
        confirming_quit: false,
        mode: Mode::Normal,
        cursor: camera,
        anchor: None,
        speed: mirror.speed(),
        refusal: None,
    }
}

/// The z level with the most standable ground — an `Empty` tile with `Solid` or
/// `Ramp` directly beneath it. Ties resolve to the lowest such z; a world with no
/// standable ground at all opens on the middle level.
///
/// NOTE: this reads the same wire tiles the renderer already reads and asks
/// `sim-core` nothing — it is a presentation heuristic for "which level is worth
/// looking at", not a sim rule, and it is not required to agree with
/// `World::is_standable` if that rule ever changes.
///
/// It replaced opening on `entities.first()`, which took the whole opening view
/// from dwarf 0 and therefore moved as he wandered: two clients connecting
/// minutes apart opened on different levels, and every scripted `--key` capture
/// aimed at a different z depending on when it ran. That cost a false "the
/// feature does not work" verdict at story 3.3's review, with exit 0. The
/// trade-off accepted here is that the opening frame no longer centres on a
/// dwarf; if that proves annoying in play the answer is a centre-on-dwarf key,
/// never a nondeterministic opening.
fn opening_z(mirror: &Mirror) -> i32 {
    let Dims { x, y, z } = mirror.dims();
    let middle = i32::try_from(z / 2).unwrap_or(i32::MAX);
    let mut best: Option<(u64, u32)> = None;
    // NOTE: from 1 — level 0 is the world floor and has nothing beneath it to
    // stand on, so it can never be standable.
    for level in 1..z {
        let mut standable = 0u64;
        for ty in 0..y {
            for tx in 0..x {
                let here = mirror.tile([tx as i32, ty as i32, level as i32]);
                let below = mirror.tile([tx as i32, ty as i32, level as i32 - 1]);
                if matches!(here, Some(Tile::Empty))
                    && matches!(below, Some(Tile::Solid(_) | Tile::Ramp(_)))
                {
                    standable += 1;
                }
            }
        }
        // NOTE: strictly greater, so a tie keeps the LOWEST z. That is what makes
        // the choice reproducible rather than dependent on iteration order.
        if standable > 0 && standable > best.map_or(0, |(count, _)| count) {
            best = Some((standable, level));
        }
    }
    best.map_or(middle, |(_, level)| i32::try_from(level).unwrap_or(middle))
}

pub fn render(mirror: &Mirror, state: &ViewState, w: u16, h: u16) -> Framebuffer {
    let mut framebuffer = Framebuffer {
        w,
        h,
        cells: vec![BLANK; usize::from(w) * usize::from(h)],
    };
    // NOTE: deliberate — below two rows there is no map to draw, so a 1-row terminal renders
    // blank rather than a lone status line (which is what it did before the status/hint split).
    // A terminal this small cannot show the game; pinned by `one_row_terminal_renders_blank` so
    // the behaviour is a decision rather than an accident of `map_h = h - FOOTER_ROWS`.
    if w == 0 || h < FOOTER_ROWS {
        return framebuffer;
    }

    // FOOTER_ROWS rows are reserved below the map: goal, roster, status, hint.
    let map_h = h - FOOTER_ROWS;
    for sy in 0..map_h {
        let wy = state.camera.1 + i64::from(sy) - i64::from(map_h) / 2;
        for sx in 0..w {
            let wx = state.camera.0 + i64::from(sx) - i64::from(w) / 2;
            if wx < 0
                || wy < 0
                || wx >= i64::from(mirror.dims().x)
                || wy >= i64::from(mirror.dims().y)
                || state.z < 0
                || i64::from(state.z) >= i64::from(mirror.dims().z)
            {
                continue;
            }

            let tile = mirror
                .tile([wx as i32, wy as i32, state.z])
                .unwrap_or(Tile::Empty);
            let mut cell = tile_cell(tile);
            if tile == Tile::Empty {
                for depth in 1..=PEEK_DEPTH {
                    let Some(below_z) = state.z.checked_sub(depth as i32) else {
                        break;
                    };
                    let below = mirror
                        .tile([wx as i32, wy as i32, below_z])
                        .unwrap_or(Tile::Empty);
                    if below != Tile::Empty {
                        cell = tile_cell(below);
                        cell.fg = dim(cell.fg, depth as u8);
                        break;
                    }
                }
            }
            framebuffer.cells[usize::from(sx) + usize::from(sy) * usize::from(w)] = cell;
        }
    }

    let screen_index = |pos: [i32; 3]| {
        if pos[2] != state.z
            || pos[0] < 0
            || pos[1] < 0
            || i64::from(pos[0]) >= i64::from(mirror.dims().x)
            || i64::from(pos[1]) >= i64::from(mirror.dims().y)
        {
            return None;
        }
        let sx = i64::from(pos[0]) - state.camera.0 + i64::from(w) / 2;
        let sy = i64::from(pos[1]) - state.camera.1 + i64::from(map_h) / 2;
        (sx >= 0 && sx < i64::from(w) && sy >= 0 && sy < i64::from(map_h))
            .then(|| sx as usize + sy as usize * usize::from(w))
    };

    for zone in mirror.zones() {
        if let Some(index) = screen_index(zone.pos) {
            framebuffer.cells[index] = zone_cell();
        }
    }

    for designation in mirror.designations() {
        if let Some(index) = screen_index(designation.pos) {
            framebuffer.cells[index] = designation_cell(designation.kind);
        }
    }

    // NOTE: #172 (peek) is open: like zones and items, a plant on another z-level is not drawn
    // (`screen_index` is same-level only), and nothing here peeks down to it. Not fixed here.
    // A forage mark sits on its bush's own cell and is drawn AS that cell (`&`), so the plant
    // pass leaves a marked bush alone; the tally counts it as a designation like a cut mark.
    let forage_marks: std::collections::BTreeSet<[i32; 3]> = mirror
        .designations()
        .iter()
        .filter(|mark| mark.kind == protocol::DesignationKind::Forage)
        .map(|mark| mark.pos)
        .collect();
    for (pos, state) in mirror.plants() {
        if forage_marks.contains(&pos) {
            continue;
        }
        if let Some(index) = screen_index(pos) {
            framebuffer.cells[index] = match state {
                protocol::PlantState::Ripe => ripe_bush_cell(),
                protocol::PlantState::Growing => growing_bush_cell(),
            };
        }
    }

    // Counted in the same pass that draws them, so the count and the draw can never disagree
    // about which stones are on screen, on this level, and where.
    // NOTE: two or more stones on one tile render as a single `*` with no count in the glyph —
    // there is no item stacking model. Deliberate: the sim enforces one stone per STOCKPILE tile,
    // so a pile always reads truthfully; a heap on open ground does not.
    let mut item_counts = BTreeMap::new();
    for item in mirror.items() {
        if let Some(index) = screen_index(item.pos) {
            let stored = mirror.zones().iter().any(|zone| zone.pos == item.pos);
            framebuffer.cells[index] = match (item.kind, stored) {
                (protocol::ItemKind::Stone, true) => stored_item_cell(),
                (protocol::ItemKind::Stone, false) => item_cell(),
                (protocol::ItemKind::Tetrahedrite, true) => stored_tetrahedrite_item_cell(),
                (protocol::ItemKind::Tetrahedrite, false) => tetrahedrite_item_cell(),
                (protocol::ItemKind::Bloodstone, true) => stored_bloodstone_item_cell(),
                (protocol::ItemKind::Bloodstone, false) => bloodstone_item_cell(),
                (protocol::ItemKind::Wood, true) => stored_wood_item_cell(),
                (protocol::ItemKind::Wood, false) => wood_item_cell(),
                (protocol::ItemKind::Berries, true) => stored_berries_item_cell(),
                (protocol::ItemKind::Berries, false) => berries_item_cell(),
            };
            *item_counts.entry(index).or_insert(0_usize) += 1;
        }
    }

    for entity in mirror.entities() {
        match entity.kind {
            EntityKind::Dwarf => {}
            EntityKind::Torch | EntityKind::Campfire => {
                if let Some(index) = screen_index(entity.pos) {
                    framebuffer.cells[index] = entity_cell(entity.kind, entity.state);
                }
            }
        }
    }

    // Emitters have their own pass above items and below dwarves. Only dwarves participate in
    // crowd and carrier contention.
    let mut dwarf_counts = BTreeMap::new();
    for entity in mirror.entities() {
        if entity.kind == EntityKind::Dwarf
            && let Some(index) = screen_index(entity.pos)
        {
            *dwarf_counts.entry(index).or_insert(0_usize) += 1;
        }
    }
    for entity in mirror.entities() {
        if entity.kind == EntityKind::Dwarf
            && let Some(index) = screen_index(entity.pos)
        {
            framebuffer.cells[index] = if dwarf_counts.get(&index).copied().unwrap_or(0) > 1 {
                crowd_cell()
            } else {
                let cell = if item_counts.get(&index).copied().unwrap_or(0) > 0 {
                    carrier_cell()
                } else {
                    entity_cell(entity.kind, entity.state)
                };
                // 12.2 (Wolf): a named dwarf is `☻` in his tunic colour; job and carry state leave
                // his glyph. Not `☺`: it is emoji-capable, and Windows Terminal paints it as a
                // yellow emoji face that ignores the colour. 13.10: a miserable one is drawn in
                // `MISERY_COLOUR` instead. 13.11 (Q6): a napping one is `NAP_GLYPH`.
                match entity.identity {
                    Some(identity) => Cell {
                        glyph: if entity.idle == Some(protocol::IdleKind::Nap) {
                            NAP_GLYPH
                        } else {
                            '☻'
                        },
                        fg: if entity.miserable == Some(true) {
                            MISERY_COLOUR
                        } else {
                            dwarf_colour(identity.colour)
                        },
                    },
                    None => cell,
                }
            };
        }
    }

    if let Some(anchor) = state.anchor {
        let min_x = anchor.0.min(state.cursor.0);
        let max_x = anchor.0.max(state.cursor.0);
        let min_y = anchor.1.min(state.cursor.1);
        let max_y = anchor.1.max(state.cursor.1);
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
                    continue;
                };
                if let Some(index) = screen_index([x, y, state.z]) {
                    framebuffer.cells[index] = pending_rect_cell(state.mode);
                }
            }
        }
    }

    if state.mode != Mode::Normal
        && let (Ok(x), Ok(y)) = (i32::try_from(state.cursor.0), i32::try_from(state.cursor.1))
        && let Some(index) = screen_index([x, y, state.z])
    {
        framebuffer.cells[index] = cursor_cell();
    }

    let status = if state.confirming_quit {
        "quit? (y/n)".to_string()
    } else {
        let dwarves = mirror
            .entities()
            .filter(|entity| entity.kind == EntityKind::Dwarf)
            .count();
        // 13.10 (Q6): the needs as counts, which survive `NO_COLOR`. A miserable dwarf is hungry too.
        let needing = |need: fn(&protocol::Entity) -> Option<bool>| {
            mirror
                .entities()
                .filter(|entity| need(entity) == Some(true))
                .count()
        };
        // 13.11 (Q6): the idle counts, spelled as the roster spells them.
        let idling = |word: &str| {
            mirror
                .entities()
                .filter(|entity| client_core::idle_text(entity) == Some(word))
                .count()
        };
        let hungry = needing(|entity| entity.hungry);
        let miserable = needing(|entity| entity.miserable);
        let speed = match state.speed {
            Speed::Paused => "paused",
            Speed::Normal => "normal",
            Speed::Fast => "fast",
            Speed::Fast2x => "fast2x",
            Speed::Fast4x => "fast4x",
        };
        // `N up` is fixed here because this client's screen axes ARE the world axes: right is
        // +x, down is +y, so north (-y) is always up. It is printed anyway so the two clients
        // can be compared without knowing that — the Bevy client's boot camera is yawed ~40
        // degrees and its north lands DOWN-LEFT, which is the mismatch that cost a session.
        let mut status = format!(
            "tick {}  {}  z {}/{}  dwarves {}  N up",
            mirror.tick(),
            speed,
            state.z,
            mirror.dims().z.saturating_sub(1),
            dwarves
        );
        // 13.10 review (Wolf, D2 (a)): the refusal first, so the counts never push it off.
        if let Some(refusal) = &state.refusal {
            status.push_str("  ");
            status.push_str(client_core::refusal_text(refusal));
        }
        // 13.10 review round 2 (Wolf, (b)): always, on a world that reports needs. A hunger-off
        // world reports none (simd sends neither flag), so its line carries no counts.
        let mut counts = Vec::new();
        if mirror.entities().any(|entity| entity.hungry.is_some()) {
            counts.extend([("hungry", hungry), ("miserable", miserable)]);
        }
        // 13.11 (Q6): last, so at 80 columns they clip first. NOTE: the wire sends no idle for a
        // wanderer, so no client can tell a world that reports idle from one where all wander;
        // the counts show whenever the map holds a dwarf.
        if dwarves > 0 {
            counts.extend([("fire", idling("by the fire")), ("nap", idling("napping"))]);
        }
        // 13.11 review P8: the counts go on in order while each fits whole, so a clipped `nap 12`
        // never reads `nap 1` and no count is skipped for a shorter one after it.
        for (word, count) in counts {
            let count = format!("  {word} {count}");
            if status.chars().count() + count.chars().count() > usize::from(w) {
                break;
            }
            status.push_str(&count);
        }
        status
    };
    let goal_y = h - FOOTER_ROWS;
    let goal_row = client_core::goal_row_text(mirror.goals());
    let goal_cells = goal_row
        .head
        .chars()
        .map(|glyph| Cell {
            glyph,
            fg: STATUS_TEXT,
        })
        .chain(goal_row.done.chars().map(|glyph| Cell {
            glyph,
            fg: zone_cell().fg,
        }));
    for (x, cell) in (0..w).zip(goal_cells) {
        framebuffer.cells[usize::from(x) + usize::from(goal_y) * usize::from(w)] = cell;
    }

    let roster_y = h - 3;
    let roster = mirror
        .entities()
        .filter_map(|entity| {
            entity.identity.map(|identity| {
                (
                    identity,
                    entity.profession,
                    client_core::need_text(entity),
                    client_core::idle_text(entity),
                )
            })
        })
        .flat_map(|(identity, profession, need, idle)| {
            let fg = dwarf_colour(identity.colour);
            let name = format!(
                "{} {}",
                client_core::dwarf_name_text(identity.name),
                client_core::epithet_text(identity.epithet)
            )
            .chars()
            .map(move |glyph| Cell { glyph, fg })
            .collect::<Vec<_>>();
            // One blank, then the trade in status grey; a dwarf with no trade shows his name only.
            // 13.10 (Q6): and a need after the trade, in the same grey.
            let trade = profession
                .map(|profession| format!(" {}", client_core::profession_text(profession)))
                .unwrap_or_default()
                .chars()
                .chain(
                    need.map(|need| format!(" {need}"))
                        .unwrap_or_default()
                        .chars(),
                )
                // 13.11 (Q6): and the idle activity after the need.
                .chain(
                    idle.map(|idle| format!(" {idle}"))
                        .unwrap_or_default()
                        .chars(),
                )
                .map(|glyph| Cell {
                    glyph,
                    fg: STATUS_TEXT,
                })
                .collect::<Vec<_>>();
            // Two blank cells between dwarves.
            name.into_iter().chain(trade).chain([BLANK, BLANK])
        });
    for (x, cell) in (0..w).zip(roster) {
        framebuffer.cells[usize::from(x) + usize::from(roster_y) * usize::from(w)] = cell;
    }

    let status_y = h - 2;
    for (x, glyph) in (0..w).zip(status.chars()) {
        framebuffer.cells[usize::from(x) + usize::from(status_y) * usize::from(w)] = Cell {
            glyph,
            fg: STATUS_TEXT,
        };
    }

    let hint = hint(state);
    let hint_y = h - 1;
    for (x, glyph) in (0..w).zip(hint.chars()) {
        framebuffer.cells[usize::from(x) + usize::from(hint_y) * usize::from(w)] = Cell {
            glyph,
            fg: STATUS_TEXT,
        };
    }

    framebuffer
}

fn hint(state: &ViewState) -> &'static str {
    match (state.mode, state.anchor.is_some()) {
        (Mode::Normal, _) => {
            "d dig  c channel  p stockpile  x clear  <> z  hjkl move  q quit client"
        }
        (Mode::Dig, false) => "dig: hjkl move  <> z  Enter anchor  Esc normal  q quit",
        (Mode::Dig, true) => "dig: hjkl move  Enter commit  Esc unanchor  q quit",
        (Mode::Channel, false) => "channel: hjkl move  <> z  Enter anchor  Esc normal  q quit",
        (Mode::Channel, true) => "channel: hjkl move  Enter commit  Esc unanchor  q quit",
        (Mode::Stockpile, false) => "stockpile: hjkl move  <> z  Enter anchor  Esc normal  q quit",
        (Mode::Stockpile, true) => "stockpile: hjkl move  Enter commit  Esc unanchor  q quit",
        (Mode::Remove, false) => {
            "clear marks + stockpiles: hjkl  <>z  Enter anchor  Esc normal  q quit"
        }
        (Mode::Remove, true) => {
            "clear marks + stockpiles: hjkl  Enter commit  Esc unanchor  q quit"
        }
    }
}

pub fn apply_key(state: &mut ViewState, key: KeyEvent, dims: Dims, viewport: (u16, u16)) -> Action {
    // Wolf's call 2026-08-03: Ctrl-C quits outright. Raw mode clears ISIG, so
    // without this the conventional interrupt does nothing at all and the only
    // way out is q -> y.
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        return Action::Quit;
    }
    // NOTE: SHIFT is the only modifier the keymap uses (`<` and `>` arrive with
    // it). Without this, Ctrl-H/J/K/L would pan and Ctrl-Q would open the quit
    // prompt.
    if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
        return Action::Ignore;
    }

    if state.confirming_quit {
        return if key.code == KeyCode::Char('y') {
            Action::Quit
        } else {
            state.confirming_quit = false;
            Action::Redraw
        };
    }

    let speed = state.speed;
    let command = |state: &mut ViewState, speed| {
        state.speed = speed;
        Action::Command(Command::SetSpeed {
            speed,
            at_tick: None,
        })
    };
    let action = match key.code {
        KeyCode::Char('S') => Action::Command(Command::Save),
        KeyCode::Char('L') => Action::Command(Command::Load),
        KeyCode::Char(' ') => command(
            state,
            match speed {
                Speed::Paused => Speed::Normal,
                Speed::Normal | Speed::Fast | Speed::Fast2x | Speed::Fast4x => Speed::Paused,
            },
        ),
        KeyCode::Char('+') => match speed {
            Speed::Paused => command(state, Speed::Normal),
            Speed::Normal => command(state, Speed::Fast),
            Speed::Fast => command(state, Speed::Fast2x),
            Speed::Fast2x => command(state, Speed::Fast4x),
            Speed::Fast4x => Action::Ignore,
        },
        KeyCode::Char('-') => match speed {
            Speed::Fast4x => command(state, Speed::Fast2x),
            Speed::Fast2x => command(state, Speed::Fast),
            Speed::Fast => command(state, Speed::Normal),
            Speed::Normal => command(state, Speed::Paused),
            Speed::Paused => Action::Ignore,
        },
        KeyCode::Char(key @ ('d' | 'c' | 'p' | 'x')) if state.mode == Mode::Normal => {
            state.mode = match key {
                'd' => Mode::Dig,
                'c' => Mode::Channel,
                'p' => Mode::Stockpile,
                'x' => Mode::Remove,
                _ => unreachable!("guard limits mode keys"),
            };
            state.cursor = state.camera;
            state.anchor = None;
            Action::Redraw
        }
        KeyCode::Char('d' | 'c' | 'p' | 'x') => Action::Ignore,
        KeyCode::Enter if state.mode != Mode::Normal => match state.anchor.take() {
            None => {
                state.anchor = Some(state.cursor);
                Action::Redraw
            }
            Some(anchor) => {
                let rect = rect_on_level(
                    (anchor.0 as i32, anchor.1 as i32),
                    (state.cursor.0 as i32, state.cursor.1 as i32),
                    state.z,
                );
                match state.mode {
                    Mode::Dig => Action::Command(Command::Designate {
                        kind: DesignationKind::Dig,
                        rect,
                    }),
                    Mode::Channel => Action::Command(Command::Designate {
                        kind: DesignationKind::Channel,
                        rect,
                    }),
                    Mode::Stockpile => {
                        Action::Command(Command::PlaceStockpile { rects: vec![rect] })
                    }
                    Mode::Remove => Action::Commands([
                        Command::CancelDesignation { rect },
                        Command::RemoveStockpile { rect },
                    ]),
                    Mode::Normal => Action::Ignore,
                }
            }
        },
        KeyCode::Esc if state.anchor.is_some() => {
            state.anchor = None;
            Action::Redraw
        }
        KeyCode::Esc if state.mode != Mode::Normal => {
            state.mode = Mode::Normal;
            Action::Redraw
        }
        KeyCode::Char('<' | '>') if state.anchor.is_some() => Action::Ignore,
        KeyCode::Char('<') => {
            state.z = (state.z - 1).max(0);
            Action::Redraw
        }
        KeyCode::Char('>') => {
            state.z = (state.z + 1).min(dims.z.saturating_sub(1) as i32);
            Action::Redraw
        }
        KeyCode::Left | KeyCode::Char('h') => {
            if state.mode == Mode::Normal {
                state.camera.0 = (state.camera.0 - 1).max(0);
            } else {
                move_cursor(state, -1, 0, dims, viewport);
            }
            Action::Redraw
        }
        KeyCode::Right | KeyCode::Char('l') => {
            if state.mode == Mode::Normal {
                state.camera.0 = (state.camera.0 + 1).min(i64::from(dims.x.saturating_sub(1)));
            } else {
                move_cursor(state, 1, 0, dims, viewport);
            }
            Action::Redraw
        }
        KeyCode::Up | KeyCode::Char('k') => {
            if state.mode == Mode::Normal {
                state.camera.1 = (state.camera.1 - 1).max(0);
            } else {
                move_cursor(state, 0, -1, dims, viewport);
            }
            Action::Redraw
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if state.mode == Mode::Normal {
                state.camera.1 = (state.camera.1 + 1).min(i64::from(dims.y.saturating_sub(1)));
            } else {
                move_cursor(state, 0, 1, dims, viewport);
            }
            Action::Redraw
        }
        KeyCode::Char('q') => {
            state.confirming_quit = true;
            Action::Redraw
        }
        _ => Action::Ignore,
    };
    if matches!(
        action,
        Action::Command(Command::Designate { .. } | Command::PlaceStockpile { .. })
            | Action::Commands(_)
    ) {
        state.refusal = None;
    }
    action
}

fn move_cursor(state: &mut ViewState, dx: i64, dy: i64, dims: Dims, viewport: (u16, u16)) {
    let max_x = i64::from(dims.x.saturating_sub(1));
    let max_y = i64::from(dims.y.saturating_sub(1));
    state.cursor.0 = (state.cursor.0 + dx).clamp(0, max_x);
    state.cursor.1 = (state.cursor.1 + dy).clamp(0, max_y);

    let (w, h) = viewport;
    let map_h = h.saturating_sub(FOOTER_ROWS);
    if w == 0 || map_h == 0 {
        state.camera = state.cursor;
        return;
    }

    let sx = state.cursor.0 - state.camera.0 + i64::from(w) / 2;
    if sx < 0 {
        state.camera.0 += sx;
    } else if sx >= i64::from(w) {
        state.camera.0 += sx - (i64::from(w) - 1);
    }
    let sy = state.cursor.1 - state.camera.1 + i64::from(map_h) / 2;
    if sy < 0 {
        state.camera.1 += sy;
    } else if sy >= i64::from(map_h) {
        state.camera.1 += sy - (i64::from(map_h) - 1);
    }
    state.camera.0 = state.camera.0.clamp(0, max_x);
    state.camera.1 = state.camera.1.clamp(0, max_y);
}

#[cfg(test)]
mod tests {
    use protocol::{
        Command, Designation, DesignationKind, Entity, EntityKind, Item, JobState, Material,
        MessageType, Rect, Snapshot, Speed, Tile, Zone,
    };

    use super::*;

    fn empty_snapshot(dims: Dims) -> Snapshot {
        Snapshot {
            msg_type: MessageType::Snapshot,
            dims,
            tiles: vec![Tile::Empty; (dims.x * dims.y * dims.z) as usize],
            entities: Vec::new(),
            designations: Vec::new(),
            zones: Vec::new(),
            plants: Vec::new(),
            items: Vec::new(),
            speed: Speed::Normal,
            tick: 0,
            goals: Vec::new(),
        }
    }

    fn mirror(snapshot: &Snapshot) -> Mirror {
        Mirror::from_snapshot(snapshot.clone()).expect("test snapshots must be consistent")
    }

    /// AC18 asks for a mark count that is RANGE-CHECKED, not assumed. A bare glyph count cannot
    /// be: `screen_index` drops every mark outside the viewport, so zero glyphs reads identically
    /// as "the sim kept nothing" and "you were not looking at it". Measured 2026-08-27 against
    /// the real daemon — a 9-tile stockpile reported 0 glyphs from one read and 7 from another,
    /// and said nothing either time.
    #[test]
    fn the_mark_tally_reports_what_the_frame_could_not_show() {
        let dims = Dims { x: 64, y: 64, z: 3 };
        let mut snapshot = empty_snapshot(dims);
        // Three zones in a row at the world centre, where the view opens, and three far away.
        snapshot.zones = vec![
            Zone { pos: [32, 32, 1] },
            Zone { pos: [33, 32, 1] },
            Zone { pos: [34, 32, 1] },
            Zone { pos: [0, 0, 1] },
            Zone { pos: [1, 0, 1] },
            Zone { pos: [63, 63, 1] },
        ];
        let mirror = mirror(&snapshot);
        let state = initial(&mirror, Some(1));

        // A viewport wide enough for the middle three but not for the far corners.
        let framebuffer = render(&mirror, &state, 11, 9);
        let tally = tally_marks(&mirror, &state, &framebuffer);
        assert_eq!(
            tally.mirror_zones, 6,
            "the mirror side must count every zone at the cut, seen or not"
        );
        assert!(
            tally.drawn_zones < tally.mirror_zones,
            "this viewport cannot show the corner zones; drawn {} of {}",
            tally.drawn_zones,
            tally.mirror_zones
        );
        assert!(
            !tally.complete(),
            "a frame that could not show every mark must report itself INCOMPLETE — reporting \
             complete here is the silence AC18 exists to remove"
        );

        // Wide enough for all six, and the tally must then agree.
        let framebuffer = render(&mirror, &state, 200, 200);
        let tally = tally_marks(&mirror, &state, &framebuffer);
        assert_eq!(tally.drawn_zones, 6);
        assert!(
            tally.complete(),
            "a frame showing every mark must report complete"
        );

        // The span locates the marks in WORLD coordinates, which is the only orientation-free way
        // to compare this client against the Bevy one: their screen axes do not agree, and the
        // Bevy camera's do not even stay still. It is read from the mirror, so it must cover the
        // far corners this viewport could not draw.
        assert_eq!(
            tally.span,
            Some(([0, 0], [63, 63])),
            "the span must bound every mark at the cut, including any off-screen"
        );
        let empty = initial(&mirror, Some(2));
        let empty_tally = tally_marks(&mirror, &empty, &render(&mirror, &empty, 200, 200));
        assert_eq!(
            empty_tally.span, None,
            "a cut with no marks must report no span rather than a degenerate box"
        );

        // The wrong cut must SAY where the marks are. Wolf hit this on 2026-08-27: `--frame`
        // reported 0 while he could plainly see the marks in an interactive `tui`, because the
        // two were at different levels — and `0 of 0` is indistinguishable from "the sim kept
        // nothing". It is easy to be at the wrong cut on purpose: a dig sits at the cell the ray
        // hit while a channel or a stockpile sits one level up, so no single `--z` shows all four.
        assert_eq!(
            empty_tally.elsewhere,
            vec![(1, 0, 6)],
            "a cut holding nothing must name the levels that DO hold marks, or its zero is a lie \
             by omission"
        );
        assert!(
            tally.elsewhere.is_empty(),
            "the cut being read must never list itself as elsewhere"
        );
    }

    fn index(dims: Dims, x: u32, y: u32, z: u32) -> usize {
        (x + y * dims.x + z * dims.x * dims.y) as usize
    }

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn normal_state(camera: (i64, i64), z: i32) -> ViewState {
        ViewState {
            camera,
            z,
            confirming_quit: false,
            mode: Mode::Normal,
            cursor: camera,
            anchor: None,
            speed: Speed::Normal,
            refusal: None,
        }
    }

    #[test]
    fn speed_keys_follow_the_pinned_step_table_and_clamp() {
        let dims = Dims { x: 1, y: 1, z: 1 };
        for (key, speed, expected) in [
            (
                KeyCode::Char(' '),
                Speed::Paused,
                Action::Command(Command::SetSpeed {
                    speed: Speed::Normal,
                    at_tick: None,
                }),
            ),
            (
                KeyCode::Char(' '),
                Speed::Normal,
                Action::Command(Command::SetSpeed {
                    speed: Speed::Paused,
                    at_tick: None,
                }),
            ),
            (
                KeyCode::Char(' '),
                Speed::Fast,
                Action::Command(Command::SetSpeed {
                    speed: Speed::Paused,
                    at_tick: None,
                }),
            ),
            (
                KeyCode::Char('+'),
                Speed::Paused,
                Action::Command(Command::SetSpeed {
                    speed: Speed::Normal,
                    at_tick: None,
                }),
            ),
            (
                KeyCode::Char('+'),
                Speed::Normal,
                Action::Command(Command::SetSpeed {
                    speed: Speed::Fast,
                    at_tick: None,
                }),
            ),
            (
                KeyCode::Char('+'),
                Speed::Fast,
                Action::Command(Command::SetSpeed {
                    speed: Speed::Fast2x,
                    at_tick: None,
                }),
            ),
            (
                KeyCode::Char('+'),
                Speed::Fast2x,
                Action::Command(Command::SetSpeed {
                    speed: Speed::Fast4x,
                    at_tick: None,
                }),
            ),
            (KeyCode::Char('+'), Speed::Fast4x, Action::Ignore),
            (
                KeyCode::Char('-'),
                Speed::Fast4x,
                Action::Command(Command::SetSpeed {
                    speed: Speed::Fast2x,
                    at_tick: None,
                }),
            ),
            (
                KeyCode::Char('-'),
                Speed::Fast2x,
                Action::Command(Command::SetSpeed {
                    speed: Speed::Fast,
                    at_tick: None,
                }),
            ),
            (
                KeyCode::Char(' '),
                Speed::Fast4x,
                Action::Command(Command::SetSpeed {
                    speed: Speed::Paused,
                    at_tick: None,
                }),
            ),
            (
                KeyCode::Char('-'),
                Speed::Fast,
                Action::Command(Command::SetSpeed {
                    speed: Speed::Normal,
                    at_tick: None,
                }),
            ),
            (
                KeyCode::Char('-'),
                Speed::Normal,
                Action::Command(Command::SetSpeed {
                    speed: Speed::Paused,
                    at_tick: None,
                }),
            ),
            (KeyCode::Char('-'), Speed::Paused, Action::Ignore),
            (
                KeyCode::Char('S'),
                Speed::Paused,
                Action::Command(Command::Save),
            ),
            (
                KeyCode::Char('S'),
                Speed::Normal,
                Action::Command(Command::Save),
            ),
            (
                KeyCode::Char('S'),
                Speed::Fast,
                Action::Command(Command::Save),
            ),
            (
                KeyCode::Char('L'),
                Speed::Paused,
                Action::Command(Command::Load),
            ),
            (
                KeyCode::Char('L'),
                Speed::Normal,
                Action::Command(Command::Load),
            ),
            (
                KeyCode::Char('L'),
                Speed::Fast,
                Action::Command(Command::Load),
            ),
        ] {
            let mut state = normal_state((0, 0), 0);
            state.speed = speed;

            assert_eq!(
                apply_key(&mut state, press(key), dims, (80, 24)),
                expected,
                "wrong action for {key:?} at {speed:?}"
            );
        }
    }

    #[test]
    fn optimistic_speed_keys_compose_before_a_wire_update() {
        let dims = Dims { x: 1, y: 1, z: 1 };
        let mut state = normal_state((0, 0), 0);

        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('+')), dims, (80, 24)),
            Action::Command(Command::SetSpeed {
                speed: Speed::Fast,
                at_tick: None
            })
        );
        assert_eq!(state.speed, Speed::Fast);
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('-')), dims, (80, 24)),
            Action::Command(Command::SetSpeed {
                speed: Speed::Normal,
                at_tick: None,
            })
        );
        assert_eq!(state.speed, Speed::Normal);
    }

    // A real terminal can only deliver an uppercase `S`/`L` with SHIFT held, so the table above
    // (which presses with `KeyModifiers::NONE`) does not exercise the path a user actually takes.
    // Without this, tightening the modifier gate in `apply_key` would leave every test green while
    // save and load stopped working in front of a human.
    #[test]
    fn save_and_load_keys_still_map_when_shift_is_held() {
        let dims = Dims { x: 1, y: 1, z: 1 };
        for (key, expected) in [
            (KeyCode::Char('S'), Action::Command(Command::Save)),
            (KeyCode::Char('L'), Action::Command(Command::Load)),
        ] {
            for speed in [
                Speed::Paused,
                Speed::Normal,
                Speed::Fast,
                Speed::Fast2x,
                Speed::Fast4x,
            ] {
                let mut state = normal_state((0, 0), 0);
                state.speed = speed;

                assert_eq!(
                    apply_key(
                        &mut state,
                        KeyEvent::new(key, KeyModifiers::SHIFT),
                        dims,
                        (80, 24)
                    ),
                    expected,
                    "wrong action for SHIFT+{key:?} at {speed:?}"
                );
            }
        }
    }

    fn goal(
        kind: protocol::ItemKind,
        target: u32,
        progress: u32,
        completed: bool,
    ) -> protocol::Goal {
        protocol::Goal {
            kind,
            target,
            progress,
            completed,
        }
    }

    /// 12.12: the goal row sits above the roster, grey for the current goal and pile green for the
    /// done part, as `12-12-signoff/draft.md` has it.
    #[test]
    fn the_goal_row_sits_above_the_roster_in_grey_and_pile_green() {
        use protocol::ItemKind::{Bloodstone, Tetrahedrite, Wood};
        let mut snapshot = empty_snapshot(Dims { x: 3, y: 3, z: 1 });
        snapshot.goals = vec![
            goal(Wood, 10, 10, true),
            goal(Tetrahedrite, 10, 3, false),
            goal(Bloodstone, 1, 0, false),
        ];
        let framebuffer = render(&mirror(&snapshot), &normal_state((1, 1), 0), 60, 8);

        let row: String = (0..60).map(|x| framebuffer.cell(x, 4).glyph).collect();
        assert!(
            row.starts_with("goal 2 of 3: tetrahedrite 3/10   done: wood 10/10"),
            "{row:?}"
        );
        assert_eq!(framebuffer.cell(0, 4).fg, STATUS_TEXT);
        assert_eq!(framebuffer.cell(33, 4).glyph, 'd');
        assert_eq!(framebuffer.cell(33, 4).fg, zone_cell().fg);
        let status: String = (0..60).map(|x| framebuffer.cell(x, 6).glyph).collect();
        assert!(status.starts_with("tick 0  normal"), "{status:?}");

        snapshot.goals = vec![
            goal(Wood, 10, 12, true),
            goal(Tetrahedrite, 10, 10, true),
            goal(Bloodstone, 1, 1, true),
        ];
        let framebuffer = render(&mirror(&snapshot), &normal_state((1, 1), 0), 80, 8);
        let row: String = (0..80).map(|x| framebuffer.cell(x, 4).glyph).collect();
        assert!(
            row.starts_with(
                "all goals done - play on: wood 12/10  tetrahedrite 10/10  bloodstone 1/1"
            ),
            "{row:?}"
        );
        assert_eq!(framebuffer.cell(0, 4).fg, STATUS_TEXT);
        assert_eq!(framebuffer.cell(26, 4).fg, zone_cell().fg);
    }

    #[test]
    fn one_row_terminal_renders_blank() {
        // Pins the `h < FOOTER_ROWS` early return as a decision, not an accident of
        // `map_h = h - FOOTER_ROWS`. Before the status/hint split a 1-row terminal drew a status
        // line; it now draws nothing, because four rows are reserved (goal, roster, status, hint)
        // and no map row is left. Asserted at h = 0..3, with h = 4 as the control proving the
        // guard is not simply always-blank.
        let dims = Dims { x: 3, y: 3, z: 1 };
        let snapshot = empty_snapshot(dims);
        let state = normal_state((1, 1), 0);
        for h in [0, 1, 2, 3] {
            let framebuffer = render(&mirror(&snapshot), &state, 10, h);
            assert!(
                framebuffer.cells.iter().all(|cell| *cell == BLANK),
                "h={h} should render blank"
            );
        }
        let framebuffer = render(&mirror(&snapshot), &state, 10, 4);
        assert!(
            framebuffer.cells.iter().any(|cell| *cell != BLANK),
            "h=4 must still draw the status and hint rows"
        );
    }

    #[test]
    fn renders_the_viewed_level() {
        let dims = Dims { x: 5, y: 3, z: 3 };
        let mut snapshot = empty_snapshot(dims);
        snapshot.tiles[index(dims, 0, 0, 2)] = Tile::Solid(Material::Stone);
        snapshot.tiles[index(dims, 1, 0, 2)] = Tile::Ramp(Material::Snow);
        snapshot.tiles[index(dims, 2, 0, 1)] = Tile::Solid(Material::Ice);
        snapshot.tiles[index(dims, 3, 0, 0)] = Tile::Solid(Material::Soil);
        snapshot.tiles[index(dims, 0, 1, 2)] = Tile::Solid(Material::Snow);
        snapshot.tiles[index(dims, 4, 1, 2)] = Tile::Ramp(Material::Stone);
        snapshot.tiles[index(dims, 2, 2, 2)] = Tile::Solid(Material::Ice);
        let state = normal_state((2, 1), 2);

        let framebuffer = render(&mirror(&snapshot), &state, 7, 6);
        let expected = [
            (' ', (8, 10, 14)),
            ('█', (86, 92, 104)),
            ('▲', (206, 218, 228)),
            ('▒', (69, 95, 107)),
            ('▓', (25, 23, 20)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            ('░', (206, 218, 228)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            ('▲', (86, 92, 104)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            (' ', (8, 10, 14)),
            ('t', (150, 160, 170)),
            ('i', (150, 160, 170)),
            ('c', (150, 160, 170)),
            ('k', (150, 160, 170)),
            (' ', (150, 160, 170)),
            ('0', (150, 160, 170)),
            (' ', (150, 160, 170)),
            ('d', (150, 160, 170)),
            (' ', (150, 160, 170)),
            ('d', (150, 160, 170)),
            ('i', (150, 160, 170)),
            ('g', (150, 160, 170)),
            (' ', (150, 160, 170)),
            (' ', (150, 160, 170)),
        ];
        let actual: Vec<_> = framebuffer
            .cells
            .iter()
            .map(|cell| (cell.glyph, cell.fg))
            .collect();

        assert_eq!(actual, expected);
    }

    #[test]
    fn entities_draw_only_on_the_viewed_level() {
        let dims = Dims { x: 5, y: 3, z: 3 };
        let mut snapshot = empty_snapshot(dims);
        snapshot.tiles[index(dims, 1, 1, 1)] = Tile::Solid(Material::Soil);
        snapshot.tiles[index(dims, 3, 1, 1)] = Tile::Solid(Material::Ice);
        snapshot.entities = vec![
            Entity {
                id: 1,
                kind: EntityKind::Dwarf,
                pos: [1, 1, 1],
                state: JobState::Idle,
                light: None,
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            },
            Entity {
                id: 2,
                kind: EntityKind::Dwarf,
                pos: [3, 1, 2],
                state: JobState::Idle,
                light: None,
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            },
        ];
        let state = normal_state((2, 1), 1);

        let framebuffer = render(&mirror(&snapshot), &state, 5, 6);

        assert_eq!(
            framebuffer.cell(1, 1),
            Cell {
                glyph: '☺',
                fg: (150, 112, 62),
            }
        );
        assert_eq!(
            framebuffer.cell(3, 1),
            Cell {
                glyph: '▒',
                fg: (126, 174, 196),
            }
        );
        assert_eq!(
            framebuffer
                .cells
                .iter()
                .filter(|cell| cell.glyph == '☺')
                .count(),
            1
        );
    }

    /// 12.4: a dwarf with a trade shows it after his name in status grey; one without shows only his
    /// name, and the next dwarf still follows after two blanks.
    #[test]
    fn the_roster_shows_a_trade_after_the_name_and_a_dwarf_without_one_shows_his_name_only() {
        let dims = Dims { x: 5, y: 3, z: 3 };
        let mut snapshot = empty_snapshot(dims);
        let named = |id, name, profession| Entity {
            id,
            kind: EntityKind::Dwarf,
            pos: [1, 1, 1],
            state: JobState::Idle,
            light: None,
            identity: Some(protocol::Identity {
                name,
                epithet: protocol::Epithet::Ironhand,
                colour: protocol::DwarfColour::Blue,
            }),
            profession,
            job: None,
            carrying: None,
            hungry: None,
            miserable: None,
            idle: None,
        };
        snapshot.entities = vec![
            named(1, protocol::DwarfName::Ori, None),
            named(
                2,
                protocol::DwarfName::Nori,
                Some(protocol::Profession::Hauler),
            ),
        ];

        let framebuffer = render(&mirror(&snapshot), &normal_state((2, 1), 1), 40, 6);

        let row: String = (0..40).map(|x| framebuffer.cell(x, 3).glyph).collect();
        assert!(
            row.starts_with("Ori Ironhand  Nori Ironhand hauler  "),
            "{row:?}"
        );
        assert_eq!(framebuffer.cell(28, 3).glyph, 'h');
        assert_eq!(framebuffer.cell(27, 3).fg, STATUS_TEXT);
        assert_eq!(
            framebuffer.cell(14, 3).fg,
            dwarf_colour(protocol::DwarfColour::Blue)
        );
    }

    /// 13.11 (Q6): a napping dwarf is `z` in his tunic (or misery) colour; a dwarf by the fire
    /// keeps his `☻`; the roster names each after the trade and any need, and the status line
    /// counts them last. A dwarf walking to the fire reads as any walker.
    #[test]
    fn a_napping_dwarf_is_drawn_z_and_the_roster_and_status_name_idle_dwarves() {
        let dims = Dims { x: 5, y: 3, z: 3 };
        let mut snapshot = empty_snapshot(dims);
        let named = |id, x, name, state, idle, miserable| Entity {
            id,
            kind: EntityKind::Dwarf,
            pos: [x, 1, 1],
            state,
            light: None,
            identity: Some(protocol::Identity {
                name,
                epithet: protocol::Epithet::Ironhand,
                colour: protocol::DwarfColour::Blue,
            }),
            profession: Some(protocol::Profession::Miner),
            job: None,
            carrying: None,
            hungry: Some(miserable),
            miserable: Some(miserable),
            idle,
        };
        let (nap, gather) = (
            Some(protocol::IdleKind::Nap),
            Some(protocol::IdleKind::Gather),
        );
        snapshot.entities = vec![
            named(1, 1, protocol::DwarfName::Ori, JobState::Idle, nap, false),
            named(2, 2, protocol::DwarfName::Nori, JobState::Idle, nap, true),
            named(
                3,
                3,
                protocol::DwarfName::Dori,
                JobState::Idle,
                gather,
                false,
            ),
            named(
                4,
                4,
                protocol::DwarfName::Bifur,
                JobState::Walk,
                gather,
                false,
            ),
        ];

        let framebuffer = render(&mirror(&snapshot), &normal_state((2, 1), 1), 5, 6);
        let tunic = dwarf_colour(protocol::DwarfColour::Blue);
        assert_eq!(
            framebuffer.cell(1, 1),
            Cell {
                glyph: NAP_GLYPH,
                fg: tunic
            }
        );
        assert_eq!(
            framebuffer.cell(2, 1),
            Cell {
                glyph: NAP_GLYPH,
                fg: MISERY_COLOUR
            }
        );
        assert_eq!(
            framebuffer.cell(3, 1),
            Cell {
                glyph: '☻',
                fg: tunic
            }
        );
        assert_eq!(framebuffer.cell(4, 1).glyph, '☻');

        let framebuffer = render(&mirror(&snapshot), &normal_state((2, 1), 1), 160, 6);
        let row: String = (0..160).map(|x| framebuffer.cell(x, 3).glyph).collect();
        assert!(
            row.starts_with(
                "Ori Ironhand miner napping  Nori Ironhand miner miserable napping  \
                 Dori Ironhand miner by the fire  Bifur Ironhand miner  "
            ),
            "{row:?}"
        );
        assert_eq!(
            framebuffer.cell(19, 3).fg,
            STATUS_TEXT,
            "the word is status grey"
        );
        let status: String = (0..160).map(|x| framebuffer.cell(x, 4).glyph).collect();
        assert!(
            status
                .trim_end()
                .ends_with("hungry 1  miserable 1  fire 1  nap 2"),
            "{status:?}"
        );
    }

    /// 13.10 (Q6): a miserable dwarf's `☻` is `MISERY_COLOUR` and a hungry one keeps his tunic;
    /// the roster puts the need after the trade, and the status line counts both.
    #[test]
    fn a_miserable_dwarf_is_drawn_cold_and_the_roster_and_status_name_the_needs() {
        let dims = Dims { x: 5, y: 3, z: 3 };
        let mut snapshot = empty_snapshot(dims);
        let named = |id, x, name, colour, hungry, miserable| Entity {
            id,
            kind: EntityKind::Dwarf,
            pos: [x, 1, 1],
            state: JobState::Idle,
            light: None,
            identity: Some(protocol::Identity {
                name,
                epithet: protocol::Epithet::Ironhand,
                colour,
            }),
            profession: Some(protocol::Profession::Miner),
            job: None,
            carrying: None,
            hungry: Some(hungry),
            miserable: Some(miserable),
            idle: None,
        };
        snapshot.entities = vec![
            named(
                1,
                1,
                protocol::DwarfName::Ori,
                protocol::DwarfColour::Blue,
                false,
                false,
            ),
            named(
                2,
                2,
                protocol::DwarfName::Nori,
                protocol::DwarfColour::Red,
                true,
                false,
            ),
            named(
                3,
                3,
                protocol::DwarfName::Dori,
                protocol::DwarfColour::Green,
                true,
                true,
            ),
        ];

        let framebuffer = render(&mirror(&snapshot), &normal_state((2, 1), 1), 5, 6);
        assert_eq!(
            framebuffer.cell(1, 1).fg,
            dwarf_colour(protocol::DwarfColour::Blue)
        );
        assert_eq!(
            framebuffer.cell(2, 1).fg,
            dwarf_colour(protocol::DwarfColour::Red),
            "a hungry dwarf keeps his tunic"
        );
        assert_eq!(
            framebuffer.cell(3, 1),
            Cell {
                glyph: '☻',
                fg: MISERY_COLOUR,
            }
        );
        let framebuffer = render(&mirror(&snapshot), &normal_state((2, 1), 1), 80, 6);
        let row: String = (0..80).map(|x| framebuffer.cell(x, 3).glyph).collect();
        assert!(
            row.starts_with(
                "Ori Ironhand miner  Nori Ironhand miner hungry  Dori Ironhand miner miserable  "
            ),
            "{row:?}"
        );
        let status: String = (0..80).map(|x| framebuffer.cell(x, 4).glyph).collect();
        assert!(
            status.contains("dwarves 3  N up  hungry 2  miserable 1"),
            "{status:?}"
        );

        // 13.10 review (Wolf, D2 (a)): a refusal comes before the counts, so at 80 columns it
        // shows whole while anyone is hungry and the counts give way instead. 13.11 review P8
        // re-pin (was `... cells  hungr`, a count clipped mid-word): the counts stop at the first
        // that does not fit whole.
        let mut state = normal_state((2, 1), 1);
        state.refusal = Some(protocol::Refusal::PlaceStockpile {
            rect: protocol::Rect {
                min: [2, 1, 1],
                max: [2, 1, 1],
            },
        });
        let framebuffer = render(&mirror(&snapshot), &state, 80, 6);
        let status: String = (0..80).map(|x| framebuffer.cell(x, 4).glyph).collect();
        assert!(
            status
                .trim_end()
                .ends_with("N up  stockpile refused: no valid cells"),
            "{status:?}"
        );

        // 13.10 review round 2 (Wolf, (b)): a fed crew still shows its counts, and a world that
        // reports no needs (hunger off: simd sends neither flag) shows none.
        for entity in &mut snapshot.entities {
            (entity.hungry, entity.miserable) = (Some(false), Some(false));
        }
        let framebuffer = render(&mirror(&snapshot), &normal_state((2, 1), 1), 80, 6);
        let status: String = (0..80).map(|x| framebuffer.cell(x, 4).glyph).collect();
        assert_eq!(
            status.trim_end(),
            "tick 0  normal  z 1/2  dwarves 3  N up  hungry 0  miserable 0  fire 0  nap 0"
        );
        for entity in &mut snapshot.entities {
            (entity.hungry, entity.miserable) = (None, None);
        }
        let framebuffer = render(&mirror(&snapshot), &normal_state((2, 1), 1), 80, 6);
        let status: String = (0..80).map(|x| framebuffer.cell(x, 4).glyph).collect();
        // 13.11 re-pin: the idle counts follow any dwarf, need or none.
        assert_eq!(
            status.trim_end(),
            "tick 0  normal  z 1/2  dwarves 3  N up  fire 0  nap 0"
        );
    }

    /// 13.11 review P8: a count goes on the status line only if it fits whole. Twelve napping
    /// dwarves at a width one short of the whole line: `nap 12` is left off, never clipped to
    /// `nap 1`; at the full width it shows.
    #[test]
    fn a_status_count_shows_whole_or_not_at_all() {
        let mut snapshot = empty_snapshot(Dims { x: 14, y: 3, z: 3 });
        snapshot.entities = (1..=12)
            .map(|id| Entity {
                id,
                kind: EntityKind::Dwarf,
                pos: [id as i32, 1, 1],
                state: JobState::Idle,
                light: None,
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: Some(protocol::IdleKind::Nap),
            })
            .collect();
        let status = |w: u16| -> String {
            let framebuffer = render(&mirror(&snapshot), &normal_state((2, 1), 1), w, 6);
            (0..w)
                .map(|x| framebuffer.cell(x, 4).glyph)
                .collect::<String>()
                .trim_end()
                .to_string()
        };
        let whole = status(160);
        assert!(whole.ends_with("  fire 0  nap 12"), "{whole:?}");
        let w = u16::try_from(whole.chars().count()).unwrap();
        assert_eq!(status(w), whole);
        let short = status(w - 1);
        assert!(short.ends_with("  fire 0"), "{short:?}");
    }

    /// 12.2 (Wolf at the seat): a named dwarf is `☻` in his tunic colour, carrying or not, so the
    /// map tells the five apart. Job and carry state no longer show on a named dwarf's glyph.
    #[test]
    fn a_named_dwarf_is_drawn_in_his_tunic_colour_and_a_nameless_one_in_his_job_colour() {
        let dims = Dims { x: 5, y: 3, z: 3 };
        let mut snapshot = empty_snapshot(dims);
        snapshot.items = vec![Item {
            id: 9,
            pos: [3, 1, 1],
            kind: protocol::ItemKind::Stone,
            count: 1,
        }];
        let named = |id, x, colour| Entity {
            id,
            kind: EntityKind::Dwarf,
            pos: [x, 1, 1],
            state: JobState::Walk,
            light: None,
            identity: Some(protocol::Identity {
                name: protocol::DwarfName::Ori,
                epithet: protocol::Epithet::Ironhand,
                colour,
            }),
            profession: None,
            job: None,
            carrying: None,
            hungry: None,
            miserable: None,
            idle: None,
        };
        snapshot.entities = vec![
            named(1, 1, protocol::DwarfColour::Blue),
            named(2, 3, protocol::DwarfColour::Red),
            Entity {
                id: 3,
                kind: EntityKind::Dwarf,
                pos: [4, 1, 1],
                state: JobState::Walk,
                light: None,
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            },
        ];

        let framebuffer = render(&mirror(&snapshot), &normal_state((2, 1), 1), 5, 6);

        assert_eq!(
            framebuffer.cell(1, 1),
            Cell {
                glyph: '☻',
                fg: dwarf_colour(protocol::DwarfColour::Blue),
            }
        );
        assert_eq!(
            framebuffer.cell(3, 1),
            Cell {
                glyph: carrier_cell().glyph,
                fg: dwarf_colour(protocol::DwarfColour::Red),
            }
        );
        assert_eq!(
            framebuffer.cell(4, 1),
            entity_cell(EntityKind::Dwarf, JobState::Walk)
        );
    }

    /// Repointed at story 3.3: a dwarf on a stone used to hide it behind a plain `☺`, which is
    /// exactly the state the haul loop has to be able to show.
    #[test]
    fn items_draw_only_on_the_viewed_level_and_a_shared_cell_draws_the_carrier() {
        let dims = Dims { x: 5, y: 3, z: 3 };
        let mut snapshot = empty_snapshot(dims);
        snapshot.items = vec![
            Item {
                id: 5,
                pos: [1, 1, 1],
                kind: protocol::ItemKind::Stone,
                count: 1,
            },
            Item {
                id: 6,
                pos: [3, 1, 2],
                kind: protocol::ItemKind::Stone,
                count: 1,
            },
        ];
        snapshot.entities = vec![Entity {
            id: 1,
            kind: EntityKind::Dwarf,
            pos: [1, 1, 1],
            state: JobState::Idle,
            light: None,
            identity: None,
            profession: None,
            job: None,
            carrying: None,
            hungry: None,
            miserable: None,
            idle: None,
        }];

        let framebuffer = render(&mirror(&snapshot), &normal_state((2, 1), 1), 5, 6);

        assert_eq!(framebuffer.cell(1, 1), carrier_cell());
        assert_eq!(framebuffer.cell(3, 1), BLANK);
        assert_eq!(
            framebuffer
                .cells
                .iter()
                .filter(|cell| cell.glyph == '☺' || cell.glyph == '*')
                .count(),
            0,
            "a shared cell must draw neither the plain dwarf nor the stone"
        );

        // The stone one level up must not count towards the dwarf's cell: the count has to use
        // the same z filter the draw does.
        snapshot.items[0].pos = [1, 1, 2];
        let framebuffer = render(&mirror(&snapshot), &normal_state((2, 1), 1), 5, 6);
        assert_eq!(framebuffer.cell(1, 1).glyph, '☺');

        snapshot.items[0].pos = [1, 1, 1];
        snapshot.entities.clear();
        let framebuffer = render(&mirror(&snapshot), &normal_state((2, 1), 1), 5, 6);
        assert_eq!(framebuffer.cell(1, 1).glyph, '*');
    }

    /// Wolf, 2026-09-28: a full pile drew only grey `*`s, the same as loose stones, and read as
    /// "the fire is inside the stockpile". A stored stone must look stored.
    #[test]
    fn a_stone_on_a_stockpile_cell_draws_in_the_stockpile_colour() {
        let mut snapshot = empty_snapshot(Dims { x: 5, y: 3, z: 2 });
        snapshot.zones = vec![Zone { pos: [1, 1, 1] }, Zone { pos: [2, 1, 1] }];
        snapshot.items = vec![
            Item {
                id: 5,
                pos: [1, 1, 1],
                kind: protocol::ItemKind::Stone,
                count: 1,
            },
            Item {
                id: 6,
                pos: [3, 1, 1],
                kind: protocol::ItemKind::Stone,
                count: 1,
            },
        ];

        let framebuffer = render(&mirror(&snapshot), &normal_state((2, 1), 1), 5, 6);

        assert_eq!(framebuffer.cell(1, 1), stored_item_cell());
        assert_eq!(framebuffer.cell(2, 1), zone_cell());
        assert_eq!(framebuffer.cell(3, 1), item_cell());
        assert_ne!(stored_item_cell().fg, item_cell().fg);
    }

    /// 12.7: a log draws `=`, not the stone's `*`, and a stored log draws it in the stockpile green.
    #[test]
    fn a_wood_item_draws_as_a_log_and_a_stored_one_in_the_stockpile_colour() {
        let mut snapshot = empty_snapshot(Dims { x: 5, y: 3, z: 2 });
        snapshot.zones = vec![Zone { pos: [1, 1, 1] }];
        snapshot.items = vec![
            Item {
                id: 5,
                pos: [1, 1, 1],
                kind: protocol::ItemKind::Wood,
                count: 1,
            },
            Item {
                id: 6,
                pos: [3, 1, 1],
                kind: protocol::ItemKind::Wood,
                count: 1,
            },
        ];

        let framebuffer = render(&mirror(&snapshot), &normal_state((2, 1), 1), 5, 6);

        assert_eq!(framebuffer.cell(3, 1), wood_item_cell());
        assert_eq!(framebuffer.cell(1, 1), stored_wood_item_cell());
        assert_eq!(framebuffer.cell(3, 1).glyph, '=');
        assert_eq!(framebuffer.cell(1, 1).fg, zone_cell().fg);
    }

    /// 12.10: each ore item draws its own glyph, and a stored one keeps that glyph in zone green.
    #[test]
    fn an_ore_item_draws_its_own_glyph_and_a_stored_one_in_the_stockpile_colour() {
        let mut snapshot = empty_snapshot(Dims { x: 5, y: 3, z: 2 });
        snapshot.zones = vec![Zone { pos: [1, 1, 1] }, Zone { pos: [2, 1, 1] }];
        snapshot.items = vec![
            Item {
                id: 5,
                pos: [1, 1, 1],
                kind: protocol::ItemKind::Tetrahedrite,
                count: 1,
            },
            Item {
                id: 6,
                pos: [2, 1, 1],
                kind: protocol::ItemKind::Bloodstone,
                count: 1,
            },
            Item {
                id: 7,
                pos: [3, 1, 1],
                kind: protocol::ItemKind::Tetrahedrite,
                count: 1,
            },
            Item {
                id: 8,
                pos: [4, 1, 1],
                kind: protocol::ItemKind::Bloodstone,
                count: 1,
            },
        ];

        let framebuffer = render(&mirror(&snapshot), &normal_state((2, 1), 1), 5, 6);

        assert_eq!(framebuffer.cell(1, 1), stored_tetrahedrite_item_cell());
        assert_eq!(framebuffer.cell(2, 1), stored_bloodstone_item_cell());
        assert_eq!(framebuffer.cell(3, 1), tetrahedrite_item_cell());
        assert_eq!(framebuffer.cell(4, 1), bloodstone_item_cell());
        assert_eq!(framebuffer.cell(1, 1).glyph, '•');
        assert_eq!(framebuffer.cell(2, 1).glyph, '◊');
        assert_eq!(framebuffer.cell(1, 1).fg, zone_cell().fg);
        assert_eq!(framebuffer.cell(2, 1).fg, zone_cell().fg);
    }

    /// 13.9: a 9x7 view centred on (32,32). Ripe bush at +0, growing at +1, a marked ripe bush at +2,
    /// berries on open ground at +3, a bush under an item, and a second marked ripe bush, later.
    fn forage_mirror() -> (Mirror, ViewState) {
        let dims = Dims { x: 64, y: 64, z: 3 };
        let mut snapshot = empty_snapshot(dims);
        snapshot.plants = vec![
            protocol::Plant {
                pos: [32, 32, 1],
                state: protocol::PlantState::Ripe,
            },
            protocol::Plant {
                pos: [33, 32, 1],
                state: protocol::PlantState::Growing,
            },
            // Under an item.
            protocol::Plant {
                pos: [32, 33, 1],
                state: protocol::PlantState::Ripe,
            },
            // Marked.
            protocol::Plant {
                pos: [33, 33, 1],
                state: protocol::PlantState::Ripe,
            },
            protocol::Plant {
                pos: [34, 32, 1],
                state: protocol::PlantState::Ripe,
            },
        ];
        snapshot.designations = vec![
            Designation {
                pos: [34, 32, 1],
                kind: protocol::DesignationKind::Forage,
            },
            Designation {
                pos: [33, 33, 1],
                kind: protocol::DesignationKind::Forage,
            },
        ];
        snapshot.items = vec![
            Item {
                id: 1,
                pos: [35, 32, 1],
                kind: protocol::ItemKind::Berries,
                count: 1,
            },
            Item {
                id: 2,
                pos: [32, 33, 1],
                kind: protocol::ItemKind::Berries,
                count: 1,
            },
        ];
        let mirror = mirror(&snapshot);
        let state = initial(&mirror, Some(1));
        (mirror, state)
    }

    fn at(framebuffer: &Framebuffer, x: i64, y: i64, state: &ViewState) -> Cell {
        let (w, h) = (framebuffer.w, framebuffer.h - FOOTER_ROWS);
        let sx = x - state.camera.0 + i64::from(w) / 2;
        let sy = y - state.camera.1 + i64::from(h) / 2;
        framebuffer.cell(sx as u16, sy as u16)
    }

    #[test]
    fn forage_things_draw_their_glyph_and_colour() {
        let (mirror, state) = forage_mirror();
        let framebuffer = render(&mirror, &state, 11, 12);
        assert_eq!(at(&framebuffer, 32, 32, &state), ripe_bush_cell());
        assert_eq!(at(&framebuffer, 33, 32, &state), growing_bush_cell());
        assert_eq!(
            at(&framebuffer, 34, 32, &state),
            designation_cell(DesignationKind::Forage)
        );
        assert_eq!(at(&framebuffer, 34, 32, &state), marked_bush_cell());
        assert_ne!(
            at(&framebuffer, 34, 32, &state),
            ripe_bush_cell(),
            "a marked ripe bush is drawn differently from an unmarked one"
        );
        assert_eq!(at(&framebuffer, 35, 32, &state), berries_item_cell());
        assert_ne!(ripe_bush_cell().fg, growing_bush_cell().fg);
    }

    /// Draw order: marks, then items over them. A marked bush is drawn as its mark, never
    /// overpainted by the plant.
    #[test]
    fn forage_draw_order_holds() {
        let (mirror, state) = forage_mirror();
        let framebuffer = render(&mirror, &state, 11, 12);
        assert_eq!(
            at(&framebuffer, 32, 33, &state),
            berries_item_cell(),
            "an item shows over a bush"
        );
        assert_eq!(
            at(&framebuffer, 33, 33, &state),
            marked_bush_cell(),
            "a marked bush shows its mark, not the bare bush"
        );
    }

    #[test]
    fn the_forage_tally_counts_each_kind_and_range_checks() {
        let (mirror, state) = forage_mirror();
        let framebuffer = render(&mirror, &state, 11, 12);
        let tally = tally_marks(&mirror, &state, &framebuffer);
        // Drawn: the item hides one ripe bush; a marked bush counts as ripe AND as marked.
        assert_eq!(
            tally.drawn_forage,
            ForageTally {
                ripe: 3,
                growing: 1,
                berries: 2,
                marked: 2,
            }
        );
        assert_eq!(
            tally.mirror_forage,
            ForageTally {
                ripe: 4,
                growing: 1,
                berries: 2,
                marked: 2,
            }
        );
        assert_eq!(tally.drawn_designations, tally.mirror_designations);
        assert!(tally.complete(), "a forage mark under its bush is drawn");
        // Off this level, nothing is held or drawn.
        let other = ViewState { z: 0, ..state };
        let tally = tally_marks(&mirror, &other, &render(&mirror, &other, 11, 12));
        assert_eq!(tally.mirror_forage, ForageTally::default());
        assert_eq!(tally.drawn_forage, ForageTally::default());
    }

    /// 12.7: the `marks:` tally counts a cut mark. A cut glyph the tally does not know reads as
    /// "drawn 0 of 1" and the frame calls itself incomplete.
    #[test]
    fn the_mark_tally_counts_a_cut_mark() {
        let dims = Dims { x: 64, y: 64, z: 3 };
        let mut snapshot = empty_snapshot(dims);
        snapshot.designations = vec![Designation {
            pos: [32, 32, 1],
            kind: DesignationKind::Cut,
        }];
        let mirror = mirror(&snapshot);
        let state = initial(&mirror, Some(1));
        let framebuffer = render(&mirror, &state, 11, 9);
        assert!(framebuffer.cells.iter().any(|cell| cell.glyph == '/'));
        let tally = tally_marks(&mirror, &state, &framebuffer);
        assert_eq!(tally.mirror_designations, 1);
        assert_eq!(tally.drawn_designations, 1, "the cut glyph was not counted");
        assert!(tally.complete());
    }

    /// 13.9 R3: a marked bush with no other mark keeps the frame complete, and the same bush
    /// unmarked is drawn as a plain ripe bush.
    #[test]
    fn a_marked_bush_is_drawn_marked_and_keeps_the_tally_complete() {
        let mut snapshot = empty_snapshot(Dims { x: 64, y: 64, z: 3 });
        snapshot.plants = vec![protocol::Plant {
            pos: [32, 32, 1],
            state: protocol::PlantState::Ripe,
        }];
        let unmarked = mirror(&snapshot);
        let state = initial(&unmarked, Some(1));
        let plain = render(&unmarked, &state, 11, 9);
        assert_eq!(at(&plain, 32, 32, &state), ripe_bush_cell());

        snapshot.designations = vec![Designation {
            pos: [32, 32, 1],
            kind: DesignationKind::Forage,
        }];
        let marked = mirror(&snapshot);
        let framebuffer = render(&marked, &state, 11, 9);
        assert_eq!(at(&framebuffer, 32, 32, &state), marked_bush_cell());
        let tally = tally_marks(&marked, &state, &framebuffer);
        assert_eq!(
            (tally.drawn_designations, tally.mirror_designations),
            (1, 1)
        );
        assert!(tally.complete());
    }

    #[test]
    fn offscreen_items_are_discarded_before_indexing_the_framebuffer() {
        let dims = Dims {
            x: 128,
            y: 128,
            z: 1,
        };
        let mut snapshot = empty_snapshot(dims);
        snapshot.items = vec![Item {
            id: 5,
            pos: [0, 0, 0],
            kind: protocol::ItemKind::Stone,
            count: 1,
        }];
        snapshot.entities = vec![Entity {
            id: 1,
            kind: EntityKind::Dwarf,
            pos: [127, 127, 0],
            state: JobState::Idle,
            light: None,
            identity: None,
            profession: None,
            job: None,
            carrying: None,
            hungry: None,
            miserable: None,
            idle: None,
        }];

        let framebuffer = render(&mirror(&snapshot), &normal_state((127, 127), 0), 5, 5);

        assert!(framebuffer.cells.iter().all(|cell| *cell != item_cell()));
        assert!(
            framebuffer.cells.iter().all(|cell| *cell != carrier_cell()),
            "an off-screen stone was counted against an on-screen dwarf"
        );
        assert!(framebuffer.cells.iter().any(|cell| cell.glyph == '☺'));
    }

    #[test]
    fn two_dwarves_on_one_cell_draw_the_crowd_glyph() {
        let dims = Dims { x: 3, y: 3, z: 1 };
        let mut snapshot = empty_snapshot(dims);
        // A stone under them too: the crowd glyph wins over the carrier glyph, or two dwarves
        // sharing a stockpile tile would read as one carrier.
        snapshot.items = vec![Item {
            id: 5,
            pos: [1, 1, 0],
            kind: protocol::ItemKind::Stone,
            count: 1,
        }];
        snapshot.entities = vec![
            Entity {
                id: 1,
                kind: EntityKind::Dwarf,
                pos: [1, 1, 0],
                state: JobState::Idle,
                light: None,
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            },
            Entity {
                id: 2,
                kind: EntityKind::Dwarf,
                pos: [1, 1, 0],
                state: JobState::Walk,
                light: None,
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            },
        ];

        let framebuffer = render(&mirror(&snapshot), &normal_state((1, 1), 0), 3, 6);

        assert_eq!(framebuffer.cell(1, 1).glyph, '⚇');
        assert_eq!(
            framebuffer
                .cells
                .iter()
                .filter(|cell| cell.glyph == '☺' || cell.glyph == '☻' || cell.glyph == '*')
                .count(),
            0
        );
    }

    #[test]
    fn marks_draw_only_on_the_viewed_level() {
        let dims = Dims { x: 5, y: 5, z: 2 };
        let mut snapshot = empty_snapshot(dims);
        snapshot.designations = vec![
            Designation {
                pos: [1, 2, 1],
                kind: DesignationKind::Dig,
            },
            Designation {
                pos: [2, 2, 0],
                kind: DesignationKind::Channel,
            },
        ];
        snapshot.zones = vec![Zone { pos: [3, 2, 1] }, Zone { pos: [2, 2, 0] }];

        let framebuffer = render(&mirror(&snapshot), &normal_state((2, 2), 1), 5, 6);

        assert_eq!(framebuffer.cell(1, 1).glyph, '×');
        assert_eq!(framebuffer.cell(3, 1).glyph, '≡');
        assert_eq!(framebuffer.cell(2, 1), BLANK);
    }

    #[test]
    fn marker_layers_follow_terrain_zone_designation_item_entity_pending_cursor_order() {
        let dims = Dims { x: 7, y: 3, z: 1 };
        let mut snapshot = empty_snapshot(dims);
        for x in 0..=5 {
            snapshot.tiles[index(dims, x, 1, 0)] = Tile::Solid(Material::Stone);
        }
        snapshot.zones = vec![Zone { pos: [0, 1, 0] }, Zone { pos: [1, 1, 0] }];
        snapshot.designations = vec![
            Designation {
                pos: [1, 1, 0],
                kind: DesignationKind::Dig,
            },
            Designation {
                pos: [2, 1, 0],
                kind: DesignationKind::Channel,
            },
        ];
        snapshot.items = vec![
            Item {
                id: 5,
                pos: [2, 1, 0],
                kind: protocol::ItemKind::Stone,
                count: 1,
            },
            Item {
                id: 6,
                pos: [3, 1, 0],
                kind: protocol::ItemKind::Stone,
                count: 1,
            },
            Item {
                id: 7,
                pos: [4, 1, 0],
                kind: protocol::ItemKind::Stone,
                count: 1,
            },
        ];
        snapshot.entities = vec![
            Entity {
                id: 8,
                kind: EntityKind::Torch,
                pos: [3, 1, 0],
                state: JobState::Idle,
                light: Some(protocol::LightKind::Torch),
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            },
            Entity {
                id: 9,
                kind: EntityKind::Campfire,
                pos: [4, 1, 0],
                state: JobState::Idle,
                light: Some(protocol::LightKind::Campfire),
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            },
            Entity {
                id: 1,
                kind: EntityKind::Dwarf,
                pos: [4, 1, 0],
                state: JobState::Idle,
                light: None,
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            },
            Entity {
                id: 2,
                kind: EntityKind::Dwarf,
                pos: [5, 1, 0],
                state: JobState::Idle,
                light: None,
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            },
        ];
        let state = ViewState {
            mode: Mode::Dig,
            cursor: (6, 1),
            anchor: Some((5, 1)),
            ..normal_state((3, 1), 0)
        };

        let framebuffer = render(&mirror(&snapshot), &state, 7, 6);

        assert_eq!(framebuffer.cell(0, 1).glyph, '≡');
        assert_eq!(framebuffer.cell(1, 1).glyph, '×');
        assert_eq!(framebuffer.cell(2, 1).glyph, '*');
        assert_eq!(
            framebuffer.cell(3, 1),
            entity_cell(EntityKind::Torch, JobState::Idle)
        );
        // Dwarves win over emitters and retain their dwarf-only item contention rule.
        assert_eq!(framebuffer.cell(4, 1).glyph, '☻');
        assert_eq!(framebuffer.cell(5, 1).glyph, 'd');
        assert_eq!(framebuffer.cell(6, 1).glyph, '+');
    }

    #[test]
    fn walking_and_idle_dwarves_render_different_colors() {
        let dims = Dims { x: 3, y: 1, z: 1 };
        let mut snapshot = empty_snapshot(dims);
        snapshot.entities = vec![
            Entity {
                id: 1,
                kind: EntityKind::Dwarf,
                pos: [0, 0, 0],
                state: JobState::Idle,
                light: None,
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            },
            Entity {
                id: 2,
                kind: EntityKind::Dwarf,
                pos: [2, 0, 0],
                state: JobState::Walk,
                light: None,
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            },
        ];
        let state = normal_state((1, 0), 0);

        let framebuffer = render(&mirror(&snapshot), &state, 3, 5);

        // The glyph is deliberately the same for both: what must differ is the colour, so
        // assert on `fg` alone. Comparing whole cells would also pass on a glyph change.
        let (idle, walking) = (framebuffer.cell(0, 0), framebuffer.cell(2, 0));
        assert_eq!(idle.glyph, walking.glyph);
        assert_ne!(idle.fg, walking.fg);
    }

    /// The peek-below cap itself, not just its dimming: ground exactly
    /// `PEEK_DEPTH` levels down is drawn, one level deeper is not. Widening
    /// `PEEK_DEPTH` must turn this red.
    #[test]
    fn peek_below_stops_at_three_levels() {
        let dims = Dims { x: 2, y: 1, z: 8 };
        let mut snapshot = empty_snapshot(dims);
        snapshot.tiles[index(dims, 0, 0, 4)] = Tile::Solid(Material::Snow);
        snapshot.tiles[index(dims, 1, 0, 3)] = Tile::Solid(Material::Snow);
        let state = normal_state((1, 0), 7);

        let framebuffer = render(&mirror(&snapshot), &state, 4, 5);

        assert_eq!(
            framebuffer.cell(1, 0),
            Cell {
                glyph: '░',
                fg: (45, 47, 50),
            }
        );
        assert_eq!(framebuffer.cell(2, 0), BLANK);
    }

    #[test]
    fn status_line_reports_speed_z_and_dwarf_count() {
        let dims = Dims {
            x: 40,
            y: 40,
            z: 32,
        };
        let mut snapshot = empty_snapshot(dims);
        snapshot.tick = 87;
        snapshot.entities = (0..3)
            .map(|id| Entity {
                id,
                kind: EntityKind::Dwarf,
                pos: [1, 1, 30],
                state: JobState::Idle,
                light: None,
                identity: None,
                profession: None,
                job: None,
                carrying: None,
                hungry: None,
                miserable: None,
                idle: None,
            })
            .collect();
        snapshot.entities.push(Entity {
            id: 9,
            kind: EntityKind::Campfire,
            pos: [2, 2, 30],
            state: JobState::Idle,
            light: Some(protocol::LightKind::Campfire),
            identity: None,
            profession: None,
            job: None,
            carrying: None,
            hungry: None,
            miserable: None,
            idle: None,
        });
        let state = normal_state((12, 34), 19);

        let framebuffer = render(&mirror(&snapshot), &state, 78, 4);
        let status: String = (0..78).map(|x| framebuffer.cell(x, 2).glyph).collect();

        // 13.11 re-pin: the idle counts close the line whenever a dwarf is on the map.
        assert_eq!(
            status,
            "tick 87  normal  z 19/31  dwarves 3  N up  fire 0  nap 0                      "
        );
    }

    #[test]
    fn status_and_hint_occupy_the_bottom_two_rows() {
        let snapshot = empty_snapshot(Dims { x: 3, y: 3, z: 1 });
        let state = normal_state((1, 1), 0);

        let framebuffer = render(&mirror(&snapshot), &state, 80, 4);
        let status: String = (0..80).map(|x| framebuffer.cell(x, 2).glyph).collect();
        let hint: String = (0..80).map(|x| framebuffer.cell(x, 3).glyph).collect();

        assert!(status.starts_with("tick 0  normal  z 0/0  dwarves 0"));
        assert!(!status.contains("hjkl"));
        assert!(hint.contains("hjkl"));
        assert!(hint.contains("q quit client"));
    }

    #[test]
    fn hint_bar_names_every_modes_keys_and_fits_eighty_columns() {
        let snapshot = empty_snapshot(Dims { x: 3, y: 3, z: 1 });
        for mode in [
            Mode::Normal,
            Mode::Dig,
            Mode::Channel,
            Mode::Stockpile,
            Mode::Remove,
        ] {
            for anchored in [false, true] {
                let mut state = normal_state((1, 1), 0);
                state.mode = mode;
                state.anchor = anchored.then_some((1, 1));
                // Rendered WIDER than the budget on purpose. Reading 80 columns out of an
                // 80-wide framebuffer and asserting `<= 80` cannot fail — an over-long hint
                // would be silently truncated into a pass. At 120 the full hint survives, so
                // the width assertion below is the real guard AC10 asks for.
                let framebuffer = render(&mirror(&snapshot), &state, 120, 4);
                let hint: String = (0..120)
                    .map(|x| framebuffer.cell(x, 3).glyph)
                    .collect::<String>()
                    .trim_end()
                    .to_string();

                assert!(hint.chars().count() <= 80, "{mode:?}: {hint:?}");
                assert!(hint.contains("hjkl"), "{mode:?}: {hint:?}");
                match mode {
                    Mode::Normal => {
                        for key in ["d dig", "c channel", "p stockpile", "x clear"] {
                            assert!(hint.contains(key), "normal hint missed {key:?}: {hint:?}");
                        }
                        assert!(hint.contains("q quit client"));
                    }
                    Mode::Dig => assert!(hint.starts_with("dig:")),
                    Mode::Channel => assert!(hint.starts_with("channel:")),
                    Mode::Stockpile => assert!(hint.starts_with("stockpile:")),
                    Mode::Remove => assert!(hint.contains("clear marks + stockpiles")),
                }
                if mode != Mode::Normal {
                    assert!(hint.contains(if anchored {
                        "Enter commit"
                    } else {
                        "Enter anchor"
                    }));
                    assert!(hint.contains(if anchored {
                        "Esc unanchor"
                    } else {
                        "Esc normal"
                    }));
                }
            }
        }
    }

    #[test]
    fn status_line_fits_eighty_columns_without_truncation_at_large_ticks() {
        let dims = Dims {
            x: 40,
            y: 40,
            z: 32,
        };
        for (speed, wire_name) in [
            (Speed::Paused, "paused"),
            (Speed::Normal, "normal"),
            (Speed::Fast, "fast"),
            (Speed::Fast2x, "fast2x"),
            (Speed::Fast4x, "fast4x"),
        ] {
            let mut state = normal_state((12, 34), 19);
            state.speed = speed;
            let mut snapshot = empty_snapshot(dims);
            snapshot.tick = 9_999_999;
            snapshot.speed = speed;
            snapshot.entities = (0..5)
                .map(|id| Entity {
                    id,
                    kind: EntityKind::Dwarf,
                    pos: [1, 1, 30],
                    state: JobState::Idle,
                    light: None,
                    identity: None,
                    profession: None,
                    job: None,
                    carrying: None,
                    hungry: None,
                    miserable: None,
                    idle: None,
                })
                .collect();
            // Worst case with the compass appended is 46 of 80 columns, so the budget this
            // test guards still holds with room to spare. 13.11: 61 with the idle counts.
            let expected =
                format!("tick 9999999  {wire_name}  z 19/31  dwarves 5  N up  fire 0  nap 0");

            let framebuffer = render(&mirror(&snapshot), &state, 80, 4);
            let rendered_width = (0..80)
                .take_while(|x| framebuffer.cell(*x, 2).fg == STATUS_TEXT)
                .count();
            let expected_width = expected.chars().count();
            let rendered: String = (0..expected_width as u16)
                .map(|x| framebuffer.cell(x, 2).glyph)
                .collect();

            assert!(
                rendered_width <= 80,
                "{speed:?} status was {rendered_width} columns"
            );
            assert_eq!(rendered_width, expected_width);
            assert_eq!(rendered, expected);
            // The LAST character of the line, pinning that nothing was truncated off the tail.
            assert_eq!(framebuffer.cell((expected_width - 1) as u16, 2).glyph, '0');
        }
    }

    #[test]
    fn modified_keys_are_ignored_except_ctrl_c_and_shift() {
        let dims = Dims { x: 3, y: 4, z: 2 };
        let mut state = normal_state((1, 1), 0);

        for code in [KeyCode::Char('l'), KeyCode::Char('j'), KeyCode::Char('q')] {
            assert_eq!(
                apply_key(
                    &mut state,
                    KeyEvent::new(code, KeyModifiers::CONTROL),
                    dims,
                    (80, 24),
                ),
                Action::Ignore
            );
        }
        assert_eq!((state.camera, state.confirming_quit), ((1, 1), false));

        // `<` and `>` arrive with SHIFT held on most layouts.
        assert_eq!(
            apply_key(
                &mut state,
                KeyEvent::new(KeyCode::Char('>'), KeyModifiers::SHIFT),
                dims,
                (80, 24),
            ),
            Action::Redraw
        );
        assert_eq!(state.z, 1);

        assert_eq!(
            apply_key(
                &mut state,
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                dims,
                (80, 24),
            ),
            Action::Quit
        );
    }

    #[test]
    fn mode_keys_enter_only_from_normal_and_escape_backs_out_one_level() {
        let dims = Dims { x: 20, y: 20, z: 3 };
        for (key, mode) in [
            ('d', Mode::Dig),
            ('c', Mode::Channel),
            ('p', Mode::Stockpile),
            ('x', Mode::Remove),
        ] {
            let mut state = normal_state((7, 9), 1);
            state.cursor = (0, 0);

            assert_eq!(
                apply_key(&mut state, press(KeyCode::Char(key)), dims, (9, 7)),
                Action::Redraw
            );
            assert_eq!(state.mode, mode);
            assert_eq!(state.cursor, (7, 9));
            assert_eq!(state.anchor, None);

            assert_eq!(
                apply_key(&mut state, press(KeyCode::Char('d')), dims, (9, 7)),
                Action::Ignore
            );
            assert_eq!(state.mode, mode);

            state.anchor = Some(state.cursor);
            assert_eq!(
                apply_key(&mut state, press(KeyCode::Esc), dims, (9, 7)),
                Action::Redraw
            );
            assert_eq!(state.mode, mode);
            assert_eq!(state.anchor, None);
            assert_eq!(
                apply_key(&mut state, press(KeyCode::Esc), dims, (9, 7)),
                Action::Redraw
            );
            assert_eq!(state.mode, Mode::Normal);
        }
    }

    #[test]
    fn speed_save_load_and_quit_keys_remain_global_in_every_mode() {
        let dims = Dims { x: 20, y: 20, z: 3 };
        for mode in [Mode::Dig, Mode::Channel, Mode::Stockpile, Mode::Remove] {
            let mut state = normal_state((7, 9), 1);
            state.mode = mode;
            assert_eq!(
                apply_key(&mut state, press(KeyCode::Char('S')), dims, (9, 7)),
                Action::Command(Command::Save)
            );
            assert_eq!(
                apply_key(&mut state, press(KeyCode::Char('L')), dims, (9, 7)),
                Action::Command(Command::Load)
            );
            assert_eq!(
                apply_key(&mut state, press(KeyCode::Char('+')), dims, (9, 7)),
                Action::Command(Command::SetSpeed {
                    speed: Speed::Fast,
                    at_tick: None
                })
            );
            assert_eq!(state.speed, Speed::Fast);
            assert_eq!(
                apply_key(&mut state, press(KeyCode::Char('q')), dims, (9, 7)),
                Action::Redraw
            );
            assert!(state.confirming_quit);
        }
    }

    #[test]
    fn z_keys_work_unanchored_and_are_ignored_while_anchored() {
        let dims = Dims { x: 20, y: 20, z: 3 };
        let mut state = normal_state((7, 9), 1);
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('d')), dims, (9, 7)),
            Action::Redraw
        );
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('>')), dims, (9, 7)),
            Action::Redraw
        );
        assert_eq!(state.z, 2);

        state.anchor = Some(state.cursor);
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('<')), dims, (9, 7)),
            Action::Ignore
        );
        assert_eq!(state.z, 2);
    }

    #[test]
    fn cursor_moves_clamps_and_pans_camera_only_after_crossing_the_window_edge() {
        let dims = Dims { x: 20, y: 20, z: 3 };
        let viewport = (5, 7);
        let mut state = normal_state((5, 5), 1);
        let _ = apply_key(&mut state, press(KeyCode::Char('d')), dims, viewport);

        let _ = apply_key(&mut state, press(KeyCode::Char('l')), dims, viewport);
        let _ = apply_key(&mut state, press(KeyCode::Right), dims, viewport);
        assert_eq!(state.cursor, (7, 5));
        assert_eq!(state.camera, (5, 5));

        let _ = apply_key(&mut state, press(KeyCode::Char('l')), dims, viewport);
        assert_eq!(state.cursor, (8, 5));
        assert_eq!(state.camera, (6, 5));

        let _ = apply_key(&mut state, press(KeyCode::Char('j')), dims, viewport);
        assert_eq!(state.cursor, (8, 6));
        assert_eq!(state.camera, (6, 5));
        let _ = apply_key(&mut state, press(KeyCode::Down), dims, viewport);
        assert_eq!(state.cursor, (8, 7));
        assert_eq!(state.camera, (6, 6));

        for _ in 0..30 {
            let _ = apply_key(&mut state, press(KeyCode::Char('l')), dims, viewport);
            let _ = apply_key(&mut state, press(KeyCode::Char('j')), dims, viewport);
        }
        assert_eq!(state.cursor, (19, 19));
        assert_eq!(state.camera, (17, 18));
    }

    #[test]
    fn a_refusal_stays_until_this_client_sends_a_world_command() {
        let dims = Dims { x: 20, y: 20, z: 3 };
        let refusal = protocol::Refusal::PlaceStockpile {
            rect: protocol::Rect {
                min: [2, 3, 1],
                max: [2, 3, 1],
            },
        };
        let mut state = normal_state((2, 3), 1);
        state.refusal = Some(refusal);

        for key in ['+', 'p'] {
            let _ = apply_key(&mut state, press(KeyCode::Char(key)), dims, (9, 7));
        }
        let _ = apply_key(&mut state, press(KeyCode::Enter), dims, (9, 7));
        assert_eq!(
            state.refusal,
            Some(refusal),
            "a speed change or an unfinished drag is not a world command"
        );

        assert!(matches!(
            apply_key(&mut state, press(KeyCode::Enter), dims, (9, 7)),
            Action::Command(Command::PlaceStockpile { .. })
        ));
        assert_eq!(state.refusal, None, "the next world command clears it");
    }

    #[test]
    fn second_enter_commits_each_single_command_mode_and_stays_in_mode() {
        let dims = Dims { x: 20, y: 20, z: 3 };
        // NOTE: a literal, deliberately. `apply_key` builds its rect with `rect_on_level`,
        // so expecting `rect_on_level(..)` here would compare the helper against itself and
        // survive any change to its normalization.
        let rect = Rect {
            min: [2, 3, 1],
            max: [3, 4, 1],
        };
        for (key, mode, expected) in [
            (
                'd',
                Mode::Dig,
                Command::Designate {
                    kind: DesignationKind::Dig,
                    rect,
                },
            ),
            (
                'c',
                Mode::Channel,
                Command::Designate {
                    kind: DesignationKind::Channel,
                    rect,
                },
            ),
            (
                'p',
                Mode::Stockpile,
                Command::PlaceStockpile { rects: vec![rect] },
            ),
        ] {
            let mut state = normal_state((2, 3), 1);
            let _ = apply_key(&mut state, press(KeyCode::Char(key)), dims, (9, 7));
            assert_eq!(
                apply_key(&mut state, press(KeyCode::Enter), dims, (9, 7)),
                Action::Redraw
            );
            assert_eq!(state.anchor, Some((2, 3)));
            let _ = apply_key(&mut state, press(KeyCode::Char('l')), dims, (9, 7));
            let _ = apply_key(&mut state, press(KeyCode::Char('j')), dims, (9, 7));

            assert_eq!(
                apply_key(&mut state, press(KeyCode::Enter), dims, (9, 7)),
                Action::Command(expected)
            );
            assert_eq!(state.mode, mode);
            assert_eq!(state.anchor, None);
        }
    }

    #[test]
    fn remove_mode_commits_cancel_then_remove_stockpile_for_the_same_rect() {
        let dims = Dims { x: 20, y: 20, z: 3 };
        let mut state = normal_state((2, 3), 1);
        let _ = apply_key(&mut state, press(KeyCode::Char('x')), dims, (9, 7));
        let _ = apply_key(&mut state, press(KeyCode::Enter), dims, (9, 7));
        let _ = apply_key(&mut state, press(KeyCode::Char('l')), dims, (9, 7));
        // NOTE: a literal, for the same reason as above — this is the oracle, not a
        // second call to the code under test.
        let rect = Rect {
            min: [2, 3, 1],
            max: [3, 3, 1],
        };

        assert_eq!(
            apply_key(&mut state, press(KeyCode::Enter), dims, (9, 7)),
            Action::Commands([
                Command::CancelDesignation { rect },
                Command::RemoveStockpile { rect },
            ])
        );
        assert_eq!(state.mode, Mode::Remove);
        assert_eq!(state.anchor, None);
    }

    #[test]
    fn out_of_world_cells_are_blank() {
        let dims = Dims { x: 3, y: 2, z: 1 };
        let mut snapshot = empty_snapshot(dims);
        snapshot.tiles[index(dims, 0, 0, 0)] = Tile::Solid(Material::Stone);
        let state = normal_state((0, 0), 0);

        let framebuffer = render(&mirror(&snapshot), &state, 5, 6);

        assert_eq!(framebuffer.cell(2, 1).glyph, '█');
        for (x, y) in [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1)] {
            assert_eq!(framebuffer.cell(x, y), BLANK);
        }
    }

    #[test]
    fn keys_move_and_clamp() {
        let dims = Dims { x: 3, y: 4, z: 2 };
        let mut state = normal_state((2, 3), 1);

        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('>')), dims, (80, 24),),
            Action::Redraw
        );
        assert_eq!(state.z, 1);
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Right), dims, (80, 24),),
            Action::Redraw
        );
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('l')), dims, (80, 24),),
            Action::Redraw
        );
        assert_eq!(state.camera.0, 2);
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Down), dims, (80, 24),),
            Action::Redraw
        );
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('j')), dims, (80, 24),),
            Action::Redraw
        );
        assert_eq!(state.camera.1, 3);

        state.camera = (0, 0);
        state.z = 0;
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('<')), dims, (80, 24),),
            Action::Redraw
        );
        assert_eq!(state.z, 0);
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Left), dims, (80, 24),),
            Action::Redraw
        );
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('h')), dims, (80, 24),),
            Action::Redraw
        );
        assert_eq!(state.camera.0, 0);
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Up), dims, (80, 24),),
            Action::Redraw
        );
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('k')), dims, (80, 24),),
            Action::Redraw
        );
        assert_eq!(state.camera.1, 0);

        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('>')), dims, (80, 24),),
            Action::Redraw
        );
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('l')), dims, (80, 24),),
            Action::Redraw
        );
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('j')), dims, (80, 24),),
            Action::Redraw
        );
        assert_eq!((state.camera, state.z), ((1, 1), 1));

        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('q')), dims, (80, 24),),
            Action::Redraw
        );
        assert!(state.confirming_quit);
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('y')), dims, (80, 24),),
            Action::Quit
        );

        state.confirming_quit = false;
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('q')), dims, (80, 24),),
            Action::Redraw
        );
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Esc), dims, (80, 24),),
            Action::Redraw
        );
        assert!(!state.confirming_quit);
        assert_eq!(
            apply_key(&mut state, press(KeyCode::Char('x')), dims, (80, 24),),
            Action::Redraw
        );
        assert_eq!(state.mode, Mode::Remove);
    }

    /// Fills level `floor` solid and leaves `floor + 1` empty, so `floor + 1`
    /// has `count` standable cells.
    fn make_standable(snapshot: &mut Snapshot, floor: u32, count: u32) {
        let dims = snapshot.dims;
        for n in 0..count {
            let (x, y) = (n % dims.x, n / dims.x);
            snapshot.tiles[index(dims, x, y, floor)] = Tile::Solid(Material::Stone);
            snapshot.tiles[index(dims, x, y, floor + 1)] = Tile::Empty;
        }
    }

    #[test]
    fn initial_view_opens_on_the_level_with_the_most_standable_ground() {
        let dims = Dims { x: 9, y: 7, z: 6 };
        let mut snapshot = empty_snapshot(dims);
        make_standable(&mut snapshot, 1, 3); // z 2 -> 3 standable
        make_standable(&mut snapshot, 3, 9); // z 4 -> 9 standable

        assert_eq!(
            initial(&mirror(&snapshot), None),
            ViewState {
                camera: (4, 3),
                z: 4,
                confirming_quit: false,
                mode: Mode::Normal,
                cursor: (4, 3),
                anchor: None,
                speed: Speed::Normal,
                refusal: None,
            }
        );
    }

    #[test]
    fn initial_view_does_not_move_when_the_first_entity_does() {
        // The defect this replaced: the whole opening view came from dwarf 0, so
        // it moved as he wandered and no scripted capture was reproducible.
        let dims = Dims { x: 9, y: 7, z: 6 };
        let mut snapshot = empty_snapshot(dims);
        make_standable(&mut snapshot, 3, 9);
        let before = initial(&mirror(&snapshot), None);

        snapshot.entities.push(Entity {
            id: 7,
            kind: EntityKind::Dwarf,
            pos: [8, 1, 5],
            state: JobState::Idle,
            light: None,
            identity: None,
            profession: None,
            job: None,
            carrying: None,
            hungry: None,
            miserable: None,
            idle: None,
        });
        assert_eq!(initial(&mirror(&snapshot), None), before);

        snapshot.entities[0].pos = [0, 6, 2];
        assert_eq!(initial(&mirror(&snapshot), None), before);
    }

    #[test]
    fn initial_view_breaks_a_standable_tie_towards_the_lowest_level() {
        let dims = Dims { x: 9, y: 7, z: 6 };
        let mut snapshot = empty_snapshot(dims);
        make_standable(&mut snapshot, 1, 4);
        make_standable(&mut snapshot, 3, 4);

        assert_eq!(initial(&mirror(&snapshot), None).z, 2);
    }

    #[test]
    fn initial_view_falls_back_to_the_middle_level_without_standable_ground() {
        let snapshot = empty_snapshot(Dims { x: 9, y: 7, z: 5 });
        assert_eq!(initial(&mirror(&snapshot), None).z, 2);
    }

    #[test]
    fn initial_view_honours_a_clamped_z_override() {
        let dims = Dims { x: 9, y: 7, z: 6 };
        let mut snapshot = empty_snapshot(dims);
        make_standable(&mut snapshot, 3, 9);

        assert_eq!(initial(&mirror(&snapshot), Some(1)).z, 1);
        // Operator input, so it is clamped rather than trusted.
        assert_eq!(initial(&mirror(&snapshot), Some(99)).z, 5);
        assert_eq!(initial(&mirror(&snapshot), Some(-4)).z, 0);
    }

    #[test]
    fn confirming_quit_replaces_the_status_line() {
        let snapshot = empty_snapshot(Dims { x: 1, y: 1, z: 1 });
        let state = ViewState {
            confirming_quit: true,
            ..normal_state((0, 0), 0)
        };

        let framebuffer = render(&mirror(&snapshot), &state, 11, 4);
        let status: String = (0..11).map(|x| framebuffer.cell(x, 2).glyph).collect();

        assert_eq!(status, "quit? (y/n)");
    }
}
