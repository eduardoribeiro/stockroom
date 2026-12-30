//! Filament consumption tracking.
//!
//! [`Tracker`] is a pure state machine fed with normalized observations (job state, the printer's
//! cumulative `filament_used` counter, the feeding slot). It returns [`Action`]s; [`spawn`] applies
//! them to the database. The attribution rules are those of the `filaman-creality-cfs` driver,
//! which was verified on a K1, K2 and SparkX i7:
//!
//! * a slot is only charged when it is positively the feeding one; the last spool is never guessed;
//! * between two trays every tray reads "not active" for ~20 s while ~14 mm are extruded: that
//!   length is held and charged to the incoming tray;
//! * the printer pulls filament back into the CFS before swapping trays (counter drops ~36-85 mm):
//!   the last `reserve` mm of the feeding tray are held back and the pull-back is credited off them;
//!   the reserve grows to 1.5x the longest pull-back seen (floor 120 mm, cap 400 mm);
//! * a print without any active tray but with an external spool is charged to the external spool.
use std::collections::HashMap;

use serde_json::{json, Value};
use tokio::sync::broadcast::error::RecvError;

use crate::{
    adapters::{BayState, CockpitEvent, JobProgress, MachineState, EXTERNAL_UNIT},
    state::{new_id, now, AppState},
};

pub type SlotKey = (i64, i64);

pub const MIN_BOOK_MM: f64 = 5.0;
pub const RESERVE_FLOOR_MM: f64 = 120.0;
pub const RESERVE_MAX_MM: f64 = 400.0;
const RESERVE_MARGIN: f64 = 1.5;
/// Extruded before tracking began (e.g. Stockroom restarted mid-print) beyond this is reported as unbooked.
const LATE_START_MM: f64 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobState { Running, Paused, Completed, Cancelled, Failed }

impl JobState {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s { "running" => Self::Running, "paused" => Self::Paused, "completed" => Self::Completed, "cancelled" => Self::Cancelled, "failed" => Self::Failed, _ => return None })
    }
    fn active(self) -> bool { matches!(self, Self::Running | Self::Paused) }
    pub fn as_str(self) -> &'static str {
        match self { Self::Running => "running", Self::Paused => "paused", Self::Completed => "completed", Self::Cancelled => "cancelled", Self::Failed => "failed" }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Obs {
    pub state: JobState,
    pub used_mm: f64,
    /// The slot that is positively feeding right now.
    pub active: Option<SlotKey>,
    /// A CFS-like multi-slot system is present (so "no active slot" is a tool change, not a bare toolhead).
    pub has_cfs: bool,
    /// The printer reports an external spool.
    pub external_present: bool,
    /// Only read when a job opens: the printer was seen not printing right before, so whatever it has
    /// already extruded (e.g. the start-of-print prime line) belongs to this print. When false we joined
    /// a print in progress (Stockroom restarted) and the earlier length is unknown, so it is not booked.
    pub fresh: bool,
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Opened { already_mm: f64 },
    Book { slot: SlotKey, mm: f64 },
    /// Extruded filament that cannot be attributed to a spool.
    Unbooked { mm: f64, reason: &'static str },
    Warn(String),
    Closed { state: JobState },
}

#[derive(Debug, Default)]
struct Job {
    last_mm: f64,
    pending: HashMap<SlotKey, f64>,
    gap_mm: f64,
    current: Option<SlotKey>,
    last_slot: Option<SlotKey>,
    saw_tray: bool,
}

#[derive(Debug)]
pub struct Tracker {
    floor: f64,
    reserve: f64,
    job: Option<Job>,
}

impl Default for Tracker { fn default() -> Self { Self::new(RESERVE_FLOOR_MM) } }

impl Tracker {
    pub fn new(floor_mm: f64) -> Self { Self { floor: floor_mm, reserve: floor_mm, job: None } }
    pub fn reserve_mm(&self) -> f64 { self.reserve }
    pub fn is_open(&self) -> bool { self.job.is_some() }

    pub fn observe(&mut self, o: Obs) -> Vec<Action> {
        let mut out = vec![];
        match (self.job.is_some(), o.state.active()) {
            (false, false) => {}
            (false, true) => {
                let job = Job { last_mm: if o.fresh { 0.0 } else { o.used_mm }, ..Default::default() };
                out.push(Action::Opened { already_mm: o.used_mm });
                if !o.fresh && o.used_mm > LATE_START_MM {
                    out.push(Action::Unbooked { mm: o.used_mm, reason: "extruded before tracking started" });
                }
                self.job = Some(job);
                // the opening observation is processed like any other: its length is booked to the active slot
                if o.fresh { self.advance(&o, &mut out); }
                else if let (Some(job), Some(a)) = (self.job.as_mut(), o.active) { job.current = Some(a); job.saw_tray = a.0 < EXTERNAL_UNIT; }
            }
            (true, true) => self.advance(&o, &mut out),
            (true, false) => {
                self.advance(&o, &mut out);
                self.close(&o, &mut out);
            }
        }
        out
    }

    /// The printer went away without a final state (Klipper restart, power loss): close what was seen.
    pub fn abort(&mut self, state: JobState) -> Vec<Action> {
        let mut out = vec![];
        if self.job.is_some() {
            let o = Obs { state, used_mm: self.job.as_ref().map_or(0.0, |j| j.last_mm), active: None, has_cfs: false, external_present: false, fresh: false };
            self.close(&o, &mut out);
        }
        out
    }

    fn keep(&self, o: &Obs) -> f64 { if o.has_cfs { self.reserve } else { 0.0 } }

    fn advance(&mut self, o: &Obs, out: &mut Vec<Action>) {
        let keep = self.keep(o);
        let (floor, mut reserve) = (self.floor, self.reserve);
        let Some(job) = self.job.as_mut() else { return };

        // 1. slot changes: the outgoing slot is finished, whatever it still held is its own
        if job.current != o.active {
            if let Some(prev) = job.current.take() {
                flush(job, prev, 0.0, out);
                job.last_slot = Some(prev);
            }
        }

        // 2. length since the last observation
        let delta = o.used_mm - job.last_mm;
        job.last_mm = o.used_mm;
        if delta < -0.5 {
            let pull = -delta;
            if pull > RESERVE_MAX_MM {
                out.push(Action::Warn(format!("filament counter dropped by {pull:.0} mm; treated as a counter reset")));
            } else {
                reserve = reserve.max((pull * RESERVE_MARGIN).min(RESERVE_MAX_MM)).max(floor);
                match o.active.or(job.last_slot) {
                    Some(slot) => {
                        let p = job.pending.entry(slot).or_insert(0.0);
                        let take = pull.min(*p);
                        *p -= take;
                        if pull - take > 0.5 {
                            out.push(Action::Warn(format!("pull-back of {pull:.0} mm exceeded the {take:.0} mm held back; {:.0} mm were already booked", pull - take)));
                        }
                    }
                    None => out.push(Action::Warn(format!("pull-back of {pull:.0} mm with no known slot"))),
                }
            }
        } else if delta > 0.0 {
            match o.active {
                Some(slot) => {
                    let gap = std::mem::take(&mut job.gap_mm);
                    *job.pending.entry(slot).or_insert(0.0) += gap + delta;
                    job.saw_tray |= slot.0 < EXTERNAL_UNIT;
                    job.current = Some(slot);
                    flush(job, slot, keep, out);
                }
                None if o.has_cfs => job.gap_mm += delta, // tool change: charged to the incoming tray
                None => out.push(Action::Unbooked { mm: delta, reason: "no active slot" }),
            }
        } else if let Some(slot) = o.active {
            job.current = Some(slot);
            job.saw_tray |= slot.0 < EXTERNAL_UNIT;
        }
        self.reserve = reserve;
    }

    fn close(&mut self, o: &Obs, out: &mut Vec<Action>) {
        let Some(mut job) = self.job.take() else { return };
        if job.gap_mm > 0.0 {
            // External-spool print: every tray read None for the whole print.
            if !job.saw_tray && o.external_present {
                *job.pending.entry((EXTERNAL_UNIT, 0)).or_insert(0.0) += job.gap_mm;
            } else {
                out.push(Action::Unbooked { mm: job.gap_mm, reason: "tool-change gap never resolved" });
            }
            job.gap_mm = 0.0;
        }
        let mut slots: Vec<_> = job.pending.keys().copied().collect();
        slots.sort();
        for s in slots { flush(&mut job, s, 0.0, out); }
        out.push(Action::Closed { state: o.state });
    }
}

/// Book everything pending on `slot` except the last `keep` mm (and ignore dust below [`MIN_BOOK_MM`] while running).
fn flush(job: &mut Job, slot: SlotKey, keep: f64, out: &mut Vec<Action>) {
    let p = job.pending.entry(slot).or_insert(0.0);
    let amt = *p - keep;
    let min = if keep == 0.0 { 0.01 } else { MIN_BOOK_MM };
    if amt >= min {
        *p -= amt;
        out.push(Action::Book { slot, mm: amt });
    }
}

pub fn mm_to_grams(mm: f64, diameter_mm: f64, density_g_cm3: f64) -> f64 {
    std::f64::consts::PI * (diameter_mm / 2.0).powi(2) * mm / 1000.0 * density_g_cm3
}

// =============== service: applies actions to the database ===============

#[derive(Default)]
struct MachineCtx {
    tracker: Tracker,
    job_id: Option<String>,
    has_cfs: bool,
    external_present: bool,
    last_written: f64,
    /// State last written to the jobs table (progress alone does not change while paused).
    db_state: Option<JobState>,
    /// The printer was seen idle/heating (not printing) since this service started.
    saw_not_printing: bool,
}

/// Subscribes to the adapter event stream and books consumption into `stock_items`.
pub fn spawn(state: AppState) -> tokio::task::JoinHandle<()> {
    let mut rx = state.adapters.sink.subscribe();
    tokio::spawn(async move {
        let mut machines: HashMap<String, MachineCtx> = HashMap::new();
        loop {
            let ev = match rx.recv().await {
                Ok(ev) => ev,
                // Counters are cumulative, so missed events only delay bookings.
                Err(RecvError::Lagged(n)) => { tracing::warn!("consumption tracker lagged by {n} events"); continue }
                Err(RecvError::Closed) => return,
            };
            let ctx = machines.entry(ev.machine_id().to_owned()).or_default();
            if let Err(e) = handle(&state, ctx, &ev).await { tracing::error!(machine = ev.machine_id(), "consumption: {e}"); }
        }
    })
}

async fn handle(st: &AppState, ctx: &mut MachineCtx, ev: &CockpitEvent) -> Result<(), sqlx::Error> {
    match ev {
        CockpitEvent::BayState(BayState { units, .. }) => {
            ctx.has_cfs = units.iter().any(|u| u.unit_index < EXTERNAL_UNIT - 1);
            ctx.external_present = units.iter().any(|u| u.unit_index == EXTERNAL_UNIT);
        }
        CockpitEvent::Telemetry(t) if !ctx.tracker.is_open() && !matches!(t.state, MachineState::Printing | MachineState::Paused) => {
            ctx.saw_not_printing = true;
        }
        CockpitEvent::Telemetry(t) if matches!(t.state, MachineState::Idle | MachineState::Offline) && ctx.tracker.is_open() => {
            // The printer is idle but never sent a final job state (Klipper restart): close what we saw.
            let actions = ctx.tracker.abort(JobState::Failed);
            ctx.saw_not_printing = true;
            apply(st, &t.machine_id, ctx, actions).await?;
        }
        CockpitEvent::JobProgress(j) => job_event(st, ctx, j).await?,
        _ => {}
    }
    Ok(())
}

async fn job_event(st: &AppState, ctx: &mut MachineCtx, j: &JobProgress) -> Result<(), sqlx::Error> {
    let Some(state) = JobState::parse(&j.state) else { return Ok(()) };
    let Some(used_mm) = j.filament_used_mm else { return Ok(()) };
    let obs = Obs { state, used_mm, active: j.active_slot, has_cfs: ctx.has_cfs, external_present: ctx.external_present, fresh: ctx.saw_not_printing };
    let actions = ctx.tracker.observe(obs);
    let was_open = ctx.job_id.is_some();
    apply_with(st, &j.machine_id, ctx, actions, Some(j)).await?;
    // keep the stored progress/state fresh without writing on every update
    let changed = (j.progress - ctx.last_written).abs() >= 0.01 || ctx.db_state != Some(state);
    if let (Some(id), true) = (ctx.job_id.clone(), was_open && state.active() && changed) {
        sqlx::query("UPDATE jobs SET progress = ?, state = ? WHERE id = ? AND ended_at IS NULL").bind(j.progress).bind(state.as_str()).bind(id).execute(&st.db).await?;
        ctx.last_written = j.progress;
        ctx.db_state = Some(state);
    }
    Ok(())
}

async fn apply(st: &AppState, machine_id: &str, ctx: &mut MachineCtx, actions: Vec<Action>) -> Result<(), sqlx::Error> {
    apply_with(st, machine_id, ctx, actions, None).await
}

async fn apply_with(st: &AppState, machine_id: &str, ctx: &mut MachineCtx, actions: Vec<Action>, j: Option<&JobProgress>) -> Result<(), sqlx::Error> {
    for a in actions {
        match a {
            Action::Opened { already_mm } => {
                let name = j.map_or("unknown", |j| j.name.as_str());
                ctx.job_id = Some(open_job(st, machine_id, name).await?);
                ctx.last_written = 0.0;
                ctx.db_state = Some(JobState::Running);
                tracing::info!(machine = machine_id, job = name, already_mm, "print started; tracking consumption");
            }
            Action::Book { slot, mm } => { if let Some(id) = ctx.job_id.clone() { book(st, machine_id, &id, slot, mm).await?; } }
            Action::Unbooked { mm, reason } => {
                tracing::warn!(machine = machine_id, mm, reason, "filament not booked");
                if let Some(id) = &ctx.job_id { sqlx::query("UPDATE jobs SET unbooked_mm = unbooked_mm + ? WHERE id = ?").bind(mm).bind(id).execute(&st.db).await?; }
            }
            Action::Warn(m) => tracing::warn!(machine = machine_id, "{m}"),
            Action::Closed { state } => {
                if let Some(id) = ctx.job_id.take() {
                    // a print that used no filament and did not finish is a cancelled job, not a failed one
                    let used: f64 = sqlx::query_scalar("SELECT CAST(COALESCE(SUM(-delta_qty), 0) AS REAL) FROM stock_adjustments WHERE job_id = ?").bind(&id).fetch_one(&st.db).await?;
                    let db_state = match state { JobState::Failed | JobState::Cancelled if used <= 0.0 => "cancelled", JobState::Failed => "failed", s => s.as_str() };
                    let progress = if state == JobState::Completed { 1.0 } else { j.map_or(ctx.last_written, |j| j.progress) };
                    sqlx::query("UPDATE jobs SET state = ?, progress = ?, ended_at = ? WHERE id = ?").bind(db_state).bind(progress).bind(now()).bind(&id).execute(&st.db).await?;
                    tracing::info!(machine = machine_id, job_id = %id, db_state, used_g = used, "print ended");
                }
            }
        }
    }
    Ok(())
}

/// Resume a running job with the same file name (Stockroom restarted mid-print), else create one that
/// inherits the planned materials of the previous print of the same file.
async fn open_job(st: &AppState, machine_id: &str, name: &str) -> Result<String, sqlx::Error> {
    if let Some(id) = sqlx::query_scalar::<_, String>("SELECT id FROM jobs WHERE machine_id = ? AND name = ? AND state IN ('running','paused') ORDER BY created_at DESC LIMIT 1")
        .bind(machine_id).bind(name).fetch_optional(&st.db).await? { return Ok(id); }
    let planned: Option<String> = sqlx::query_scalar("SELECT planned_materials FROM jobs WHERE machine_id = ? AND name = ? ORDER BY created_at DESC LIMIT 1")
        .bind(machine_id).bind(name).fetch_optional(&st.db).await?;
    let tech: String = sqlx::query_scalar("SELECT tech_type FROM machines WHERE id = ?").bind(machine_id).fetch_one(&st.db).await?;
    let (id, t) = (new_id(), now());
    sqlx::query("INSERT INTO jobs (id, machine_id, tech_type, name, state, planned_materials, started_at, created_at) VALUES (?,?,?,?,'running',?,?,?)")
        .bind(&id).bind(machine_id).bind(tech).bind(name).bind(planned.unwrap_or_else(|| "[]".into())).bind(&t).bind(&t).execute(&st.db).await?;
    Ok(id)
}

/// Deduct `mm` of filament from the spool assigned to `slot` and record it on the job.
async fn book(st: &AppState, machine_id: &str, job_id: &str, slot: SlotKey, mm: f64) -> Result<(), sqlx::Error> {
    type Row = (String, f64, String, String);
    let row: Option<Row> = sqlx::query_as(
        "SELECT s.id, s.remaining_qty, s.unit, m.specs FROM material_bays b
         JOIN stock_items s ON s.id = b.stock_item_id JOIN materials m ON m.id = s.material_id
         WHERE b.machine_id = ? AND b.unit_index = ? AND b.slot_index = ?").bind(machine_id).bind(slot.0).bind(slot.1).fetch_optional(&st.db).await?;
    let Some((stock_id, remaining, unit, specs)) = row.filter(|r| r.2 == "g") else {
        tracing::warn!(machine = machine_id, ?slot, mm, "no gram-based spool assigned to this slot; filament not booked");
        sqlx::query("UPDATE jobs SET unbooked_mm = unbooked_mm + ? WHERE id = ?").bind(mm).bind(job_id).execute(&st.db).await?;
        return Ok(());
    };
    let _ = unit;
    let specs: Value = serde_json::from_str(&specs).unwrap_or_default();
    let d = specs.get("diameter_mm").and_then(Value::as_f64).unwrap_or(1.75);
    let rho = specs.get("density_g_cm3").and_then(Value::as_f64).unwrap_or(1.24);
    let wanted = mm_to_grams(mm, d, rho);
    let grams = wanted.min(remaining); // cannot go below zero; the shortfall means the record was too high
    let t = now();
    let mut tx = st.db.begin().await?;
    sqlx::query("UPDATE stock_items SET remaining_qty = remaining_qty - ?, status = CASE WHEN remaining_qty - ? <= 0 THEN 'empty' WHEN status = 'new' THEN 'open' ELSE status END, updated_at = ? WHERE id = ?")
        .bind(grams).bind(grams).bind(&t).bind(&stock_id).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO stock_adjustments (id, stock_item_id, job_id, delta_qty, reason, detail, created_at) VALUES (?,?,?,?, 'consumption', ?, ?)")
        .bind(new_id()).bind(&stock_id).bind(job_id).bind(-grams)
        .bind(json!({"slot": [slot.0, slot.1], "mm": mm, "shortfall_g": wanted - grams}).to_string()).bind(&t).execute(&mut *tx).await?;
    let consumed: String = sqlx::query_scalar("SELECT consumed FROM jobs WHERE id = ?").bind(job_id).fetch_one(&mut *tx).await?;
    let mut list: Vec<Value> = serde_json::from_str(&consumed).unwrap_or_default();
    match list.iter_mut().find(|e| e["stock_item_id"] == json!(stock_id) && e["slot"] == json!([slot.0, slot.1])) {
        Some(e) => { e["grams"] = json!(e["grams"].as_f64().unwrap_or(0.0) + grams); e["mm"] = json!(e["mm"].as_f64().unwrap_or(0.0) + mm); }
        None => list.push(json!({"stock_item_id": stock_id, "slot": [slot.0, slot.1], "grams": grams, "mm": mm})),
    }
    sqlx::query("UPDATE jobs SET consumed = ? WHERE id = ?").bind(Value::Array(list).to_string()).bind(job_id).execute(&mut *tx).await?;
    tx.commit().await?;
    if wanted - grams > 0.5 { tracing::warn!(machine = machine_id, ?slot, "spool record ran out before the print did ({:.1} g short)", wanted - grams); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const T1A: SlotKey = (0, 0);
    const T1B: SlotKey = (0, 1);

    fn obs(state: JobState, used: f64, active: Option<SlotKey>, cfs: bool) -> Obs {
        Obs { state, used_mm: used, active, has_cfs: cfs, external_present: false, fresh: false }
    }
    fn booked(actions: &[Action]) -> HashMap<SlotKey, f64> {
        let mut m = HashMap::new();
        for a in actions { if let Action::Book { slot, mm } = a { *m.entry(*slot).or_insert(0.0) += mm; } }
        m
    }
    fn run(t: &mut Tracker, seq: &[Obs]) -> Vec<Action> { seq.iter().flat_map(|o| t.observe(*o)).collect() }

    #[test]
    fn toolhead_printer_books_everything_it_extrudes() {
        let th = Some((254, 0));
        let mut t = Tracker::default();
        let a = run(&mut t, &[obs(JobState::Running, 0.0, th, false), obs(JobState::Running, 100.0, th, false), obs(JobState::Running, 250.0, th, false), obs(JobState::Completed, 300.0, th, false)]);
        assert!(matches!(a[0], Action::Opened { already_mm } if already_mm == 0.0));
        assert_eq!(booked(&a)[&(254, 0)], 300.0);
        assert!(matches!(a.last(), Some(Action::Closed { state: JobState::Completed })));
        assert!(!t.is_open());
    }

    #[test]
    fn cfs_holds_back_the_reserve_until_the_tray_is_done() {
        let mut t = Tracker::default();
        let a = run(&mut t, &[obs(JobState::Running, 0.0, Some(T1A), true), obs(JobState::Running, 100.0, Some(T1A), true)]);
        assert!(booked(&a).is_empty(), "everything is within the 120 mm reserve");
        let a = t.observe(obs(JobState::Running, 400.0, Some(T1A), true));
        assert_eq!(booked(&a)[&T1A], 280.0, "400 extruded - 120 held back");
    }

    #[test]
    fn tool_change_gap_goes_to_the_incoming_tray_and_pullback_is_credited() {
        let mut t = Tracker::default();
        let mut all = run(&mut t, &[
            obs(JobState::Running, 0.0, Some(T1A), true),
            obs(JobState::Running, 1000.0, Some(T1A), true),
            obs(JobState::Running, 964.0, Some(T1A), true),   // pull-back of 36 mm, tray still active
            obs(JobState::Running, 971.0, None, true),         // gap: 7 + 7 mm load of the next tray
            obs(JobState::Running, 978.0, None, true),
            obs(JobState::Running, 1100.0, Some(T1B), true),   // next tray feeds
            obs(JobState::Completed, 1200.0, Some(T1B), true),
        ]);
        all.extend(t.abort(JobState::Failed)); // no-op: already closed
        let b = booked(&all);
        assert_eq!(b[&T1A], 964.0, "1000 extruded - 36 pulled back");
        // the counter is already net of the pull-back, so exactly what it shows is booked
        let total: f64 = b.values().sum();
        assert!((total - 1200.0).abs() < 1e-6, "got {total}");
        assert_eq!(b[&T1B], 236.0, "14 mm gap + 222 mm own extrusion");
    }

    #[test]
    fn pullback_longer_than_the_reserve_is_learned_and_warned() {
        let mut t = Tracker::default();
        run(&mut t, &[obs(JobState::Running, 0.0, Some(T1A), true), obs(JobState::Running, 50.0, Some(T1A), true)]);
        let a = t.observe(obs(JobState::Running, 0.0, Some(T1A), true)); // pulled back 50 mm: within the reserve
        assert!(!a.iter().any(|x| matches!(x, Action::Warn(_))));
        assert_eq!(t.reserve_mm(), 120.0, "75 < floor");
        let mut t = Tracker::default();
        run(&mut t, &[obs(JobState::Running, 0.0, Some(T1A), true), obs(JobState::Running, 300.0, Some(T1A), true)]);
        let a = t.observe(obs(JobState::Running, 180.0, Some(T1A), true)); // 120 pulled back; 180 of 300 booked already
        assert!(!a.iter().any(|x| matches!(x, Action::Warn(_))));
        let mut t = Tracker::default();
        run(&mut t, &[obs(JobState::Running, 0.0, Some(T1A), true), obs(JobState::Running, 200.0, Some(T1A), true)]);
        let a = t.observe(obs(JobState::Running, 40.0, Some(T1A), true)); // 160 pulled back but only the 120 mm reserve is held
        assert!(a.iter().any(|x| matches!(x, Action::Warn(m) if m.contains("already booked"))));
        assert_eq!(t.reserve_mm(), 240.0, "learned: 1.5 x 160");
        let mut t = Tracker::default();
        run(&mut t, &[obs(JobState::Running, 0.0, Some(T1A), true), obs(JobState::Running, 100.0, Some(T1A), true)]);
        t.observe(obs(JobState::Running, 100.0 - 85.0, Some(T1A), true)); // a longer pull-back, as on a SparkX i7
        assert_eq!(t.reserve_mm(), 127.5, "1.5 x 85");
    }

    #[test]
    fn external_spool_print_books_the_gap_to_it() {
        let mut t = Tracker::default();
        let ext = Obs { external_present: true, ..obs(JobState::Running, 0.0, None, true) };
        let a = run(&mut t, &[ext, Obs { used_mm: 200.0, ..ext }, Obs { state: JobState::Completed, used_mm: 500.0, ..ext }]);
        assert_eq!(booked(&a)[&(EXTERNAL_UNIT, 0)], 500.0);
        // ...but not when a tray was seen: that gap is an unresolved tool change
        let mut t = Tracker::default();
        let a = run(&mut t, &[obs(JobState::Running, 0.0, Some(T1A), true), obs(JobState::Running, 300.0, Some(T1A), true), obs(JobState::Running, 320.0, None, true), Obs { state: JobState::Completed, ..ext }]);
        assert!(a.iter().any(|x| matches!(x, Action::Unbooked { mm, .. } if (*mm - 20.0).abs() < 1e-9)));
        assert!(!booked(&a).contains_key(&(EXTERNAL_UNIT, 0)));
    }

    #[test]
    fn late_start_never_books_the_unknown_past() {
        let mut t = Tracker::default();
        let a = t.observe(obs(JobState::Running, 5000.0, Some(T1A), true));
        assert!(matches!(a[0], Action::Opened { already_mm } if already_mm == 5000.0));
        assert!(a.iter().any(|x| matches!(x, Action::Unbooked { mm, .. } if *mm == 5000.0)));
        let a1 = t.observe(obs(JobState::Running, 5300.0, Some(T1A), true));
        assert_eq!(booked(&a1)[&T1A], 180.0, "300 new mm minus the 120 mm reserve");
        let a2 = t.observe(obs(JobState::Completed, 5300.0, Some(T1A), true));
        assert_eq!(booked(&a1)[&T1A] + booked(&a2)[&T1A], 300.0, "only the 300 mm seen are booked, never the 5000 before");
    }

    #[test]
    fn fresh_start_books_the_prime_line_to_the_first_tray() {
        let mut t = Tracker::default();
        // first observation of a print the printer had not started before: 160 mm prime line already out
        let first = Obs { fresh: true, ..obs(JobState::Running, 160.0, Some(T1A), true) };
        let a = t.observe(first);
        assert!(!a.iter().any(|x| matches!(x, Action::Unbooked { .. })));
        let a2 = t.observe(obs(JobState::Completed, 160.0, Some(T1A), true));
        assert_eq!(booked(&a)[&T1A].max(0.0) + booked(&a2)[&T1A], 160.0);
        // ...whereas joining a print in progress never books the unknown past
        let mut t = Tracker::default();
        assert!(t.observe(obs(JobState::Running, 160.0, Some(T1A), true)).iter().any(|x| matches!(x, Action::Unbooked { .. })));
    }

    #[test]
    fn no_active_slot_without_cfs_is_never_guessed() {
        let mut t = Tracker::default();
        let a = run(&mut t, &[obs(JobState::Running, 0.0, None, false), obs(JobState::Running, 50.0, None, false)]);
        assert!(booked(&a).is_empty());
        assert!(a.iter().any(|x| matches!(x, Action::Unbooked { mm, .. } if *mm == 50.0)));
    }

    #[test]
    fn counter_reset_is_resynced_not_credited() {
        let mut t = Tracker::default();
        run(&mut t, &[obs(JobState::Running, 0.0, Some(T1A), true), obs(JobState::Running, 3000.0, Some(T1A), true)]);
        let a = t.observe(obs(JobState::Running, 10.0, Some(T1A), true));
        assert!(a.iter().any(|x| matches!(x, Action::Warn(m) if m.contains("counter reset"))));
    }

    #[test]
    fn cancelled_and_abort_flush_and_close() {
        let mut t = Tracker::default();
        run(&mut t, &[obs(JobState::Running, 0.0, Some(T1A), true), obs(JobState::Running, 90.0, Some(T1A), true)]);
        let a = t.observe(obs(JobState::Cancelled, 90.0, Some(T1A), true));
        assert_eq!(booked(&a)[&T1A], 90.0);
        assert!(matches!(a.last(), Some(Action::Closed { state: JobState::Cancelled })));
        let mut t = Tracker::default();
        run(&mut t, &[obs(JobState::Running, 0.0, Some(T1A), true), obs(JobState::Running, 60.0, Some(T1A), true)]);
        let a = t.abort(JobState::Failed);
        assert_eq!(booked(&a)[&T1A], 60.0);
        assert!(t.abort(JobState::Failed).is_empty());
    }

    #[test]
    fn grams_conversion_matches_the_reference_driver() {
        // 1000 mm of 1.75 mm PLA (1.24 g/cm3) = 2.98 g
        assert!((mm_to_grams(1000.0, 1.75, 1.24) - 2.983).abs() < 0.001);
    }
}
