package com.idazmahai.phone.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil3.compose.AsyncImage
import com.idazmahai.phone.Club
import com.idazmahai.phone.Finish
import com.idazmahai.phone.Game
import com.idazmahai.phone.GameDetails
import com.idazmahai.phone.Phone
import com.idazmahai.phone.Race
import com.idazmahai.phone.RaceSession
import com.idazmahai.phone.Squad
import com.idazmahai.phone.clock
import com.idazmahai.phone.words

@Composable
fun SportScreen(p: Phone, address: String) {
    var view by rememberSaveable { mutableIntStateOf(0) }
    Column(Modifier.fillMaxSize()) {
        Pills(listOf("Soccer", "Favourite", "F1"), view) { view = it }
        when (view) {
            0 -> Matches(p, address, p.matches)
            1 -> Matches(p, address, p.matches.filter { it.favourite })
            else -> Races(p)
        }
    }
}

@Composable
private fun Matches(p: Phone, address: String, games: List<Game>) {
    val today = p.today()
    val days = games.groupBy { p.day(it.at) }.toSortedMap().toList()
    // Starts at today, with the past above.
    val start = days.indexOfFirst { it.first >= today }.let { if (it < 0) maxOf(days.size - 1, 0) else it }
    LazyColumn(Modifier.fillMaxSize(), rememberLazyListState(start), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (days.isEmpty()) item { Nothing("No matches yet. They come once the desktop has a key for soccer.") }
        items(days, { it.first.toString() }) { (day, all) ->
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Heading(day.words(today), if (day == today) Colors.warn else Colors.dim)
                all.forEach { Match(p, address, it) }
            }
        }
        item { Box(Modifier.height(12.dp)) }
    }
}

@Composable
private fun Match(p: Phone, address: String, g: Game) {
    var open by rememberSaveable(g.id) { mutableStateOf(false) }
    val more = g.details
    Card(onClick = if (more == null) null else ({ open = !open })) {
        Row(Modifier.padding(bottom = 6.dp)) {
            Dim(listOf(g.competition, g.stage).filter { it.isNotEmpty() }.joinToString(" · "), Modifier.weight(1f))
            val color = if (g.live) Colors.good else Colors.dim
            Text(if (g.over || g.live) g.state else p.time(g.at).clock(), color = color, fontSize = 13.sp)
        }
        Team(address, g.home, g.score?.get(0), g.penalties?.get(0))
        Team(address, g.away, g.score?.get(1), g.penalties?.get(1))
        Dim(g.venue, Modifier.padding(top = 6.dp))
        if (more != null && open) Details(more, g)
    }
}

@Composable
private fun Team(address: String, c: Club, goals: Int?, penalties: Int?) {
    Row(Modifier.fillMaxWidth().padding(vertical = 3.dp), verticalAlignment = Alignment.CenterVertically) {
        Badge(address, c)
        Text(c.name, Modifier.padding(start = 10.dp).weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (penalties != null) Dim("($penalties)", Modifier.padding(end = 6.dp))
        if (goals != null) Text("$goals", fontWeight = FontWeight.Bold)
    }
}

@Composable
private fun Details(d: GameDetails, g: Game) {
    Column(Modifier.padding(top = 8.dp), Arrangement.spacedBy(4.dp)) {
        if (d.events.isNotEmpty()) Heading("Timeline")
        for (e in d.events) {
            Row {
                Dim(e.minute, Modifier.width(52.dp))
                val side = e.home?.let { if (it) g.home.code else g.away.code }
                Text(listOfNotNull(side, e.what, e.player).filter { it.isNotEmpty() }.joinToString(" · "), fontSize = 13.sp)
            }
        }
        if (d.stats.isNotEmpty()) Heading("Statistics")
        for ((name, home, away) in d.stats) {
            Row(Modifier.fillMaxWidth()) {
                Text(home, Modifier.width(56.dp), fontSize = 13.sp)
                Text(name, Modifier.weight(1f), color = Colors.dim, fontSize = 13.sp, textAlign = TextAlign.Center)
                Text(away, Modifier.width(56.dp), fontSize = 13.sp, textAlign = TextAlign.End)
            }
        }
        d.home?.let { Lineup(g.home.name, it) }
        d.away?.let { Lineup(g.away.name, it) }
    }
}

@Composable
private fun Lineup(team: String, s: Squad) {
    if (s.starting.isEmpty()) return
    Heading("$team ${s.formation}".trim())
    Text(s.starting.joinToString(", "), fontSize = 13.sp)
    if (s.bench.isNotEmpty()) Dim("Bench: " + s.bench.joinToString(", "), lines = 6)
}

@Composable
private fun Races(p: Phone) {
    val now = now()
    val next = p.races.indexOfFirst { r -> r.sessions.any { it.start + 3 * 3600 > now } }
    LazyColumn(
        Modifier.fillMaxSize(),
        rememberLazyListState(if (next < 0) maxOf(p.races.size - 1, 0) else next),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (p.races.isEmpty()) item { Nothing("No races yet. They come once the desktop has a key for F1.") }
        items(p.races, { it.id }) { Weekend(p, it) }
        item { Box(Modifier.height(12.dp)) }
    }
}

@Composable
private fun Weekend(p: Phone, r: Race) {
    var open by rememberSaveable(r.id) { mutableStateOf<String?>(null) }
    val today = p.today()
    Card {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(r.name, fontWeight = FontWeight.Medium)
                Dim(listOf("Round ${r.round}", r.place).filter { it.isNotEmpty() }.joinToString(" · "))
            }
            r.flag?.let { AsyncImage(flag(it), null, Modifier.size(28.dp)) }
        }
        if (r.cancelled) Text("Cancelled", color = Colors.bad, fontSize = 13.sp)
        for (s in r.sessions) {
            val key = "${s.name}${s.start}"
            Session(p, s, today, open == key) { open = if (open == key) null else key }
        }
    }
}

@Composable
private fun Session(p: Phone, s: RaceSession, today: java.time.LocalDate, open: Boolean, onOpen: () -> Unit) {
    val at = p.time(s.start)
    Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(s.name, fontSize = 14.sp)
            Dim("${at.toLocalDate().words(today)} ${at.clock()}")
        }
        if (s.results.isNotEmpty()) {
            Pill(if (open) "Hide" else s.results.first().driver, open, onClick = onOpen)
        }
    }
    if (open) s.results.forEach { Line(it) }
}

@Composable
private fun Line(f: Finish) {
    Row(Modifier.fillMaxWidth().padding(vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
        Dim(f.position.ifEmpty { "–" }, Modifier.width(28.dp))
        Column(Modifier.weight(1f)) {
            Text(f.driver, fontSize = 13.sp)
            Dim(f.team)
        }
        Dim(f.time, Modifier.padding(end = 10.dp))
        Text(f.points, Modifier.width(30.dp), fontSize = 13.sp, textAlign = TextAlign.End)
    }
}
