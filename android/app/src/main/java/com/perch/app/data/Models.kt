package com.perch.app.data

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** 与 DESIGN §3.2、`crates/perch-core/src/model.rs` 字段一一对应。 */
@Serializable
data class PerchData(
    val schemaVersion: Int = 1,
    val generatedAt: String? = null,
    val deviceId: String = "",
    val habits: List<Habit> = emptyList(),
    val markers: List<Marker> = emptyList(),
    val checkinEvents: List<CheckinEvent> = emptyList(),
    val notes: List<Note> = emptyList(),
    val dailyMoods: List<DailyMood> = emptyList(),
    val tombstones: List<Tombstone> = emptyList(),
)

@Serializable
data class Habit(
    val id: String,
    val name: String,
    val icon: String = "",
    val color: String = "",
    val operationalDefinition: String = "",
    val unit: String = "次",
    val targetCount: Int = 1,
    val confirmationTiming: String = "sameDay",
    val targetMode: String = "weekly",
    val weeklyTarget: Int? = null,
    val ifThen: String = "",
    val reminderTime: String? = null,
    val sortOrder: Int = 0,
    val archivedAt: String? = null,
    val statsVisible: Boolean = true,
    val goalHistory: List<GoalEntry> = emptyList(),
    val createdAt: String,
    val updatedAt: String,
)

@Serializable
data class GoalEntry(
    val effectiveFrom: String,
    val targetMode: String,
    val weeklyTarget: Int? = null,
)

@Serializable
data class Marker(
    val id: String,
    val habitId: String,
    val localDate: String,
    val label: String,
    val createdAt: String,
    val updatedAt: String,
)

@Serializable
data class CheckinEvent(
    val id: String,
    val habitId: String,
    val localDate: String,
    val status: String,
    val confirmedAt: String? = null,
    val source: String = "",
    val supersedesId: String? = null,
    val recordedBy: String = "",
    val note: String = "",
    val createdAt: String,
)

@Serializable
data class Note(
    val id: String,
    val createdAt: String,
    val localDate: String,
    val text: String,
    val tags: List<String> = emptyList(),
    val updatedAt: String,
    val conflictOf: String? = null,
)

@Serializable
data class DailyMood(
    val id: String,
    val localDate: String,
    val score: Int,
    val updatedAt: String,
)

@Serializable
data class Tombstone(
    val entityType: String,
    val entityId: String,
    val deletedAt: String,
    val deletedBy: String,
)

/** 与 DESIGN §15.2、`crates/perch-core/src/study.rs` 字段一一对应。 */
@Serializable
data class StudyData(
    val schemaVersion: Int = 1,
    val generatedAt: String? = null,
    val deviceId: String = "",
    val goal: Goal = Goal(),
    val rules: List<Rule> = emptyList(),
    val sessions: List<Session> = emptyList(),
    val dayReviews: List<DayReview> = emptyList(),
)

@Serializable
data class Goal(
    val minutes: Int = 180,
    val updatedAt: String = "",
    val updatedBy: String = "",
)

@Serializable
data class RuleMatch(
    val kind: String,
    val pattern: String,
)

@Serializable
data class Rule(
    val id: String,
    @SerialName("match") val ruleMatch: RuleMatch,
    val category: String,
    val label: String = "",
    val updatedAt: String = "",
    val updatedBy: String = "",
    val deletedAt: String? = null,
) {
    val live: Boolean get() = deletedAt.isNullOrBlank()
}

@Serializable
data class Session(
    val id: String,
    val deviceId: String = "",
    val appKey: String = "",
    val ruleId: String? = null,
    val category: String,
    val localDate: String,
    val startedAt: String,
    val endedAt: String,
    val source: String,
    val status: String,
    val countedMinutes: Int? = null,
    val flags: List<String> = emptyList(),
    val endReason: String? = null,
    val createdAt: String,
    val updatedAt: String,
)

@Serializable
data class DayReview(
    val localDate: String,
    val resolution: String,
    val note: String = "",
    val updatedAt: String,
    val updatedBy: String = "",
)

object Cat {
    const val VOCAB = "vocab"
    const val READING = "reading"
    const val SENTENCES = "sentences"
    const val CARDS = "cards"
    const val OTHER_ENGLISH = "otherEnglish"
    const val CODING = "coding"
    const val DRAWING = "drawing"
    const val OTHER = "other"
    const val IGNORE = "ignore"

    val goal = listOf(VOCAB, READING, SENTENCES, CARDS, OTHER_ENGLISH)
    val all = goal + listOf(CODING, DRAWING, OTHER)

    fun counts(wire: String): Boolean = wire in goal

    fun label(wire: String): String = when (wire) {
        VOCAB -> "背词"
        READING -> "阅读"
        SENTENCES -> "造句/写作"
        CARDS -> "制卡"
        OTHER_ENGLISH -> "其他英语"
        CODING -> "编程"
        DRAWING -> "画画"
        OTHER -> "其他"
        IGNORE -> "不计入"
        else -> wire
    }
}

object Source {
    const val AUTO = "auto"
    const val MANUAL = "manual"
    const val TILE = "tile"
    const val LONGRESS = "longpress"
}

object Status {
    const val COUNTED = "counted"
    const val EXCLUDED = "excluded"
    const val PENDING = "pending"
}

object Flag {
    const val LONG = "longSession"
    const val CONCURRENT = "concurrent"
    const val UNKNOWN = "unknownApp"
    const val UNCLOSED = "unclosed"
}

object EndReason {
    const val IDLE = "idle"
    const val APP_SWITCH = "appSwitch"
    const val SLEEP = "sleep"
    const val LOCK = "lock"
    const val QUIT = "quit"
    const val CAP = "cap"
    const val MANUAL = "manual"
}

/** 只用于本机采集，不同步；字段名随意，但升级时要能读回旧文件。 */
@Serializable
data class TrackerState(
    val currentPackage: String = "",
    val currentStartMs: Long = 0,
    val cursorMs: Long = 0,
    val paperStartMs: Long = 0,
    val paperCategory: String = Cat.OTHER_ENGLISH,
)

val PerchJson = Json {
    ignoreUnknownKeys = true
    explicitNulls = false
    encodeDefaults = true
    prettyPrint = true
}