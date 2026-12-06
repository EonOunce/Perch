package com.perch.app

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import com.perch.app.data.Repo
import com.perch.app.service.TrackerService
import com.perch.app.sync.SyncWorker
import com.perch.app.ui.PerchApp
import com.perch.app.ui.PerchTheme

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Repo.init(applicationContext)
        enableEdgeToEdge()
        if (Build.VERSION.SDK_INT >= 33 &&
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 7)
        }
        if (Repo.autoTrack() && TrackerService.hasUsageAccess(this)) {
            TrackerService.start(this)
        }
        if (Repo.autoSync()) SyncWorker.schedule(this)
        setContent {
            PerchTheme { PerchApp() }
        }
    }

    override fun onResume() {
        super.onResume()
        if (Repo.autoTrack() && TrackerService.hasUsageAccess(this)) {
            TrackerService.pause(this)
        }
    }
}