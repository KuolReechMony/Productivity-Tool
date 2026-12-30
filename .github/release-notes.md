**Before you open this for the first time, copy your data.** The first launch upgrades the
database, and that can't be undone: older versions, the terminal app included, can't open it
afterwards. Close the app first, then copy these whole folders somewhere safe:

| | Data | Settings |
|---|---|---|
| Linux | `~/.local/share/idazmahai/` | `~/.config/idazmahai/` |
| Windows | `%APPDATA%\idazmahai\data\` | `%APPDATA%\idazmahai\config\` |

If you moved the data folder in `config.toml` or with `IDAZMAHAI_DATA_DIR`, copy that one. Copy
the folders yourself; don't rely on backups made by the terminal app. To go back, put both copies
in place and open the version you had.

To try the app without touching your data, start it with `--data-dir` and an empty folder.

- **Linux:** unpack `idazmahai-linux-x86_64.tar.gz` and run `idazmahai`, or `install.sh` to
  put it in the app menu with its icon. It needs a Vulkan driver and glibc 2.39 or newer (Fedora 40, Ubuntu 24.04).
- **Windows:** unpack `idazmahai-windows-x86_64.zip` and run `idazmahai.exe`. It isn't signed, so
  Windows may ask before it opens.
- **To uninstall:** close the app, then run `idazmahai uninstall` on Linux (or `uninstall.sh` in the
  unpacked folder), or `uninstall.cmd` on Windows. It asks whether to keep or delete your settings
  and your data, each on its own, and removes nothing until you confirm.
- **Android** (9 or newer): open `idazmahai-android.apk` on the phone. It needs the server.
- **Server**, for a computer that is always on: `idazmahai-server-…`. `SERVER.md` in it says how to
  set up the server, the Cloudflare Tunnel and the phone.
