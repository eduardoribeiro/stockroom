# Stockroom

Self-hosted workshop app for materials inventory and live machine management. One Rust binary serves the API, the WebSocket feed and the embedded React UI; data lives in SQLite.

**Status:** Phase 1 (FDM MVP). Only the `mock` adapter produces data; `moonraker` is a stub. The schema is polymorphic (`tech_type` + JSON `specs`) so resin and other technologies need no migration rewrite.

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

## Layout

- `backend/` — axum + sqlx + utoipa. `src/adapters/` holds the `PrinterAdapter` trait, `MockAdapter` and the `MoonrakerAdapter` stub; `/ws/cockpit` streams normalized `CockpitEvent`s (`?machine_id=` filters). OpenAPI at `/api/openapi.json`, UI at `/api/docs`.
- `frontend/` — Vite + React + TS + Tailwind. Cockpit (fleet + `/machines/:id`), Inventory, Profiles, Settings (Developer tab = API tokens + API docs).

## Known limitations

- With `STOCKROOM_REQUIRE_TOKEN=true` the bundled UI and `/ws/cockpit` are not authenticated by a browser-friendly flow yet (the API client reads a token from `localStorage["stockroom.token"]`); keep it off on a trusted LAN or put a reverse proxy with auth in front.
- Registry (openmakerdb) import is not implemented yet.
- Frontend API types in `src/lib/types.ts` are hand-written, not generated from OpenAPI.
- The Dockerfile has not been built in the authoring environment (Docker unavailable there).
