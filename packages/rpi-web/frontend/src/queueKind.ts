/**
 * The native host reports a queued entry's kind with `QueueKind::as_str()`,
 * where the next-run queue serialises as `nextRun`. `rpc_queue_message` only
 * accepts `nextTurn | next_run` for that queue, so re-submitting a reported
 * kind verbatim fails with `unknown queue kind: nextRun` after the original
 * entry was already cancelled. Map every reported spelling to the delivery
 * value the host accepts.
 */
const deliverAs: Record<string, string> = {
  steer: "steer",
  followUp: "followUp",
  follow_up: "followUp",
  nextTurn: "nextTurn",
  nextRun: "nextTurn",
  next_run: "nextTurn",
};

/**
 * The `deliverAs` value for a reported queue kind, or `null` when the entry
 * cannot be re-queued through `queue_message` (for example `context`, which
 * native code commits at a turn boundary and never accepts as a delivery).
 */
export function queueDeliverAs(kind: string): string | null {
  return deliverAs[kind] ?? null;
}

/**
 * Goal dispatches through SendMessage, which can enqueue ordinary user text
 * while a run is active. Hosts without origin metadata expose the prompt
 * envelope from rpi-goal/src/prompts.rs. Require both its heading and body
 * markers so ordinary messages that mention Goal still appear in the queue.
 */
export function isGoalDispatchPrompt(text: string): boolean {
  const [heading] = text.split("\n", 1);
  const goalHeading =
    heading === "Work on the active goal until it is complete." ||
    /^Continue the active goal until it is complete\. This is automatic continuation #\d+; the full objective persists across turns\.$/.test(
      heading,
    ) ||
    heading.startsWith(
      "The completion claim for the active goal was reviewed by an external verifier and rejected.",
    );
  return (
    goalHeading &&
    text.includes("\n<goal_objective>\n") &&
    text.includes("\n</goal_objective>\n\n<goal_id>\n") &&
    text.includes("\n</goal_id>\nThis goal_id is only the stale-turn guard") &&
    text.includes("\n\nGoal-mode rules:\n")
  );
}
