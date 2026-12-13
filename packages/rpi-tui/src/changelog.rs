//! Native release notes arrive as paged Markdown over RPC.
use crate::{
    appearance::{self, Preferences},
    session::Session,
    ui::Screen,
};
use semver::Version;
use serde_json::json;

pub(crate) async fn load(session: &Session, all: bool) -> Result<String, String> {
    let mut markdown = String::new();
    loop {
        let offset = markdown.len();
        let reply = session
            .command(json!({"type":"get_changelog","all":all,"offset":offset}))
            .await?;
        let page = reply["markdown"]
            .as_str()
            .filter(|page| page.len() <= 16 * 1024)
            .ok_or("Invalid native changelog page")?;
        markdown.push_str(page);
        if reply["nextOffset"].is_null() {
            break;
        }
        if page.is_empty() || reply["nextOffset"] != markdown.len() {
            return Err("Invalid native changelog cursor".into());
        }
    }
    if markdown.is_empty() {
        markdown = "No changelog entries found.".into();
    }
    Ok(markdown)
}

fn version(text: &str) -> Option<Version> {
    Version::parse(text).ok()
}

// The native RPC formats each release as "## MAJOR.MINOR.PATCH".
fn releases(markdown: &str) -> Vec<(Version, &str)> {
    let mut starts = Vec::new();
    let mut offset = 0;
    for line in markdown.split_inclusive('\n') {
        if let Some(v) = line.trim_end().strip_prefix("## ").and_then(version) {
            starts.push((v, offset));
        }
        offset += line.len();
    }
    let mut end = markdown.len();
    let mut sections = Vec::new();
    for (v, start) in starts.into_iter().rev() {
        sections.push((v, markdown[start..end].trim_end()));
        end = start;
    }
    sections.sort_by(|a, b| b.0.cmp(&a.0));
    sections
}

fn record(candidate: &Version) {
    let _ = Preferences::update(|prefs| {
        if prefs
            .last_host_version
            .as_deref()
            .and_then(version)
            .as_ref()
            .is_none_or(|last| last < candidate)
        {
            prefs.last_host_version = Some(candidate.to_string());
        }
    });
}

pub(crate) async fn startup(
    session: &Session,
    screen: &Screen,
    prefs: &Preferences,
    current: Option<&str>,
    resumed: bool,
) {
    let legacy = if prefs.last_host_version.is_none() {
        appearance::legacy_changelog_version()
    } else {
        None
    };
    let existing = prefs.last_host_version.is_some()
        || legacy.is_some()
        || appearance::agent_dir().is_some_and(|dir| dir.join(".setup_done").exists());
    screen.first_launch();
    let Some(current) = current.and_then(version) else {
        return;
    };
    let mut last = prefs.last_host_version.as_deref().and_then(version);
    if last.as_ref().is_some_and(|seen| seen >= &current) || (resumed && legacy.is_none()) {
        return;
    }
    if existing {
        let Ok(notes) = load(session, last.is_some() || legacy.is_some()).await else {
            return;
        };
        let sections = releases(&notes);
        if let Some(old) = legacy.as_deref().and_then(version) {
            // The older shared key may name another product's release.
            if sections.iter().any(|(v, _)| *v == old) {
                if resumed || old >= current {
                    record(&old);
                    return;
                }
                last = Some(old);
            }
        }
        // Resuming history leaves unseen changes pending for an empty session.
        if resumed {
            return;
        }
        let unseen = sections
            .into_iter()
            .filter(|(v, _)| v <= &current && last.as_ref().map_or(v == &current, |seen| v > seen))
            .map(|(_, body)| body)
            .collect::<Vec<_>>()
            .join("\n\n");
        if !unseen.is_empty() {
            screen.release_notes(&current.to_string(), &unseen, prefs.collapse_changelog);
        }
    }
    record(&current);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_headings_bound_sections_and_use_numeric_version_order() {
        let notes = "## 1.2.0\n\n### Added\n\nBody\n\n## 1.10.0\n\nFirst\n";
        let sections = releases(notes);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].1, "## 1.10.0\n\nFirst");
        assert_eq!(sections[1].1, "## 1.2.0\n\n### Added\n\nBody");
    }
}
