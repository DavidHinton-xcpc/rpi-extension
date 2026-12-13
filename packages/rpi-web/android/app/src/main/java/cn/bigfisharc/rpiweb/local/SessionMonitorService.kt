package cn.bigfisharc.rpiweb.local

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.util.Log
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.nio.charset.StandardCharsets
import kotlin.concurrent.thread

/**
 * Keeps one session's event stream open while the WebView is backgrounded.
 *
 * Once the Activity is paused the system WebView suspends the page's
 * JavaScript and network, so the Web client can neither follow a run nor
 * report how it ended. This service owns the stream instead: it connects with
 * the WebView's own session cookie, shows an ongoing notification while a run
 * is in flight, and a result notification when the run settles. The outcome
 * is also kept so the page can pick it up on return.
 *
 * It never sends a command: the stream is read-only, and the page remains the
 * only thing that steers the session.
 */
class SessionMonitorService : Service() {
    private val lock = Any()
    private var worker: Thread? = null
    private var active: Monitor? = null

    private class Monitor(
        val origin: String,
        val sessionId: String,
        @Volatile var cursor: Long,
        @Volatile var title: String,
        @Volatile var cookie: String,
        @Volatile var cancelled: Boolean = false,
    ) {
        /** The open stream, if any: cancelling disconnects it to unblock a read. */
        @Volatile var connection: HttpURLConnection? = null
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            stopMonitor()
            return START_NOT_STICKY
        }
        val origin = OriginPolicy.normalize(intent?.getStringExtra(EXTRA_ORIGIN) ?: "")
        val sessionId = intent?.getStringExtra(EXTRA_SESSION)?.takeIf { it.isNotBlank() }
        if (origin == null || sessionId == null) {
            stopSelf()
            return START_NOT_STICKY
        }
        val requested = Monitor(
            origin = origin,
            sessionId = sessionId,
            cursor = intent.getLongExtra(EXTRA_AFTER, 0L).coerceAtLeast(0L),
            title = intent.getStringExtra(EXTRA_TITLE)?.trim()?.takeIf { it.isNotEmpty() }
                ?: getString(R.string.monitor_default_title),
            cookie = intent.getStringExtra(EXTRA_COOKIE) ?: "",
        )
        ensureChannels()
        synchronized(lock) {
            val running = active
            if (running != null && running.origin == requested.origin && running.sessionId == requested.sessionId) {
                // The page re-armed the same session (it returned to the
                // foreground and left again). Adopt the newer title and
                // cookie, and never move the cursor backwards over frames
                // this service has already read.
                running.cursor = maxOf(running.cursor, requested.cursor)
                running.title = requested.title
                running.cookie = requested.cookie
                startForeground(ONGOING_ID, ongoingNotification(running))
                return START_STICKY
            }
            running?.let(::cancel)
            active = requested
            startForeground(ONGOING_ID, ongoingNotification(requested))
            worker = thread(name = "rpi-session-monitor") { run(requested) }
        }
        return START_STICKY
    }

    /** Mark a monitor cancelled and unblock a read that is waiting on its socket. */
    private fun cancel(monitor: Monitor) {
        monitor.cancelled = true
        monitor.connection?.disconnect()
    }

    private fun stopMonitor() {
        synchronized(lock) {
            active?.let(::cancel)
            active = null
            worker = null
        }
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private fun run(monitor: Monitor) {
        var backoff = 2_000L
        var view: MonitorState.View = MonitorState.View.Idle
        while (!monitor.cancelled) {
            try {
                val outcome = follow(monitor) { frame ->
                    val next = MonitorState.reduce(view, frame)
                    monitor.cursor = MonitorState.nextCursor(frame, monitor.cursor)
                    if (next != null) view = next
                    next
                }
                when (outcome) {
                    Outcome.UNAUTHENTICATED, Outcome.MISSING -> {
                        // The lease expired, the user logged out elsewhere, or
                        // the session is gone. Nothing to watch: stop quietly.
                        finish(monitor)
                        return
                    }
                    Outcome.CANCELLED -> return
                    Outcome.DISCONNECTED -> backoff = 2_000L
                }
            } catch (cause: Exception) {
                if (monitor.cancelled) return
                Log.w(TAG, "session stream failed", cause)
            }
            // A dropped stream is retried with capped backoff so a sleeping
            // phone is not woken by a tight reconnect loop.
            var waited = 0L
            while (!monitor.cancelled && waited < backoff) {
                Thread.sleep(250); waited += 250
            }
            backoff = (backoff * 2).coerceAtMost(60_000L)
        }
    }

    private enum class Outcome { DISCONNECTED, UNAUTHENTICATED, MISSING, CANCELLED }

    /**
     * Open the event stream and feed its frames to [onFrame] until the socket
     * closes. The ongoing notification is updated from the page of the run.
     */
    private fun follow(monitor: Monitor, onFrame: (SessionEvents.Frame) -> MonitorState.View?): Outcome {
        val url = URL("${monitor.origin}/api/v1/sessions/${enc(monitor.sessionId)}/events?after=${monitor.cursor}")
        val connection = url.openConnection() as HttpURLConnection
        monitor.connection = connection
        try {
            connection.apply {
                connectTimeout = 20_000
                readTimeout = 0 // the bridge sends a 15-second keep-alive comment
                instanceFollowRedirects = false
                setRequestProperty("Accept", "text/event-stream")
                setRequestProperty("Cache-Control", "no-store")
                if (monitor.cookie.isNotEmpty()) setRequestProperty("Cookie", monitor.cookie)
            }
            val status = connection.responseCode
            if (status == 401 || status == 403) return Outcome.UNAUTHENTICATED
            if (status == 404) return Outcome.MISSING
            if (status != 200) return Outcome.DISCONNECTED
            val decoder = SessionEvents.Decoder()
            val reader = connection.inputStream.bufferedReader(StandardCharsets.UTF_8)
            val buffer = CharArray(8192)
            while (!monitor.cancelled) {
                val read = reader.read(buffer)
                if (read < 0) return Outcome.DISCONNECTED
                var view: MonitorState.View? = null
                for (frame in decoder.feed(String(buffer, 0, read))) view = onFrame(frame) ?: view
                if (view != null) render(monitor, view)
            }
            return Outcome.CANCELLED
        } finally {
            monitor.connection = null
            connection.disconnect()
        }
    }

    private fun render(monitor: Monitor, view: MonitorState.View) {
        when (view) {
            is MonitorState.View.Running -> notify(ONGOING_ID, ongoingNotification(monitor))
            is MonitorState.View.Settled -> {
                if (!MonitorState.reportable(view.settlement)) {
                    notify(ONGOING_ID, ongoingNotification(monitor))
                    return
                }
                finished[monitor.sessionId] = view.settlement
                notify(RESULT_ID, resultNotification(monitor, view.settlement))
                // The run is over, so nothing is left to watch: drop the
                // ongoing notice and let the service go. The result
                // notification stays until the user opens or dismisses it.
                monitor.cancelled = true
                finish(monitor)
            }
            MonitorState.View.Idle -> Unit
        }
    }

    /** Stop after a terminal stream condition; nothing is left to report. */
    private fun finish(monitor: Monitor) {
        synchronized(lock) {
            if (active === monitor) {
                active = null
                worker = null
            }
        }
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private fun manager() = getSystemService(NotificationManager::class.java)

    // minSdk is 26, so channels always exist; no version guard is needed.
    private fun ensureChannels() {
        val manager = manager()
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL_ONGOING, getString(R.string.monitor_channel_ongoing), NotificationManager.IMPORTANCE_LOW).apply {
                setShowBadge(false)
            },
        )
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL_RESULT, getString(R.string.monitor_channel_result), NotificationManager.IMPORTANCE_DEFAULT).apply {
                setShowBadge(false)
            },
        )
    }

    private fun contentIntent(sessionId: String): PendingIntent = PendingIntent.getActivity(
        this, 0,
        Intent(this, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            putExtra(MainActivity.EXTRA_OPEN_SESSION, sessionId)
        },
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )

    private fun builder(channel: String) = Notification.Builder(this, channel)

    private fun ongoingNotification(monitor: Monitor): Notification =
        builder(CHANNEL_ONGOING)
            .setSmallIcon(R.drawable.ic_monitor)
            .setContentTitle(getString(R.string.monitor_ongoing_title))
            .setContentText(getString(R.string.monitor_ongoing_text, monitor.title))
            .setContentIntent(contentIntent(monitor.sessionId))
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setCategory(Notification.CATEGORY_SERVICE)
            .apply {
                // The IMPORTANCE_LOW channel is already silent on every
                // supported release; this only keeps the ongoing notice out
                // of the heads-up area where the platform offers it.
                if (Build.VERSION.SDK_INT >= 31) setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
            }
            .build()

    private fun resultNotification(monitor: Monitor, settlement: SessionEvents.Settlement): Notification {
        val failed = settlement.failed
        return builder(CHANNEL_RESULT)
            .setSmallIcon(R.drawable.ic_monitor)
            .setContentTitle(getString(if (failed) R.string.monitor_result_failed else R.string.monitor_result_completed))
            .setContentText(monitor.title)
            .setContentIntent(contentIntent(monitor.sessionId))
            .setAutoCancel(true)
            .setCategory(Notification.CATEGORY_STATUS)
            .build()
    }

    private fun notify(id: Int, notification: Notification) {
        runCatching { manager().notify(id, notification) }
    }

    companion object {
        private const val TAG = "rpi-monitor"
        private const val CHANNEL_ONGOING = "rpi_monitor_ongoing"
        private const val CHANNEL_RESULT = "rpi_monitor_result"
        private const val ONGOING_ID = 7101
        private const val RESULT_ID = 7102
        const val ACTION_STOP = "cn.bigfisharc.rpiweb.local.monitor.STOP"
        const val EXTRA_ORIGIN = "origin"
        const val EXTRA_SESSION = "session"
        const val EXTRA_AFTER = "after"
        const val EXTRA_TITLE = "title"
        const val EXTRA_COOKIE = "cookie"

        /**
         * Settlements observed while the page was suspended, keyed by session.
         * The Activity reads and clears a session's entry on resume so the
         * page can reconcile with what the notification already announced.
         */
        val finished = java.util.concurrent.ConcurrentHashMap<String, SessionEvents.Settlement>()

        private fun enc(value: String): String =
            java.net.URLEncoder.encode(value, "UTF-8").replace("+", "%20")
    }
}
