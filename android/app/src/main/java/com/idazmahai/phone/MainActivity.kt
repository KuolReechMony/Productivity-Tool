package com.idazmahai.phone

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.mutableIntStateOf
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.idazmahai.phone.ui.App
import com.idazmahai.phone.ui.Look
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {
    private val tab = mutableIntStateOf(0)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        tab.intValue = savedInstanceState?.getInt(TAB) ?: intent.getIntExtra(TAB, 0)
        val account = Account.of(this)
        setContent { Look { App(account, tab.intValue) { tab.intValue = it } } }
        // While the app is in view the server says at once what changed.
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                account.server.collectLatest { if (it != null) follow(account, it) }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (intent.hasExtra(TAB)) tab.intValue = intent.getIntExtra(TAB, 0)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putInt(TAB, tab.intValue)
    }

    private suspend fun follow(account: Account, server: Server) {
        account.setUpPush()
        while (true) {
            account.refresh()
            connected(account, server)
            delay(RETRY)
        }
    }

    /** Listens until the connection ends; leaving the app ends it. */
    private suspend fun connected(account: Account, server: Server) = kotlinx.coroutines.coroutineScope {
        var call: okhttp3.Call? = null
        val listening = launch(Dispatchers.IO) {
            try {
                server.events({ what, _ -> news(this@coroutineScope, account, what) }) { call = it }
            } catch (_: IOException) {
                // Tried again in a moment; refreshing says what is wrong.
            }
        }
        val closing = launch {
            try {
                awaitCancellation()
            } finally {
                call?.cancel()
            }
        }
        listening.join()
        closing.cancel()
    }

    private fun news(scope: CoroutineScope, account: Account, what: String) {
        scope.launch { if (what == "alert") account.alerts() else account.refresh() }
    }

    companion object {
        /** The tab to show, in an intent. */
        const val TAB = "tab"
        private const val RETRY = 10_000L
    }
}
