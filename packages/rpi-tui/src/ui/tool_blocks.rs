//! Plain-text fallback for the same bounded display data as Web cards.
use serde_json::Value;

fn cell(value: &Value) -> Option<&str> {
    let text = value.as_str()?;
    (text.len() <= 640
        && !text
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')))
    .then_some(text)
}
fn strings(value: &Value, max: usize) -> Option<Vec<&str>> {
    value
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= max)?
        .iter()
        .map(cell)
        .collect()
}
fn render(block: &Value) -> Option<String> {
    match block["type"].as_str()? {
        "text" => Some(cell(&block["value"])?.to_owned()),
        "badge" => Some(format!("[{}]", cell(&block["value"])?)),
        "progress" => {
            let value = block["value"].as_u64().filter(|v| *v <= 100)?;
            let n = value as usize / 5;
            Some(format!(
                "[{}{}] {value}%",
                "=".repeat(n),
                " ".repeat(20 - n)
            ))
        }
        "list" => Some(
            strings(&block["items"], 12)?
                .into_iter()
                .map(|s| format!("• {s}"))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        "table" => {
            let columns = strings(&block["columns"], 6)?;
            let rows = block["rows"]
                .as_array()
                .filter(|r| !r.is_empty() && r.len() <= 12)?;
            let mut lines = vec![columns.join(" │ ")];
            for row in rows {
                let cells = strings(row, 6)?;
                if cells.len() != columns.len() {
                    return None;
                }
                lines.push(cells.join(" │ "));
            }
            Some(lines.join("\n"))
        }
        _ => None,
    }
}
pub(super) fn display(blocks: &Value) -> String {
    let Some(blocks) = blocks.as_array().filter(|v| v.len() <= 6) else {
        return String::new();
    };
    blocks
        .iter()
        .filter_map(render)
        .collect::<Vec<_>>()
        .join("\n")
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn malformed_blocks_do_not_change_a_parallel_summary() {
        let result = display(&json!([
            {"type":"text","value":"\u{1b}[31m"},
            {"type":"list","items":["file","task"]},
            {"type":"table","columns":["File","Lines"],"rows":[["a.rs","17"]]},
            {"type":"progress","value":75},
            {"type":"badge","value":"Checked"},
            {"type":"progress","value":101}
        ]));
        assert!(
            result.contains("• file")
                && result.contains("a.rs │ 17")
                && result.contains("75%")
                && result.contains("[Checked]")
        );
        assert!(!result.contains("101") && !result.contains('\u{1b}'));
    }
}
