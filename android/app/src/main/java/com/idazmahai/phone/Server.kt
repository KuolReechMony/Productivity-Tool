package com.idazmahai.phone

import java.io.IOException
import java.net.URLEncoder
import java.util.concurrent.TimeUnit
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response

/** What went wrong, in words for the user. */
class ServerException(message: String, val status: Int) : IOException(message)

/** The state, unless it is the one that is known. */
data class Fresh(val mark: String, val body: String)

/** Talks to the server at [address] with the [token] this phone got. All of it waits: not for the main thread. */
class Server(val address: String, private val token: String, private val http: OkHttpClient = client) {
    private fun request(path: String) = Request.Builder().url(address + path).header("Authorization", "Bearer $token")

    /** The header for `url`, if that is on this server: the token goes nowhere else. */
    fun authorization(url: String): String? = "Bearer $token".takeIf { url.startsWith("$address/") }

    private fun ask(request: Request): String = http.newCall(request).execute().use { it.good() }

    /** The state, or `null` if it is still the one with `mark`. */
    fun state(mark: String?): Fresh? {
        val r = request("/api/phone/state").apply { if (mark != null) header("If-None-Match", mark) }.build()
        return http.newCall(r).execute().use {
            if (it.code == 304) null else Fresh(it.header("ETag").orEmpty().removePrefix("W/"), it.good())
        }
    }

    fun change(c: FilmChange) {
        ask(request("/api/phone/films").post(c.json().toRequestBody(JSON)).build())
    }

    fun search(title: String): List<Hit> =
        json.decodeFromString(ask(request("/api/phone/search?q=" + URLEncoder.encode(title, "UTF-8")).build()))

    /** The alerts after number `after`; `null` for none but the number of the last one. */
    fun alerts(after: Long?): Alerts =
        json.decodeFromString(ask(request("/api/alerts?alerts=" + (after ?: Long.MAX_VALUE)).build()))

    fun pushSettings(): PushSettings? {
        val v = json.parseToJsonElement(ask(request("/api/phone/push").build()))
        return if (v is JsonNull) null else json.decodeFromJsonElement(PushSettings.serializer(), v)
    }

    fun setPush(device: String) {
        val body = buildJsonObject { put("token", device) }.toString()
        ask(request("/api/phone/push").put(body.toRequestBody(JSON)).build())
    }

    fun logout() {
        ask(request("/api/logout").post("{}".toRequestBody(JSON)).build())
    }

    /**
     * Stays connected and calls [on] with what the server says: `state` with a new mark, `alert`
     * with a number. Returns or throws when the connection ends.
     */
    fun events(on: (String, String) -> Unit, opened: (okhttp3.Call) -> Unit) {
        // The server says something every 25 seconds.
        val patient = http.newBuilder().readTimeout(60, TimeUnit.SECONDS).build()
        val call = patient.newCall(request("/api/events").build())
        opened(call)
        call.execute().use { r ->
            if (!r.isSuccessful) r.good()
            var name = ""
            val lines = r.body.source()
            while (true) {
                val line = lines.readUtf8Line() ?: return
                when {
                    line.startsWith("event: ") -> name = line.removePrefix("event: ")
                    line.startsWith("data: ") -> on(name, line.removePrefix("data: "))
                }
            }
        }
    }

    companion object {
        private val JSON = "application/json".toMediaType()

        val client: OkHttpClient = OkHttpClient.Builder()
            .connectTimeout(15, TimeUnit.SECONDS)
            .readTimeout(30, TimeUnit.SECONDS)
            .build()

        /** The address as it is kept, or `null` if it isn't one: always `https`, and only the host. */
        fun address(text: String): String? {
            val t = text.trim()
            val url = (if ("://" in t) t else "https://$t").toHttpUrlOrNull() ?: return null
            if (!url.isHttps) return null
            return "https://${url.host}" + if (url.port == 443) "" else ":${url.port}"
        }

        /** Logs in and returns the token for this phone. */
        fun login(address: String, password: String, name: String, http: OkHttpClient = client): String {
            val body = buildJsonObject {
                put("password", password)
                put("name", name)
                put("kind", "phone")
            }
            val r = Request.Builder().url("$address/api/login").post(body.toString().toRequestBody(JSON)).build()
            val text = http.newCall(r).execute().use { it.good() }
            return runCatching { json.parseToJsonElement(text).jsonObject["token"]!!.jsonPrimitive.content }
                .getOrElse { throw ServerException("That isn't an Idazmahai server", 200) }
        }

        /** The text of a good answer; what the server says went wrong otherwise. */
        private fun Response.good(): String {
            val text = body.string()
            if (isSuccessful) return text
            val why = runCatching { json.parseToJsonElement(text).jsonObject["error"] as? JsonPrimitive }.getOrNull()
            throw ServerException(why?.content ?: "The server can't be reached ($code)", code)
        }
    }
}
