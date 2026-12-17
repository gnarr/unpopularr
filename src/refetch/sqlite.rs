use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool, SqliteTransaction};

use super::{
    Score,
    inventory::{self, Target},
    worker::Job,
};
use crate::{config::RefetchConfig, instances::Instance};

#[derive(Clone)]
pub struct RefetchRepository {
    pool: SqlitePool,
    configuration: u64,
    interval_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    score: Option<u8>,
    scored_at: Option<DateTime<Utc>>,
    covered: usize,
    total: usize,
    failures: usize,
}

#[derive(Debug, Serialize)]
pub struct Overview {
    items: BTreeMap<String, Summary>,
}

impl Overview {
    pub(crate) fn score(&self, parent: &str) -> Option<u8> {
        self.items.get(parent)?.score
    }
}

#[derive(Debug, Serialize)]
pub struct RefetchDetails {
    summary: Summary,
    children: BTreeMap<String, Child>,
    queued: usize,
}

#[derive(Debug, Serialize)]
struct Child {
    summary: Summary,
    samples: Vec<Sample>,
    failure: Option<Failure>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Sample {
    pub episode: Option<i64>,
    pub instance_id: String,
    pub scored_at: DateTime<Utc>,
    #[serde(flatten)]
    pub result: Score,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Failure {
    message: String,
    failed_at: DateTime<Utc>,
    retry_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    current_target: Option<String>,
    completed_searches: usize,
    rated: usize,
    unrated: usize,
    failures: usize,
    oldest_score_at: Option<DateTime<Utc>>,
    next_search_at: Option<DateTime<Utc>>,
}

#[derive(FromRow)]
struct Status {
    target_id: String,
    score: Option<u8>,
    scored_at: Option<i64>,
    evidence: Option<String>,
    message: Option<String>,
    failed_at: Option<i64>,
    retry_at: Option<i64>,
    queued: bool,
}

#[derive(FromRow)]
pub(super) struct Scheduler {
    pub generation: i64,
    next_search_at: i64,
    lease_until: i64,
    last_reserved_at: Option<i64>,
    job: Option<String>,
}

impl Scheduler {
    pub fn job(&self) -> Result<Option<Job>> {
        self.job
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .context("decode refetch work")
    }
}

#[derive(Serialize)]
struct Candidate<'a> {
    id: &'a str,
    coverage: String,
    reclaim: Option<u8>,
}

impl RefetchRepository {
    pub fn new(pool: SqlitePool, config: &RefetchConfig, instances: &[Instance]) -> Self {
        Self {
            pool,
            configuration: inventory::configuration_key(config, instances),
            interval_ms: i64::try_from(config.search_interval.as_millis()).unwrap_or(i64::MAX),
        }
    }

    pub async fn overview(&self) -> Result<Overview> {
        self.overview_for(None).await
    }

    pub(crate) async fn overview_for(&self, parent: Option<&str>) -> Result<Overview> {
        let targets = self.targets(parent).await?;
        let mut items = BTreeMap::<_, Summary>::new();
        for row in self.statuses(&targets, false).await? {
            let target = &targets[&row.target_id];
            items.entry(target.parent.clone()).or_default().include(
                row.score,
                row.scored_at,
                row.message.is_some(),
            );
        }
        for summary in items.values_mut() {
            summary.finish();
        }
        Ok(Overview { items })
    }

    pub async fn details(&self, parent: &str) -> Result<RefetchDetails> {
        let targets = self.targets(Some(parent)).await?;
        let mut details = RefetchDetails {
            summary: Summary::default(),
            children: BTreeMap::new(),
            queued: 0,
        };
        for row in self.statuses(&targets, true).await? {
            let target = &targets[&row.target_id];
            let samples: Vec<Sample> = row
                .evidence
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?
                .unwrap_or_default();
            let failed = row.message.is_some();
            let summary = Summary {
                score: row.score,
                scored_at: row.scored_at.and_then(DateTime::from_timestamp_millis),
                covered: samples.len(),
                total: target.units(),
                failures: usize::from(failed),
            };
            details.summary.include(row.score, row.scored_at, failed);
            details.queued += usize::from(row.queued);
            details.children.insert(
                target.child.clone(),
                Child {
                    summary,
                    samples,
                    failure: row.message.zip(row.failed_at).zip(row.retry_at).and_then(
                        |((message, failed_at), retry_at)| {
                            Some(Failure {
                                message,
                                failed_at: DateTime::from_timestamp_millis(failed_at)?,
                                retry_at: DateTime::from_timestamp_millis(retry_at)?,
                            })
                        },
                    ),
                },
            );
        }
        details.summary.finish();
        Ok(details)
    }

    pub async fn enqueue(&self, parent: &str) -> Result<usize> {
        let targets = self.targets(Some(parent)).await?;
        if targets.is_empty() {
            return Ok(0);
        }
        sqlx::query(
            "INSERT OR IGNORE INTO refetch_requests (target_id, requested_at)
             SELECT value, ?2 FROM json_each(?1)",
        )
        .bind(serde_json::to_string(&targets.keys().collect::<Vec<_>>())?)
        .bind(Utc::now().timestamp_millis())
        .execute(&self.pool)
        .await?;
        Ok(targets.len())
    }

    pub async fn activity(&self) -> Result<Activity> {
        let targets = self.targets(None).await?;
        let statuses = self.statuses(&targets, false).await?;
        let scheduler = self.scheduler().await?;
        let job = scheduler.job()?.filter(|job| self.current(&targets, job));
        let now = Utc::now().timestamp_millis();
        let eligible_at = statuses
            .iter()
            .map(|status| status.retry_at.unwrap_or(now).max(now))
            .min();
        let next_search = eligible_at.map(|eligible| eligible.max(self.ready_at(&scheduler)));
        let rated = statuses.iter().filter(|row| row.score.is_some()).count();
        Ok(Activity {
            current_target: job.as_ref().map(|job| job.target_id.clone()),
            completed_searches: job.as_ref().map_or(0, |job| job.completed_searches),
            rated,
            unrated: statuses.len() - rated,
            failures: statuses.iter().filter(|row| row.message.is_some()).count(),
            oldest_score_at: statuses
                .iter()
                .filter_map(|row| row.scored_at)
                .min()
                .and_then(DateTime::from_timestamp_millis),
            next_search_at: next_search.and_then(DateTime::from_timestamp_millis),
        })
    }

    pub(super) async fn targets(&self, parent: Option<&str>) -> Result<BTreeMap<String, Target>> {
        inventory::targets(&self.pool, parent).await
    }

    #[cfg(test)]
    pub(crate) async fn coverage_key(&self, id: &str) -> Result<String> {
        Ok(self.coverage(&self.targets(None).await?[id]))
    }

    pub(super) fn coverage(&self, target: &Target) -> String {
        target.key(self.configuration)
    }

    pub(super) fn current(&self, targets: &BTreeMap<String, Target>, job: &Job) -> bool {
        targets
            .get(&job.target_id)
            .is_some_and(|target| self.coverage(target) == job.coverage)
    }

    fn candidates(
        &self,
        targets: &BTreeMap<String, Target>,
        reclaim: &BTreeMap<String, Option<u8>>,
    ) -> Result<String> {
        let candidates: Vec<_> = targets
            .values()
            .map(|target| Candidate {
                id: &target.id,
                coverage: self.coverage(target),
                reclaim: reclaim.get(&target.parent).copied().flatten(),
            })
            .collect();
        Ok(serde_json::to_string(&candidates)?)
    }

    async fn statuses(
        &self,
        targets: &BTreeMap<String, Target>,
        evidence: bool,
    ) -> Result<Vec<Status>> {
        Ok(sqlx::query_as(
            r#"
            SELECT candidate.value ->> 'id' AS target_id, score.score, score.scored_at,
                   CASE WHEN ?2 THEN score.evidence END AS evidence,
                   failure.message, failure.failed_at, failure.retry_at,
                   request.target_id IS NOT NULL AS queued
            FROM json_each(?1) AS candidate
            LEFT JOIN refetch_scores AS score
                ON score.target_id = candidate.value ->> 'id'
               AND score.coverage_key = candidate.value ->> 'coverage'
            LEFT JOIN refetch_failures AS failure
                ON failure.target_id = candidate.value ->> 'id'
               AND failure.coverage_key = candidate.value ->> 'coverage'
            LEFT JOIN refetch_requests AS request
                ON request.target_id = candidate.value ->> 'id'
            "#,
        )
        .bind(self.candidates(targets, &BTreeMap::new())?)
        .bind(evidence)
        .fetch_all(&self.pool)
        .await?)
    }

    pub(super) async fn choose(
        &self,
        targets: &BTreeMap<String, Target>,
        reclaim: &BTreeMap<String, Option<u8>>,
        now: i64,
    ) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            r#"
            SELECT candidate.value ->> 'id' AS target_id
            FROM json_each(?1) AS candidate
            LEFT JOIN refetch_scores AS score
                ON score.target_id = candidate.value ->> 'id'
               AND score.coverage_key = candidate.value ->> 'coverage'
            LEFT JOIN refetch_failures AS failure
                ON failure.target_id = candidate.value ->> 'id'
               AND failure.coverage_key = candidate.value ->> 'coverage'
            LEFT JOIN refetch_requests AS request
                ON request.target_id = candidate.value ->> 'id'
            WHERE failure.retry_at IS NULL OR failure.retry_at <= ?2
            ORDER BY request.requested_at ASC NULLS LAST,
                     score.scored_at ASC NULLS FIRST,
                     candidate.value ->> 'reclaim' DESC NULLS LAST,
                     target_id ASC
            LIMIT 1
            "#,
        )
        .bind(self.candidates(targets, reclaim)?)
        .bind(now)
        .fetch_optional(&self.pool)
        .await?)
    }

    pub(super) async fn scheduler(&self) -> Result<Scheduler> {
        Ok(sqlx::query_as("SELECT generation, next_search_at, lease_until, last_reserved_at, job FROM refetch_scheduler WHERE id = 1")
            .fetch_one(&self.pool).await?)
    }

    pub(super) fn ready_at(&self, scheduler: &Scheduler) -> i64 {
        let interval_ends = scheduler
            .last_reserved_at
            .map_or(0, |time| time.saturating_add(self.interval_ms));
        scheduler
            .next_search_at
            .max(scheduler.lease_until)
            .max(interval_ends)
    }

    pub(super) async fn reserve(
        &self,
        scheduler: &Scheduler,
        job: &Job,
        now: i64,
        lease_until: i64,
    ) -> Result<Option<i64>> {
        Ok(sqlx::query_scalar(
            r#"
            UPDATE refetch_scheduler
            SET generation = generation + 1, lease_until = ?1, job = ?2, last_reserved_at = ?4
            WHERE id = 1 AND generation = ?3 AND lease_until <= ?4 AND next_search_at <= ?4
                AND (last_reserved_at IS NULL OR last_reserved_at <= ?4 - ?5)
            RETURNING generation
            "#,
        )
        .bind(lease_until)
        .bind(serde_json::to_string(job)?)
        .bind(scheduler.generation)
        .bind(now)
        .bind(self.interval_ms)
        .fetch_optional(&self.pool)
        .await?)
    }

    pub(super) async fn save_step(
        &self,
        generation: i64,
        job: &Job,
        next: i64,
        samples: Option<&[Sample]>,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        release(&mut tx, generation, next, job, samples.is_some()).await?;
        if let Some(samples) = samples {
            let score = samples
                .iter()
                .map(|sample| sample.result.score)
                .min()
                .context("successful calculation has no coverage")?;
            let scored_at = samples
                .iter()
                .map(|sample| sample.scored_at.timestamp_millis())
                .min()
                .context("successful calculation has no timestamp")?;
            sqlx::query(
                r#"
                INSERT INTO refetch_scores(target_id, coverage_key, score, scored_at, evidence)
                VALUES (?1, ?2, ?3, ?4, ?5)
                ON CONFLICT(target_id) DO UPDATE SET coverage_key = excluded.coverage_key,
                    score = excluded.score, scored_at = excluded.scored_at, evidence = excluded.evidence
                "#,
            ).bind(&job.target_id).bind(&job.coverage).bind(score).bind(scored_at)
                .bind(serde_json::to_string(samples)?).execute(&mut *tx).await?;
            sqlx::query("DELETE FROM refetch_failures WHERE target_id = ?1")
                .bind(&job.target_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub(super) async fn fail(
        &self,
        generation: i64,
        job: &Job,
        next: i64,
        now: i64,
        retry_at: i64,
        message: &str,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        release(&mut tx, generation, next, job, true).await?;
        sqlx::query(
            r#"
            INSERT INTO refetch_failures(target_id, coverage_key, failed_at, retry_at, attempts, message)
            VALUES (?1, ?2, ?3, ?4, 1, ?5)
            ON CONFLICT(target_id) DO UPDATE SET coverage_key = excluded.coverage_key,
              failed_at = excluded.failed_at, retry_at = excluded.retry_at, message = excluded.message,
              attempts = CASE WHEN coverage_key = excluded.coverage_key THEN attempts + 1 ELSE 1 END
            "#,
        ).bind(&job.target_id).bind(&job.coverage).bind(now).bind(retry_at).bind(message)
            .execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    pub(super) async fn failure_count(&self, job: &Job) -> Result<u32> {
        Ok(sqlx::query_scalar(
            "SELECT attempts FROM refetch_failures WHERE target_id = ?1 AND coverage_key = ?2",
        )
        .bind(&job.target_id)
        .bind(&job.coverage)
        .fetch_optional(&self.pool)
        .await?
        .unwrap_or(0))
    }
}

async fn release(
    tx: &mut SqliteTransaction<'_>,
    generation: i64,
    next: i64,
    job: &Job,
    finished: bool,
) -> Result<()> {
    let next_job = (!finished)
        .then_some(job)
        .map(serde_json::to_string)
        .transpose()?;
    let update = sqlx::query("UPDATE refetch_scheduler SET lease_until = 0, next_search_at = ?1, job = ?2 WHERE id = 1 AND generation = ?3")
        .bind(next).bind(next_job).bind(generation)
        .execute(&mut **tx).await?;
    ensure!(
        update.rows_affected() == 1,
        "refetch scheduler lease was replaced"
    );
    if finished {
        sqlx::query("DELETE FROM refetch_requests WHERE target_id = ?1")
            .bind(&job.target_id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

impl Summary {
    fn include(&mut self, score: Option<u8>, scored_at: Option<i64>, failed: bool) {
        self.total += 1;
        self.failures += usize::from(failed);
        if let Some(score) = score {
            self.covered += 1;
            self.score = Some(self.score.map_or(score, |previous| previous.min(score)));
        }
        if let Some(time) = scored_at.and_then(DateTime::from_timestamp_millis) {
            self.scored_at = Some(self.scored_at.map_or(time, |previous| previous.min(time)));
        }
    }

    fn finish(&mut self) {
        if self.covered < self.total {
            self.score = None;
            self.scored_at = None;
        }
    }
}
