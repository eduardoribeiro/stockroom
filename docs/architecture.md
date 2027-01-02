# Stockroom: architecture

## Overview

```
 printers ──(Moonraker WS)──> adapters ──> broadcast channel ──> /ws/cockpit ──> React UI
                                 │                                    ▲
                                 └── consumption booking ──> SQLite <──┴── REST /api/v1 ──> UI, scale, scripts
 OpenMakerDB (GitHub Pages) ──(index.json + all.json, SHA-256)──> registry import ──> SQLite
```

One process: `axum` on `tokio`, `sqlx` with SQLite (migrations run at start), `serde`, `utoipa` for the OpenAPI document, `rust-embed` to
serve the built frontend. Frontend: Vite, React, TypeScript, Tailwind, TanStack Query.

## Backend (`backend/src`)

| Module | Role |
|---|---|
| `adapters/` | `PrinterAdapter` trait, `MockAdapter` (demo machine), `MoonrakerAdapter` (Klipper over WebSocket JSON-RPC), normalised `CockpitEvent`s |
| `api/` | all REST routes under `/api/v1`, OpenAPI at `/api/openapi.json`, docs UI at `/api/docs` |
| `ws.rs` | `/ws/cockpit?machine_id=`: streams events from the broadcast channel |
| `consumption.rs` | books filament use per job and slot into `stock_adjustments` |
| `registry.rs` | fetch, verify and import the OpenMakerDB bundle; link machines to registry models |
| `domain.rs` | planned-vs-available material check, `environment_score` for profile matching |
| `slicer_profiles.rs` | **temporary** OrcaSlicer profile import (see below) |
| `db.rs`, `models.rs`, `state.rs`, `error.rs`, `embed.rs` | storage, types, shared state, errors, embedded UI |

### Data model (migrations 0001 to 0003)

Polymorphic `materials`, `stock_items`, `machines`, `material_bays`, `jobs`, `profiles`, each with `tech_type` and a JSON `specs` or
`capabilities` column. `0002` adds the consumption audit trail (`stock_adjustments`); `0003` adds the registry snapshot and `registry_id`
links. Resin stock is measured in ml. Never edit a shipped migration; add a new one.

### Adapters and bays

An adapter polls or subscribes to one printer and emits normalised telemetry, bay or CFS slot state and job progress. The Moonraker adapter
maps CFS trays to bays (printers without a CFS get a single "Toolhead" slot). A spool sits in one slot at a time; assignment matches by
material class, never by colour, and a warning shows when the printer reports a different material than the assigned spool.

### Consumption rules

Filament use comes from Moonraker `print_stats.filament_used`. Use is booked to the slot's spool only when that is certain; during a tool change
the length is held and charged to the incoming tray; a pull-back before a swap is credited to the feeding tray; a print with no active tray is
stored as "not booked". If Stockroom starts mid-print, earlier filament is not booked. Print commands (`POST /api/v1/machines/{id}/commands`)
return `202` when handed to the printer and `409` when they do not fit the job state or a command was sent less than 10 s earlier.

### Registry integration

`STOCKROOM_REGISTRY_URL` (default the OpenMakerDB Pages site). `registry::fetch` reads `index.json`, downloads `all.json`, verifies its
SHA-256 and enforces a 32 MiB cap with an SSRF-safe client. Bundle versions 1 and 2 are accepted. Materials of `fdm` and `sla` are upserted by
`registry_id`; other technologies are reported as skipped. Machine-specific profiles attach only to local machines linked to that model;
capability-match profiles are imported once. Offline installs upload an `all.json`.

### Security

Optional bearer tokens (`STOCKROOM_REQUIRE_TOKEN`, created under Settings, Developer). The bundled UI and `/ws/cockpit` have no browser-friendly
sign-in yet (STR-39); keep the switch off on a trusted LAN or put an authenticating reverse proxy in front.

## Frontend (`frontend/src`)

Pages: Fleet overview, Machine cockpit (`/machines/:id`: live telemetry, active job, planned-vs-available material check, bays side by side),
Inventory, Profiles, Settings (Registry, Machines, and a Developer tab with API tokens and the OpenAPI docs). The UI talks to REST and the cockpit
WebSocket only.

## Packaging

A multi-stage `Dockerfile`: build the frontend, build the Rust binary with the frontend embedded, copy into a slim runtime running as a non-root
user, with `/data` as a volume. `docker-compose.yml` mounts it. CI builds the image on every PR.

## Temporary code

The OrcaSlicer importer (`slicer_profiles.rs`, its routes and Settings card) reads AGPL-derived profile data through a repo that declares no licence,
so it can never move into the CC0 registry. It is a stopgap and is removed once OpenMakerDB carries profiles from a cleanly licensed source (STR-37).

## Releases

semantic-release from the squashed Conventional Commits on `main` (`AGENTS.md`). Versions in `Cargo.toml` are not bumped by the tool (a release
commit cannot be pushed to protected `main`); injecting the version at build time is tracked as STR-81.
