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
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlin.random.Random

/** 远端读不懂或版本更新：这一路先停，等用户处理或手动点一次。 */
private class PauseSyncException(message: String) : Exception(message)

/**
 * 同步两条互不阻塞的通道：`Perch/sync/perch.json`（生活记录）与 `Perch/study.json`（学习）。
 * 前台每 8 秒轮询一次，先发条件 GET；没有变化只花一个 304 请求。
 * 多设备并发时用 ETag 条件写，412 就重取、重合，最多 3 次。
 */
object SyncEngine {
    const val ENDPOINT = "https://dav.jianguoyun.com/dav/"
    private const val DATA_PATH = "Perch/sync/perch.json"
    private const val STUDY_PATH = "Perch/study.json"
    private const val KEY_DATA = "data"
    private const val KEY_STUDY = "study"
    private const val MAX_ROUNDS = 4

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val mutex = Mutex()

    /** 手动「立即同步」：清掉暂停位，失败也重试一次。 */
    fun syncNow(context: Context) {
        scope.launch { sync(context.applicationContext, force = true) }
    }

    /** 前台轮询与后台定时任务都走这里；`force = false` 时遵守暂停位。 */
    suspend fun sync(context: Context, force: Boolean = false) {
        // 前台轮询从 compose 协程调进来，落在这里的是主线程；OkHttp 是阻塞调用，必须换到 IO。
        withContext(Dispatchers.IO) {
            mutex.withLock { run(context.applicationContext, force) }
        }
    }

    private data class ChannelResult(val wrote: Boolean, val note: String? = null)

    private suspend fun run(context: Context, force: Boolean) {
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
        val notes = mutableListOf<String>()
        var pushed = false

        try {
            val result = syncData(dav, force)
            pushed = pushed || result.wrote
            result.note?.let(notes::add)
        } catch (e: PauseSyncException) {
            pause(KEY_DATA)
            errors += "生活记录：${e.message ?: "同步已暂停"}"
        } catch (e: Exception) {
            errors += "生活记录：${e.message ?: "同步失败"}"
        }
        try {
            val result = syncStudy(dav, force)
            pushed = pushed || result.wrote
            result.note?.let(notes::add)
        } catch (e: PauseSyncException) {
            pause(KEY_STUDY)
            errors += "学习计时：${e.message ?: "同步已暂停"}"
        } catch (e: Exception) {
            errors += "学习计时：${e.message ?: "同步失败"}"
        }

        val error = errors.joinToString("；").ifEmpty { null }
        Repo.setSync(
            SyncUi(
                configured = true,
                lastAt = Clock.nowText(),
                error = error,
                note = if (error == null) {
                    notes.ifEmpty { listOf(if (pushed) "已同步" else "云端与这台设备已经一致") }.joinToString("；")
                } else {
                    null
                },
            ),
        )
    }

    private fun pause(key: String) {
        val state = Repo.remoteState(key)
        Repo.setRemoteState(key, state.etag, state.fingerprint, paused = true)
    }

    private suspend fun syncData(dav: WebDav, force: Boolean): ChannelResult {
        val state = Repo.remoteState(KEY_DATA)
        if (state.paused && !force) {
            return ChannelResult(false, "生活记录同步已暂停，点「立即同步」重试")
        }
        if (Repo.dataSchemaTooNew) throw PauseSyncException("本机数据版本比这个应用新，已停止上传以免覆盖")
        val local = Repo.perch.value
        val localFp = fingerprintData(local)
        var etag = state.etag
        var round = 0
        while (true) {
            round += 1
            if (round > 1) delay(jitterDelay())
            if (round > MAX_ROUNDS) throw SyncException("生活记录刚被另一台设备改过，稍后再试")
            try {
                when (val fetched = dav.fetchConditional(DATA_PATH, etag)) {
                    is RemoteFetch.Missing -> {
                        if (dataIsEmpty(local)) {
                            Repo.setRemoteState(KEY_DATA, null, localFp, false)
                            return ChannelResult(false)
                        }
                        val newEtag = dav.store(DATA_PATH, encode(local), null)
                        Repo.setRemoteState(KEY_DATA, newEtag, localFp, false)
                        return ChannelResult(true)
                    }
                    is RemoteFetch.NotModified -> {
                        if (localFp == state.fingerprint) {
                            Repo.setRemoteState(KEY_DATA, etag, localFp, false)
                            return ChannelResult(false)
                        }
                        val newEtag = dav.store(DATA_PATH, encode(local), etag)
                        Repo.setRemoteState(KEY_DATA, newEtag, localFp, false)
                        return ChannelResult(true)
                    }
                    is RemoteFetch.Found -> {
                        val remote = runCatching {
                            PerchJson.decodeFromString(PerchData.serializer(), fetched.doc.body)
                        }.getOrNull() ?: throw PauseSyncException("云端 perch.json 读不出来，已停止上传")
                        if (remote.schemaVersion > 1) {
                            throw PauseSyncException("云端数据版本更新，请先升级栖迟")
                        }
                        val merged = mergePerch(local, remote)
                        val mergedFp = fingerprintData(merged)
                        val changed = mergedFp != localFp
                        Repo.applySync(mergePerch(Repo.perch.value, merged), null)
                        if (mergedFp == fingerprintData(remote)) {
                            Repo.setRemoteState(KEY_DATA, fetched.doc.etag, mergedFp, false)
                            return ChannelResult(changed)
                        }
                        val newEtag = dav.store(DATA_PATH, encode(merged), fetched.doc.etag)
                        Repo.setRemoteState(KEY_DATA, newEtag, mergedFp, false)
                        return ChannelResult(true)
                    }
                }
            } catch (_: PreconditionFailedException) {
                etag = null
            }
        }
    }

    private suspend fun syncStudy(dav: WebDav, force: Boolean): ChannelResult {
        val state = Repo.remoteState(KEY_STUDY)
        if (state.paused && !force) {
            return ChannelResult(false, "学习计时同步已暂停，点「立即同步」重试")
        }
        if (Repo.studySchemaTooNew) throw PauseSyncException("本机学习数据版本比这个应用新，已停止上传以免覆盖")
        val local = Repo.study.value
        val localFp = fingerprintStudy(local)
        var etag = state.etag
        var round = 0
        while (true) {
            round += 1
            if (round > 1) delay(jitterDelay())
            if (round > MAX_ROUNDS) throw SyncException("学习计时刚被另一台设备改过，稍后再试")
            try {
                when (val fetched = dav.fetchConditional(STUDY_PATH, etag)) {
                    is RemoteFetch.Missing -> {
                        if (studyIsEmpty(local)) {
                            Repo.setRemoteState(KEY_STUDY, null, localFp, false)
                            return ChannelResult(false)
                        }
                        val newEtag = dav.store(STUDY_PATH, encode(local), null)
                        Repo.setRemoteState(KEY_STUDY, newEtag, localFp, false)
                        return ChannelResult(true)
                    }
                    is RemoteFetch.NotModified -> {
                        if (localFp == state.fingerprint) {
                            Repo.setRemoteState(KEY_STUDY, etag, localFp, false)
                            return ChannelResult(false)
                        }
                        val newEtag = dav.store(STUDY_PATH, encode(local), etag)
                        Repo.setRemoteState(KEY_STUDY, newEtag, localFp, false)
                        return ChannelResult(true)
                    }
                    is RemoteFetch.Found -> {
                        val remote = runCatching {
                            PerchJson.decodeFromString(StudyData.serializer(), fetched.doc.body)
                        }.getOrNull() ?: throw PauseSyncException("云端 study.json 读不出来，已停止上传")
                        if (remote.schemaVersion > 1) {
                            throw PauseSyncException("云端学习数据版本更新，请先升级栖迟")
                        }
                        val merged = mergeStudy(local, remote)
                        val mergedFp = fingerprintStudy(merged)
                        val changed = mergedFp != localFp
                        Repo.applySync(null, mergeStudy(Repo.study.value, merged))
                        if (mergedFp == fingerprintStudy(remote)) {
                            Repo.setRemoteState(KEY_STUDY, fetched.doc.etag, mergedFp, false)
                            return ChannelResult(changed)
                        }
                        val newEtag = dav.store(STUDY_PATH, encode(merged), fetched.doc.etag)
                        Repo.setRemoteState(KEY_STUDY, newEtag, mergedFp, false)
                        return ChannelResult(true)
                    }
                }
            } catch (_: PreconditionFailedException) {
                etag = null
            }
        }
    }

    private fun jitterDelay(): Long = 500L + Random.nextLong(1500L)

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

    /** 默认目标不算内容：两台设备都还没记过任何学习东西时，不在云上建空文件。 */
    private fun studyIsEmpty(data: StudyData): Boolean =
        data.sessions.isEmpty() && data.rules.isEmpty() && data.dayReviews.isEmpty()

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
