<p align="center">
  <img src="docs/icon.png" width="96" alt="Icon">
</p>

<h1 align="center">Exchange-Monitor</h1>

<p align="center">
  Shows <b>live</b> who is connected to your Exchange server via <b>Outlook, OWA, mobile devices or EWS</b> –<br>
  with user, IP address, computer name, country and alerts on suspicious sign-ins.
</p>

<p align="center">
  <a href="README.de.md">Deutsch</a> · <b>English</b>
</p>

<p align="center">
  <img src="docs/screenshots/en/hauptansicht.png" alt="Main view of Exchange-Monitor" width="900">
</p>

<p align="center">
  <img src="docs/demo.gif" alt="Quick tour: tile filter, mailbox search, detail view, failed sign-ins, SMTP, settings" width="900"><br>
  <sub>Quick tour: tile as filter, search by mailbox, detail view, failed sign-ins, SMTP submission, settings</sub>
</p>

---

## Features

* **Live view of all connections** – Outlook (MAPI over HTTP), Outlook on the web (OWA) and mobile devices
  (ActiveSync), refreshed every 2 seconds. Active connections are highlighted green, recently active ones orange.
* **User, IP, computer, country** – internal IPs are resolved to computer names via DNS,
  external IPs are mapped to a country offline.
* **Client details** – Outlook version, cached or online mode, browser or device type (iPhone, Samsung …).
* **Alerts on anomalies**
  * sign-in from a country that is not on the allowed list
  * many failed sign-ins on one account or from one IP (e.g. password spraying)
  * one user with many different IP addresses
  * adjustable thresholds, exceptions for known users and IPs/networks, alerts can be acknowledged
  * the taskbar flashes on a new alert while the window is in the background
* **"Failed sign-ins" tab** – all failed attempts of the last 24 h per user and IP, with country and note.
* **EWS access** – Outlook for Mac, Apple Mail, programs and scripts using Exchange Web Services, with the target
  mailbox. Office's background access on Windows is filtered out; access by scripts (curl, PowerShell, Python …)
  raises an alert.
* **Opened mailboxes** – shows which other mailboxes someone has opened in Outlook (shared, linked, room
  mailboxes, archives). Searching for a mailbox name shows who is accessing it. Names are read (read-only)
  from Active Directory.
* **Detail view by double-click** – all devices, IPs, times and mailboxes of a user over the last 24 hours.
* **Choose your columns** – right-click a column header to show or hide columns (saved).
* **Sort, search, filter** – click column headers, search by user, IP, computer or mailbox, click the
  "Outlook", "OWA" or "Mobile" tile to show only that type; Exchange's own system access can be hidden.
* **CSV export** of the current view for Excel – protected against formula injection.
* **Allowed countries list** – defaults to DACH + Benelux, fully adjustable.
* **GeoIP built in** – the country database is embedded in the exe. If it is older than 60 days,
  the program downloads a current one into memory only at startup, verifies it and reports the result.
* **"SMTP submission" tab** (tucked away at the bottom of the sidebar) – copiers, scanners and programs that
  submit mail via SMTP as internal senders, with IP, sender, connector, count and sign-in (with account or
  anonymous relay). Source is message tracking – nothing to set up on the server.
* **Once per server** – a second start brings the open window to the front or reports in which session and
  for which user the program is already running.
* **Settings** (gear at the top left) – log folders, appearance, language, alert thresholds, exceptions,
  notification and an overview of all current values.
* **German and English** – the interface follows the Windows display language (German on German Windows,
  English otherwise) or can be fixed in the settings; switching takes effect immediately.
* **Portable** – creates no files next to the exe. Settings (columns, allowed countries, options)
  are stored in `%APPDATA%\Exchange-Monitor`.
* **Runs anywhere** – its own software renderer without GPU, DirectX or OpenGL: works on server VMs and over RDP.
* **Light and dark** – follows the Windows setting (default app mode) or fixed light/dark in the settings.
* **Easy to read** – text with at least 4.5:1 contrast (also on coloured rows), Ctrl+F for search.
* **A single exe**, no installation, no .NET, no service. Changes nothing on the Exchange server.

## Screenshots

| Settings | "Failed sign-ins" tab |
|---|---|
| ![Settings](docs/screenshots/en/einstellungen.png) | ![Failed sign-ins](docs/screenshots/en/fehler.png) |

| User detail view | "SMTP submission" tab (copiers, scanners, programs) |
|---|---|
| ![Details](docs/screenshots/en/details.png) | ![SMTP submission](docs/screenshots/en/smtp.png) |

| Dark appearance |
|---|
| ![Dark](docs/screenshots/en/dunkel.png) |

<sub>Screenshots with made-up demo data (`tools/demo.py`). More screenshots (German interface) in the
[German README](README.de.md).</sub>

## Quick start

1. Copy `exoutlook.exe` (from [Releases](../../releases) or the build under [Actions](../../actions))
   to the Exchange server – into a folder only administrators can write to,
   e.g. `C:\Program Files\exoutlook\`.
2. Double-click it. Windows asks for administrator rights (the Exchange log folders are readable by admins only).
3. Done. The GeoIP database is built in; no file is created in the program folder.

Other log folders, e.g. of a second server:

```
exoutlook.exe --log-dir "\\EXCH02\c$\Program Files\Microsoft\Exchange Server\V15\Logging\RPC Client Access"
```

> Windows SmartScreen may warn on first start because the exe is not code-signed. Each release lists the
> SHA-256 of the exe so you can verify the download.

## Requirements

* Exchange Server 2016, 2019 or Subscription Edition (SE), Windows Server 2016 or later
* Administrator rights on the Exchange server
* for country detection: outbound HTTPS to `download.db-ip.com` (otherwise place the file manually)

## How it works

The monitor reads – read-only – the logs that Exchange writes anyway:

| Log folder (under `%ExchangeInstallPath%Logging`) | Shows |
|---|---|
| `HttpProxy\Mapi` | Outlook (user and real client IP) |
| `MapiHttp\Mailbox` | Outlook version, cached/online mode and opened mailboxes (GUID) |
| `HttpProxy\Ews` | EWS: Outlook for Mac, Apple Mail, programs, scripts and their target mailbox (`AnchorMailbox`) |
| `RPC Client Access` | Outlook version and mode (older Exchange versions) |
| `HttpProxy\Owa` | Outlook on the web |
| `HttpProxy\Eas` | Mobile devices (ActiveSync) |

The program translates mailbox GUIDs with a **read-only LDAP query** to Active Directory
(name, address, type, owner) – using the signed-in account, signed and encrypted, hourly, in memory only.

Since Outlook no longer keeps a permanent connection with MAPI over HTTP, "active" means:
*has talked to the server within the last X minutes* (adjustable; longer for mobile devices).
All details are in the **[manual](ANLEITUNG.md)** (German).

## Security

The program runs with admin rights and processes data that partly comes from the internet.
It was therefore tested against attack scenarios and hardened: manipulated logs, Unicode tricks,
memory floods, password spraying, zip bombs, CSV formula injection, DLL planting and more.
It only reads – it changes nothing on the Exchange server, and no data leaves your network
(the only outbound connection is the optional GeoIP download from DB-IP.com).
The full report with all findings and countermeasures: **[SICHERHEIT.md](SICHERHEIT.md)** (German).

## Build it yourself

With [Rust](https://rustup.rs) on Windows:

```
cargo test
cargo build --release
```

The exe is then in `target\release\exoutlook.exe`. The GitHub workflow
(`.github/workflows/build.yml`) builds it on every push and once a month, runs all tests,
checks the dependencies with `cargo audit` and provides the exe as a download under *Actions*.

### Publishing a new version

1. On GitHub under **Releases → Draft a new release**, create a new tag (e.g. `v1.19.0`, matching the version in `Cargo.toml`) and click **Publish release**.
2. The workflow builds the exe (with the current GeoIP database, tests and `cargo audit`) and attaches it to the release after a few minutes – including the SHA-256 in the text.

## License

[MIT](LICENSE) · Created by Christian Strunk

Country detection: IP Geolocation by [DB-IP.com](https://db-ip.com) (CC BY 4.0) – the database is embedded into the exe at build time (the GitHub workflow downloads the current one every month) and only reloaded into memory at runtime if it is outdated. It is not part of this repository; `testdata/test.mmdb` is a self-made test file.
