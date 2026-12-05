package com.perch.app

import com.perch.app.data.Cat
import com.perch.app.data.Clock
import com.perch.app.data.Goal
import com.perch.app.data.PerchJson
import com.perch.app.data.Rule
import com.perch.app.data.Session
import com.perch.app.data.StudyData
import com.perch.app.data.StudyRules
import com.perch.app.data.dayTotals
import com.perch.app.data.mergeStudy
import com.perch.app.data.splitAtBoundary
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.BeforeClass
import org.junit.Test
import java.time.Instant
import java.time.ZoneId
import java.util.TimeZone

/** 与 `tests/vectors/study/study.json` 同一组跨语言契约。 */
class SharedVectorsTest {
    companion object {
        private val vectors: JsonObject by lazy {
            val text = javaClass.classLoader!!.getResource("study-vectors.json")!!.readText(Charsets.UTF_8)
            PerchJson.parseToJsonElement(text).jsonObject
        }

        @BeforeClass
        @JvmStatic
        fun fixZone() {
            TimeZone.setDefault(TimeZone.getTimeZone("Asia/Shanghai"))
        }
    }

    @Test
    fun normalize_app_key_matches_vectors() {
        vectors["normalizeApp"]!!.jsonArray.forEach { row ->
            val item = row.jsonObject
            assertEquals(
                item["input"]!!.jsonPrimitive.content,
                item["expect"]!!.jsonPrimitive.content,
                StudyRules.normalizeAppKey(item["input"]!!.jsonPrimitive.content),
            )
        }
    }

    @Test
    fun rule_ids_and_splits_match_vectors() {
        vectors["ruleId"]!!.jsonArray.forEach { row ->
            val item = row.jsonObject
            val kind = item["kind"]!!.jsonPrimitive.content
            val pattern = item["pattern"]!!.jsonPrimitive.content
            assertEquals(item["expect"]!!.jsonPrimitive.content, StudyRules.ruleId(kind, pattern))
        }
        vectors["split"]!!.jsonArray.forEach { row ->
            val item = row.jsonObject
            val start = Clock.parseMs(item["start"]!!.jsonPrimitive.content)
            val end = Clock.parseMs(item["end"]!!.jsonPrimitive.content)
            val expected = item["expect"]!!.jsonArray.map { seg ->
                val s = seg.jsonObject
                Triple(
                    s["localDate"]!!.jsonPrimitive.content,
                    Clock.parseMs(s["start"]!!.jsonPrimitive.content),
                    Clock.parseMs(s["end"]!!.jsonPrimitive.content),
                )
            }
            val actual = splitAtBoundary(start, end).map { Triple(it.localDate, it.startMs, it.endMs) }
            assertEquals(expected, actual)
        }
    }

    @Test
    fun summary_matches_vectors() {
        vectors["summary"]!!.jsonArray.forEach { row ->
            val item = row.jsonObject
            val sessions = item["sessions"]!!.jsonArray.map {
                PerchJson.decodeFromJsonElement(Session.serializer(), it)
            }
            val expected = item["expect"]!!.jsonObject
            val totals = dayTotals(sessions, item["date"]!!.jsonPrimitive.content)
            assertEquals(expected["totalMinutes"]!!.jsonPrimitive.long, totals.totalMinutes)
            val expectCategories = expected["categories"]!!.jsonArray.map { c ->
                c.jsonObject["category"]!!.jsonPrimitive.content to c.jsonObject["minutes"]!!.jsonPrimitive.long
            }
            assertEquals(expectCategories, totals.categories.map { it.category to it.minutes })
        }
    }

    @Test
    fun merge_matches_vectors_and_is_symmetric() {
        vectors["merge"]!!.jsonArray.forEach { row ->
            val item = row.jsonObject
            val local = data(item["local"]!!.jsonObject, "pc")
            val remote = data(item["remote"]!!.jsonObject, "phone")
            val merged = mergeStudy(local, remote)
            val expected = item["expect"]!!.jsonObject
            assertEquals(
                expected["sessionIds"]!!.jsonArray.map { it.jsonPrimitive.content }.toSet(),
                merged.sessions.map { it.id }.toSet(),
            )
            val winner = merged.sessions.first { it.id == "same" }
            assertEquals(expected["sameWinner"]!!.jsonPrimitive.content, winner.deviceId)
            assertEquals(expected["goalMinutes"]!!.jsonPrimitive.long.toInt(), merged.goal.minutes)
            assertEquals(
                expected["ruleIds"]!!.jsonArray.map { it.jsonPrimitive.content }.toSet(),
                merged.rules.map { it.id }.toSet(),
            )
            val mirrored = mergeStudy(remote, local).copy(deviceId = "")
            assertEquals(merged.copy(deviceId = ""), mirrored)
        }
    }

    private fun data(obj: JsonObject, device: String): StudyData {
        val sessions = obj["sessions"]!!.jsonArray.map {
            PerchJson.decodeFromJsonElement(Session.serializer(), it)
        }
        val rules = obj["rules"]!!.jsonArray.map {
            PerchJson.decodeFromJsonElement(Rule.serializer(), it)
        }
        return StudyData(
            deviceId = device,
            goal = Goal(
                obj["goalMinutes"]!!.jsonPrimitive.long.toInt(),
                Clock.parseMs(obj["goalUpdatedAt"]!!.jsonPrimitive.content).let {
                    Instant.ofEpochMilli(it).atZone(ZoneId.systemDefault()).toOffsetDateTime().toString()
                },
                device,
            ),
            rules = rules,
            sessions = sessions,
        )
    }

    @Test
    fun all_categories_are_classified_by_goal_flag() {
        assertEquals(true, Cat.counts("vocab"))
        assertEquals(false, Cat.counts("coding"))
        assertEquals(true, Cat.counts("otherEnglish"))
        assertTrue(Cat.all.isNotEmpty())
        assertNull(StudyRules.classify("com.example", emptyList()))
    }
}