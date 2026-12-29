package com.idazmahai.phone.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.idazmahai.phone.Forecast
import com.idazmahai.phone.Hour
import com.idazmahai.phone.Phone
import com.idazmahai.phone.WeatherDay
import com.idazmahai.phone.clock
import com.idazmahai.phone.degrees
import com.idazmahai.phone.night
import com.idazmahai.phone.skyIcon
import com.idazmahai.phone.skyWords
import com.idazmahai.phone.weatherDays
import com.idazmahai.phone.words
import java.time.LocalDate

@Composable
fun WeatherScreen(p: Phone) {
    val w = p.weather
    val now = now()
    val days = remember(p) { p.weatherDays() }
    val hour = w?.hours?.lastOrNull { it.at <= now && now < it.at + 3600 }
    LazyColumn(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (w == null || days.isEmpty()) {
            item { Nothing("Choose a place for the forecast on the desktop: Me → Places.") }
            return@LazyColumn
        }
        if (hour != null) item { Now(p, w, hour) }
        item { Hours(p, w, w.hours.filter { it.at + 3600 > now }.take(24)) }
        items(days.filter { it.date >= p.today() }, { it.date.toString() }) { Day(p, w, it, p.today()) }
        item { Box(Modifier.height(12.dp)) }
    }
}

@Composable
private fun Now(p: Phone, w: Forecast, h: Hour) {
    Card {
        Dim(w.place)
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(p.degrees(h.temp), fontSize = 56.sp, fontWeight = FontWeight.Light)
            Text(skyIcon(h.sky, w.night(h.at)), Modifier.padding(start = 16.dp), fontSize = 40.sp)
            Column(Modifier.padding(start = 16.dp)) {
                Text(skyWords(h.sky))
                h.feels?.let { Dim("Feels like ${p.degrees(it)}") }
            }
        }
        val facts = listOfNotNull(
            "Rain ${h.chance.toInt()}%",
            h.wind?.let { "Wind ${Math.round(it)} km/h" },
            h.humidity?.let { "Humidity ${it.toInt()}%" },
        )
        Dim(facts.joinToString(" · "))
        w.sun.firstOrNull { p.day(it[0]) == p.today() }?.let { (rise, set) ->
            Dim("Sunrise ${p.time(rise).clock()} · Sunset ${p.time(set).clock()}")
        }
    }
}

@Composable
private fun Hours(p: Phone, w: Forecast, hours: List<Hour>) {
    Card {
        LazyRow(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
            items(hours, { it.at }) { h ->
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Dim(p.time(h.at).clock())
                    Text(skyIcon(h.sky, w.night(h.at)), fontSize = 20.sp)
                    Text(p.degrees(h.temp))
                    Dim(if (h.chance >= 10) "${h.chance.toInt()}%" else " ")
                }
            }
        }
    }
}

@Composable
private fun Day(p: Phone, w: Forecast, d: WeatherDay, today: LocalDate) {
    var open by rememberSaveable(d.date.toString()) { mutableStateOf(false) }
    Card(onClick = { open = !open }) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(d.date.words(today), Modifier.weight(1f))
            Dim(if (d.mm >= 0.1) "%.1f mm · ${d.chance}%%".format(d.mm) else "")
            Text(skyIcon(d.sky), Modifier.padding(horizontal = 12.dp), fontSize = 20.sp)
            Text(p.degrees(d.high), Modifier.width(38.dp), fontWeight = FontWeight.Medium, textAlign = TextAlign.End)
            Text(p.degrees(d.low), Modifier.width(38.dp), Colors.dim, textAlign = TextAlign.End)
        }
        if (open) Box(Modifier.padding(top = 10.dp)) { HoursOf(p, w, d) }
    }
}

@Composable
private fun HoursOf(p: Phone, w: Forecast, d: WeatherDay) {
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        for (h in d.hours) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Dim(p.time(h.at).clock(), Modifier.width(56.dp))
                Text(skyIcon(h.sky, w.night(h.at)), Modifier.width(34.dp))
                Text(p.degrees(h.temp), Modifier.width(48.dp), fontSize = 14.sp)
                Dim(if (h.mm >= 0.1) "%.1f mm".format(h.mm) else "", Modifier.weight(1f))
                Dim("${h.chance.toInt()}%")
            }
        }
    }
}
