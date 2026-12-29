package com.idazmahai.phone

import android.app.Activity
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import android.appwidget.AppWidgetHostView
import android.widget.TextView
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.glance.appwidget.ExperimentalGlanceRemoteViewsApi
import androidx.glance.appwidget.GlanceRemoteViews
import androidx.test.core.app.ApplicationProvider
import com.idazmahai.phone.ui.Colors
import com.idazmahai.phone.ui.DueScreen
import com.idazmahai.phone.ui.FilmScreen
import com.idazmahai.phone.ui.Look
import com.idazmahai.phone.ui.SportScreen
import com.idazmahai.phone.ui.WeatherScreen
import java.io.File
import java.time.Duration
import java.time.LocalDate
import java.time.temporal.ChronoUnit
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf

/** Draws every screen and widget with the example. What they look like is in `build/screens`. */
@RunWith(RobolectricTestRunner::class)
class ScreensTest {
    @get:Rule
    val rule = createComposeRule()

    private val context: Context = ApplicationProvider.getApplicationContext()

    /** The example, moved to today. */
    private val phone: Phone = run {
        val text = javaClass.getResource("/state.json")!!.readText()
        val days = ChronoUnit.DAYS.between(LocalDate.of(2026, 12, 14), LocalDate.now())
        json.decodeFromString(Regex("""\b1[78]\d{8}\b""").replace(text) { (it.value.toLong() + days * 86_400).toString() })
    }

    private fun save(name: String, picture: Bitmap) {
        val dir = File("build/screens").apply { mkdirs() }
        File(dir, "$name.png").outputStream().use { picture.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    private fun show(content: @Composable () -> Unit) = rule.setContent {
        Look { Box(Modifier.fillMaxSize().background(Colors.background).padding(14.dp)) { content() } }
    }

    private fun shoot(name: String) = save(name, rule.onRoot().captureToImage().asAndroidBitmap())

    @Test
    fun due() {
        show { DueScreen(phone) }
        rule.onNodeWithText("Pay rent").assertExists()
        shoot("due")
        rule.onNodeWithText("Calendar").performClick()
        rule.onNodeWithText("Algorithms").assertExists()
        rule.onNodeWithText("Lecture · Room 5").assertExists()
        shoot("calendar")
    }

    @Test
    fun sport() {
        show { SportScreen(phone, "https://example.com") }
        rule.onAllNodesWithText("Liverpool").onFirst().assertExists()
        shoot("soccer")
        rule.onNodeWithText("F1").performClick()
        shoot("f1")
    }

    @Test
    fun weather() {
        show { WeatherScreen(phone) }
        rule.onNodeWithText("Berlin").assertExists()
        shoot("weather")
    }

    @Test
    fun films() {
        show { FilmScreen(phone, Account.of(context), Server("https://example.com", "x")) }
        rule.onNodeWithText("[2/7, 0/13]").assertExists()
        shoot("films")
        rule.onNodeWithText("Breaking Bad").performClick()
        rule.onNodeWithText("Season 1").performClick()
        rule.onNodeWithText("3").performClick()
        rule.onNodeWithText("3/7").assertExists()
        save("episodes", rule.onNode(isDialog()).captureToImage().asAndroidBitmap())
    }

    /** Draws a widget as the home screen does, and says which texts are in it. */
    @OptIn(ExperimentalGlanceRemoteViewsApi::class)
    private fun widget(name: String, content: @Composable () -> Unit): List<String> {
        val views = runBlocking { GlanceRemoteViews().compose(context, DpSize(360.dp, 380.dp), content = content).remoteViews }
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        // Lists are only filled in one of these.
        val frame = AppWidgetHostView(activity)
        activity.setContentView(frame, ViewGroup.LayoutParams(720, 760))
        frame.addView(views.apply(activity, frame))
        // The rows of a list come after it.
        repeat(5) { shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(100)) }
        val picture = Bitmap.createBitmap(720, 760, Bitmap.Config.ARGB_8888)
        frame.draw(Canvas(picture))
        save(name, picture)
        return texts(frame)
    }

    private fun texts(v: View): List<String> = when (v) {
        is TextView -> listOf(v.text.toString())
        is ViewGroup -> (0..<v.childCount).flatMap { texts(v.getChildAt(it)) }
        else -> listOf()
    }

    @Test
    fun widgets() {
        val calendar = widget("widget-calendar") { CalendarWidget().Calendar(phone) }
        assertTrue("$calendar", "Algorithms" in calendar && calendar.any { it.endsWith("Lecture · Room 5") })
        val sports = widget("widget-sports") { SportsWidget().Sports(phone) }
        assertTrue("$sports", "Live" in sports && sports.any { "Grand Prix" in it })
        assertTrue("Log in to your server in the app" in widget("widget-empty") { CalendarWidget().Calendar(null) })
    }
}
