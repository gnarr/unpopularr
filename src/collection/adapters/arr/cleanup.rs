use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{ArrClient, Instance, InstanceKind, endpoint};

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preview {
    instance: String,
    tvdb_id: i64,
    pub(crate) series_id: i64,
    season: i64,
    file_ids: Vec<i64>,
    size_bytes: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Episode {
    id: i64,
    series_id: i64,
    season_number: i64,
    monitored: bool,
    episode_file_id: i64,
    episode_file: Option<File>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    id: i64,
    series_id: i64,
    season_number: i64,
    size: u64,
}

pub(crate) struct Cleanup {
    pub preview: Preview,
    series: Value,
    season_index: usize,
    monitored_episodes: Vec<i64>,
}

impl ArrClient {
    pub(crate) async fn delete_item(&self, instance: &Instance, id: &str) -> Result<()> {
        let (path, filter, field) = match instance.kind {
            InstanceKind::Sonarr => ("api/v3/series", "tvdbId", "tvdbId"),
            InstanceKind::Radarr => ("api/v3/movie", "tmdbId", "tmdbId"),
            InstanceKind::Lidarr => ("api/v1/artist", "mbId", "foreignArtistId"),
        };
        let [item]: [Value; 1] = self.get(instance, path, &[(filter, id)]).await?;
        match instance.kind {
            InstanceKind::Lidarr => ensure!(
                item[field]
                    .as_str()
                    .is_some_and(|value| value.eq_ignore_ascii_case(id))
            ),
            _ => {
                let external_id = id.parse::<i64>()?;
                ensure!(external_id > 0 && item[field] == external_id);
            }
        }
        let local_id = item["id"]
            .as_u64()
            .filter(|id| *id > 0)
            .context("Missing local ID")?;
        self.write(
            instance,
            Method::DELETE,
            &format!("{path}/{local_id}?deleteFiles=true"),
            None,
        )
        .await
    }

    pub(crate) async fn plan_cleanup(
        &self,
        instance: &Instance,
        tvdb_id: i64,
        season: i64,
    ) -> Result<Cleanup> {
        let [series]: [Value; 1] = self
            .get(
                instance,
                "api/v3/series",
                &[("tvdbId", &tvdb_id.to_string())],
            )
            .await?;
        ensure!(series["tvdbId"] == tvdb_id);
        let series_id = series["id"].as_i64().context("Missing series ID")?;
        ensure!(series_id > 0);
        let seasons = series["seasons"].as_array().context("Missing seasons")?;
        let season_index = seasons
            .iter()
            .position(|s| s["seasonNumber"] == season)
            .context("Missing season")?;
        ensure!(seasons[season_index]["monitored"].is_boolean());

        let episodes: Vec<Episode> = self
            .get(
                instance,
                "api/v3/episode",
                &[
                    ("seriesId", &series_id.to_string()),
                    ("includeEpisodeFile", "true"),
                ],
            )
            .await?;
        let mut files = BTreeMap::new();
        let mut monitored_episodes = Vec::new();
        for episode in &episodes {
            ensure!(episode.series_id == series_id && episode.id > 0);
            if episode.season_number != season {
                continue;
            }
            if episode.monitored {
                monitored_episodes.push(episode.id);
            }
            if episode.episode_file_id == 0 && episode.episode_file.is_none() {
                continue;
            }
            let file = episode
                .episode_file
                .as_ref()
                .context("Missing file details")?;
            ensure!(
                file.id > 0
                    && file.id == episode.episode_file_id
                    && file.series_id == series_id
                    && file.season_number == season
            );
            files.insert(file.id, file.size);
        }
        // Multi-episode files must be counted once and belong exclusively to this season.
        ensure!(
            !files.is_empty()
                && episodes
                    .iter()
                    .all(|e| e.season_number == season || !files.contains_key(&e.episode_file_id))
        );
        Ok(Cleanup {
            preview: Preview {
                instance: instance.id.clone(),
                tvdb_id,
                series_id,
                season,
                size_bytes: files.values().sum(),
                file_ids: files.into_keys().collect(),
            },
            series,
            season_index,
            monitored_episodes,
        })
    }

    async fn write(
        &self,
        instance: &Instance,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<()> {
        let mut request = self
            .client
            .request(method, endpoint(&instance.base_url, path)?)
            .header("X-Api-Key", &instance.api_key);
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await?;
        ensure!(
            response.status().is_success()
                && !response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|value| value.as_bytes().split(|byte| *byte == b';').next())
                    .is_some_and(|media_type| media_type
                        .trim_ascii()
                        .eq_ignore_ascii_case(b"text/html")),
            "{} returned {}",
            instance.kind,
            response.status()
        );
        Ok(())
    }

    pub(crate) async fn apply_cleanup(&self, instance: &Instance, mut plan: Cleanup) -> Result<()> {
        let monitored = &mut plan.series["seasons"][plan.season_index]["monitored"];
        if *monitored == true {
            *monitored = json!(false);
            self.write(
                instance,
                Method::PUT,
                &format!("api/v3/series/{}", plan.preview.series_id),
                Some(&plan.series),
            )
            .await?;
        } else if !plan.monitored_episodes.is_empty() {
            // Sonarr only propagates a season flag to episodes when the flag changes.
            self.write(
                instance,
                Method::PUT,
                "api/v3/episode/monitor",
                Some(&json!({"episodeIds":plan.monitored_episodes,"monitored":false})),
            )
            .await?;
        }
        self.write(
            instance,
            Method::DELETE,
            "api/v3/episodefile/bulk",
            Some(&json!({"episodeFileIds":plan.preview.file_ids})),
        )
        .await
    }
}
