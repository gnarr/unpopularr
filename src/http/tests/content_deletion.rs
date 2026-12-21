use super::*;
use serde_json::json;
use wiremock::matchers::{header, method};

async fn setup(kind: InstanceKind) -> (AppState, MockServer) {
    let server = MockServer::start().await;
    let (mut state, pool) = minimal_state_with_pool().await;
    insert_instances(&pool, kind.as_str()).await;
    state.instances = Arc::new(
        ["a", "b"]
            .map(|id| Instance {
                id: id.into(),
                kind,
                api_key: if id == "a" { "secret" } else { "independent" }.into(),
                allow_content_deletion: id == "a",
                ..radarr(&server)
            })
            .into(),
    );
    let sql = match kind {
        InstanceKind::Sonarr => {
            "INSERT INTO series_snapshots(instance_id,tvdb_id,title,year,size_on_disk_bytes,file_count) SELECT id,42,'Series',2020,100,1 FROM instances"
        }
        InstanceKind::Radarr => {
            "INSERT INTO movie_snapshots(instance_id,tmdb_id,title,year,size_on_disk_bytes,file_count) SELECT id,42,'Movie',2020,100,1 FROM instances"
        }
        InstanceKind::Lidarr => {
            "INSERT INTO artist_snapshots(instance_id,musicbrainz_id,name,size_on_disk_bytes,file_count) SELECT id,'abc','Artist',100,1 FROM instances"
        }
    };
    sqlx::query(sql)
        .execute(&pool)
        .await
        .expect("seed snapshots");
    state.sync = SyncService::new(
        Arc::new(SqliteCollectionRepository::new(pool)),
        ArrClient::new().expect("Arr client"),
        state.instances.clone(),
        Duration::from_secs(300),
        None,
    );
    (state, server)
}

async fn delete(app: &axum::Router, target: &str, confirmed: bool) -> StatusCode {
    app.clone()
        .oneshot(
            Request::delete(format!("/api/v1/content/{target}"))
                .header("Content-Type", "application/json")
                .body(Body::from(json!({"confirmed":confirmed}).to_string()))
                .expect("request"),
        )
        .await
        .expect("response")
        .status()
}

#[tokio::test]
async fn deletes_files_and_immediately_removes_only_the_selected_copy() {
    for (kind, target, endpoint, filter, id, item) in [
        (
            InstanceKind::Radarr,
            "movie/42",
            "/api/v3/movie",
            "tmdbId",
            "42",
            json!({"id":7,"tmdbId":42}),
        ),
        (
            InstanceKind::Sonarr,
            "series/42",
            "/api/v3/series",
            "tvdbId",
            "42",
            json!({"id":7,"tvdbId":42}),
        ),
        (
            InstanceKind::Lidarr,
            "artist/abc",
            "/api/v1/artist",
            "mbId",
            "abc",
            json!({"id":7,"foreignArtistId":"ABC"}),
        ),
    ] {
        let (state, server) = setup(kind).await;
        let app = router(state);
        Mock::given(method("GET"))
            .and(path(endpoint))
            .and(query_param(filter, id))
            .respond_with(ResponseTemplate::new(200).set_body_json([item]))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("DELETE"))
            .and(path(format!("{endpoint}/7")))
            .and(query_param("deleteFiles", "true"))
            .and(header("X-Api-Key", "secret"))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        let uri = format!("{target}?instance=a");
        assert_eq!(delete(&app, &uri, true).await, StatusCode::NO_CONTENT);
        let (_, content) = get_json(&app, "/api/v1/content").await;
        assert_eq!(content[0]["instances"][0]["id"], "b");
        assert_eq!(content[0]["sizeOnDiskBytes"], 100);
        assert_eq!(delete(&app, &uri, true).await, StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn rejects_unauthorized_or_busy_targets_before_contacting_the_service() {
    let (state, server) = setup(InstanceKind::Radarr).await;
    let sync = state.sync.clone();
    let app = router(state);
    let uri = "movie/42?instance=a";
    assert_eq!(delete(&app, uri, false).await, StatusCode::BAD_REQUEST);
    for target in [
        "movie/42?instance=b",
        "series/42?instance=a",
        "movie/43?instance=a",
    ] {
        assert_eq!(delete(&app, target, true).await, StatusCode::NOT_FOUND);
    }
    let _guard = sync.try_lock_library().expect("lock");
    assert_eq!(delete(&app, uri, true).await, StatusCode::CONFLICT);
    assert!(
        server
            .received_requests()
            .await
            .expect("requests")
            .is_empty()
    );
}

#[tokio::test]
async fn preserves_catalog_on_identity_mismatch_or_failed_delete() {
    let (state, server) = setup(InstanceKind::Radarr).await;
    let app = router(state);
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;
    for id in [43, 42] {
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json([json!({"id":7,"tmdbId":id})]))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        assert_eq!(
            delete(&app, "movie/42?instance=a", true).await,
            StatusCode::BAD_GATEWAY
        );
        assert_eq!(
            get_json(&app, "/api/v1/content").await.1[0]["sizeOnDiskBytes"],
            200
        );
    }
}

#[tokio::test]
async fn removes_aliases_only_after_a_confirmed_delete() {
    let (mut state, server) = setup(InstanceKind::Radarr).await;
    Arc::make_mut(&mut state.instances)[1].api_key = "secret".into();
    let app = router(state);
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json([json!({"id":7,"tmdbId":42})]))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .respond_with(
            ResponseTemplate::new(200).insert_header("Content-Type", "Text/Html; charset=utf-8"),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let uri = "movie/42?instance=a";
    assert_eq!(delete(&app, uri, true).await, StatusCode::BAD_GATEWAY);
    assert_eq!(
        get_json(&app, "/api/v1/content").await.1[0]["sizeOnDiskBytes"],
        200
    );
    assert_eq!(delete(&app, uri, true).await, StatusCode::OK);
    assert_eq!(get_json(&app, "/api/v1/content").await.1, json!([]));
}

#[tokio::test]
async fn deletion_does_not_wait_for_storage_and_discards_the_in_flight_sample() {
    let (state, server) = setup(InstanceKind::Radarr).await;
    let app = router(state);
    Mock::given(path("/api/v3/rootfolder"))
        .respond_with(ResponseTemplate::new(200).set_body_json([json!({"path":"/movies"})]))
        .mount(&server)
        .await;
    for free in [100, 200] {
        Mock::given(path("/api/v3/diskspace"))
            .respond_with(ResponseTemplate::new(200).set_body_json([json!({
                "path":"/", "totalSpace":1000, "freeSpace":free
            })]))
            .up_to_n_times(2)
            .expect(2)
            .mount(&server)
            .await;
    }
    Mock::given(path("/api/v3/movie"))
        .respond_with(ResponseTemplate::new(200).set_body_json([json!({"id":7,"tmdbId":42})]))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;

    // Hold the sampler mid-request without relying on a network delay.
    let mut sample = std::pin::pin!(get_json(&app, "/api/v1/storage"));
    assert!(futures::poll!(&mut sample).is_pending());
    let status = tokio::time::timeout(
        Duration::from_secs(2),
        delete(&app, "movie/42?instance=a", true),
    )
    .await
    .expect("delete must complete while storage is paused");
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(sample.await.1["capacity"]["availableBytes"], 200);
    assert_eq!(
        get_json(&app, "/api/v1/storage").await.1["capacity"]["availableBytes"],
        200
    );
}
