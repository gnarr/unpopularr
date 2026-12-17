use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
    time::Duration,
};

use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{
    RefetchRepository, Search, SearchClient, SearchError, calculate,
    inventory::{self, Owned, Target},
    sqlite::Sample,
};

#[cfg(test)]
mod tests;
use crate::{catalog::CatalogService, config::RefetchConfig, instances::Instance};

const TICK: Duration = Duration::from_secs(10);
const MAX_STEP: Duration = Duration::from_secs(300);
const WHOLE_ITEM: i64 = -1;

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct Job {
    pub target_id: String,
    pub coverage: String,
    pub completed_searches: usize,
    instances: VecDeque<String>,
    fallback: VecDeque<(i64, i64)>,
    best: BTreeMap<i64, Sample>,
}

impl Job {
    fn new(target: &Target, coverage: String) -> Self {
        Self {
            target_id: target.id.clone(),
            coverage,
            completed_searches: 0,
            instances: target.instances.keys().cloned().collect(),
            fallback: VecDeque::new(),
            best: BTreeMap::new(),
        }
    }

    fn record(
        &mut self,
        instance_id: &str,
        episode: Option<i64>,
        result: super::Score,
        scored_at: DateTime<Utc>,
    ) {
        let candidate = Sample {
            instance_id: instance_id.to_owned(),
            episode,
            result,
            scored_at: DateTime::from_timestamp_millis(scored_at.timestamp_millis())
                .unwrap_or(scored_at),
        };
        let value = self
            .best
            .entry(episode.unwrap_or(WHOLE_ITEM))
            .or_insert_with(|| candidate.clone());
        if candidate.result.score > value.result.score {
            *value = candidate;
        }
    }
}

pub struct RefetchWorker {
    repository: RefetchRepository,
    client: SearchClient,
    catalog: CatalogService,
    instances: Arc<Vec<Instance>>,
    interval: Duration,
    retry: Duration,
}

impl RefetchWorker {
    pub fn new(
        repository: RefetchRepository,
        catalog: CatalogService,
        instances: Arc<Vec<Instance>>,
        config: &RefetchConfig,
    ) -> Result<Self> {
        Ok(Self {
            repository,
            client: SearchClient::new(config)?,
            catalog,
            instances,
            interval: config.search_interval,
            retry: config.retry_interval,
        })
    }

    pub async fn run(mut self) {
        loop {
            self.client.refresh_metadata().await;
            match self.tick().await {
                Ok(delay) => tokio::time::sleep(delay).await,
                Err(error) => {
                    tracing::warn!(%error, "refetch scheduler step failed");
                    tokio::time::sleep(TICK).await;
                }
            }
        }
    }

    async fn tick(&self) -> Result<Duration> {
        let now = Utc::now().timestamp_millis();
        let state = self.repository.scheduler().await?;
        let wait_until = self.repository.ready_at(&state);
        if wait_until > now {
            return Ok(TICK.min(Duration::from_millis((wait_until - now) as u64)));
        }
        let targets = self.repository.targets(None).await?;
        if targets.is_empty() {
            return Ok(TICK);
        }
        let mut job = if let Some(job) = state
            .job()?
            .filter(|job| self.repository.current(&targets, job))
        {
            job
        } else {
            let reclaim = self
                .catalog
                .all_content()
                .await?
                .into_iter()
                .map(|mut item| {
                    let (parent, score) = inventory::reclaim(&mut item);
                    (parent, *score)
                })
                .collect();
            let Some(id) = self.repository.choose(&targets, &reclaim, now).await? else {
                return Ok(TICK);
            };
            let target = &targets[&id];
            Job::new(target, self.repository.coverage(target))
        };
        let now = Utc::now().timestamp_millis();
        let lease = after(now, MAX_STEP + self.interval + Duration::from_secs(30));
        let Some(generation) = self.repository.reserve(&state, &job, now, lease).await? else {
            return Ok(TICK);
        };
        let target = &targets[&job.target_id];
        let result = tokio::time::timeout(MAX_STEP, self.step(target, &mut job))
            .await
            .unwrap_or_else(|_| Err(SearchError::timed_out()));
        let now = Utc::now().timestamp_millis();
        let next = after(now, self.interval);
        match result {
            Ok(()) if !job.instances.is_empty() => {
                self.repository
                    .save_step(generation, &job, next, None)
                    .await?
            }
            Ok(()) => {
                let samples: Vec<_> = job.best.values().cloned().collect();
                anyhow::ensure!(
                    samples.len() == target.units(),
                    "refetch coverage changed during calculation"
                );
                self.repository
                    .save_step(generation, &job, next, Some(&samples))
                    .await?;
            }
            Err(error) => {
                let attempts = self.repository.failure_count(&job).await?;
                let backoff = self.retry * (1 << attempts.min(6));
                let upstream = error.retry_at.map_or(0, |time| time.timestamp_millis());
                let mut retry_at = after(now, backoff).max(upstream);
                let mut next = next.max(upstream);
                if error.global_backoff {
                    next = next.max(after(now, self.retry));
                }
                if error.global_backoff || error.retry_at.is_some() {
                    // Give other targets a search slot before the failing target is eligible again.
                    retry_at = retry_at.max(after(next, self.interval.max(TICK)));
                }
                self.repository
                    .fail(generation, &job, next, now, retry_at, &error.message)
                    .await?;
            }
        }
        Ok(self.interval.min(TICK))
    }

    async fn step(&self, target: &Target, job: &mut Job) -> Result<(), SearchError> {
        let instance_id = job
            .instances
            .front()
            .cloned()
            .ok_or_else(|| SearchError::new("Search plan has no configured instance"))?;
        let instance = self
            .instances
            .iter()
            .find(|instance| instance.id == instance_id)
            .ok_or_else(|| SearchError::new("Instance configuration changed"))?;
        if let Some((number, id)) = job.fallback.pop_front() {
            let result = self.client.search(instance, Search::Episode(id)).await?;
            job.record(
                &instance_id,
                Some(number),
                calculate(
                    &result
                        .into_iter()
                        .map(|item| item.release)
                        .collect::<Vec<_>>(),
                ),
                Utc::now(),
            );
        } else if let Some(season) = target.season {
            self.season(
                instance,
                target,
                &target.instances[&instance_id],
                season,
                job,
            )
            .await?;
        } else {
            let id = self.client.resolve(instance, &target.foreign_id).await?;
            let search = match target.kind {
                inventory::Kind::Movie => Search::Movie(id),
                inventory::Kind::Album => Search::Album(id),
                inventory::Kind::Season => return Err(SearchError::new("Missing season number")),
            };
            let result = self.client.search(instance, search).await?;
            job.record(
                &instance_id,
                None,
                calculate(
                    &result
                        .into_iter()
                        .map(|item| item.release)
                        .collect::<Vec<_>>(),
                ),
                Utc::now(),
            );
        }
        job.completed_searches += 1;
        if job.fallback.is_empty() {
            job.instances.pop_front();
        }
        Ok(())
    }

    async fn season(
        &self,
        instance: &Instance,
        target: &Target,
        owned: &Owned,
        season: i64,
        job: &mut Job,
    ) -> Result<(), SearchError> {
        if owned.episodes.is_empty()
            || i64::try_from(owned.episodes.len()).unwrap_or(i64::MAX) < owned.file_count
        {
            return Err(SearchError::new(
                "Owned episode coverage is incomplete. Run a collection sync",
            ));
        }
        let series = self.client.resolve(instance, &target.foreign_id).await?;
        let episode_ids = self.client.episode_ids(instance, series, season).await?;
        if !owned
            .episodes
            .iter()
            .all(|episode| episode_ids.contains_key(episode))
        {
            return Err(SearchError::new(
                "Owned episodes do not match the upstream season",
            ));
        }
        let releases = self
            .client
            .search(instance, Search::Season { series, season })
            .await?;
        let now = Utc::now();
        for &episode in &owned.episodes {
            let offers: Vec<_> = releases
                .iter()
                .filter(|item| {
                    item.episodes.contains(&episode)
                        || (item.full_season && item.episodes.is_empty())
                })
                .map(|item| item.release.clone())
                .collect();
            let result = calculate(&offers);
            if result.evidence.is_empty() {
                job.fallback.push_back((episode, episode_ids[&episode]));
            } else {
                job.record(&instance.id, Some(episode), result, now);
            }
        }
        Ok(())
    }
}

fn after(now: i64, duration: Duration) -> i64 {
    now.saturating_add(i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
}
