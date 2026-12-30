# Stockroom

Self-hosted workshop app for materials inventory and live machine management. One Rust binary serves the API, the WebSocket feed and the embedded React UI; data lives in SQLite.

**Status:** Phase 1 (FDM MVP). The `mock` adapter simulates a printer; the `moonraker` adapter (Klipper) reports temperatures and job progress. Multi-material (CFS/AMS) bay state from real printers is not mapped yet. The schema is polymorphic (`tech_type` + JSON `specs`) so resin and other technologies need no migration rewrite.

## Run

```sh
docker compose up --build        # http://localhost:8080  (data in the `stockroom-data` volume → /data)
```

No Docker? Build and run directly:

```sh
(cd frontend && pnpm install && pnpm build)
(cd backend && cargo run --release)
```

### Develop

```sh
(cd backend && cargo run)                 # API on :8080
(cd frontend && pnpm dev)                 # Vite on :5173, proxies /api and /ws
(cd backend && cargo test && cargo clippy --all-targets -- -D warnings)
```

### Configuration (env)

| Variable | Default | Meaning |
|---|---|---|
| `DATABASE_URL` | `sqlite://./data/stockroom.db` | SQLite file (created, migrated on start) |
| `STOCKROOM_BIND` | `0.0.0.0:8080` | listen address |
| `STOCKROOM_SEED_DEMO` | `true` (`false` in the image) | seed a demo mock machine into an empty DB |
| `STOCKROOM_REQUIRE_TOKEN` | `false` | require a bearer token on `/api/v1/*` (create tokens in Settings → Developer) |

## Controlling a print

`POST /api/v1/machines/{id}/commands` with `{"action": "pause" | "resume" | "cancel"}`, or the buttons on the machine cockpit's active-job card (cancel asks for confirmation). `202` means the command was handed to the printer, not that it took effect; `409` means it does not fit the job's current state (e.g. resume while running) or another command was sent less than 10 s ago. A cancelled print that already used filament is stored as `failed` (its filament is still booked); one that used none is `cancelled`.

## How consumption tracking works

Assign a spool to each slot in the machine cockpit (a spool sits in one slot at a time; assigning it elsewhere moves it). While a print runs, Stockroom books the filament the printer reports (`print_stats.filament_used`) to the spool in the slot that is **positively feeding**, and records each deduction in `stock_adjustments` and on the job. The rules follow the [`filaman-creality-cfs`](../filaman-creality-cfs) driver, which was verified on a K1, K2 and SparkX i7:

- nothing is booked to a guessed spool: with no active slot, or no spool assigned to it, the length is recorded as *not booked* on the job;
- during a tool change (every tray reads "not active", ~14 mm extruded) the length is held and charged to the incoming tray;
- the printer pulls filament back before swapping trays (the counter drops ~36-85 mm): the last 120 mm of the feeding tray are held back and the pull-back is credited off them. The reserve learns 1.5x the longest pull-back seen (cap 400 mm);
- a print with no active tray and an external spool is charged to the external spool;
- if Stockroom starts while a print is already running, the filament extruded before that is **not** booked (the slot then is unknown); prints Stockroom saw start are booked in full, including the prime line.

Printers without a CFS (e.g. K1) get a single "Toolhead" slot to assign a spool to. A spool's colour is never used for matching, only its material class: the printer's palette is fixed and rarely equals a real spool's colour. A warning is shown when the printer reports a different material than the assigned spool.

## Layout

- `backend/` — axum + sqlx + utoipa. `src/adapters/` holds the `PrinterAdapter` trait, `MockAdapter` and the `MoonrakerAdapter` stub; `/ws/cockpit` streams normalized `CockpitEvent`s (`?machine_id=` filters). OpenAPI at `/api/openapi.json`, UI at `/api/docs`.
- `frontend/` — Vite + React + TS + Tailwind. Cockpit (fleet + `/machines/:id`), Inventory, Profiles, Settings (Developer tab = API tokens + API docs).

## Known limitations

- With `STOCKROOM_REQUIRE_TOKEN=true` the bundled UI and `/ws/cockpit` are not authenticated by a browser-friendly flow yet (the API client reads a token from `localStorage["stockroom.token"]`); keep it off on a trusted LAN or put a reverse proxy with auth in front.
- Consumption tracking has only been exercised with the mock printer and a fake Moonraker server, not yet on a real K1/K2/SparkX i7 print. Compare a print's booked grams with the spool's weight before relying on it.
- The learned pull-back reserve is kept in memory (it restarts from 120 mm after a restart), and booking a print from the external spool is untested on hardware.
- Pause/resume/cancel have only been run against the mock and a fake Moonraker, not a real printer. The SparkX i7 is documented to never answer pause/resume and to take about a minute: the API therefore returns `202` once the command is queued and the UI waits for the job state to change. Commands to one machine are spaced at least 10 s apart.
- Frontend API types in `src/lib/types.ts` are hand-written, not generated from OpenAPI.
- The Dockerfile has not been built in the authoring environment (Docker unavailable there).

## Registry import (openmakerdb)

Settings → Registry downloads `all.json` (FDM and resin; bundle versions 1 and 2) from `STOCKROOM_REGISTRY_URL` (default
`https://eduardoribeiro.github.io/openmakerdb/v1`), verifies it against the SHA-256 in that registry's `index.json`, and imports it.
Without internet access, upload an `all.json` instead.

- Materials and capability-match profiles are added (or updated in place on re-import) with their `registry_id` and `provenance`.
  Variants are kept under `specs.variants`. Local records are never changed.
- Registry machines are **not** created as machines. Link your own machine to a model (Settings → Machines, or at creation):
  that copies the model's capabilities and attaches the model's machine-specific profiles. Unlinking removes them again.
  The registry has no entry for your printer? Leave it unlinked and add local profiles.
- Only FDM records are imported for now; the import report lists everything skipped and why.
- Editing an imported material or profile is overwritten by the next import. Copy it first if you want to keep changes.

## Slicer profiles (OrcaSlicer via SimplyPrint) — temporary

> **Stopgap.** Catalogue data belongs in [openmakerdb](https://github.com/eduardoribeiro/openmakerdb), which feeds Stockroom. This importer will be removed once openmakerdb carries machine profiles.

Settings → Registry → "Slicer profiles" imports a printer's filament profiles from
[SimplyPrint/slicer-profiles-db](https://github.com/SimplyPrint/slicer-profiles-db) (OrcaSlicer's profiles).
Pick a machine, a vendor (e.g. `Creality`) and the printer name as OrcaSlicer spells it (`K2 Plus`, `K1C`), choose the
profiles, and import. Each file (`CR-PLA @K2 Plus`) becomes a profile on that machine with nozzle / first-layer / bed
temperature, part fan, max volumetric speed, flow ratio and pressure advance; its filament becomes a material with
`provenance`. Re-importing updates them in place. Bed temperature is Orca's high-temperature plate value, falling back
to the textured, engineering and cool plates.

- **Licence:** OrcaSlicer's profiles are AGPL-3.0 and the SimplyPrint repository states no licence of its own, so this
  is an optional import into *your* Stockroom, never part of the CC0 openmakerdb registry. Records carry that note.
- Only profiles whose printer name matches exactly are offered; at most 200 are imported at a time.
- Uses the GitHub API without a token (60 requests/hour; one per search or import). `STOCKROOM_SLICER_PROFILES_API`
  overrides the API base for mirrors and tests.
- Only OrcaSlicer is read for now.
