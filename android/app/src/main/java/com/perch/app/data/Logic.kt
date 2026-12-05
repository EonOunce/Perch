package com.perch.app.data

import java.time.Instant
import java.time.LocalDate
import java.time.OffsetDateTime
import java.time.ZoneId
import java.util.UUID

const val DAY_START_HOUR = 4
const val SESSION_GAP_MS = 90_000L
const val LONG_SESSION_MS = 90 * 60_000L
const val MAX_SESSION_MS = 8 * 60 * 60_000L
private const val MINUTE_MS = 60_000L

object Clock {
    val zone: ZoneId get() = ZoneId.systemDefault()

    fun nowText(): String = OffsetDateTime.now().toString()

    fun parseMs(text: String?): Long {
        if (text.isNullOrBlank()) return 0
        return runCatching { OffsetDateTime.parse(text).toInstant().toEpochMilli() }
            .recoverCatching { Instant.parse(text).toEpochMilli() }
            .getOrDefault(0)
    }

    fun localDateAt(ms: Long): String =
        Instant.ofEpochMilli(ms).atZone(zone).minusHours(DAY_START_HOUR.toLong()).toLocalDate().toString()

    fun localDateNow(): String = localDateAt(System.currentTimeMillis())

    fun startOfLocalDate(date: String): Long =
        LocalDate.parse(date).atTime(DAY_START_HOUR, 0).atZone(zone).toInstant().toEpochMilli()
}

object Ids {
    fun new(prefix: String): String = "${prefix}_${UUID.randomUUID().toString().replace("-", "").take(20)}"
    fun device(): String = "dev_${UUID.randomUUID().toString().replace("-", "").take(12)}"
}

object StudyRules {
    fun normalizeAppKey(app: String): String {
        val base = app.split('\\', '/').lastOrNull()?.trim()?.lowercase() ?: app.trim().lowercase()
        return if (base.endsWith(".exe")) base.dropLast(4) else base
    }

    fun normalizePattern(kind: String, pattern: String): String =
        if (kind == "title") pattern.trim().lowercase() else normalizeAppKey(pattern)

    fun ruleId(kind: String, pattern: String): String {
        val normalized = normalizePattern(kind, pattern)
        val hex = fnv1a("$kind:$normalized").toString(16).padStart(16, '0')
        return "r_$hex"
    }

    private fun fnv1a(text: String): ULong {
        var hash = 0xcbf29ce484222325uL
        for (byte in text.toByteArray(Charsets.UTF_8)) {
            hash = hash xor byte.toUByte().toULong()
            hash *= 0x100000001b3uL
        }
        return hash
    }

    data class Hit(val category: String, val ruleId: String, val label: String)

    fun classify(appKey: String, rules: List<Rule>): Hit? {
        val app = normalizeAppKey(appKey)
        var best: Rule? = null
        var bestKey: List<Comparable<*>>? = null
        for (rule in rules) {
            if (!rule.live || rule.ruleMatch.kind != "package") continue
            if (rule.ruleMatch.pattern != app) continue
            val key = listOf<Comparable<*>>(
                if (rule.category == Cat.IGNORE) 3 else 2,
                rule.ruleMatch.pattern.length,
                Clock.parseMs(rule.updatedAt),
            )
            val cmp = if (bestKey == null) 1 else compareKeyLists(key, bestKey)
            if (cmp > 0 || (cmp == 0 && rule.id < best!!.id)) {
                best = rule
                bestKey = key
            }
        }
        val hit = best ?: return null
        return Hit(hit.category, hit.id, hit.label)
    }
}

data class Segment(val localDate: String, val startMs: Long, val endMs: Long)

fun splitAtBoundary(startMs: Long, endMs: Long): List<Segment> {
    if (endMs <= startMs) return emptyList()
    val out = mutableListOf<Segment>()
    var cursor = startMs
    while (cursor < endMs) {
        val date = Clock.localDateAt(cursor)
        val nextBoundary = Clock.startOfLocalDate(date) + 24 * 60 * 60_000L
        val end = minOf(endMs, nextBoundary)
        if (end > cursor) out += Segment(date, cursor, end)
        cursor = end
    }
    return out
}

fun unionMs(intervals: List<Pair<Long, Long>>): Long {
    val sorted = intervals.filter { it.second > it.first }.sortedBy { it.first }
    var total = 0L
    var current: Pair<Long, Long>? = null
    for (interval in sorted) {
        val running = current
        if (running == null) {
            current = interval
        } else if (interval.first <= running.second) {
            current = running.first to maxOf(running.second, interval.second)
        } else {
            total += running.second - running.first
            current = interval
        }
    }
    current?.let { total += it.second - it.first }
    return total
}

fun roundMinutes(ms: Long): Long = if (ms <= 0) 0 else (ms + MINUTE_MS / 2) / MINUTE_MS

fun sessionInterval(session: Session): Pair<Long, Long>? {
    if (session.status != Status.COUNTED) return null
    val start = Clock.parseMs(session.startedAt)
    val end = Clock.parseMs(session.endedAt)
    if (start <= 0 || end <= start) return null
    val counted = session.countedMinutes
    if (counted != null) {
        if (counted <= 0) return null
        return start to start + counted * MINUTE_MS
    }
    return start to end
}

fun sessionMinutes(session: Session): Long {
    if (session.status != Status.COUNTED) return 0
    session.countedMinutes?.let { return it.coerceAtLeast(0).toLong() }
    val start = Clock.parseMs(session.startedAt)
    val end = Clock.parseMs(session.endedAt)
    return roundMinutes(end - start)
}

data class CategoryLine(val category: String, val minutes: Long)

data class DayTotals(
    val totalMinutes: Long,
    val categories: List<CategoryLine>,
) {
    fun minutesOf(category: String): Long = categories.firstOrNull { it.category == category }?.minutes ?: 0
}

fun dayTotals(sessions: List<Session>, date: String): DayTotals {
    val today = sessions.filter { it.localDate == date }
    val byCategory = mutableMapOf<String, MutableList<Pair<Long, Long>>>()
    val goalIntervals = mutableListOf<Pair<Long, Long>>()
    for (session in today) {
        if (session.category == Cat.IGNORE) continue
        val interval = sessionInterval(session) ?: continue
        byCategory.getOrPut(session.category) { mutableListOf() } += interval
        if (Cat.counts(session.category)) goalIntervals += interval
    }
    val lines = byCategory.map { (category, intervals) ->
        CategoryLine(category, roundMinutes(unionMs(intervals)))
    }.filter { it.minutes > 0 }.sortedBy { Cat.all.indexOf(it.category).let { i -> if (i < 0) 99 else i } }
    return DayTotals(roundMinutes(unionMs(goalIntervals)), lines)
}

data class UnknownApp(val appKey: String, val minutes: Long)

fun unknownApps(sessions: List<Session>, date: String): List<UnknownApp> =
    sessions.filter { it.localDate == date && Flag.UNKNOWN in it.flags && it.category != Cat.IGNORE }
        .groupBy { it.appKey }
        .map { (appKey, list) ->
            UnknownApp(appKey, roundMinutes(unionMs(list.mapNotNull(::sessionInterval))))
        }
        .filter { it.minutes > 0 }
        .sortedByDescending { it.minutes }

// ── 学习数据合并（DESIGN §15.8）：按 id 并集，同 id 看 updatedAt、设备与内容，保证对称。 ──

private fun chooseNewer(timeA: Long, contentA: String, timeB: Long, contentB: String, aFirst: Boolean): Boolean {
    if (timeA != timeB) return timeA > timeB
    val cmp = contentA.compareTo(contentB)
    if (cmp != 0) return cmp > 0
    return aFirst
}

fun mergeStudy(local: StudyData, remote: StudyData): StudyData {
    val sessions = LinkedHashMap<String, Session>()
    for (session in local.sessions + remote.sessions) {
        val current = sessions[session.id]
        if (current == null) {
            sessions[session.id] = session
        } else if (compareKeyLists(sessionKey(session), sessionKey(current)) > 0) {
            sessions[session.id] = session
        }
    }
    val rules = LinkedHashMap<String, Rule>()
    for (rule in local.rules + remote.rules) {
        val current = rules[rule.id]
        if (current == null) {
            rules[rule.id] = rule
        } else if (compareKeyLists(ruleKey(rule), ruleKey(current)) > 0) {
            rules[rule.id] = rule
        }
    }
    val reviews = LinkedHashMap<String, DayReview>()
    for (review in local.dayReviews + remote.dayReviews) {
        val current = reviews[review.localDate]
        if (current == null) {
            reviews[review.localDate] = review
        } else if (compareKeyLists(reviewKey(review), reviewKey(current)) > 0) {
            reviews[review.localDate] = review
        }
    }
    val goal = if (compareKeyLists(goalKey(remote.goal), goalKey(local.goal)) > 0) remote.goal else local.goal
    return StudyData(
        schemaVersion = 1,
        generatedAt = null,
        deviceId = local.deviceId,
        goal = goal,
        rules = rules.values.sortedBy { it.id },
        sessions = sessions.values.sortedWith(
            compareBy<Session> { it.localDate }.thenBy { it.startedAt }.thenBy { it.id },
        ),
        dayReviews = reviews.values.sortedBy { it.localDate },
    )
}

private fun compareKeyLists(a: List<Comparable<*>>, b: List<Comparable<*>>): Int {
    for (i in 0 until minOf(a.size, b.size)) {
        val x = a[i]
        val y = b[i]
        val cmp = when {
            x is Long && y is Long -> x.compareTo(y)
            x is Int && y is Int -> x.compareTo(y)
            x is String && y is String -> x.compareTo(y)
            else -> x.toString().compareTo(y.toString())
        }
        if (cmp != 0) return cmp
    }
    return a.size.compareTo(b.size)
}

private fun sessionKey(s: Session): List<Comparable<*>> =
    listOf(Clock.parseMs(s.updatedAt), s.deviceId, s.countedMinutes ?: -1, s.id)

private fun ruleKey(r: Rule): List<Comparable<*>> =
    listOf(
        Clock.parseMs(r.updatedAt),
        r.updatedBy,
        (if (r.deletedAt != null) 2 else 0) + Cat.all.indexOf(r.category).coerceAtLeast(0),
        r.id,
    )

private fun reviewKey(r: DayReview): List<Comparable<*>> =
    listOf(Clock.parseMs(r.updatedAt), r.updatedBy, if (r.resolution == "custom") 1 else 0)

private fun goalKey(g: Goal): List<Comparable<*>> =
    listOf(Clock.parseMs(g.updatedAt), g.updatedBy, g.minutes)

// ── 生活记录合并（窄版）：并集为主，同 id 取较新；不造冲突副本，不丢远端实体。 ──

fun mergePerch(local: PerchData, remote: PerchData): PerchData {
    fun <T> union(
        localRows: List<T>,
        remoteRows: List<T>,
        id: (T) -> String,
        time: (T) -> Long,
        encode: (T) -> String,
    ): List<T> {
        val rows = LinkedHashMap<String, T>()
        for (row in localRows + remoteRows) {
            val current = rows[id(row)]
            if (current == null) rows[id(row)] = row
            else if (chooseNewer(time(row), encode(row), time(current), encode(current), false)) rows[id(row)] = row
        }
        return rows.values.toList()
    }

    val habitRank: (Habit) -> Long = { Clock.parseMs(it.updatedAt) }
    val habits = union(local.habits, remote.habits, { it.id }, habitRank) { PerchJson.encodeToString(Habit.serializer(), it) }
    val markers = union(local.markers, remote.markers, { it.id }, { Clock.parseMs(it.updatedAt) }) {
        PerchJson.encodeToString(Marker.serializer(), it)
    }
    val events = union(local.checkinEvents, remote.checkinEvents, { it.id }, { Clock.parseMs(it.createdAt) }) {
        PerchJson.encodeToString(CheckinEvent.serializer(), it)
    }
    val notes = union(local.notes, remote.notes, { it.id }, { Clock.parseMs(it.updatedAt) }) {
        PerchJson.encodeToString(Note.serializer(), it)
    }
    val moods = union(local.dailyMoods, remote.dailyMoods, { it.id }, { Clock.parseMs(it.updatedAt) }) {
        PerchJson.encodeToString(DailyMood.serializer(), it)
    }
    val graves = union(
        local.tombstones,
        remote.tombstones,
        { "${it.entityType}\u001f${it.entityId}" },
        { Clock.parseMs(it.deletedAt) },
    ) { PerchJson.encodeToString(Tombstone.serializer(), it) }

    return PerchData(
        schemaVersion = 1,
        generatedAt = null,
        deviceId = local.deviceId,
        habits = habits,
        markers = markers,
        checkinEvents = events,
        notes = notes,
        dailyMoods = moods,
        tombstones = graves,
    )
}

object Records {
    fun isTombstoned(data: PerchData, type: String, id: String): Boolean =
        data.tombstones.any { it.entityType == type && it.entityId == id }

    fun activeHabits(data: PerchData): List<Habit> =
        data.habits.filter { !isTombstoned(data, "habit", it.id) && it.archivedAt.isNullOrBlank() }
            .sortedWith(compareBy<Habit> { it.sortOrder }.thenBy { it.id })

    fun effectiveEvent(data: PerchData, habitId: String, date: String): CheckinEvent? {
        val alive = data.checkinEvents.filter {
            it.habitId == habitId && !isTombstoned(data, "checkinEvent", it.id)
        }
        val superseded = alive.mapNotNull { it.supersedesId }.toSet()
        return alive.filter { it.id !in superseded && it.localDate == date }
            .maxWithOrNull(compareBy<CheckinEvent> { Clock.parseMs(it.createdAt) }.thenBy { it.id })
    }

    fun statusOn(data: PerchData, habitId: String, date: String): String {
        return when (effectiveEvent(data, habitId, date)?.status) {
            "done" -> "done"
            "notDone" -> "notDone"
            else -> "none"
        }
    }

    fun todayMood(data: PerchData, date: String): DailyMood? =
        data.dailyMoods.filter { it.localDate == date && !isTombstoned(data, "dailyMood", it.id) }
            .maxByOrNull { Clock.parseMs(it.updatedAt) }

    fun toggleCheckin(
        data: PerchData,
        habitId: String,
        date: String,
        wanted: String,
        deviceId: String,
        now: String = Clock.nowText(),
        source: String = "manual",
    ): PerchData {
        val current = effectiveEvent(data, habitId, date)
        val nextStatus = if (current?.status == wanted) "void" else wanted
        val event = CheckinEvent(
            id = Ids.new("c"),
            habitId = habitId,
            localDate = date,
            status = nextStatus,
            confirmedAt = if (nextStatus == "done") now else null,
            source = source.ifBlank { "manual" },
            supersedesId = current?.id,
            recordedBy = deviceId,
            createdAt = now,
        )
        return data.copy(checkinEvents = data.checkinEvents + event)
    }

    fun setMood(data: PerchData, date: String, score: Int): PerchData {
        val now = Clock.nowText()
        val existing = todayMood(data, date)
        val row = if (existing == null) {
            DailyMood(Ids.new("m"), date, score.coerceIn(0, 100), now)
        } else {
            existing.copy(score = score.coerceIn(0, 100), updatedAt = now)
        }
        return data.copy(dailyMoods = data.dailyMoods.filterNot { it.id == row.id } + row)
    }

    fun addNote(data: PerchData, date: String, text: String): PerchData {
        val clean = text.trim()
        if (clean.isEmpty()) return data
        val now = Clock.nowText()
        return data.copy(notes = data.notes + Note(Ids.new("n"), now, date, clean, emptyList(), now))
    }

    fun notesOn(data: PerchData, date: String): List<Note> =
        data.notes.filter { it.localDate == date && !isTombstoned(data, "note", it.id) }
            .sortedByDescending { Clock.parseMs(it.createdAt) }
}

object StudyOps {
    fun setGoal(data: StudyData, minutes: Int, deviceId: String): StudyData {
        val now = Clock.nowText()
        return data.copy(goal = Goal(minutes.coerceAtLeast(0), now, deviceId))
    }

    fun addRule(
        data: StudyData,
        appKey: String,
        category: String,
        label: String,
        deviceId: String,
    ): StudyData {
        val now = Clock.nowText()
        val pattern = StudyRules.normalizeAppKey(appKey)
        val rule = Rule(
            id = StudyRules.ruleId("package", pattern),
            ruleMatch = RuleMatch("package", pattern),
            category = category,
            label = label,
            updatedAt = now,
            updatedBy = deviceId,
        )
        val rules = data.rules.filterNot { it.id == rule.id } + rule
        val sessions = data.sessions.map { session ->
            if (session.appKey == pattern && session.deviceId == deviceId && Flag.UNKNOWN in session.flags) {
                session.copy(
                    category = category,
                    ruleId = rule.id,
                    flags = session.flags - Flag.UNKNOWN,
                    status = if (category == Cat.IGNORE) Status.EXCLUDED else session.status,
                    updatedAt = now,
                )
            } else {
                session
            }
        }
        return data.copy(rules = rules, sessions = sessions)
    }

    fun todaysSessions(data: StudyData, date: String): List<Session> =
        data.sessions.filter { it.localDate == date }.sortedByDescending { Clock.parseMs(it.startedAt) }
}