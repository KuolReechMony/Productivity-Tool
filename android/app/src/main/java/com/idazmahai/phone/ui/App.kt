package com.idazmahai.phone.ui

import android.Manifest
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.OutlinedSecureTextField
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.idazmahai.phone.Account
import com.idazmahai.phone.Notifier
import com.idazmahai.phone.Phone
import com.idazmahai.phone.R
import com.idazmahai.phone.Server
import java.io.IOException
import java.text.DateFormat
import java.util.Date
import kotlinx.coroutines.launch

private val TABS = listOf(
    "Due" to R.drawable.ic_bell,
    "Sport" to R.drawable.ic_trophy,
    "Weather" to R.drawable.ic_sun,
    "Films" to R.drawable.ic_film,
)

@Composable
fun App(account: Account, tab: Int, onTab: (Int) -> Unit) {
    val server by account.server.collectAsState()
    val s = server
    if (s == null) Login(account) else Main(account, s, tab, onTab)
}

@Composable
private fun Login(account: Account) {
    var address by rememberSaveable { mutableStateOf(account.address) }
    // Not kept when Android closes the app, unlike the address.
    val password = remember { TextFieldState() }
    var problem by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    Column(
        Modifier.fillMaxSize().safeDrawingPadding().imePadding().verticalScroll(rememberScrollState()).padding(24.dp),
        Arrangement.spacedBy(14.dp, Alignment.CenterVertically),
    ) {
        Text("Idazmahai", fontSize = 28.sp, fontWeight = FontWeight.SemiBold)
        Text("Log in to your server, the same one the desktop app is connected to.", color = Colors.dim)
        val plain = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Uri)
        OutlinedTextField(
            address, { address = it; problem = null }, Modifier.fillMaxWidth(),
            label = { Text("Address") }, placeholder = { Text("home.example.com") },
            singleLine = true, keyboardOptions = plain,
        )
        OutlinedSecureTextField(password, Modifier.fillMaxWidth(), label = { Text("Password") })
        problem?.let { Text(it, color = Colors.bad) }
        Button(
            {
                val at = Server.address(address)
                if (at == null) {
                    problem = "That isn't an address, like home.example.com. It has to be https."
                    return@Button
                }
                busy = true
                scope.launch {
                    problem = try {
                        account.login(at, password.text.toString())
                        null
                    } catch (e: IOException) {
                        e.message ?: "No connection to the server"
                    }
                    busy = false
                }
            },
            Modifier.fillMaxWidth(),
            enabled = !busy && address.isNotBlank() && password.text.isNotEmpty(),
        ) { Text(if (busy) "Logging in…" else "Log in") }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Main(account: Account, server: Server, tab: Int, onTab: (Int) -> Unit) {
    val phone by account.phone.collectAsState()
    val trouble by account.trouble.collectAsState()
    var refreshing by remember { mutableStateOf(false) }
    var about by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    AskToNotify()
    Scaffold(
        containerColor = Colors.background,
        bottomBar = {
            NavigationBar(containerColor = Colors.panel) {
                TABS.forEachIndexed { i, (name, icon) ->
                    NavigationBarItem(
                        tab == i, { onTab(i) }, { Icon(painterResource(icon), null, Modifier.size(22.dp)) },
                        label = { Text(name) },
                    )
                }
            }
        },
    ) { bars ->
        PullToRefreshBox(
            refreshing,
            {
                refreshing = true
                scope.launch {
                    account.refresh()
                    refreshing = false
                }
            },
            Modifier.fillMaxSize().padding(bars),
        ) {
            Column(Modifier.fillMaxSize().padding(horizontal = 14.dp)) {
                Row(Modifier.fillMaxWidth().height(48.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(TABS[tab].first, fontSize = 22.sp, fontWeight = FontWeight.SemiBold)
                    Spacer(Modifier.weight(1f))
                    TextButton({ about = true }) { Text("Account", color = Colors.dim) }
                }
                trouble?.let { Text("$it · as of ${asOf(account)}", color = Colors.warn, fontSize = 12.sp) }
                val p = phone
                if (p == null) {
                    // A list, so that pulling it down works.
                    LazyColumn(Modifier.fillMaxSize()) {
                        item { Nothing(trouble ?: "Connect the desktop app to the server, so that there is something to show.") }
                    }
                } else {
                    Box(Modifier.weight(1f)) { Tab(tab, account, server, p) }
                }
            }
        }
    }
    if (about) About(account, server, phone) { about = false }
}

@Composable
private fun Tab(tab: Int, account: Account, server: Server, p: Phone) = when (tab) {
    0 -> DueScreen(p)
    1 -> SportScreen(p, server.address)
    2 -> WeatherScreen(p)
    else -> FilmScreen(p, account, server)
}

private fun asOf(account: Account): String =
    if (account.updated == 0L) "never" else DateFormat.getDateTimeInstance(DateFormat.SHORT, DateFormat.SHORT).format(Date(account.updated))

@Composable
private fun AskToNotify() {
    val context = LocalContext.current
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    LaunchedEffect(Unit) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && !Notifier.allowed(context)) {
            ask.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }
}

@Composable
private fun About(account: Account, server: Server, phone: Phone?, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text("Account") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(8.dp)) {
                Text(server.address)
                Dim("Updated ${asOf(account)}")
                val how = when {
                    !Notifier.allowed(context) -> "Notifications are off: allow them in Android's settings."
                    account.push != null -> "Alerts come at once."
                    else -> "Alerts come within a quarter of an hour, or at once while the app is open."
                }
                Dim(how, lines = 3)
                Heading("Where the data comes from")
                phone?.credits.orEmpty().forEach { Dim(it, lines = 3) }
            }
        },
        confirmButton = { TextButton(onClose) { Text("Close") } },
        dismissButton = {
            TextButton({
                onClose()
                scope.launch { account.logout() }
            }) { Text("Log out", color = Colors.bad) }
        },
    )
}
