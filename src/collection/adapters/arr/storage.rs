use std::{collections::HashMap, path::PathBuf};

use anyhow::Result;
use futures::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use tracing::warn;

use super::ArrClient;
use crate::instances::{Instance, InstanceKind};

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

    pub(crate) async fn storage(&self, instances: &[Instance]) -> Storage {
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
        storage.estimated = sources > 1;
        for ((_, total), free) in drives {
            storage.total_bytes += total;
            storage.available_bytes += free;
        }
        storage
    }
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
