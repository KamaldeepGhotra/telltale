-- `fuel_used_l` comes from the exhaust flow, because the car's own fuel rate is too high.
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
-- Samples are nearly all of the file, so each signal's name is stored once, and the rows are kept in
-- the order they are read, without a separate index.
CREATE TABLE IF NOT EXISTS signals (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS samples (
    trip_id INTEGER NOT NULL REFERENCES trips(id),
    signal_id INTEGER NOT NULL REFERENCES signals(id),
    ts REAL NOT NULL,
    value REAL NOT NULL,
    PRIMARY KEY (trip_id, signal_id, ts)
) WITHOUT ROWID;
-- The same data with names, for looking at the file by hand.
CREATE VIEW IF NOT EXISTS named_samples AS
    SELECT trip_id, ts, name AS signal, value FROM samples JOIN signals ON signals.id = signal_id;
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
CREATE TABLE IF NOT EXISTS scans (
    id INTEGER PRIMARY KEY,
    vehicle_id INTEGER NOT NULL REFERENCES vehicles(id),
    ts REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS findings (
    id INTEGER PRIMARY KEY,
    scan_id INTEGER NOT NULL REFERENCES scans(id),
    area TEXT NOT NULL,
    level TEXT NOT NULL,
    title TEXT NOT NULL,
    evidence TEXT NOT NULL,
    causes TEXT NOT NULL,
    check_first TEXT NOT NULL,
    code TEXT
);
-- The exact odometer identifies a car almost as well as its VIN. It stays in this file.
CREATE TABLE IF NOT EXISTS odometer (
    vehicle_id INTEGER NOT NULL REFERENCES vehicles(id),
    ts REAL NOT NULL,
    km REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS services (
    id INTEGER PRIMARY KEY,
    vehicle_id INTEGER NOT NULL REFERENCES vehicles(id),
    item TEXT NOT NULL,
    ts REAL NOT NULL,
    km REAL
);
-- Only intervals that the user changed.
CREATE TABLE IF NOT EXISTS service_intervals (
    vehicle_id INTEGER NOT NULL REFERENCES vehicles(id),
    item TEXT NOT NULL,
    every_km REAL,
    every_months REAL,
    PRIMARY KEY (vehicle_id, item)
);
-- The numbers behind a report, so that two scans can be compared.
CREATE TABLE IF NOT EXISTS scan_values (
    scan_id INTEGER NOT NULL REFERENCES scans(id),
    name TEXT NOT NULL,
    value REAL NOT NULL,
    unit TEXT NOT NULL,
    PRIMARY KEY (scan_id, name)
);
CREATE TABLE IF NOT EXISTS notes (
    id INTEGER PRIMARY KEY,
    vehicle_id INTEGER NOT NULL REFERENCES vehicles(id),
    ts REAL NOT NULL,
    text TEXT NOT NULL
);
-- In the order they were read. `part` is idle or raised.
CREATE TABLE IF NOT EXISTS scan_readings (
    scan_id INTEGER NOT NULL REFERENCES scans(id),
    part TEXT NOT NULL,
    signal TEXT NOT NULL,
    position INTEGER NOT NULL,
    value REAL NOT NULL,
    PRIMARY KEY (scan_id, part, signal, position)
);
-- What the pump showed. `paid` is for the whole fill-up, in the user's own currency.
CREATE TABLE IF NOT EXISTS fill_ups (
    id INTEGER PRIMARY KEY,
    vehicle_id INTEGER NOT NULL REFERENCES vehicles(id),
    ts REAL NOT NULL,
    km REAL NOT NULL,
    litres REAL NOT NULL,
    is_full INTEGER NOT NULL,
    paid REAL
);
-- One result per drive and signal, worked out from its samples. Learning needs months of drives, and
-- reading all their samples each time would be slow.
CREATE TABLE IF NOT EXISTS trip_features (
    trip_id INTEGER NOT NULL REFERENCES trips(id),
    feature TEXT NOT NULL,
    value REAL NOT NULL,
    PRIMARY KEY (trip_id, feature)
);
-- Only for cars whose normal was learned again, such as after a repair.
CREATE TABLE IF NOT EXISTS learning (
    vehicle_id INTEGER PRIMARY KEY REFERENCES vehicles(id),
    since_ts REAL NOT NULL
);
-- The first version read VW's own fault numbers as standard codes and did not keep the number.
UPDATE findings SET level = 'not tested', title = 'An entry was read wrongly by an older version',
    evidence = 'Scan again to see it correctly.', causes = '', check_first = '', code = NULL
WHERE area = 'VW fault memory' AND code LIKE 'P00%';
