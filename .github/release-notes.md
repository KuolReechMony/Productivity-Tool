**Already have Idazmahai? Copy your data before you start this version:** see *Before every update: back up* below. If yours is older than 0.4.0, the first start upgrades the database, which can't be undone. From 0.4.0 the database stays as it is, but make the copy all the same.

## New since 0.4.0

- **Uninstaller** for the desktop app, on Linux and Windows. It asks whether to keep or delete your settings and your data, each on its own.
- **Security fix** on Linux: the library that talks to the desktop, for notifications for example, let another program on the same computer cut that connection or use up the app's memory ([RUSTSEC-2026-0740](https://rustsec.org/advisories/RUSTSEC-2026-0740)). 0.4.0 has that flaw, so update both the desktop app and the server.
- **Instructions** for all of it, here and in the downloads: installing, hosting the server, backing up, updating, going back and uninstalling.

## Good to know

- If you have the phone app from 0.4.0, uninstall it before you install this one: the builds don't have a lasting signing key yet. Nothing is lost.
- Not tried yet: the phone app on a real phone, alerts through Firebase, live feeds through the server, and a real Cloudflare Tunnel.
