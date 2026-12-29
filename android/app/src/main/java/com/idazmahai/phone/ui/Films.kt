package com.idazmahai.phone.ui

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.net.toUri
import coil3.compose.AsyncImage
import com.idazmahai.phone.Account
import com.idazmahai.phone.Film
import com.idazmahai.phone.FilmChange
import com.idazmahai.phone.Hit
import com.idazmahai.phone.Phone
import com.idazmahai.phone.Season
import com.idazmahai.phone.Server
import com.idazmahai.phone.newId
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private val STATES = listOf("All", "Watching", "To watch", "Watched")

/** Sends a change and says so if it didn't work. */
private fun CoroutineScope.send(context: Context, account: Account, c: FilmChange) = launch {
    account.change(c)?.let { Toast.makeText(context, it, Toast.LENGTH_LONG).show() }
}

@Composable
fun FilmScreen(p: Phone, account: Account, server: Server) {
    var state by rememberSaveable { mutableIntStateOf(0) }
    var open by rememberSaveable { mutableStateOf<String?>(null) }
    var adding by rememberSaveable { mutableStateOf(false) }
    val films = p.films.filter { state == 0 || it.state == STATES[state] }
    Column(Modifier.fillMaxSize()) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.weight(1f)) { Pills(STATES, state) { state = it } }
            if (p.filmSearch) Pill("+", true) { adding = true }
        }
        LazyColumn(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (films.isEmpty()) {
                item { Nothing(if (p.films.isEmpty()) "No films or series yet." else "None of these.") }
            }
            items(films, { it.id }) { f -> FilmRow(f, server.address) { open = f.id } }
            item { Box(Modifier.height(12.dp)) }
        }
    }
    p.films.find { it.id == open }?.let { f -> FilmSheet(p, f, account, server) { open = null } }
    if (adding) AddDialog(p, account, server) { adding = false }
}

@Composable
private fun Poster(f: Film, address: String, width: Int) {
    Box(
        Modifier.width(width.dp).aspectRatio(2f / 3f).clip(RoundedCornerShape(8.dp)).background(Colors.raised),
        Alignment.Center,
    ) {
        if (f.poster != null) {
            AsyncImage("$address/api/images/${f.poster}", null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
        } else {
            Text(f.title.take(1), color = Colors.dim, fontSize = 22.sp)
        }
    }
}

private fun about(f: Film) =
    listOfNotNull(f.year?.toString(), f.length?.let { if (f.series) "$it an episode" else it }).joinToString(" · ")

@Composable
private fun FilmRow(f: Film, address: String, onClick: () -> Unit) {
    Card(onClick = onClick) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Poster(f, address, 52)
            Column(Modifier.padding(start = 12.dp).weight(1f)) {
                Text(f.title, fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Dim(about(f))
                Dim(f.progress, lines = 2)
            }
            val color = when (f.state) {
                "Watched" -> Colors.good
                "Watching" -> Colors.warn
                else -> Colors.dim
            }
            Text(f.state, color = color, fontSize = 13.sp)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun FilmSheet(p: Phone, f: Film, account: Account, server: Server, onClose: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var rating by remember { mutableStateOf(false) }
    // The season whose episodes are being picked.
    var season by rememberSaveable { mutableStateOf<Int?>(null) }
    ModalBottomSheet(onClose, sheetState = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded)), containerColor = Colors.panel) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).padding(bottom = 28.dp),
            Arrangement.spacedBy(10.dp),
        ) {
            Row {
                Poster(f, server.address, 110)
                Column(Modifier.padding(start = 16.dp), Arrangement.spacedBy(4.dp)) {
                    Text(f.title, fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
                    Dim(about(f))
                    Dim(f.genres.joinToString(", "), lines = 3)
                    f.imdbRating?.let { Dim("IMDb $it") }
                    f.rating?.let { Text("You: $it/10", fontSize = 13.sp) }
                    f.watchedOn.lastOrNull()?.let { Dim("Watched $it") }
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Pill("Trailer", false) { link(context, f.trailer) }
                Pill(if (f.series) "Watched all of it" else "Watched it", true) { rating = true }
                if (f.watchedOn.isNotEmpty()) {
                    Pill("Undo", false) { scope.send(context, account, FilmChange.Unwatched(f.id)) }
                }
            }
            for (s in f.seasons) {
                SeasonRow(s, season == s.number, { season = if (season == s.number) null else s.number }) { watched ->
                    scope.send(context, account, FilmChange.Episodes(f.id, s.number, watched))
                }
            }
        }
    }
    if (rating) {
        RatingDialog(f.title, { rating = false }) { stars ->
            rating = false
            scope.send(context, account, FilmChange.Watched(f.id, p.today().toString(), stars))
        }
    }
}

/** A season: how much of it was watched, or, once opened, a circle for each episode. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SeasonRow(s: Season, open: Boolean, onOpen: () -> Unit, onSave: (List<Int>) -> Unit) {
    // What is picked here, until the server says the same.
    var picked by remember(s) { mutableStateOf(s.watched.toSet()) }
    fun close() {
        if (picked != s.watched.toSet()) onSave(picked.sorted())
        onOpen()
    }
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(Colors.background).padding(12.dp)) {
        Row(Modifier.fillMaxWidth().clickable { close() }, verticalAlignment = Alignment.CenterVertically) {
            Text("Season ${s.number}", Modifier.weight(1f))
            val all = picked.size >= s.episodes
            Text("${picked.size}/${s.episodes}", color = if (all) Colors.good else Colors.dim)
        }
        if (!open) return@Column
        FlowRow(
            Modifier.padding(top = 10.dp), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(8.dp),
        ) {
            for (n in 1..s.episodes) {
                val on = n in picked
                Box(
                    Modifier.size(42.dp).clip(CircleShape).background(if (on) Colors.good else Colors.raised)
                        .clickable { picked = if (on) picked - n else picked + n },
                    Alignment.Center,
                ) { Text("$n", color = if (on) Colors.background else Colors.text, fontSize = 14.sp) }
            }
        }
        Row(Modifier.padding(top = 10.dp), Arrangement.spacedBy(8.dp)) {
            Pill("All", false) { picked = (1..s.episodes).toSet() }
            Pill("None", false) { picked = emptySet() }
            Pill("Done", true) { close() }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RatingDialog(title: String, onClose: () -> Unit, onPick: (Int?) -> Unit) {
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text("How was $title?") },
        text = {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                for (n in 1..10) {
                    Box(
                        Modifier.size(42.dp).clip(CircleShape).background(Colors.raised).clickable { onPick(n) },
                        Alignment.Center,
                    ) { Text("$n") }
                }
            }
        },
        confirmButton = { TextButton({ onPick(null) }) { Text("Without a rating") } },
        dismissButton = { TextButton(onClose) { Text("Cancel") } },
    )
}

@Composable
private fun AddDialog(p: Phone, account: Account, server: Server, onClose: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var title by rememberSaveable { mutableStateOf("") }
    var hits by remember { mutableStateOf<List<Hit>?>(null) }
    var problem by remember { mutableStateOf<String?>(null) }
    fun search() {
        problem = null
        scope.launch {
            try {
                hits = withContext(Dispatchers.IO) { server.search(title.trim()) }
            } catch (e: IOException) {
                problem = e.message
            }
        }
    }
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text("Add a film or series") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    title, { title = it }, label = { Text("Title") }, singleLine = true,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(onSearch = { if (title.isNotBlank()) search() }),
                )
                problem?.let { Text(it, color = Colors.bad) }
                if (hits?.isEmpty() == true) Dim("Nothing found.")
                LazyColumn(Modifier.height(300.dp)) {
                    items(hits.orEmpty(), { it.imdb }) { h ->
                        val have = p.films.any { it.imdb == h.imdb }
                        Column(
                            Modifier.fillMaxWidth().clickable(!have) {
                                scope.send(context, account, FilmChange.Add(newId(), h.imdb)).invokeOnCompletion { onClose() }
                            }.padding(vertical = 8.dp),
                        ) {
                            Text(h.title, color = if (have) Colors.dim else Colors.text)
                            Dim(listOf(h.year, if (h.series) "Series" else "Film", if (have) "on your list" else "")
                                .filter { it.isNotEmpty() }.joinToString(" · "))
                        }
                    }
                }
            }
        },
        confirmButton = { TextButton({ search() }, enabled = title.isNotBlank()) { Text("Search") } },
        dismissButton = { TextButton(onClose) { Text("Close") } },
    )
}

private fun link(context: Context, url: String) {
    if (!url.startsWith("https://")) return
    try {
        context.startActivity(Intent(Intent.ACTION_VIEW, url.toUri()))
    } catch (_: ActivityNotFoundException) {
        Toast.makeText(context, "No app opens links", Toast.LENGTH_LONG).show()
    }
}
