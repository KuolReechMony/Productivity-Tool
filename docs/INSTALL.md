# Install, back up, update and uninstall

Everything is on the [releases page](https://github.com/KuolReechMony/Productivity-Tool/releases/latest):

| File | For |
|---|---|
| `idazmahai-linux-x86_64.tar.gz`, `idazmahai-windows-x86_64.zip` | the desktop app, which works on its own |
| `idazmahai-server-linux-x86_64.tar.gz`, `idazmahai-server-windows-x86_64.zip` | the server, only needed for the phone ([how to host it](https://github.com/KuolReechMony/Productivity-Tool/blob/main/docs/SERVER.md)) |
| `idazmahai-android.apk` | the phone app, which needs the server |
| `SHA256SUMS` | checksums, to see that a download is whole |

If you already have Idazmahai, go to **Before every update: back up** first.

## Install the desktop app

### Linux

It needs a Vulkan driver and glibc 2.39 or newer (Fedora 40, Ubuntu 24.04).

```sh
cd ~/Downloads
curl -LO https://github.com/KuolReechMony/Productivity-Tool/releases/latest/download/idazmahai-linux-x86_64.tar.gz
curl -LO https://github.com/KuolReechMony/Productivity-Tool/releases/latest/download/SHA256SUMS
sha256sum -c --ignore-missing SHA256SUMS
tar xzf idazmahai-linux-x86_64.tar.gz
sh idazmahai/install.sh
```

This installs it for your own user, without root, and adds it to the app menu. The program is `~/.local/bin/idazmahai`. If the commands below say *command not found*, use that whole path.

### Windows 10 or 11

In PowerShell:

```powershell
cd ~\Downloads
$url = "https://github.com/KuolReechMony/Productivity-Tool/releases/latest/download"
curl.exe -LO "$url/idazmahai-windows-x86_64.zip"
curl.exe -LO "$url/SHA256SUMS"
(Get-FileHash idazmahai-windows-x86_64.zip).Hash; Select-String windows-x86_64 SHA256SUMS
Expand-Archive idazmahai-windows-x86_64.zip "$env:LOCALAPPDATA\Programs" -Force
$app = "$env:LOCALAPPDATA\Programs\idazmahai"
$s = (New-Object -ComObject WScript.Shell).CreateShortcut("$([Environment]::GetFolderPath('Programs'))\Idazmahai.lnk")
$s.TargetPath = "$app\idazmahai.exe"; $s.WorkingDirectory = $app; $s.Save()
```

The fifth line prints the checksum of the download and then the ones to compare it with; capitals don't matter. The last three add Idazmahai to the Start menu. The app isn't signed, so Windows may show *Windows protected your PC* the first time: choose **More info › Run anyway**.

### First start

You choose a username and a password of at least 8 characters. The app then shows a 24-word recovery key **once**. Write it down: without it a forgotten password can't be reset, unless two-factor is on and you kept a recovery code.

To try the app without touching your own data, start it with `--data-dir` and an empty folder.

## Before every update: back up

The first start of a new version may upgrade the database. That can't be undone, and an older version can't open an upgraded database. So make the copy **before** you start the new version, for which even `idazmahai doctor` and `idazmahai backup` count.

1. Close Idazmahai.
2. Copy the data and the settings to a new folder.

Linux:

```sh
b=~/idazmahai-backup-$(date +%F-%H%M)
mkdir "$b"
cp -a ~/.local/share/idazmahai "$b/data"
cp -a ~/.config/idazmahai "$b/settings"    # "No such file" is fine: nothing was changed from the default
ls "$b/data"                               # must list idazmahai.db
```

Windows, in PowerShell:

```powershell
$b = "$HOME\idazmahai-backup-$(Get-Date -Format yyyy-MM-dd-HHmm)"
Copy-Item "$env:APPDATA\idazmahai" $b -Recurse
dir "$b\data"                              # must list idazmahai.db
```

If you moved the data folder, with `[data] dir` in `config.toml` or with `IDAZMAHAI_DATA_DIR`, copy that folder instead. `idazmahai doctor` says where it is; run it with the version you have now.

The copy opens with the password you have now. Task titles, notes and amounts in it aren't encrypted, so keep it somewhere private, and best on another disk too.

### Backups in between

**App settings** (press `g`, then `,`) **› Data and backups › Back up now**, or `idazmahai backup` (on Windows `idazmahai.exe backup` in the app's folder), saves the whole database in `backups` in the data folder, also while the app is open. The newest 14 are kept. The app doesn't make them by itself, they don't include your settings, and they are on the same disk as your data, so they don't replace the copy above.

## Update the desktop app

If you use the server, update it at the same time, as the two may only understand each other in the same version.

1. Back up, as above.
2. Close the app and repeat the install steps for your system. The new program replaces the old one; your data and settings stay.
3. Start it and log in. `idazmahai --version` says which version you have.

`idazmahai doctor` checks the database. After *integrity* and *foreign keys* it should say *ok*.

## Go back to a backup

Close the app first. To go back to an older version too, install that one from the [list of releases](https://github.com/KuolReechMony/Productivity-Tool/releases) before you start the app again.

**From the copy you made before an update.** Linux, with the name of your copy in the first line:

```sh
b=~/idazmahai-backup-2026-12-30-0900
mv ~/.local/share/idazmahai ~/idazmahai-replaced
cp -a "$b/data" ~/.local/share/idazmahai
mkdir -p ~/.config/idazmahai && cp -a "$b/settings/." ~/.config/idazmahai/
```

Windows:

```powershell
$b = "$HOME\idazmahai-backup-2026-12-30-0900"
Move-Item "$env:APPDATA\idazmahai" "$HOME\idazmahai-replaced"
Copy-Item $b "$env:APPDATA\idazmahai" -Recurse
```

**From a file in `backups`.** In the data folder, move `idazmahai.db`, `idazmahai.db-wal` and `idazmahai.db-shm` somewhere else (the last two may not be there). Then copy the backup, such as `backups/idazmahai-2026-12-30_090000.db`, to `idazmahai.db`. Don't leave the old `-wal` file next to it: it belongs to the other database.

Once everything is there again, delete `idazmahai-replaced`.

To move to another computer, make the copy on the old one, install the app on the new one, and put the copy in place there the same way.

## The phone app

It needs Android 9 or newer and [a server](https://github.com/KuolReechMony/Productivity-Tool/blob/main/docs/SERVER.md) that is running.

- **Install:** open the releases page on the phone, download `idazmahai-android.apk` and open it. Android asks once whether the browser may install apps. Then log in with the server's address and password.
- **Update:** open the new `idazmahai-android.apk`. If Android says it *conflicts with an existing package* or that the app wasn't installed, the two are signed with different keys: uninstall the old app, install the new one and log in again. That is needed for every update until the builds have [a signing key of their own](https://github.com/KuolReechMony/Productivity-Tool/blob/main/docs/SERVER.md#signing-the-android-app).
- **Back up:** nothing to do, as everything it shows is on the server.
- **Uninstall:** as any other app. Widgets go with it and have to be placed again.

## Uninstall the desktop app

If you use the server, first disconnect in **Me › Integrations › Idazmahai server**. Close the app, then:

- **Linux:** `idazmahai uninstall`, or `uninstall.sh` in the unpacked folder.
- **Windows:** run `uninstall.cmd` in `%LOCALAPPDATA%\Programs\idazmahai`, or wherever you unpacked the app. Then delete *Idazmahai* from the Start menu (right-click › **Open file location**).

It asks whether to keep or delete your settings, and then your data. Enter keeps them, and nothing is removed until you confirm at the end. **Your data includes its `backups` folder**, so make a copy first if you may want it back. Only files the app made are deleted. If you kept your data, installing the app again brings it back.

The server and the phone app are separate: [removing the server](https://github.com/KuolReechMony/Productivity-Tool/blob/main/docs/SERVER.md#8-uninstall).

## Where everything is

| | Linux | Windows |
|---|---|---|
| Program | `~/.local/bin/idazmahai` | the folder you unpacked it in |
| Data: `idazmahai.db`, `backups` | `~/.local/share/idazmahai` | `%APPDATA%\idazmahai\data` |
| Settings: `config.toml` | `~/.config/idazmahai` | `%APPDATA%\idazmahai\config` |
| The server's folder | `~/.local/share/idazmahai-server` | `%APPDATA%\idazmahai-server\data` |
