package com.perch.app

import com.perch.app.data.CheckinEvent
import com.perch.app.data.DailyMood
import com.perch.app.data.Habit
import com.perch.app.data.Note
import com.perch.app.data.PerchData
import com.perch.app.data.Records
import com.perch.app.data.Flag
import com.perch.app.data.Session
import com.perch.app.data.Tombstone
import com.perch.app.data.mergePerch
import com.perch.app.data.unknownApps
import com.perch.app.service.Sessionizer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RecordsAndTrackerTest {
    private val t0 = "2026-12-05T08:00:00+08:00"

    private fun habit(id: String = "h1") = Habit(
        id = id,
        name = "阅读",
        createdAt = t0,
        updatedAt = t0,
    )

    @Test
    fun checkin_toggle_keeps_one_effective_event_and_can_undo() {
        var data = PerchData(deviceId = "dev_a", habits = listOf(habit()))
        data = Records.toggleCheckin(data, "h1", "2026-12-05", "done", "dev_a", "2026-12-05T09:00:00+08:00")
        assertEquals("done", Records.statusOn(data, "h1", "2026-12-05"))
        data = Records.toggleCheckin(data, "h1", "2026-12-05", "done", "dev_a", "2026-12-05T09:05:00+08:00")
        assertEquals("none", Records.statusOn(data, "h1", "2026-12-05"))
        data = Records.toggleCheckin(data, "h1", "2026-12-05", "notDone", "dev_a", "2026-12-05T09:10:00+08:00")
        assertEquals("notDone", Records.statusOn(data, "h1", "2026-12-05"))
        assertEquals(3, data.checkinEvents.size)
        assertEquals(2, data.checkinEvents.mapNotNull { it.supersedesId }.size)
    }

    @Test
    fun mood_reuses_the_same_row_for_the_day() {
        var data = PerchData(deviceId = "dev_a")
        data = Records.setMood(data, "2026-12-05", 40)
        data = Records.setMood(data, "2026-12-05", 70)
        assertEquals(1, data.dailyMoods.size)
        assertEquals(70, data.dailyMoods.first().score)
    }

    @Test
    fun merge_is_union_and_idempotent() {
        val local = PerchData(
            deviceId = "dev_a",
            habits = listOf(habit()),
            notes = listOf(Note("n1", t0, "2026-12-05", "本地", emptyList(), t0)),
            tombstones = listOf(Tombstone("habit", "old", t0, "dev_a")),
        )
        val remote = PerchData(
            deviceId = "dev_b",
            checkinEvents = listOf(
                CheckinEvent("c1", "h1", "2026-12-05", "done", t0, "manual", null, "dev_b", "", t0),
            ),
            dailyMoods = listOf(DailyMood("m1", "2026-12-05", 60, t0)),
            tombstones = listOf(Tombstone("habit", "old", t0, "dev_a")),
        )
        val merged = mergePerch(local, remote)
        assertEquals(1, merged.habits.size)
        assertEquals(1, merged.notes.size)
        assertEquals(1, merged.checkinEvents.size)
        assertEquals(1, merged.dailyMoods.size)
        assertEquals(1, merged.tombstones.size)
        assertEquals(merged.copy(deviceId = ""), mergePerch(local, remote).copy(deviceId = ""))
        assertEquals(merged.copy(deviceId = ""), mergePerch(remote, local).copy(deviceId = ""))
    }

    @Test
    fun newest_mood_wins() {
        val older = DailyMood("m1", "2026-12-05", 30, "2026-12-05T08:00:00+08:00")
        val newer = DailyMood("m1", "2026-12-05", 80, "2026-12-05T12:00:00+08:00")
        val merged = mergePerch(PerchData(deviceId = "a", dailyMoods = listOf(older)), PerchData(deviceId = "b", dailyMoods = listOf(newer)))
        assertEquals(80, merged.dailyMoods.first().score)
        val mirrored = mergePerch(PerchData(deviceId = "b", dailyMoods = listOf(newer)), PerchData(deviceId = "a", dailyMoods = listOf(older)))
        assertEquals(80, mirrored.dailyMoods.first().score)
    }

    @Test
    fun sessionizer_closes_on_switch_and_skips_the_launcher() {
        val s = Sessionizer()
        assertEquals(emptyList<Sessionizer.Closed>(), s.resume("com.a", 1_000))
        assertEquals(emptyList<Sessionizer.Closed>(), s.resume("com.a", 2_000))
        val switched = s.resume("com.b", 11_000)
        assertEquals(listOf(Sessionizer.Closed("com.a", 1_000, 11_000)), switched)
        val home = s.resume("com.launcher", 21_000, skipped = true)
        assertEquals(listOf(Sessionizer.Closed("com.b", 11_000, 21_000)), home)
        assertNull(s.end(30_000))
    }

    @Test
    fun sessionizer_caps_eight_hour_segments() {
        val start = 1_000L
        val s = Sessionizer("com.a", start)
        val cut = s.rollCap(start + 9 * 60 * 60_000L)
        assertEquals(start + 8 * 60 * 60_000L, cut!!.endMs)
        assertEquals(start + 8 * 60 * 60_000L, s.currentStartMs)
        assertNull(s.rollCap(start + 9 * 60 * 60_000L))
    }

    @Test
    fun unknown_apps_are_grouped_by_package() {
        fun row(id: String, start: String, end: String) = Session(
            id = id,
            deviceId = "dev_a",
            appKey = "com.x",
            category = "other",
            localDate = "2026-12-05",
            startedAt = start,
            endedAt = end,
            source = "auto",
            status = "counted",
            flags = listOf(Flag.UNKNOWN),
            createdAt = start,
            updatedAt = start,
        )
        val rows = listOf(
            row("a", "2026-12-05T10:00:00+08:00", "2026-12-05T10:05:00+08:00"),
            row("b", "2026-12-05T11:00:00+08:00", "2026-12-05T11:10:00+08:00"),
        )
        val apps = unknownApps(rows, "2026-12-05")
        assertEquals(1, apps.size)
        assertEquals(15, apps.first().minutes)
    }

    @Test
    fun sessions_are_data_rows_with_required_fields() {
        val s = Session(
            id = "s1",
            appKey = "com.x",
            category = "vocab",
            localDate = "2026-12-05",
            startedAt = t0,
            endedAt = "2026-12-05T09:00:00+08:00",
            source = "auto",
            status = "counted",
            createdAt = t0,
            updatedAt = t0,
        )
        assertEquals("vocab", s.category)
    }
}