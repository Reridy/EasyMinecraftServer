use std::collections::HashMap;

use reqwest::Client;
use serde::{Deserialize, Serialize};

use crate::{Friendly, Result};

const BASE: &str = "https://fill.papermc.io/v3/projects/paper/versions";
const OLDEST: [u32; 3] = [1, 18, 2];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaperVersion {
    pub id: String,
    pub minimum_java: u32,
}

#[derive(Debug, Deserialize)]
pub struct Build {
    pub id: u32,
    pub channel: String,
    downloads: HashMap<String, File>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct File {
    pub url: String,
    checksums: Checksums,
}

#[derive(Clone, Debug, Deserialize)]
struct Checksums {
    sha256: String,
}

impl Build {
    pub fn is_stable(&self) -> bool {
        matches!(self.channel.as_str(), "STABLE" | "RECOMMENDED")
    }
    fn file(&self) -> Option<&File> {
        self.downloads.get("server:default")
    }
    /// 주소와 SHA-256.
    pub fn download(&self) -> (&str, &str) {
        self.file().map(|f| (f.url.as_str(), f.checksums.sha256.as_str())).unwrap_or_default()
    }
}

#[derive(Deserialize)]
struct Versions {
    versions: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    version: Version,
}
#[derive(Deserialize)]
struct Version {
    id: String,
    java: Java,
}
#[derive(Deserialize)]
struct Java {
    version: Minimum,
}
#[derive(Deserialize)]
struct Minimum {
    minimum: u32,
}

/// 정식 버전만 최신순으로 돌려준다.
pub async fn versions(http: &Client) -> Result<Vec<PaperVersion>> {
    Ok(sort(http.get(BASE).send().await?.error_for_status()?.json().await?))
}

pub async fn best_build(http: &Client, version: &str) -> Result<Build> {
    let none =
        || Friendly::new(format!("{version} 버전의 Paper 서버 파일이 아직 없습니다."), "다른 버전을 골라 주세요.");
    parse_version(version).ok_or_else(none)?;
    let builds = http.get(format!("{BASE}/{version}/builds")).send().await?.error_for_status()?.json().await?;
    pick(builds).ok_or_else(none)
}

fn sort(response: Versions) -> Vec<PaperVersion> {
    let mut found: Vec<_> = response
        .versions
        .into_iter()
        .filter_map(|e| Some((parse_version(&e.version.id)?, e.version)))
        .filter(|(number, _)| *number >= OLDEST)
        .collect();
    found.sort_by_key(|(number, _)| std::cmp::Reverse(*number));
    found.into_iter().map(|(_, v)| PaperVersion { id: v.id, minimum_java: v.java.version.minimum }).collect()
}

/// "1.21.9"나 "26.4"만 받는다. 시험판(-rc, -pre)은 None.
pub(crate) fn parse_version(id: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = id.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    match parts[..] {
        [a, b] => Some([a, b, 0]),
        [a, b, c] => Some([a, b, c]),
        _ => None,
    }
}

/// 안정 빌드를 우선하고, 없으면 베타, 알파 순으로 고른다.
fn pick(builds: Vec<Build>) -> Option<Build> {
    builds.into_iter().filter(|b| b.file().is_some()).max_by_key(|b| {
        let rank = if b.is_stable() { 2 } else { u32::from(b.channel == "BETA") };
        (rank, b.id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json};

    #[test]
    fn versions_hide_prereleases_and_sort_numerically() {
        let entry = |id: &str| json!({"version": {"id": id, "java": {"version": {"minimum": 21}}}});
        let ids = ["1.21.9", "1.21.11", "26.4.1", "26.4-rc-2", "26.4", "1.8.8"].map(entry);
        let sorted = sort(from_value(json!({ "versions": ids })).unwrap());
        assert_eq!(sorted.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["26.4.1", "26.4", "1.21.11", "1.21.9"]);
    }

    #[test]
    fn stable_build_wins_over_newer_beta() {
        let build = |(id, channel): (u32, &str)| json!({"id": id, "channel": channel, "downloads": {"server:default": {"url": "u", "checksums": {"sha256": "s"}}}});
        let best =
            |list: &[(u32, &str)]| pick(from_value(list.iter().copied().map(build).collect()).unwrap()).unwrap().id;
        assert_eq!(best(&[(9, "BETA"), (7, "STABLE"), (6, "STABLE")]), 7);
        assert_eq!(best(&[(3, "ALPHA"), (2, "BETA")]), 2);
    }
}
