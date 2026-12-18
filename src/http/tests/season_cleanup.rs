use super::*;
use serde_json::json;
use wiremock::matchers::{body_json, header, method};

const URI: &str = "/api/v1/series/42/seasons/2?instance=tv";

async fn setup(
    monitored: bool,
    shared: bool,
) -> (axum::Router, MockServer, Value, sqlx::SqlitePool) {
    let server = MockServer::start().await;
    let (mut state, pool) = minimal_state_with_pool().await;
    let instance = Instance {
        id: "tv".into(),
        kind: InstanceKind::Sonarr,
        allow_season_deletion: true,
        ..radarr(&server)
    };
    state.instances = Arc::new(vec![
        Instance {
            id: "disabled".into(),
            allow_season_deletion: false,
            ..instance.clone()
        },
        instance,
    ]);
    sqlx::raw_sql("
        INSERT INTO instances VALUES ('tv','TV','sonarr',0,'2025-01-01T00:00:00Z'), ('disabled','Other','sonarr',1,'2025-01-01T00:00:00Z');
        INSERT INTO series_snapshots(instance_id,tvdb_id,title,year,size_on_disk_bytes,file_count) VALUES
            ('tv',42,'Test',2024,200,2), ('tv',43,'Neighbor',2024,300,3), ('disabled',42,'Test',2024,400,4);
        INSERT INTO series_season_snapshots VALUES ('tv',42,2,1);
    ").execute(&pool).await.expect("seed library");
    let series = json!({"id":7,"tvdbId":42,"monitored":true,"qualityProfileId":8,"seasons":[
        {"seasonNumber":1,"monitored":true},{"seasonNumber":2,"monitored":monitored}
    ]});
    Mock::given(method("GET"))
        .and(path("/api/v3/series"))
        .and(query_param("tvdbId", "42"))
        .and(header("X-Api-Key", "secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json([&series]))
        .mount(&server)
        .await;
    let episode = |id, season, file| {
        json!({
            "id":id,"seasonNumber":season,"seriesId":7,"monitored":true,"episodeFileId":file,
            "episodeFile":{"seriesId":7,"seasonNumber":season,"id":file,"size":100}
        })
    };
    let episodes = [
        episode(1, 1, if shared { 22 } else { 11 }),
        episode(2, 2, 22),
        episode(3, 2, 22),
    ];
    Mock::given(method("GET"))
        .and(path("/api/v3/episode"))
        .and(query_param("seriesId", "7"))
        .and(query_param("includeEpisodeFile", "true"))
        .respond_with(ResponseTemplate::new(200).set_body_json(episodes))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    (router(state), server, series, pool)
}

async fn delete(app: &axum::Router, uri: &str, preview: &Value, confirmed: bool) -> StatusCode {
    app.clone()
        .oneshot(
            Request::delete(uri)
                .header("Content-Type", "application/json")
                .body(Body::from(
                    json!({"confirmed":confirmed,"preview":preview}).to_string(),
                ))
                .expect("request"),
        )
        .await
        .expect("response")
        .status()
}

#[tokio::test]
async fn only_updates_the_selected_season_and_deletes_each_file_once() {
    let (app, server, mut series, pool) = setup(true, false).await;
    let (status, preview) = get_json(&app, URI).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(preview["fileIds"], json!([22]));
    assert_eq!(preview["sizeBytes"], 100);
    series["seasons"][1]["monitored"] = json!(false);
    Mock::given(method("PUT"))
        .and(path("/api/v3/series/7"))
        .and(body_json(series))
        .respond_with(ResponseTemplate::new(202))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/v3/episodefile/bulk"))
        .and(body_json(json!({"episodeFileIds":[22]})))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/series/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":7,"tvdbId":42,"title":"Test","year":2024,
            "statistics":{"episodeFileCount":1,"sizeOnDisk":100},
            "seasons":[{"seasonNumber":1,"statistics":{"episodeFileCount":1}},{"seasonNumber":2}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/episode"))
        .and(query_param("seriesId", "7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"seasonNumber":1,"episodeNumber":1,"hasFile":true,"episodeFile":{"size":100}},
            {"seasonNumber":2,"episodeNumber":1,"hasFile":false}
        ])))
        .with_priority(10)
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        delete(&app, URI, &preview, true).await,
        StatusCode::NO_CONTENT
    );
    let rows: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT instance_id,tvdb_id,file_count FROM series_snapshots ORDER BY instance_id,tvdb_id",
    )
    .fetch_all(&pool)
    .await
    .expect("series");
    assert_eq!(
        rows,
        vec![
            ("disabled".into(), 42, 4),
            ("tv".into(), 42, 1),
            ("tv".into(), 43, 3)
        ]
    );
    let (_, detail) = get_json(&app, "/api/v1/series/42").await;
    assert_eq!(detail["seasons"][1]["episodes"][0]["hasFile"], false);
    assert_eq!(detail["seasons"][0]["episodesWithFiles"], 1);
    assert_eq!(detail["instanceDetails"][0]["seasonNumbers"], json!([1]));
    assert_eq!(server.received_requests().await.expect("requests").len(), 8);
}

#[tokio::test]
async fn refuses_disabled_unconfirmed_stale_and_shared_files() {
    let (app, server, _, _) = setup(true, false).await;
    let (_, mut preview) = get_json(&app, URI).await;
    assert_eq!(
        delete(&app, &URI.replace("=tv", "=disabled"), &preview, true).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        delete(&app, URI, &preview, false).await,
        StatusCode::BAD_REQUEST
    );
    preview["fileIds"] = json!([11]);
    assert_eq!(
        delete(&app, URI, &preview, true).await,
        StatusCode::CONFLICT
    );
    assert!(
        server
            .received_requests()
            .await
            .expect("requests")
            .iter()
            .all(|r| r.method == "GET")
    );
    let (app, _server, _, _) = setup(true, true).await;
    assert_eq!(get_json(&app, URI).await.0, StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn stops_if_individually_monitored_episodes_cannot_be_unmonitored() {
    let (app, server, _, _) = setup(false, false).await;
    let (_, preview) = get_json(&app, URI).await;
    Mock::given(method("PUT"))
        .and(path("/api/v3/episode/monitor"))
        .and(body_json(json!({"episodeIds":[2,3],"monitored":false})))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        delete(&app, URI, &preview, true).await,
        StatusCode::BAD_GATEWAY
    );
    assert!(
        server
            .received_requests()
            .await
            .expect("requests")
            .iter()
            .all(|r| r.method != "DELETE")
    );
}

#[tokio::test]
async fn successful_deletion_reports_failed_refresh_without_losing_cached_data() {
    let (app, server, _, pool) = setup(true, false).await;
    let (_, preview) = get_json(&app, URI).await;
    for verb in ["PUT", "DELETE"] {
        Mock::given(method(verb))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/api/v3/series/7"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;
    let response = app
        .oneshot(
            Request::delete(URI)
                .header("Content-Type", "application/json")
                .body(Body::from(
                    json!({"confirmed":true,"preview":preview}).to_string(),
                ))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    assert_eq!(
        serde_json::from_slice::<Value>(&body).expect("JSON"),
        json!({"refreshed":false})
    );
    let count: i64 = sqlx::query_scalar(
        "SELECT file_count FROM series_snapshots WHERE instance_id='tv' AND tvdb_id=42",
    )
    .fetch_one(&pool)
    .await
    .expect("cached series");
    assert_eq!(count, 2);
}
