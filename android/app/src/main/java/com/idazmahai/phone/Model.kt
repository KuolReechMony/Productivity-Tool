package com.idazmahai.phone

import java.time.Instant
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.ZoneId
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** Reads what the server sends; anything it adds later is skipped. */
val json = Json { ignoreUnknownKeys = true }

/**
 * Everything the app shows, in one piece, as the server puts it together. Times are in seconds
 * since 1970. The names are those of `remote/phone.rs` in the engine.
 */
@Serializable
data class Phone(
    val tz: String,
    val fahrenheit: Boolean = false,
    @SerialName("sunday_first") val sundayFirst: Boolean = false,
    val due: List<Due> = emptyList(),
    val agenda: List<Dated> = emptyList(),
    val matches: List<Game> = emptyList(),
    val races: List<Race> = emptyList(),
    val weather: Forecast? = null,
    val films: List<Film> = emptyList(),
    @SerialName("film_search") val filmSearch: Boolean = false,
    val credits: List<String> = emptyList(),
) {
    /** The time zone days are in: the desktop's. */
    val zone: ZoneId get() = runCatching { ZoneId.of(tz) }.getOrDefault(ZoneId.systemDefault())

    fun time(at: Long): LocalDateTime = LocalDateTime.ofInstant(Instant.ofEpochSecond(at), zone)

    fun day(at: Long): LocalDate = time(at).toLocalDate()

    fun today(): LocalDate = LocalDate.now(zone)
}

/** Something that needs handling. */
@Serializable
data class Due(
    val id: String,
    val module: String,
    val what: String,
    val title: String,
    val at: Long,
    @SerialName("all_day") val allDay: Boolean,
)

/** Something in the calendar. */
@Serializable
data class Dated(
    val id: String,
    val module: String,
    val kind: String,
    val title: String,
    val place: String = "",
    val start: Long,
    val end: Long? = null,
    @SerialName("all_day") val allDay: Boolean,
    val done: Boolean = false,
)

@Serializable
data class Club(val name: String, val code: String, val flag: String? = null, val badge: String? = null)

@Serializable
data class Game(
    val id: String,
    val at: Long,
    val state: String,
    val live: Boolean,
    val over: Boolean,
    val home: Club,
    val away: Club,
    val score: List<Int>? = null,
    val penalties: List<Int>? = null,
    val competition: String = "",
    val stage: String = "",
    val venue: String = "",
    val favourite: Boolean = false,
    val details: GameDetails? = null,
)

@Serializable
data class GameDetails(
    val events: List<Moment> = emptyList(),
    /** Name, home and away. */
    val stats: List<List<String>> = emptyList(),
    val home: Squad? = null,
    val away: Squad? = null,
)

@Serializable
data class Moment(val minute: String, val home: Boolean? = null, val what: String, val player: String)

@Serializable
data class Squad(val formation: String, val starting: List<String>, val bench: List<String>)

@Serializable
data class Race(
    val id: String,
    val round: Int,
    val name: String,
    val place: String = "",
    val flag: String? = null,
    val cancelled: Boolean = false,
    val sessions: List<RaceSession> = emptyList(),
)

@Serializable
data class RaceSession(
    val name: String,
    val start: Long,
    val end: Long? = null,
    val results: List<Finish> = emptyList(),
)

@Serializable
data class Finish(val position: String, val driver: String, val team: String, val time: String, val points: String)

@Serializable
data class Forecast(
    val place: String,
    val hours: List<Hour> = emptyList(),
    /** Sunrise and sunset of each day. */
    val sun: List<List<Long>> = emptyList(),
)

@Serializable
data class Hour(
    val at: Long,
    /** In °C, like [feels]. */
    val temp: Double,
    val feels: Double? = null,
    /** The chance of rain in percent. */
    val chance: Double,
    /** Rain in mm. */
    val mm: Double,
    /** Wind in km/h. */
    val wind: Double? = null,
    val humidity: Double? = null,
    val sky: String? = null,
)

@Serializable
data class Film(
    val id: String,
    val imdb: String,
    val title: String,
    val year: Int? = null,
    val series: Boolean = false,
    val state: String,
    val length: String? = null,
    val genres: List<String> = emptyList(),
    @SerialName("imdb_rating") val imdbRating: String? = null,
    val rating: Int? = null,
    @SerialName("watched_on") val watchedOn: List<String> = emptyList(),
    val seasons: List<Season> = emptyList(),
    val poster: String? = null,
    val trailer: String,
) {
    /** `[10/10, 2/10, 0/10]`: how much of each season was watched. */
    val progress: String
        get() = if (seasons.isEmpty()) "" else seasons.joinToString(", ", "[", "]") { "${it.watched.size}/${it.episodes}" }
}

@Serializable
data class Season(val number: Int, val episodes: Int, val watched: List<Int> = emptyList())

/** A film found by its title. */
@Serializable
data class Hit(val imdb: String, val title: String, val year: String, val series: Boolean)

/** Something to tell the user. */
@Serializable
data class Alert(val id: Long, val at: Long, val kind: String, val title: String, val body: String)

@Serializable
data class Alerts(val alerts: List<Alert> = emptyList(), val last: Long = 0)

/** A change to the film list, the only thing that can be changed on the phone. */
@Serializable
sealed interface FilmChange {
    @Serializable
    @SerialName("add")
    data class Add(val entry: String, val imdb: String) : FilmChange

    @Serializable
    @SerialName("watched")
    data class Watched(val entry: String, val on: String, val rating: Int?) : FilmChange

    @Serializable
    @SerialName("unwatched")
    data class Unwatched(val entry: String) : FilmChange

    @Serializable
    @SerialName("episodes")
    data class Episodes(val entry: String, val season: Int, val watched: List<Int>) : FilmChange

    fun json(): String = changes.encodeToString(serializer(), this)

    companion object {
        private val changes = Json { classDiscriminator = "do" }
    }
}

/** What the phone needs so that Firebase reaches it. */
@Serializable
data class PushSettings(val project: String, val sender: String, val app: String, val key: String)

private val random = java.security.SecureRandom()

/** A new record's id: a UUID of version 7, which starts with the time, like those of the desktop. */
fun newId(now: Long = System.currentTimeMillis()): String {
    val high = (now shl 16) or 0x7000L or random.nextInt(0x1000).toLong()
    val low = (random.nextLong() and 0x3FFF_FFFF_FFFF_FFFFL) or Long.MIN_VALUE
    return java.util.UUID(high, low).toString()
}
