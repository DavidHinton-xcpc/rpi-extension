package cn.bigfisharc.rpiweb.local

/**
 * What the monitor should show, derived only from the frames it has read.
 * Pure logic with no Android dependency so the notification lifecycle is
 * unit-tested off-device.
 *
 * A run is "in flight" from `agent_start` until the next `agent_settled`.
 * The stream may be opened mid-run (the page was backgrounded after the run
 * began), so the first frame does not have to be an `agent_start`.
 */
object MonitorState {
    sealed interface View {
        /** Nothing has arrived yet; stay quiet until a boundary is observed. */
        data object Idle : View

        /** A run is in flight; show the ongoing notification. */
        data object Running : View

        /** A run just ended; show the result notification once. */
        data class Settled(val settlement: SessionEvents.Settlement) : View
    }

    /**
     * Reduce one frame. Returns the view to render after it, or `null` when
     * the frame does not change what is shown. A second `agent_start` while
     * already running (a queued follow-up turn) keeps the ongoing state and
     * is not reported as a new result.
     */
    fun reduce(current: View, frame: SessionEvents.Frame): View? {
        if (!SessionEvents.boundary(frame)) return null
        val settlement = SessionEvents.settlement(frame)
        return when {
            settlement != null -> View.Settled(settlement)
            current is View.Running -> null
            else -> View.Running
        }
    }

    /**
     * The sequence to resume from after the monitor stops: one past the last
     * frame it saw, so the page's own replay starts where this left off.
     */
    fun nextCursor(frame: SessionEvents.Frame, current: Long): Long =
        frame.id?.let { maxOf(current, it + 1) } ?: current

    /** A settlement worth a result notification; `compacted` is bookkeeping. */
    fun reportable(settlement: SessionEvents.Settlement): Boolean =
        settlement.outcome != "compacted"
}
