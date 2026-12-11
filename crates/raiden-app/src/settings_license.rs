//! Bundled model and asset licenses for the settings centre.
//!
//! The list is parsed from the repository's `assets/LICENSE.md` at build time
//! (`include_str!`), so adding an asset to the manifest automatically shows up
//! in 「安全与关于」. Nothing is hand-copied into the UI.

/// The asset manifest that every bundled binary must be recorded in.
pub const LICENSE_MANIFEST: &str = include_str!("../../../assets/LICENSE.md");

/// One asset heading plus its declared license.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LicenseEntry {
    /// Asset path from the manifest heading.
    pub asset: String,
    /// Short license statement (first sentence of the manifest line).
    pub license: String,
}

/// Parses the manifest into its asset/license pairs.
///
/// Sections without a `- **License:**` line (for example the closing
/// 「Forbidden material」 policy section) are ignored. The parser is
/// deliberately forgiving: it only needs the two markers the repository's
/// template defines, so a future copy edit does not need code changes.
pub fn bundled_licenses(manifest: &str) -> Vec<LicenseEntry> {
    let mut entries = Vec::new();
    let mut current_asset: Option<String> = None;

    for line in manifest.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            current_asset = Some(heading_asset(heading));
            continue;
        }
        let Some(license) = line
            .trim_start()
            .strip_prefix("- **License:**")
            .map(str::trim)
        else {
            continue;
        };
        let Some(asset) = current_asset.take() else {
            continue;
        };
        if asset.is_empty() || license.is_empty() {
            continue;
        }
        entries.push(LicenseEntry {
            asset,
            license: first_sentence(license),
        });
    }

    entries
}

/// Parses the manifest compiled into this build.
pub fn bundled_licenses_from_assets() -> Vec<LicenseEntry> {
    bundled_licenses(LICENSE_MANIFEST)
}

/// Uses the first backticked path in a heading, falling back to the plain
/// heading text. This handles headings with a trailing Chinese note.
fn heading_asset(heading: &str) -> String {
    let heading = heading.trim();
    if let Some(start) = heading.find('`')
        && let Some(end) = heading[start + 1..].find('`')
    {
        return heading[start + 1..start + 1 + end].trim().to_string();
    }
    heading.to_string()
}

/// Keeps the license line short enough for a settings list while preserving
/// the license identifier(s). Only the first sentence is shown.
fn first_sentence(license: &str) -> String {
    let end = license
        .find(". ")
        .or_else(|| license.find('。'))
        .unwrap_or(license.len());
    license[..end].trim_end_matches(['.', '。']).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_read_from_the_asset_manifest() {
        let entries = bundled_licenses_from_assets();
        assert!(
            entries.len() >= 5,
            "expected the bundled model, runtime and benchmark entries, got {entries:?}"
        );
        assert!(entries.iter().any(|entry| entry.asset.contains("vits")));
        assert!(entries.iter().any(|entry| entry.asset.contains("rtmpose")));
        assert!(
            entries
                .iter()
                .any(|entry| entry.asset.contains("onnxruntime"))
        );
    }

    #[test]
    fn the_known_licenses_are_present_and_shortened() {
        let entries = bundled_licenses_from_assets();
        let licenses: Vec<&str> = entries.iter().map(|entry| entry.license.as_str()).collect();
        assert!(licenses.iter().any(|line| line.starts_with("CC0-1.0")));
        assert!(licenses.iter().any(|line| line.starts_with("Apache-2.0")));
        assert!(licenses.iter().any(|line| line.starts_with("MIT")));
        assert!(
            licenses
                .iter()
                .any(|line| line.starts_with("public domain"))
        );
        for line in licenses {
            assert!(!line.contains(". To the extent"), "{line}");
        }
    }

    #[test]
    fn headings_with_a_chinese_note_still_yield_the_path() {
        let manifest = "\
## `benchmarks/squat/`（基准夹具）
- **License:** public domain. Size 1 byte.
";
        let entries = bundled_licenses(manifest);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].asset, "benchmarks/squat/");
        assert_eq!(entries[0].license, "public domain");
    }

    #[test]
    fn sections_without_a_license_line_are_skipped() {
        let manifest = "\
## `assets/model.bin`
- **License:** MIT. Extra detail.

## Forbidden material
Do not commit non-redistributable assets.
";
        let entries = bundled_licenses(manifest);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].asset, "assets/model.bin");
    }
}
