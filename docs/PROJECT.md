# Stockroom: project

## What it is

Stockroom is a self-hosted workshop app for **materials inventory and live machine management**. One Rust binary serves the REST
API, a WebSocket feed and the embedded React UI; data lives in SQLite. It runs on a home server or a Raspberry Pi, with Docker as the
supported packaging.

Phase 1 is the FDM MVP: know what filament you own, see every printer's live state, and have each print's filament use booked against the right spool.

## Why it exists

Workshop tools usually do one half: a filament manager that does not know what the printer is doing, or a printer dashboard that
does not know what is on the shelf. Stockroom joins them: the cockpit shows a printer's bays (for example a Creality CFS) next to the
spools assigned to them, checks the planned material against what is available, and books consumption when a job finishes.

## Goals

1. **One place for the workshop**: spools, locations, machines, jobs, and the profiles that suit each machine and room.
2. **Live and trustworthy**: normalised telemetry and bay state from real printers; consumption booked only to a spool we are sure of.
3. **Catalogue from the community, not from us**: material, printer and accessory specs come from
   [OpenMakerDB](https://github.com/eduardoribeiro/openmakerdb). Stockroom never becomes a gatekeeper of that data.
4. **Open to other tools**: a documented REST API and OpenAPI, import from FilaMan and Spoolman, and a smart scale
   (Stockroom Scale) that also works with those tools.
5. **Single binary, persistent volume**: easy to run, easy to back up (`/data`).

## Principles

- **User data only.** Stockroom stores what belongs to the user: owned spools and stock, their machines and each machine's link to a
  registry model, jobs, the user's own profiles. Catalogue data flows one way, from OpenMakerDB into Stockroom, and is never edited here.
- **Never book to a guess.** If the active slot or its spool is unknown, the used length is stored on the job as "not booked".
- **Polymorphic from day one.** Materials, stock and machines carry a `tech_type` and JSON `specs`, so resin (Phase 2) needs no schema rewrite.
- **Adapters hide the printer.** Every printer speaks the same normalised events; the UI never knows which protocol is underneath.
- **Honest about what is tested.** Moonraker, consumption and print commands are verified against a mock and a fake Moonraker server.
  Real-printer checks (K1, K2, SPARKX i7) are tracked separately and stay open until done.

## Scope

In scope (Phase 1): inventory, fleet overview and machine cockpit, Moonraker adapter with CFS bays, consumption booking, pause/resume/cancel,
registry import and machine linking, environment-aware profile matching, API tokens and OpenAPI docs.

Planned: locations and labels, colour matching, accessories per machine, browser-friendly auth, scale integration, resin/SLA (Phase 2),
FilaMan/Spoolman import, further printer adapters.

Out of scope: a slicer, cloud accounts, hosting catalogue data.

## Related projects

- **OpenMakerDB**: the open catalogue Stockroom reads.
- **Stockroom Scale**: ESP32-S3 smart scale that weighs spools and reads tags; works with Stockroom, FilaMan and Spoolman.
- **FilaMan Creality CFS plugin**: the author's own FilaMan driver plugin for the Creality CFS; its CFS mapping informed the adapter.

## Licence

AGPL-3.0-or-later. Work is tracked in Windshift (workspace *Stockroom*, key `STR`); see `AGENTS.md` for the rules.
