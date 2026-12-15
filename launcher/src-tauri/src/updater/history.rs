//! Only Optimized builds from this repository. The release tag binds the paired executables.
use super::*;
use serde::de::DeserializeOwned;

const PREFIX: &str = "optimized-";

pub(super) fn build_id(id: &str) -> Option<&str> {
    let bytes = id.as_bytes();
    (bytes.len() == 27 && bytes[..12].iter().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && bytes[12] == b'-' && bytes[13..].iter().all(u8::is_ascii_digit)).then_some(id)
}

fn tag_id(tag: &str) -> Option<&str> { build_id(tag.strip_prefix(PREFIX)?) }

fn newer(current: &str, candidate: &str) -> bool {
    match (build_id(current), build_id(candidate)) {
        (Some(a), Some(b)) => b[13..] > a[13..],
        _ => false,
    }
}

pub(super) fn response_text(response: reqwest::blocking::Response, limit: u64) -> Result<String> {
    ensure!(allowed_update_url(response.url().as_str()), "Unexpected release host");
    let mut text = String::new();
    response.take(limit + 1).read_to_string(&mut text)?;
    ensure!(text.len() as u64 <= limit, "Release response exceeds size limit");
    Ok(text)
}

fn fetch<T: DeserializeOwned>(source: Source, suffix: &str) -> Result<T> {
    let response = http_client(Duration::from_secs(20))?
        .get(format!("{}{suffix}", source.api()))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send().context("Checking Optimized releases")?;
    ensure!(response.status().is_success(), "GitHub returned HTTP {}", response.status());
    serde_json::from_str(&response_text(response, 8 * 1024 * 1024)?)
        .context("Parsing Optimized release metadata")
}

fn info(source: Source, release: GitHubRelease, requested: Option<&str>, current: &str) -> Result<UpdateInfo> {
    let tag = release.tag_name.as_str();
    let id = tag_id(tag).context("Expected an Optimized build tag")?;
    ensure!(!release.draft && !release.prerelease, "Expected a published stable Optimized build");
    if let Some(expected) = requested { ensure!(tag == expected, "Unexpected release tag"); }
    let page = source.page();
    let release_url = format!("{page}/tag/{tag}");
    ensure!(release.html_url == release_url, "Unexpected release page");
    let asset = |name: &str| -> Result<&GitHubAsset> {
        let mut matches = release.assets.iter().filter(|a| a.name.eq_ignore_ascii_case(name));
        let file = matches.next().with_context(|| format!("{tag} is missing {name}"))?;
        ensure!(matches.next().is_none() && file.name == name, "Ambiguous release asset {name}");
        ensure!(file.browser_download_url == format!("{page}/download/{tag}/{name}"), "Unexpected release asset URL");
        Ok(file)
    };
    let zip = asset(ASSET_NAME)?;
    let sums = asset(CHECKSUMS_NAME)?;
    ensure!((1..=MAX_RELEASE_ZIP).contains(&zip.size) && (1..=65536).contains(&sums.size), "Invalid release asset size");
    Ok(UpdateInfo {
        current_version: current.to_owned(),
        latest_version: id.to_owned(),
        update_available: newer(current, id),
        release_name: release.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| tag.to_owned()),
        release_url,
        notes: release.body.unwrap_or_default(),
        asset_url: Some(zip.browser_download_url.clone()),
        asset_size: Some(zip.size),
        checksums_url: Some(sums.browser_download_url.clone()),
        source: source.name().to_owned(),
    })
}

pub(super) fn release(source: Source, tag: Option<&str>) -> Result<UpdateInfo> {
    ensure!(build_id(CURRENT_BUILD).is_some(), "Development build: install a packaged Optimized release first");
    let suffix = match tag {
        Some(tag) => { ensure!(tag_id(tag).is_some(), "Invalid Optimized release tag"); format!("/tags/{tag}") }
        None => "/latest".to_owned(),
    };
    info(source, fetch(source, &suffix)?, tag, CURRENT_BUILD)
}

pub(super) fn rollback(tag: &str) -> Result<UpdateInfo> {
    let id = tag_id(tag).context("Invalid Optimized rollback tag")?;
    ensure!(newer(id, CURRENT_BUILD), "Choose an older Optimized build");
    release(Source::GitHub, Some(tag))
}

pub fn previous_releases() -> Result<Vec<UpdateInfo>> {
    ensure!(build_id(CURRENT_BUILD).is_some(), "Development build: install a packaged Optimized release first");
    let releases: Vec<GitHubRelease> = fetch(Source::GitHub, "?per_page=100")?;
    let mut versions = std::collections::BTreeMap::new();
    for release in releases {
        if let Ok(info) = info(Source::GitHub, release, None, CURRENT_BUILD)
            && newer(&info.latest_version, CURRENT_BUILD) {
            versions.insert((info.latest_version[13..].to_owned(), info.latest_version.clone()), info);
        }
    }
    Ok(versions.into_values().rev().collect())
}

pub(super) fn build_stamp(exe: &[u8]) -> Result<&[u8]> {
    ensure!(exe.starts_with(b"MZ"), "Not a VODKA executable");
    let mut stamp = None;
    for (offset, _) in exe.iter().enumerate().filter(|(_, b)| **b == b'V') {
        let Some(id) = exe[offset..]
            .strip_prefix(b"VODKA-BUILD-ID:")
            .and_then(|tail| tail.get(..28))
        else {
            continue;
        };
        if id[..12].iter().all(u8::is_ascii_hexdigit)
            && id[12] == b'-'
            && id[13..27].iter().all(u8::is_ascii_digit)
            && id[27] == b';'
        {
            ensure!(
                stamp.is_none_or(|prev| prev == id),
                "Conflicting VODKA build IDs"
            );
            stamp = Some(id);
        }
    }
    stamp.context("Missing VODKA build ID")
}

// A suffix alone does not prove this is a self-update artifact. The runner
// also carries a build ID, so require the launcher's config filename as well.
pub(super) fn launcher_backup(bytes: &[u8]) -> bool {
    const CONFIG: &[u8] = b"launcher-config.json";
    build_stamp(bytes).is_ok() && bytes.windows(CONFIG.len()).any(|word| word == CONFIG)
}

pub(super) fn verify_pair(tag: &str, core: &[u8], launcher: &[u8]) -> Result<()> {
    let id = tag_id(tag).context("Expected an Optimized build tag")?;
    let expected = format!("{id};");
    ensure!(build_stamp(core)? == expected.as_bytes()
        && build_stamp(launcher)? == expected.as_bytes(), "Launcher and runner do not match the published Optimized build");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const CURRENT: &str = "123456789abc-20261215000000";
    const NEXT: &str = "abcdef123456-20261215010000";

    fn fixture(id: &str) -> GitHubRelease {
        let tag = format!("{PREFIX}{id}");
        let page = Source::GitHub.page();
        GitHubRelease {
            tag_name: tag.clone(), name: None, body: None,
            html_url: format!("{page}/tag/{tag}"), draft: false, prerelease: false,
            assets: [ASSET_NAME, CHECKSUMS_NAME].map(|name| GitHubAsset {
                name: name.into(), size: 42,
                browser_download_url: format!("{page}/download/{tag}/{name}"),
            }).into(),
        }
    }
    #[test]
    fn same_upstream_version_new_build_is_detected() {
        assert!(newer(CURRENT, NEXT));
        assert!(!newer(NEXT, CURRENT));
        assert!(!newer(CURRENT, CURRENT));
        assert!(!newer("dev", NEXT));
        let result = info(Source::GitHub, fixture(NEXT), None, CURRENT).unwrap();
        assert!(result.update_available);
        assert_eq!(result.latest_version, NEXT);
    }
    #[test]
    fn rejects_upstream_tags_assets_drafts_and_duplicate_assets() {
        let mut bad = fixture(NEXT);
        bad.tag_name = "v0.7.3".into();
        assert!(info(Source::GitHub, bad, None, CURRENT).is_err());
        let mut bad = fixture(NEXT);
        bad.assets[0].browser_download_url = "https://github.com/skuza-oss/vodka/releases/download/v0.7.3/vodka-win64.zip".into();
        assert!(info(Source::GitHub, bad, None, CURRENT).is_err());
        let mut bad = fixture(NEXT);
        bad.draft = true;
        assert!(info(Source::GitHub, bad, None, CURRENT).is_err());
        let mut bad = fixture(NEXT);
        bad.assets.push(fixture(NEXT).assets.remove(0));
        assert!(info(Source::GitHub, bad, None, CURRENT).is_err());
    }
    #[test]
    fn payload_stamp_must_match_tag_and_both_executables() {
        let exe = format!("MZ...VODKA-BUILD-ID:{NEXT};");
        let old = format!("MZ...VODKA-BUILD-ID:{CURRENT};");
        let tag = format!("{PREFIX}{NEXT}");
        assert!(verify_pair(&tag, exe.as_bytes(), exe.as_bytes()).is_ok());
        assert!(verify_pair(&tag, exe.as_bytes(), old.as_bytes()).is_err());
        assert!(verify_pair("v0.7.3", exe.as_bytes(), exe.as_bytes()).is_err());
    }
}
