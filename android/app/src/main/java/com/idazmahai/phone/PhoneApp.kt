package com.idazmahai.phone

import android.annotation.SuppressLint
import android.app.Application
import android.content.Context
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.NetworkType
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import coil3.ImageLoader
import coil3.SingletonImageLoader
import coil3.network.okhttp.OkHttpNetworkFetcherFactory
import coil3.svg.SvgDecoder
import com.google.firebase.FirebaseApp
import com.google.firebase.FirebaseOptions
import com.google.firebase.messaging.FirebaseMessaging
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.runBlocking

class PhoneApp : Application(), SingletonImageLoader.Factory {
    override fun onCreate() {
        super.onCreate()
        Notifier.channels(this)
        Firebase.start(this, Account.of(this).push)
        // The shortest interval Android allows. With Firebase alerts come at once, and this only
        // catches what it lost.
        val every = PeriodicWorkRequestBuilder<Refresh>(15, TimeUnit.MINUTES)
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
            .build()
        WorkManager.getInstance(this).enqueueUniquePeriodicWork("refresh", ExistingPeriodicWorkPolicy.KEEP, every)
    }

    /** Pictures are on the server, which wants to know who asks; flags are in the app. */
    override fun newImageLoader(context: Context): ImageLoader {
        val http = Server.client.newBuilder().addInterceptor { chain ->
            val token = Account.of(context).server.value?.authorization(chain.request().url.toString())
            val r = chain.request().newBuilder()
            if (token != null) r.header("Authorization", token)
            chain.proceed(r.build())
        }.build()
        return ImageLoader.Builder(context)
            .components {
                add(OkHttpNetworkFetcherFactory(callFactory = { http }))
                add(SvgDecoder.Factory())
            }
            .build()
    }
}

/** Fetches the state and the alerts in the background. */
class Refresh(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        val account = Account.of(applicationContext)
        if (account.server.value == null) return Result.success()
        account.alerts()
        account.refresh()
        return Result.success()
    }
}

/** Firebase, once the server says how it is set up. */
object Firebase {
    fun start(context: Context, s: PushSettings?) {
        if (s == null) return
        val options = FirebaseOptions.Builder()
            .setProjectId(s.project).setGcmSenderId(s.sender).setApplicationId(s.app).setApiKey(s.key).build()
        val now = FirebaseApp.getApps(context).firstOrNull()
        if (now?.options != options) {
            now?.delete()
            FirebaseApp.initializeApp(context, options)
        }
        // Every time, in case the server lost it: PushService.onRegistered tells it.
        FirebaseMessaging.getInstance().register()
    }
}

/** Woken by the server: the message only says that there is an alert, which is fetched from the server. */
// Lint doesn't know onRegistered yet, which replaces onNewToken.
@SuppressLint("MissingFirebaseInstanceTokenRefresh")
class PushService : FirebaseMessagingService() {
    override fun onMessageReceived(message: RemoteMessage) {
        val account = Account.of(this)
        // This runs on a thread of its own, and Android gives it some seconds.
        runBlocking {
            account.alerts()
            account.refresh()
        }
    }

    override fun onRegistered(installationId: String) {
        Account.of(this).setPush(installationId)
    }
}
