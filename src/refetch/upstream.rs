mod indexers;
#[cfg(test)]
mod tests;

use std::{collections::BTreeMap, fmt, time::Duration};

use chrono::{DateTime, Utc};
use reqwest::{Client, StatusCode, header::RETRY_AFTER, redirect::Policy};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use url::Url;

use super::Release;
use crate::{
    config::RefetchConfig,
    instances::{Instance, InstanceKind},
};
use indexers::{ArrIndexer, Metadata, Protocol};

pub const SEARCH_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Search {
    Movie(i64),
    Season { series: i64, season: i64 },
    Episode(i64),
    Album(i64),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SearchRelease {
    pub release: Release,
    pub episodes: Vec<i64>,
    pub full_season: bool,
}

#[derive(Debug)]
pub struct SearchError {
    pub message: String,
    pub retry_at: Option<DateTime<Utc>>,
    pub(super) global_backoff: bool,
}

impl SearchError {
    pub(super) fn timed_out() -> Self {
        Self {
            global_backoff: true,
            ..Self::new("Upstream request timed out")
        }
    }

    pub(super) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retry_at: None,
            global_backoff: false,
        }
    }
}

impl fmt::Display for SearchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for SearchError {}

pub struct SearchClient {
    http: Client,
    metadata: Metadata,
}

impl SearchClient {
    pub fn new(config: &RefetchConfig) -> anyhow::Result<Self> {
        Ok(Self {
            http: Client::builder()
                .timeout(Duration::from_secs(30))
                .redirect(Policy::none())
                .retry(reqwest::retry::never())
                .user_agent(concat!("unpopularr/", env!("CARGO_PKG_VERSION")))
                .build()?,
            metadata: Metadata::new(config),
        })
    }

    pub async fn refresh_metadata(&mut self) {
        self.metadata.refresh(&self.http).await;
    }

    pub async fn resolve(&self, instance: &Instance, foreign_id: &str) -> Result<i64, SearchError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Item {
            id: i64,
            tmdb_id: Option<i64>,
            tvdb_id: Option<i64>,
            foreign_album_id: Option<String>,
        }

        let (endpoint, field) = match instance.kind {
            InstanceKind::Radarr => ("movie", "tmdbId"),
            InstanceKind::Sonarr => ("series", "tvdbId"),
            InstanceKind::Lidarr => ("album", "foreignAlbumId"),
        };
        let items: Vec<Item> = self.arr(instance, endpoint, &[(field, foreign_id)]).await?;
        let mut ids = items
            .into_iter()
            .filter(|item| {
                item.id > 0
                    && match instance.kind {
                        InstanceKind::Radarr => foreign_id
                            .parse::<i64>()
                            .ok()
                            .is_some_and(|id| item.tmdb_id == Some(id)),
                        InstanceKind::Sonarr => foreign_id
                            .parse::<i64>()
                            .ok()
                            .is_some_and(|id| item.tvdb_id == Some(id)),
                        InstanceKind::Lidarr => item
                            .foreign_album_id
                            .as_ref()
                            .is_some_and(|id| id.eq_ignore_ascii_case(foreign_id)),
                    }
            })
            .map(|item| item.id);
        match (ids.next(), ids.next()) {
            (Some(id), None) => Ok(id),
            _ => Err(SearchError::new(
                "Library item is missing or ambiguous upstream",
            )),
        }
    }

    pub async fn episode_ids(
        &self,
        instance: &Instance,
        series: i64,
        season: i64,
    ) -> Result<BTreeMap<i64, i64>, SearchError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Episode {
            id: i64,
            series_id: i64,
            season_number: i64,
            episode_number: i64,
        }
        let episodes: Vec<Episode> = self
            .arr(instance, "episode", &[("seriesId", &series.to_string())])
            .await?;
        let mut ids = BTreeMap::new();
        for episode in episodes
            .into_iter()
            .filter(|item| item.series_id == series && item.season_number == season && item.id > 0)
        {
            if ids.insert(episode.episode_number, episode.id).is_some() {
                return Err(SearchError::new("Episode numbering is ambiguous upstream"));
            }
        }
        Ok(ids)
    }

    pub async fn search(
        &self,
        instance: &Instance,
        search: Search,
    ) -> Result<Vec<SearchRelease>, SearchError> {
        let query = match (instance.kind, search) {
            (InstanceKind::Radarr, Search::Movie(id)) if id > 0 => {
                vec![("movieId", id.to_string())]
            }
            (InstanceKind::Lidarr, Search::Album(id)) if id > 0 => {
                vec![("albumId", id.to_string())]
            }
            (InstanceKind::Sonarr, Search::Episode(id)) if id > 0 => {
                vec![("episodeId", id.to_string())]
            }
            (InstanceKind::Sonarr, Search::Season { series, season })
                if series > 0 && season >= 0 =>
            {
                vec![
                    ("seriesId", series.to_string()),
                    ("seasonNumber", season.to_string()),
                ]
            }
            _ => {
                return Err(SearchError::new(
                    "Search does not match the configured instance",
                ));
            }
        };
        let query: Vec<_> = query
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let indexers: Vec<ArrIndexer> = self.arr(instance, "indexer", &[]).await?;
        self.check_health(instance).await?;
        let path = format!("{}/release", api_base(instance.kind));
        let releases: Vec<ArrRelease> = get(
            &self.http,
            &instance.base_url,
            &instance.api_key,
            &path,
            &query,
            SEARCH_TIMEOUT,
        )
        .await?;
        self.check_health(instance).await?;
        if releases.iter().any(|release| {
            release.rejections.iter().any(|reason| {
                reason == "Unexpected error processing release"
                    || reason.split_once("Specification:").is_some()
            })
        }) {
            return Err(SearchError::new("Upstream could not evaluate all releases"));
        }
        Ok(releases
            .into_iter()
            .filter_map(|release| release.suitable(&instance.id, search, &indexers, &self.metadata))
            .collect())
    }

    async fn check_health(&self, instance: &Instance) -> Result<(), SearchError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Health {
            source: String,
            wiki_url: Option<String>,
        }
        let health: Vec<Health> = self.arr(instance, "health", &[]).await?;
        if health.iter().any(|check| {
            matches!(
                check.source.as_str(),
                "IndexerStatusCheck" | "IndexerLongTermStatusCheck"
            ) || (check.source == "IndexerSearchCheck"
                && check.wiki_url.as_deref().is_some_and(|url| {
                    url.ends_with("#no-indexers-available-with-interactive-search-enabled")
                }))
        }) {
            return Err(SearchError::new(
                "Upstream reports unavailable interactive indexers",
            ));
        }
        Ok(())
    }

    async fn arr<T: DeserializeOwned>(
        &self,
        instance: &Instance,
        endpoint: &str,
        query: &[(&str, &str)],
    ) -> Result<T, SearchError> {
        let path = format!("{}/{endpoint}", api_base(instance.kind));
        get(
            &self.http,
            &instance.base_url,
            &instance.api_key,
            &path,
            query,
            Duration::from_secs(30),
        )
        .await
    }
}

fn api_base(kind: InstanceKind) -> &'static str {
    match kind {
        InstanceKind::Radarr | InstanceKind::Sonarr => "api/v3",
        InstanceKind::Lidarr => "api/v1",
    }
}

async fn get<T: DeserializeOwned>(
    client: &Client,
    base: &Url,
    key: &str,
    path: &str,
    query: &[(&str, &str)],
    timeout: Duration,
) -> Result<T, SearchError> {
    let url = base
        .join(path)
        .map_err(|_| SearchError::new("Invalid upstream API address"))?;
    let response = client
        .get(url)
        .header("X-Api-Key", key)
        .query(query)
        .timeout(timeout)
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() {
                SearchError::timed_out()
            } else {
                SearchError::new("Upstream request failed")
            }
        })?;
    let status = response.status();
    if status != StatusCode::OK {
        let retry_at = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(retry_after);
        return Err(SearchError {
            message: format!("Upstream returned HTTP {}", status.as_u16()),
            retry_at: (status == StatusCode::TOO_MANY_REQUESTS
                || status == StatusCode::SERVICE_UNAVAILABLE)
                .then_some(retry_at)
                .flatten(),
            global_backoff: status == StatusCode::TOO_MANY_REQUESTS,
        });
    }
    response
        .json()
        .await
        .map_err(|_| SearchError::new("Invalid upstream API response"))
}

fn retry_after(value: &str) -> Option<DateTime<Utc>> {
    if let Ok(seconds) = value.trim().parse::<i64>() {
        return Utc::now().checked_add_signed(chrono::TimeDelta::try_seconds(seconds.max(0))?);
    }
    DateTime::parse_from_rfc2822(value)
        .ok()
        .map(|date| date.with_timezone(&Utc))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArrRelease {
    title: String,
    indexer: String,
    indexer_id: i64,
    protocol: Protocol,
    rejections: Vec<String>,
    approved: Option<bool>,
    download_allowed: Option<bool>,
    seeders: Option<i64>,
    info_hash: Option<String>,
    magnet_url: Option<String>,
    guid: Option<String>,
    season_number: Option<i64>,
    mapped_season_number: Option<i64>,
    season_numbers: Option<Vec<i64>>,
    #[serde(default)]
    mapped_episode_info: Option<Vec<EpisodeMatch>>,
    full_season: Option<bool>,
    mapped_movie_id: Option<i64>,
    mapped_series_id: Option<i64>,
    album_id: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EpisodeMatch {
    id: i64,
    season_number: i64,
    episode_number: i64,
}

impl ArrRelease {
    fn suitable(
        self,
        instance_id: &str,
        search: Search,
        indexers: &[ArrIndexer],
        metadata: &Metadata,
    ) -> Option<SearchRelease> {
        if self.download_allowed == Some(false)
            || (self.approved == Some(false) && self.rejections.is_empty())
            || !self
                .rejections
                .iter()
                .all(|reason| existing_file_rejection(reason))
        {
            return None;
        }
        let mapped = self.mapped_episode_info.as_deref().unwrap_or_default();
        let (episodes, full_season) = match search {
            Search::Movie(id) if self.mapped_movie_id == Some(id) => (Vec::new(), false),
            Search::Album(id) if self.album_id.is_none_or(|album| album == id) => {
                (Vec::new(), false)
            }
            Search::Season { series, season } if self.mapped_series_id == Some(series) => {
                let episodes = mapped
                    .iter()
                    .filter(|item| item.season_number == season)
                    .map(|item| item.episode_number)
                    .collect();
                let season_matches = self.mapped_season_number.or(self.season_number)
                    == Some(season)
                    && self
                        .season_numbers
                        .as_ref()
                        .is_none_or(|numbers| numbers.len() <= 1);
                (episodes, self.full_season == Some(true) && season_matches)
            }
            Search::Episode(id) if mapped.iter().any(|item| item.id == id) => (Vec::new(), false),
            _ => return None,
        };
        let (source, source_id) =
            metadata.classify(instance_id, indexers, self.indexer_id, self.protocol)?;
        let mut payload_ids = Vec::new();
        let title: String = self
            .title
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        if !title.is_empty() {
            payload_ids.push(format!("title:{title}"));
        }
        if let Some(hash) = self.swarm_hash() {
            payload_ids.push(format!("swarm:{hash}"));
        }
        if let Some(guid) = self.guid.as_deref().filter(|guid| !guid.trim().is_empty()) {
            use std::hash::{DefaultHasher, Hasher};
            // Some indexers put credentials in the GUID URL.
            let mut hasher = DefaultHasher::new();
            hasher.write(guid.as_bytes());
            payload_ids.push(format!("guid:{:016x}", hasher.finish()));
        }
        Some(SearchRelease {
            release: Release {
                source,
                source_id,
                indexer: self.indexer,
                seeders: self.seeders,
                payload_ids,
            },
            episodes,
            full_season,
        })
    }

    fn swarm_hash(&self) -> Option<String> {
        self.info_hash
            .as_deref()
            .and_then(normalize_swarm_hash)
            .or_else(|| {
                let magnet = Url::parse(self.magnet_url.as_deref()?).ok()?;
                (magnet.scheme() == "magnet").then_some(())?;
                magnet.query_pairs().find_map(|(name, value)| {
                    (name == "xt").then_some(())?;
                    normalize_swarm_hash(
                        value
                            .strip_prefix("urn:btih:")
                            .or_else(|| value.strip_prefix("urn:btmh:1220"))?,
                    )
                })
            })
    }
}

fn normalize_swarm_hash(hash: &str) -> Option<String> {
    use std::fmt::Write;
    if matches!(hash.len(), 40 | 64) && hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Some(hash.to_ascii_lowercase());
    }
    if hash.len() != 32 {
        return None;
    }
    let mut hex = String::with_capacity(40);
    let (chunks, _) = hash.as_bytes().as_chunks::<8>();
    for chunk in chunks {
        let bits = chunk.iter().try_fold(0_u64, |bits, byte| {
            let digit = match byte.to_ascii_uppercase() {
                letter @ b'A'..=b'Z' => letter - b'A',
                digit @ b'2'..=b'7' => digit - b'2' + 26,
                _ => return None,
            };
            Some((bits << 5) | u64::from(digit))
        })?;
        write!(&mut hex, "{bits:010x}").ok()?;
    }
    Some(hex)
}

fn existing_file_rejection(reason: &str) -> bool {
    [
        "Existing file on disk is of equal or higher preference:",
        "Existing files on disk is of equal or higher preference:",
        "Existing file on disk meets cutoff:",
        "Existing file on disk meets quality cutoff:",
        "Existing file on disk meets Custom Format cutoff:",
        "Existing file on disk is of equal or higher revision:",
        "Existing file on disk has a equal or higher Custom Format score:",
        "Existing file on disk has Custom Format score within Custom Format score increment:",
        "Existing file meets cutoff:",
        "Existing files meets cutoff:",
        "Existing file and the Quality profile does not allow upgrades",
        "Existing files and the Quality profile does not allow upgrades",
        "Existing file on disk is of equal or higher quality:",
        "Existing episode file on disk is of equal or higher preference:",
    ]
    .iter()
    .any(|prefix| reason.starts_with(prefix))
        || (reason.starts_with("Existing file on disk and Quality Profile '")
            && reason.ends_with("' does not allow upgrades"))
}
