package com.perch.app.sync

import okhttp3.Credentials as BasicAuth
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import java.io.IOException
import java.util.concurrent.TimeUnit

class SyncException(message: String) : Exception(message)

data class RemoteDoc(val body: String, val etag: String?)

/** 坚果云 WebDAV 的最小实现：GET / PUT / MKCOL，只读写两份明文 JSON。 */
class WebDav(private val endpoint: String, private val account: String, private val password: String) {
    private val client = OkHttpClient.Builder()
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(25, TimeUnit.SECONDS)
        .writeTimeout(25, TimeUnit.SECONDS)
        .followRedirects(true)
        .build()

    fun fetch(path: String): RemoteDoc? {
        val request = base(path).get().auth().build()
        client.newCall(request).execute().use { response ->
            when {
                response.code == 401 || response.code == 403 -> throw SyncException("账号或应用专用密码不对")
                response.code == 404 || response.code == 409 -> return null
                !response.isSuccessful -> throw SyncException("读取失败（HTTP ${response.code}）")
                else -> {
                    val body = response.body?.string() ?: throw SyncException("云端文件是空的")
                    return RemoteDoc(body, response.header("ETag"))
                }
            }
        }
    }

    /** `etag == null` 表示远端还没有这份文件；否则必须带 If-Match，防止覆盖别人的新写入。 */
    fun store(path: String, body: String, etag: String?) {
        storeOnce(path, body, etag)
    }

    private fun storeOnce(path: String, body: String, etag: String?) {
        val media = "application/json; charset=utf-8".toMediaType()
        val builder = base(path).put(body.toRequestBody(media)).auth()
        if (etag != null) builder.header("If-Match", etag) else builder.header("If-None-Match", "*")
        client.newCall(builder.build()).execute().use { response ->
            when {
                response.code == 401 || response.code == 403 -> throw SyncException("账号或应用专用密码不对")
                response.code == 412 -> throw SyncException("云端刚被别的设备改过，下次同步再合并")
                response.code == 409 || response.code == 404 -> {
                    ensureParents(path)
                    val retry = base(path).put(body.toRequestBody(media)).auth()
                    if (etag != null) retry.header("If-Match", etag) else retry.header("If-None-Match", "*")
                    client.newCall(retry.build()).execute().use { again ->
                        if (!again.isSuccessful) throw SyncException("写入失败（HTTP ${again.code}）")
                    }
                }
                !response.isSuccessful -> throw SyncException("写入失败（HTTP ${response.code}）")
            }
        }
    }

    private fun ensureParents(path: String) {
        val parts = path.split('/').dropLast(1)
        var current = ""
        for (part in parts) {
            current = if (current.isEmpty()) part else "$current/$part"
            val request = base(current).method("MKCOL", "".toRequestBody(null)).auth().build()
            runCatching { client.newCall(request).execute().use { } }
        }
    }

    private fun base(path: String): Request.Builder {
        val root = endpoint.trimEnd('/')
        return Request.Builder().url("$root/$path")
    }

    private fun Request.Builder.auth(): Request.Builder =
        header("Authorization", BasicAuth.basic(account, password))
}