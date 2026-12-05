package com.perch.app.data

import kotlinx.serialization.KSerializer
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption

/** `data.json` / `study.json` 的原子写与写前备份，和 Windows 侧同一套规矩。 */
class JsonStore(private val root: File) {
    private val backupDir = File(root, "backups").apply { mkdirs() }

    fun <T> read(name: String, serializer: KSerializer<T>): T? {
        val file = File(root, name)
        if (!file.exists()) return null
        return runCatching { PerchJson.decodeFromString(serializer, file.readText(Charsets.UTF_8)) }.getOrNull()
    }

    fun <T> write(name: String, serializer: KSerializer<T>, value: T, backup: Boolean = true) {
        val file = File(root, name)
        if (backup && file.exists()) {
            runCatching {
                val stamp = System.currentTimeMillis()
                file.copyTo(File(backupDir, "$name.$stamp"), overwrite = true)
                backupDir.listFiles { f -> f.name.startsWith("$name.") }
                    ?.sortedByDescending { it.name }
                    ?.drop(14)
                    ?.forEach { it.delete() }
            }
        }
        val temp = File(root, "$name.tmp")
        temp.writeText(PerchJson.encodeToString(serializer, value), Charsets.UTF_8)
        runCatching {
            Files.move(
                temp.toPath(),
                file.toPath(),
                StandardCopyOption.REPLACE_EXISTING,
                StandardCopyOption.ATOMIC_MOVE,
            )
        }.onFailure {
            Files.move(temp.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING)
        }
    }

    fun readText(name: String): String? = runCatching { File(root, name).takeIf { it.exists() }?.readText() }.getOrNull()
}