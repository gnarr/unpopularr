//! The bootstrap file locates the editable configuration even when the database moves.
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{StatusCode, header::CACHE_CONTROL},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;
use url::Url;

use super::{AppConfig, DEFAULT_CONFIG_PATH, RawConfig, normalize_base_url, resolve_key};

#[derive(Clone, Serialize, Deserialize)]
struct Document {
    config: RawConfig,
    refetch_enabled: bool,
    revision: u64,
}

struct Settings {
    document: Document,
    path: PathBuf,
    token: String,
    saving: AtomicBool,
    reload: Arc<Notify>,
}

pub struct Manager {
    state: Arc<Settings>,
}

impl Manager {
    pub fn load() -> Result<Self> {
        let bootstrap = env::var_os("UNPOPULARR_CONFIG").map(PathBuf::from);
        let path = bootstrap
            .as_deref()
            .unwrap_or(Path::new(DEFAULT_CONFIG_PATH));
        let raw: RawConfig = match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).context("invalid bootstrap configuration")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && bootstrap.is_none() => {
                toml::from_str("[database]\npath='data/unpopularr.db'")?
            }
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
        };
        let base = &raw.database.path;
        ensure!(
            base.file_name().is_some(),
            "Invalid bootstrap database path"
        );
        if let Some(dir) = base.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(dir)?;
        }
        let path = base.with_added_extension("settings.json");
        let token_path = base.with_added_extension("settings-token");
        let token = match env::var("UNPOPULARR_SETTINGS_TOKEN") {
            Ok(key) => key,
            Err(env::VarError::NotPresent) => {
                if !token_path.try_exists()? {
                    let mut bytes = [0u8; 32];
                    getrandom::fill(&mut bytes)
                        .map_err(|_| anyhow::anyhow!("cannot generate access token"))?;
                    let key: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
                    write_private(&token_path, key.as_bytes())?;
                }
                let token = fs::read_to_string(&token_path)?;
                let path = std::path::absolute(&token_path).unwrap_or(token_path);
                let quoted_path = path.display().to_string().replace('\'', "'\\''");
                tracing::info!(
                    "UNPOPULARR_SETTINGS_TOKEN is unset. Using the generated Settings token from {}. \
                     To read it in Docker, replace unpopularr with your container name and run:\n\
                     docker exec unpopularr cat '{quoted_path}'",
                    path.display()
                );
                token.trim().to_owned()
            }
            Err(e) => return Err(e.into()),
        };
        ensure!(
            !token.is_empty() && token.bytes().all(|b| b.is_ascii_graphic()),
            "Settings token must use printable ASCII without whitespace"
        );
        let document = if path.try_exists()? {
            serde_json::from_slice(&fs::read(&path)?).context("invalid saved settings")?
        } else {
            Document {
                refetch_enabled: raw.refetch.is_some(),
                config: raw,
                revision: 0,
            }
        };
        Ok(Self {
            state: Arc::new(Settings {
                document,
                path,
                token,
                saving: AtomicBool::new(false),
                reload: Arc::new(Notify::new()),
            }),
        })
    }

    pub fn config(&self) -> Result<AppConfig> {
        self.state.document.effective()
    }
    pub fn reload(&self) -> Arc<Notify> {
        self.state.reload.clone()
    }
    pub fn routes(self) -> Router {
        Router::new()
            .route("/api/v1/settings", get(read).put(save))
            .route("/api/v1/settings/test", post(test_connection))
            .route_layer(middleware::from_fn_with_state(
                self.state.clone(),
                authorize,
            ))
            .with_state(self.state)
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

async fn authorize(State(state): State<Arc<Settings>>, request: Request, next: Next) -> Response {
    let mut response = if request
        .headers()
        .get("x-unpopularr-token")
        .is_some_and(|key| key.as_bytes() == state.token.as_bytes())
    {
        next.run(request).await
    } else {
        failure(StatusCode::UNAUTHORIZED, "Invalid Settings token")
    };
    response.headers_mut().insert(
        CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

fn failure(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"error":message}))).into_response()
}

impl Document {
    fn effective(&self) -> Result<AppConfig> {
        let mut raw = self.config.clone();
        if !self.refetch_enabled {
            raw.refetch = None;
        }
        raw.validate(&|name| env::var(name))
    }

    fn public(&self) -> Self {
        let mut copy = self.clone();
        for endpoint in copy.config.endpoints() {
            endpoint.key.clear();
            endpoint.env.clear();
        }
        copy
    }

    fn prepare(&mut self, stored: &Self) -> Result<()> {
        let mut previous = stored.config.clone();
        let endpoints = previous.endpoints();
        for endpoint in self.config.endpoints() {
            endpoint.env.clear();
            if endpoint.key.is_empty() {
                let old = endpoints
                    .iter()
                    .find(|old| {
                        old.kind == endpoint.kind
                            && old.id == endpoint.id
                            && old.url == endpoint.url
                    })
                    .with_context(|| {
                        format!(
                            "Enter an API key for {}. Changed addresses or IDs require a new key.",
                            endpoint.id
                        )
                    })?;
                endpoint.key.clone_from(old.key);
                endpoint.env.clone_from(old.env);
            }
        }
        let config = &self.config;
        ensure!(
            !config.instances.is_empty(),
            "Add at least one library connection"
        );
        ensure!(
            config.sync.interval_seconds <= 31_536_000
                && config
                    .playback
                    .iter()
                    .all(|p| p.interval_seconds <= 31_536_000),
            "Sync intervals cannot exceed one year"
        );
        ensure!(
            config.database.path.file_name().is_some() && !config.database.path.is_dir(),
            "Choose a database file path"
        );
        ensure!(
            !self.refetch_enabled || config.refetch.is_some(),
            "Refetch intervals are required"
        );
        config.clone().validate(&|name| env::var(name))?;
        Ok(())
    }
}

struct Endpoint<'a> {
    kind: &'static str,
    id: &'a str,
    url: &'a Url,
    env: &'a mut String,
    key: &'a mut String,
}

impl RawConfig {
    fn endpoints(&mut self) -> Vec<Endpoint<'_>> {
        let mut result = Vec::new();
        for instance in &mut self.instances {
            result.push(Endpoint {
                kind: instance.kind.as_str(),
                id: &instance.id,
                url: &instance.base_url,
                env: &mut instance.api_key_env,
                key: &mut instance.api_key,
            });
        }
        for p in &mut self.playback {
            result.push(Endpoint {
                kind: p.provider.as_str(),
                id: &p.id,
                url: &p.base_url,
                env: &mut p.api_key_env,
                key: &mut p.api_key,
            });
        }
        if let Some(r) = &mut self.refetch {
            for p in &mut r.prowlarr {
                result.push(Endpoint {
                    kind: "prowlarr",
                    id: &p.id,
                    url: &p.base_url,
                    env: &mut p.api_key_env,
                    key: &mut p.api_key,
                });
            }
        }
        result
    }
}

async fn read(State(state): State<Arc<Settings>>) -> Json<Document> {
    Json(state.document.public())
}

async fn save(State(state): State<Arc<Settings>>, Json(mut doc): Json<Document>) -> Response {
    if let Err(error) = doc.prepare(&state.document) {
        return failure(StatusCode::UNPROCESSABLE_ENTITY, &error.to_string());
    }
    if doc.revision != state.document.revision || state.saving.swap(true, Ordering::AcqRel) {
        return failure(
            StatusCode::CONFLICT,
            "Settings have changed. Reload before saving.",
        );
    }
    doc.revision += 1;
    let path = state.path.clone();
    let result = tokio::task::spawn_blocking(move || {
        write_private(&path, &serde_json::to_vec_pretty(&doc)?)
    })
    .await;
    if !matches!(result, Ok(Ok(()))) {
        state.saving.store(false, Ordering::Release);
        return failure(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Cannot write settings. Check data directory permissions.",
        );
    }
    state.reload.notify_one();
    StatusCode::NO_CONTENT.into_response()
}

#[derive(Deserialize)]
struct TestRequest {
    kind: String,
    id: String,
    base_url: Url,
    #[serde(default)]
    api_key: String,
}

async fn test_connection(
    State(state): State<Arc<Settings>>,
    Json(input): Json<TestRequest>,
) -> Response {
    match probe(&state.document, input).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => failure(StatusCode::UNPROCESSABLE_ENTITY, &e.to_string()),
    }
}

async fn probe(stored: &Document, input: TestRequest) -> Result<()> {
    let key = if input.api_key.is_empty() {
        let mut config = stored.config.clone();
        let old = config
            .endpoints()
            .into_iter()
            .find(|e| e.kind == input.kind && e.id == input.id && *e.url == input.base_url)
            .context("Enter an API key to test this address")?;
        resolve_key(old.id, old.env, old.key, &|name| env::var(name))?
    } else {
        input.api_key
    };
    let url = normalize_base_url(input.base_url, "Service URL")?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let path = match input.kind.as_str() {
        "sonarr" | "radarr" => "api/v3/system/status",
        "lidarr" | "prowlarr" => "api/v1/system/status",
        "tautulli" => "api/v2",
        "jellystat" => "api/getLibraries",
        _ => bail!("Unsupported service"),
    };
    let request = client.get(url.join(path)?);
    let tautulli = input.kind == "tautulli";
    let request = if tautulli {
        request.query(&[("apikey", key.as_str()), ("cmd", "get_server_info")])
    } else if input.kind == "jellystat" {
        request.header("X-API-Token", key)
    } else {
        request.header("X-Api-Key", key)
    };
    let response = request
        .send()
        .await
        .context("Cannot reach service. Check the address, network and TLS certificate.")?;
    ensure!(
        response.status().is_success(),
        "Service returned HTTP {}. Check the API key and direct API address.",
        response.status()
    );
    let body: Value = response
        .json()
        .await
        .context("Expected a JSON API response. Check for a login proxy.")?;
    if tautulli {
        ensure!(
            body["response"]["result"] == "success",
            "Tautulli rejected the request. Check the API key."
        );
    } else if input.kind == "jellystat" {
        ensure!(body.is_array(), "Expected a Jellystat library list");
    } else {
        ensure!(
            body["appName"]
                .as_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(&input.kind)),
            "The service did not identify itself as {}",
            input.kind
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Result<Document> {
        let config = toml::from_str(
            r#"
[database]
path="library.db"
[[instances]]
kind="sonarr"
id="shows"
name="Shows"
base_url="http://sonarr:8989"
api_key="private-value"
[[playback]]
id="plex"
provider="tautulli"
base_url="http://tautulli:8181"
api_key="private-playback"
[[playback]]
id="jellyfin"
provider="jellystat"
base_url="http://jellystat:3000"
api_key="private-jellystat"
[refetch]
[[refetch.prowlarr]]
id="indexers"
base_url="http://prowlarr:9696"
api_key="private-indexers"
"#,
        )?;
        Ok(Document {
            config,
            refetch_enabled: true,
            revision: 1,
        })
    }

    #[test]
    fn rejects_duplicate_playback_ids() -> Result<()> {
        let mut doc = sample()?;
        doc.config.playback[1].id = "plex".into();
        assert!(
            doc.effective()
                .expect_err("duplicate")
                .to_string()
                .contains("duplicate playback")
        );
        Ok(())
    }

    #[test]
    fn settings_keep_secrets_private_across_saves() -> Result<()> {
        let original = sample()?;
        let mut draft = original.public();
        assert!(!serde_json::to_string(&draft)?.contains("private-"));
        draft.config.instances[0].api_key_env = "UNPOPULARR_SETTINGS_TOKEN".into();
        draft.prepare(&original)?;
        assert!(draft.config.instances[0].api_key_env.is_empty());
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("settings.json");
        write_private(&path, &serde_json::to_vec(&draft)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o077, 0);
        }
        let mut saved: Document = serde_json::from_slice(&fs::read(path)?)?;
        saved.refetch_enabled = false;
        assert!(saved.effective()?.refetch.is_none());
        saved.refetch_enabled = true;
        let config = saved.effective()?;
        assert_eq!(config.instances[0].api_key, "private-value");
        assert_eq!(
            config.playback.first().context("playback")?.source.api_key,
            "private-playback"
        );
        assert_eq!(config.playback[1].source.api_key, "private-jellystat");
        assert_eq!(
            config.refetch.context("refetch")?.prowlarr[0].api_key,
            "private-indexers"
        );
        Ok(())
    }

    #[test]
    fn credentials_are_bound_to_the_original_service() -> Result<()> {
        let original = sample()?;
        let mut draft = original.public();
        draft.config.instances[0].base_url = Url::parse("https://different.example")?;
        assert!(draft.prepare(&original).is_err());
        draft.config.instances[0].api_key = "new-key".into();
        draft.prepare(&original)?;
        assert_eq!(draft.effective()?.instances[0].api_key, "new-key");
        let mut draft = original.public();
        draft.config.instances[0].kind = crate::instances::InstanceKind::Radarr;
        assert!(draft.prepare(&original).is_err());
        Ok(())
    }

    #[test]
    fn validates_schedules_and_optional_sections_before_save() -> Result<()> {
        let original = sample()?;
        let mut draft = original.public();
        draft.config.sync.storage_interval_seconds = 0;
        assert!(draft.prepare(&original).is_err());
        let mut draft = original.public();
        draft.config.sync.interval_seconds = 0;
        assert!(draft.prepare(&original).is_err());
        let mut draft = original.public();
        draft
            .config
            .refetch
            .as_mut()
            .context("refetch")?
            .search_interval_seconds = 0;
        assert!(draft.prepare(&original).is_err());
        let mut draft = original.public();
        draft.config.instances.clear();
        assert!(draft.prepare(&original).is_err());
        Ok(())
    }
}
