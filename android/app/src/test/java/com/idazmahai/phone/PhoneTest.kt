package com.idazmahai.phone

import java.time.LocalDate
import java.time.LocalDateTime
import java.util.UUID
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The example is what the server sends: its own tests check that. It is 14 December, 11:00 in Berlin. */
class PhoneTest {
    private val phone: Phone =
        json.decodeFromString(javaClass.getResource("/state.json")!!.readText())
    private val today = LocalDate.of(2026, 12, 14)
    private val now = 1_797_242_400L

    private fun dated(start: String, end: String? = null, allDay: Boolean = false): Dated {
        val at = { t: String -> LocalDateTime.parse(t).atZone(phone.zone).toEpochSecond() }
        return Dated("x", "Events", "Event", start, "", at(start), end?.let(at), allDay)
    }

    @Test
    fun everythingTheServerSendsIsRead() {
        assertEquals("Europe/Berlin", phone.tz)
        assertEquals(now, LocalDateTime.of(2026, 12, 14, 11, 0).atZone(phone.zone).toEpochSecond())
        assertEquals("Pay rent", phone.due.single().title)
        assertTrue(phone.matches.any { it.favourite && it.details!!.events.isNotEmpty() })
        assertTrue(phone.races.first().sessions.any { it.results.isNotEmpty() })
        val series = phone.films.single { it.series }
        assertEquals("[2/7, 0/13]", series.progress)
        assertEquals("", phone.films.single { !it.series }.progress)
    }

    @Test
    fun aDayListsWhatIsOnIt() {
        val lasting = dated("2026-12-15T22:00", "2026-12-17T00:00")
        val p = phone.copy(agenda = listOf(dated("2026-12-15T09:00"), lasting, dated("2026-12-15T00:00", allDay = true)))
        val days = p.days(today)
        assertEquals(DAYS, days.size)
        assertEquals(listOf(0, 3, 1, 0), days.take(4).map { it.second.size })
        assertEquals(listOf("", "09:00", "from 22:00"), days[1].second.map { p.hours(it, days[1].first) })
        assertEquals("all day", p.hours(lasting, days[2].first))
        assertEquals("10:00–11:30", p.hours(dated("2026-12-15T10:00", "2026-12-15T11:30"), today.plusDays(1)))
    }

    @Test
    fun weeksStartWhereTheDesktopStartsThem() {
        val wednesday = LocalDate.of(2026, 12, 16)
        assertEquals(LocalDate.of(2026, 12, 14), phone.weekOf(wednesday))
        assertEquals(LocalDate.of(2026, 12, 13), phone.copy(sundayFirst = true).weekOf(wednesday))
        assertEquals("Today", today.words(today))
        assertEquals("Wed 16 Dec", wednesday.words(today))
    }

    @Test
    fun whatIsDueIsGroupedLikeOnTheDesktop() {
        val group = { at: String, allDay: Boolean ->
            val e = dated(at)
            phone.group(Due("x", "Tasks", "Task due", "x", e.start, allDay), phone.time(now))
        }
        assertEquals(Group.OVERDUE, group("2026-12-14T10:00", false))
        assertEquals(Group.TODAY, group("2026-12-14T00:00", true))
        assertEquals(Group.WEEK, group("2026-12-20T10:00", false))
        assertEquals(Group.LATER, group("2026-12-21T10:00", false))
    }

    @Test
    fun whatComesNextStartsWithWhatIsOn() {
        val next = phone.sports(now)
        assertEquals("Real Madrid 1–1 Liverpool", next.first().title)
        assertTrue(next.first().live)
        assertTrue(next.any { it.f1 })
        assertEquals(next.map { it.at }.sorted(), next.map { it.at })
    }

    @Test
    fun theForecastIsByDay() {
        val days = phone.weatherDays()
        assertEquals(today, days.first().date)
        assertTrue(days.all { it.low <= it.high })
        assertEquals("-1°", phone.degrees(-0.81))
        assertEquals("32°", phone.copy(fahrenheit = true).degrees(0.0))
        val (rise, set) = phone.weather!!.sun.first()
        assertEquals(listOf(true, false, true), listOf(rise - 1, rise, set).map { phone.weather.night(it) })
    }

    @Test
    fun changesAreWrittenTheWayTheServerReadsThem() {
        assertEquals("""{"do":"episodes","entry":"e","season":2,"watched":[1,2]}""", FilmChange.Episodes("e", 2, listOf(1, 2)).json())
        assertEquals("""{"do":"watched","entry":"e","on":"2026-12-14","rating":null}""", FilmChange.Watched("e", "2026-12-14", null).json())
        assertEquals("""{"do":"add","entry":"e","imdb":"tt0133093"}""", FilmChange.Add("e", "tt0133093").json())
        assertEquals("""{"do":"unwatched","entry":"e"}""", FilmChange.Unwatched("e").json())
    }

    @Test
    fun idsAreLikeThoseOfTheDesktop() {
        val id = UUID.fromString(newId(now * 1000))
        assertEquals(7, id.version())
        assertEquals(2, id.variant())
        assertEquals(now * 1000, id.mostSignificantBits ushr 16)
        assertNotEquals(newId(), newId())
    }

    @Test
    fun addressesAreAlwaysSafe() {
        assertEquals("https://home.example.com", Server.address(" home.example.com/ "))
        assertEquals("https://home.example.com:8443", Server.address("https://home.example.com:8443/x"))
        assertNull(Server.address("http://home.example.com"))
        assertNull(Server.address(""))
    }
}
