package app.tauri.device

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager

/**
 * Keeps the app's process, and so this phone's node, running while the app is
 * in the background: Android freezes or ends apps it thinks are idle, and then
 * questions from paired devices would not be answered. Shows a quiet
 * "inferN is on" notification for as long as it runs.
 */
class KeepAliveService : Service() {
    private var wifiLock: WifiManager.WifiLock? = null
    private var wakeLock: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        Notifications.ensureChannels(this)
        val notification = Notifications.builder(this, Notifications.RUNNING)
            .setContentTitle("inferN is on")
            .setContentText("Staying connected to your paired devices.")
            .setOngoing(true)
            .setContentIntent(Notifications.openApp(this))
            .build()
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(Notifications.RUNNING_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(Notifications.RUNNING_ID, notification)
        }
        holdLocks()
        return START_NOT_STICKY // a restarted process would show "inferN is on" with no node running
    }

    /** Wi-Fi stays up and the CPU keeps answering paired devices with the screen off. */
    private fun holdLocks() {
        if (wifiLock == null) {
            val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            @Suppress("DEPRECATION")
            val mode = if (Build.VERSION.SDK_INT >= 29) WifiManager.WIFI_MODE_FULL_LOW_LATENCY else WifiManager.WIFI_MODE_FULL_HIGH_PERF
            wifiLock = wifi.createWifiLock(mode, "infern:connected").apply { setReferenceCounted(false); acquire() }
        }
        if (wakeLock == null) {
            val power = getSystemService(Context.POWER_SERVICE) as PowerManager
            wakeLock = power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "infern:node").apply { setReferenceCounted(false); acquire() }
        }
    }

    override fun onDestroy() {
        wifiLock?.let { if (it.isHeld) it.release() }
        wakeLock?.let { if (it.isHeld) it.release() }
        wifiLock = null
        wakeLock = null
        super.onDestroy()
    }
}

object Notifications {
    const val RUNNING = "running"
    const val RUNNING_ID = 1

    fun ensureChannels(context: Context) {
        if (Build.VERSION.SDK_INT < 26) return
        val manager = context.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(RUNNING, "Running in the background", NotificationManager.IMPORTANCE_MIN).apply {
                description = "Shown while inferN keeps this phone connected."
                setShowBadge(false)
            }
        )
    }

    fun builder(context: Context, channel: String): Notification.Builder {
        val builder = if (Build.VERSION.SDK_INT >= 26) Notification.Builder(context, channel) else @Suppress("DEPRECATION") Notification.Builder(context)
        return builder.setSmallIcon(context.applicationInfo.icon)
    }

    fun openApp(context: Context): PendingIntent {
        val intent = context.packageManager.getLaunchIntentForPackage(context.packageName)
            ?.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            ?: Intent()
        return PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }
}
