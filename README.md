# Unpopularr

Unpopularr is a self-hosted media analytics backend. It imports Sonarr, Radarr,
and Lidarr libraries into SQLite and exposes a combined view of content that
has files. It can optionally import aggregate playback analytics from
Tautulli and Jellystat.

Multiple instances of each application are supported. Movies are combined by
TMDB ID, series by TVDB ID, and artists by MusicBrainz ID. Disk sizes and file
counts are summed across instances; season and album counts are deduplicated.

## Run

Requirements:

- Rust 1.94 or newer
- Sonarr v3 API, Radarr v3 API, and/or Lidarr v1 API access
- Optional API access to Tautulli (Plex) or Jellystat (Jellyfin and Emby)

For a new local installation, build the UI with `npm ci --prefix web` and
`npm run build --prefix web`, then start `cargo run`. Without a config file,
Unpopularr listens on `127.0.0.1:3000` and uses `data/unpopularr.db`. Open
**Settings**, unlock it, add a library and test the connection. Save, then
run a library sync in **Activity**.

Alternatively, copy `config.example.toml` to `config.toml`, edit the instances
and export each referenced API-key environment variable.

```sh
export RADARR_HD_API_KEY='...'
export RADARR_4K_API_KEY='...'
export SONARR_HD_API_KEY='...'
export LIDARR_API_KEY='...'
export TAUTULLI_API_KEY='...'
cargo run
```

Set `UNPOPULARR_CONFIG` to use a different configuration path. Logging is
controlled with `RUST_LOG`.

Only Settings requires a token. Keep the service on a trusted network or
behind an authenticating reverse proxy. Use HTTPS when accessing it remotely.

### Settings access and persistence

Set `UNPOPULARR_SETTINGS_TOKEN` to a long random value before starting the
server, or read the generated token from `data/unpopularr.db.settings-token`.
When the variable is unset, the startup log shows the file location and a
Docker command. With the default database path and a container named
`unpopularr`, run this on the Docker host and paste the output into Settings.

```sh
docker exec unpopularr cat /app/data/unpopularr.db.settings-token
```

Keep the token private. A Settings
administrator can configure outbound connections, file access and storage.

The first save writes a full configuration to `<bootstrap database path>.settings.json`.
The bootstrap path comes from the original TOML or the default above and stays
fixed even if you change the active database in Settings. Mount its parent
directory writable and persistent. The original TOML can stay read-only.
Once saved, the JSON file takes precedence. To return to TOML, stop the
server, back up the database and move the JSON file aside before starting it.
Check source IDs first because removing or renaming IDs deletes imported data.

Keys supplied in the UI are stored in plaintext in the private settings file
(owner-only on Unix). Protect its backups. Existing environment references
remain in use until you replace a key. Settings never returns API keys.
Changing a service address or ID requires re-entering its key.

Saving validates configuration locally and reloads background services.
Active syncs are interrupted. Use **Test connection** separately to verify
each service without requiring every service to be online during a save.
Server bind and database changes apply on process restart. Moving the
database and mounting media directories remain host operations.

Instance `base_url` values must reach the Arr API directly. If an
authentication proxy such as Authelia protects the instance, either use an
internal URL that bypasses it or configure the proxy to bypass authentication
for that instance's `/api/` routes. Unpopularr deliberately does not follow
redirects so API keys cannot be forwarded to another host.

### Playback sources

In **Settings → Playback**, add Tautulli for Plex and one Jellystat connection
for each Jellyfin or Emby server. Use the statistics service's API key and
direct base URL. Test each connection, save, then run a library sync followed
by a playback sync in **Activity**.

For file-based setup, see [config.example.toml](config.example.toml). A single
`[playback]` table still works. To add another source, change the first header
to `[[playback]]` and append another `[[playback]]` table. Give each connection
a unique, stable ID. Removing a connection or changing its ID or provider
deletes its imported history. Configure each history only once to avoid
counting the same plays twice.

Jellystat imports individual sessions for users listed by Jellystat. It
matches movies and series to Radarr and Sonarr by media type, case-insensitive
title and production year. Missing or ambiguous matches, including titles
with different translations, appear as unmatched. Jellystat music playback
is unsupported. Tautulli continues to match movies, series and artists by
external ID.

Each source has its own schedule. Counts and durations add across sources,
the latest play sets recency, and a UTC day counts once for popularity.
User IDs are scoped to their source. Unpopularr keeps session IDs, timestamps,
durations, episode positions, user IDs and display names. It retains imported
sessions even if the source later purges them.

### Media age

Every item carries an age: how long it has been in your library, taken as the
oldest of every date the sources report — Radarr's `added` and its movie file's
`dateAdded`, Sonarr's `series.added` and each episode file's `dateAdded`, and
Lidarr's artist and album dates. A series ages from its oldest episode file, an
artist from its oldest album. Release and air dates are deliberately excluded:
they measure the content's age, not the library's.

The optional `[media_probe]` section adds one more source, the files themselves.
The *arr apps only know when *they* learned about a file, so rebuilding a Sonarr
database makes every series look days old; reading the file's own timestamps
recovers the real date. This is off by default because it needs filesystem
access unpopularr otherwise never has.

The probe only reads files that Sonarr or Radarr has no import history for,
meaning media that was already on disk before the *arr app knew about it. A
file the *arr app downloaded and imported is dated by that import: unpacked
releases often keep their original timestamps, which would otherwise make a
series downloaded today look years old. Import history is only requested while
the probe is enabled.

Mount your media **read-only** — the probe only stats files, it never opens or
writes them:

```sh
docker run \
  -v /srv/appdata/unpopularr:/app/data \
  -v /srv/media:/media:ro \
  ghcr.io/gnarr/unpopularr
```

or in compose, `- /srv/media:/media:ro`.

Then map the paths. The `from` prefix is the path as the *arr app reports it
(what its own UI shows under a movie or series), not what unpopularr sees:

```toml
[media_probe]
path_mappings = [
  { from = "/data/media/movies", to = "/media/movies" },
  { from = "/data/media/tv", to = "/media/tv" },
]
```

Omit `path_mappings` entirely when unpopularr already sees media at the same
paths the *arr apps use. The longest matching prefix wins, so declaration order
does not matter.

Two things to know:

- The image runs as uid/gid 10001, and stat requires execute permission on
  every parent directory. Either make the media tree traversable by that uid or
  run with `--user $(id -u):$(id -g)`.
- Music ages are folder-granular: Lidarr artists are probed at the folder, not
  per track file, which would cost an extra API request per artist.

Anything unreadable simply contributes no hint; the probe never fails a sync.
It logs one line per instance per sync, and warns when no path matched a
mapping rule or no file could be read — the usual sign of a wrong prefix or a
missing mount.

### Delete a series, movie, or artist

In **Settings → Libraries**, enable **Allow content deletion** for each
library where you want this action and save. It defaults to off. For a new
installation, set `allow_content_deletion = true` in the corresponding
`[[instances]]` entry.

**Anyone with access to Unpopularr can delete content without a token.**
Only enable this on a trusted network or behind an authenticating proxy.

On the detail page, choose **Delete** beside the library name. Review the
file count and size from the last sync, check the acknowledgement box, then
confirm deletion.
Sonarr deletes the series, episode files and series folders. Radarr deletes
the movie, files and movie folder. Lidarr deletes the artist, track files
and artist folder. Unpopularr cannot undo this.

After the service confirms deletion, the catalog immediately drops the item
from all entries with the same service type, API URL, and API key.
Independently stored copies remain. Multiple entries that share a service
item or files do not protect those files from deletion. Sonarr season
deletion has its own setting.

### Delete a Sonarr season

Season deletion is off by default. In **Settings → Libraries**, turn on
**Allow season deletion** for each Sonarr instance you want to use and save.
For a new installation you can also set `allow_season_deletion = true` in
that Sonarr `[[instances]]` entry.

**Anyone with access to Unpopularr can use this action without a token.**
Only enable it on a trusted network or behind an authenticating proxy.

Open a series and choose **Unmonitor & delete** on a season. If several
enabled instances have files, select one. Review the live file count and
size, check the confirmation box, then confirm. Unpopularr checks the files
again and stops if the selection changed or a file spans seasons.

Sonarr unmonitors the selected season and its episodes before deleting the
files. Other seasons keep their monitoring settings and files. After deletion,
Unpopularr refreshes only that series on the selected instance and updates
the open series page and catalog. If the refresh fails, run a manual sync.
If deletion fails, the season may already be unmonitored or some files
may be gone. Check Sonarr before retrying.
Unpopularr needs no write access to your media.

### Popularity score

With a compatible playback source, each movie, series, or artist carries a popularity
score from 0 to 100. It answers "is anyone using this?" from playback history,
so you can spot candidates for cleanup. It never deletes or changes anything.

The score counts **active days**: UTC calendar days with at least one playback
session. Five sessions on one day count as one active day. Each active day
weighs less as it ages, halving every 180 days:

```text
weight     = 2^(-age_days / 180)       age_days: whole UTC days before today
activity   = sum of weights over all distinct active days
popularity = round(100 * (1 - e^(-activity / 5)))
```

`round` rounds halves away from zero. A day in the future (clock skew) counts
as today. The score is computed on every request against the current UTC
date, so it decays day by day even when no new playback sync runs. It is never
stored.

| History | Score |
| --- | --- |
| No recorded playback | 0 |
| One active day today | 18 |
| One active day 180 days ago | 10 |
| One active day 360 days ago | 5 |
| Three active days this week | about 45 |
| Ten active days in the last two weeks | about 86 |
| One active day three years ago | 0 |

The score ignores watch time, disk size, media age, and how many sessions
happened on a day. Movies, series, and artists use the same formula; for a
series every episode play counts toward the series, for an artist every track.
Plays without a known user count like any other.

A score of 0 means there is no recorded activity contributing to the score.
Plays before monitoring began may be missing. Without a configured and successfully synced playback source the score is
`null` (unavailable), never 0.

Aggregate playback imported before individual sessions were stored (the legacy
snapshots) has no per-session dates. Such an aggregate with at least one play
and a last-played time contributes one synthetic active day on that date,
decaying like any other day, so it adds at most 18 points and fades over time.
It merges with a real active day on the same date, and aggregates without a
last-played time contribute nothing. Sessions already covered by a legacy
aggregate are not counted again.

### Reclaim score

Alongside popularity, every movie, series, and artist carries a reclaim score
from 0 to 100. It answers "how attractive is this to delete to free disk
space?": 0 is a poor candidate, 100 an excellent one. It is advisory only.
Scores never trigger deletion automatically.

Popularity alone is not enough to rank deletions. It ignores size and age, so
an episode added yesterday, a 200 MB album, and an untouched 80 GiB remux can
all score 0. The base reclaim score combines four factors, and all of them have to
agree before it gets high:

```text
unpopularity = 1 - popularity / 100
idle         = 1                                   if playCount == 0
               1 - 2^(-days_since_last_play / 180) otherwise
maturity     = 1 - 2^(-age_days / 180)
size_gib     = sizeOnDiskBytes / 2^30
space_value  = size_gib / (size_gib + 5)
base_reclaim = round(100 * unpopularity * idle * maturity * space_value)
```

- **Idle** protects recently played media. Anything played today scores 0,
  however large it is. Protection halves every 180 days without a play.
- **Maturity** protects new arrivals. Media added today scores 0, even if it
  was never played. Protection halves every 180 days in the library, measured
  from `addedAt` (see [Media age](#media-age)).
- **Space value** saturates around 5 GiB: 5 GiB counts half, 50 GiB counts
  0.91, 500 GiB counts 0.99. Large items rank high, but a 500 GiB item does not
  count ten times more than a 50 GiB one. Small files never become top
  candidates just because they are old and unused.

Days are whole UTC calendar days, as for popularity. Timestamps in the future
(clock skew) count as today. `round` rounds halves away from zero, and the
result is clamped to 0–100. Like popularity, the score is computed on every
request and never stored.

With [Refetch](#refetch-score) disabled, Reclaim equals the base score.
When enabled, Reclaim is `round(base_reclaim × (0.2 + 0.8 × refetch / 100))`.
An unknown Refetch score keeps 75% of the base score, rounded to the nearest
integer. For example, a base score of 85 becomes 64 while a search is pending,
17 if Refetch scores 0, and 85 if Refetch scores 100. Series and artists use
the weakest owned child once all owned children have scores.

| Item (popularity 0 unless noted) | Base score |
| --- | --- |
| Never played, added today, 50 GiB | 0 |
| Never played, added 30 days ago, 50 GiB | 10 |
| Never played, added 180 days ago, 50 GiB | 45 |
| Never played, two years old, 5 GiB | 47 |
| Never played, two years old, 50 GiB | 85 |
| Never played, two years old, 500 GiB | 93 |
| Never played, five years old, 100 MiB | 2 |
| Popularity 15, last played 30 days ago, two years old, 50 GiB | 8 |
| Popularity 5, last played a year ago, three years old, 40 GiB | 63 |
| Played today, any age and size | 0 |

The score is `null` (unknown) rather than a guess when an input is missing:

- playback is unavailable, as for `popularityScore`
- `addedAt` is unknown
- playback reports plays but no last-played time (some legacy aggregates)

Never-played content with known playback counts as fully idle. As with
popularity, "never played" means "no recorded playback", so media
older than your playback history can look more idle than it really is.

### Refetch score

Refetch estimates how easily you could reacquire a suitable copy of owned
media on a 0–100 scale. Add `[refetch]` to opt in. Refetch works without a
playback source. When enabled, Refetch appears as a sortable column in
the catalog. Open a movie, season, or album to see the last score,
the evidence used, and any subsequent failure. Activity shows the search
queue, the oldest score, and the next eligible search.

Use **Calculate Refetch score** or **Recalculate Refetch score** on a detail
page to prioritize the movie, owned seasons, or owned albums. The scheduler
keeps its usual interval and retry delays while working through these requests.

The worker waits five minutes between searches by default. This is a global
interval across all instances, season and episode searches, and retries.
For routine searches, unrated targets go first, ordered by the parent’s base
Reclaim score before the Refetch adjustment, then by target ID. Once everything has a score, the oldest
result goes first.
Failures start with a one-hour retry delay, which grows on repeated failures.
HTTP rate limits can extend the global cooldown. Scores, coverage, evidence,
and scheduler progress survive restarts in SQLite.

The worker uses interactive release search GETs and never follows release
download URLs. Arr may update its internal search history, indexer health,
and interactive results cache as part of serving a search. Catalog, detail,
and Activity reads use SQLite only. The upstream endpoints and response
contracts are documented in the [Radarr release controller],
[Sonarr release controller], and [Lidarr release controller].

A release must match the target and meet the upstream quality and other
requirements. Refetch ignores known rejections caused by the existing file,
such as an already-met cutoff. Retention and compatibility rejections still
apply. Refetch scores the releases Arr returns regardless of how many indexers
are unavailable. An empty successful search contributes zero. HTTP errors,
malformed responses, and incomplete owned-episode coverage leave the previous
result and timestamp in place.

| Source | Weight | Seeders for full weight |
|---|---:|---:|
| Private torrent | 0.85 | 5 |
| Semi-private torrent | 0.50 | 15 |
| Public torrent | 0.30 | 50 |
| Torrent with unknown privacy | 0.20 | 50 |
| Usenet | 0.80 | — |

Torrent evidence increases linearly to the full weight and contributes zero
when the seeder count is missing. Refetch keeps the strongest evidence per
independent source. Known tracker mirrors, shared swarm hashes, and matching
release fingerprints are grouped. An optional `[[refetch.prowlarr]]` per
Prowlarr instance supplies tracker definitions and privacy, refreshed every
six hours by default. Matching checks the feed's URL or uniquely matched
credential, Prowlarr indexer ID, and protocol. Uncertain matches retain
unknown privacy. Set Prowlarr keys in Settings or via TOML environment references. See the
[configuration example](config.example.toml) and the [Prowlarr indexer resource].

Usenet evidence defaults to one group because indexer names alone cannot
establish independent access. Use `[refetch.usenet_groups]` to identify known
independent access by Arr instance ID and local indexer ID. Indexers on the
same access path belong in the same group. Identical postings count once
even across groups. Unverified sources are discounted when verified
alternatives already provide evidence for the same protocol.

With trusted evidence `T` from private torrents and independent Usenet and
other evidence `U`, the score is
`round(100 × (1 − 2^(−2 × (T + min(U, 1.15)))))`.
The cap is 88 until two trusted sources contribute positive evidence, and
public-only availability is capped at 80.

Movies and albums use the highest result from any owning instance.
For each owned episode, a suitable pack or individual release can contribute.
The worker searches individual episodes when a season search provides no
positive evidence for them. A season, series, or artist reports the weakest
owned-child score and oldest successful child timestamp after full coverage.
Ownership changes make affected results unknown until rescored.

[Radarr release controller]: https://github.com/Radarr/Radarr/blob/develop/src/Radarr.Api.V3/Indexers/ReleaseController.cs
[Sonarr release controller]: https://github.com/Sonarr/Sonarr/blob/develop/src/Sonarr.Api.V3/Indexers/ReleaseController.cs
[Lidarr release controller]: https://github.com/Lidarr/Lidarr/blob/develop/src/Lidarr.Api.V1/Indexers/ReleaseController.cs
[Prowlarr indexer resource]: https://github.com/Prowlarr/Prowlarr/blob/develop/src/Prowlarr.Api.V1/Indexers/IndexerResource.cs

## Web UI

The binary also serves a small web UI at the same address as the API. Open the
bind address (for example `http://127.0.0.1:3000`) in a browser. It has a
catalog view for finding large, never-played content and an activity view for
running and monitoring syncs.

The **Settings** page manages service connections, sync schedules, Refetch,
media paths and server options. It requires the settings token and an online
connection. Other pages rely on the network protections described above.

### Catalog storage

The **Library size** card shows the size of catalog items and the total and
available space on the drives containing your Radarr, Sonarr and Lidarr root
folders. No local media mounts are required. Each folder uses the most specific
matching mount reported by its service.

On Unix, if the services see different paths on one storage pool, map their
mount paths under `[media_probe]` to directories on that pool visible to
Unpopularr. For example, map `/movies` to `/media/movies` and `/tv` to
`/media/tv`. When the mapped directories share a filesystem device ID and
the services report the same capacity, the catalog counts the pool once
and uses the lowest available-space reading. The byte counts come from the
services. Unpopularr only checks directory metadata.

Without a readable mapping, the catalog falls back to matching mount paths
and capacities. Those estimates can count shared drives twice under different
paths or combine distinct drives with matching paths and capacities.
Partial readings are flagged.

The catalog checks storage every five minutes while visible. Open **Settings →
Library sync → Storage refresh interval** or set `storage_interval_seconds`
under `[sync]` in TOML (1–86400 seconds). The server shares readings across
clients. This interval is independent of library imports.

### Install and browse offline

Open the app over HTTPS or on localhost. Use **Install app** when the browser
offers it, or use the browser’s install menu. On iPhone and iPad, use Safari’s
**Share → Add to Home Screen** and enable **Open as Web App** when offered.

Open the catalog and the items you want to browse while connected. The app can
show the saved catalog, previously viewed details, and Refetch scores offline.
Activity, syncs, and score calculations require a connection. Saved views are
stored in the browser for up to seven days. Clear the site’s browser data to
remove them. When an update is available, use **Reload app** to apply it.

The compiled frontend in `web/dist` is embedded into the binary at build time,
the same way migrations are embedded. A fresh checkout ships only a placeholder,
so the UI routes report `frontend not built` until you build it (see
[Development](#development)). The API is unaffected when the UI is absent.

## API

### Get content

```http
GET /api/v1/content
```

Returns a JSON array sorted by content type and case-insensitive display name.
Only aggregated entries with at least one file are returned.

```json
[
  {
    "contentType": "movie",
    "displayName": "Example",
    "sizeOnDiskBytes": 123456,
    "fileCount": 2,
    "instances": [
      {
        "id": "radarr-hd",
        "name": "Radarr HD",
        "lastSuccessfulSyncAt": "2026-06-24T12:00:00Z"
      }
    ],
    "addedAt": "2024-03-01T00:00:00Z",
    "tmdbId": 123,
    "year": 2024,
    "playback": {
      "playCount": 4,
      "playDurationSeconds": 7200,
      "lastPlayedAt": "2026-06-24T12:00:00Z"
    },
    "popularityScore": 22,
    "reclaimScore": 0
  }
]
```

`playback` is `null` until a source supporting that content type syncs successfully.
Artist playback, popularity and reclaim scores stay unknown until Tautulli
syncs. After a compatible source syncs, content with no matched
history has zero counts and a `null` `lastPlayedAt`.

`popularityScore` follows the same rule: `null` while playback is unavailable,
otherwise an integer from 0 to 100 (see [Popularity score](#popularity-score)).
The movie, series, and artist detail endpoints (`/api/v1/movies/{tmdbId}`,
`/api/v1/series/{tvdbId}`, `/api/v1/artists/{musicBrainzId}`) return the same
`popularityScore` for the same item.

`reclaimScore` is an integer from 0 to 100, or `null` when playback is
unavailable, `addedAt` is unknown, or plays have no last-played time (see
[Reclaim score](#reclaim-score)). The example scores 0 because 123456 bytes is
too small to be worth reclaiming. The detail endpoints return the same
`reclaimScore` for the same item.

### Start a sync

```http
POST /api/v1/sync
```

Returns `202 Accepted` with the running sync record. If a sync is already
running, returns `409 Conflict` with that record when available. If the request
races with creation of the sync record, the response is
`{"error":"a sync is already running"}`.

### Get sync status

```http
GET /api/v1/sync
```

Returns the active sync or most recently completed sync. Returns `204 No
Content` if no sync has been created.

Successful instance snapshots are replaced atomically. If an instance fails,
its previous snapshot remains available and the overall run is marked
`partial` or `failed`.

### Start a playback sync

```http
POST /api/v1/playback/sync
```

Starts every idle playback source. Returns `202 Accepted` if any started
and `409 Conflict` if all were already running.

### Get playback sync status

```http
GET /api/v1/playback/sync
```

Returns the active or most recent playback sync, including matched and
unmatched history-row counts. Returns `204 No Content` before the first run.
When multiple sources have runs, both routes include a `sources` array with
each source’s active or latest run. These routes are absent when no playback
sources are configured.

Playback snapshots are replaced atomically. Source, parsing, and persistence
failures preserve the last successful snapshot. A run is `partial` when some
relevant history cannot be matched to content, and
`failed` when relevant history exists but none of it can be matched.

### Refetch results and calculation requests

- `GET /api/v1/refetch` returns score summaries keyed by catalog ID, such as
  `movie:550`. Each summary includes the score, UTC timestamp, coverage, and
  number of targets with a recorded failure.
- `GET /api/v1/refetch/{kind}/{id}` returns the summary, queued target count,
  and the owned children with their source evidence and last failure. Use
  `movie`, `series`, or `artist` and the corresponding TMDB, TVDB, or
  MusicBrainz ID.
- `POST /api/v1/refetch/{kind}/{id}` queues the owned targets for calculation
  and returns `202 Accepted` with their count as `queued`. It returns
  `404 Not Found` when the item has no owned targets.
- `GET /api/v1/refetch/activity` returns queue counts, current progress,
  the oldest score, and the next eligible search time.

These endpoints return `204 No Content` when Refetch is disabled. A JSON
score of `null` means coverage is incomplete. A JSON score of `0` means a
completed calculation produced no positive evidence.

## Development

All shell commands on this machine must be run through RTK:

```sh
cargo fix --allow-dirty --allow-staged
cargo fmt
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
```

Database migrations are embedded from `migrations/` and applied at startup.
Add a new migration instead of modifying a migration that has shipped.

### Frontend

The frontend lives in `web/` (Vite + React + TypeScript). For a production
build, compile it before the binary so the assets are embedded:

```sh
npm --prefix web install
npm --prefix web run build
cargo build --release
```

For frontend development, run the API and the Vite dev server in separate
terminals. The dev server proxies `/api` to the backend, so no CORS
configuration is needed:

```sh
cargo run                 # API on 127.0.0.1:3000
npm --prefix web run dev      # UI on http://localhost:5173
```

Frontend checks (kept separate from the Rust gates so the Rust build needs no
Node toolchain):

```sh
npm --prefix web run typecheck
npm --prefix web run test
```
