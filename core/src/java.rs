use std::{
    fs, io,
    path::{Path, PathBuf},
};

use reqwest::Client;
use serde::Deserialize;

use crate::{
    Friendly, Result,
    download::{Progress, TempPath, download, hex},
    live_file,
    paths::Paths,
};

/// 오래 지원되는 Java 중 조건을 만족하는 가장 낮은 것.
pub fn pick_release(minimum: u32) -> u32 {
    [17, 21, 25].into_iter().find(|r| *r >= minimum).unwrap_or(minimum)
}

pub fn executable(paths: &Paths, release: u32) -> PathBuf {
    paths.java().join(release.to_string()).join("bin").join(if cfg!(windows) { "java.exe" } else { "java" })
}

/// 앱 폴더 안에만 Java를 설치한다. PC에 이미 있는 Java는 건드리지 않는다.
pub async fn ensure(http: &Client, paths: &Paths, release: u32, progress: Progress<'_>) -> Result<()> {
    if executable(paths, release).is_file() {
        return Ok(());
    }

    #[derive(Deserialize)]
    struct Asset {
        binary: Binary,
    }
    #[derive(Deserialize)]
    struct Binary {
        package: Package,
    }
    #[derive(Deserialize)]
    struct Package {
        name: String,
        link: String,
        checksum: String,
    }

    let (os, arch) = match (cfg!(windows), cfg!(target_arch = "aarch64")) {
        (true, _) => ("windows", "x64"),
        (_, true) => ("linux", "aarch64"),
        _ => ("linux", "x64"),
    };
    let url = format!(
        "https://api.adoptium.net/v3/assets/latest/{release}/hotspot?os={os}&architecture={arch}&image_type=jre"
    );
    let assets: Vec<Asset> = http.get(url).send().await?.error_for_status()?.json().await?;
    let Some(Asset { binary: Binary { package } }) = assets.into_iter().next() else {
        return Err(Friendly::new(
            format!("이 PC에 맞는 Java {release}을(를) 찾지 못했습니다."),
            "다른 마인크래프트 버전을 골라 주세요.",
        ));
    };

    let zip = package.name.ends_with(".zip");
    let unique = random_hex(8);
    let archive = TempPath(paths.java().join(format!(".{release}-{unique}.archive")));
    download(http, &package.link, &package.checksum, &archive.0, progress).await?;
    let target = paths.java().join(release.to_string());
    let staging = TempPath(paths.java().join(format!(".{release}-{unique}")));
    tokio::task::spawn_blocking(move || install(&archive.0, zip, &staging.0, &target)).await?
}

fn install(archive: &Path, zip: bool, staging: &Path, target: &Path) -> Result<()> {
    fs::create_dir_all(staging)?;
    let file = io::BufReader::new(fs::File::open(archive)?);
    if zip {
        zip::ZipArchive::new(file).and_then(|mut z| z.extract(staging)).map_err(Friendly::unexpected)?;
    } else {
        tar::Archive::new(flate2::read::GzDecoder::new(file)).unpack(staging)?;
    }
    // 압축 안의 최상위 폴더(jdk-…-jre) 하나를 통째로 옮긴다.
    let top = fs::read_dir(staging)?
        .flatten()
        .find(|e| e.path().is_dir())
        .ok_or_else(|| Friendly::unexpected("Java 압축 파일이 비어 있음"))?;
    if target.exists() {
        fs::remove_dir_all(target)?; // 실행 파일이 없는 불완전한 설치
    }
    live_file::retry(|| fs::rename(top.path(), target))?;
    Ok(())
}

pub(crate) fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0; bytes];
    getrandom::fill(&mut buffer).expect("난수");
    hex(&buffer)
}

#[cfg(test)]
mod tests {
    #[test]
    fn uses_a_long_term_release() {
        for (minimum, release) in [(17, 17), (18, 21), (21, 21), (25, 25), (29, 29)] {
            assert_eq!(super::pick_release(minimum), release);
        }
    }
}
