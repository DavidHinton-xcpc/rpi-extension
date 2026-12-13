// Adapted from pi-rust f1ebb788, rpi-cli/src/native_durable. See LICENSE in this directory.
use super::view::{execution_control, quoted, scope, MAX_TEXT_BYTES, SAFETY};
use rpi_durable::runtime::{DurableExecutionIndexSnapshot, DurableExecutionPage};
use std::fmt::Write as _;

pub(super) fn page(page: &DurableExecutionPage) -> Result<String, String> {
    let mut out =
        String::from("Native durable execution page (read-only, explicit continuation)\n");
    writeln!(out, "Captured scope {}", quoted(&page.scope)).unwrap();
    writeln!(out, "Scanned raw records: {} | verified rows: {} | unavailable candidates: {} (NOT an interrupted count).",
        page.scanned_records, page.runs.len(), page.unavailable_runs).unwrap();
    execution_control(
        &mut out,
        page.control.forgotten_run_ids.len(),
        page.control.recovery_request.as_ref().map(|request| {
            (
                request.run_id.as_str(),
                request.unknown_invocation_ids.len(),
                request.started_seq,
                request.observed_history_revision,
            )
        }),
    );
    for run in &page.runs {
        writeln!(
            out,
            "Run {} | status {} | started {} | finished {} | finish record {}",
            quoted(&run.id),
            quoted(&run.status),
            run.started_seq,
            quoted(&run.finished_seq),
            quoted(&run.finished_record_id)
        )
        .unwrap();
    }
    if page.runs.is_empty() {
        out.push_str("No verified run rows in THIS raw-record window; this is not a complete empty-history claim.\n");
    }
    if let Some(next) = &page.next {
        writeln!(
            out,
            "Next page command: /durable runs-page {}",
            quoted(next)
        )
        .unwrap();
        out.push_str("Continue only by explicitly copying that command. Cursor is unsigned position, not authorization or complete-history proof.\n");
    } else {
        out.push_str("No next cursor in this captured scope. No automatic latest-run selection.\n");
    }
    out.push_str("All verified rows in this page are displayed; none omitted. On conflict explicitly restart with /durable runs-page; never mix scopes. Open != Interrupted; run completed != workflow completed.\n");
    out.push_str(SAFETY);
    if out.len() > MAX_TEXT_BYTES {
        // The caller receives only this error, not the built rows or continuation.
        // Otherwise following next would silently skip rows omitted from display.
        return Err("Durable execution page view unavailable: complete page/scope/cursor/safety exceeds 16 KiB. No partial rows or next cursor displayed. This was read-only; no empty history inferred. Use RPC v1 get_durable_runs for the larger page.".into());
    }
    Ok(out)
}

fn display_summary(shown: usize, total: usize) -> String {
    format!("Displayed {shown} of {total} verified run rows; omitted {} whole rows for 16 KiB. No IDs truncated; no pagination. Choose an explicit runId. Open != Interrupted; run completed != workflow completed.\n", total - shown)
}

pub(super) fn index(index: &DurableExecutionIndexSnapshot) -> Result<String, String> {
    let mut out = String::from("Native durable branch run index (read-only)\n");
    scope(&mut out, &index.scope);
    writeln!(out, "Captured leaf {}.", quoted(&index.scope.leaf_id)).unwrap();
    writeln!(out, "Verified runs: {} | unavailable candidates: {} (unproven on this branch, including siblings; NOT an interrupted count).",
        index.runs.len(), index.unavailable_runs).unwrap();
    out.push_str("Descending native start sequence, not latest-run selection.\n");
    execution_control(
        &mut out,
        index.control.forgotten_run_ids.len(),
        index.control.recovery_request.as_ref().map(|request| {
            (
                request.run_id.as_str(),
                request.unknown_invocation_ids.len(),
                request.started_seq,
                request.observed_history_revision,
            )
        }),
    );
    out.push_str("Observe an explicit ID with /durable {\"action\":\"status\",\"runId\":\"<native-run-id>\"}. recover/forget_run still require an explicit business requestId.\n");
    if index.runs.is_empty() {
        out.push_str("No proven, non-forgotten run rows in this captured branch view.\n");
    }
    let mut shown = 0;
    for run in &index.runs {
        let row = format!(
            "Run {} | status {} | started {} | finished {} | finish record {}\n",
            quoted(&run.id),
            quoted(&run.status),
            run.started_seq,
            quoted(&run.finished_seq),
            quoted(&run.finished_record_id),
        );
        let footer = display_summary(shown + 1, index.runs.len());
        if out.len() + row.len() + footer.len() + SAFETY.len() > MAX_TEXT_BYTES {
            break;
        }
        out.push_str(&row);
        shown += 1;
    }
    out.push_str(&display_summary(shown, index.runs.len()));
    out.push_str(SAFETY);
    if out.len() > MAX_TEXT_BYTES {
        // Mandatory scope/counts/safety must fit together. Never truncate a data
        // identity or silently report an empty history to make the view fit.
        return Err("Durable run index view unavailable: required scope/safety summary exceeds 16 KiB. This was read-only; no empty run history inferred.".into());
    }
    Ok(out)
}
