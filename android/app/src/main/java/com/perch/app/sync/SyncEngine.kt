package com.perch.app.sync

import android.content.Context
import com.perch.app.data.Clock
import com.perch.app.data.Goal
import com.perch.app.data.PerchData
import com.perch.app.data.PerchJson
import com.perch.app.data.Repo
import com.perch.app.data.StudyData
import com.perch.app.data.SyncUi
import com.perch.app.data.mergePerch
import com.perch.app.data.mergeStudy
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/**
 * 同步两条互不阻塞的通道：`Perch/sync/perch.json`（生活记录）与 `Perch/study.json`（学习）。
 * 安卓窄版没有基线文件，每轮按 id 并集合并；条件写仍用 ETag，避免覆盖另一台设备的新写入。
 */
object SyncEngine {
    const val ENDPOINT = "https://dav.jianguoyun.com/dav/"
    private const val DATA_PATH = "Perch/sync/perch.json"
    private const val STUDY_PATH = "Perch/study.json"

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val mutex = Mutex()

    fun syncNow(context: Context) {
        scope.launch {
            mutex.withLock { run(context.applicationContext) }
        }
    }

    private fun run(context: Context) {
        val account = Repo.syncAccount()
        val password = Repo.syncPassword()
        if (account.isBlank() || password.isBlank()) {
            Repo.setSync(
                SyncUi(
                    configured = false,
                    lastAt = Repo.lastSyncAt(),
                    error = null,
                    note = "还没填坚果云账号与应用专用密码",
                ),
            )
            return
        }
        Repo.setSync(SyncUi(running = true, configured = true, lastAt = Repo.lastSyncAt()))
        val dav = WebDav(ENDPOINT, account, password)
        val errors = mutableListOf<String>()
        var pushed = false

        try {
            pushed = syncData(dav) || pushed
        } catch (e: Exception) {
            errors += "生活记录：${e.message ?: "同步失败"}"
        }
        try {
            pushed = syncStudy(dav) || pushed
        } catch (e: Exception) {
            errors += "学习计时：${e.message ?: "同步失败"}"
        }

        Repo.setSync(
            SyncUi(
                configured = true,
                lastAt = Clock.nowText(),
                error = errors.joinToString("；").ifEmpty { null },
                note = if (errors.isEmpty()) (if (pushed) "已同步" else "云端与这台设备已经一致") else null,
            ),
        )
    }

    /** 返回是否向云端写过东西。 */
    private fun syncData(dav: WebDav): Boolean {
        if (Repo.dataSchemaTooNew) throw SyncException("本机数据版本比这个应用新，已停止上传以免覆盖")
        val local = Repo.perch.value
        val remoteDoc = dav.fetch(DATA_PATH)
        val remote = remoteDoc?.body?.let {
            runCatching { PerchJson.decodeFromString(PerchData.serializer(), it) }.getOrNull()
                ?: throw SyncException("云端 perch.json 读不出来，已停止上传")
        }
        if (remote != null && remote.schemaVersion > 1) {
            throw SyncException("云端数据版本更新，请先升级栖迟")
        }
        val merged = remote?.let { mergePerch(local, it) } ?: local
        var wrote = false
        if (remote == null) {
            if (!dataIsEmpty(merged)) {
                dav.store(DATA_PATH, encode(merged), null)
                wrote = true
            }
        } else if (fingerprintData(merged) != fingerprintData(remote)) {
            dav.store(DATA_PATH, encode(merged), remoteDoc.etag)
            wrote = true
        }
        Repo.applySync(mergePerch(Repo.perch.value, merged), null)
        return wrote
    }

    private fun syncStudy(dav: WebDav): Boolean {
        if (Repo.studySchemaTooNew) throw SyncException("本机学习数据版本比这个应用新，已停止上传以免覆盖")
        val local = Repo.study.value
        val remoteDoc = dav.fetch(STUDY_PATH)
        val remote = remoteDoc?.body?.let {
            runCatching { PerchJson.decodeFromString(StudyData.serializer(), it) }.getOrNull()
                ?: throw SyncException("云端 study.json 读不出来，已停止上传")
        }
        if (remote != null && remote.schemaVersion > 1) {
            throw SyncException("云端学习数据版本更新，请先升级栖迟")
        }
        val merged = remote?.let { mergeStudy(local, it) } ?: local
        var wrote = false
        if (remote == null) {
            if (!studyIsEmpty(merged)) {
                dav.store(STUDY_PATH, encode(merged), null)
                wrote = true
            }
        } else if (fingerprintStudy(merged) != fingerprintStudy(remote)) {
            dav.store(STUDY_PATH, encode(merged), remoteDoc.etag)
            wrote = true
        }
        Repo.applySync(null, mergeStudy(Repo.study.value, merged))
        return wrote
    }

    private fun encode(data: PerchData): String = PerchJson.encodeToString(
        PerchData.serializer(),
        data.copy(schemaVersion = 1, generatedAt = Clock.nowText(), deviceId = Repo.deviceId),
    )

    private fun encode(data: StudyData): String = PerchJson.encodeToString(
        StudyData.serializer(),
        data.copy(schemaVersion = 1, generatedAt = Clock.nowText(), deviceId = Repo.deviceId),
    )

    private fun dataIsEmpty(data: PerchData): Boolean =
        data.habits.isEmpty() && data.checkinEvents.isEmpty() && data.notes.isEmpty() &&
            data.dailyMoods.isEmpty() && data.markers.isEmpty() && data.tombstones.isEmpty()

    private fun studyIsEmpty(data: StudyData): Boolean =
        data.sessions.isEmpty() && data.rules.isEmpty() &&
            data.goal.minutes == 180 && data.goal.updatedAt.isBlank()

    private fun fingerprintData(data: PerchData): String = PerchJson.encodeToString(
        PerchData.serializer(),
        data.copy(
            schemaVersion = 1,
            generatedAt = null,
            deviceId = "",
            habits = data.habits.sortedBy { it.id },
            markers = data.markers.sortedBy { it.id },
            checkinEvents = data.checkinEvents.sortedBy { it.id },
            notes = data.notes.sortedBy { it.id },
            dailyMoods = data.dailyMoods.sortedBy { it.id },
            tombstones = data.tombstones.sortedBy { "${it.entityType}/${it.entityId}" },
        ),
    )

    private fun fingerprintStudy(data: StudyData): String = PerchJson.encodeToString(
        StudyData.serializer(),
        data.copy(
            schemaVersion = 1,
            generatedAt = null,
            deviceId = "",
            goal = Goal(data.goal.minutes, data.goal.updatedAt, data.goal.updatedBy),
            rules = data.rules.sortedBy { it.id },
            sessions = data.sessions.sortedBy { it.id },
            dayReviews = data.dayReviews.sortedBy { it.localDate },
        ),
    )
}