//! Tells you when a newer Mantra is out, and how to upgrade the copy you installed.
//! One GitHub request a day at most, in the background; `MANTRA_NO_UPDATE_CHECK=1` turns it off.

use std::{path::Path, time::Duration};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const LATEST_URL: &str = "https://api.github.com/repos/Nabwinsaud/mantra/releases/latest";
pub const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

pub fn enabled() -> bool {
    std::env::var_os("MANTRA_NO_UPDATE_CHECK").is_none()
}

/// The latest release's version, e.g. `0.4.1`, or None when offline or rate limited.
pub async fn latest_release() -> Option<String> {
    // curl ships with macOS and every supported Linux; no HTTP stack to carry for one request.
    let output = tokio::process::Command::new("curl")
        .args([
            "-fsSL",
            "-m",
            "5",
            "-H",
            "Accept: application/vnd.github+json",
            LATEST_URL,
        ])
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let release: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let tag = release.get("tag_name")?.as_str()?;
    Some(tag.trim_start_matches('v').to_owned())
}

fn parts(version: &str) -> Option<(u64, u64, u64)> {
    // Pre-releases (`0.5.0-rc.1`) are never offered.
    let mut numbers = version.trim_start_matches('v').split('.');
    let major = numbers.next()?.parse().ok()?;
    let minor = numbers.next()?.parse().ok()?;
    let patch = numbers.next()?.parse().ok()?;
    numbers.next().is_none().then_some((major, minor, patch))
}

/// Whether `latest` is a newer release than `current`.
pub fn newer(latest: &str, current: &str) -> bool {
    matches!((parts(latest), parts(current)), (Some(latest), Some(current)) if latest > current)
}

/// The command that upgrades this copy of Mantra, judged by where it is installed.
pub fn upgrade_command() -> String {
    let path = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .unwrap_or_default();
    upgrade_command_for(&path)
}

fn upgrade_command_for(path: &Path) -> String {
    let path = path.to_string_lossy();
    if path.contains("/Cellar/") || path.contains("/homebrew/") || path.contains("linuxbrew") {
        "brew update && brew upgrade mantra".into()
    } else if path.starts_with("/usr/bin/") {
        "sudo apt update && sudo apt install --only-upgrade mantra".into()
    } else if path.contains("/.cargo/bin/") {
        "cargo install --git https://github.com/Nabwinsaud/mantra --locked".into()
    } else {
        "see github.com/Nabwinsaud/mantra/releases".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_newer_stable_releases_count() {
        assert!(newer("0.4.1", "0.4.0"));
        assert!(newer("v1.0.0", "0.9.9"));
        assert!(newer("0.10.0", "0.9.0"));
        assert!(!newer("0.4.0", "0.4.0"));
        assert!(!newer("0.3.9", "0.4.0"));
        assert!(!newer("0.5.0-rc.1", "0.4.0"));
        assert!(!newer("garbage", "0.4.0"));
    }

    #[test]
    fn the_upgrade_command_matches_the_install() {
        let command = |path: &str| upgrade_command_for(Path::new(path));
        assert_eq!(
            command("/opt/homebrew/Cellar/mantra/0.3.0/bin/mantra"),
            "brew update && brew upgrade mantra"
        );
        assert_eq!(
            command("/home/linuxbrew/.linuxbrew/Cellar/mantra/0.4.0/bin/mantra"),
            "brew update && brew upgrade mantra"
        );
        assert!(command("/usr/bin/mantra").contains("apt"));
        assert!(command("/Users/me/.cargo/bin/mantra").starts_with("cargo install"));
        assert!(command("/tmp/mantra").contains("releases"));
    }
}
