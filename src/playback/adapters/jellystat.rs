use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use anyhow::{Result, ensure};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::{Client, RequestBuilder, redirect::Policy};
use serde::{Deserialize, de::DeserializeOwned};
use sqlx::SqlitePool;

use crate::playback::{
    ContentKey, PlaybackEvent, PlaybackSnapshot, PlaybackSource, PlaybackSourceClient,
};

pub struct JellystatClient {
    client: Client,
    pool: SqlitePool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Library {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Item {
    id: String,
    name: String,
    #[serde(rename = "Type")]
    kind: String,
    production_year: Option<i64>,
}

#[derive(Deserialize)]
struct Page {
    pages: usize,
    results: Vec<Session>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct User {
    user_id: UserField,
    user_name: Option<UserField>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum UserField {
    Text(String),
    Integer(i64),
}

impl UserField {
    fn into_string(self) -> String {
        match self {
            Self::Text(text) => text,
            Self::Integer(number) => number.to_string(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Session {
    id: String,
    now_playing_item_id: Option<String>,
    activity_date_inserted: Option<DateTime<Utc>>,
    playback_duration: Option<i64>,
    season_number: Option<i64>,
    episode_number: Option<i64>,
}

impl JellystatClient {
    pub fn new(pool: SqlitePool) -> Result<Self> {
        let client = Client::builder()
            .timeout(Duration::from_secs(60))
            .redirect(Policy::none())
            .build()?;
        Ok(Self { client, pool })
    }

    async fn request<T: DeserializeOwned>(
        source: &PlaybackSource,
        request: RequestBuilder,
    ) -> Result<T> {
        Ok(request
            .header("X-API-Token", &source.api_key)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }

    async fn items(&self, source: &PlaybackSource) -> Result<HashMap<String, ContentKey>> {
        // Jellystat stores server-local IDs. Only use an unambiguous catalog match.
        let rows = sqlx::query_as::<_, (String, String, i64, i64)>(
            r#"SELECT 'Movie', title, year, tmdb_id FROM movie_snapshots
               UNION ALL SELECT 'Series', title, year, tvdb_id FROM series_snapshots"#,
        )
        .fetch_all(&self.pool)
        .await?;
        let mut catalog = HashMap::new();
        for (kind, title, year, id) in rows {
            let key = if kind == "Movie" {
                ContentKey::Movie(id)
            } else {
                ContentKey::Series(id)
            };
            let entry = catalog
                .entry((kind, title.trim().to_lowercase(), year))
                .or_insert(Some(key.clone()));
            if entry.as_ref() != Some(&key) {
                *entry = None;
            }
        }
        let libraries: Vec<Library> = Self::request(
            source,
            self.client.get(source.base_url.join("api/getLibraries")?),
        )
        .await?;
        let mut items = HashMap::new();
        for library in libraries {
            let request = self
                .client
                .post(source.base_url.join("api/getLibraryItems")?)
                .json(&serde_json::json!({"libraryid": library.id}));
            let entries: Vec<Item> = Self::request(source, request).await?;
            for item in entries {
                if let Some(year) = item.production_year.filter(|year| *year > 0)
                    && let Some(Some(key)) =
                        catalog.get(&(item.kind, item.name.trim().to_lowercase(), year))
                {
                    items.insert(item.id, key.clone());
                }
            }
        }
        Ok(items)
    }
}

#[async_trait]
impl PlaybackSourceClient for JellystatClient {
    async fn collect(&self, source: &PlaybackSource) -> Result<PlaybackSnapshot> {
        let items = self.items(source).await?;
        let mut snapshot = PlaybackSnapshot::default();
        let mut seen = HashSet::new();
        // The grouped history endpoint can omit repeat plays for movies with no episode ID.
        let users: Vec<User> = Self::request(
            source,
            self.client
                .get(source.base_url.join("stats/getAllUserActivity")?),
        )
        .await?;
        let url = source.base_url.join("api/getUserHistory")?;
        for user in users {
            let user_id = user.user_id.into_string();
            let user_name = user.user_name.map(UserField::into_string);
            for page in 1.. {
                let request = self
                    .client
                    .post(url.clone())
                    .json(&serde_json::json!({"userid": user_id}))
                    .query(&[("page", page), ("size", 100)]);
                let history: Page = Self::request(source, request).await?;
                let previous = seen.len();
                for row in history.results {
                    if row.id.is_empty() {
                        snapshot.unmatched_history_rows += 1;
                        continue;
                    }
                    if !seen.insert(row.id.clone()) {
                        continue;
                    }
                    let key = row.now_playing_item_id.and_then(|id| items.get(&id));
                    let (Some(key), Some(played_at), Some(duration_seconds)) = (
                        key,
                        row.activity_date_inserted,
                        row.playback_duration.filter(|d| *d >= 0),
                    ) else {
                        snapshot.unmatched_history_rows += 1;
                        continue;
                    };
                    snapshot.events.push(PlaybackEvent {
                        key: key.clone(),
                        source_row_id: row.id,
                        played_at,
                        duration_seconds,
                        season_number: row.season_number,
                        episode_number: row.episode_number,
                        user_id: Some(user_id.clone()),
                        user_name: user_name.clone(),
                    });
                    snapshot.matched_history_rows += 1;
                }
                if page >= history.pages {
                    break;
                }
                ensure!(
                    seen.len() > previous,
                    "Jellystat history pagination stalled"
                );
            }
        }
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        database,
        playback::{
            PlaybackProvider, PlaybackRepository, PlaybackSyncTrigger,
            adapters::sqlite::SqlitePlaybackRepository,
        },
    };
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_json, header, method, path, query_param},
    };

    #[tokio::test]
    async fn imports_paged_sessions_without_overwriting_plex_or_counting_replays_twice()
    -> Result<()> {
        let pool = database::test_pool().await;
        sqlx::raw_sql("
            INSERT INTO instances(id,name,kind,config_order) VALUES ('r','Radarr','radarr',0),('s','Sonarr','sonarr',1);
            INSERT INTO movie_snapshots(instance_id,tmdb_id,title,year,size_on_disk_bytes,file_count)
            VALUES ('r',42,'Dune',2021,1,1),('r',43,'Dune',1984,1,1),('r',44,'Tie',1999,1,1),('r',45,'Tie',1999,1,1);
            INSERT INTO series_snapshots(instance_id,tvdb_id,title,year,size_on_disk_bytes,file_count)
            VALUES ('s',22,'Example',2020,1,1);
            INSERT INTO playback_sources(id,provider) VALUES ('plex','tautulli');
            INSERT INTO playback_snapshots VALUES ('plex','movie','42',1,30,'2024-01-01T00:00:00Z');
        ").execute(&pool).await?;
        let server = MockServer::start().await;
        let source = PlaybackSource {
            id: "emby".into(),
            provider: PlaybackProvider::Jellystat,
            base_url: format!("{}/js/", server.uri()).parse()?,
            api_key: "secret".into(),
        };
        let plex = PlaybackSource {
            id: "plex".into(),
            provider: PlaybackProvider::Tautulli,
            ..source.clone()
        };
        let repository = SqlitePlaybackRepository::new(pool.clone());
        repository.reconcile_sources(&[&plex, &source]).await?;
        for (route, body) in [
            ("api/getLibraries", json!([{"Id":"lib"}])),
            (
                "stats/getAllUserActivity",
                json!([{"UserId":"0007","UserName":"Sam"},{"UserId":7,"UserName":2024}]),
            ),
        ] {
            Mock::given(method("GET"))
                .and(path(format!("/js/{route}")))
                .and(header("x-api-token", "secret"))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(&server)
                .await;
        }
        Mock::given(method("POST"))
            .and(path("/js/api/getLibraryItems"))
            .and(header("x-api-token", "secret"))
            .and(body_json(json!({"libraryid":"lib"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([
                {"Id":"01","Name":"DUNE","Type":"Movie","ProductionYear":2021},
                {"Id":"02","Name":"Example","Type":"Series","ProductionYear":2020},
                {"Id":"03","Name":"Tie","Type":"Movie","ProductionYear":1999}
            ])))
            .mount(&server)
            .await;
        let session = |id: &str, item: &str| json!({"Id":id,"NowPlayingItemId":item,"ActivityDateInserted":"2025-02-01T00:00:00Z","PlaybackDuration":60});
        let mut episode = session("episode", "02");
        episode["SeasonNumber"] = json!(1);
        episode["EpisodeNumber"] = json!(2);
        for (page, rows) in [
            ("1", vec![session("001", "01"), session("1", "01")]),
            ("2", vec![session("1", "01"), episode, session("tie", "03")]),
        ] {
            Mock::given(method("POST"))
                .and(path("/js/api/getUserHistory"))
                .and(header("x-api-token", "secret"))
                .and(query_param("page", page))
                .and(body_json(json!({"userid":"0007"})))
                .respond_with(
                    ResponseTemplate::new(200).set_body_json(json!({"pages":2,"results":rows})),
                )
                .mount(&server)
                .await;
        }
        Mock::given(method("POST"))
            .and(path("/js/api/getUserHistory"))
            .and(body_json(json!({"userid":"7"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "pages": 1, "results": [session("numeric","02")]
            })))
            .mount(&server)
            .await;
        let client = JellystatClient::new(pool.clone())?;
        for _ in 0..2 {
            let snapshot = client.collect(&source).await?;
            assert_eq!(snapshot.matched_history_rows, 4);
            assert_eq!(snapshot.events[3].user_id.as_deref(), Some("7"));
            assert_eq!(snapshot.events[3].user_name.as_deref(), Some("2024"));
            assert_eq!(snapshot.unmatched_history_rows, 1);
            assert_eq!(snapshot.events[0].user_id.as_deref(), Some("0007"));
            let episode = &snapshot.events[2];
            assert_eq!(episode.key, ContentKey::Series(22));
            assert_eq!(
                (episode.season_number, episode.episode_number),
                (Some(1), Some(2))
            );
            let run = repository
                .create_sync_run(&source, PlaybackSyncTrigger::Manual, Utc::now())
                .await?;
            repository
                .store_events(run.id, &source, &snapshot, snapshot.status(), Utc::now())
                .await?;
        }
        let totals = sqlx::query_as::<_, (i64, i64)>(
            "SELECT play_count,play_duration_seconds FROM combined_playback WHERE content_type='movie' AND content_id='42'",
        );
        assert_eq!(totals.fetch_one(&pool).await?, (3, 150));
        repository.reconcile_sources(&[&plex]).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT play_duration_seconds FROM combined_playback")
                .fetch_one(&pool)
                .await?,
            30
        );
        Ok(())
    }
}
