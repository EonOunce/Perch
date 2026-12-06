package com.perch.app.sync

import android.content.Context
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.NetworkType
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import com.perch.app.data.Repo
import java.util.concurrent.TimeUnit

/**
 * 应用不在前台时的兜底同步。WorkManager 的最小周期就是 15 分钟；
 * 前台打开时由界面每 8 秒轮询一次，不依赖这个任务。
 */
class SyncWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        Repo.init(applicationContext)
        if (!Repo.autoSync()) return Result.success()
        return runCatching {
            SyncEngine.sync(applicationContext, force = false)
            Result.success()
        }.getOrElse { Result.success() }
    }

    companion object {
        private const val NAME = "perch-background-sync"

        fun schedule(context: Context) {
            val request = PeriodicWorkRequestBuilder<SyncWorker>(15, TimeUnit.MINUTES)
                .setConstraints(
                    Constraints.Builder()
                        .setRequiredNetworkType(NetworkType.CONNECTED)
                        .build(),
                )
                .build()
            WorkManager.getInstance(context).enqueueUniquePeriodicWork(
                NAME,
                ExistingPeriodicWorkPolicy.KEEP,
                request,
            )
        }

        fun cancel(context: Context) {
            WorkManager.getInstance(context).cancelUniqueWork(NAME)
        }
    }
}
