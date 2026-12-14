use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    Private,
    SemiPrivate,
    Public,
    Unknown,
    Usenet,
}

impl Source {
    fn evidence(self, seeders: Option<i64>) -> f64 {
        let (weight, saturation) = match self {
            Self::Private => (0.85, 5.0),
            Self::SemiPrivate => (0.50, 15.0),
            Self::Public => (0.30, 50.0),
            Self::Unknown => (0.20, 50.0),
            Self::Usenet => return 0.80,
        };
        weight * (seeders.unwrap_or_default() as f64 / saturation).clamp(0.0, 1.0)
    }

    fn trusted(self) -> bool {
        matches!(self, Self::Private | Self::Usenet)
    }
}

/// A compatible release, with source and release identities scoped by protocol.
/// The caller supplies the same source identity for known mirrors and a shared
/// identity for sources whose independence cannot be established.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Release {
    pub source: Source,
    pub source_id: String,
    pub indexer: String,
    pub seeders: Option<i64>,
    /// Alternate identities for the same payload, such as a swarm hash and
    /// a conservative fingerprint when one feed omits the hash.
    pub payload_ids: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    pub source: Source,
    pub indexer: String,
    pub seeders: Option<i64>,
    pub contribution: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Score {
    pub score: u8,
    pub evidence: Vec<Evidence>,
}

/// Score the releases that could replace one owned item, taking the strongest
/// evidence first and using each source and payload at most once.
pub fn calculate(releases: &[Release]) -> Score {
    let has_grouped_usenet = releases.iter().any(|release| {
        release.source == Source::Usenet && release.source_id.starts_with("usenet:")
    });
    let has_verified_tracker = releases.iter().any(|release| {
        matches!(
            release.source,
            Source::Public | Source::SemiPrivate | Source::Private
        ) && release.source.evidence(release.seeders) > 0.0
    });
    let mut groups: Vec<_> = (0..releases.len()).collect();
    let mut identities = HashMap::new();
    for (index, release) in releases.iter().enumerate() {
        let usenet = release.source == Source::Usenet;
        for id in &release.payload_ids {
            let key = (usenet, id.as_str());
            if let Some(previous) = identities.insert(key, index) {
                let previous_group = root(&mut groups, previous);
                let current_group = root(&mut groups, index);
                groups[current_group] = previous_group;
            }
        }
    }

    let mut candidates = Vec::new();
    for (index, release) in releases.iter().enumerate() {
        let contribution = release.source.evidence(release.seeders);
        if contribution <= 0.0
            || (has_grouped_usenet
                && release.source == Source::Usenet
                && release.source_id == "usenet")
            || (has_verified_tracker
                && release.source == Source::Unknown
                && release.source_id == "unverified-torrent")
        {
            continue;
        }
        candidates.push((index, release, contribution));
    }
    candidates.sort_by(|(_, a, a_weight), (_, b, b_weight)| {
        b_weight
            .total_cmp(a_weight)
            .then_with(|| a.source.trusted().cmp(&b.source.trusted()))
            .then_with(|| a.indexer.cmp(&b.indexer))
    });
    let mut sources = HashSet::new();
    let mut payloads = HashSet::new();
    let mut evidence = Vec::new();
    for (index, release, contribution) in candidates {
        let payload = root(&mut groups, index);
        let source = (release.source == Source::Usenet, release.source_id.as_str());
        if sources.contains(&source) || payloads.contains(&payload) {
            continue;
        }
        sources.insert(source);
        payloads.insert(payload);
        evidence.push(Evidence {
            source: release.source,
            indexer: release.indexer.clone(),
            seeders: release.seeders,
            contribution,
        });
    }
    let trusted_count = evidence.iter().filter(|item| item.source.trusted()).count();
    let (trusted, other) = evidence.iter().fold((0.0, 0.0), |(trusted, other), item| {
        if item.source.trusted() {
            (trusted + item.contribution, other)
        } else {
            (trusted, other + item.contribution)
        }
    });
    let cap = if evidence.iter().all(|item| item.source == Source::Public) {
        80
    } else if trusted_count < 2 {
        88
    } else {
        100
    };
    let effective = trusted + other.min(1.15);
    let score = (100.0 * (1.0 - 2.0_f64.powf(-2.0 * effective))).round() as u8;
    Score {
        score: score.min(cap),
        evidence,
    }
}

fn root(groups: &mut [usize], mut index: usize) -> usize {
    while groups[index] != index {
        groups[index] = groups[groups[index]];
        index = groups[index];
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(source: Source, id: &str, seeders: Option<i64>, payload: &str) -> Release {
        Release {
            source,
            source_id: id.into(),
            indexer: id.into(),
            seeders,
            payload_ids: vec![payload.into()],
        }
    }

    #[test]
    fn weights_and_saturation() {
        for (source, saturation, score) in [
            (Source::Private, 5, 69),
            (Source::SemiPrivate, 15, 50),
            (Source::Public, 50, 34),
            (Source::Unknown, 50, 24),
        ] {
            assert_eq!(
                calculate(&[release(source, "a", Some(saturation), "a")]).score,
                score
            );
            assert_eq!(
                calculate(&[release(source, "a", Some(saturation * 10), "a")]).score,
                score
            );
            assert_eq!(calculate(&[release(source, "a", None, "a")]).score, 0);
            assert_eq!(calculate(&[release(source, "a", Some(-1), "a")]).score, 0);
        }
        assert_eq!(
            calculate(&[release(Source::Usenet, "a", None, "a")]).score,
            67
        );
        assert_eq!(calculate(&[]).score, 0);
    }

    #[test]
    fn caps_and_trusted_threshold() {
        let mut releases: Vec<_> = (0..10)
            .map(|n| release(Source::Public, &n.to_string(), Some(50), &n.to_string()))
            .collect();
        assert_eq!(calculate(&releases).score, 80);
        releases.push(release(Source::Private, "private", Some(5), "private"));
        assert_eq!(calculate(&releases).score, 88);
        releases.push(release(Source::Usenet, "usenet", None, "usenet"));
        assert_eq!(calculate(&releases).score, 98);
    }

    #[test]
    fn mirrors_shared_swarms_and_nzb_postings_count_once() {
        let score = calculate(&[
            release(Source::Private, "another", Some(1), "swarm-a"),
            release(Source::Private, "tracker", Some(4), "swarm-b"),
            release(Source::Private, "another", Some(5), "swarm-b"),
            release(Source::Usenet, "a", None, "posting"),
            release(Source::Usenet, "b", None, "posting"),
        ]);
        assert_eq!(score.score, 90);
        assert_eq!(score.evidence.len(), 2);
        assert_eq!(score.evidence[0].indexer, "another");
    }

    #[test]
    fn shared_swarm_does_not_hide_an_independent_alternative() {
        let score = calculate(&[
            release(Source::Private, "a", Some(5), "shared"),
            release(Source::Private, "b", Some(5), "shared"),
            release(Source::Private, "b", Some(4), "alternative"),
        ]);
        assert_eq!(score.evidence.len(), 2);
        assert_eq!(score.score, 88);
    }

    #[test]
    fn known_independent_usenet_groups_use_distinct_postings() {
        let score = calculate(&[
            release(Source::Usenet, "usenet:first", None, "posting-a"),
            release(Source::Usenet, "usenet:second", None, "posting-b"),
            release(Source::Usenet, "usenet", None, "unverified posting"),
        ]);
        assert_eq!(score.evidence.len(), 2);
        assert_eq!(score.score, 89);
    }
}
