//! Unauthenticated, locally declared model counts for interactive configuration.
//! The RPC model list is intentionally narrower: only it can authorize a switch.
use super::{session_project, Service};
use std::{collections::BTreeMap, time::Duration};

impl Service {
    /// Read the local host's built-in and models.json catalog. Never load
    /// another copy of extensions or query a remote provider during discovery.
    pub async fn local_provider_counts(
        &self,
        session_id: &str,
    ) -> Result<BTreeMap<String, usize>, String> {
        if self.local_host_socket.is_some() || self.is_closing() {
            return Err("Local model discovery unavailable".into());
        }
        let project = session_project(self, session_id).await?;
        let permit = self
            .resource_workers
            .clone()
            .try_acquire_owned()
            .map_err(|_| "Resource discovery is busy")?;
        let bin = self.config.rpi_bin.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let (success, stdout, _) = crate::resources::local::invoke(
                &bin,
                &project.root,
                &["--no-extensions".into(), "--list-models".into()],
                1024 * 1024,
                Duration::from_secs(3),
            )
            .map_err(|_| "Cannot read the local model catalog")?;
            if !success {
                return Err("Model discovery failed".to_owned());
            }
            parse(&stdout).ok_or_else(|| "Unrecognized model catalog".to_owned())
        })
        .await
        .map_err(|_| "Model discovery worker stopped")?
    }
}

// Discard everything except provider names and counts. Fail closed if a
// host has a different table format. The RPC catalog remains usable alone.
fn parse(data: &[u8]) -> Option<BTreeMap<String, usize>> {
    let mut lines = std::str::from_utf8(data).ok()?.lines();
    let header = lines.next()?;
    if !header.split_whitespace().eq([
        "provider", "model", "context", "max-out", "thinking", "images",
    ]) {
        return None;
    }
    let mut counts = BTreeMap::new();
    for line in lines {
        let fields = line.split_whitespace().collect::<Vec<_>>();
        if fields.len() != 6
            || fields[0].chars().any(char::is_control)
            || !matches!(fields[4], "yes" | "no")
            || !matches!(fields[5], "yes" | "no")
        {
            return None;
        }
        *counts.entry(fields[0].to_owned()).or_insert(0) += 1;
    }
    Some(counts)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_counts_exclude_model_details_and_reject_diagnostics() {
        let header = "provider  model  context  max-out  thinking  images\n";
        let data = format!("{header}a b 1K 5K yes no\na c 4K 3K no yes\nb b 32K 2K no yes\n");
        assert_eq!(
            parse(data.as_bytes()),
            Some(BTreeMap::from([("a".into(), 2), ("b".into(), 1)]))
        );
        assert!(parse(b"diagnostics").is_none());
        assert!(parse(format!("{header}warning: not a model\n").as_bytes()).is_none());
    }
}
