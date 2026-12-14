CREATE TABLE refetch_scores (
    target_id TEXT PRIMARY KEY NOT NULL,
    coverage_key TEXT NOT NULL,
    score INTEGER NOT NULL CHECK (score BETWEEN 0 AND 100),
    scored_at INTEGER NOT NULL,
    evidence TEXT NOT NULL CHECK (json_valid(evidence))
);

CREATE TABLE refetch_failures (
    target_id TEXT PRIMARY KEY NOT NULL,
    coverage_key TEXT NOT NULL,
    failed_at INTEGER NOT NULL,
    retry_at INTEGER NOT NULL,
    attempts INTEGER NOT NULL CHECK (attempts > 0),
    message TEXT NOT NULL
);

CREATE TABLE refetch_scheduler (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    next_search_at INTEGER NOT NULL DEFAULT 0,
    last_reserved_at INTEGER,
    lease_until INTEGER NOT NULL DEFAULT 0,
    generation INTEGER NOT NULL DEFAULT 0,
    job TEXT CHECK (job IS NULL OR json_valid(job))
);

INSERT INTO refetch_scheduler (id) VALUES (1);
