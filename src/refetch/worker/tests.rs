use serde_json::json;
use sqlx::SqlitePool;
use url::Url;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path, query_param},
};

use super::*;
use crate::{
    catalog::adapters::sqlite::SqliteCatalogRepository, database::test_pool,
    instances::InstanceKind,
};

fn config() -> RefetchConfig {
    RefetchConfig {
        search_interval: Duration::from_secs(300),
        retry_interval: Duration::from_secs(3600),
        metadata_interval: Duration::from_secs(21600),
        prowlarr: Vec::new(),
        usenet_groups: Default::default(),
    }
}

async fn seeded(kind: &str) -> SqlitePool {
    let pool = test_pool().await;
    sqlx::query("INSERT INTO instances(id,name,kind,config_order,last_successful_sync_at) VALUES ('arr','Arr',?1,0,'2026-01-01T00:00:00Z')")
        .bind(kind).execute(&pool).await.expect("seed instance");
    pool
}

async fn clear_cooldown(pool: &SqlitePool) {
    sqlx::query("UPDATE refetch_scheduler SET next_search_at = 0, last_reserved_at = NULL")
        .execute(pool)
        .await
        .expect("advance scheduler clock");
}

#[tokio::test]
async fn prioritizes_unrated_then_oldest_and_keeps_scores_after_failure() {
    let pool = seeded("radarr").await;
    sqlx::query("INSERT INTO movie_snapshots(instance_id,tmdb_id,title,year,size_on_disk_bytes,file_count) VALUES ('arr',1,'One',2020,10,1),('arr',2,'Two',2020,10,1),('arr',3,'Three',2020,10,1),('arr',4,'Unowned',2020,0,0)")
        .execute(&pool).await.expect("seed movies");
    let repository = RefetchRepository::new(pool.clone(), &config(), &[]);
    let targets = repository.targets(None).await.expect("targets");
    assert_eq!(targets.len(), 3);
    let priorities = BTreeMap::from([("movie:2".into(), Some(80)), ("movie:1".into(), Some(80))]);
    let first = repository
        .choose(&targets, &priorities, 10)
        .await
        .expect("select");
    assert_eq!(first.as_deref(), Some("movie:1"));

    for (number, timestamp) in [(1, 200), (2, 100), (3, 300)] {
        let target = &targets[&format!("movie:{number}")];
        let job = Job::new(target, repository.coverage(target));
        let state = repository.scheduler().await.expect("scheduler");
        let generation = repository
            .reserve(&state, &job, 10, 1000)
            .await
            .expect("lease")
            .expect("available");
        assert!(
            repository
                .reserve(&state, &job, 10, 1000)
                .await
                .expect("conflict")
                .is_none()
        );
        repository
            .save_step(
                generation,
                &job,
                0,
                Some(&[Sample {
                    episode: None,
                    instance_id: "arr".into(),
                    scored_at: DateTime::from_timestamp_millis(timestamp).expect("time"),
                    result: calculate(&[]),
                }]),
            )
            .await
            .expect("save");
        clear_cooldown(&pool).await;
    }
    assert_eq!(
        repository
            .choose(&targets, &priorities, 10)
            .await
            .expect("oldest")
            .as_deref(),
        Some("movie:2")
    );
    let target = &targets["movie:2"];
    let job = Job::new(target, repository.coverage(target));
    assert_eq!(repository.enqueue("movie:2").await.expect("queue"), 1);
    let before =
        serde_json::to_value(repository.details("movie:2").await.expect("details")).expect("json");
    let state = repository.scheduler().await.expect("scheduler");
    let generation = repository
        .reserve(&state, &job, 10, 1000)
        .await
        .expect("lease")
        .expect("available");
    repository
        .fail(generation, &job, 15, 11, 3600, "Upstream failed")
        .await
        .expect("record failure");
    let after =
        serde_json::to_value(repository.details("movie:2").await.expect("details")).expect("json");
    assert_eq!(after["queued"], 0);
    assert_eq!(after["summary"]["score"], 0);
    assert_eq!(after["summary"]["scoredAt"], before["summary"]["scoredAt"]);
    assert_eq!(
        after["children"]["2"]["failure"]["message"],
        "Upstream failed"
    );
    assert_eq!(
        repository
            .choose(&targets, &priorities, 10)
            .await
            .expect("skip backoff")
            .as_deref(),
        Some("movie:1")
    );
    assert_eq!(repository.enqueue("movie:4").await.expect("unowned"), 0);
    assert_eq!(repository.enqueue("movie:3").await.expect("queue"), 1);
    assert_eq!(
        repository.enqueue("movie:3").await.expect("repeat queue"),
        1
    );
    assert_eq!(
        repository
            .enqueue("movie:2")
            .await
            .expect("queue in backoff"),
        1
    );
    assert_eq!(
        repository
            .choose(&targets, &priorities, 10)
            .await
            .expect("choose queued target")
            .as_deref(),
        Some("movie:3")
    );
    sqlx::query("UPDATE movie_snapshots SET file_count = 2 WHERE tmdb_id = 2")
        .execute(&pool)
        .await
        .expect("coverage change");
    let changed = serde_json::to_value(
        repository
            .details("movie:2")
            .await
            .expect("changed details"),
    )
    .expect("json");
    assert!(changed["summary"]["score"].is_null());
    assert!(changed["children"]["2"]["failure"].is_null());
}

#[tokio::test]
async fn target_with_upstream_backoff_yields_to_other_work_after_global_cooldown() {
    for status in [429, 503] {
        assert_target_yields_after_retry_after(status).await;
    }
}

async fn assert_target_yields_after_retry_after(status: u16) {
    let server = MockServer::start().await;
    for endpoint in ["indexer", "health"] {
        Mock::given(method("GET"))
            .and(path(format!("/api/v3/{endpoint}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/api/v3/movie"))
        .and(query_param("tmdbId", "10"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"id":99,"tmdbId":10}])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/release"))
        .and(query_param("movieId", "99"))
        .respond_with(ResponseTemplate::new(status).insert_header("Retry-After", "7200"))
        .expect(1)
        .mount(&server)
        .await;
    let pool = seeded("radarr").await;
    sqlx::query("INSERT INTO movie_snapshots(instance_id,tmdb_id,title,year,size_on_disk_bytes,file_count) VALUES ('arr',10,'First',2020,10,1),('arr',20,'Second',2020,10,1)")
        .execute(&pool).await.expect("seed targets");
    let instances = Arc::new(vec![Instance {
        id: "arr".into(),
        name: "Arr".into(),
        kind: InstanceKind::Radarr,
        base_url: Url::parse(&format!("{}/", server.uri())).expect("mock origin"),
        external_url: None,
        api_key: "secret".into(),
        allow_content_deletion: false,
        allow_season_deletion: false,
        config_order: 0,
    }]);
    let config = config();
    let repository = RefetchRepository::new(pool.clone(), &config, &instances);
    let catalog = CatalogService::new(Arc::new(SqliteCatalogRepository::new(pool)));
    let worker =
        RefetchWorker::new(repository.clone(), catalog, instances, &config).expect("worker");

    let earliest_allowed = after(Utc::now().timestamp_millis(), Duration::from_secs(7200));
    worker.tick().await.expect("record rate limit");
    worker.tick().await.expect("respect global cooldown");
    let scheduler = repository.scheduler().await.expect("scheduler");
    let ready_at = repository.ready_at(&scheduler);
    assert!(ready_at >= earliest_allowed);

    let targets = repository.targets(None).await.expect("targets");
    let priorities = BTreeMap::from([("movie:10".into(), Some(99)), ("movie:20".into(), Some(10))]);
    let choice = repository
        .choose(&targets, &priorities, ready_at)
        .await
        .expect("choose after cooldown");
    assert_eq!(choice.as_deref(), Some("movie:20"));
    let choice = repository
        .choose(
            &targets,
            &priorities,
            after(ready_at, config.search_interval),
        )
        .await
        .expect("choose after target retry");
    assert_eq!(choice.as_deref(), Some("movie:10"));
}

#[tokio::test]
async fn resumes_sonarr_fallback_after_restart_without_bypassing_global_cooldown() {
    let server = MockServer::start().await;
    for endpoint in ["indexer", "health"] {
        Mock::given(method("GET"))
            .and(path(format!("/api/v3/{endpoint}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/api/v3/series"))
        .and(query_param("tvdbId", "10"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"id":123,"tvdbId":10}])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/episode"))
        .and(query_param("seriesId", "123"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"id":41,"seriesId":123,"seasonNumber":1,"episodeNumber":1},
            {"id":42,"seriesId":123,"seasonNumber":1,"episodeNumber":2},
            {"id":43,"seriesId":123,"seasonNumber":1,"episodeNumber":3}
        ])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/api/v3/release")).and(query_param("seriesId", "123")).and(query_param("seasonNumber", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"title":"Show S01E01", "indexer":"NZBs", "indexerId":8, "protocol":"usenet", "rejections":[],
             "mappedSeriesId":123,"mappedEpisodeInfo":[{"id":41,"seasonNumber":1,"episodeNumber":1}]}
        ]))).expect(1).mount(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/v3/release"))
        .and(query_param("episodeId", "42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(1)
        .mount(&server)
        .await;

    let pool = seeded("sonarr").await;
    sqlx::raw_sql(
        "INSERT INTO series_snapshots(instance_id,tvdb_id,title,year,size_on_disk_bytes,file_count) VALUES ('arr',10,'Show',2020,10,2);
         INSERT INTO series_season_snapshots VALUES ('arr',10,1,2);
         INSERT INTO series_episode_snapshots(instance_id,tvdb_id,season_number,episode_number,title,has_file,size_on_disk_bytes)
             VALUES ('arr',10,1,1,'One',1,5),('arr',10,1,2,'Two',1,5),('arr',10,1,3,'Three',0,0);"
    ).execute(&pool).await.expect("seed series");
    let instances = Arc::new(vec![Instance {
        id: "arr".into(),
        kind: InstanceKind::Sonarr,
        name: "Arr".into(),
        allow_content_deletion: false,
        allow_season_deletion: false,
        config_order: 0,
        base_url: Url::parse(&format!("{}/", server.uri())).expect("mock URL"),
        api_key: "secret".into(),
        external_url: None,
    }]);
    let repository = RefetchRepository::new(pool.clone(), &config(), &instances);
    let make_worker = || {
        RefetchWorker::new(
            repository.clone(),
            CatalogService::new(Arc::new(SqliteCatalogRepository::new(pool.clone()))),
            Arc::clone(&instances),
            &config(),
        )
        .expect("worker")
    };

    assert_eq!(
        repository.enqueue("series:10").await.expect("queue series"),
        1
    );
    make_worker().tick().await.expect("season search");
    let pending = serde_json::to_value(repository.details("series:10").await.expect("details"))
        .expect("json");
    assert!(pending["summary"]["score"].is_null());
    assert_eq!(pending["queued"], 1);
    let restarted = make_worker();
    restarted.tick().await.expect("cooldown");
    let job = repository
        .scheduler()
        .await
        .expect("scheduler")
        .job()
        .expect("work")
        .expect("pending job");
    assert_eq!(job.completed_searches, 1);
    assert_eq!(job.fallback.len(), 1);
    let slower = RefetchConfig {
        search_interval: Duration::from_secs(900),
        ..config()
    };
    let slower_repository = RefetchRepository::new(pool.clone(), &slower, &instances);
    let state = repository.scheduler().await.expect("scheduler");
    assert!(slower_repository.ready_at(&state) > repository.ready_at(&state));

    clear_cooldown(&pool).await;
    restarted.tick().await.expect("fallback");
    let complete = serde_json::to_value(repository.details("series:10").await.expect("details"))
        .expect("json");
    assert_eq!(complete["summary"]["score"], 0);
    assert_eq!(complete["queued"], 0);
    assert_eq!(complete["children"]["1"]["summary"]["total"], 2);
    assert_eq!(complete["children"]["1"]["summary"]["covered"], 2);
    assert_eq!(complete["children"]["1"]["samples"][0]["score"], 67);
    assert_eq!(complete["children"]["1"]["samples"][1]["score"], 0);
    assert_eq!(
        complete["summary"]["scoredAt"],
        complete["children"]["1"]["samples"][0]["scoredAt"]
    );
}

#[tokio::test]
async fn artist_summary_requires_all_owned_albums_and_uses_oldest_timestamp() {
    let pool = seeded("lidarr").await;
    sqlx::raw_sql(
        "INSERT INTO artist_snapshots(instance_id,musicbrainz_id,name,size_on_disk_bytes,file_count)
             VALUES ('arr','artist','Artist',100,2),('arr','unowned','Unowned Artist',0,0);
         INSERT INTO artist_album_snapshots(instance_id,artist_musicbrainz_id,album_musicbrainz_id,file_count)
             VALUES ('arr','artist','a',1),('arr','artist','b',1);"
    ).execute(&pool).await.expect("seed albums");
    let repository = RefetchRepository::new(pool.clone(), &config(), &[]);
    let targets = repository.targets(None).await.expect("targets");
    assert_eq!(targets.len(), 2);
    assert_eq!(
        repository
            .enqueue("artist:artist")
            .await
            .expect("queue albums"),
        2
    );
    for (album, value, time) in [("a", 93, 1000), ("b", 50, 2000)] {
        let target = &targets[&format!("artist:artist:{album}")];
        let job = Job::new(target, repository.coverage(target));
        let state = repository.scheduler().await.expect("scheduler");
        let generation = repository
            .reserve(&state, &job, 10, 1000)
            .await
            .expect("lease")
            .expect("available");
        repository
            .save_step(
                generation,
                &job,
                0,
                Some(&[Sample {
                    episode: None,
                    instance_id: "arr".into(),
                    scored_at: DateTime::from_timestamp_millis(time).expect("time"),
                    result: super::super::Score {
                        score: value,
                        evidence: Vec::new(),
                    },
                }]),
            )
            .await
            .expect("save");
        clear_cooldown(&pool).await;
        if album == "a" {
            let partial =
                serde_json::to_value(repository.details("artist:artist").await.expect("details"))
                    .expect("json");
            assert!(partial["summary"]["score"].is_null());
            assert_eq!(partial["summary"]["covered"], 1);
        }
    }
    let overview =
        serde_json::to_value(repository.overview().await.expect("overview")).expect("json");
    assert_eq!(overview["items"]["artist:artist"]["score"], 50);
    assert_eq!(
        overview["items"]["artist:artist"]["scoredAt"],
        "1970-01-01T00:00:01Z"
    );
    assert!(overview["items"].get("artist:unowned").is_none());
}

#[tokio::test]
async fn persists_unfinished_multi_instance_movie_and_keeps_best_copy() {
    let server = MockServer::start().await;
    let pool = seeded("radarr").await;
    sqlx::raw_sql(
        "INSERT INTO instances(id,name,kind,config_order,last_successful_sync_at) VALUES ('second','Second','radarr',1,'2026-01-01T00:00:00Z');
         INSERT INTO movie_snapshots(instance_id,tmdb_id,title,year,size_on_disk_bytes,file_count)
             VALUES ('arr',10,'Movie',2020,10,1),('second',10,'Movie',2020,10,1);"
    ).execute(&pool).await.expect("seed both copies");
    let mut instances = Vec::new();
    for (instance_id, protocol) in [("arr", "torrent"), ("second", "usenet")] {
        let endpoint = |resource| format!("/{instance_id}/api/v3/{resource}");
        for resource in ["indexer", "health"] {
            Mock::given(method("GET"))
                .and(path(endpoint(resource)))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
                .mount(&server)
                .await;
        }
        Mock::given(method("GET"))
            .and(path(endpoint("movie")))
            .and(query_param("tmdbId", "10"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"id":99,"tmdbId":10}])))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(endpoint("release")))
            .and(query_param("movieId", "99"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([
                {"title":"Movie", "indexer":"Indexer", "indexerId":8, "protocol":protocol,
                 "seeders":50, "mappedMovieId":99, "approved":true, "rejections":[]}
            ])))
            .expect(1)
            .mount(&server)
            .await;
        instances.push(Instance {
            id: instance_id.into(),
            name: instance_id.into(),
            kind: InstanceKind::Radarr,
            base_url: Url::parse(&format!("{}/{instance_id}/", server.uri())).expect("mock URL"),
            external_url: None,
            api_key: "secret".into(),
            allow_content_deletion: false,
            allow_season_deletion: false,
            config_order: 0,
        });
    }

    let instances = Arc::new(instances);
    let repository = RefetchRepository::new(pool.clone(), &config(), &instances);
    let make_worker = || {
        RefetchWorker::new(
            repository.clone(),
            CatalogService::new(Arc::new(SqliteCatalogRepository::new(pool.clone()))),
            Arc::clone(&instances),
            &config(),
        )
        .expect("worker")
    };

    make_worker()
        .tick()
        .await
        .expect("persist unfinished movie");
    let job = repository
        .scheduler()
        .await
        .expect("scheduler")
        .job()
        .expect("round trip work")
        .expect("pending job");
    assert_eq!(job.completed_searches, 1);
    assert_eq!(job.best[&WHOLE_ITEM].result.score, 24);
    assert_eq!(job.best[&WHOLE_ITEM].episode, None);

    clear_cooldown(&pool).await;
    make_worker().tick().await.expect("finish movie");
    let details =
        serde_json::to_value(repository.details("movie:10").await.expect("details")).expect("json");
    assert_eq!(details["summary"]["score"], 67);
    assert_eq!(
        details["children"]["10"]["samples"][0]["instanceId"],
        "second"
    );
}
