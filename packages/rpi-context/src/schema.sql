BEGIN IMMEDIATE;
CREATE TABLE IF NOT EXISTS panel_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    at_ms INTEGER NOT NULL,
    session_id TEXT NOT NULL,
    model TEXT,
    body TEXT NOT NULL CHECK(length(body) <= 8192)
);
CREATE INDEX IF NOT EXISTS panel_events_time ON panel_events(at_ms,seq);
CREATE INDEX IF NOT EXISTS panel_events_session ON panel_events(session_id,at_ms);
CREATE INDEX IF NOT EXISTS panel_events_model ON panel_events(model,at_ms);
PRAGMA user_version=1;
COMMIT;
