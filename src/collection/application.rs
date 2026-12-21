use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use chrono::Utc;
use futures::{StreamExt, stream};
use tokio::sync::{Mutex, OwnedMutexGuard};
use tracing::{error, info, warn};

use crate::{
    collection::{CollectionRepository, SyncRun, SyncStatus, SyncTrigger},
    instances::{Instance, InstanceKind},
};

use super::adapters::{
    arr::{ArrClient, Storage},
    files::FileProbe,
};

const MAX_CONCURRENT_INSTANCE_SYNCS: usize = 4;

#[derive(Clone)]
pub struct SyncService {
    repository: Arc<dyn CollectionRepository>,
    pub(crate) client: ArrClient,
    instances: Arc<Vec<Instance>>,
    /// Present only when `[media_probe]` is configured.
    probe: Option<Arc<FileProbe>>,
    sync_lock: Arc<Mutex<()>>,
    storage_interval: Duration,
    storage_invalidated: Arc<AtomicBool>,
    storage_cache: Arc<Mutex<Option<(Instant, Storage)>>>,
}

pub enum StartSync {
    Started(SyncRun),
    AlreadyRunning(Option<SyncRun>),
}

impl SyncService {
    pub fn new(
        repository: Arc<dyn CollectionRepository>,
        client: ArrClient,
        instances: Arc<Vec<Instance>>,
        storage_interval: Duration,
        probe: Option<Arc<FileProbe>>,
    ) -> Self {
        Self {
            repository,
            client: if probe.is_some() {
                client.with_import_history()
            } else {
                client
            },
            instances,
            probe,
            storage_interval,
            storage_invalidated: Arc::default(),
            storage_cache: Arc::default(),
            sync_lock: Arc::new(Mutex::new(())),
        }
    }

    pub(crate) fn try_lock_library(&self) -> Option<OwnedMutexGuard<()>> {
        Arc::clone(&self.sync_lock).try_lock_owned().ok()
    }

    pub(crate) async fn contains_item(&self, instance: &Instance, id: &str) -> Result<bool> {
        self.repository.contains_item(instance, id).await
    }

    pub(crate) async fn remove_item(
        &self,
        kind: InstanceKind,
        instance_ids: &[&str],
        id: &str,
    ) -> Result<u64> {
        let removed = self.repository.remove_item(kind, instance_ids, id).await?;
        self.storage_invalidated.store(true, Ordering::Relaxed);
        Ok(removed)
    }

    pub(crate) async fn refresh_series(
        &self,
        instance: &Instance,
        series_id: i64,
        tvdb_id: i64,
    ) -> Result<()> {
        let mut series = self
            .client
            .collect_series(instance, series_id, tvdb_id)
            .await?;
        if let Some(probe) = &self.probe {
            probe
                .apply_series(&instance.id, std::slice::from_mut(&mut series))
                .await;
        }
        self.repository.replace_series(&instance.id, &series).await
    }

    pub async fn storage(&self) -> (Storage, Duration) {
        // Share a single refresh across tabs and concurrent catalog requests.
        let mut cache = self.storage_cache.lock().await;
        // Only the sampler clears invalidations so deletion never waits for storage requests.
        if !self.storage_invalidated.swap(false, Ordering::Relaxed)
            && let Some((sampled, storage)) = *cache
            && let Some(remaining) = self.storage_interval.checked_sub(sampled.elapsed())
        {
            return (storage, remaining);
        }
        *cache = None;
        loop {
            let storage = self
                .client
                .storage(&self.instances, self.probe.as_deref())
                .await;
            if !self.storage_invalidated.swap(false, Ordering::Relaxed) {
                *cache = Some((Instant::now(), storage));
                return (storage, self.storage_interval);
            }
        }
    }

    pub async fn start(&self, trigger: SyncTrigger) -> Result<StartSync> {
        let Some(guard) = self.try_lock_library() else {
            return Ok(StartSync::AlreadyRunning(
                self.repository.active_or_latest_sync().await?,
            ));
        };

        let run = self
            .repository
            .create_sync_run(trigger, &self.instances, Utc::now())
            .await?;
        let service = self.clone();
        let run_id = run.id;
        tokio::spawn(async move {
            if let Err(error) = service.execute(run_id, guard).await {
                error!(sync_run_id = run_id, error = %error, "sync execution failed");
            }
        });

        Ok(StartSync::Started(run))
    }

    pub async fn wait_for_sync(&self) {
        drop(self.sync_lock.lock().await);
    }

    pub async fn active_or_latest(&self) -> Result<Option<SyncRun>> {
        self.repository.active_or_latest_sync().await
    }

    async fn execute(&self, run_id: i64, _guard: OwnedMutexGuard<()>) -> Result<()> {
        info!(sync_run_id = run_id, "sync started");

        stream::iter(self.instances.iter().cloned())
            .map(|instance| {
                let service = self.clone();
                async move {
                    let completed_at;
                    match service.client.collect(&instance).await {
                        Ok(mut snapshot) => {
                            if let Some(probe) = &service.probe {
                                probe.apply(&instance.id, &mut snapshot).await;
                            }
                            completed_at = Utc::now();
                            let item_count = snapshot.item_count();
                            if let Err(error) = service
                                .repository
                                .store_successful_snapshot(
                                    run_id,
                                    &instance,
                                    &snapshot,
                                    completed_at,
                                )
                                .await
                            {
                                let error_message = sanitize_error(&error);
                                error!(
                                    sync_run_id = run_id,
                                    instance_id = instance.id,
                                    error = %error_message,
                                    "failed to persist instance snapshot"
                                );
                                service
                                    .repository
                                    .mark_instance_failed(
                                        run_id,
                                        &instance.id,
                                        &error_message,
                                        Utc::now(),
                                    )
                                    .await
                                    .context("failed to record snapshot persistence failure")?;
                            } else {
                                info!(
                                    sync_run_id = run_id,
                                    instance_id = instance.id,
                                    imported_items = item_count,
                                    "instance sync succeeded"
                                );
                            }
                        }
                        Err(error) => {
                            let error_message = sanitize_error(&error);
                            warn!(
                                sync_run_id = run_id,
                                instance_id = instance.id,
                                error = %error_message,
                                "instance sync failed"
                            );
                            service
                                .repository
                                .mark_instance_failed(
                                    run_id,
                                    &instance.id,
                                    &error_message,
                                    Utc::now(),
                                )
                                .await
                                .context("failed to record instance failure")?;
                        }
                    }
                    Ok::<(), anyhow::Error>(())
                }
            })
            .buffer_unordered(MAX_CONCURRENT_INSTANCE_SYNCS)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<Vec<_>>>()?;

        let run = self.repository.finish_sync_run(run_id, Utc::now()).await?;
        info!(
            sync_run_id = run_id,
            status = run.status.as_str(),
            imported_items = run.imported_items,
            "sync finished"
        );
        Ok(())
    }
}

fn sanitize_error(error: &anyhow::Error) -> String {
    let message = format!("{error:#}")
        .chars()
        .filter(|character| !character.is_control())
        .take(500)
        .collect::<String>();
    if message.is_empty() {
        "instance sync failed".to_owned()
    } else {
        message
    }
}

pub fn final_status(successful: usize, failed: usize) -> SyncStatus {
    match (successful, failed) {
        (_, 0) => SyncStatus::Succeeded,
        (0, _) => SyncStatus::Failed,
        _ => SyncStatus::Partial,
    }
}
