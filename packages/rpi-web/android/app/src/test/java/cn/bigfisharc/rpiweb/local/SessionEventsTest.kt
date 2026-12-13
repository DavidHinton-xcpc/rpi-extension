package cn.bigfisharc.rpiweb.local

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionEventsTest {
    private fun frame(body: String): List<SessionEvents.Frame> = SessionEvents.Decoder().feed(body)

    @Test
    fun decodesEventIdAndDataAcrossLineEndings() {
        val frames = frame("event: agent_settled\r\nid: 42\r\ndata: {\"outcome\":\"completed\"}\r\n\r\n")
        assertEquals(1, frames.size)
        assertEquals("agent_settled", frames[0].event)
        assertEquals(42L, frames[0].id)
        assertEquals("{\"outcome\":\"completed\"}", frames[0].data)
    }

    @Test
    fun splitsFramesSplitAcrossChunks() {
        val decoder = SessionEvents.Decoder()
        // The first chunk completes one frame and leaves `event: age` buffered.
        assertEquals(
            listOf("agent_start"),
            decoder.feed("event: agent_start\ndata: {\"type\":\"agent_start\"}\n\nevent: age").map { it.event },
        )
        val frames = decoder.feed("nt_settled\nid: 7\ndata: {\"outcome\":\"failed\",\"error\":\"boom\"}\n\n")
        assertEquals(listOf("agent_settled"), frames.map { it.event })
        assertEquals(7L, frames.single().id)
        assertEquals("{\"outcome\":\"failed\",\"error\":\"boom\"}", frames.single().data)
    }

    @Test
    fun keepAliveCommentsAndRetryLinesAreIgnored() {
        val frames = frame(": keep-alive\n\nretry: 15000\nevent: ready\ndata: {}\n\n")
        assertEquals(listOf("ready"), frames.map { it.event })
    }

    @Test
    fun multiLineDataIsJoinedWithNewlines() {
        val frames = frame("data: {\"type\":\"message\",\ndata: \"ok\":true}\n\n")
        assertEquals("{\"type\":\"message\",\n\"ok\":true}", frames.single().data)
    }

    @Test
    fun aFrameWithoutDataIsNotDispatched() {
        assertTrue(frame("event: agent_settled\n\n").isEmpty())
    }

    @Test
    fun oversizedInputIsRejected() {
        val decoder = SessionEvents.Decoder()
        val chunk = "x".repeat(1024 * 1024)
        repeat(4) { decoder.feed(chunk) }
        var rejected = false
        try {
            decoder.feed(chunk)
        } catch (expected: IllegalStateException) {
            rejected = true
        }
        assertTrue(rejected)
    }

    @Test
    fun settlementOnlyForAgentSettledWithFailedOutcomes() {
        val interrupted = SessionEvents.settlement(
            SessionEvents.Frame("agent_settled", 9, """{"outcome":"interrupted","pendingResume":true}""")
        )!!
        assertEquals("interrupted", interrupted.outcome)
        assertEquals(9L, interrupted.seq)
        assertTrue(interrupted.failed)
        assertTrue(SessionEvents.boundary(SessionEvents.Frame("agent_start", 8, "{}")))
        assertFalse(SessionEvents.boundary(SessionEvents.Frame("message_update", 8, "{}")))
        assertNull(SessionEvents.settlement(SessionEvents.Frame("agent_start", 8, "{}")))
        assertEquals("settled", SessionEvents.settlement(SessionEvents.Frame("agent_settled", 10, "{}"))!!.outcome)
        val completed = SessionEvents.settlement(SessionEvents.Frame("agent_settled", 11, """{"outcome":"completed"}"""))!!
        assertFalse(completed.failed)
    }
}
