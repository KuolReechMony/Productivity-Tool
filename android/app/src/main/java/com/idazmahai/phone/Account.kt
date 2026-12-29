package com.idazmahai.phone

import android.annotation.SuppressLint
import android.content.Context
import android.os.Build
import androidx.core.content.edit
import java.io.File
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/**
 * The login and the last state the server sent, both kept in the app's private storage, so that
 * the app and the widgets work without a connection.
 */
class Account private constructor(private val context: Context) {
    private val kept = context.getSharedPreferences("account", Context.MODE_PRIVATE)
    private val file = File(context.filesDir, "state.json")
    private val one = Mutex()

    private val _phone = MutableStateFlow(read())
    private val _server = MutableStateFlow(saved())
    private val _trouble = MutableStateFlow<String?>(null)

    /** What to show; `null` before the server sent anything. */
    val phone: StateFlow<Phone?> = _phone.asStateFlow()

    /** The server; `null` while logged out. */
    val server: StateFlow<Server?> = _server.asStateFlow()

    /** Why the last refresh failed, if it did. */
    val trouble: StateFlow<String?> = _trouble.asStateFlow()

    /** The address used last, for logging in again. */
    val address: String get() = kept.getString(ADDRESS, "").orEmpty()

    /** When the server last answered, in milliseconds since 1970. */
    val updated: Long get() = kept.getLong(UPDATED, 0)

    var push: PushSettings?
        get() = kept.getString(PUSH, null)?.let { runCatching { json.decodeFromString<PushSettings>(it) }.getOrNull() }
        private set(v) = kept.edit { putString(PUSH, v?.let { json.encodeToString(PushSettings.serializer(), it) }) }

    private fun read(): Phone? = runCatching { json.decodeFromString<Phone>(file.readText()) }.getOrNull()

    private fun saved(): Server? {
        val token = kept.getString(TOKEN, null) ?: return null
        return Server(address, token)
    }

    suspend fun login(address: String, password: String) {
        val name = "${Build.MANUFACTURER} ${Build.MODEL}"
        val token = withContext(Dispatchers.IO) { Server.login(address, password, name) }
        kept.edit {
            putString(ADDRESS, address)
            putString(TOKEN, token)
            remove(MARK)
            remove(ALERTED)
        }
        _server.value = Server(address, token)
        refresh()
        setUpPush()
    }

    /** Logs out here, and on the server if it can be reached. */
    suspend fun logout() {
        val s = _server.value ?: return
        forget()
        withContext(Dispatchers.IO) { runCatching { s.logout() } }
        file.delete()
        _phone.value = null
        Widgets.update(context)
    }

    private fun forget() {
        kept.edit {
            remove(TOKEN)
            remove(MARK)
            remove(PUSH)
        }
        _server.value = null
    }

    /** Fetches the state if it changed. Returns whether the server could be asked. */
    suspend fun refresh(): Boolean = one.withLock {
        val s = _server.value ?: return false
        val problem = withContext(Dispatchers.IO) {
            attempt {
                val fresh = s.state(kept.getString(MARK, null).takeIf { _phone.value != null })
                if (fresh != null) {
                    val phone = json.decodeFromString<Phone>(fresh.body)
                    val part = File(context.filesDir, "state.part")
                    part.writeText(fresh.body)
                    part.renameTo(file)
                    kept.edit { putString(MARK, fresh.mark) }
                    _phone.value = phone
                }
                kept.edit { putLong(UPDATED, System.currentTimeMillis()) }
            }
        }
        _trouble.value = problem
        Widgets.update(context)
        problem == null
    }

    /** Shows the alerts that weren't shown yet. */
    suspend fun alerts(): Boolean = withContext(Dispatchers.IO) {
        val s = _server.value ?: return@withContext false
        attempt {
            one.withLock {
                val last = if (kept.contains(ALERTED)) kept.getLong(ALERTED, 0) else null
                val news = s.alerts(last)
                if (last != null) news.alerts.forEach { Notifier.show(context, it) }
                // Fewer than before: another server, or a new one.
                if (news.last != last) kept.edit { putLong(ALERTED, news.last) }
            }
        } == null
    }

    /** Changes the film list, on the server first. Returns what went wrong. */
    suspend fun change(c: FilmChange): String? {
        val s = _server.value ?: return "Log in first"
        val problem = withContext(Dispatchers.IO) { attempt { s.change(c) } }
        if (problem == null) refresh()
        return problem
    }

    /** Asks the server how Firebase is set up, and tells it where this phone is. */
    suspend fun setUpPush() {
        val s = _server.value ?: return
        withContext(Dispatchers.IO) {
            attempt {
                push = s.pushSettings()
                Firebase.start(context, push)
            }
        }
    }

    fun setPush(device: String): Boolean = _server.value?.let { attempt { it.setPush(device) } == null } ?: false

    /** Runs [f] and says what went wrong. A login that isn't good any more is forgotten. */
    private inline fun attempt(f: () -> Unit): String? = try {
        f()
        null
    } catch (e: ServerException) {
        if (e.status == 401) forget()
        e.message
    } catch (_: IOException) {
        "No connection to the server"
    } catch (_: IllegalArgumentException) {
        "The server is of another version: update both"
    }

    companion object {
        private const val ADDRESS = "address"
        private const val TOKEN = "token"
        private const val MARK = "mark"
        private const val ALERTED = "alerted"
        private const val UPDATED = "updated"
        private const val PUSH = "push"

        // It keeps the application's context, which lives as long as this.
        @SuppressLint("StaticFieldLeak")
        @Volatile
        private var account: Account? = null

        fun of(context: Context): Account = account ?: synchronized(this) {
            account ?: Account(context.applicationContext).also { account = it }
        }
    }
}
