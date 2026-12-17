use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};

use crate::{catalog::ContentItem, config::RefetchConfig, instances::Instance};

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    Movie,
    Season,
    Album,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) struct Target {
    pub id: String,
    pub parent: String,
    pub foreign_id: String,
    pub child: String,
    pub season: Option<i64>,
    pub kind: Kind,
    pub instances: BTreeMap<String, Owned>,
}

#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub(super) struct Owned {
    pub file_count: i64,
    pub episodes: BTreeSet<i64>,
}

impl Target {
    pub fn key(&self, configuration: u64) -> String {
        let mut hasher = DefaultHasher::new();
        self.hash(&mut hasher);
        configuration.hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    }

    pub fn units(&self) -> usize {
        if self.season.is_none() {
            return 1;
        }
        self.instances
            .values()
            .flat_map(|owned| &owned.episodes)
            .collect::<BTreeSet<_>>()
            .len()
    }
}

pub(super) fn configuration_key(config: &RefetchConfig, instances: &[Instance]) -> u64 {
    let mut hasher = DefaultHasher::new();
    // Bump when persisted evidence or suitability semantics change.
    1.hash(&mut hasher);
    let arr = instances
        .iter()
        .map(|instance| (&instance.id, (instance.kind.as_str(), &instance.base_url)))
        .collect::<BTreeMap<_, _>>();
    arr.hash(&mut hasher);
    config.usenet_groups.hash(&mut hasher);
    config
        .prowlarr
        .iter()
        .map(|feed| (&feed.id, &feed.base_url))
        .collect::<BTreeMap<_, _>>()
        .hash(&mut hasher);
    hasher.finish()
}

#[derive(FromRow)]
struct Ownership {
    kind: String,
    parent: String,
    child: String,
    instance_id: String,
    season: Option<i64>,
    episode: Option<i64>,
    file_count: i64,
}

pub(super) async fn targets(
    pool: &SqlitePool,
    parent: Option<&str>,
) -> Result<BTreeMap<String, Target>> {
    let rows = sqlx::query_as::<_, Ownership>(
        r#"
        SELECT 'movie' AS kind, 'movie:' || tmdb_id AS parent, CAST(tmdb_id AS TEXT) AS child,
               instance_id, NULL AS season, NULL AS episode, file_count
        FROM movie_snapshots WHERE file_count > 0 AND (?1 IS NULL OR 'movie:' || tmdb_id = ?1)
        UNION ALL
        SELECT 'album', 'artist:' || artist_musicbrainz_id, album_musicbrainz_id,
               instance_id, NULL, NULL, file_count
        FROM artist_album_snapshots
        WHERE file_count > 0 AND (?1 IS NULL OR 'artist:' || artist_musicbrainz_id = ?1)
        UNION ALL
        SELECT 'season', 'series:' || tvdb_id, CAST(season_number AS TEXT),
               instance_id, season_number, NULL, file_count
        FROM series_season_snapshots
        WHERE file_count > 0 AND (?1 IS NULL OR 'series:' || tvdb_id = ?1)
        UNION ALL
        SELECT 'season', 'series:' || tvdb_id, CAST(season_number AS TEXT),
               instance_id, season_number, episode_number, 0
        FROM series_episode_snapshots
        WHERE has_file = 1 AND (?1 IS NULL OR 'series:' || tvdb_id = ?1)
        "#,
    )
    .bind(parent)
    .fetch_all(pool)
    .await?;
    let mut targets = BTreeMap::new();
    for row in rows {
        let (kind, id, foreign_id) = match row.kind.as_str() {
            "movie" => (Kind::Movie, row.parent.clone(), row.child.clone()),
            "album" => (
                Kind::Album,
                format!("{}:{}", row.parent, row.child),
                row.child.clone(),
            ),
            _ => (
                Kind::Season,
                format!("{}:{}", row.parent, row.child),
                row.parent.trim_start_matches("series:").to_owned(),
            ),
        };
        let target = targets.entry(id.clone()).or_insert_with(|| Target {
            id,
            parent: row.parent,
            foreign_id,
            child: row.child,
            season: row.season,
            kind,
            instances: BTreeMap::new(),
        });
        let owned = target.instances.entry(row.instance_id).or_default();
        owned.file_count = owned.file_count.max(row.file_count);
        if let Some(episode) = row.episode {
            owned.episodes.insert(episode);
        }
    }
    Ok(targets)
}

pub(crate) fn reclaim(item: &mut ContentItem) -> (String, &mut Option<u8>) {
    match item {
        ContentItem::Movie {
            tmdb_id,
            reclaim_score,
            ..
        } => (format!("movie:{tmdb_id}"), reclaim_score),
        ContentItem::Series {
            tvdb_id,
            reclaim_score,
            ..
        } => (format!("series:{tvdb_id}"), reclaim_score),
        ContentItem::Artist {
            music_brainz_id,
            reclaim_score,
            ..
        } => (format!("artist:{music_brainz_id}"), reclaim_score),
    }
}
