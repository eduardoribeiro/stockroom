-- Audit trail for every change of a stock item's remaining quantity made by the app.
CREATE TABLE stock_adjustments (
    id            TEXT PRIMARY KEY,
    stock_item_id TEXT NOT NULL REFERENCES stock_items(id) ON DELETE CASCADE,
    job_id        TEXT REFERENCES jobs(id) ON DELETE SET NULL,
    delta_qty     REAL NOT NULL,                       -- negative = consumed
    reason        TEXT NOT NULL CHECK (reason IN ('consumption','manual','correction')),
    detail        TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(detail)),  -- slot, mm, ...
    created_at    TEXT NOT NULL
);
CREATE INDEX idx_adjustments_stock ON stock_adjustments(stock_item_id, created_at);
CREATE INDEX idx_adjustments_job ON stock_adjustments(job_id);

-- Filament that was extruded but could not be attributed to a known spool.
ALTER TABLE jobs ADD COLUMN unbooked_mm REAL NOT NULL DEFAULT 0;
