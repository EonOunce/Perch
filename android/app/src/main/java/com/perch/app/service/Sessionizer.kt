package com.perch.app.service

import com.perch.app.data.MAX_SESSION_MS

/** 把「前台应用切换」变成可落盘的区间；纯逻辑，单元测试直接喂时间戳。 */
class Sessionizer(
    var currentPkg: String = "",
    var currentStartMs: Long = 0,
) {
    data class Closed(val pkg: String, val startMs: Long, val endMs: Long)

    /** 某个包名成为前台。`skipped` 是桌面/系统界面：它结束上一段，但不自己计时。 */
    fun resume(pkg: String, atMs: Long, skipped: Boolean = false): List<Closed> {
        if (!skipped && pkg == currentPkg) return emptyList()
        val out = mutableListOf<Closed>()
        if (currentPkg.isNotEmpty() && currentStartMs > 0 && atMs > currentStartMs) {
            out += Closed(currentPkg, currentStartMs, atMs)
        }
        if (skipped) {
            currentPkg = ""
            currentStartMs = 0
        } else {
            currentPkg = pkg
            currentStartMs = atMs
        }
        return out
    }

    fun end(atMs: Long): Closed? {
        if (currentPkg.isEmpty() || currentStartMs <= 0) return null
        val closed = if (atMs > currentStartMs) Closed(currentPkg, currentStartMs, atMs) else null
        currentPkg = ""
        currentStartMs = 0
        return closed
    }

    /** 单段到 8 小时就截断并继续同一应用，不让一段无限长。 */
    fun rollCap(nowMs: Long): Closed? {
        if (currentPkg.isEmpty() || currentStartMs <= 0) return null
        if (nowMs - currentStartMs < MAX_SESSION_MS) return null
        val cut = currentStartMs + MAX_SESSION_MS
        val closed = Closed(currentPkg, currentStartMs, cut)
        currentStartMs = cut
        return closed
    }
}