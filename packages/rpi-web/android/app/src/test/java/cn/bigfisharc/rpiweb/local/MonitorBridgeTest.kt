package cn.bigfisharc.rpiweb.local

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class MonitorBridgeTest {
    private val origin = "https://work.example"
    private var page: String? = "https://work.example/"
    private val armed = mutableListOf<MonitorBridge.MonitorRequest>()
    private var disarmed = 0

    private fun bridge() = MonitorBridge(
        currentUrl = { page },
        trustedOrigin = { origin },
        onArm = { armed.add(it) },
        onDisarm = { disarmed++ },
    )

    @Test
    fun parsesABoundedRequest() {
        val request = MonitorBridge.parse("""{"sessionId":"0a228e00-4c39_1","after":41,"title":"Fix the login bug"}""")!!
        assertEquals("0a228e00-4c39_1", request.sessionId)
        assertEquals(41L, request.after)
        assertEquals("Fix the login bug", request.title)
    }

    @Test
    fun afterDefaultsToZeroAndTitleIsOptional() {
        val request = MonitorBridge.parse("""{"sessionId":"abc"}""")!!
        assertEquals(0L, request.after)
        assertEquals("", request.title)
    }

    @Test
    fun rejectsMalformedAndUnsafePayloads() {
        val bad = listOf(
            "",
            "   ",
            "null",
            "[]",
            "{}",
            """{"sessionId":""}""",
            """{"sessionId":"a b"}""",
            """{"sessionId":"a';drop"}""",
            """{"sessionId":"x/y"}""",
            """{"sessionId":"${"x".repeat(129)}"}""",
            """{"sessionId":"abc","after":-1}""",
            """{"sessionId":"abc","after":2147483648}""",
            """{"sessionId":"abc","after":"soon"}""",
            """{"sessionId":"${"x".repeat(3000)}"}""",
        )
        for (payload in bad) assertNull("must reject: $payload", MonitorBridge.parse(payload))
    }

    @Test
    fun onlyTheTrustedMainFrameCanArmOrDisarm() {
        val bridge = bridge()
        bridge.arm("""{"sessionId":"abc","after":1}""")
        assertEquals(1, armed.size)
        bridge.disarm()
        assertEquals(1, disarmed)

        for (untrusted in listOf("https://evil.example/", "http://work.example/", "about:blank", null)) {
            page = untrusted
            bridge.arm("""{"sessionId":"abc"}""")
            bridge.disarm()
        }
        assertEquals("an untrusted page must not arm the monitor", 1, armed.size)
        assertEquals("an untrusted page must not disarm the monitor", 1, disarmed)
    }

    @Test
    fun aLookalikeOriginIsNotTrusted() {
        page = "https://work.example.evil.test/"
        assertNull(if (bridge().trusted()) "trusted" else null)
        page = "https://work.example:8443/"
        assertNull(if (bridge().trusted()) "trusted" else null)
    }

    @Test
    fun aTitleWithEscapesAndTruncationIsReadVerbatim() {
        val request = MonitorBridge.parse("""{"sessionId":"abc","title":"a \"quoted\" title\twith tab"}""")!!
        assertEquals("a \"quoted\" title\twith tab", request.title)
        val long = MonitorBridge.parse("""{"sessionId":"abc","title":"${"y".repeat(400)}"}""")!!
        assertEquals(MonitorBridge.MAX_TITLE, long.title.length)
    }
}
