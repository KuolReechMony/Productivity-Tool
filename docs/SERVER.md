# The server and the phone

The server runs on a computer that is always on. The desktop app sends it what is in Notifications and in the calendar, and the keys for the feeds. The server then fetches soccer, F1, films and weather once for everyone, keeps what it fetched, and sends alerts to the phone, to the desktop app and to its own screen.

```text
laptop: desktop app ──┐
                      ├── https://home.example.com ── Cloudflare Tunnel ── server on 127.0.0.1:8787
phone: Android app ───┘
```

The desktop app keeps everything and works without the server; while the server can't be reached it fetches the feeds itself. Notes, amounts, contacts and wikis are never sent: of a transaction the server only gets the title, the date and the location.

## 1. Start the server

Unpack `idazmahai-server-…` from the [releases](https://github.com/KuolReechMony/Productivity-Tool/releases/latest) on the computer that is always on.

Linux, as your own user (not root):

```sh
install -Dm755 idazmahai-server ~/.local/bin/idazmahai-server
~/.local/bin/idazmahai-server set-password
install -Dm644 idazmahai-server.service ~/.config/systemd/user/idazmahai-server.service
systemctl --user enable --now idazmahai-server
sudo loginctl enable-linger "$USER"      # also runs while nobody is logged in
journalctl --user -u idazmahai-server    # what it says
```

Windows, in PowerShell: this sets the password and starts the server, minimised, whenever you log in.

```powershell
$dir = "$env:LOCALAPPDATA\Programs\idazmahai-server"
mkdir $dir; copy idazmahai-server.exe $dir
& "$dir\idazmahai-server.exe" set-password
$s = (New-Object -ComObject WScript.Shell).CreateShortcut("$([Environment]::GetFolderPath('Startup'))\Idazmahai server.lnk")
$s.TargetPath = "$dir\idazmahai-server.exe"; $s.WindowStyle = 7; $s.Save()
start $s.FullName
```

The password needs at least 12 characters. It is asked for once on each device, which then has a login of its own. Setting a new password logs every device out, so do that if a phone is lost. After wrong passwords the server makes everyone wait before the next try.

The server prints its folder when it starts. Everything it keeps is there, the feed keys encrypted with the file `key` next to them, so treat the folder like a password. `idazmahai-server --help` lists the options, such as `--quiet` for no alerts on that computer's own screen.

## 2. Cloudflare Tunnel

You need a domain that is on Cloudflare. From Cloudflare's [guide](https://developers.cloudflare.com/tunnel/get-started/):

1. In the dashboard, open **Networking › Tunnels**, select **Create Tunnel** and name it.
2. Choose the server's system and run the commands it shows there. They install `cloudflared` as a service. The tunnel then says *Healthy*.
3. In the tunnel, under **Routes**: **Add route › Published application**. Pick a subdomain, such as `home`, and enter `http://localhost:8787` as the service URL.

Open `https://home.example.com/api/alerts` to check it: the answer is *log in again*. No port has to be opened in the router, and the server itself only listens on its own computer. Don't put a Cloudflare Access login page in front of it, since the apps can't fill that in.

## 3. The desktop app

**Me › Integrations › Idazmahai server › Connect**: the address (`https://home.example.com`) and the password. From then on the server has the feed keys that are saved here, and gets a new one when you change it.

Trailers need a free [TMDB](https://www.themoviedb.org/settings/api) key, saved in the same place.

## 4. The phone

Download `idazmahai-android.apk` from the releases on the phone and open it. Android asks once whether the browser may install apps. Log in with the same address and password, and allow notifications.

- **Due** has what Notifications has, as a list or a calendar. It can't be changed there.
- **Films**: episodes and films can be marked as watched. The desktop app takes that over the next time it is open.
- **Widgets**: hold an empty place on the home screen, then **Widgets › Idazmahai**. *Calendar* shows the next two weeks, *Soccer and F1* the next matches and races.

### Alerts at once, with Firebase

Without this the phone looks for alerts every 15 minutes or so, which is the shortest interval Android allows, and later while it sleeps. With it the server wakes the phone. Google only learns that there is an alert, not what it says.

1. Make a project in the [Firebase console](https://console.firebase.google.com). It is free, and Analytics isn't needed.
2. Add an Android app with the package name `com.idazmahai.phone` and download `google-services.json`.
3. **Settings › Service accounts › Generate New Private Key** downloads another file. Rename it to `firebase-service-account.json`.
4. Put both in the server's folder and restart the server. It says *Alerts reach the phone through Firebase*. The phone finds out by itself the next time it is opened.

Never put these files in the repository.

On a Samsung, also set **Settings › Apps › Idazmahai › Battery** to *Unrestricted*, or the phone may put the app to sleep when you haven't opened it for some days.

## 5. Back up the server

The server's folder is `~/.local/share/idazmahai-server` on Linux and `%APPDATA%\idazmahai-server\data` on Windows; the server prints it when it starts. It holds the password, the logins of your devices, the feed keys, the Firebase files, what the feeds fetched and the films marked on the phone that the desktop app hasn't taken over yet. Your own records are in the desktop app, so back that up as well.

Stop the server and copy the whole folder. Linux:

```sh
systemctl --user stop idazmahai-server
cp -a ~/.local/share/idazmahai-server ~/idazmahai-server-backup-$(date +%F-%H%M)
systemctl --user start idazmahai-server
```

Windows, in PowerShell:

```powershell
Stop-Process -Name idazmahai-server; Start-Sleep 2
Copy-Item "$env:APPDATA\idazmahai-server" "$HOME\idazmahai-server-backup-$(Get-Date -Format yyyy-MM-dd-HHmm)" -Recurse
start "$([Environment]::GetFolderPath('Startup'))\Idazmahai server.lnk"
```

Whoever has the copy can read the feed keys and what the desktop app sent, so keep it as safe as a password.

## 6. Update the server

Back up first, because a new version may upgrade the server's database and an older one can't open it then. Update the desktop app at the same time: [back that up](https://github.com/KuolReechMony/Productivity-Tool/blob/main/docs/INSTALL.md) before you start the new version.

Unpack the new `idazmahai-server-…` and go to its folder. Linux:

```sh
systemctl --user stop idazmahai-server
install -Dm755 idazmahai-server ~/.local/bin/idazmahai-server
systemctl --user start idazmahai-server
~/.local/bin/idazmahai-server --version
```

Windows, in PowerShell:

```powershell
Stop-Process -Name idazmahai-server; Start-Sleep 2
copy idazmahai-server.exe "$env:LOCALAPPDATA\Programs\idazmahai-server"
start "$([Environment]::GetFolderPath('Startup'))\Idazmahai server.lnk"
```

The password and the logins stay. The tunnel doesn't change either; Cloudflare says how to [update cloudflared](https://developers.cloudflare.com/tunnel/guides/update-cloudflared/).

## 7. Go back, or move to another computer

To go back, stop the server, rename its folder, put the copy in its place, install the older version as in step 6 and start it. Then disconnect and connect the desktop app, and log out and in on the phone: both remember alerts and changes that the older copy doesn't know.

To move, stop the old server for good and copy its folder. Install the server on the new computer without starting it, put the copy in place there and start it. Then set up the tunnel on the new computer with the same address. The devices stay logged in.

Without a copy, set the server up again from step 1, connect the desktop app again and log in on the phone again. The desktop app then sends everything once more.

## 8. Uninstall

Disconnect in the desktop app first, in **Me › Integrations › Idazmahai server**; it then fetches the feeds itself again. Uninstall the phone app, which can't do anything without a server.

Linux:

```sh
systemctl --user disable --now idazmahai-server
rm ~/.config/systemd/user/idazmahai-server.service ~/.local/bin/idazmahai-server
systemctl --user daemon-reload
sudo loginctl disable-linger "$USER"     # unless something else of yours needs it
```

Windows, in PowerShell:

```powershell
Stop-Process -Name idazmahai-server; Start-Sleep 2
del "$([Environment]::GetFolderPath('Startup'))\Idazmahai server.lnk"
Remove-Item "$env:LOCALAPPDATA\Programs\idazmahai-server" -Recurse
```

The server's folder is still there, so that you can install it again. To delete it too, which can't be undone: `rm -r ~/.local/share/idazmahai-server` on Linux, `Remove-Item "$env:APPDATA\idazmahai-server" -Recurse` on Windows.

Then remove the tunnel: run `sudo cloudflared service uninstall` (on Windows `cloudflared.exe service uninstall` as administrator), and delete the tunnel and its route in the Cloudflare dashboard. Leave `cloudflared` alone if it serves something else too. If you made a Firebase project for the alerts, delete it in its console.

## Signing the Android app

Android only installs an update that is signed with the same key as the version it replaces. Without a key of your own each build is signed with a throwaway one: to update, uninstall the app first and log in again (nothing is lost, as everything is on the server). To make updates install normally, make a key once and keep a copy somewhere safe:

```sh
keytool -genkeypair -keystore idazmahai.jks -alias idazmahai -keyalg RSA -keysize 4096 -validity 20000
base64 -w0 idazmahai.jks
```

Then add these under the repository's **Settings › Secrets and variables › Actions**: `ANDROID_KEYSTORE_BASE64` (what the second command printed), `ANDROID_KEYSTORE_PASSWORD` and `ANDROID_KEY_ALIAS` (`idazmahai`).
