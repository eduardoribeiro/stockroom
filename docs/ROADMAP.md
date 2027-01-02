# Stockroom: roadmap

Tracked in Windshift, workspace *Stockroom* (`STR`). Each section is an **epic**; each stage is a **milestone**; every published version is a
**release** (a Windshift iteration named for the version). This file is the source of truth for the app; the Stockroom Scale firmware has its own
roadmap in its repo, and the workspace mirrors both. Status is as of the `v0.1.0` baseline.

## Releases

| Version | What | Status |
|---|---|---|
| v0.1.0 | Baseline: Phase 1 FDM MVP, registry import, pause/resume/cancel, CI and delivery method | tagged, not a semantic-release |
| next `feat` | first semantic-release (0.2.0) | waiting for the next feature |

## Milestone: Stockroom 1.0, FDM workshop app (in progress)

| Epic | Done | Open |
|---|---|---|
| STR-5 Inventory, spools, locations | STR-19 materials, stock items, spools with remaining weight | STR-20 storage locations and labels; STR-21 colour matching with the OpenMakerDB colour index |
| STR-6 Fleet and cockpit | STR-22 Moonraker adapter with CFS bays; STR-23 mock adapter and `/ws/cockpit`; STR-24 fleet and cockpit pages | STR-25 verify on a real K1, K2 and SPARKX i7 (hardware-gated); STR-26 further printer adapters (research) |
| STR-7 Consumption and jobs | STR-27 consumption booking; STR-28 pause, resume, cancel | STR-29 reconcile booked grams with a weighed spool (hardware-gated) |
| STR-8 Registry integration | STR-30 import bundle v1/v2; STR-31 link machines to registry models | STR-32 accessories per linked machine; STR-33 cache the parsed machine list; STR-34 acceleration filter in `machine_match` |
| STR-9 Profiles | STR-35 profiles page and environment scoring; STR-36 temporary Orca import | STR-37 remove the Orca importer once OpenMakerDB has profiles |
| STR-10 Platform | STR-38 single binary, OpenAPI docs; STR-41 CI | STR-39 browser-friendly auth; STR-40 generated API types; STR-42 run the Docker image with a data volume |

## Milestone: Scale 0.1 support (server side, in progress)

Epic STR-16: Stockroom's half of the scale protocol (`docs/protocol/scale-protocol-v1.md` in the Stockroom Scale repo).

- STR-67 migration 0004: external ids, two RFID UIDs per spool, locations, devices and tokens, idempotency keys
- STR-68 `/api/v1/rfid-tags` resolve, bind and release (409 with the holder, idempotent retries)
- STR-69 `/api/v1/scale/weight` with tare subtraction, and device tokens
- STR-70 intake page and a resin pour endpoint

## Milestone: Interoperability (planned)

Epic STR-17: FilaMan and Spoolman.

- STR-71 import mappers from FilaMan and Spoolman
- STR-72 maintain the FilaMan Creality CFS driver plugin
- STR-73 decide whether the scale needs a FilaMan plugin beyond its native adapter (research)

## Milestone: Stockroom 2.0, resin and SLA (planned)

Epic STR-11: STR-43 resin machines and adapters; STR-44 bottles in ml and pour tracking; STR-45 SLA profile matching. The schema already carries
`tech_type` and JSON specs, and the registry import already reads SLA materials.

## Milestone: Delivery method and project docs (in progress)

Epic STR-18: STR-74 ticket, branch and PR rules; STR-75 semantic-release; STR-76 branch protection (done by the owner); STR-77 project docs (this PR).
The Windshift page mirrors (STR-80) and build-time version injection (STR-81) follow.

## Known gaps

- Moonraker, consumption and print commands have only run against a mock and a fake server; nothing has run on a real printer.
- The UI and `/ws/cockpit` have no browser sign-in when tokens are required.
- The Docker image builds in CI but has not been run with a persistent volume.
- The whole registry snapshot (about 16 MB) is stored and re-parsed on each status call; an import of 2,538 materials took about 4.5 s.
