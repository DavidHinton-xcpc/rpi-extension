//! Verify an exclusive branch boundary with bounded native metadata reads.
//! Do not infer a parent from the previous row: other lanes are interleaved.
use super::{tool_program_queries, HostSession};
use serde_json::{json, Value};
use std::time::Duration;

enum Search {
    Found(Option<String>),
    More(u64),
}

pub(super) async fn parent(source: &HostSession, target: &str) -> Result<Option<String>, String> {
    if !tool_program_queries::valid_id(target) {
        return Err("Invalid fork entry ID".into());
    }
    let search = async {
        let mut before = None;
        loop {
            let page = source
                .command(
                    "get_session_tree",
                    json!({"limit":40, "beforeSeq":before}),
                    Duration::from_secs(5),
                )
                .await?;
            match lookup(&page, before, target)? {
                Search::Found(parent) => return Ok(parent),
                Search::More(seq) => before = Some(seq),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(30), search)
        .await
        .map_err(|_| "Timed out resolving native fork entry".to_owned())?
}

fn lookup(page: &Value, mut before: Option<u64>, target: &str) -> Result<Search, String> {
    let invalid = "Invalid native tree page";
    let rows = page["entries"]
        .as_array()
        .filter(|r| r.len() <= 40)
        .ok_or(invalid)?;
    for row in rows {
        let seq = row["seq"]
            .as_u64()
            .filter(|s| before.is_none_or(|b| *s < b))
            .ok_or(invalid)?;
        before = Some(seq);
        if row["id"] != target {
            continue;
        }
        if row["kind"] != "message" {
            return Err("Fork target is not a message entry".into());
        }
        return match row.get("parentId") {
            Some(Value::Null) => Ok(Search::Found(None)),
            Some(Value::String(id)) if id != target && tool_program_queries::valid_id(id) => {
                Ok(Search::Found(Some(id.clone())))
            }
            _ => Err(invalid.into()),
        };
    }
    match page.get("nextBeforeSeq") {
        Some(Value::Null) => Err("No matching fork entry".into()),
        Some(next) if !rows.is_empty() => next
            .as_u64()
            .filter(|v| Some(*v) == before)
            .map(Search::More)
            .ok_or_else(|| invalid.into()),
        _ => Err(invalid.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_lookup_uses_parent_links_and_rejects_ambiguous_cursors() {
        let mut page = json!({"entries":[
            {"seq":99,"id":"other","kind":"custom"},
            {"seq":96,"id":"chosen","kind":"message","parentId":"earlier"}
        ],"nextBeforeSeq":96});
        assert!(
            matches!(lookup(&page, None, "chosen"), Ok(Search::Found(Some(p))) if p == "earlier")
        );
        assert!(matches!(
            lookup(&page, None, "earlier"),
            Ok(Search::More(96))
        ));
        assert!(lookup(&page, None, "other").is_err());
        assert!(lookup(&page, Some(99), "chosen").is_err());
        page["nextBeforeSeq"] = json!(99);
        assert!(lookup(&page, None, "absent").is_err());
        page["entries"][1]["parentId"] = Value::Null;
        assert!(matches!(
            lookup(&page, None, "chosen"),
            Ok(Search::Found(None))
        ));
        page["entries"][1]
            .as_object_mut()
            .unwrap()
            .remove("parentId");
        assert!(lookup(&page, None, "chosen").is_err());
    }
}
