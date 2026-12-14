use serde_json::json;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, method, path, query_param},
};

use super::*;
use crate::{
    config::ProwlarrConfig,
    refetch::{Source, calculate},
};

#[test]
fn normalizes_base32_and_hex_swarm_ids_to_the_same_identity() {
    let hex = "0000000000000000000000000000000000000001";
    assert_eq!(normalize_swarm_hash(hex).as_deref(), Some(hex));
    assert_eq!(
        normalize_swarm_hash("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAB").as_deref(),
        Some(hex)
    );
    assert!(normalize_swarm_hash("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA0").is_none());
}

fn config() -> RefetchConfig {
    RefetchConfig {
        search_interval: Duration::from_secs(300),
        retry_interval: Duration::from_secs(3600),
        metadata_interval: Duration::from_secs(21600),
        prowlarr: Vec::new(),
        usenet_groups: Default::default(),
    }
}

fn instance(server: &MockServer, kind: InstanceKind) -> Instance {
    Instance {
        id: "arr".into(),
        name: "Arr".into(),
        base_url: Url::parse(&format!("{}/proxy/", server.uri())).expect("mock URL"),
        external_url: None,
        api_key: "arr-key".into(),
        kind,
        config_order: 0,
    }
}

async fn setup(server: &MockServer, version: u8, indexers: serde_json::Value) {
    Mock::given(method("GET"))
        .and(path(format!("/proxy/api/v{version}/indexer")))
        .and(header("X-Api-Key", "arr-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(indexers))
        .mount(server)
        .await;
    let health = if version == 3 {
        json!([{"source":"IndexerSearchCheck","wikiUrl":"https://wiki.servarr.com/sonarr/system#no-indexers-available-with-automatic-search-enabled-sonarr-will-not-provide-any-automatic-search-results"}])
    } else {
        json!([])
    };
    Mock::given(method("GET"))
        .and(path(format!("/proxy/api/v{version}/health")))
        .and(header("X-Api-Key", "arr-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(health))
        .mount(server)
        .await;
}

#[tokio::test]
async fn movie_uses_exact_prowlarr_feed_and_ignores_only_disk_rejections() {
    let server = MockServer::start().await;
    let proxy = MockServer::start().await;
    let alias = MockServer::start().await;
    let mut config = config();
    for (id, upstream, privacy, definition) in [
        ("one", &proxy, "private", "tracker-a"),
        ("two", &alias, "public", "tracker-b"),
    ] {
        config.prowlarr.push(ProwlarrConfig {
            id: id.into(),
            base_url: Url::parse(&format!("{}/prowlarr/", upstream.uri())).expect("mock URL"),
            api_key: format!("{id}-key"),
        });
        Mock::given(method("GET")).and(path("/prowlarr/api/v1/indexer"))
            .and(header("X-Api-Key", format!("{id}-key")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([
                {"id": 42, "definitionName": definition, "implementation": "Cardigann", "protocol": "torrent", "privacy": privacy}
            ]))).expect(1).mount(upstream).await;
    }
    setup(&server, 3, json!([
        {"id": 7, "protocol": "torrent", "fields": [{"name": "baseUrl", "value": format!("{}/prowlarr/42/", proxy.uri())}]},
        {"id": 42, "protocol": "torrent", "fields": [{"name": "baseUrl", "value": "http://unrelated.test/prowlarr/42/"}]}
    ])).await;
    Mock::given(method("GET")).and(path("/proxy/api/v3/release"))
        .and(query_param("movieId", "10"))
        .and(header("X-Api-Key", "arr-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"title":"Movie A", "indexer":"first", "indexerId":7, "protocol":"torrent", "mappedMovieId":10,
             "seeders":5, "approved":false, "rejections":["Existing file on disk meets quality cutoff: HD"]},
            {"title":"Movie B", "indexer":"same numeric ID", "indexerId":42, "protocol":"torrent", "mappedMovieId":10,
             "seeders":50, "approved":true, "rejections":[]},
            {"title":"Movie C", "indexer":"first", "indexerId":7, "protocol":"usenet", "mappedMovieId":10,
             "approved":false, "rejections":["Existing file on disk meets quality cutoff: HD", "Older than configured retention"]},
            {"title":"Movie D", "indexer":"first", "indexerId":7, "protocol":"torrent", "mappedMovieId":11,
             "seeders":50, "approved":true, "rejections":[]}
        ]))).expect(1).mount(&server).await;
    let mut client = SearchClient::new(&config).expect("client");
    client.refresh_metadata().await;
    client.refresh_metadata().await;
    let releases = client
        .search(&instance(&server, InstanceKind::Radarr), Search::Movie(10))
        .await
        .expect("search");
    assert_eq!(releases.len(), 2);
    assert_eq!(releases[0].release.source, Source::Private);
    assert_eq!(releases[1].release.source, Source::Unknown);
}

#[tokio::test]
async fn sonarr_distinguishes_empty_fallback_from_rate_limits_and_maps_episode_positions() {
    let server = MockServer::start().await;
    setup(&server, 3, json!([])).await;
    Mock::given(method("GET"))
        .and(path("/proxy/api/v3/release"))
        .and(query_param("seriesId", "10"))
        .and(query_param("seasonNumber", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"title":"Show S02", "indexer":"nzb", "indexerId":7, "protocol":"usenet",
             "mappedSeriesId":10, "fullSeason":true, "seasonNumber":2, "rejections":[],
             "mappedEpisodeInfo":[{"id":11, "seasonNumber":2, "episodeNumber":1}]}
        ])))
        .expect(1)
        .mount(&server)
        .await;
    for (id, response) in [
        ("11", ResponseTemplate::new(200).set_body_json(json!([]))),
        (
            "12",
            ResponseTemplate::new(429).insert_header("Retry-After", "7200"),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path("/proxy/api/v3/release"))
            .and(query_param("episodeId", id))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
    }
    let client = SearchClient::new(&config()).expect("client");
    let instance = instance(&server, InstanceKind::Sonarr);
    let releases = client
        .search(
            &instance,
            Search::Season {
                series: 10,
                season: 2,
            },
        )
        .await
        .expect("season");
    assert!(releases[0].full_season);
    assert_eq!(releases[0].episodes, [1]);
    assert!(
        client
            .search(&instance, Search::Episode(11))
            .await
            .expect("empty search")
            .is_empty()
    );
    let failure = client
        .search(&instance, Search::Episode(12))
        .await
        .expect_err("rate limit");
    assert!(failure.retry_at.expect("retry date") > Utc::now() + chrono::TimeDelta::hours(1));
}

#[tokio::test]
async fn lidarr_reads_album_releases_and_accepts_protocol_class_names() {
    let server = MockServer::start().await;
    setup(&server, 1, json!([])).await;
    Mock::given(method("GET"))
        .and(path("/proxy/api/v1/album"))
        .and(query_param("foreignAlbumId", "album-guid"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"id":9, "foreignAlbumId":"other-album"},
            {"id":42, "foreignAlbumId":"ALBUM-GUID"}
        ])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/proxy/api/v1/release")).and(query_param("albumId", "42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"title":"Artist - Album", "indexer":"nzb", "indexerId":8, "protocol":"UsenetDownloadProtocol",
             "approved":false,"rejections":["Existing files on disk is of equal or higher preference: FLAC",
             "Existing files meets cutoff: FLAC", "Existing files and the Quality profile does not allow upgrades"]}
        ]))).expect(1).mount(&server).await;
    let client = SearchClient::new(&config()).expect("client");
    let instance = instance(&server, InstanceKind::Lidarr);
    let id = client
        .resolve(&instance, "album-guid")
        .await
        .expect("album ID");
    let releases = client
        .search(&instance, Search::Album(id))
        .await
        .expect("search");
    assert_eq!(calculate(&[releases[0].release.clone()]).score, 67);
}

#[tokio::test]
async fn interactive_indexer_outage_rejects_an_empty_result() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/proxy/api/v3/indexer"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/proxy/api/v3/health"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"source":"IndexerSearchCheck","wikiUrl":"https://wiki.servarr.com/sonarr/system#no-indexers-available-with-interactive-search-enabled"}
        ]))).mount(&server).await;
    Mock::given(path("/proxy/api/v3/release"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(0)
        .mount(&server)
        .await;
    let client = SearchClient::new(&config()).expect("client");
    let error = client
        .search(
            &instance(&server, InstanceKind::Sonarr),
            Search::Episode(42),
        )
        .await
        .expect_err("interactive outage");
    assert_eq!(
        error.message,
        "Upstream reports unavailable interactive indexers"
    );
}
