package com.perch.app.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.DateRange
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import com.perch.app.data.Cat
import com.perch.app.data.CheckinEvent
import com.perch.app.data.Clock
import com.perch.app.data.DayTotals
import com.perch.app.data.Flag
import com.perch.app.data.Habit
import com.perch.app.data.PerchData
import com.perch.app.data.Records
import com.perch.app.data.Repo
import com.perch.app.data.Session
import com.perch.app.data.StudyData
import com.perch.app.data.SyncUi
import com.perch.app.data.TrackerState
import com.perch.app.data.dayTotals
import com.perch.app.data.roundMinutes
import com.perch.app.data.sessionMinutes
import com.perch.app.data.unknownApps
import com.perch.app.service.TrackerService
import com.perch.app.sync.SyncEngine
import com.perch.app.sync.SyncWorker
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import java.time.Instant
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.util.Locale

private val Paper = Color(0xFFF4F0E7)
private val CardTone = Color(0xFFFBF8F1)
private val Ink = Color(0xFF2E2A24)
private val Muted = Color(0xFF7C7568)
private val Accent = Color(0xFF6F8465)
private val AccentSoft = Color(0xFFE7EBE1)
private val Line = Color(0xFFE3DCCD)

@Composable
fun PerchTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = androidx.compose.material3.lightColorScheme(
            primary = Accent,
            onPrimary = Color.White,
            background = Paper,
            onBackground = Ink,
            surface = CardTone,
            onSurface = Ink,
            surfaceVariant = AccentSoft,
            onSurfaceVariant = Muted,
            outline = Line,
        ),
        content = content,
    )
}

@Composable
fun PerchApp() {
    val perch by Repo.perch.collectAsState()
    val study by Repo.study.collectAsState()
    val tracker by Repo.tracker.collectAsState()
    val sync by Repo.sync.collectAsState()
    val context = LocalContext.current
    var tab by rememberSaveable { mutableIntStateOf(0) }
    var resumeTick by remember { mutableIntStateOf(0) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val scope = rememberCoroutineScope()
    DisposableEffect(lifecycle) {
        var pollJob: Job? = null
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_RESUME -> resumeTick++
                Lifecycle.Event.ON_START -> {
                    pollJob?.cancel()
                    pollJob = scope.launch {
                        var failures = 0
                        while (isActive) {
                            if (Repo.autoSync() && Repo.syncAccount().isNotBlank() && Repo.hasSyncPassword()) {
                                SyncEngine.sync(context, force = false)
                                failures = if (Repo.sync.value.error == null) {
                                    0
                                } else {
                                    (failures + 1).coerceAtMost(3)
                                }
                            }
                            // 失败按 1 → 5 → 15 分钟退避，跟 Windows 同一套；成功恢复 8 秒。
                            delay(
                                when (failures) {
                                    0 -> 8_000L
                                    1 -> 60_000L
                                    2 -> 300_000L
                                    else -> 900_000L
                                },
                            )
                        }
                    }
                }
                Lifecycle.Event.ON_STOP -> {
                    pollJob?.cancel()
                    pollJob = null
                }
                else -> {}
            }
        }
        lifecycle.addObserver(observer)
        onDispose {
            pollJob?.cancel()
            lifecycle.removeObserver(observer)
        }
    }
    val hasUsage = remember(resumeTick) { TrackerService.hasUsageAccess(context) }
    Scaffold(
        containerColor = Paper,
        bottomBar = {
            NavigationBar(containerColor = CardTone, contentColor = Ink) {
                val itemColors = NavigationBarItemDefaults.colors(
                    selectedIconColor = Accent,
                    selectedTextColor = Accent,
                    indicatorColor = AccentSoft,
                    unselectedIconColor = Muted,
                    unselectedTextColor = Muted,
                )
                NavigationBarItem(
                    selected = tab == 0,
                    onClick = { tab = 0 },
                    icon = { Icon(Icons.Filled.Home, contentDescription = null) },
                    label = { Text("今天") },
                    colors = itemColors,
                )
                NavigationBarItem(
                    selected = tab == 1,
                    onClick = { tab = 1 },
                    icon = { Icon(Icons.Filled.DateRange, contentDescription = null) },
                    label = { Text("学习") },
                    colors = itemColors,
                )
                NavigationBarItem(
                    selected = tab == 2,
                    onClick = { tab = 2 },
                    icon = { Icon(Icons.Filled.Settings, contentDescription = null) },
                    label = { Text("设置") },
                    colors = itemColors,
                )
            }
        },
    ) { padding ->
        Box(
            Modifier.fillMaxSize().padding(padding),
            contentAlignment = Alignment.TopCenter,
        ) {
            Box(Modifier.fillMaxSize().widthIn(max = 760.dp)) {
                when (tab) {
                    0 -> TodayScreen(perch)
                    1 -> StudyScreen(study, tracker, hasUsage)
                    else -> SettingsScreen(study, sync, hasUsage)
                }
            }
        }
    }
}

@Composable
private fun TodayScreen(perch: PerchData) {
    val today = Clock.localDateNow()
    val yesterday = LocalDate.parse(today).minusDays(1).toString()
    val habits = Records.activeHabits(perch)
    val sameDay = habits.filter { it.confirmationTiming != "nextDay" }
    val nextDay = habits.filter { it.confirmationTiming == "nextDay" }
    val mood = Records.todayMood(perch, today)
    val notes = Records.notesOn(perch, today)
    var note by remember { mutableStateOf("") }

    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(20.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        ScreenHead("今天", dateLabel(today))
        NoteCard(note, { note = it }, {
            Repo.note(note)
            note = ""
        }, notes)

        MoodCard(mood?.score ?: 50, hasMood = mood != null) { Repo.setMood(it) }

        if (habits.isEmpty()) {
            SectionCard("习惯") {
                Text(
                    "还没有习惯。到 Windows 工作台里添加，同步后这里就会出现。",
                    color = Muted,
                    fontSize = 14.sp,
                )
            }
        } else {
            if (sameDay.isNotEmpty()) {
                SectionCard("今天") {
                    sameDay.forEach { habit ->
                        HabitRow(habit, today, Records.statusOn(perch, habit.id, today), "")
                    }
                }
            }
            if (nextDay.isNotEmpty()) {
                SectionCard("确认昨晚") {
                    Text(
                        "昨晚发生了什么，补一句就好；不确认也没关系。",
                        color = Muted,
                        fontSize = 13.sp,
                    )
                    nextDay.forEach { habit ->
                        HabitRow(
                            habit,
                            yesterday,
                            Records.statusOn(perch, habit.id, yesterday),
                            "morningReview",
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ScreenHead(title: String, subtitle: String) {
    Column {
        Text(title, fontSize = 30.sp, fontWeight = FontWeight.SemiBold, color = Ink)
        Text(subtitle, fontSize = 14.sp, color = Muted)
    }
}

@Composable
private fun SectionCard(title: String, content: @Composable () -> Unit) {
    Card(
        colors = CardDefaults.cardColors(containerColor = CardTone),
        shape = RoundedCornerShape(18.dp),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(18.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(title, fontSize = 17.sp, fontWeight = FontWeight.Medium, color = Ink)
            content()
        }
    }
}

@Composable
private fun NoteCard(text: String, onChange: (String) -> Unit, onSave: () -> Unit, notes: List<com.perch.app.data.Note>) {
    SectionCard("碎碎念") {
        OutlinedTextField(
            value = text,
            onValueChange = onChange,
            modifier = Modifier.fillMaxWidth(),
            placeholder = { Text("随手记一句", color = Muted) },
            minLines = 2,
            shape = RoundedCornerShape(12.dp),
        )
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            Button(onClick = onSave, enabled = text.isNotBlank()) { Text("记下") }
        }
        notes.forEach { note ->
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                Text(note.text, color = Ink, fontSize = 14.sp, modifier = Modifier.weight(1f))
                Text(timeLabel(note.createdAt), color = Muted, fontSize = 12.sp)
            }
        }
        if (notes.isEmpty()) Text("今天还没有碎碎念。", color = Muted, fontSize = 13.sp)
    }
}

@Composable
private fun MoodCard(score: Int, hasMood: Boolean, onSave: (Int) -> Unit) {
    var value by remember(score, hasMood) { mutableStateOf(score.toFloat()) }
    SectionCard("心情") {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(moodWord(value.toInt()), color = Ink, fontSize = 15.sp, modifier = Modifier.weight(1f))
            Text("${value.toInt()}", color = Muted, fontSize = 14.sp)
        }
        Slider(
            value = value,
            onValueChange = { value = it },
            onValueChangeFinished = { onSave(value.toInt()) },
            valueRange = 0f..100f,
            colors = androidx.compose.material3.SliderDefaults.colors(
                thumbColor = Accent,
                activeTrackColor = Accent,
                inactiveTrackColor = AccentSoft,
            ),
        )
        Text(
            if (hasMood) "已记下，拖动即可改。" else "滑一下就好，不记也没关系。",
            color = Muted,
            fontSize = 12.sp,
        )
    }
}

@Composable
private fun HabitRow(habit: Habit, date: String, status: String, source: String) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(
                Modifier.size(9.dp).clip(RoundedCornerShape(50)).background(
                    if (status == "done") Accent else Line,
                ),
            )
            Spacer(Modifier.width(8.dp))
            Text(habit.name, color = Ink, fontSize = 16.sp, modifier = Modifier.weight(1f))
            Text(
                when (status) {
                    "done" -> "做到"
                    "notDone" -> "没做"
                    else -> "未确认"
                },
                color = if (status == "none") Muted else Accent,
                fontSize = 13.sp,
            )
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(
                onClick = { Repo.toggleCheckin(habit.id, date, "done", source) },
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.outlinedButtonColors(
                    contentColor = if (status == "done") Accent else Ink,
                ),
            ) { Text("做到") }
            OutlinedButton(
                onClick = { Repo.toggleCheckin(habit.id, date, "notDone", source) },
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.outlinedButtonColors(
                    contentColor = if (status == "notDone") Accent else Ink,
                ),
            ) { Text("没做") }
            if (status != "none") {
                TextButton(onClick = { Repo.toggleCheckin(habit.id, date, status, source) }) {
                    Text("撤销", color = Muted)
                }
            }
        }
    }
}

@Composable
private fun StudyScreen(study: StudyData, tracker: TrackerState, hasUsage: Boolean) {
    val today = Clock.localDateNow()
    val totals = dayTotals(study.sessions, today)
    val goal = study.goal.minutes
    val context = LocalContext.current
    val unknown = unknownApps(study.sessions.filter { it.deviceId == Repo.deviceId }, today)
    val sessions = study.sessions.filter { it.localDate == today }.sortedByDescending { Clock.parseMs(it.startedAt) }
    val paperActive = tracker.paperStartMs > 0
    val runningMinutes = when {
        paperActive -> roundMinutes(System.currentTimeMillis() - tracker.paperStartMs)
        tracker.currentPackage.isNotBlank() && tracker.currentStartMs > 0 ->
            roundMinutes(System.currentTimeMillis() - tracker.currentStartMs)
        else -> 0
    }

    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(20.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        ScreenHead("学习", dateLabel(today))

        Card(
            colors = CardDefaults.cardColors(containerColor = CardTone),
            shape = RoundedCornerShape(18.dp),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(20.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Ring(totals.totalMinutes, goal)
                Spacer(Modifier.height(8.dp))
                Text(
                    if (goal > 0) "目标 ${minutesText(goal.toLong())}" else "只看总量，不设目标",
                    color = Muted,
                    fontSize = 13.sp,
                )
            }
        }

        if (!hasUsage) {
            SectionCard("自动记录") {
                Text(
                    "需要一个系统权限：只读当前前台应用的名字和时长，不读屏幕内容。",
                    color = Muted,
                    fontSize = 13.sp,
                )
                Button(
                    onClick = {
                        runCatching { context.startActivity(Intent(Settings.ACTION_USAGE_ACCESS_SETTINGS)) }
                    },
                    shape = RoundedCornerShape(10.dp),
                ) { Text("去开启使用情况访问") }
            }
        }

        if (paperActive || (tracker.currentPackage.isNotBlank() && tracker.currentStartMs > 0)) {
            SectionCard("正在") {
                Text(
                    if (paperActive) "纸质学习 · ${minutesText(runningMinutes)}"
                    else "${Repo.labelFor(tracker.currentPackage)} · ${minutesText(runningMinutes)}",
                    color = Ink,
                    fontSize = 16.sp,
                )
                if (paperActive) {
                    OutlinedButton(
                        onClick = { Repo.togglePaper() },
                        shape = RoundedCornerShape(10.dp),
                    ) { Text("结束纸质") }
                }
            }
        }

        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Button(
                onClick = { Repo.togglePaper() },
                shape = RoundedCornerShape(12.dp),
                modifier = Modifier.weight(1f),
            ) {
                Text(if (paperActive) "结束纸质学习" else "纸质学习")
            }
        }

        if (totals.categories.isNotEmpty()) {
            SectionCard("分类") {
                totals.categories.forEach { line ->
                    CategoryBar(line.category, line.minutes, totals.totalMinutes)
                }
            }
        }

        if (unknown.isNotEmpty()) {
            SectionCard("待归类") {
                Text(
                    "这些应用今天在前台待过，还没说是哪一类。选一次，之后自动记住。",
                    color = Muted,
                    fontSize = 13.sp,
                )
                unknown.forEach { app ->
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Row(horizontalArrangement = Arrangement.SpaceBetween, modifier = Modifier.fillMaxWidth()) {
                            Text(Repo.labelFor(app.appKey), color = Ink, fontSize = 15.sp)
                            Text(minutesText(app.minutes), color = Muted, fontSize = 13.sp)
                        }
                        CategoryChips(selected = null) { category ->
                            Repo.assignCategory(app.appKey, category)
                        }
                    }
                }
            }
        }

        SectionCard("今天的记录") {
            if (sessions.isEmpty()) {
                Text("还没有记录。手机放着做自己的事，这里会自己长出来。", color = Muted, fontSize = 13.sp)
            } else {
                sessions.take(30).forEach { session ->
                    SessionRow(session)
                }
            }
        }
    }
}

@Composable
private fun Ring(total: Long, goal: Int) {
    val ratio = if (goal <= 0) 0f else (total.toFloat() / goal).coerceIn(0f, 1f)
    Box(Modifier.size(170.dp), contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val stroke = 14.dp.toPx()
            val inset = stroke / 2
            val arcSize = Size(size.width - stroke, size.height - stroke)
            drawArc(
                color = Line,
                startAngle = -90f,
                sweepAngle = 360f,
                useCenter = false,
                topLeft = Offset(inset, inset),
                size = arcSize,
                style = Stroke(stroke, cap = StrokeCap.Round),
            )
            drawArc(
                color = Accent,
                startAngle = -90f,
                sweepAngle = 360f * ratio,
                useCenter = false,
                topLeft = Offset(inset, inset),
                size = arcSize,
                style = Stroke(stroke, cap = StrokeCap.Round),
            )
        }
        Text(minutesText(total), fontSize = 20.sp, fontWeight = FontWeight.Medium, color = Ink)
    }
}

@Composable
private fun CategoryBar(category: String, minutes: Long, total: Long) {
    val max = maxOf(total, 1)
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(horizontalArrangement = Arrangement.SpaceBetween, modifier = Modifier.fillMaxWidth()) {
            Text(Cat.label(category), color = Ink, fontSize = 14.sp)
            Text(minutesText(minutes), color = Muted, fontSize = 12.sp)
        }
        Box(
            Modifier.fillMaxWidth().height(7.dp).clip(RoundedCornerShape(50)).background(Line),
        ) {
            Box(
                Modifier
                    .fillMaxWidth((minutes.toFloat() / max).coerceIn(0f, 1f))
                    .height(7.dp)
                    .clip(RoundedCornerShape(50))
                    .background(if (Cat.counts(category)) Accent else Color(0xFFB5AA95)),
            )
        }
    }
}

@Composable
private fun SessionRow(session: Session) {
    val running = session.endedAt.isBlank()
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Row(horizontalArrangement = Arrangement.SpaceBetween, modifier = Modifier.fillMaxWidth()) {
            Text(
                if (session.appKey == "paper") "纸质学习" else Repo.labelFor(session.appKey),
                color = Ink,
                fontSize = 14.sp,
            )
            Text(minutesText(sessionMinutes(session)), color = Muted, fontSize = 12.sp)
        }
        Text(
            "${timeLabel(session.startedAt)} – ${if (running) "现在" else timeLabel(session.endedAt)} · ${Cat.label(session.category)}",
            color = Muted,
            fontSize = 12.sp,
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun CategoryChips(selected: String?, onPick: (String) -> Unit) {
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        (Cat.goal + Cat.OTHER).forEach { category ->
            val active = category == selected
            OutlinedButton(
                onClick = { onPick(category) },
                shape = RoundedCornerShape(9.dp),
                colors = ButtonDefaults.outlinedButtonColors(
                    containerColor = if (active) AccentSoft else Color.Transparent,
                    contentColor = if (active) Accent else Ink,
                ),
                contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 10.dp, vertical = 4.dp),
            ) { Text(Cat.label(category), fontSize = 12.sp, maxLines = 1) }
        }
    }
}

@Composable
private fun SettingsScreen(study: StudyData, sync: SyncUi, hasUsage: Boolean) {
    val context = LocalContext.current
    var goalText by remember(study.goal.minutes) { mutableStateOf(study.goal.minutes.toString()) }
    var account by remember { mutableStateOf(Repo.syncAccount()) }
    var password by remember { mutableStateOf("") }
    var autoTrack by remember { mutableStateOf(Repo.autoTrack()) }
    var autoSync by remember { mutableStateOf(Repo.autoSync()) }
    var paperCategory by remember { mutableStateOf(Repo.tracker.value.paperCategory) }

    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(20.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        ScreenHead("设置", "本机偏好与坚果云同步")
        SectionCard("学习目标") {
            Row(verticalAlignment = Alignment.CenterVertically) {
                OutlinedTextField(
                    value = goalText,
                    onValueChange = { goalText = it.filter(Char::isDigit).take(4) },
                    label = { Text("每天目标分钟") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.weight(1f),
                    shape = RoundedCornerShape(12.dp),
                )
                Spacer(Modifier.width(10.dp))
                Button(
                    onClick = { Repo.setGoal(goalText.toIntOrNull() ?: 0) },
                    shape = RoundedCornerShape(10.dp),
                ) { Text("保存") }
            }
            Text("0 表示不设目标，只显示总量。改目标不影响已经记下的时长。", color = Muted, fontSize = 12.sp)
        }

        SectionCard("自动记录") {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text("记录前台应用", color = Ink, fontSize = 15.sp)
                    Text(
                        if (hasUsage) "每 30 秒记一次，通知栏常驻一条安静的状态。" else "需要先授予「使用情况访问」权限。",
                        color = Muted,
                        fontSize = 12.sp,
                    )
                }
                Switch(checked = autoTrack, onCheckedChange = {
                    autoTrack = it
                    Repo.setAutoTrack(it)
                    if (it && hasUsage) TrackerService.start(context) else if (!it) TrackerService.stop(context)
                })
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text("打开应用时同步", color = Ink, fontSize = 15.sp)
                    Text("只走 HTTPS；云端存的是明文 JSON。", color = Muted, fontSize = 12.sp)
                }
                Switch(checked = autoSync, onCheckedChange = {
                    autoSync = it
                    Repo.setAutoSync(it)
                    if (it) SyncWorker.schedule(context) else SyncWorker.cancel(context)
                })
            }
            TextButton(onClick = { openBatterySettings(context) }) {
                Text("允许后台常驻", color = Accent, fontSize = 13.sp)
            }
        }

        SectionCard("纸质学习") {
            Text("锁屏下拉的「栖迟·纸质」磁贴和这里的按钮是同一个计时。", color = Muted, fontSize = 12.sp)
            Text("默认类别", color = Ink, fontSize = 14.sp)
            CategoryChips(selected = paperCategory) { category ->
                paperCategory = category
                Repo.setPaperCategory(category)
            }
        }

        SectionCard("坚果云同步") {
            Text("dav.jianguoyun.com/dav/", color = Muted, fontSize = 12.sp)
            OutlinedTextField(
                value = account,
                onValueChange = { account = it },
                label = { Text("账号（邮箱）") },
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(12.dp),
            )
            OutlinedTextField(
                value = password,
                onValueChange = { password = it },
                label = { Text(if (Repo.hasSyncPassword()) "应用专用密码（已保存）" else "应用专用密码") },
                modifier = Modifier.fillMaxWidth(),
                visualTransformation = PasswordVisualTransformation(),
                shape = RoundedCornerShape(12.dp),
            )
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Button(
                    onClick = {
                        Repo.setSyncAccount(account)
                        if (password.isNotBlank()) Repo.setSyncPassword(password)
                        password = ""
                        SyncEngine.syncNow(context)
                    },
                    shape = RoundedCornerShape(10.dp),
                ) { Text("保存并同步") }
                OutlinedButton(
                    onClick = { SyncEngine.syncNow(context) },
                    shape = RoundedCornerShape(10.dp),
                ) { Text("立即同步") }
            }
            Text(
                when {
                    sync.running -> "正在同步…"
                    sync.error != null -> sync.error!!
                    sync.note != null -> sync.note!!
                    sync.lastAt != null -> "上次同步 ${timeLabel(sync.lastAt!!)}"
                    else -> "把账号和密码填上后点一次同步。密码只存在这台手机上。"
                },
                color = Muted,
                fontSize = 12.sp,
            )
            Text("同步内容是明文（记录、心情、打卡与学习时长），不加密。", color = Muted, fontSize = 11.sp)
        }

        SectionCard("关于") {
            Text("栖迟 0.11.0 · 安卓学习端", color = Ink, fontSize = 14.sp)
            Text("设备 ${Repo.deviceId}", color = Muted, fontSize = 12.sp)
            Text("学习计时口径与 Windows 共用：04:00 日界、周一归属、区间并集。", color = Muted, fontSize = 12.sp)
        }
    }
}

private fun dateLabel(date: String): String {
    val parsed = runCatching { LocalDate.parse(date) }.getOrNull() ?: return date
    return parsed.format(DateTimeFormatter.ofPattern("M 月 d 日 · EEEE", Locale.CHINA))
}

private fun timeLabel(iso: String): String {
    val ms = Clock.parseMs(iso)
    if (ms <= 0) return ""
    return Instant.ofEpochMilli(ms).atZone(Clock.zone).format(DateTimeFormatter.ofPattern("HH:mm"))
}

private fun minutesText(minutes: Long): String =
    if (minutes >= 60) "${minutes / 60} 小时 ${minutes % 60} 分" else "$minutes 分钟"

private fun moodWord(score: Int): String = when {
    score <= 20 -> "有点低落"
    score <= 40 -> "有点累"
    score <= 60 -> "平常"
    score <= 80 -> "还不错"
    else -> "很好"
}

private fun openBatterySettings(context: Context) {
    runCatching {
        context.startActivity(
            Intent(
                Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS,
                Uri.parse("package:${context.packageName}"),
            ),
        )
    }.recoverCatching {
        context.startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
    }
}