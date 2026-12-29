package com.idazmahai.phone

import android.content.Context
import android.content.Intent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.glance.GlanceId
import androidx.glance.GlanceModifier
import androidx.glance.LocalContext
import androidx.glance.action.clickable
import androidx.glance.appwidget.GlanceAppWidget
import androidx.glance.appwidget.GlanceAppWidgetReceiver
import androidx.glance.appwidget.action.actionStartActivity
import androidx.glance.appwidget.cornerRadius
import androidx.glance.appwidget.lazy.LazyColumn
import androidx.glance.appwidget.lazy.items
import androidx.glance.appwidget.provideContent
import androidx.glance.appwidget.updateAll
import androidx.glance.background
import androidx.glance.layout.Alignment
import androidx.glance.layout.Box
import androidx.glance.layout.Column
import androidx.glance.layout.Row
import androidx.glance.layout.Spacer
import androidx.glance.layout.fillMaxSize
import androidx.glance.layout.fillMaxWidth
import androidx.glance.layout.height
import androidx.glance.layout.padding
import androidx.glance.layout.width
import androidx.glance.text.FontWeight
import androidx.glance.text.Text
import androidx.glance.text.TextStyle
import androidx.glance.unit.ColorProvider
import com.idazmahai.phone.ui.Colors

object Widgets {
    /** Draws the widgets again, with the state that is kept. */
    suspend fun update(context: Context) {
        CalendarWidget().updateAll(context)
        SportsWidget().updateAll(context)
    }
}

class CalendarWidgetReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = CalendarWidget()
}

class SportsWidgetReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = SportsWidget()
}

private fun style(color: Color, size: Int = 13, bold: Boolean = false) =
    TextStyle(ColorProvider(color), size.sp, if (bold) FontWeight.Bold else FontWeight.Normal)

/** A widget's frame: its title, and a list that opens the app at `tab`. */
@Composable
private fun Frame(title: String, tab: Int, content: @Composable () -> Unit) {
    Column(
        GlanceModifier.fillMaxSize().background(Colors.background).cornerRadius(20.dp).padding(12.dp)
            .clickable(open(tab)),
    ) {
        Text(title, GlanceModifier.padding(bottom = 4.dp), style(Colors.dim, 12, true))
        content()
    }
}

@Composable
private fun open(tab: Int) = actionStartActivity(
    Intent(LocalContext.current, MainActivity::class.java).putExtra(MainActivity.TAB, tab),
)

@Composable
private fun Empty(text: String) {
    Box(GlanceModifier.fillMaxSize(), Alignment.Center) { Text(text, style = style(Colors.dim)) }
}

/** Everything with a date in the next two weeks: what, when, of which type and where. */
class CalendarWidget : GlanceAppWidget() {
    override suspend fun provideGlance(context: Context, id: GlanceId) {
        val phone = Account.of(context).phone
        provideContent { Calendar(phone.collectAsState().value) }
    }

    @Composable
    internal fun Calendar(p: Phone?) {
        if (p == null) return Frame("Two weeks", 0) { Empty("Log in to your server in the app") }
        val today = p.today()
        val rows = p.days(today).filter { it.second.isNotEmpty() }.flatMap { (day, on) ->
            listOf<Row>(Row.Day(day.words(today), day == today)) + on.map { Row.Entry(it, p.hours(it, day)) }
        }
        Frame("Two weeks", 0) {
            if (rows.isEmpty()) return@Frame Empty("Nothing in the next two weeks")
            LazyColumn(GlanceModifier.fillMaxSize()) {
                items(rows) { r ->
                    // A click on a row isn't one on the frame.
                    Box(GlanceModifier.fillMaxWidth().clickable(open(0))) {
                        when (r) {
                            is Row.Day -> Text(
                                r.name,
                                GlanceModifier.padding(top = 6.dp, bottom = 2.dp),
                                style(if (r.today) Colors.warn else Colors.accent, 12, true),
                            )
                            is Row.Entry -> Entry(r.entry, r.hours)
                        }
                    }
                }
            }
        }
    }

    private sealed interface Row {
        data class Day(val name: String, val today: Boolean) : Row
        data class Entry(val entry: Dated, val hours: String) : Row
    }

    @Composable
    private fun Entry(e: Dated, hours: String) {
        Row(GlanceModifier.fillMaxWidth().padding(vertical = 3.dp), verticalAlignment = Alignment.CenterVertically) {
            Spacer(
                GlanceModifier.width(3.dp).height(28.dp).cornerRadius(2.dp).background(Colors.module(e.module)),
            )
            Column(GlanceModifier.padding(start = 8.dp).defaultWeight()) {
                Text(e.title, style = style(if (e.done) Colors.dim else Colors.text), maxLines = 1)
                val about = listOf(hours, e.kind, e.place).filter { it.isNotEmpty() }.joinToString(" · ")
                Text(about, style = style(Colors.dim, 11), maxLines = 1)
            }
        }
    }
}

/** The matches and race sessions that come next. */
class SportsWidget : GlanceAppWidget() {
    override suspend fun provideGlance(context: Context, id: GlanceId) {
        val phone = Account.of(context).phone
        provideContent { Sports(phone.collectAsState().value) }
    }

    @Composable
    internal fun Sports(p: Phone?) {
        if (p == null) return Frame("Soccer and F1", 1) { Empty("Log in to your server in the app") }
        val next = p.sports(System.currentTimeMillis() / 1000).take(30)
        val today = p.today()
        Frame("Soccer and F1", 1) {
            if (next.isEmpty()) return@Frame Empty("Nothing is planned")
            LazyColumn(GlanceModifier.fillMaxSize()) {
                items(next) { s ->
                    Row(
                        GlanceModifier.fillMaxWidth().padding(vertical = 3.dp).clickable(open(1)),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        val at = p.time(s.at)
                        Column(GlanceModifier.width(74.dp)) {
                            val day = at.toLocalDate().words(today)
                            Text(if (s.live) "Live" else day, style = style(if (s.live) Colors.good else Colors.accent, 11), maxLines = 1)
                            Text(at.clock(), style = style(Colors.dim, 11), maxLines = 1)
                        }
                        Column(GlanceModifier.defaultWeight()) {
                            Text((if (s.f1) "🏎 " else "") + s.title, style = style(Colors.text), maxLines = 1)
                            Text(s.about, style = style(Colors.dim, 11), maxLines = 1)
                        }
                    }
                }
            }
        }
    }
}
