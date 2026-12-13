package cn.bigfisharc.rpiweb.local

import android.webkit.JavascriptInterface
import android.webkit.WebView

/**
 * The one thing the page may ask the shell to do: keep watching a session
 * while the app is in the background. It is write-only and validates every
 * call against the main frame's current origin, because a JavaScript interface
 * is visible to every frame in the WebView, not only the trusted site.
 */
class MonitorBridge(
    private val currentUrl: () -> String?,
    private val trustedOrigin: () -> String,
    private val onArm: (MonitorRequest) -> Unit,
    private val onDisarm: () -> Unit,
) {
    /** A validated request from the page. */
    data class MonitorRequest(val sessionId: String, val after: Long, val title: String)

    @JavascriptInterface
    fun arm(payload: String) {
        if (!trusted()) return
        val request = parse(payload) ?: return
        onArm(request)
    }

    @JavascriptInterface
    fun disarm() {
        if (!trusted()) return
        onDisarm()
    }

    /** True while the main frame is on the configured site. */
    fun trusted(): Boolean = OriginPolicy.isInternal(currentUrl() ?: "", trustedOrigin())

    companion object {
        const val MAX_SESSION_ID = 128
        const val MAX_TITLE = 160
        private const val MAX_PAYLOAD = 2048

        private val SESSION_ID = Regex("^[A-Za-z0-9_-]{1,$MAX_SESSION_ID}$")
        private val STRING_FIELD = Regex("^\\{\"[^\"]+\"\\s*:")

        /**
         * Accept only a flat object of `sessionId`, `after` and `title`.
         * Reading the three fields without a JSON library keeps this
         * unit-testable off-device (the SDK's `org.json` is a stub there);
         * the page is the only producer, and anything malformed is dropped
         * rather than coerced.
         */
        fun parse(payload: String?): MonitorRequest? {
            if (payload.isNullOrBlank() || payload.length > MAX_PAYLOAD) return null
            val text = payload.trim()
            if (!text.startsWith("{") || !text.endsWith("}")) return null
            val session = field(text, "sessionId")?.takeIf { SESSION_ID.matches(it) } ?: return null
            // A present-but-invalid `after` must not silently become 0, which
            // would mean "replay the whole stream"; only its absence does.
            val afterRaw = field(text, "after")
            val after = if (afterRaw == null) 0L else afterRaw.toLongOrNull() ?: return null
            if (after < 0 || after > Int.MAX_VALUE.toLong()) return null
            val title = field(text, "title")?.unescape()?.trim().orEmpty().take(MAX_TITLE)
            return MonitorRequest(session, after, title)
        }

        /** Value of a top-level `"name": …` member: a quoted string or a bare number. */
        internal fun field(json: String, name: String): String? {
            val match = Regex("\"${Regex.escape(name)}\"\\s*:\\s*(\"(?:[^\"\\\\]|\\\\.)*\"|-?\\d+)").find(json) ?: return null
            return match.groupValues[1].removeSurrounding("\"")
        }

        private fun String.unescape(): String = replace(Regex("\\\\(.)")) { m ->
            when (m.groupValues[1][0]) {
                'n' -> "\n"; 't' -> "\t"; 'r' -> "\r"
                'u' -> m.groupValues[1].substring(1).toIntOrNull(16)?.let { Character.toString(it) } ?: ""
                else -> m.groupValues[1]
            }
        }
    }
}

/** Installs the bridge on a WebView. */
fun WebView.installMonitorBridge(bridge: MonitorBridge) {
    addJavascriptInterface(bridge, "RpiMonitor")
}
