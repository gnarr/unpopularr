use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use serde::{Deserialize, Serialize};
use tower_http::trace::TraceLayer;
use tracing::error;

use crate::{
    catalog::{CatalogService, adjusted_reclaim},
    collection::{StartSync, SyncService, SyncTrigger, adapters::arr::cleanup::Preview},
    instances::{Instance, InstanceKind},
    playback::{
        PlaybackService, PlaybackSyncRun, PlaybackSyncStatus, PlaybackSyncTrigger,
        StartPlaybackSync,
    },
    refetch::RefetchRepository,
    web_assets::spa_fallback,
};

#[derive(Clone)]
pub struct AppState {
    pub shutdown: tokio_util::sync::CancellationToken,
    pub catalog: CatalogService,
    pub sync: SyncService,
    pub playback: Vec<PlaybackService>,
    pub refetch: Option<RefetchRepository>,
    /// Configured instances, used to serve browser-facing deep-link URLs.
    pub instances: Arc<Vec<Instance>>,
}

pub fn router(state: AppState) -> Router {
    let playback_enabled = !state.playback.is_empty();
    let api = Router::new()
        .route(
            "/v1/version",
            get(|| async { Json(serde_json::json!({ "version": env!("CARGO_PKG_VERSION") })) }),
        )
        .route("/v1/content", get(all_content))
        .route(
            "/v1/content/{kind}/{id}",
            axum::routing::delete(delete_content),
        )
        .route("/v1/storage", get(storage))
        .route("/v1/instances", get(instances))
        .route("/v1/series/{tvdb_id}", get(series_details))
        .route(
            "/v1/series/{tvdb_id}/seasons/{season}",
            get(preview_cleanup).delete(delete_season),
        )
        .route("/v1/movies/{tmdb_id}", get(movie_details))
        .route("/v1/artists/{musicbrainz_id}", get(artist_details))
        .route("/v1/refetch", get(refetch_overview))
        .route("/v1/refetch/activity", get(refetch_activity))
        .route(
            "/v1/refetch/{kind}/{id}",
            get(refetch_details).post(enqueue_refetch),
        )
        .route("/v1/sync", get(sync_status).post(start_sync));
    let api = if playback_enabled {
        api.route(
            "/v1/playback/sync",
            get(playback_sync_status).post(start_playback_sync),
        )
    } else {
        api
    };
    // Unknown `/api/*` paths return a JSON 404 instead of falling through to the
    // SPA shell, so API clients never receive HTML.
    let api = api.fallback(api_not_found);

    Router::new()
        .nest("/api", api)
        .fallback(spa_fallback)
        .layer(TraceLayer::new_for_http())
        .with_state(Arc::new(state))
}

async fn api_not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(ErrorResponse { error: "not found" }),
    )
        .into_response()
}

async fn storage(State(state): State<Arc<AppState>>) -> Result<impl IntoResponse, StatusCode> {
    // Drop pending Arr requests and cache waiters before draining the old router.
    let (capacity, remaining) = state
        .shutdown
        .run_until_cancelled(state.sync.storage())
        .await
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(Json(serde_json::json!({
        "capacity": capacity,
        "refreshAfterMs": remaining.as_millis().max(1),
    })))
}

async fn all_content(State(state): State<Arc<AppState>>) -> Response {
    match state.catalog.all_content().await {
        Ok(mut content) => {
            if let Some(refetch) = &state.refetch {
                let overview = match refetch.overview().await {
                    Ok(overview) => overview,
                    Err(error) => return internal_error(error),
                };
                for item in &mut content {
                    let (parent, score) = crate::refetch::reclaim(item);
                    *score = score.map(|base| adjusted_reclaim(base, overview.score(&parent)));
                }
            }
            Json(content).into_response()
        }
        Err(error) => internal_error(error),
    }
}

async fn refetch_overview(State(state): State<Arc<AppState>>) -> Response {
    let Some(refetch) = &state.refetch else {
        return StatusCode::NO_CONTENT.into_response();
    };
    match refetch.overview().await {
        Ok(overview) => Json(overview).into_response(),
        Err(error) => internal_error(error),
    }
}

async fn refetch_activity(State(state): State<Arc<AppState>>) -> Response {
    let Some(refetch) = &state.refetch else {
        return StatusCode::NO_CONTENT.into_response();
    };
    match refetch.activity().await {
        Ok(activity) => Json(activity).into_response(),
        Err(error) => internal_error(error),
    }
}

async fn refetch_details(
    State(state): State<Arc<AppState>>,
    Path(item): Path<(String, String)>,
) -> Response {
    let Some(refetch) = &state.refetch else {
        return StatusCode::NO_CONTENT.into_response();
    };
    let Some(parent) = refetch_parent(item) else {
        return api_not_found().await;
    };
    match refetch.details(&parent).await {
        Ok(details) => Json(details).into_response(),
        Err(error) => internal_error(error),
    }
}

async fn enqueue_refetch(
    State(state): State<Arc<AppState>>,
    Path(item): Path<(String, String)>,
) -> Response {
    let Some(refetch) = &state.refetch else {
        return StatusCode::NO_CONTENT.into_response();
    };
    let Some(parent) = refetch_parent(item) else {
        return api_not_found().await;
    };
    match refetch.enqueue(&parent).await {
        Ok(0) => api_not_found().await,
        Ok(queued) => (
            StatusCode::ACCEPTED,
            Json(serde_json::json!({ "queued": queued })),
        )
            .into_response(),
        Err(error) => internal_error(error),
    }
}

fn refetch_parent((kind, id): (String, String)) -> Option<String> {
    matches!(kind.as_str(), "movie" | "series" | "artist")
        .then(|| format!("{kind}:{}", id.to_ascii_lowercase()))
}

/// Browser-facing metadata for one configured instance. The frontend joins
/// `external_url` with a per-item path to build deep links into the *arr web
/// UI. Deliberately excludes the API key.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InstanceLink {
    allow_content_deletion: bool,
    allow_season_deletion: bool,
    id: String,
    kind: InstanceKind,
    external_url: String,
}

async fn instances(State(state): State<Arc<AppState>>) -> Response {
    let links: Vec<InstanceLink> = state
        .instances
        .iter()
        .map(|instance| InstanceLink {
            allow_content_deletion: instance.allow_content_deletion,
            allow_season_deletion: instance.allow_season_deletion,
            id: instance.id.clone(),
            kind: instance.kind,
            external_url: instance.web_url_sanitized(),
        })
        .collect();
    Json(links).into_response()
}

async fn detail_response<T: Serialize>(
    state: &AppState,
    result: anyhow::Result<Option<T>>,
    parent: String,
    reclaim: impl FnOnce(&mut T) -> &mut Option<u8>,
) -> Response {
    let mut details = match result {
        Ok(Some(details)) => details,
        Ok(None) => return api_not_found().await,
        Err(error) => return internal_error(error),
    };
    let score = reclaim(&mut details);
    if let (Some(refetch), Some(base)) = (&state.refetch, *score) {
        match refetch.overview_for(Some(&parent)).await {
            Ok(overview) => *score = Some(adjusted_reclaim(base, overview.score(&parent))),
            Err(error) => return internal_error(error),
        }
    }
    Json(details).into_response()
}

async fn series_details(State(state): State<Arc<AppState>>, Path(tvdb_id): Path<i64>) -> Response {
    detail_response(
        &state,
        state.catalog.series_details(tvdb_id).await,
        format!("series:{tvdb_id}"),
        |details| &mut details.reclaim_score,
    )
    .await
}

#[derive(Deserialize)]
struct SeasonTarget {
    tvdb_id: i64,
    season: i64,
}

#[derive(Deserialize)]
struct Library {
    instance: String,
}

#[derive(Deserialize)]
struct Confirmation {
    confirmed: bool,
    preview: Preview,
}

fn cleanup_instance<'a>(
    state: &'a AppState,
    target: &SeasonTarget,
    library: &Library,
) -> Option<&'a Instance> {
    state.instances.iter().find(|i| {
        target.tvdb_id > 0
            && target.season > 0
            && i.id == library.instance
            && i.kind == InstanceKind::Sonarr
            && i.allow_season_deletion
    })
}

fn cleanup_error(status: StatusCode, error: &'static str) -> Response {
    (status, Json(ErrorResponse { error })).into_response()
}

#[derive(Deserialize)]
struct DeleteContent {
    confirmed: bool,
}

async fn delete_content(
    State(state): State<Arc<AppState>>,
    Path((kind, id)): Path<(String, String)>,
    Query(library): Query<Library>,
    Json(input): Json<DeleteContent>,
) -> Response {
    let Some(instance) = state.instances.iter().find(|i| {
        i.id == library.instance
            && i.allow_content_deletion
            && kind
                == match i.kind {
                    InstanceKind::Sonarr => "series",
                    InstanceKind::Radarr => "movie",
                    InstanceKind::Lidarr => "artist",
                }
    }) else {
        return api_not_found().await;
    };
    if !input.confirmed {
        return cleanup_error(StatusCode::BAD_REQUEST, "Confirmation required.");
    }
    let Some(_guard) = state.sync.try_lock_library() else {
        return cleanup_error(
            StatusCode::CONFLICT,
            "A sync or deletion is in progress. Try again when it finishes.",
        );
    };
    match state.sync.contains_item(instance, &id).await {
        Ok(true) => (),
        Ok(false) => return api_not_found().await,
        Err(err) => return internal_error(err),
    }
    if state.sync.client.delete_item(instance, &id).await.is_err() {
        return cleanup_error(
            StatusCode::BAD_GATEWAY,
            "Could not confirm deletion. Check the library before retrying.",
        );
    }
    let instance_ids: Vec<_> = state
        .instances
        .iter()
        .filter(|other| {
            other.kind == instance.kind
                && other.base_url == instance.base_url
                && other.api_key == instance.api_key
        })
        .map(|other| other.id.as_str())
        .collect();
    match state
        .sync
        .remove_item(instance.kind, &instance_ids, &id)
        .await
    {
        Ok(1) => StatusCode::NO_CONTENT.into_response(),
        Ok(removed) => Json(serde_json::json!({"removedCopies": removed})).into_response(),
        Err(err) => {
            error!(instance = %instance.id, error = %err, "catalog update failed after deletion");
            cleanup_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Deleted from the library. Run a sync to update the catalog.",
            )
        }
    }
}

async fn preview_cleanup(
    State(state): State<Arc<AppState>>,
    Path(target): Path<SeasonTarget>,
    Query(library): Query<Library>,
) -> Response {
    let Some(instance) = cleanup_instance(&state, &target, &library) else {
        return api_not_found().await;
    };
    match state
        .sync
        .client
        .plan_cleanup(instance, target.tvdb_id, target.season)
        .await
    {
        Ok(plan) => (
            [(axum::http::header::CACHE_CONTROL, "no-store")],
            Json(plan.preview),
        )
            .into_response(),
        Err(_) => cleanup_error(
            StatusCode::BAD_GATEWAY,
            "Could not verify files exclusive to this season. Check Sonarr and sync the library.",
        ),
    }
}

async fn delete_season(
    State(state): State<Arc<AppState>>,
    Path(target): Path<SeasonTarget>,
    Query(library): Query<Library>,
    Json(input): Json<Confirmation>,
) -> Response {
    let Some(instance) = cleanup_instance(&state, &target, &library) else {
        return api_not_found().await;
    };
    if !input.confirmed {
        return cleanup_error(StatusCode::BAD_REQUEST, "Confirmation required.");
    }
    let Some(_guard) = state.sync.try_lock_library() else {
        return cleanup_error(
            StatusCode::CONFLICT,
            "A sync or deletion is in progress. Try again when it finishes.",
        );
    };
    let Ok(plan) = state
        .sync
        .client
        .plan_cleanup(instance, target.tvdb_id, target.season)
        .await
    else {
        return cleanup_error(
            StatusCode::BAD_GATEWAY,
            "Could not verify the season. No changes made.",
        );
    };
    if plan.preview != input.preview {
        return cleanup_error(
            StatusCode::CONFLICT,
            "Season files changed. Reopen the dialog to review them.",
        );
    }
    let series_id = plan.preview.series_id;
    if state
        .sync
        .client
        .apply_cleanup(instance, plan)
        .await
        .is_err()
    {
        return cleanup_error(
            StatusCode::BAD_GATEWAY,
            "Sonarr could not confirm completion. Monitoring or files may have changed. Check Sonarr before retrying.",
        );
    }
    if let Err(err) = state
        .sync
        .refresh_series(instance, series_id, target.tvdb_id)
        .await
    {
        error!(instance = %instance.id, series_id, error = %err, "series refresh failed after deletion");
        return Json(serde_json::json!({"refreshed": false})).into_response();
    }
    StatusCode::NO_CONTENT.into_response()
}

async fn movie_details(State(state): State<Arc<AppState>>, Path(tmdb_id): Path<i64>) -> Response {
    detail_response(
        &state,
        state.catalog.movie_details(tmdb_id).await,
        format!("movie:{tmdb_id}"),
        |details| &mut details.reclaim_score,
    )
    .await
}

async fn artist_details(
    State(state): State<Arc<AppState>>,
    Path(musicbrainz_id): Path<String>,
) -> Response {
    // Stored IDs are lowercased by the Lidarr sync; normalize the URL form so
    // hand-typed uppercase MBIDs still resolve.
    let musicbrainz_id = musicbrainz_id.to_ascii_lowercase();
    detail_response(
        &state,
        state.catalog.artist_details(&musicbrainz_id).await,
        format!("artist:{musicbrainz_id}"),
        |details| &mut details.reclaim_score,
    )
    .await
}

async fn start_sync(State(state): State<Arc<AppState>>) -> Response {
    match state.sync.start(SyncTrigger::Manual).await {
        Ok(StartSync::Started(run)) => (StatusCode::ACCEPTED, Json(run)).into_response(),
        Ok(StartSync::AlreadyRunning(Some(run))) => {
            (StatusCode::CONFLICT, Json(run)).into_response()
        }
        Ok(StartSync::AlreadyRunning(None)) => (
            StatusCode::CONFLICT,
            Json(ErrorResponse {
                error: "a sync is already running",
            }),
        )
            .into_response(),
        Err(error) => internal_error(error),
    }
}

async fn sync_status(State(state): State<Arc<AppState>>) -> Response {
    match state.sync.active_or_latest().await {
        Ok(Some(run)) => Json(run).into_response(),
        Ok(None) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => internal_error(error),
    }
}

async fn start_playback_sync(State(state): State<Arc<AppState>>) -> Response {
    let mut runs = Vec::new();
    let mut status = StatusCode::CONFLICT;
    for service in &state.playback {
        match service.start(PlaybackSyncTrigger::Manual).await {
            Ok(StartPlaybackSync::Started(run)) => {
                status = StatusCode::ACCEPTED;
                runs.push(run);
            }
            Ok(StartPlaybackSync::AlreadyRunning(run)) => runs.extend(run),
            Err(error) => return internal_error(error),
        }
    }
    (status, playback_response(runs)).into_response()
}

async fn playback_sync_status(State(state): State<Arc<AppState>>) -> Response {
    let mut runs = Vec::new();
    for service in &state.playback {
        match service.active_or_latest().await {
            Ok(run) => runs.extend(run),
            Err(error) => return internal_error(error),
        }
    }
    playback_response(runs)
}

fn playback_response(runs: Vec<PlaybackSyncRun>) -> Response {
    // Keep the active/latest run at the top level for existing clients and polling.
    #[derive(Serialize)]
    struct Status<'a> {
        #[serde(flatten)]
        latest: &'a PlaybackSyncRun,
        sources: &'a [PlaybackSyncRun],
    }
    match runs
        .iter()
        .max_by_key(|run| (run.status == PlaybackSyncStatus::Running, run.id))
    {
        None => StatusCode::NO_CONTENT.into_response(),
        Some(run) if runs.len() == 1 => Json(run).into_response(),
        Some(latest) => Json(Status {
            latest,
            sources: &runs,
        })
        .into_response(),
    }
}

fn internal_error(error: anyhow::Error) -> Response {
    error!(error = %error, "request failed");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorResponse {
            error: "internal server error",
        }),
    )
        .into_response()
}

#[derive(Serialize)]
struct ErrorResponse {
    error: &'static str,
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Duration};

    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use serde_json::Value;
    use tower::ServiceExt;
    use url::Url;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{path, query_param},
    };

    use crate::{
        catalog::{CatalogRepository, CatalogService, adapters::sqlite::SqliteCatalogRepository},
        collection::{
            CollectionRepository, SyncService, adapters::arr::ArrClient,
            adapters::sqlite::SqliteCollectionRepository,
        },
        database,
        instances::{Instance, InstanceKind},
        playback::{
            PlaybackProvider, PlaybackRepository, PlaybackService, PlaybackSource,
            adapters::{sqlite::SqlitePlaybackRepository, tautulli::TautulliClient},
        },
    };

    use super::{AppState, router};

    fn radarr(server: &MockServer) -> Instance {
        Instance {
            id: "radarr".to_owned(),
            name: "Radarr".to_owned(),
            kind: InstanceKind::Radarr,
            base_url: Url::parse(&format!("{}/", server.uri())).expect("URL"),
            external_url: None,
            api_key: "secret".to_owned(),
            allow_content_deletion: false,
            allow_season_deletion: false,
            config_order: 0,
        }
    }

    #[tokio::test]
    async fn shutdown_cancels_in_flight_storage_refresh() {
        let server = MockServer::start().await;
        let requests = Mock::given(wiremock::matchers::any())
            .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(30)))
            .expect(2)
            .mount_as_scoped(&server)
            .await;
        let (mut state, pool) = minimal_state_with_pool().await;
        state.sync = SyncService::new(
            Arc::new(SqliteCollectionRepository::new(pool)),
            ArrClient::new().expect("Arr client"),
            Arc::new(vec![radarr(&server)]),
            Duration::from_secs(300),
            None,
        );
        let shutdown = state.shutdown.clone();
        let request = Request::get("/api/v1/storage")
            .body(Body::empty())
            .expect("request");
        let response = tokio::spawn(router(state).oneshot(request));
        tokio::time::timeout(Duration::from_secs(2), async {
            requests.wait_until_satisfied().await;
            shutdown.cancel();
            assert_eq!(
                response.await.expect("task").expect("response").status(),
                StatusCode::SERVICE_UNAVAILABLE
            );
        })
        .await
        .expect("shutdown should not wait for Arr");
    }

    #[tokio::test]
    async fn sync_endpoints_report_conflicts_and_populate_content() {
        let server = MockServer::start().await;
        Mock::given(path("/api/v3/movie"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(Duration::from_millis(100))
                    .set_body_json(serde_json::json!([{
                        "tmdbId": 42,
                        "title": "Movie",
                        "year": 2024,
                        "added": "2024-03-15T10:00:00Z",
                        "statistics": {"movieFileCount": 1, "sizeOnDisk": 100}
                    }])),
            )
            .mount(&server)
            .await;

        let instance = radarr(&server);
        let pool = database::test_pool().await;
        let collection_repository = Arc::new(SqliteCollectionRepository::new(pool.clone()));
        collection_repository
            .reconcile_instances(std::slice::from_ref(&instance))
            .await
            .expect("reconcile instances");
        let collection_port: Arc<dyn CollectionRepository> = collection_repository;
        let catalog_port: Arc<dyn CatalogRepository> =
            Arc::new(SqliteCatalogRepository::new(pool.clone()));
        let application = router(AppState {
            shutdown: Default::default(),
            refetch: None,
            catalog: CatalogService::new(catalog_port),
            sync: SyncService::new(
                collection_port,
                ArrClient::new().expect("Arr client"),
                Arc::new(vec![instance]),
                Duration::from_secs(300),
                None,
            ),
            playback: vec![],
            instances: Arc::new(Vec::new()),
        });

        let no_sync = application
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/sync")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(no_sync.status(), StatusCode::NO_CONTENT);

        let started = application
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/sync")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(started.status(), StatusCode::ACCEPTED);

        let conflict = application
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/sync")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(conflict.status(), StatusCode::CONFLICT);

        let completed = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let response = application
                    .clone()
                    .oneshot(
                        Request::builder()
                            .uri("/api/v1/sync")
                            .body(Body::empty())
                            .expect("request"),
                    )
                    .await
                    .expect("response");
                let body = to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("response body");
                let run: Value = serde_json::from_slice(&body).expect("sync JSON");
                if run["status"] == "succeeded" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(completed.is_ok(), "sync did not complete");

        let response = application
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/content")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body");
        let content: Value = serde_json::from_slice(&body).expect("content JSON");
        assert_eq!(content[0]["contentType"], "movie");
        assert_eq!(content[0]["tmdbId"], 42);
        assert_eq!(content[0]["instances"][0]["id"], "radarr");
        assert_eq!(content[0]["addedAt"], "2024-03-15T10:00:00Z");
        assert!(content[0]["playback"].is_null());

        sqlx::query(
            r#"
            INSERT INTO playback_sources (id, provider, last_successful_sync_at)
            VALUES ('plex', 'tautulli', ?)
            "#,
        )
        .bind(chrono::Utc::now())
        .execute(&pool)
        .await
        .expect("insert playback source");
        sqlx::query(
            r#"
            INSERT INTO playback_snapshots (
                source_id, content_type, content_id, play_count,
                play_duration_seconds, last_played_at
            )
            VALUES ('plex', 'movie', '42', 4, 7200, ?)
            "#,
        )
        .bind(chrono::Utc::now())
        .execute(&pool)
        .await
        .expect("insert playback snapshot");

        let response = application
            .oneshot(
                Request::builder()
                    .uri("/api/v1/content")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body");
        let content: Value = serde_json::from_slice(&body).expect("content JSON");
        assert_eq!(content[0]["playback"]["playCount"], 4);
        assert_eq!(content[0]["playback"]["playDurationSeconds"], 7200);
    }

    #[tokio::test]
    async fn playback_sync_routes_are_optional_and_report_conflicts() {
        let pool = database::test_pool().await;
        let collection_repository = Arc::new(SqliteCollectionRepository::new(pool.clone()));
        let collection_port: Arc<dyn CollectionRepository> = collection_repository;
        let catalog_port: Arc<dyn CatalogRepository> =
            Arc::new(SqliteCatalogRepository::new(pool.clone()));
        let disabled = router(AppState {
            shutdown: Default::default(),
            refetch: None,
            catalog: CatalogService::new(Arc::clone(&catalog_port)),
            sync: SyncService::new(
                Arc::clone(&collection_port),
                ArrClient::new().expect("Arr client"),
                Arc::new(Vec::new()),
                Duration::from_secs(300),
                None,
            ),
            playback: vec![],
            instances: Arc::new(Vec::new()),
        });
        let response = disabled
            .oneshot(
                Request::builder()
                    .uri("/api/v1/playback/sync")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        let server = MockServer::start().await;
        Mock::given(path("/api/v2"))
            .and(query_param("cmd", "get_history"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(Duration::from_millis(100))
                    .set_body_json(serde_json::json!({
                        "response": {
                            "result": "success",
                            "message": null,
                            "data": {"recordsFiltered": 0, "data": []}
                        }
                    })),
            )
            .mount(&server)
            .await;

        let source = Arc::new(PlaybackSource {
            id: "plex".to_owned(),
            provider: PlaybackProvider::Tautulli,
            base_url: Url::parse(&format!("{}/", server.uri())).expect("URL"),
            api_key: "secret".to_owned(),
        });
        let playback_repository = Arc::new(SqlitePlaybackRepository::new(pool));
        playback_repository
            .reconcile_sources(&[&source])
            .await
            .expect("reconcile playback");
        let playback_port: Arc<dyn PlaybackRepository> = playback_repository;
        let enabled = router(AppState {
            shutdown: Default::default(),
            refetch: None,
            catalog: CatalogService::new(catalog_port),
            sync: SyncService::new(
                collection_port,
                ArrClient::new().expect("Arr client"),
                Arc::new(Vec::new()),
                Duration::from_secs(300),
                None,
            ),
            playback: vec![PlaybackService::new(
                playback_port,
                Arc::new(TautulliClient::new().expect("Tautulli client")),
                source,
            )],
            instances: Arc::new(Vec::new()),
        });

        let no_sync = enabled
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/playback/sync")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(no_sync.status(), StatusCode::NO_CONTENT);

        let started = enabled
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/playback/sync")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(started.status(), StatusCode::ACCEPTED);

        let conflict = enabled
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/playback/sync")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(conflict.status(), StatusCode::CONFLICT);

        let completed = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let response = enabled
                    .clone()
                    .oneshot(
                        Request::builder()
                            .uri("/api/v1/playback/sync")
                            .body(Body::empty())
                            .expect("request"),
                    )
                    .await
                    .expect("response");
                let body = to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("response body");
                let run: Value = serde_json::from_slice(&body).expect("sync JSON");
                if run["status"] == "succeeded" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(completed.is_ok(), "playback sync did not complete");
    }

    async fn minimal_app() -> axum::Router {
        minimal_app_with_pool().await.0
    }

    async fn minimal_app_with_pool() -> (axum::Router, sqlx::SqlitePool) {
        let (state, pool) = minimal_state_with_pool().await;
        (router(state), pool)
    }

    async fn minimal_state_with_pool() -> (AppState, sqlx::SqlitePool) {
        let pool = database::test_pool().await;
        let collection_port: Arc<dyn CollectionRepository> =
            Arc::new(SqliteCollectionRepository::new(pool.clone()));
        let catalog_port: Arc<dyn CatalogRepository> =
            Arc::new(SqliteCatalogRepository::new(pool.clone()));
        let state = AppState {
            shutdown: Default::default(),
            refetch: None,
            catalog: CatalogService::new(catalog_port),
            sync: SyncService::new(
                collection_port,
                ArrClient::new().expect("Arr client"),
                Arc::new(Vec::new()),
                Duration::from_secs(300),
                None,
            ),
            playback: vec![],
            instances: Arc::new(Vec::new()),
        };
        (state, pool)
    }

    mod content_deletion;
    mod season_cleanup;

    fn refetch_config() -> crate::config::RefetchConfig {
        crate::config::RefetchConfig {
            search_interval: Duration::from_secs(300),
            retry_interval: Duration::from_secs(3600),
            metadata_interval: Duration::from_secs(21600),
            prowlarr: Vec::new(),
            usenet_groups: Default::default(),
        }
    }

    #[tokio::test]
    async fn refetch_calculation_endpoint_queues_owned_targets() {
        let (mut state, pool) = minimal_state_with_pool().await;
        sqlx::raw_sql(
            "INSERT INTO instances(id,name,kind,config_order) VALUES ('arr','Arr','radarr',0);
             INSERT INTO movie_snapshots(instance_id,tmdb_id,title,year,size_on_disk_bytes,file_count)
                 VALUES ('arr',550,'Movie',2024,100,1);",
        )
        .execute(&pool)
        .await
        .expect("seed movie");
        let config = refetch_config();
        let request = |method: &str, id| {
            Request::builder()
                .method(method)
                .uri(format!("/api/v1/refetch/movie/{id}"))
                .body(Body::empty())
                .expect("request")
        };
        let disabled = router(state.clone())
            .oneshot(request("POST", 550))
            .await
            .expect("response");
        assert_eq!(disabled.status(), StatusCode::NO_CONTENT);

        state.refetch = Some(super::RefetchRepository::new(pool, &config, &[]));
        let app = router(state);
        for (id, status) in [(999, StatusCode::NOT_FOUND), (550, StatusCode::ACCEPTED)] {
            let response = app
                .clone()
                .oneshot(request("POST", id))
                .await
                .expect("response");
            assert_eq!(response.status(), status);
        }
        let details = app.oneshot(request("GET", 550)).await.expect("response");
        let body = to_bytes(details.into_body(), usize::MAX)
            .await
            .expect("body");
        let details: Value = serde_json::from_slice(&body).expect("details JSON");
        assert_eq!(details["queued"], 1);
        assert!(details["summary"]["score"].is_null());
    }

    fn content_type_of(response: &axum::response::Response) -> String {
        response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    }

    #[tokio::test]
    async fn unknown_api_path_returns_json_not_found() {
        let response = minimal_app()
            .await
            .oneshot(
                Request::builder()
                    .uri("/api/v1/does-not-exist")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert!(
            content_type_of(&response).starts_with("application/json"),
            "unknown /api path must return JSON, not the SPA shell"
        );
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body");
        let error: Value = serde_json::from_slice(&body).expect("error JSON");
        assert_eq!(error["error"], "not found");
    }

    #[tokio::test]
    async fn non_api_path_is_handled_by_spa_fallback() {
        let response = minimal_app()
            .await
            .oneshot(
                Request::builder()
                    .uri("/some/deep/link")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");

        // The SPA fallback serves index.html (when a frontend is embedded) or a
        // plain-text 404 (when not) — never the API's JSON 404.
        assert!(
            !content_type_of(&response).starts_with("application/json"),
            "non-API paths must not be answered by the API JSON 404 handler"
        );
    }

    #[tokio::test]
    async fn instances_endpoint_returns_deep_link_metadata_without_keys() {
        let pool = database::test_pool().await;
        let collection_port: Arc<dyn CollectionRepository> =
            Arc::new(SqliteCollectionRepository::new(pool.clone()));
        let catalog_port: Arc<dyn CatalogRepository> = Arc::new(SqliteCatalogRepository::new(pool));
        let instances = Arc::new(vec![
            Instance {
                id: "sonarr".to_owned(),
                name: "Sonarr".to_owned(),
                kind: InstanceKind::Sonarr,
                base_url: Url::parse("http://sonarr:8989/").expect("URL"),
                // Credentials + query embedded in the configured URL must be
                // stripped before reaching the browser.
                external_url: Some(
                    Url::parse("https://user:tok@sonarr.example.com/?apikey=leak").expect("URL"),
                ),
                api_key: "super-secret-key".to_owned(),
                allow_content_deletion: false,
                allow_season_deletion: false,
                config_order: 0,
            },
            Instance {
                id: "radarr".to_owned(),
                name: "Radarr".to_owned(),
                kind: InstanceKind::Radarr,
                base_url: Url::parse("http://radarr:7878/").expect("URL"),
                external_url: None,
                api_key: "another-secret".to_owned(),
                allow_content_deletion: false,
                allow_season_deletion: false,
                config_order: 1,
            },
        ]);
        let app = router(AppState {
            shutdown: Default::default(),
            refetch: None,
            catalog: CatalogService::new(catalog_port),
            sync: SyncService::new(
                collection_port,
                ArrClient::new().expect("Arr client"),
                Arc::clone(&instances),
                Duration::from_secs(300),
                None,
            ),
            playback: vec![],
            instances,
        });

        let (status, body) = get_json(&app, "/api/v1/instances").await;
        assert_eq!(status, StatusCode::OK);
        let list = body.as_array().expect("instances array");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["id"], "sonarr");
        assert_eq!(list[0]["kind"], "sonarr");
        // A configured external_url wins over the internal API base_url, with
        // embedded credentials and query stripped.
        assert_eq!(list[0]["externalUrl"], "https://sonarr.example.com/");
        // Falls back to base_url when external_url is absent.
        assert_eq!(list[1]["externalUrl"], "http://radarr:7878/");
        // Neither API keys nor URL-embedded secrets may leak to the browser.
        let raw = serde_json::to_string(&body).expect("serialize");
        assert!(!raw.contains("super-secret-key"));
        assert!(!raw.contains("another-secret"));
        assert!(!raw.contains("apiKey"));
        assert!(!raw.contains("tok"));
        assert!(!raw.contains("leak"));
    }

    #[tokio::test]
    async fn series_details_returns_json_not_found_for_unknown_tvdb() {
        let response = minimal_app()
            .await
            .oneshot(
                Request::builder()
                    .uri("/api/v1/series/999")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert!(content_type_of(&response).starts_with("application/json"));
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body");
        let error: Value = serde_json::from_slice(&body).expect("error JSON");
        assert_eq!(error["error"], "not found");
    }

    #[tokio::test]
    async fn series_details_aggregates_across_instances_and_reports_playback() {
        let (app, pool) = minimal_app_with_pool().await;
        insert_instances(&pool, "sonarr").await;
        // Same tvdb_id on two instances with different titles/sizes/file counts.
        sqlx::query(
            r#"
            INSERT INTO series_snapshots
                (instance_id, tvdb_id, title, title_slug, year, size_on_disk_bytes,
                 file_count, added_at)
            VALUES ('a', 55, 'Show', 'show', 2020, 100, 3, '2022-01-01T00:00:00Z'),
                   ('b', 55, 'Other', 'other', 2021, 200, 2, '2019-06-01T00:00:00Z')
            "#,
        )
        .execute(&pool)
        .await
        .expect("insert series");
        // Season 2 appears on both instances; the details endpoint sums it.
        sqlx::query(
            r#"
            INSERT INTO series_season_snapshots (instance_id, tvdb_id, season_number, file_count)
            VALUES ('a', 55, 1, 2), ('a', 55, 2, 1), ('b', 55, 2, 1), ('b', 55, 3, 4)
            "#,
        )
        .execute(&pool)
        .await
        .expect("insert seasons");
        // S01E01 exists on both instances (sizes summed, existence OR'd);
        // S01E02 is known but missing everywhere.
        sqlx::query(
            r#"
            INSERT INTO series_episode_snapshots (
                instance_id, tvdb_id, season_number, episode_number,
                title, air_date_utc, has_file, size_on_disk_bytes, added_at
            )
            VALUES
                ('a', 55, 1, 1, 'Pilot', '2020-01-01T00:00:00Z', 1, 100, '2022-01-01T00:00:00Z'),
                ('a', 55, 1, 2, 'Second', '2020-01-08T00:00:00Z', 0, 0, NULL),
                ('b', 55, 1, 1, 'Pilot (4K)', '2020-01-01T00:00:00Z', 1, 400, '2019-06-01T00:00:00Z')
            "#,
        )
        .execute(&pool)
        .await
        .expect("insert episodes");

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/series/55")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body");
        let details: Value = serde_json::from_slice(&body).expect("series JSON");
        assert_eq!(details["displayName"], "Show"); // lowest config_order wins
        assert_eq!(details["sizeOnDiskBytes"], 300);
        assert_eq!(details["fileCount"], 5);
        assert_eq!(details["instances"].as_array().expect("instances").len(), 2);
        // Each instance carries its own Sonarr deep-link path (per-instance slug).
        assert_eq!(details["instances"][0]["deepLinkPath"], "series/show");
        assert_eq!(details["instances"][1]["deepLinkPath"], "series/other");
        assert_eq!(
            details["seasons"][0],
            serde_json::json!({
                "seasonNumber": 1,
                "fileCount": 2,
                "episodeCount": 2,
                "episodesWithFiles": 1,
                "sizeOnDiskBytes": 500,
                "playback": null,
                "episodes": [
                    {
                        "episodeNumber": 1,
                        "title": "Pilot",
                        "airDateUtc": "2020-01-01T00:00:00Z",
                        "hasFile": true,
                        "sizeOnDiskBytes": 500,
                        "addedAt": "2019-06-01T00:00:00Z",
                        "playback": null,
                    },
                    {
                        "episodeNumber": 2,
                        "title": "Second",
                        "airDateUtc": "2020-01-08T00:00:00Z",
                        "hasFile": false,
                        "sizeOnDiskBytes": 0,
                        "addedAt": null,
                        "playback": null,
                    },
                ],
            })
        );
        // Seasons without episode rows still appear, with empty episode lists.
        assert_eq!(details["seasons"][1]["seasonNumber"], 2);
        assert_eq!(details["seasons"][1]["fileCount"], 2);
        assert_eq!(details["seasons"][1]["episodes"], serde_json::json!([]));
        assert_eq!(details["seasons"][2]["seasonNumber"], 3);
        // The oldest copy on any instance sets the series' age.
        assert_eq!(details["addedAt"], "2019-06-01T00:00:00Z");
        assert!(details["playback"].is_null());
        assert!(details["unattributedPlayCount"].is_null());
        assert_eq!(details["userPlayback"], serde_json::json!([]));
        assert!(details["unknownUserPlayCount"].is_null());

        insert_playback_snapshot(&pool, "series", "55", 9, 1200).await;
        // One event carries its episode position and user, one predates both
        // position and user capture.
        sqlx::query(
            r#"
            INSERT INTO playback_events (
                source_id, source_row_id, content_type, content_id,
                played_at, duration_seconds, season_number, episode_number,
                user_id, user_name
            )
            VALUES
                ('plex', 1, 'series', '55', ?1, 600, 1, 1, 7, 'Alice'),
                ('plex', 2, 'series', '55', ?1, 300, NULL, NULL, NULL, NULL)
            "#,
        )
        .bind(chrono::Utc::now())
        .execute(&pool)
        .await
        .expect("insert playback events");

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/series/55")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body");
        let details: Value = serde_json::from_slice(&body).expect("series JSON");
        assert_eq!(details["playback"]["playCount"], 9);
        assert_eq!(details["playback"]["playDurationSeconds"], 1200);
        let season = &details["seasons"][0];
        assert_eq!(season["playback"]["playCount"], 1);
        assert_eq!(season["playback"]["playDurationSeconds"], 600);
        assert_eq!(season["episodes"][0]["playback"]["playCount"], 1);
        // Known but never-played episodes report zeroed metrics, not null.
        assert_eq!(season["episodes"][1]["playback"]["playCount"], 0);
        // 9 series plays, 1 attributed to an episode cell.
        assert_eq!(details["unattributedPlayCount"], 8);
        // Only the event carrying a user builds a row; the rest of the stored
        // total is the unknown remainder.
        let users = details["userPlayback"].as_array().expect("user playback");
        assert_eq!(users.len(), 1);
        assert_eq!(users[0]["userId"], 7);
        assert_eq!(users[0]["userName"], "Alice");
        assert_eq!(users[0]["playback"]["playCount"], 1);
        assert_eq!(users[0]["playback"]["playDurationSeconds"], 600);
        assert_eq!(details["unknownUserPlayCount"], 8);
    }

    fn utc(iso: &str) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339(iso)
            .expect("valid RFC3339")
            .with_timezone(&chrono::Utc)
    }

    async fn get_json(app: &axum::Router, uri: &str) -> (StatusCode, Value) {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body");
        (status, serde_json::from_slice(&body).expect("JSON body"))
    }

    async fn insert_instances(pool: &sqlx::SqlitePool, kind: &str) {
        for (id, order) in [("a", 0), ("b", 1)] {
            sqlx::query(
                r#"
                INSERT INTO instances (id, name, kind, config_order, last_successful_sync_at)
                VALUES (?1, ?1, ?2, ?3, ?4)
                "#,
            )
            .bind(id)
            .bind(kind)
            .bind(order)
            .bind(chrono::Utc::now())
            .execute(pool)
            .await
            .expect("insert instance");
        }
    }

    async fn insert_playback_snapshot(
        pool: &sqlx::SqlitePool,
        content_type: &str,
        content_id: &str,
        play_count: i64,
        play_duration_seconds: i64,
    ) {
        sqlx::query(
            r#"
            INSERT INTO playback_sources (id, provider, last_successful_sync_at)
            VALUES ('plex', 'tautulli', ?)
            "#,
        )
        .bind(chrono::Utc::now())
        .execute(pool)
        .await
        .expect("insert playback source");
        sqlx::query(
            r#"
            INSERT INTO playback_snapshots (
                source_id, content_type, content_id, play_count,
                play_duration_seconds, last_played_at
            )
            VALUES ('plex', ?1, ?2, ?3, ?4, ?5)
            "#,
        )
        .bind(content_type)
        .bind(content_id)
        .bind(play_count)
        .bind(play_duration_seconds)
        .bind(chrono::Utc::now())
        .execute(pool)
        .await
        .expect("insert playback snapshot");
    }

    #[tokio::test]
    async fn scores_are_consistent_across_catalog_and_details() {
        let (mut state, pool) = minimal_state_with_pool().await;
        let app = router(state.clone());
        insert_instances(&pool, "radarr").await;
        // 50 GiB, in the library for exactly two maturity half-lives.
        for sql in [
            r#"
            INSERT INTO movie_snapshots
                (instance_id, tmdb_id, title, year, size_on_disk_bytes, file_count, added_at)
            VALUES ('a', 42, 'Movie', 2020, ?1, 1, ?2)
            "#,
            r#"
            INSERT INTO series_snapshots
                (instance_id, tvdb_id, title, year, size_on_disk_bytes, file_count, added_at)
            VALUES ('a', 55, 'Show', 2020, ?1, 1, ?2)
            "#,
            r#"
            INSERT INTO artist_snapshots
                (instance_id, musicbrainz_id, name, size_on_disk_bytes, file_count, added_at)
            VALUES ('a', 'artist-1', 'Artist', ?1, 1, ?2)
            "#,
        ] {
            sqlx::query(sql)
                .bind(50_i64 << 30)
                .bind(chrono::Utc::now() - chrono::Days::new(360))
                .execute(&pool)
                .await
                .expect("insert content");
        }
        let items = [
            ("movie", "42", "/api/v1/movies/42"),
            ("series", "55", "/api/v1/series/55"),
            ("artist", "artist-1", "/api/v1/artists/artist-1"),
        ];
        let scores = async |app: &axum::Router| {
            let (_, content) = get_json(app, "/api/v1/content").await;
            let mut scores = Vec::new();
            for (content_type, _, detail_uri) in items {
                let listed = content
                    .as_array()
                    .expect("content array")
                    .iter()
                    .find(|item| item["contentType"] == content_type)
                    .expect("listed item");
                let (_, details) = get_json(app, detail_uri).await;
                assert_eq!(listed["playback"], details["playback"], "{content_type}");
                let score = |item: &Value| {
                    (
                        item["popularityScore"].clone(),
                        item["reclaimScore"].clone(),
                    )
                };
                assert_eq!(score(listed), score(&details), "{content_type}");
                scores.push(score(listed));
            }
            scores
        };

        // Unavailable playback is null, never zero: first with no source,
        // then with a source that has not completed a sync.
        let unavailable = (Value::Null, Value::Null);
        assert!(scores(&app).await.iter().all(|score| *score == unavailable));
        sqlx::query("INSERT INTO playback_sources (id, provider) VALUES ('plex', 'tautulli')")
            .execute(&pool)
            .await
            .expect("insert playback source");
        assert!(scores(&app).await.iter().all(|score| *score == unavailable));

        sqlx::query("INSERT INTO playback_sources (id, provider, last_successful_sync_at) VALUES ('jf','jellystat',?)")
            .bind(chrono::Utc::now())
            .execute(&pool)
            .await
            .expect("sync Jellystat before Tautulli");
        let video_only = scores(&app).await;
        assert_eq!(video_only[0].0, 0);
        assert_eq!(video_only[1].0, 0);
        assert_eq!(video_only[2], unavailable);
        let (_, artist) = get_json(&app, items[2].2).await;
        assert!(artist["playback"].is_null());

        sqlx::query("UPDATE playback_sources SET last_successful_sync_at = ? WHERE id = 'plex'")
            .bind(chrono::Utc::now())
            .execute(&pool)
            .await
            .expect("mark playback synced");
        // Never played: 100 · (1 − 2^(−360/180)) · 50/55 = 68.18.
        assert!(
            scores(&app)
                .await
                .iter()
                .all(|score| *score == (serde_json::json!(0), serde_json::json!(68)))
        );

        let refetch = super::RefetchRepository::new(pool.clone(), &refetch_config(), &[]);
        let coverage = refetch
            .coverage_key("movie:42")
            .await
            .expect("movie coverage");
        state.refetch = Some(refetch);
        let enabled = router(state);
        // Pending or missing ownership coverage keeps 75% of the base score.
        assert!(scores(&enabled).await.iter().all(|score| score.1 == 51));

        sqlx::query(
            "INSERT INTO refetch_scores(target_id, coverage_key, score, scored_at, evidence)
             VALUES ('movie:42', ?, 0, 1000, '[]')",
        )
        .bind(coverage)
        .execute(&pool)
        .await
        .expect("save zero refetch score");
        let adjusted = scores(&enabled).await;
        assert_eq!(adjusted[0].1, 14);
        assert_eq!(adjusted[1].1, 51);
        assert_eq!(adjusted[2].1, 51);

        // Today plus exactly one half-life ago weigh 1 + 0.5:
        // 100 · (1 − e^(−1.5/5)) = 25.92.
        let mut row_id = 0;
        for (content_type, content_id, _) in items {
            for age_days in [0, 180] {
                row_id += 1;
                sqlx::query(
                    r#"
                    INSERT INTO playback_events (
                        source_id, source_row_id, content_type, content_id,
                        played_at, duration_seconds
                    )
                    VALUES ('plex', ?1, ?2, ?3, ?4, 60)
                    "#,
                )
                .bind(row_id)
                .bind(content_type)
                .bind(content_id)
                .bind(chrono::Utc::now() - chrono::Days::new(age_days))
                .execute(&pool)
                .await
                .expect("insert playback event");
            }
            sqlx::query(
                r#"
                INSERT INTO playback_snapshots (
                    source_id, content_type, content_id, play_count,
                    play_duration_seconds, last_played_at
                )
                VALUES ('plex', ?1, ?2, 2, 120, ?3)
                "#,
            )
            .bind(content_type)
            .bind(content_id)
            .bind(chrono::Utc::now())
            .execute(&pool)
            .await
            .expect("insert playback snapshot");
        }
        // Played today, so nothing is worth reclaiming.
        assert!(
            scores(&app)
                .await
                .iter()
                .all(|score| *score == (serde_json::json!(26), serde_json::json!(0)))
        );
    }

    #[tokio::test]
    async fn movie_details_returns_json_not_found_for_unknown_tmdb() {
        let app = minimal_app().await;
        let (status, error) = get_json(&app, "/api/v1/movies/999").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(error["error"], "not found");
    }

    #[tokio::test]
    async fn movie_details_aggregates_across_instances_and_reports_playback() {
        let (app, pool) = minimal_app_with_pool().await;
        insert_instances(&pool, "radarr").await;
        // Same tmdb_id on two instances with different titles/sizes/file counts.
        sqlx::query(
            r#"
            INSERT INTO movie_snapshots
                (instance_id, tmdb_id, title, title_slug, year, size_on_disk_bytes, file_count)
            VALUES ('a', 42, 'Movie', 'movie-42', 2020, 100, 1),
                   ('b', 42, 'Other', 'other-42', 2021, 400, 1)
            "#,
        )
        .execute(&pool)
        .await
        .expect("insert movies");

        let (status, details) = get_json(&app, "/api/v1/movies/42").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(details["displayName"], "Movie"); // lowest config_order wins
        assert_eq!(details["tmdbId"], 42);
        assert_eq!(details["year"], 2020);
        assert_eq!(details["sizeOnDiskBytes"], 500);
        assert_eq!(details["fileCount"], 2);
        assert_eq!(details["instances"].as_array().expect("instances").len(), 2);
        // Radarr deep links use the per-instance titleSlug, not the bare TMDB id.
        assert_eq!(details["instances"][0]["deepLinkPath"], "movie/movie-42");
        assert_eq!(details["instances"][1]["deepLinkPath"], "movie/other-42");
        let instance_details = details["instanceDetails"]
            .as_array()
            .expect("instance details");
        assert_eq!(instance_details.len(), 2);
        assert_eq!(instance_details[0]["instance"]["id"], "a");
        assert_eq!(
            instance_details[0]["instance"]["deepLinkPath"],
            "movie/movie-42"
        );
        assert_eq!(instance_details[0]["sizeOnDiskBytes"], 100);
        assert_eq!(instance_details[1]["sizeOnDiskBytes"], 400);
        assert!(details["playback"].is_null());

        insert_playback_snapshot(&pool, "movie", "42", 4, 7200).await;
        let (_, details) = get_json(&app, "/api/v1/movies/42").await;
        assert_eq!(details["playback"]["playCount"], 4);
        assert_eq!(details["playback"]["playDurationSeconds"], 7200);
    }

    #[tokio::test]
    async fn movie_details_reports_availability_and_daily_playback() {
        let (app, pool) = minimal_app_with_pool().await;
        insert_instances(&pool, "radarr").await;
        // Same movie on two instances added on different dates; the earliest
        // (instance 'b', despite its higher config_order) is the plot's edge.
        sqlx::query(
            r#"
            INSERT INTO movie_snapshots
                (instance_id, tmdb_id, title, year, size_on_disk_bytes, file_count, added_at)
            VALUES ('a', 42, 'Movie', 2020, 100, 1, ?1), ('b', 42, 'Movie', 2020, 400, 1, ?2)
            "#,
        )
        .bind(utc("2023-06-01T00:00:00Z"))
        .bind(utc("2023-05-01T00:00:00Z"))
        .execute(&pool)
        .await
        .expect("insert movies");

        // A playback source makes playback available; two sessions on the same
        // day (summed) plus one on a later day prove the per-day buckets. The
        // first two carry a user, the third predates user capture.
        insert_playback_snapshot(&pool, "movie", "42", 3, 2100).await;
        for (row_id, played_at, duration, user_id, user_name) in [
            (
                1_i64,
                "2024-01-10T08:00:00Z",
                600_i64,
                Some(11),
                Some("alice"),
            ),
            (2, "2024-01-10T20:00:00Z", 300, Some(11), Some("alice")),
            (3, "2024-03-05T00:00:00Z", 1200, None, None),
        ] {
            sqlx::query(
                r#"
                INSERT INTO playback_events (
                    source_id, source_row_id, content_type, content_id,
                    played_at, duration_seconds, user_id, user_name
                )
                VALUES ('plex', ?1, 'movie', '42', ?2, ?3, ?4, ?5)
                "#,
            )
            .bind(row_id)
            .bind(utc(played_at))
            .bind(duration)
            .bind(user_id)
            .bind(user_name)
            .execute(&pool)
            .await
            .expect("insert playback event");
        }

        let (status, details) = get_json(&app, "/api/v1/movies/42").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(details["addedAt"], "2023-05-01T00:00:00Z");
        let daily = details["dailyPlayback"].as_array().expect("daily");
        assert_eq!(daily.len(), 2);
        assert_eq!(
            daily[0],
            serde_json::json!({
                "date": "2024-01-10",
                "playCount": 2,
                "playDurationSeconds": 900,
            })
        );
        assert_eq!(
            daily[1],
            serde_json::json!({
                "date": "2024-03-05",
                "playCount": 1,
                "playDurationSeconds": 1200,
            })
        );
        // Alice's two attributed sessions build one row; the user-less third
        // event lands in the unknown remainder (3 total - 2 attributed).
        assert_eq!(
            details["userPlayback"],
            serde_json::json!([
                {
                    "sourceId": "plex", "userId": 11,
                    "userName": "alice",
                    "playback": {
                        "playCount": 2,
                        "playDurationSeconds": 900,
                        "lastPlayedAt": "2024-01-10T20:00:00Z",
                    },
                },
            ])
        );
        assert_eq!(details["unknownUserPlayCount"], 1);
    }

    #[tokio::test]
    async fn artist_details_returns_json_not_found_for_unknown_musicbrainz_id() {
        let app = minimal_app().await;
        let (status, error) =
            get_json(&app, "/api/v1/artists/00000000-0000-0000-0000-000000000000").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(error["error"], "not found");
    }

    #[tokio::test]
    async fn artist_details_aggregates_albums_and_reports_playback() {
        let (app, pool) = minimal_app_with_pool().await;
        insert_instances(&pool, "lidarr").await;
        sqlx::query(
            r#"
            INSERT INTO artist_snapshots
                (instance_id, musicbrainz_id, name, size_on_disk_bytes, file_count, added_at)
            VALUES ('a', 'artist-1', 'Artist', 500, 6, '2021-04-01T00:00:00Z'),
                   ('b', 'artist-1', 'Other', 400, 3, NULL)
            "#,
        )
        .execute(&pool)
        .await
        .expect("insert artists");
        // A shared album on both instances (sizes/files summed, first title
        // wins) plus one pre-0007 row without the new columns, proving the
        // migration defaults ('' / 0) serialize end to end.
        sqlx::query(
            r#"
            INSERT INTO artist_album_snapshots
                (instance_id, artist_musicbrainz_id, album_musicbrainz_id,
                 title, size_on_disk_bytes, file_count)
            VALUES
                ('a', 'artist-1', 'album-1', 'Alpha', 300, 3),
                ('b', 'artist-1', 'album-1', 'Alpha (b)', 400, 3)
            "#,
        )
        .execute(&pool)
        .await
        .expect("insert albums");
        sqlx::query(
            r#"
            INSERT INTO artist_album_snapshots
                (instance_id, artist_musicbrainz_id, album_musicbrainz_id, file_count)
            VALUES ('a', 'artist-1', 'album-legacy', 3)
            "#,
        )
        .execute(&pool)
        .await
        .expect("insert legacy album");

        let (status, details) = get_json(&app, "/api/v1/artists/artist-1").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(details["displayName"], "Artist"); // lowest config_order wins
        assert_eq!(details["musicBrainzId"], "artist-1");
        assert_eq!(details["addedAt"], "2021-04-01T00:00:00Z");
        assert_eq!(details["sizeOnDiskBytes"], 900);
        assert_eq!(details["fileCount"], 9);
        assert_eq!(details["instances"].as_array().expect("instances").len(), 2);
        // Empty titles sort first; the legacy row keeps the migration defaults.
        assert_eq!(
            details["albums"],
            serde_json::json!([
                {
                    "musicBrainzId": "album-legacy",
                    "title": "",
                    "sizeOnDiskBytes": 0,
                    "fileCount": 3,
                },
                {
                    "musicBrainzId": "album-1",
                    "title": "Alpha",
                    "sizeOnDiskBytes": 700,
                    "fileCount": 6,
                },
            ])
        );
        let instance_details = details["instanceDetails"]
            .as_array()
            .expect("instance details");
        assert_eq!(instance_details[0]["instance"]["id"], "a");
        // Lidarr deep links route by the (global) MusicBrainz id.
        assert_eq!(details["instances"][0]["deepLinkPath"], "artist/artist-1");
        assert_eq!(
            instance_details[0]["instance"]["deepLinkPath"],
            "artist/artist-1"
        );
        assert_eq!(instance_details[0]["albumCount"], 2);
        assert_eq!(instance_details[1]["albumCount"], 1);
        assert!(details["playback"].is_null());

        insert_playback_snapshot(&pool, "artist", "artist-1", 12, 3600).await;
        // Uppercased MBIDs in the URL are normalized to the stored lowercase.
        let (status, details) = get_json(&app, "/api/v1/artists/ARTIST-1").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(details["playback"]["playCount"], 12);
        assert_eq!(details["playback"]["playDurationSeconds"], 3600);
    }
}
