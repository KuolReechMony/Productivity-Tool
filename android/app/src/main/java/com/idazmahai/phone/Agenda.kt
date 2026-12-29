package com.idazmahai.phone

import java.time.DayOfWeek
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.format.DateTimeFormatter
import java.time.temporal.ChronoUnit
import java.time.temporal.TemporalAdjusters
import java.util.Locale

/** How many days the calendar shows at once, here and in the widget. */
const val DAYS = 14

private val time: DateTimeFormatter = DateTimeFormatter.ofPattern("HH:mm", Locale.ENGLISH)
private val date: DateTimeFormatter = DateTimeFormatter.ofPattern("EEE d MMM", Locale.ENGLISH)

/** `17:30`. */
fun LocalDateTime.clock(): String = format(time)

/** `Today`, `Tomorrow`, `Sat 19 Dec`. */
fun LocalDate.words(today: LocalDate): String = when (ChronoUnit.DAYS.between(today, this)) {
    -1L -> "Yesterday"
    0L -> "Today"
    1L -> "Tomorrow"
    else -> format(date)
}

/** The first day of the week `day` is in. */
fun Phone.weekOf(day: LocalDate): LocalDate =
    day.with(TemporalAdjusters.previousOrSame(if (sundayFirst) DayOfWeek.SUNDAY else DayOfWeek.MONDAY))

/**
 * What is on each of `days` days from `from` on: first what is on that day, then by time.
 * Something that takes several days is on each of them. Days without anything are there, too.
 */
fun Phone.days(from: LocalDate, days: Int = DAYS): List<Pair<LocalDate, List<Dated>>> {
    val last = from.plusDays(days - 1L)
    val on = HashMap<LocalDate, MutableList<Dated>>()
    for (e in agenda) {
        val first = day(e.start)
        // What ends at midnight isn't on the day that starts then.
        val end = e.end?.takeIf { it > e.start }?.let { day(it - 1) } ?: first
        var d = maxOf(first, from)
        while (d <= minOf(end, last)) {
            on.getOrPut(d) { mutableListOf() } += e
            d = d.plusDays(1)
        }
    }
    return List(days) { from.plusDays(it.toLong()) }
        .map { d -> d to on[d].orEmpty().sortedWith(compareBy({ !it.allDay }, { it.start })) }
}

/** When it is on `day`: `10:00`, `10:00–12:00`, or nothing for the whole day. */
fun Phone.hours(e: Dated, day: LocalDate): String {
    if (e.allDay) return ""
    val (start, end) = time(e.start) to e.end?.let(::time)
    return when {
        end == null || end == start -> start.clock()
        start.toLocalDate() == day && end.toLocalDate() == day -> "${start.clock()}–${end.clock()}"
        start.toLocalDate() == day -> "from ${start.clock()}"
        end.toLocalDate() == day -> "until ${end.clock()}"
        else -> "all day"
    }
}

/** The headings of what needs handling, as on the desktop. */
enum class Group(val title: String) { OVERDUE("Overdue"), TODAY("Today"), WEEK("This week"), LATER("Later") }

fun Phone.group(d: Due, now: LocalDateTime): Group {
    val (at, today) = time(d.at) to now.toLocalDate()
    return when {
        at.toLocalDate() < today || (!d.allDay && at < now) -> Group.OVERDUE
        at.toLocalDate() == today -> Group.TODAY
        weekOf(at.toLocalDate()) == weekOf(today) -> Group.WEEK
        else -> Group.LATER
    }
}

/** A match or a race session, for the widget and the list of what comes next. */
data class Sport(val at: Long, val title: String, val about: String, val live: Boolean, val f1: Boolean)

/** How long a session goes on if nothing says so, in seconds. */
private const val SESSION = 2 * 3600L

/** What is played and raced from `now` on, in order. */
fun Phone.sports(now: Long): List<Sport> {
    val games = matches.filter { it.live || (!it.over && it.at > now - SESSION) }.map {
        val score = it.score?.takeIf { _ -> it.live }?.let { (h, a) -> " $h–$a " } ?: " – "
        val about = listOf(if (it.live) it.state else "", it.competition).filter(String::isNotEmpty)
        Sport(it.at, it.home.name + score + it.away.name, about.joinToString(" · "), it.live, false)
    }
    val sessions = races.filterNot { it.cancelled }.flatMap { r ->
        r.sessions.filter { (it.end ?: (it.start + SESSION)) > now }.map { s ->
            Sport(s.start, "${r.name} · ${s.name}", r.place, s.start <= now, true)
        }
    }
    return (games + sessions).sortedBy { it.at }
}

/** A day of the forecast. */
data class WeatherDay(
    val date: LocalDate,
    val hours: List<Hour>,
    val low: Double,
    val high: Double,
    val chance: Int,
    val mm: Double,
    val sky: String?,
)

fun Phone.weatherDays(): List<WeatherDay> = weather?.hours.orEmpty()
    .groupBy { day(it.at) }
    .map { (d, hours) ->
        // Rain counts for the day even if most of it is dry.
        val wet = hours.filter { it.mm > 0.1 }.maxByOrNull { it.mm }?.sky
        val usual = hours.mapNotNull { it.sky }.groupingBy { it }.eachCount().maxByOrNull { it.value }?.key
        WeatherDay(
            d, hours, hours.minOf { it.temp }, hours.maxOf { it.temp }, hours.maxOf { it.chance }.toInt(),
            hours.sumOf { it.mm }, wet.takeIf { hours.sumOf { it.mm } >= 1.0 } ?: usual,
        )
    }

/** `-3°`, in the unit chosen on the desktop. */
fun Phone.degrees(celsius: Double): String =
    "${Math.round(if (fahrenheit) celsius * 9 / 5 + 32 else celsius)}°"

/** Whether it is dark at `at`. */
fun Forecast.night(at: Long): Boolean =
    sun.isNotEmpty() && sun.none { (rise, set) -> at in rise until set }

/** A picture for the sky. */
fun skyIcon(sky: String?, night: Boolean = false): String = when (sky) {
    "Clear" -> if (night) "🌙" else "☀️"
    "PartlyCloudy" -> if (night) "☁️" else "⛅"
    "Cloudy" -> "☁️"
    "Fog" -> "🌫️"
    "Drizzle" -> "🌦️"
    "Rain" -> "🌧️"
    "Sleet", "Snow" -> "🌨️"
    "Thunderstorm" -> "⛈️"
    else -> "·"
}

/** `Partly cloudy`. */
fun skyWords(sky: String?): String = when (sky) {
    null -> "–"
    "PartlyCloudy" -> "Partly cloudy"
    else -> sky
}
