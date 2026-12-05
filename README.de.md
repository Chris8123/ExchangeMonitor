<p align="center">
  <img src="docs/icon.png" width="96" alt="Icon">
</p>

<h1 align="center">Exchange-Monitor</h1>

<p align="center">
  Zeigt <b>live</b>, wer gerade per <b>Outlook, OWA, Handy oder EWS</b> mit dem Exchange-Server verbunden ist –<br>
  mit Benutzer, IP-Adresse, Rechnername, Land und Hinweisen auf auffällige Anmeldungen.
</p>

<p align="center">
  <b>Deutsch</b> · <a href="README.md">English</a>
</p>

<p align="center">
  <img src="docs/screenshots/hauptansicht.png" alt="Hauptansicht des Exchange-Monitors" width="900">
</p>

<p align="center">
  <img src="docs/demo.gif" alt="Kurzer Rundgang: Filter, Postfachsuche, Detailansicht, Fehlanmeldungen, SMTP, Einstellungen" width="900"><br>
  <sub>Kurzer Rundgang (englische Oberfläche): Kachel als Filter, Suche nach Postfach, Detailansicht, Fehlanmeldungen, SMTP-Einlieferung, Einstellungen</sub>
</p>

---

## Funktionen

* **Live-Ansicht aller Verbindungen** – Outlook (MAPI über HTTP), Outlook im Web (OWA) und Handys (ActiveSync),
  aktualisiert alle 2 Sekunden. Aktive Verbindungen sind grün, kürzlich aktive orange hervorgehoben.
* **Benutzer, IP, Rechner, Land** – interne IPs werden per DNS zum Rechnernamen aufgelöst,
  externe IPs offline einem Land zugeordnet.
* **Client-Details** – Outlook-Version, Cached- oder Online-Modus, Browser bzw. Gerätetyp (iPhone, Samsung …).
* **Hinweise auf Auffälligkeiten**
  * Anmeldung aus einem Land, das nicht als erlaubt angehakt ist
  * viele fehlgeschlagene Anmeldungen auf ein Konto oder von einer IP (z. B. Passwort-Spraying)
  * ein Benutzer mit vielen verschiedenen IP-Adressen
  * Schwellen einstellbar, Ausnahmen für bekannte Benutzer und IPs/Netze, Hinweise quittieren
  * Taskleiste blinkt bei neuem Hinweis, wenn das Fenster im Hintergrund ist
* **Reiter „Fehlanmeldungen“** – alle Fehlversuche der letzten 24 h je Benutzer und IP, mit Land und Anmerkung.
* **EWS-Zugriffe** – Mac-Outlook, Apple Mail, Programme und Skripte über Exchange Web Services, mit Zielpostfach.
  Die Nebenzugriffe von Office unter Windows werden ausgefiltert; Zugriffe per Skript (curl, PowerShell, Python …)
  erzeugen einen Hinweis.
* **Geöffnete Postfächer** – zeigt, welche fremden Postfächer jemand in Outlook geöffnet hat
  (freigegebene, verknüpfte, Raumpostfächer, Archive). Die Suche nach einem Postfachnamen zeigt,
  wer darauf zugreift. Namen kommen nur lesend aus dem Active Directory.
* **Detailansicht per Doppelklick** – alle Geräte, IPs, Zeiten und Postfächer eines Benutzers der letzten 24 Stunden.
* **Spalten frei wählbar** – Rechtsklick auf einen Spaltenkopf blendet Spalten ein oder aus (wird gespeichert).
* **Sortieren, Suchen, Filtern** – Klick auf Spaltenköpfe, Suche nach Benutzer, IP, Rechner oder Postfach,
  Klick auf die Kachel „Outlook“, „OWA“ oder „Handy“ zeigt nur diesen Typ; Exchange-eigene Systemzugriffe ausblendbar.
* **CSV-Export** der aktuellen Ansicht für Excel – geschützt gegen Formel-Injection.
* **Erlaubte Länder per Liste** – Voreinstellung DACH + Benelux, beliebig anpassbar.
* **GeoIP eingebaut** – die Länderdatenbank steckt in der exe. Ist sie älter als 60 Tage,
  lädt das Programm beim Start eine aktuelle nur in den Arbeitsspeicher, prüft sie und meldet das Ergebnis.
* **Reiter „SMTP-Einlieferung“** (unauffällig unten in der Seitenleiste) – Kopierer, Scanner und Programme,
  die per SMTP als interne Absender Mails einliefern, mit IP, Absender, Connector, Anzahl und Anmeldung
  (mit Konto oder anonymer Relay). Quelle ist die Nachrichtenverfolgung – ohne Einrichtung beim Kunden.
* **Nur einmal pro Server** – ein zweiter Start holt das offene Fenster nach vorn bzw. meldet,
  in welcher Sitzung und bei welchem Benutzer das Programm schon läuft.
* **Einstellungen** (Zahnrad oben links) – Logordner, Erscheinungsbild, Sprache, Hinweis-Schwellen, Ausnahmen,
  Meldung und eine Übersicht aller geltenden Werte.
* **Portabel** – legt neben der exe keine Dateien an. Einstellungen (Spalten, erlaubte Länder, Optionen)
  liegen in `%APPDATA%\Exchange-Monitor`.
* **Läuft überall** – eigene Software-Grafik ohne GPU, DirectX oder OpenGL: auch auf Server-VMs und per RDP.
* **Deutsch und Englisch** – die Oberfläche folgt der Windows-Anzeigesprache (Deutsch bei deutschem Windows,
  sonst Englisch) oder wird in den Einstellungen fest gewählt; die Umstellung wirkt sofort.
* **Hell und dunkel** – folgt der Windows-Einstellung (Standard-App-Modus) oder fest hell/dunkel in den Einstellungen.
* **Gut lesbar** – Texte mit mindestens 4,5:1 Kontrast (auch auf farbigen Zeilen), Strg+F für die Suche.
* **Eine einzige exe**, keine Installation, kein .NET, kein Dienst. Ändert nichts am Exchange-Server.

## Screenshots

| Einstellungen | Reiter „Fehlanmeldungen“ |
|---|---|
| ![Einstellungen](docs/screenshots/einstellungen.png) | ![Fehlanmeldungen](docs/screenshots/fehler.png) |

| Detailansicht eines Benutzers | Erlaubte Länder |
|---|---|
| ![Details](docs/screenshots/details.png) | ![Erlaubte Länder](docs/screenshots/erlaubte-laender.png) |

| Geöffnete Postfächer (Spalte und Suche) | EWS-Zugriffe (Kachel als Filter) |
|---|---|
| ![Postfächer](docs/screenshots/postfaecher.png) | ![EWS](docs/screenshots/ews.png) |

| Reiter „SMTP-Einlieferung“ (Kopierer, Scanner, Programme) |
|---|
| ![SMTP-Einlieferung](docs/screenshots/smtp.png) |

| Dunkles Erscheinungsbild | GeoIP-Datenbank wird beim Start geprüft |
|---|---|
| ![Dunkel](docs/screenshots/dunkel.png) | ![GeoIP](docs/screenshots/geoip.png) |

<sub>Screenshots mit erfundenen Demo-Daten (`tools/demo.py`).</sub>

## Schnellstart

1. `exoutlook.exe` (aus den [Releases](../../releases) bzw. dem Build unter [Actions](../../actions))
   auf den Exchange-Server kopieren – in einen Ordner, in den nur Administratoren schreiben dürfen,
   z. B. `C:\Program Files\exoutlook\`.
2. Doppelklick. Windows fragt nach Administratorrechten (die Exchange-Logordner sind nur für Admins lesbar).
3. Fertig. Die GeoIP-Datenbank ist eingebaut; es wird keine Datei im Programmordner angelegt.

Andere Logordner, z. B. eines zweiten Servers:

```
exoutlook.exe --log-dir "\\EXCH02\c$\Program Files\Microsoft\Exchange Server\V15\Logging\RPC Client Access"
```

## Voraussetzungen

* Exchange Server 2016, 2019 oder Subscription Edition (SE), Windows Server 2016 oder neuer
* Administratorrechte auf dem Exchange-Server
* für die Ländererkennung: ausgehend HTTPS zu `download.db-ip.com` (sonst Datei manuell ablegen)

## So funktioniert es

Der Monitor liest – nur lesend – die Protokolle, die Exchange ohnehin schreibt:

| Logordner (unter `%ExchangeInstallPath%Logging`) | Zeigt |
|---|---|
| `HttpProxy\Mapi` | Outlook (Benutzer und echte Client-IP) |
| `MapiHttp\Mailbox` | Outlook-Version, Cached-/Online-Modus und geöffnete Postfächer (GUID) |
| `HttpProxy\Ews` | EWS: Mac-Outlook, Apple Mail, Programme, Skripte und deren Zielpostfach (`AnchorMailbox`) |
| `RPC Client Access` | Outlook-Version und Modus (ältere Exchange-Versionen) |
| `HttpProxy\Owa` | Outlook im Web |
| `HttpProxy\Eas` | Handys (ActiveSync) |

Die Postfach-GUIDs übersetzt das Programm über eine **lesende LDAP-Abfrage** ans Active Directory
(Name, Adresse, Typ, Besitzer) – mit dem angemeldeten Konto, signiert und verschlüsselt, stündlich, nur im Arbeitsspeicher.

Da Outlook seit MAPI über HTTP keine dauerhafte Verbindung mehr hält, bedeutet „aktiv“:
*hat in den letzten X Minuten mit dem Server gesprochen* (einstellbar; für Handys länger).
Alle Einzelheiten stehen in der **[Anleitung](ANLEITUNG.md)**.

## Sicherheit

Das Programm läuft mit Adminrechten und verarbeitet Daten, die teils aus dem Internet stammen.
Es wurde deshalb mit Angriffsfällen getestet und gehärtet: manipulierte Logs, Unicode-Tricks,
Speicher-Fluten, Passwort-Spraying, Zip-Bomben, CSV-Formel-Injection, DLL-Planting u. a.
Der vollständige Bericht mit allen Funden und Gegenmaßnahmen: **[SICHERHEIT.md](SICHERHEIT.md)**.

## Selbst bauen

Mit [Rust](https://rustup.rs) unter Windows:

```
cargo test
cargo build --release
```

Die exe liegt danach in `target\release\exoutlook.exe`. Der GitHub-Workflow
(`.github/workflows/build.yml`) baut sie bei jedem Push und einmal im Monat automatisch, führt alle Tests aus,
prüft die Abhängigkeiten mit `cargo audit` und stellt die exe unter *Actions* als Download bereit.

### Neue Version veröffentlichen

1. Auf GitHub unter **Releases → Draft a new release** einen neuen Tag anlegen (z. B. `v1.17.3`, passend zur Version in `Cargo.toml`) und **Publish release** klicken.
2. Der Workflow baut die exe (mit aktueller GeoIP-Datenbank, Tests und `cargo audit`) und hängt sie nach einigen Minuten an das Release an – samt SHA-256 im Text.

## Lizenz

[MIT](LICENSE) · Erstellt von Christian Strunk

Ländererkennung: IP-Geolokalisierung von [DB-IP.com](https://db-ip.com) (CC BY 4.0) – die Datenbank wird beim Build in die exe eingebettet (der GitHub-Workflow lädt dazu jeden Monat die aktuelle) und nur bei veraltetem Stand zur Laufzeit in den Arbeitsspeicher nachgeladen. Sie ist nicht Teil dieses Repositorys; `testdata/test.mmdb` ist eine selbst erzeugte Testdatei.