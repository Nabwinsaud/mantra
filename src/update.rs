//! Tells you when a newer Mantra is out, and how to upgrade the copy you installed.
//! At most one GitHub request every 12 hours, in the background; `MANTRA_NO_UPDATE_CHECK=1` turns it off.

use std::{path::Path, time::Duration};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
// Redirects to `/releases/tag/vX.Y.Z`. Unlike api.github.com it has no 60-an-hour limit per
// address, which offices and shared networks use up.
const LATEST_URL: &str = "https://github.com/Nabwinsaud/mantra/releases/latest";
pub const CHECK_EVERY: Duration = Duration::from_secs(12 * 60 * 60);

pub fn enabled() -> bool {
    std::env::var_os("MANTRA_NO_UPDATE_CHECK").is_none()
}

/// The latest release's version, e.g. `0.4.1`, or None when offline or rate limited.
pub async fn latest_release() -> Option<String> {
    // curl ships with macOS and every supported Linux; no HTTP stack to carry for one request.
    let output = tokio::process::Command::new("curl")
        .args([
            "-fsS",
            "-m",
            "5",
            "-o",
            "/dev/null",
            "-w",
            "%{redirect_url}",
            LATEST_URL,
        ])
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    release_from_redirect(&String::from_utf8_lossy(&output.stdout))
}

fn release_from_redirect(location: &str) -> Option<String> {
    let tag = location.trim().rsplit_once("/releases/tag/")?.1;
    let version = tag.trim_start_matches('v');
    parts(version).map(|_| version.to_owned())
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
    fn the_version_comes_from_the_release_redirect() {
        let url = "https://github.com/Nabwinsaud/mantra/releases/tag/v0.4.3";
        assert_eq!(release_from_redirect(url).as_deref(), Some("0.4.3"));
        assert_eq!(release_from_redirect(""), None);
        assert_eq!(release_from_redirect("https://github.com/login"), None);
    }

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
