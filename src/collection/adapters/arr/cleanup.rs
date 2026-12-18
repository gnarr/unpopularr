use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{ArrClient, Instance, endpoint};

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

    async fn write_sonarr(
        &self,
        instance: &Instance,
        method: Method,
        path: &str,
        body: &Value,
    ) -> Result<()> {
        let response = self
            .client
            .request(method, endpoint(&instance.base_url, path)?)
            .header("X-Api-Key", &instance.api_key)
            .json(body)
            .send()
            .await?;
        ensure!(
            response.status().is_success()
                && !response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .is_some_and(|value| value.as_bytes().starts_with(b"text/html")),
            "Sonarr returned {}",
            response.status()
        );
        Ok(())
    }

    pub(crate) async fn apply_cleanup(&self, instance: &Instance, mut plan: Cleanup) -> Result<()> {
        let monitored = &mut plan.series["seasons"][plan.season_index]["monitored"];
        if *monitored == true {
            *monitored = json!(false);
            self.write_sonarr(
                instance,
                Method::PUT,
                &format!("api/v3/series/{}", plan.preview.series_id),
                &plan.series,
            )
            .await?;
        } else if !plan.monitored_episodes.is_empty() {
            // Sonarr only propagates a season flag to episodes when the flag changes.
            self.write_sonarr(
                instance,
                Method::PUT,
                "api/v3/episode/monitor",
                &json!({"episodeIds":plan.monitored_episodes,"monitored":false}),
            )
            .await?;
        }
        self.write_sonarr(
            instance,
            Method::DELETE,
            "api/v3/episodefile/bulk",
            &json!({"episodeFileIds":plan.preview.file_ids}),
        )
        .await
    }
}
