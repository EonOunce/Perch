package com.perch.app.service

import android.app.AppOpsManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.app.usage.UsageEvents
import android.app.usage.UsageStatsManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.Process
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import com.perch.app.MainActivity
import com.perch.app.R
import com.perch.app.data.Cat
import com.perch.app.data.Clock
import com.perch.app.data.Repo
import com.perch.app.data.Source
import com.perch.app.data.TrackerState
import com.perch.app.data.dayTotals
import com.perch.app.data.roundMinutes
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * 安卓学习采集：每 30 秒问一次 UsageStats，把前台切换变成区间写进 study.json。
 * 不读屏幕、不用无障碍；只认包名，不存标题与内容。
 */
class TrackerService : Service() {
    companion object {
        private const val CHANNEL = "perch-tracking"
        private const val NOTIFICATION_ID = 41
        const val ACTION_TOGGLE_PAPER = "com.perch.app.action.TOGGLE_PAPER"
        const val ACTION_PAUSE = "com.perch.app.action.PAUSE"

        fun start(context: Context) {
            runCatching {
                ContextCompat.startForegroundService(context, Intent(context, TrackerService::class.java))
            }
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, TrackerService::class.java))
        }

        fun refresh(context: Context) {
            runCatching {
                ContextCompat.startForegroundService(
                    context,
                    Intent(context, TrackerService::class.java).setAction(ACTION_TOGGLE_PAPER).putExtra("refreshOnly", true),
                )
            }
        }

        /** 栖迟自己回到前台：上一段到此为止，但服务继续等下一个前台应用。 */
        fun pause(context: Context) {
            runCatching {
                context.startService(Intent(context, TrackerService::class.java).setAction(ACTION_PAUSE))
            }
        }

        fun hasUsageAccess(context: Context): Boolean {
            val appOps = context.getSystemService(Context.APP_OPS_SERVICE) as AppOpsManager
            val mode = appOps.checkOpNoThrow(
                AppOpsManager.OPSTR_GET_USAGE_STATS,
                Process.myUid(),
                context.packageName,
            )
            return mode == AppOpsManager.MODE_ALLOWED
        }
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private var job: Job? = null
    private lateinit var usage: UsageStatsManager
    private lateinit var sessionizer: Sessionizer
    private var screenOn = true
    private val homePackages = mutableSetOf<String>()

    private val screenReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val now = System.currentTimeMillis()
            if (intent.action == Intent.ACTION_SCREEN_OFF) {
                screenOn = false
                sessionizer.end(now)?.let { close(it) }
                persist(now)
                refreshNotification()
            } else if (intent.action == Intent.ACTION_SCREEN_ON) {
                screenOn = true
                persist(now)
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
        Repo.init(this)
        usage = getSystemService(Context.USAGE_STATS_SERVICE) as UsageStatsManager
        sessionizer = Sessionizer(Repo.tracker.value.currentPackage, Repo.tracker.value.currentStartMs)
        createChannel()
        ServiceCompat.startForeground(
            this,
            NOTIFICATION_ID,
            buildNotification(),
            if (Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0,
        )
        registerReceiver(
            screenReceiver,
            IntentFilter().apply {
                addAction(Intent.ACTION_SCREEN_OFF)
                addAction(Intent.ACTION_SCREEN_ON)
            },
        )
        homePackages += runCatching {
            packageManager.resolveActivity(
                Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_HOME),
                android.content.pm.PackageManager.MATCH_DEFAULT_ONLY,
            )?.activityInfo?.packageName
        }.getOrNull().orEmpty()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_TOGGLE_PAPER) {
            if (intent.getBooleanExtra("refreshOnly", false).not()) Repo.togglePaper()
            refreshNotification()
            return START_STICKY
        }
        if (intent?.action == ACTION_PAUSE) {
            val now = System.currentTimeMillis()
            sessionizer.end(now)?.let { close(it) }
            persist(now)
            refreshNotification()
            return START_STICKY
        }
        if (job == null) {
            job = scope.launch {
                while (isActive) {
                    runCatching { sample() }
                    refreshNotification()
                    delay(30_000)
                }
            }
        }
        return START_STICKY
    }

    private fun sample() {
        val now = System.currentTimeMillis()
        val tracker = Repo.tracker.value
        val cursor = if (tracker.cursorMs in 1 until now) tracker.cursorMs else now - 60_000
        sessionizer.currentPkg = tracker.currentPackage
        sessionizer.currentStartMs = tracker.currentStartMs

        sessionizer.rollCap(now)?.let { close(it) }

        if (screenOn) {
            runCatching {
                val events = usage.queryEvents(cursor, now)
                val event = UsageEvents.Event()
                while (events.hasNextEvent()) {
                    events.getNextEvent(event)
                    if (!isForegroundEvent(event.eventType)) continue
                    val pkg = event.packageName ?: continue
                    val skipped = pkg == packageName || pkg in homePackages || pkg == "com.android.systemui"
                    if (!skipped && pkg == sessionizer.currentPkg) continue
                    sessionizer.resume(pkg, event.timeStamp, skipped).forEach(::close)
                }
            }
        }

        if (!screenOn) {
            sessionizer.end(now)?.let { close(it) }
        }
        persist(now)
    }

    private fun isForegroundEvent(type: Int): Boolean =
        type == UsageEvents.Event.ACTIVITY_RESUMED || type == UsageEvents.Event.MOVE_TO_FOREGROUND

    private fun close(interval: Sessionizer.Closed) {
        Repo.recordInterval(interval.pkg, interval.startMs, interval.endMs, Source.AUTO)
    }

    private fun persist(cursorMs: Long) {
        val paper = Repo.tracker.value
        Repo.setTracker(
            TrackerState(
                currentPackage = sessionizer.currentPkg,
                currentStartMs = sessionizer.currentStartMs,
                cursorMs = cursorMs,
                paperStartMs = paper.paperStartMs,
                paperCategory = paper.paperCategory,
            ),
        )
    }

    private fun createChannel() {
        val manager = getSystemService(NotificationManager::class.java)
        val channel = NotificationChannel(CHANNEL, "学习计时", NotificationManager.IMPORTANCE_LOW).apply {
            description = "只在通知栏显示今日学习时长，不响铃、不弹窗"
            setSound(null, null)
            enableVibration(false)
            setShowBadge(false)
        }
        manager.createNotificationChannel(channel)
    }

    private fun buildNotification(): Notification {
        val tracker = Repo.tracker.value
        val today = Clock.localDateNow()
        val learned = dayTotals(Repo.study.value.sessions, today).totalMinutes
        val paperMinutes = if (tracker.paperStartMs > 0) {
            roundMinutes(System.currentTimeMillis() - tracker.paperStartMs)
        } else {
            0
        }
        val text = when {
            tracker.paperStartMs > 0 -> "纸质学习 · 已 ${paperMinutes} 分钟"
            sessionizer.currentPkg.isNotEmpty() && sessionizer.currentStartMs > 0 -> {
                val running = roundMinutes(System.currentTimeMillis() - sessionizer.currentStartMs)
                "正在 ${Repo.labelFor(sessionizer.currentPkg)} · $running 分钟 · 今日 ${learned} 分钟"
            }
            else -> "今日已学 ${learned} 分钟"
        }
        val open = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val paperIntent = PendingIntent.getService(
            this,
            1,
            Intent(this, TrackerService::class.java).setAction(ACTION_TOGGLE_PAPER),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_perch)
            .setContentTitle(if (tracker.paperStartMs > 0) "栖迟 · 纸质学习中" else "栖迟 · 学习计时")
            .setContentText(text)
            .setContentIntent(open)
            .addAction(0, if (tracker.paperStartMs > 0) "结束纸质" else "纸质学习", paperIntent)
            .setOngoing(true)
            .setSilent(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .build()
    }

    private fun refreshNotification() {
        runCatching {
            getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, buildNotification())
        }
    }

    override fun onDestroy() {
        job?.cancel()
        runCatching { unregisterReceiver(screenReceiver) }
        sessionizer.end(System.currentTimeMillis())?.let { close(it) }
        persist(System.currentTimeMillis())
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null
}

/** 锁屏下拉的「栖迟·纸质」磁贴：不打开应用也能开始/结束纸质计时。 */
class PaperTileService : android.service.quicksettings.TileService() {
    override fun onStartListening() {
        super.onStartListening()
        Repo.init(this)
        updateTile()
    }

    override fun onClick() {
        super.onClick()
        Repo.init(this)
        Repo.togglePaper()
        updateTile()
        TrackerService.refresh(this)
    }

    private fun updateTile() {
        val active = Repo.tracker.value.paperStartMs > 0
        val tile = qsTile ?: return
        tile.state = if (active) android.service.quicksettings.Tile.STATE_ACTIVE else android.service.quicksettings.Tile.STATE_INACTIVE
        tile.label = if (active) "栖迟·纸质中" else "栖迟·纸质"
        tile.updateTile()
    }
}

class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED) return
        Repo.init(context)
        if (Repo.autoTrack() && TrackerService.hasUsageAccess(context)) {
            TrackerService.start(context)
        }
    }
}

private fun defaultPaperCategory(): String = Cat.OTHER_ENGLISH