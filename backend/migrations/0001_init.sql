-- Polymorphic schema: tech_type + JSON specs let resin/laser/etc. land without DDL changes.

CREATE TABLE materials (
    id             TEXT PRIMARY KEY,
    tech_type      TEXT NOT NULL CHECK (tech_type IN ('fdm','sla','laser','plotter','cnc')),
    material_class TEXT NOT NULL,
    brand          TEXT NOT NULL DEFAULT '',
    name           TEXT NOT NULL,
    specs          TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(specs)),
    registry_id    TEXT,                       -- openmakerdb material id, if imported
    provenance     TEXT CHECK (provenance IS NULL OR json_valid(provenance)),
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);
CREATE INDEX idx_materials_tech ON materials(tech_type, material_class);

CREATE TABLE stock_items (
    id            TEXT PRIMARY KEY,
    material_id   TEXT NOT NULL REFERENCES materials(id) ON DELETE CASCADE,
    tech_type     TEXT NOT NULL CHECK (tech_type IN ('fdm','sla','laser','plotter','cnc')),
    variant       TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(variant)),  -- color, finish, ...
    unit          TEXT NOT NULL DEFAULT 'g' CHECK (unit IN ('g','ml','sheet','pcs')),
    initial_qty   REAL NOT NULL CHECK (initial_qty >= 0),
    remaining_qty REAL NOT NULL CHECK (remaining_qty >= 0),
    location      TEXT,
    status        TEXT NOT NULL DEFAULT 'new' CHECK (status IN ('new','open','empty','archived')),
    lot           TEXT,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);
CREATE INDEX idx_stock_material ON stock_items(material_id);

CREATE TABLE machines (
    id           TEXT PRIMARY KEY,
    tech_type    TEXT NOT NULL CHECK (tech_type IN ('fdm','sla','laser','plotter','cnc')),
    name         TEXT NOT NULL,
    adapter_kind TEXT NOT NULL CHECK (adapter_kind IN ('mock','moonraker')),
    connection   TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(connection)),
    capabilities TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(capabilities)), -- mirrors openmakerdb machine schema
    registry_id  TEXT,
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL
);

CREATE TABLE material_bays (
    id                TEXT PRIMARY KEY,
    machine_id        TEXT NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
    unit_index        INTEGER NOT NULL CHECK (unit_index >= 0),
    slot_index        INTEGER NOT NULL CHECK (slot_index >= 0),
    stock_item_id     TEXT REFERENCES stock_items(id) ON DELETE SET NULL,
    state             TEXT NOT NULL DEFAULT 'empty' CHECK (state IN ('empty','loaded','active','error')),
    material_snapshot TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(material_snapshot)),
    updated_at        TEXT NOT NULL,
    UNIQUE (machine_id, unit_index, slot_index)
);

CREATE TABLE jobs (
    id                TEXT PRIMARY KEY,
    machine_id        TEXT NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
    tech_type         TEXT NOT NULL CHECK (tech_type IN ('fdm','sla','laser','plotter','cnc')),
    name              TEXT NOT NULL,
    state             TEXT NOT NULL DEFAULT 'queued' CHECK (state IN ('queued','running','paused','completed','failed','cancelled')),
    progress          REAL NOT NULL DEFAULT 0 CHECK (progress >= 0 AND progress <= 1),
    planned_materials TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(planned_materials)),
    consumed          TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(consumed)),
    started_at        TEXT,
    ended_at          TEXT,
    created_at        TEXT NOT NULL
);
CREATE INDEX idx_jobs_machine ON jobs(machine_id, state);

CREATE TABLE profiles (
    id            TEXT PRIMARY KEY,
    tech_type     TEXT NOT NULL CHECK (tech_type IN ('fdm','sla','laser','plotter','cnc')),
    name          TEXT NOT NULL,
    material_id   TEXT NOT NULL REFERENCES materials(id) ON DELETE CASCADE,
    machine_id    TEXT REFERENCES machines(id) ON DELETE CASCADE,
    machine_match TEXT CHECK (machine_match IS NULL OR json_valid(machine_match)),
    environment   TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(environment)),
    settings      TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(settings)),
    source        TEXT NOT NULL DEFAULT 'local' CHECK (source IN ('local','registry')),
    registry_id   TEXT,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    -- exactly one targeting mode
    CHECK ((machine_id IS NULL) <> (machine_match IS NULL))
);
CREATE INDEX idx_profiles_material ON profiles(material_id);

CREATE TABLE api_tokens (
    id           TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    prefix       TEXT NOT NULL,
    token_hash   TEXT NOT NULL UNIQUE,
    scopes       TEXT NOT NULL DEFAULT '["read","write"]' CHECK (json_valid(scopes)),
    created_at   TEXT NOT NULL,
    last_used_at TEXT
);
