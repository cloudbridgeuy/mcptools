use std::path::{Path, PathBuf};

pub const MIN_MAJOR: u32 = 156;
pub const SKIP_ENV: &str = "MCPTOOLS_SKIP_CHROME_TESTS";
pub const DETECT_OFF_ENV: &str = "MCPTOOLS_LINT_CHROME_DETECT";
pub const FAIL_NOTICE: &str = "error: Chrome 156+ not found and Chrome is required (--require-chrome or CI); set CHROME=<path>";
pub const SKIP_NOTICE: &str = "notice: Chrome 156+ not found; browser tests skipped (set CHROME=<path>, or pass --require-chrome to fail)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detection {
    Found(PathBuf),
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Absence {
    Skip,
    Fail,
}

const PATH_NAMES: &[&str] = &[
    "google-chrome",
    "google-chrome-stable",
    "chromium",
    "chromium-browser",
    "chrome",
];

const MAC_BUNDLES: &[(&str, &str)] = &[
    ("Google Chrome", "Google Chrome"),
    ("Chromium", "Chromium"),
    ("Google Chrome for Testing", "Google Chrome for Testing"),
];

pub fn parse_major(version_output: &str) -> Option<u32> {
    version_output
        .split(|c: char| c.is_whitespace() || c == '/')
        .find_map(|token| {
            let parts: Vec<&str> = token.split('.').collect();
            let numeric = parts.len() == 4
                && parts
                    .iter()
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
            if numeric {
                parts[0].parse().ok()
            } else {
                None
            }
        })
}

pub fn is_supported(version_output: &str) -> bool {
    parse_major(version_output).is_some_and(|major| major >= MIN_MAJOR)
}

pub fn ci_enabled(value: Option<&str>) -> bool {
    matches!(value, Some("true" | "1"))
}

pub fn absence(require_flag: bool, ci: bool) -> Absence {
    if require_flag || ci {
        Absence::Fail
    } else {
        Absence::Skip
    }
}

pub fn cft_binaries(version_dir: &Path) -> Vec<PathBuf> {
    let mut binaries: Vec<PathBuf> = ["chrome-mac-arm64", "chrome-mac-x64"]
        .into_iter()
        .map(|platform| {
            version_dir
                .join(platform)
                .join("Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing")
        })
        .collect();
    binaries.push(version_dir.join("chrome-linux64/chrome"));
    binaries
}

pub fn fixed_candidates(home: &Path) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    for root in [PathBuf::from("/Applications"), home.join("Applications")] {
        for (bundle, binary) in MAC_BUNDLES {
            candidates.push(
                root.join(format!("{bundle}.app/Contents/MacOS"))
                    .join(binary),
            );
        }
    }
    for name in PATH_NAMES {
        candidates.push(PathBuf::from("/usr/bin").join(name));
    }
    candidates.push(PathBuf::from("/usr/local/bin/chromium"));
    candidates.push(PathBuf::from("/snap/bin/chromium"));
    candidates.push(PathBuf::from("/opt/google/chrome/chrome"));
    candidates
}

pub fn path_candidates(path_var: &str) -> Vec<PathBuf> {
    path_var
        .split(':')
        .filter(|directory| !directory.is_empty())
        .flat_map(|directory| {
            PATH_NAMES
                .iter()
                .map(move |name| Path::new(directory).join(name))
        })
        .collect()
}

pub fn ordered_candidates(
    env_chrome: Option<PathBuf>,
    known: Vec<PathBuf>,
    on_path: Vec<PathBuf>,
) -> Vec<PathBuf> {
    env_chrome.into_iter().chain(known).chain(on_path).collect()
}

pub fn choose(probes: &[(PathBuf, Option<String>)]) -> Detection {
    probes
        .iter()
        .find(|(_, version)| version.as_deref().is_some_and(is_supported))
        .map_or(Detection::Missing, |(path, _)| {
            Detection::Found(path.clone())
        })
}

pub fn detect() -> Detection {
    if std::env::var(DETECT_OFF_ENV).is_ok_and(|value| value == "off") {
        return Detection::Missing;
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let mut known = Vec::new();
    for root in [
        home.join(".cache/puppeteer/chrome"),
        std::env::current_dir().unwrap_or_default().join("chrome"),
    ] {
        let mut versions: Vec<PathBuf> = std::fs::read_dir(&root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        versions.sort();
        versions.reverse();
        known.extend(versions.iter().flat_map(|dir| cft_binaries(dir)));
    }
    known.extend(fixed_candidates(&home));
    let path_var = std::env::var("PATH").unwrap_or_default();
    let candidates = ordered_candidates(
        std::env::var_os("CHROME").map(PathBuf::from),
        known,
        path_candidates(&path_var),
    );
    let probes: Vec<(PathBuf, Option<String>)> = candidates
        .into_iter()
        .filter(|path| path.is_file())
        .map(|path| {
            let version = std::process::Command::new(&path)
                .arg("--version")
                .output()
                .ok()
                .map(|output| String::from_utf8_lossy(&output.stdout).into_owned());
            (path, version)
        })
        .collect();
    choose(&probes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_major_reads_every_product_name() {
        for (text, major) in [
            ("Google Chrome 157.0.8103.79 \n", 157),
            ("Google Chrome for Testing 156.0.8078.47", 156),
            ("Chromium 125.0.6422.60 snap", 125),
            ("HeadlessChrome/156.0.8078.0", 156),
        ] {
            assert_eq!(parse_major(text), Some(major), "{text}");
        }
    }

    #[test]
    fn parse_major_rejects_garbage() {
        for text in [
            "",
            "Firefox",
            "Google Chrome",
            "Chrome 156",
            "Chrome x.0.0.0",
        ] {
            assert_eq!(parse_major(text), None, "{text}");
        }
    }

    #[test]
    fn support_requires_minimum_major() {
        assert!(!is_supported("Google Chrome 155.0.1.2"));
        assert!(is_supported("Google Chrome 156.0.1.2"));
        assert!(is_supported("Google Chrome 200.0.1.2"));
        assert!(!is_supported("nonsense"));
    }

    #[test]
    fn ci_values() {
        assert!(ci_enabled(Some("true")));
        assert!(ci_enabled(Some("1")));
        assert!(!ci_enabled(Some("false")));
        assert!(!ci_enabled(Some("")));
        assert!(!ci_enabled(None));
    }

    #[test]
    fn absence_fails_only_when_required() {
        assert_eq!(absence(false, false), Absence::Skip);
        assert_eq!(absence(true, false), Absence::Fail);
        assert_eq!(absence(false, true), Absence::Fail);
    }

    #[test]
    fn candidates_cover_known_locations() {
        let home = Path::new("/home/u");
        let fixed = fixed_candidates(home);
        for expected in [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
            "/home/u/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/usr/bin/google-chrome",
            "/usr/bin/chromium",
            "/snap/bin/chromium",
        ] {
            assert!(fixed.contains(&PathBuf::from(expected)), "{expected}");
        }
        let cft = cft_binaries(Path::new("/c/mac_arm-156.0.8078.47"));
        assert!(cft.contains(&PathBuf::from(
            "/c/mac_arm-156.0.8078.47/chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing"
        )));
        assert!(cft.contains(&PathBuf::from(
            "/c/mac_arm-156.0.8078.47/chrome-linux64/chrome"
        )));
    }

    #[test]
    fn path_candidates_join_each_directory_with_each_name() {
        let found = path_candidates("/a:/b");
        assert!(found.contains(&PathBuf::from("/a/google-chrome")));
        assert!(found.contains(&PathBuf::from("/b/chromium")));
        assert!(path_candidates("").is_empty());
    }

    #[test]
    fn env_chrome_comes_first_then_known_then_path() {
        let ordered = ordered_candidates(
            Some(PathBuf::from("/env")),
            vec![PathBuf::from("/known")],
            vec![PathBuf::from("/path")],
        );
        assert_eq!(
            ordered,
            vec![
                PathBuf::from("/env"),
                PathBuf::from("/known"),
                PathBuf::from("/path")
            ]
        );
        assert_eq!(
            ordered_candidates(None, Vec::new(), Vec::new()),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn choose_takes_first_supported_probe() {
        let probes = vec![
            (
                PathBuf::from("/old"),
                Some("Google Chrome 127.0.1.2".to_string()),
            ),
            (PathBuf::from("/broken"), None),
            (
                PathBuf::from("/new"),
                Some("Google Chrome 157.0.1.2".to_string()),
            ),
            (
                PathBuf::from("/newer"),
                Some("Google Chrome 158.0.1.2".to_string()),
            ),
        ];
        assert_eq!(choose(&probes), Detection::Found(PathBuf::from("/new")));
        assert_eq!(choose(&probes[..2]), Detection::Missing);
        assert_eq!(choose(&[]), Detection::Missing);
    }
}
