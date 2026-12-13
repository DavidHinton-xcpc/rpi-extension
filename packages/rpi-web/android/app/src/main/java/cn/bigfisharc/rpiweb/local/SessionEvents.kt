package cn.bigfisharc.rpiweb.local

/** Server-sent-events decoding for the session stream. No Android dependency. */
object SessionEvents {
    /** The bridge bounds frames far below this; it only stops unbounded growth. */
    const val MAX_FRAME_CHARS = 4 * 1024 * 1024

    /**
     * One decoded frame. `id` is the bridge's event sequence when it sent one;
     * `data` is the raw JSON text (several `data:` lines joined with `\n`).
     */
    data class Frame(val event: String, val id: Long?, val data: String)

    /**
     * Incremental decoder. Call [feed] with each body chunk; it returns the
     * frames completed by that chunk. A frame ends at a blank line, lines end
     * with LF or CRLF, comment lines are the bridge's keep-alive and carry
     * nothing to dispatch.
     */
    class Decoder {
        private val buffer = StringBuilder()
        private var event: String? = null
        private var id: Long? = null
        private val data = mutableListOf<String>()

        fun feed(chunk: String): List<Frame> {
            if (buffer.length + chunk.length > MAX_FRAME_CHARS)
                throw IllegalStateException("SSE frame too large")
            buffer.append(chunk)
            val frames = mutableListOf<Frame>()
            while (true) {
                // `indexOf` answers -1, not null: an absent newline ends the
                // chunk and leaves the partial frame buffered.
                val newline = buffer.indexOf('\n')
                if (newline < 0) break
                val end = if (newline > 0 && buffer[newline - 1] == '\r') newline - 1 else newline
                val line = buffer.substring(0, end)
                buffer.delete(0, newline + 1)
                if (line.isEmpty()) {
                    if (data.isNotEmpty()) frames.add(Frame(event ?: "message", id, data.joinToString("\n")))
                    reset()
                } else if (!line.startsWith(":")) {
                    val colon = line.indexOf(':')
                    val field = if (colon < 0) line else line.substring(0, colon)
                    var value = if (colon < 0) "" else line.substring(colon + 1)
                    if (value.startsWith(" ")) value = value.substring(1)
                    when (field) {
                        "event" -> event = value
                        "id" -> id = value.toLongOrNull()
                        "data" -> data.add(value)
                    }
                }
            }
            return frames
        }

        private fun reset() {
            event = null
            id = null
            data.clear()
        }
    }

    /** Same list the Web client uses for its error toast and "failed" marker. */
    val FAILED_OUTCOMES = setOf("failed", "error", "interrupted", "aborted", "stopped")

    /** A run boundary the monitor reports on: `agent_start` or `agent_settled`. */
    fun boundary(frame: Frame): Boolean =
        frame.event == "agent_start" || frame.event == "agent_settled"

    /**
     * The settlement of an `agent_settled` frame, or `null` for any other
     * frame. The bridge serialises `outcome` as a plain JSON string; reading
     * it without a JSON library keeps this unit-testable off-device.
     */
    fun settlement(frame: Frame): Settlement? {
        if (frame.event != "agent_settled") return null
        val outcome = Regex("\"outcome\"\\s*:\\s*\"([^\"]*)\"").find(frame.data)?.groupValues?.get(1)
            ?.takeIf { it.isNotBlank() } ?: "settled"
        return Settlement(outcome, frame.id)
    }

    data class Settlement(val outcome: String, val seq: Long?) {
        val failed: Boolean get() = outcome in FAILED_OUTCOMES
    }
}
