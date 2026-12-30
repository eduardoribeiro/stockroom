-- The last imported openmakerdb bundle. Kept so registry machine models can be offered in the UI
-- and registry profiles can be (re)attached when a local machine is linked to a model later.
CREATE TABLE registry_snapshot (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    source     TEXT NOT NULL,          -- URL or "upload"
    sha256     TEXT NOT NULL,
    fetched_at TEXT NOT NULL,
    body       TEXT NOT NULL CHECK (json_valid(body))
);
