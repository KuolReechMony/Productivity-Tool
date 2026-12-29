package com.idazmahai.phone

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat

/** Shows alerts as notifications: to read, with nothing to do in them. */
object Notifier {
    private const val DUE = "due"
    private const val SPORT = "sport"

    fun channels(context: Context) {
        val all = listOf(DUE to "Due and starting", SPORT to "Soccer and F1")
        context.getSystemService(NotificationManager::class.java).createNotificationChannels(
            all.map { (id, name) -> NotificationChannel(id, name, NotificationManager.IMPORTANCE_HIGH) },
        )
    }

    fun allowed(context: Context): Boolean = Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
        ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
        PackageManager.PERMISSION_GRANTED

    fun show(context: Context, a: Alert) {
        if (!allowed(context)) return
        val sport = a.kind == "Soccer" || a.kind == "F1"
        val open = Intent(context, MainActivity::class.java).putExtra(MainActivity.TAB, if (sport) 1 else 0)
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        val n = NotificationCompat.Builder(context, if (sport) SPORT else DUE)
            .setSmallIcon(if (sport) R.drawable.ic_trophy else R.drawable.ic_bell)
            .setContentTitle(a.title)
            .setContentText(a.body.lineSequence().first())
            .setStyle(NotificationCompat.BigTextStyle().bigText(a.body))
            .setSubText(a.kind)
            .setWhen(a.at * 1000)
            .setShowWhen(true)
            .setAutoCancel(true)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setCategory(if (sport) NotificationCompat.CATEGORY_EVENT else NotificationCompat.CATEGORY_REMINDER)
            .setContentIntent(PendingIntent.getActivity(context, if (sport) 1 else 0, open, flags))
            .build()
        try {
            NotificationManagerCompat.from(context).notify(a.id.toInt(), n)
        } catch (_: SecurityException) {
            // The permission was taken away just now.
        }
    }
}
