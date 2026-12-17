use std::{collections::HashMap, path::PathBuf};

use anyhow::Result;
use futures::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use tracing::warn;

use super::ArrClient;
use crate::{
    collection::adapters::files::FileProbe,
    instances::{Instance, InstanceKind},
};

#[derive(Deserialize)]
struct RootFolder {
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Disk {
    path: String,
    total_space: i64,
    free_space: i64,
}

#[derive(Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Storage {
    total_bytes: u64,
    available_bytes: u64,
    partial: bool,
    estimated: bool,
}

impl ArrClient {
    async fn media_disks(&self, instance: &Instance) -> Result<(Vec<RootFolder>, Vec<Disk>)> {
        let (roots, disks) = match instance.kind {
            InstanceKind::Lidarr => ("api/v1/rootfolder", "api/v1/diskspace"),
            InstanceKind::Sonarr | InstanceKind::Radarr => {
                ("api/v3/rootfolder", "api/v3/diskspace")
            }
        };
        tokio::try_join!(
            self.get(instance, roots, &[]),
            self.get(instance, disks, &[])
        )
    }

    pub(crate) async fn storage(
        &self,
        instances: &[Instance],
        probe: Option<&FileProbe>,
    ) -> Storage {
        let mut reports = stream::iter(0..instances.len())
            .map(|i| async move { (&instances[i], self.media_disks(&instances[i]).await) })
            .buffer_unordered(4);
        let mut drives = HashMap::new();
        let mut storage = Storage::default();
        let mut sources = 0;
        while let Some((instance, result)) = reports.next().await {
            match result {
                Ok((roots, disks)) => {
                    if !roots.is_empty() {
                        sources += 1;
                    }
                    storage.partial |= !merge_drives(&mut drives, roots, disks);
                }
                Err(error) => {
                    warn!(instance = %instance.id, %error, "could not read storage");
                    storage.partial = true;
                }
            }
        }
        storage.add_drives(drives, sources, probe).await;
        storage
    }
}

impl Storage {
    async fn add_drives(
        &mut self,
        drives: HashMap<(PathBuf, u64), u64>,
        sources: usize,
        probe: Option<&FileProbe>,
    ) {
        let devices = mapped_devices(drives.keys().map(|(path, _)| path), probe).await;
        let mut pools = HashMap::new();
        for ((path, total), free) in drives {
            if let Some(&device) = devices.get(&path) {
                pools
                    .entry((device, total))
                    .and_modify(|bytes: &mut u64| *bytes = (*bytes).min(free))
                    .or_insert(free);
            } else {
                self.estimated |= sources > 1;
                self.total_bytes += total;
                self.available_bytes += free;
            }
        }
        for ((_, total), free) in pools {
            self.total_bytes += total;
            self.available_bytes += free;
        }
    }
}

// Bind mounts of the same filesystem share st_dev even when their paths differ.
// Only inspect explicit mappings: an arbitrary Arr path may exist locally by coincidence.
#[cfg(unix)]
async fn mapped_devices<'a>(
    mounts: impl Iterator<Item = &'a PathBuf>,
    probe: Option<&FileProbe>,
) -> HashMap<PathBuf, u64> {
    use std::{os::unix::fs::MetadataExt, time::Duration};

    let Some(probe) = probe else {
        return HashMap::new();
    };
    let paths: Vec<_> = mounts
        .filter(|mount| {
            !mount
                .components()
                .any(|part| part == std::path::Component::ParentDir)
        })
        .filter_map(|mount| probe.mapped_path(mount).map(|local| (mount.clone(), local)))
        .collect();
    if paths.is_empty() {
        return HashMap::new();
    }
    let lookup = tokio::task::spawn_blocking(move || {
        paths
            .into_iter()
            .filter_map(|(mount, local)| {
                let metadata = local.metadata().ok()?;
                metadata.is_dir().then(|| (mount, metadata.dev()))
            })
            .collect()
    });
    // A stalled network mount must not block the catalog.
    tokio::time::timeout(Duration::from_secs(2), lookup)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default()
}

#[cfg(not(unix))]
async fn mapped_devices<'a>(
    _: impl Iterator<Item = &'a PathBuf>,
    _: Option<&FileProbe>,
) -> HashMap<PathBuf, u64> {
    HashMap::new()
}

fn normalized(path: &str) -> PathBuf {
    if path.contains('\\') {
        path.replace('\\', "/").to_lowercase().into()
    } else {
        path.into()
    }
}

// The Arr APIs expose mount paths, but no stable device ID. Use capacity
// alongside the path and keep the lower free reading if samples differ.
fn merge_drives(
    drives: &mut HashMap<(PathBuf, u64), u64>,
    roots: Vec<RootFolder>,
    disks: Vec<Disk>,
) -> bool {
    let mut complete = true;
    let mounts: Vec<_> = disks
        .into_iter()
        .filter(|disk| !disk.path.is_empty())
        .map(|disk| (normalized(&disk.path), disk))
        .collect();
    for root in roots {
        let path = normalized(&root.path);
        let Some((mount, disk)) = mounts
            .iter()
            .filter(|(mount, _)| path.starts_with(mount))
            .max_by_key(|(mount, _)| mount.components().count())
        else {
            complete = false;
            continue;
        };
        if disk.total_space <= 0 || !(0..=disk.total_space).contains(&disk.free_space) {
            complete = false;
            continue;
        }
        let free = disk.free_space as u64;
        drives
            .entry((mount.clone(), disk.total_space as u64))
            .and_modify(|bytes| *bytes = (*bytes).min(free))
            .or_insert(free);
    }
    complete
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(path: &str) -> RootFolder {
        RootFolder { path: path.into() }
    }

    fn disk(path: &str, free_space: i64) -> Disk {
        Disk {
            path: path.into(),
            total_space: 100,
            free_space,
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn counts_three_mapped_bind_mounts_as_one_pool() -> Result<()> {
        use crate::config::{MediaProbeConfig, PathMapping};

        let pool = tempfile::tempdir()?;
        let mut path_mappings = Vec::new();
        let mut drives = HashMap::new();
        for (name, free) in [("movies", 52), ("tv", 50), ("music", 51)] {
            let to = pool.path().join(name);
            std::fs::create_dir(&to)?;
            let from = format!("/{name}");
            path_mappings.push(PathMapping {
                from: from.clone().into(),
                to,
            });
            assert!(merge_drives(
                &mut drives,
                vec![root(&from)],
                vec![disk(&from, free)]
            ));
        }
        let probe = FileProbe::new(MediaProbeConfig { path_mappings });
        let mut storage = Storage::default();
        storage.add_drives(drives, 3, Some(&probe)).await;
        assert_eq!((storage.total_bytes, storage.available_bytes), (100, 50));
        assert!(!storage.estimated);
        Ok(())
    }

    #[tokio::test]
    async fn keeps_unverified_mounts_separate_even_with_identical_readings() {
        let drives = HashMap::from([
            ((PathBuf::from("/tv"), 100), 50),
            ((PathBuf::from("/movies"), 100), 50),
        ]);
        let mut storage = Storage::default();
        storage.add_drives(drives, 2, None).await;
        assert_eq!((storage.total_bytes, storage.available_bytes), (200, 100));
        assert!(storage.estimated);
    }

    #[test]
    fn counts_shared_drives_once_and_keeps_distinct_mounts_of_equal_size() {
        let mut drives = HashMap::new();
        assert!(merge_drives(
            &mut drives,
            vec![
                root("/media/tv"),
                root("/media/movies"),
                root("/media2/music")
            ],
            vec![disk("/", 8), disk("/media/", 50), disk("/media2", 0)]
        ));
        assert!(merge_drives(
            &mut drives,
            vec![root("/media/hd")],
            vec![disk("/media", 49)]
        ));
        assert_eq!(drives.len(), 2);
        assert_eq!(drives[&(PathBuf::from("/media"), 100)], 49);
        assert_eq!(drives[&(PathBuf::from("/media2"), 100)], 0);
    }

    #[test]
    fn missing_and_invalid_drives_mark_a_partial_report() {
        let mut drives = HashMap::new();
        assert!(!merge_drives(
            &mut drives,
            vec![root("/media2/music"), root("/tv"), root(r"D:\Movies")],
            vec![disk("/media", 50), disk("/tv", -1), disk(r"d:\", 25)]
        ));
        assert_eq!(drives.len(), 1);
        assert_eq!(drives.values().next(), Some(&25));
    }
}
