-- The flight log. Times are milliseconds since the Unix epoch.
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS flights (
    id            INTEGER PRIMARY KEY,
    started_ms    INTEGER NOT NULL,
    ended_ms      INTEGER,
    task          TEXT    NOT NULL,
    model         TEXT    NOT NULL,
    live          INTEGER NOT NULL,
    outcome       TEXT,
    steps         INTEGER NOT NULL DEFAULT 0,
    actions       INTEGER NOT NULL DEFAULT 0,
    input_tokens  INTEGER NOT NULL DEFAULT 0,
    cached_tokens INTEGER NOT NULL DEFAULT 0,
    output_tokens INTEGER NOT NULL DEFAULT 0,
    error         TEXT,
    -- What Wingmode told the person at the end.
    answer        TEXT    NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS waypoints (
    id        INTEGER PRIMARY KEY,
    flight_id INTEGER NOT NULL REFERENCES flights(id) ON DELETE CASCADE,
    n         INTEGER NOT NULL,
    text      TEXT    NOT NULL,
    at_ms     INTEGER NOT NULL
);

-- Written before the action runs; `status` is updated after.
CREATE TABLE IF NOT EXISTS actions (
    id        INTEGER PRIMARY KEY,
    flight_id INTEGER NOT NULL REFERENCES flights(id) ON DELETE CASCADE,
    step      INTEGER NOT NULL,
    waypoint  INTEGER,
    line      TEXT    NOT NULL,
    -- The same for a person to read. Empty in old flights.
    deed      TEXT    NOT NULL DEFAULT '',
    tier      TEXT    NOT NULL,
    class     TEXT    NOT NULL,
    verdict   TEXT    NOT NULL,
    why       TEXT    NOT NULL DEFAULT '',
    status    TEXT    NOT NULL,
    at_ms     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS actions_by_flight ON actions(flight_id, id);
CREATE INDEX IF NOT EXISTS waypoints_by_flight ON waypoints(flight_id, n);
