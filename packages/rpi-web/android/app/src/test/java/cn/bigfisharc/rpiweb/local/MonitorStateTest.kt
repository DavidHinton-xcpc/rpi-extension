package cn.bigfisharc.rpiweb.local

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MonitorStateTest {
    private fun frame(event: String, id: Long, data: String = "{}") = SessionEvents.Frame(event, id, data)

    @Test
    fun startThenSettleReportsOneResult() {
        var view: MonitorState.View = MonitorState.View.Idle
        view = MonitorState.reduce(view, frame("agent_start", 10))!!
        assertEquals(MonitorState.View.Running, view)
        assertNull(MonitorState.reduce(view, frame("message_update", 11)))
        val settled = MonitorState.reduce(view, frame("agent_settled", 12, """{"outcome":"completed"}""")) as MonitorState.View.Settled
        assertEquals("completed", settled.settlement.outcome)
        assertEquals(12L, settled.settlement.seq)
        assertFalse(settled.settlement.failed)
    }

    @Test
    fun aStreamOpenedMidRunStillReportsItsResult() {
        // The page was backgrounded after `agent_start`; the first boundary
        // the monitor sees is the settlement itself.
        val view = MonitorState.reduce(
            MonitorState.View.Idle,
            frame("agent_settled", 30, """{"outcome":"failed","error":"boom"}"""),
        ) as MonitorState.View.Settled
        assertTrue(view.settlement.failed)
    }

    @Test
    fun aQueuedFollowUpTurnKeepsRunningWithoutANewResult() {
        var view: MonitorState.View = MonitorState.View.Running
        assertNull(MonitorState.reduce(view, frame("agent_start", 20)))
        view = MonitorState.reduce(view, frame("agent_settled", 21, """{"outcome":"completed"}"""))!!
        assertTrue(view is MonitorState.View.Settled)
    }

    @Test
    fun afterASettlementTheNextStartRunsAgain() {
        var view: MonitorState.View = MonitorState.View.Settled(SessionEvents.Settlement("completed", 5))
        view = MonitorState.reduce(view, frame("agent_start", 6))!!
        assertEquals(MonitorState.View.Running, view)
    }

    @Test
    fun cursorAdvancesPastTheHighestSequenceSeen() {
        assertEquals(13L, MonitorState.nextCursor(frame("agent_settled", 12), 0L))
        assertEquals(40L, MonitorState.nextCursor(frame("agent_start", 12), 40L))
        assertEquals(7L, MonitorState.nextCursor(frame("ready", 0L, "{}").copy(id = null), 7L))
    }

    @Test
    fun compactionIsNotAReportableResult() {
        assertFalse(MonitorState.reportable(SessionEvents.Settlement("compacted", 3)))
        assertTrue(MonitorState.reportable(SessionEvents.Settlement("completed", 3)))
        assertTrue(MonitorState.reportable(SessionEvents.Settlement("interrupted", 3)))
    }
}
