use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use reqwest::Client;
use serde::Deserialize;
use url::Url;

use super::get;
use crate::{
    config::{ProwlarrConfig, RefetchConfig},
    refetch::Source,
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Protocol {
    #[serde(alias = "TorrentDownloadProtocol")]
    Torrent,
    #[serde(alias = "UsenetDownloadProtocol")]
    Usenet,
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
pub(super) struct ArrIndexer {
    id: i64,
    protocol: Protocol,
    fields: Vec<Field>,
}

#[derive(Deserialize)]
struct Field {
    name: String,
    value: Option<serde_json::Value>,
}

impl ArrIndexer {
    fn field(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|field| field.name == name)?
            .value
            .as_ref()?
            .as_str()
    }

    fn feed_id(&self) -> Option<(Url, i64)> {
        let mut feed = Url::parse(self.field("baseUrl")?).ok()?;
        if self
            .field("apiPath")
            .is_some_and(|path| path.trim_matches('/') != "api")
            || feed.query().is_some()
            || feed.fragment().is_some()
        {
            return None;
        }
        let path = feed.path().trim_end_matches('/');
        let (prefix, id) = path.rsplit_once('/')?;
        let id = id.parse::<i64>().ok().filter(|id| *id > 0)?;
        let prefix = format!("{prefix}/");
        feed.set_path(&prefix);
        Some((feed, id))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProwlarrIndexer {
    id: i64,
    definition_name: Option<String>,
    implementation: String,
    protocol: Protocol,
    privacy: Privacy,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Privacy {
    Public,
    SemiPrivate,
    Private,
    #[serde(other)]
    Unknown,
}

pub(super) struct Metadata {
    feeds: Vec<Feed>,
    interval: Duration,
    retry: Duration,
    usenet_groups: BTreeMap<String, String>,
}

struct Feed {
    config: ProwlarrConfig,
    indexers: BTreeMap<i64, ProwlarrIndexer>,
    expires: Instant,
    refresh_after: Instant,
}

impl Metadata {
    pub(super) fn new(config: &RefetchConfig) -> Self {
        let now = Instant::now();
        let feeds = config
            .prowlarr
            .iter()
            .cloned()
            .map(|config| Feed {
                config,
                indexers: BTreeMap::new(),
                expires: now,
                refresh_after: now,
            })
            .collect();
        Self {
            feeds,
            interval: config.metadata_interval,
            retry: config.retry_interval,
            usenet_groups: config.usenet_groups.clone(),
        }
    }

    pub(super) async fn refresh(&mut self, client: &Client) {
        for feed in &mut self.feeds {
            if Instant::now() < feed.refresh_after {
                continue;
            }
            match get::<Vec<ProwlarrIndexer>>(
                client,
                &feed.config.base_url,
                &feed.config.api_key,
                "api/v1/indexer",
                &[],
                Duration::from_secs(30),
            )
            .await
            {
                Ok(indexers) => {
                    let mut unique = BTreeMap::new();
                    let mut ambiguous = std::collections::BTreeSet::new();
                    for indexer in indexers {
                        let id = indexer.id;
                        if unique.insert(id, indexer).is_some() {
                            ambiguous.insert(id);
                        }
                    }
                    unique.retain(|id, _| !ambiguous.contains(id));
                    feed.indexers = unique;
                    feed.expires = Instant::now() + self.interval;
                    feed.refresh_after = feed.expires;
                }
                Err(error) => {
                    let retry = error
                        .retry_at
                        .and_then(|time| (time - chrono::Utc::now()).to_std().ok())
                        .unwrap_or_default();
                    feed.refresh_after = Instant::now() + self.retry.max(retry);
                    tracing::warn!(prowlarr = %feed.config.id, %error, "refetch metadata refresh failed");
                }
            }
        }
    }

    pub(super) fn classify(
        &self,
        instance_id: &str,
        indexers: &[ArrIndexer],
        id: i64,
        protocol: Protocol,
    ) -> Option<(Source, String)> {
        match protocol {
            Protocol::Usenet => {
                let group = self.usenet_groups.get(&format!("{instance_id}/{id}"));
                return Some((
                    Source::Usenet,
                    group.map_or_else(|| "usenet".into(), |group| format!("usenet:{group}")),
                ));
            }
            Protocol::Unknown => return None,
            Protocol::Torrent => {}
        }
        let unknown = || Some((Source::Unknown, "unverified-torrent".into()));
        let mut matches = indexers
            .iter()
            .filter(|indexer| indexer.id == id && indexer.protocol == protocol);
        let (Some(indexer), None) = (matches.next(), matches.next()) else {
            return unknown();
        };
        let Some((base, remote_id)) = indexer.feed_id() else {
            return unknown();
        };
        // The numeric IDs belong to the server identified by the configured
        // feed URL. Matching an API key supports aliases used inside Docker.
        let exact: Vec<_> = self
            .feeds
            .iter()
            .filter(|feed| feed.config.base_url == base)
            .collect();
        let candidates = if exact.is_empty() {
            self.feeds
                .iter()
                .filter(|feed| indexer.field("apiKey") == Some(feed.config.api_key.as_str()))
                .collect()
        } else {
            exact
        };
        let [feed] = candidates.as_slice() else {
            return unknown();
        };
        if Instant::now() >= feed.expires {
            return unknown();
        }
        let Some(remote) = feed
            .indexers
            .get(&remote_id)
            .filter(|indexer| indexer.protocol == protocol)
        else {
            return unknown();
        };
        let Some(definition) = remote
            .definition_name
            .as_ref()
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty())
        else {
            return unknown();
        };
        // Generic definitions can point at arbitrary providers. Only built-in
        // tracker definitions give us a stable identity across Prowlarrs.
        if matches!(remote.implementation.as_str(), "Torznab" | "Newznab")
            || matches!(
                definition.as_str(),
                "torznab" | "newznab" | "generic torznab"
            )
        {
            return unknown();
        }
        let source = match remote.privacy {
            Privacy::Public => Source::Public,
            Privacy::SemiPrivate => Source::SemiPrivate,
            Privacy::Private => Source::Private,
            Privacy::Unknown => return unknown(),
        };
        if self
            .feeds
            .iter()
            .filter(|feed| Instant::now() < feed.expires)
            .flat_map(|feed| feed.indexers.values())
            .any(|other| {
                other.protocol == protocol
                    && other
                        .definition_name
                        .as_ref()
                        .is_some_and(|value| value.trim().eq_ignore_ascii_case(&definition))
                    && other.privacy != remote.privacy
            })
        {
            return unknown();
        }
        Some((source, format!("tracker:{definition}")))
    }
}
