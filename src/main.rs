use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use tokio::{net::TcpListener, signal, time};
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;
use unpopularr::{
    catalog::{CatalogRepository, CatalogService, adapters::sqlite::SqliteCatalogRepository},
    collection::{
        CollectionRepository, StartSync, SyncService, SyncTrigger, adapters::arr::ArrClient,
        adapters::files::FileProbe, adapters::sqlite::SqliteCollectionRepository,
    },
    config::{AppConfig, settings::Manager},
    database,
    http::{AppState, router},
    playback::{
        PlaybackProvider, PlaybackRepository, PlaybackService, PlaybackSourceClient,
        PlaybackSyncTrigger,
        adapters::{
            jellystat::JellystatClient, sqlite::SqlitePlaybackRepository, tautulli::TautulliClient,
        },
    },
    refetch::{RefetchRepository, RefetchWorker},
};

fn main() -> Result<()> {
    init_logging();
    let mut manager = Manager::load()?;
    let mut config = manager.config()?;
    let database_path = config.database.path.clone();
    let listener = std::net::TcpListener::bind(config.server.bind)
        .with_context(|| format!("failed to bind server to {}", config.server.bind))?;
    listener.set_nonblocking(true)?;
    info!(address = %config.server.bind, "HTTP server listening");
    let mut startup = true;
    loop {
        let runtime = tokio::runtime::Runtime::new()?;
        let reload = runtime.block_on(serve(
            manager,
            config,
            listener.try_clone()?,
            &database_path,
            startup,
        ))?;
        if !reload {
            return Ok(());
        }
        shutdown_for_reload(runtime);
        startup = false;
        manager = Manager::load()?;
        config = manager.config()?;
    }
}

fn shutdown_for_reload(runtime: tokio::runtime::Runtime) {
    // A timed-out file probe can still be blocked in a filesystem call.
    runtime.shutdown_timeout(Duration::from_secs(1));
}

async fn serve(
    manager: Manager,
    config: AppConfig,
    listener: std::net::TcpListener,
    database_path: &std::path::Path,
    startup: bool,
) -> Result<bool> {
    let listener = TcpListener::from_std(listener)?;
    let pool = database::connect(database_path).await?;

    let collection_repository = Arc::new(SqliteCollectionRepository::new(pool.clone()));
    // A missing configuration mount must not delete existing imports.
    if !config.instances.is_empty() {
        collection_repository
            .reconcile_instances(&config.instances)
            .await
            .context("failed to reconcile configured instances")?;
    }
    collection_repository
        .recover_interrupted_syncs(chrono::Utc::now())
        .await
        .context("failed to recover interrupted syncs")?;

    let playback_repository = Arc::new(SqlitePlaybackRepository::new(pool.clone()));
    if !config.instances.is_empty() {
        playback_repository
            .reconcile_sources(
                &config
                    .playback
                    .iter()
                    .map(|p| &p.source)
                    .collect::<Vec<_>>(),
            )
            .await
            .context("failed to reconcile playback source")?;
    }
    playback_repository
        .recover_interrupted_syncs(chrono::Utc::now())
        .await
        .context("failed to recover interrupted playback syncs")?;

    let catalog_repository: Arc<dyn CatalogRepository> =
        Arc::new(SqliteCatalogRepository::new(pool.clone()));
    let collection_repository: Arc<dyn CollectionRepository> = collection_repository;
    let instances = Arc::new(config.instances);
    let sync_service = SyncService::new(
        collection_repository,
        ArrClient::new()?,
        Arc::clone(&instances),
        config.sync.storage_interval,
        config
            .media_probe
            .map(|probe| Arc::new(FileProbe::new(probe))),
    );
    let catalog_service = CatalogService::new(catalog_repository);
    let refetch = config
        .refetch
        .as_ref()
        .map(|config| {
            let repository = RefetchRepository::new(pool.clone(), config, &instances);
            let worker = RefetchWorker::new(
                repository.clone(),
                catalog_service.clone(),
                Arc::clone(&instances),
                config,
            )?;
            tokio::spawn(worker.run());
            Ok::<_, anyhow::Error>(repository)
        })
        .transpose()?;
    if startup && config.sync.run_on_startup && !instances.is_empty() {
        start_background_sync(&sync_service, SyncTrigger::Startup).await;
    }
    if !instances.is_empty() {
        spawn_scheduler(sync_service.clone(), config.sync.interval);
    }
    let mut playback = Vec::new();
    for entry in config.playback {
        let provider = entry.source.provider;
        let client: Arc<dyn PlaybackSourceClient> = match provider {
            PlaybackProvider::Tautulli => Arc::new(TautulliClient::new()?),
            PlaybackProvider::Jellystat => Arc::new(JellystatClient::new(pool.clone())?),
        };
        let service =
            PlaybackService::new(playback_repository.clone(), client, Arc::new(entry.source));
        if startup && entry.run_on_startup {
            let library = sync_service.clone();
            let run = service
                .start_after(PlaybackSyncTrigger::Startup, async move {
                    if provider == PlaybackProvider::Jellystat {
                        library.wait_for_sync().await;
                    }
                })
                .await;
            log_playback_start(run, PlaybackSyncTrigger::Startup);
        }
        spawn_playback_scheduler(service.clone(), entry.interval);
        playback.push(service);
    }

    let shutdown = tokio_util::sync::CancellationToken::new();
    let application = router(AppState {
        shutdown: shutdown.clone(),
        catalog: catalog_service,
        sync: sync_service,
        playback,
        refetch,
        instances: Arc::clone(&instances),
    });
    let reload = manager.reload();
    let application = manager.routes().fallback_service(application);
    let (send, recv) = tokio::sync::oneshot::channel();
    axum::serve(listener, application)
        .with_graceful_shutdown(async move {
            let restart = tokio::select! {
                ()=shutdown_signal()=>false,
                ()=reload.notified()=>true,
            };
            shutdown.cancel();
            let _ = send.send(restart);
        })
        .await
        .context("HTTP server failed")?;
    let restart = recv.await?;
    if restart {
        // Drain writes and prevent old schedulers from acquiring connections
        // before the replacement services reconcile this database.
        pool.close().await;
    }
    Ok(restart)
}

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
}

fn spawn_scheduler(sync_service: SyncService, interval: Duration) {
    tokio::spawn(async move {
        let mut ticker = time::interval(interval);
        ticker.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
        ticker.tick().await;

        loop {
            ticker.tick().await;
            start_background_sync(&sync_service, SyncTrigger::Scheduled).await;
        }
    });
}

fn spawn_playback_scheduler(playback_service: PlaybackService, interval: Duration) {
    tokio::spawn(async move {
        let mut ticker = time::interval(interval);
        ticker.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
        ticker.tick().await;

        loop {
            ticker.tick().await;
            log_playback_start(
                playback_service.start(PlaybackSyncTrigger::Scheduled).await,
                PlaybackSyncTrigger::Scheduled,
            );
        }
    });
}

async fn start_background_sync(sync_service: &SyncService, trigger: SyncTrigger) {
    match sync_service.start(trigger).await {
        Ok(StartSync::Started(run)) => {
            info!(
                sync_run_id = run.id,
                trigger = trigger.as_str(),
                "sync queued"
            );
        }
        Ok(StartSync::AlreadyRunning(_)) => {
            warn!(
                trigger = trigger.as_str(),
                "sync skipped because another sync is running"
            );
        }
        Err(error) => {
            warn!(trigger = trigger.as_str(), error = %error, "failed to start sync");
        }
    }
}

fn log_playback_start(
    run: Result<unpopularr::playback::StartPlaybackSync>,
    trigger: PlaybackSyncTrigger,
) {
    match run {
        Ok(unpopularr::playback::StartPlaybackSync::Started(run)) => {
            info!(
                playback_sync_run_id = run.id,
                trigger = trigger.as_str(),
                "playback sync queued"
            );
        }
        Ok(unpopularr::playback::StartPlaybackSync::AlreadyRunning(_)) => {
            warn!(
                trigger = trigger.as_str(),
                "playback sync skipped because another sync is running"
            );
        }
        Err(error) => {
            warn!(trigger = trigger.as_str(), error = %error, "failed to start playback sync");
        }
    }
}

async fn shutdown_signal() {
    #[cfg(unix)]
    let result = tokio::select! {
        result = signal::ctrl_c() => result,
        result = terminate_signal() => result,
    };
    #[cfg(not(unix))]
    let result = signal::ctrl_c().await;

    if let Err(error) = result {
        warn!(error = %error, "failed to install shutdown signal handler");
    }
    info!("shutdown signal received");
}

#[cfg(unix)]
async fn terminate_signal() -> std::io::Result<()> {
    let mut signal = signal::unix::signal(signal::unix::SignalKind::terminate())?;
    signal.recv().await;
    Ok(())
}

#[test]
fn reload_does_not_wait_for_a_stuck_probe() -> Result<()> {
    use std::sync::mpsc;

    let runtime = tokio::runtime::Runtime::new()?;
    let (started, ready) = mpsc::channel();
    let (release, blocked) = mpsc::channel();
    let probe = runtime.spawn_blocking(move || {
        let _ = started.send(());
        let _ = blocked.recv_timeout(Duration::from_secs(10));
    });
    ready.recv_timeout(Duration::from_secs(5))?;
    shutdown_for_reload(runtime);
    assert!(!probe.is_finished());
    release.send(())?;
    Ok(())
}
