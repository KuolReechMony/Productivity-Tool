package com.idazmahai.phone.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil3.compose.AsyncImage
import com.idazmahai.phone.Club
import kotlinx.coroutines.delay

/** The colours of the desktop app. */
object Colors {
    val background = Color(0xFF0E0E10)
    val panel = Color(0xFF1B1B1D)
    val raised = Color(0xFF2A2A2D)
    val text = Color(0xFFE4E2E4)
    val dim = Color(0xFF9E9EA6)
    val accent = Color(0xFFB9C7E0)
    val good = Color(0xFF4ADE80)
    val warn = Color(0xFFFBBF24)
    val bad = Color(0xFFF87171)

    /** Each module has a colour of its own, here and in the widget. */
    fun module(name: String): Color = when (name) {
        "Tasks" -> Color(0xFF7DB4FF)
        "Events" -> Color(0xFFC4A7FF)
        "Money" -> Color(0xFF6EE7B7)
        "School" -> Color(0xFFFDBA74)
        "Career" -> Color(0xFFF9A8D4)
        "Feeds" -> Color(0xFF5EEAD4)
        "Food" -> Color(0xFFBEF264)
        "Lists" -> Color(0xFFFDE68A)
        "Items" -> Color(0xFFD6B59A)
        else -> accent
    }
}

@Composable
fun Look(content: @Composable () -> Unit) {
    val colors = darkColorScheme(
        primary = Colors.accent,
        onPrimary = Colors.background,
        background = Colors.background,
        onBackground = Colors.text,
        surface = Colors.background,
        onSurface = Colors.text,
        onSurfaceVariant = Colors.dim,
        surfaceContainer = Colors.panel,
        surfaceContainerHigh = Colors.panel,
        surfaceContainerHighest = Colors.raised,
        surfaceVariant = Colors.raised,
        secondaryContainer = Colors.raised,
        onSecondaryContainer = Colors.text,
        error = Colors.bad,
    )
    // Text without a colour is black unless something around it says otherwise.
    MaterialTheme(colorScheme = colors) {
        CompositionLocalProvider(LocalContentColor provides Colors.text, content = content)
    }
}

/** The time in seconds, renewed every half minute while in view. */
@Composable
fun now(): Long {
    var now by remember { mutableLongStateOf(System.currentTimeMillis() / 1000) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(30_000)
            now = System.currentTimeMillis() / 1000
        }
    }
    return now
}

@Composable
fun Card(modifier: Modifier = Modifier, onClick: (() -> Unit)? = null, content: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(Colors.panel)
            .then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)
            .padding(14.dp),
        content = content,
    )
}

@Composable
fun Heading(text: String, color: Color = Colors.dim) {
    Text(
        text,
        Modifier.padding(top = 14.dp, bottom = 4.dp),
        color = color,
        fontSize = 13.sp,
        fontWeight = FontWeight.SemiBold,
    )
}

@Composable
fun Dim(text: String, modifier: Modifier = Modifier, lines: Int = 1) {
    if (text.isNotEmpty()) {
        Text(text, modifier, color = Colors.dim, fontSize = 13.sp, maxLines = lines, overflow = TextOverflow.Ellipsis)
    }
}

/** What a list shows when it is empty. */
@Composable
fun Nothing(text: String) {
    Box(Modifier.fillMaxSize().padding(40.dp), Alignment.Center) {
        Text(text, color = Colors.dim, textAlign = TextAlign.Center)
    }
}

/** A small rounded button that is on or off. */
@Composable
fun Pill(text: String, on: Boolean, modifier: Modifier = Modifier, onClick: () -> Unit) {
    Text(
        text,
        modifier
            .clip(RoundedCornerShape(50))
            .background(if (on) Colors.accent else Colors.raised)
            .clickable(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 8.dp),
        color = if (on) Colors.background else Colors.text,
        fontSize = 13.sp,
        fontWeight = FontWeight.Medium,
    )
}

@Composable
fun Pills(names: List<String>, at: Int, onPick: (Int) -> Unit) {
    Row(Modifier.padding(vertical = 8.dp), Arrangement.spacedBy(8.dp)) {
        names.forEachIndexed { i, n -> Pill(n, i == at) { onPick(i) } }
    }
}

/** The address of a flag that is in the app. */
fun flag(code: String): String = "file:///android_asset/flags/$code.svg"

/** A club's badge or a nation's flag, or its three letters. */
@Composable
fun Badge(address: String, club: Club, size: Dp = 26.dp) {
    val picture = club.flag?.let(::flag) ?: club.badge?.let { "$address/api/images/$it" }
    Box(Modifier.size(size), Alignment.Center) {
        if (picture != null) {
            AsyncImage(picture, null, Modifier.fillMaxSize(), contentScale = ContentScale.Fit)
        } else {
            Text(club.code, color = Colors.dim, fontSize = 9.sp, fontWeight = FontWeight.Bold)
        }
    }
}
