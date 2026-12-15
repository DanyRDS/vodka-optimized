//! Where the user's files live: each from its environment variable, else
//! the default.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

use crate::policy::ensure_outside_repo;

#[derive(Debug, Default, Clone)]
pub struct Config {
    /// The user's dump of the title (`LARP_GAME_DIR`).
    pub game_dir: Option<PathBuf>,
    /// Root for all derived data (`LARP_CACHE_DIR`). Always outside the
    /// repository.
    pub cache_dir: PathBuf,
    /// What titles write and must keep, persistent local storage
    /// (`LARP_DATA_DIR`). Never inside the cache, which may be deleted at
    /// any time.
    pub data_dir: PathBuf,
}

impl Config {
    /// Loads configuration from the environment.
    pub fn load() -> Result<Self> {
        let env_path = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let cache_dir = env_path("LARP_CACHE_DIR").map_or_else(|| default_dir("cache"), Ok)?;
        let data_dir = env_path("LARP_DATA_DIR").map_or_else(|| default_dir("data"), Ok)?;
        Ok(Config { game_dir: env_path("LARP_GAME_DIR"), cache_dir, data_dir })
    }

    /// Returns `<cache>/<sub>`, creating it, after checking that it is outside the source tree.
    pub fn cache_subdir(&self, sub: &str) -> Result<PathBuf> {
        subdir(&self.cache_dir, sub)
    }

    /// Returns `<data>/<sub>`, creating it, after checking that it is outside the source tree.
    pub fn data_subdir(&self, sub: &str) -> Result<PathBuf> {
        subdir(&self.data_dir, sub)
    }
}

fn subdir(root: &Path, sub: &str) -> Result<PathBuf> {
    let dir = root.join(sub);
    ensure_outside_repo(&dir)?;
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    Ok(dir)
}

pub const PORTABLE_MARKER: &str = "vodka-optimized-portable.txt";
pub const PORTABLE_PROFILE: &str = "vodka-optimized-state";
const APP_ID: &str = "app.danyrds.vodka.optimized";

/// Optimized-owned profile, independent of explicit game data/cache overrides.
pub fn benchmark_profile() -> Result<PathBuf> {
    if let Some(root) = std::env::var_os("LARP_OPTIMIZED_PROFILE_ROOT").map(PathBuf::from) {
        ensure!(root.is_absolute() && matches!(root.file_name().and_then(|name| name.to_str()),
            Some("vodka-optimized" | PORTABLE_PROFILE)), "invalid Optimized profiler directory");
        ensure_outside_repo(&root)?;
        return Ok(root);
    }
    let data = default_dir("data")?;
    let root = data.parent().context("missing Optimized profile")?;
    ensure_outside_repo(root)?;
    Ok(root.to_owned())
}

fn default_dir(name: &str) -> Result<PathBuf> {
    if let Some(path) = std::env::current_exe().ok()
        .as_deref()
        .and_then(Path::parent)
        .and_then(portable_profile)
    {
        return Ok(path.join(name));
    }
    default_dir_from(name, |key| std::env::var_os(key))
}

fn default_dir_from(name: &str, var: impl Fn(&str) -> Option<OsString>) -> Result<PathBuf> {
    let var = |key| var(key).filter(|value| !value.is_empty()).map(PathBuf::from);
    if let Some(local) = var("LOCALAPPDATA") {
        return Ok(local.join(APP_ID).join(name));
    }
    let (xdg, fallback) = if name == "cache" {
        ("XDG_CACHE_HOME", ".cache")
    } else {
        ("XDG_DATA_HOME", ".local/share")
    };
    let base = var(xdg)
        .or_else(|| var("HOME").map(|home| home.join(fallback)))
        .context("cannot determine a user directory; set LARP_CACHE_DIR and LARP_DATA_DIR")?;
    let base = base.join("vodka-optimized");
    Ok(if name == "cache" { base } else { base.join(name) })
}

pub fn portable_profile(dir: &Path) -> Option<PathBuf> {
    let marker = dir.join(PORTABLE_MARKER);
    let profile = dir.join(PORTABLE_PROFILE);
    (std::fs::symlink_metadata(marker).is_ok_and(|meta| meta.file_type().is_file())
        && ensure_outside_repo(&profile).is_ok())
        .then_some(profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::Scratch;

    fn dir(vars: &[(&str, &str)]) -> Option<PathBuf> {
        let var = |k: &str| {
            vars.iter()
                .find(|(name, _)| *name == k)
                .map(|(_, v)| OsString::from(v))
        };
        default_dir_from("cache", var).ok()
    }

    #[test]
    fn the_default_directory_is_the_first_base_that_is_set() {
        let all = [
            ("HOME", "/home/u"),
            ("XDG_CACHE_HOME", "/xdg"),
            ("LOCALAPPDATA", "/local"),
        ];
        assert_eq!(
            dir(&all).unwrap(),
            Path::new("/local").join(APP_ID).join("cache")
        );
        assert_eq!(
            dir(&all[..2]).unwrap(),
            Path::new("/xdg").join("vodka-optimized")
        );
        assert_eq!(
            dir(&all[..1]).unwrap(),
            Path::new("/home/u")
                .join(".cache")
                .join("vodka-optimized")
        );
        assert_eq!(dir(&[]), None);
    }

    #[test]
    fn an_empty_base_is_read_as_unset() {
        // An empty value would otherwise make the directory relative to
        // wherever the program was started.
        assert_eq!(
            dir(&[
                ("LOCALAPPDATA", ""),
                ("XDG_CACHE_HOME", ""),
                ("HOME", "/home/u")
            ])
            .unwrap(),
            Path::new("/home/u")
                .join(".cache")
                .join("vodka-optimized")
        );
        assert_eq!(dir(&[("XDG_CACHE_HOME", "")]), None);
        assert_eq!(dir(&[("HOME", "")]), None);
    }

    #[test]
    fn picks_only_the_optimized_portable_profile() {
        let install = Scratch::new("optimized-portable");
        std::fs::create_dir(install.0.join("data")).unwrap();
        std::fs::create_dir(install.0.join("cache")).unwrap();
        std::fs::write(install.0.join("vodka-portable.txt"), b"").unwrap();
        assert_eq!(portable_profile(&install.0), None);
        std::fs::write(install.0.join(PORTABLE_MARKER), b"").unwrap();
        assert_eq!(portable_profile(&install.0), Some(install.0.join(PORTABLE_PROFILE)));
    }

    #[test]
    fn unix_data_stays_out_of_cache() {
        let var = |key: &str| match key {
            "XDG_DATA_HOME" => Some(OsString::from("/data")),
            "XDG_CACHE_HOME" => Some(OsString::from("/cache")),
            _ => None,
        };
        assert_eq!(default_dir_from("data", var).unwrap(), Path::new("/data/vodka-optimized/data"));
        assert_eq!(default_dir_from("cache", var).unwrap(), Path::new("/cache/vodka-optimized"));
    }

}
