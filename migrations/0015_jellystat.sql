-- All existing sources are Tautulli. Keep the parent table and its cascading children intact.
ALTER TABLE playback_sources DROP COLUMN provider;
ALTER TABLE playback_sources ADD COLUMN provider TEXT NOT NULL DEFAULT 'tautulli'
    CHECK (provider IN ('tautulli', 'jellystat'));

-- Opaque Jellystat identifiers must retain leading zeros and full precision.
CREATE TABLE playback_events_new (
    source_id TEXT NOT NULL REFERENCES playback_sources(id) ON DELETE CASCADE,
    source_row_id TEXT NOT NULL,
    content_type TEXT NOT NULL CHECK (content_type IN ('movie', 'series', 'artist')),
    content_id TEXT NOT NULL,
    played_at TEXT NOT NULL,
    duration_seconds INTEGER NOT NULL CHECK (duration_seconds >= 0),
    season_number INTEGER,
    episode_number INTEGER,
    user_id TEXT,
    user_name TEXT,
    PRIMARY KEY (source_id, source_row_id)
);
INSERT INTO playback_events_new SELECT * FROM playback_events;
DROP TABLE playback_events;
ALTER TABLE playback_events_new RENAME TO playback_events;
CREATE INDEX idx_playback_events_content ON playback_events(source_id, content_type, content_id);
CREATE INDEX idx_playback_events_played_at ON playback_events(source_id, played_at);
CREATE INDEX idx_playback_events_content_item ON playback_events(content_type, content_id);

CREATE VIEW combined_playback AS
SELECT content_type, content_id, SUM(play_count) AS play_count,
       SUM(play_duration_seconds) AS play_duration_seconds, MAX(last_played_at) AS last_played_at
FROM playback_snapshots
GROUP BY content_type, content_id;
