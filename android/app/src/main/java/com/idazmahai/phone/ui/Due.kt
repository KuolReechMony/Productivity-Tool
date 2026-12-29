package com.idazmahai.phone.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.idazmahai.phone.DAYS
import com.idazmahai.phone.Dated
import com.idazmahai.phone.Due
import com.idazmahai.phone.Group
import com.idazmahai.phone.Phone
import com.idazmahai.phone.clock
import com.idazmahai.phone.days
import com.idazmahai.phone.group
import com.idazmahai.phone.hours
import com.idazmahai.phone.weekOf
import com.idazmahai.phone.words
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlinx.coroutines.launch

/** What needs handling, as a list or in the calendar. Only to look at: it is handled on the desktop. */
@Composable
fun DueScreen(p: Phone) {
    var view by rememberSaveable { mutableIntStateOf(0) }
    Column(Modifier.fillMaxSize()) {
        Pills(listOf("List", "Calendar"), view) { view = it }
        if (view == 0) DueList(p) else Calendar(p)
    }
}

@Composable
private fun DueList(p: Phone) {
    val now = p.time(now())
    val groups = p.due.groupBy { p.group(it, now) }.toSortedMap()
    LazyColumn(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (groups.isEmpty()) item { Nothing("Nothing is due.") }
        for ((g, all) in groups) {
            item(g) {
                val color = when (g) {
                    Group.OVERDUE -> Colors.bad
                    Group.TODAY -> Colors.warn
                    else -> Colors.dim
                }
                Heading("${g.title} · ${all.size}", color)
            }
            items(all) { DueRow(p, it, now.toLocalDate()) }
        }
        item { Box(Modifier.height(12.dp)) }
    }
}

@Composable
private fun DueRow(p: Phone, d: Due, today: LocalDate) {
    Card {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(8.dp).clip(CircleShape).background(Colors.module(d.module)))
            Column(Modifier.padding(start = 12.dp).weight(1f)) {
                Text(d.title, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Dim("${d.module} · ${d.what}")
            }
            Column(horizontalAlignment = Alignment.End) {
                val at = p.time(d.at)
                Dim(at.toLocalDate().words(today))
                if (!d.allDay) Dim(at.clock())
            }
        }
    }
}

private val month: DateTimeFormatter = DateTimeFormatter.ofPattern("d MMM", Locale.ENGLISH)
private val weekday: DateTimeFormatter = DateTimeFormatter.ofPattern("EEEEE", Locale.ENGLISH)

/** Two weeks at a time: a small grid to pick a day in, and what is on. */
@Composable
private fun Calendar(p: Phone) {
    val today = p.today()
    var weeks by rememberSaveable { mutableIntStateOf(0) }
    val from = p.weekOf(today).plusWeeks(weeks.toLong())
    val days = remember(p, from) { p.days(from) }
    val list = rememberLazyListState()
    val scope = rememberCoroutineScope()
    // The days with something on, in the order of the list, which has one item for each.
    val busy = days.filter { it.second.isNotEmpty() }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(bottom = 8.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
            Text(
                "${from.format(month)} – ${from.plusDays(DAYS - 1L).format(month)}",
                Modifier.weight(1f),
                fontWeight = FontWeight.Medium,
            )
            Pill("‹", false) { weeks -= 2 }
            if (weeks != 0) Pill("Today", false) { weeks = 0 }
            Pill("›", false) { weeks += 2 }
        }
        for (week in days.chunked(7)) {
            Row(Modifier.fillMaxWidth().padding(bottom = 4.dp), Arrangement.spacedBy(4.dp)) {
                for ((day, on) in week) {
                    DayCell(day, on, day == today, Modifier.weight(1f)) {
                        val i = busy.indexOfFirst { it.first >= day }
                        if (i >= 0) scope.launch { list.animateScrollToItem(i) }
                    }
                }
            }
        }
        LazyColumn(Modifier.fillMaxSize(), list, verticalArrangement = Arrangement.spacedBy(6.dp)) {
            if (busy.isEmpty()) item { Nothing("Nothing in these two weeks.") }
            items(busy, { it.first.toString() }) { (day, on) ->
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Heading(day.words(today), if (day == today) Colors.warn else Colors.dim)
                    on.forEach { DatedRow(p, it, day) }
                }
            }
            item { Box(Modifier.height(12.dp)) }
        }
    }
}

@Composable
private fun DayCell(day: LocalDate, on: List<Dated>, today: Boolean, modifier: Modifier, onClick: () -> Unit) {
    Column(
        modifier
            .clip(RoundedCornerShape(8.dp))
            .background(if (today) Colors.raised else Colors.panel)
            .clickable(onClick = onClick)
            .padding(vertical = 6.dp),
        Arrangement.spacedBy(3.dp),
        Alignment.CenterHorizontally,
    ) {
        Text(day.format(weekday), color = Colors.dim, fontSize = 10.sp)
        Text("${day.dayOfMonth}", color = if (today) Colors.warn else Colors.text, fontSize = 14.sp)
        Row(Modifier.height(5.dp), Arrangement.spacedBy(2.dp)) {
            on.map { Colors.module(it.module) }.distinct().take(4).forEach {
                Box(Modifier.size(5.dp).clip(CircleShape).background(it))
            }
        }
    }
}

/** What it is, when, of which type and where. */
@Composable
private fun DatedRow(p: Phone, e: Dated, day: LocalDate) {
    val over = e.done || (e.end ?: e.start) < now() && !e.allDay
    Card(Modifier.alpha(if (over) 0.5f else 1f)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Bar(Colors.module(e.module))
            Column(Modifier.padding(start = 12.dp).weight(1f)) {
                Text(e.title, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Dim(listOf(e.kind, e.place).filter { it.isNotEmpty() }.joinToString(" · "))
            }
            Dim(p.hours(e, day))
        }
    }
}

@Composable
private fun Bar(color: Color) {
    Box(Modifier.width(4.dp).height(34.dp).clip(RoundedCornerShape(2.dp)).background(color))
}
