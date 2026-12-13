package cn.bigfisharc.rpiweb.local

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.BufferedReader
import java.io.InputStreamReader
import java.net.ServerSocket
import java.net.URL
import java.nio.charset.StandardCharsets
import kotlin.concurrent.thread

/**
 * Drives the decoder and the state machine off a real HTTP socket whose bytes
 * match the bridge's SSE wire format (axum: `event:`/`id:`/`data:`, LF line
 * ends, a blank line ends a frame, `:` comments are the 15-second keep-alive).
 * This is the path the monitor takes while the page is suspended.
 */
class SessionEventsWireTest {
    /** Bytes for one bridge frame. */
    private fun frame(event: String, id: Long?, data: String) = buildString {
        append("event: ").append(event).append('\n')
        if (id != null) append("id: ").append(id).append('\n')
        append("data: ").append(data).append("\n\n")
    }

    private fun serve(chunks: List<String>, after: (Long) -> Unit = {}): ServerSocket {
        val server = ServerSocket(0)
        thread {
            val socket = server.accept()
            val request = BufferedReader(InputStreamReader(socket.getInputStream())).readLine() ?: ""
            after(Regex("after=(\\d+)").find(request)!!.groupValues[1].toLong())
            val out = socket.getOutputStream()
            out.write("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n".toByteArray())
            for (chunk in chunks) {
                out.write(chunk.toByteArray(StandardCharsets.UTF_8)); out.flush()
                Thread.sleep(40)
            }
            socket.close(); server.close()
        }
        return server
    }

    private fun read(server: ServerSocket, cursor: Long = 0, action: (String) -> Unit) {
        val connection = URL("http://127.0.0.1:${server.localPort}/api/v1/sessions/s/events?after=$cursor").openConnection()
        connection.getInputStream().bufferedReader(StandardCharsets.UTF_8).use { reader ->
            val buffer = CharArray(7) // deliberately small: frames split mid-line
            while (true) {
                val n = reader.read(buffer); if (n < 0) break
                action(String(buffer, 0, n))
            }
        }
    }

    @Test
    fun aSplitStreamYieldsStartThenSettlementAndAdvancesTheCursor() {
        val ready = frame("ready", null, """{"type":"ready"}""")
        val start = frame("agent_start", 10, """{"type":"agent_start"}""")
        val settled = frame("agent_settled", 11, """{"type":"agent_settled","outcome":"completed"}""")
        // Every frame is cut at arbitrary offsets, including inside a header.
        val wire = ready + ": keep-alive\n\n" + start + ": keep-alive\n\n" + settled
        val server = serve(wire.chunked(13))
        val decoder = SessionEvents.Decoder()
        var view: MonitorState.View = MonitorState.View.Idle
        var cursor = 0L
        val events = mutableListOf<String>()
        read(server) { chunk ->
            for (f in decoder.feed(chunk)) {
                events.add(f.event)
                view = MonitorState.reduce(view, f) ?: view
                cursor = MonitorState.nextCursor(f, cursor)
            }
        }
        assertEquals(listOf("ready", "agent_start", "agent_settled"), events)
        val result = view as MonitorState.View.Settled
        assertEquals("completed", result.settlement.outcome)
        assertEquals(11L, result.settlement.seq)
        assertEquals("resume one past the settlement", 12L, cursor)
    }

    @Test
    fun resumingFromTheCursorDoesNotReportAnAlreadySeenSettlement() {
        // Two runs: 10-11 then 12-13. The monitor saw the first and stopped;
        // the page re-arms it at cursor 12 — one past the `agent_start` it
        // had already applied — so the bridge replays only what came after.
        // The stream therefore opens mid-run and the first boundary is the
        // settlement itself, which must still be reported.
        data class Logged(val seq: Long, val frame: String)
        val log = listOf(
            Logged(10, frame("agent_start", 10, """{"type":"agent_start"}""")),
            Logged(11, frame("agent_settled", 11, """{"outcome":"completed"}""")),
            Logged(12, frame("agent_start", 12, """{"type":"agent_start"}""")),
            Logged(13, frame("agent_settled", 13, """{"outcome":"failed","error":"boom"}""")),
        )
        fun replayAfter(cursor: Long): Triple<Long, List<String>, MonitorState.View> {
            var requested = -1L
            val server = serve(log.filter { it.seq > cursor }.map { it.frame }) { requested = it }
            val decoder = SessionEvents.Decoder()
            var view: MonitorState.View = MonitorState.View.Running
            var at = cursor
            val events = mutableListOf<String>()
            read(server, cursor) { chunk ->
                for (f in decoder.feed(chunk)) {
                    events.add(f.event)
                    view = MonitorState.reduce(view, f) ?: view
                    at = MonitorState.nextCursor(f, at)
                }
            }
            return Triple(requested, events, view)
        }
        val (requested, events, view) = replayAfter(12)
        assertEquals(12L, requested)
        assertEquals(listOf("agent_settled"), events)
        val result = view as MonitorState.View.Settled
        assertEquals("failed", result.settlement.outcome)
        assertEquals(13L, result.settlement.seq)
    }
}
