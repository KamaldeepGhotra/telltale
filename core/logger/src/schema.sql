-- `fuel_used_l` is unverified: the car's fuel rate looks too high (see docs/DECISIONS.md).
-- All times are Unix seconds. Voltages in `starts` are as the adapter reads them, about 0.8 V low.
CREATE TABLE IF NOT EXISTS vehicles (
    id INTEGER PRIMARY KEY,
    vin TEXT NOT NULL UNIQUE,
    protocol TEXT NOT NULL,
    supported_pids TEXT NOT NULL,
    created_ts REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS trips (
    id INTEGER PRIMARY KEY,
    vehicle_id INTEGER NOT NULL REFERENCES vehicles(id),
    start_ts REAL NOT NULL,
    end_ts REAL,
    distance_km REAL,
    fuel_used_l REAL,
    start_coolant_c REAL,
    ambient_c REAL
);
CREATE TABLE IF NOT EXISTS samples (
    trip_id INTEGER NOT NULL REFERENCES trips(id),
    ts REAL NOT NULL,
    signal TEXT NOT NULL,
    value REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS samples_by_signal ON samples(trip_id, signal, ts);
CREATE TABLE IF NOT EXISTS starts (
    id INTEGER PRIMARY KEY,
    trip_id INTEGER NOT NULL REFERENCES trips(id),
    resting_v REAL,
    min_crank_v REAL,
    dip_captured INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS snapshots (
    id INTEGER PRIMARY KEY,
    trip_id INTEGER NOT NULL REFERENCES trips(id),
    ts REAL NOT NULL,
    reason TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS dtc_events (
    id INTEGER PRIMARY KEY,
    vehicle_id INTEGER NOT NULL REFERENCES vehicles(id),
    ts REAL NOT NULL,
    code TEXT NOT NULL,
    kind TEXT NOT NULL,
    cleared_ts REAL
);
CREATE TABLE IF NOT EXISTS monitor_status (
    id INTEGER PRIMARY KEY,
    vehicle_id INTEGER NOT NULL REFERENCES vehicles(id),
    ts REAL NOT NULL,
    mil_on INTEGER NOT NULL,
    dtc_count INTEGER NOT NULL,
    incomplete TEXT NOT NULL
);
