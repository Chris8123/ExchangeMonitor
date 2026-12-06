# Sicherheit – Exchange-Monitor

Der Exchange-Monitor verarbeitet Daten, die teilweise **von außen kommen** (User-Agent, Gerätetyp und URL
von OWA- und Handy-Zugriffen stehen ungeprüft in den Exchange-Logs) und läuft **mit Administratorrechten**.
Deshalb wurde jede Funktion mit Angriffsfällen getestet und gehärtet.

## Grundsätze

* **Nur lesen:** Exchange-Logs werden nur gelesen. Am Exchange-Server wird nichts geändert.
* **Keine offenen Ports:** Das Programm startet keinen Server und nimmt keine Verbindungen an.
* **Keine Daten an Dritte:** Ländererkennung offline; heruntergeladen wird nur die GeoIP-Datenbank.
  Rechnernamen werden nur für interne IP-Adressen per DNS ermittelt.
* **Speicher und Rechenzeit begrenzt:** Zeilenlänge, Feldlänge, Anzahl Einträge, Download-Größe usw.
* **Memory-safe:** Geschrieben in Rust; `unsafe` nur für zwei Windows-Aufrufe (`SetDefaultDllDirectories`, `MessageBoxW`).
* **Abhängigkeiten:** werden bei jedem Build mit `cargo audit` gegen die RustSec-Datenbank geprüft.

## Empfehlungen für den Betrieb

* exe in einen Ordner legen, in den **nur Administratoren schreiben** dürfen (z. B. `C:\Program Files\exoutlook`).
  Die exe legt selbst keine Dateien an; die GeoIP-Datenbank ist eingebaut bzw. liegt nur im Arbeitsspeicher.
* Angaben wie Client-Software und Version stammen vom Client und können gefälscht sein.
  Benutzer und IP-Adresse protokolliert Exchange selbst.

## Ergebnis des Pentests

Geprüft wurde mit manipulierten Logdateien (Client-Software/Version, User-Agent und URL-Abfrage setzt der
Client selbst – bei OWA/Handy aus dem Internet –, gelten also als nicht vertrauenswürdig), Fuzzing (20.000 Zufallszeilen), Flut-Test (280 MB Log,
> 900.000 eindeutige Einträge live angehängt) und `cargo audit`.

| # | Fund | Risiko | Status |
|---|---|---|---|
| 1 | Unicode-Bidi-Zeichen (U+202E) und unsichtbare Zeichen im Logfeld könnten Benutzernamen/IPs in der Anzeige fälschen (z. B. „nimda“ → „admin“) | Mittel | **Behoben**: Steuer-, Bidi- und Zero-Width-Zeichen werden entfernt |
| 2 | ANSI-Escape-/Steuerzeichen und Nullbytes in Logfeldern | Niedrig | **Behoben**: werden entfernt |
| 3 | Überlange Zeilen/Felder (Speicherverbrauch, Absturz) | Mittel | **Behoben**: Zeile max. 64 KB, Feld max. 256 Zeichen, max. 128 Felder |
| 4 | Sehr große/schnell wachsende Logs blockieren die Oberfläche | Mittel | **Behoben**: Start liest nur die letzten 8 MB je Datei, max. 16 MB je Durchlauf, Lesen in eigenem Thread |
| 5 | Unbegrenzt viele Einträge (Speicher-DoS) | Mittel | **Behoben**: max. 20.000 Verbindungen, Aufbewahrung 24 h; getestet: Speicher bleibt stabil |
| 6 | Zeitstempel in der Zukunft → Eintrag wäre für immer „aktiv“ und würde nie gelöscht | Niedrig | **Behoben** (im Test gefunden): Einträge mehr als 5 min in der Zukunft werden verworfen |
| 7 | Ungültige IP-Werte (z. B. `<script>`) | Niedrig | **Behoben**: nur gültige IPv4/IPv6 werden übernommen, Port wird entfernt |
| 8 | Symbolische Links/Junctions im Logordner könnten auf fremde Dateien zeigen | Niedrig | **Behoben**: werden ignoriert, nur echte `*.log`-Dateien |
| 9 | DLL-Planting: zur Laufzeit nachgeladene DLLs aus dem Programmordner | Mittel | **Behoben**: `SetDefaultDllDirectories(System32)` beim Start |
| 10 | DLL-Planting für beim Programmstart geladene DLLs (dwmapi, uxtheme …), wenn die exe in einem für Benutzer beschreibbaren Ordner liegt | Mittel | **Verringert**: Grafik-DLLs (dxgi, opengl32) entfallen durch den Software-Renderer; Rest nicht im Code lösbar → exe nur in einen Admin-Ordner legen |
| 11 | „Nur Outlook“ und Client-Version beruhen auf Angaben des Clients und sind fälschbar | Info | Hinweis in der Statuszeile; Benutzer und IP stammen von Exchange |
| 12 | `chrono` als nicht mehr gepflegt gemeldet (RUSTSEC-2026-0543) | Niedrig | **Behoben**: durch `time` ersetzt; `cargo audit` meldet nichts mehr |
| 13 | Panic im Lese-Thread könnte die Sperre „vergiften“ | Niedrig | **Behoben**: Sperre wird weiterverwendet |
| 14 | OWA/Handy: Passwort-Spraying (viele Fehlanmeldungen von vielen IPs) würde die Liste fluten | Mittel | **Behoben**: nur `IsAuthenticated=True`; getestet mit 50.000 Fehlanmeldungen → keine Einträge |
| 15 | Ein einzelnes gültiges (z. B. kompromittiertes) Konto mit tausenden IPs verdrängt echte Einträge | Mittel | **Behoben**: max. 64 IPs je Benutzer und Typ; getestet mit 300.000 IPs → 64 Zeilen, Rest bleibt sichtbar |
| 16 | User-Agent und URL-Abfrage (DeviceType) kommen direkt aus dem Internet: Bidi-Zeichen, Überlänge, Kommas/Anführungszeichen | Mittel | **Behoben**: Bereinigung wie Nr. 1–3; CSV-Quoting getestet; DeviceType wird aus der ungekürzten Abfrage gelesen und danach bereinigt |
| 17 | Exchange-eigene Überwachungszugriffe (HealthMailbox von 127.0.0.1) verfälschen die Anzeige | Info | **Behoben**: per Standard ausgeblendet |
| 25 | GeoIP-Download: manipulierte oder fremde Gegenstelle | Hoch | **Behoben**: nur HTTPS (im Release erzwungen), Zertifikatsprüfung über Windows, feste Adresse `download.db-ip.com`; die Test-Umleitung existiert nur im Debug-Build (im Release nachweislich nicht enthalten) |
| 26 | GeoIP-Download: Zip-Bombe | Hoch | **Behoben**: Download max. 64 MB, entpackt max. 256 MB; getestet mit 300 MB Nullen → verworfen, nichts gespeichert |
| 27 | GeoIP-Datei beschädigt/manipuliert (Absturz beim Lesen) | Mittel | **Behoben**: Format-, Typ- und Versionsprüfung plus Probeabfragen vor der Nutzung; Fuzz-Test mit 300 verfälschten Dateien ohne Absturz; ISO-Codes werden validiert, Namen bereinigt |
| 28 | Abgebrochener Download zerstört die vorhandene Datenbank | Mittel | **Behoben**: ab 1.12 wird gar nicht mehr auf die Platte geschrieben; geprüft wird im Speicher, bei Fehlern bleibt die eingebaute Datenbank |
| 29 | Austausch der Datenbank durch normale Benutzer (gefälschte Länder) | Mittel | **Behoben** (1.12): Datenbank ist in die exe eingebaut. Eine optionale Datei neben der exe wird nur gelesen, wenn sie neuer ist, durchläuft dieselbe Formatprüfung; symbolische Links werden nicht gelesen. Rest-Risiko nur bei einem für Benutzer beschreibbaren Programmordner |
| 30 | Fehlalarme durch Outlook-App (Microsoft-Cloud-IPs im Ausland) | Info | **Behoben**: werden erkannt und lösen keinen Länder-Hinweis aus |
| 31 | Listendatei der erlaubten Länder manipuliert (Überlänge, Steuerzeichen, unbekannte Codes) | Niedrig | **Behoben**: max. 64 KB, nur bekannte ISO-Codes werden übernommen, sonst Voreinstellung; Speichern über Temp-Datei; getestet |
| 32 | Datei der Spaltenauswahl (`%APPDATA%`, vom Benutzer beschreibbar) manipuliert | Niedrig | **Behoben**: max. 4 KB, nur bekannte Spaltennamen, mindestens eine Spalte bleibt sichtbar; Speichern über Temp-Datei, symbolische Links werden nicht gelesen |
| 33 | Outlook-App-Fehlanmeldungen werden nicht mehr der (Microsoft-)IP zugerechnet – ein Angreifer könnte die App-Kennung im User-Agent vortäuschen und Passwort-Spraying so verstecken | Mittel | **Behoben** (bei der Umsetzung gefunden): je IP wird gezählt, wie viele verschiedene Konten betroffen sind; ab 5 Konten gibt es weiterhin einen IP-Hinweis („möglicherweise vorgetäuscht“); getestet |
| 34 | Portabler Betrieb: Programm legt Dateien im (evtl. fremden) Programmordner an | Niedrig | **Behoben** (1.12): GeoIP eingebaut bzw. nur im Arbeitsspeicher, Einstellungen in `%APPDATA%\Exchange-Monitor`; getestet: nach Start, Download-Versuch und Spaltenänderung keine neue Datei neben der exe |
| 35 | Länderliste liegt jetzt in `%APPDATA%` (vom Benutzer beschreibbar) | Niedrig | **Geprüft**: gehört demselben Benutzer, der die exe startet; Inhalt wird wie bisher validiert (max. 64 KB, nur bekannte ISO-Codes), Speichern über Temp-Datei + Umbenennen |
| 36 | Design-Review: Statusfarben und Hinweise nur über Farbe, Kontrast 2,0–3,3:1 | Mittel (Barrierefreiheit) | **Behoben**: Status immer zusätzlich als Text; Textfarben abgedunkelt auf ≥ 4,5:1 (grün 4,98, orange 4,89, rot 5,0), Fußzeile 11 pt statt 9,5 pt bei 5,1:1 |
| 37 | Neue Browser-Anzeige (OWA) liest Versionsnummern aus dem User-Agent | Info | **Geprüft**: nur Ziffern, Eingabe bereits auf 256 Zeichen begrenzt und bereinigt, kein Index außerhalb von Zeichengrenzen; unbekannte Angaben werden unverändert gezeigt; Test vorhanden |
| 38 | Dunkelmodus: neue Farben könnten Kontrast oder Warnfarben verschlechtern | Info | **Geprüft**: alle Textfarben nachgerechnet (Text 11,7:1, Grau 6,3:1, „aktiv“ ≥ 5:1, „kürzlich“ 6,6:1, Hinweise 5,7:1); Status bleibt zusätzlich als Text; keine neue Eingabe, Theme kommt nur von Windows |
| 39 | Neue Logspalte `MailboxId`: eingeschleuster Text (Steuerzeichen, lange Werte) | Mittel | **Behoben**: nur gültige GUIDs (36 Zeichen, Hex + Bindestriche) werden übernommen, alles andere verworfen; getestet |
| 40 | Speicherflut über viele verschiedene Postfach-GUIDs je Verbindung | Mittel | **Behoben**: max. 32 Postfächer je Verbindung, das älteste fliegt raus; Test mit 1.000 zufälligen GUIDs |
| 41 | AD-Abfrage: Klartext im Netz, gefälschte Verweise, fremde Server | Mittel | **Behoben**: LDAP mit dem angemeldeten Konto (Negotiate), Signieren + Verschlüsseln angefordert, keine Verweise (Referrals) verfolgt, nur lesende Suche, Zeitlimit 30 s, Seitengröße 500, max. 200.000 Einträge |
| 42 | AD-Daten als Eingabe (Anzeigenamen könnten Steuer-/Bidi-Zeichen enthalten) | Niedrig | **Behoben**: alle Werte bereinigt wie Logdaten (Steuer-, Bidi- und Nullbreiten-Zeichen entfernt, max. 256 Zeichen); Binärwerte nur bis 68 Byte, SIDs vor der Übergabe an Windows auf gültigen Aufbau geprüft |
| 43 | Start von PowerShell als typisches Schadsoftware-Muster / Code-Ausführung | Info | **Vermieden**: kein Fremdprozess, direkte Windows-API (wldap32/advapi32); keine Befehlszeile, in die etwas eingeschleust werden könnte |
| 44 | Hängende Namensauflösung (vertraute Domäne nicht erreichbar) blockiert die Oberfläche | Niedrig | **Behoben**: Abfrage im eigenen Thread, Ergebnis wird erst danach übernommen; bei Fehlern bleibt der letzte Stand; gleiche SIDs werden nur einmal aufgelöst |
| 45 | Rest-Risiko: gefälschter Domänencontroller (DNS-Spoofing + NTLM-Fallback) liefert falsche Namen | Niedrig | **Offen, akzeptiert**: betrifft nur die Anzeige der Namen, keine Rechte; mit Kerberos authentifiziert sich der DC gegenüber dem Programm |
| 46 | Datenschutz: Anzeige, wer welche Postfächer öffnet | Info | Nur im Arbeitsspeicher, keine Speicherung; CSV nur auf ausdrücklichen Klick. Hinweis zur Abstimmung mit Datenschutz/MAV in der Anleitung |
| 47 | Passwort-Spraying / Datenabfluss über EWS blieb unsichtbar | Mittel | **Behoben**: `HttpProxy\Ews` wird gelesen; Fehlanmeldungen (auch über Office-EWS) zählen zur Erkennung je Benutzer und je IP |
| 48 | EWS-Zugriffe per Skript oder Angriffswerkzeug (curl, PowerShell, Python, Ruler, MailSniper …) | Mittel | **Neu erkannt**: Hinweis je Benutzer und Werkzeug mit IP; Test vorhanden |
| 49 | Ausfiltern der Office-Nebenzugriffe über die Kennung „Microsoft Office/“ – ein Angreifer könnte diese Kennung fälschen | Niedrig | **Bekannt, akzeptiert**: gefälschte Office-Kennung erzeugt keine Zeile, aber Fehlanmeldungen werden weiter gezählt (Spraying fällt auf); ein erfolgreicher Zugriff braucht ohnehin gültige Zugangsdaten. Gleiches Muster wie bei OWA/Outlook |
| 50 | Neue Logspalte `AnchorMailbox`: eingeschleuster Text | Niedrig | **Behoben**: nur `Smtp~` mit gültiger, einfacher Adresse (max. 254 Zeichen, erlaubte Zeichen geprüft, Bidi/Unicode abgelehnt) wird übernommen; `Sid~` wird ignoriert; Tests mit Grenzfällen |
| 51 | Mehrfachstart: doppelte Last, widersprüchliche Exporte | Niedrig | **Behoben**: benannter Mutex im globalen Namensraum (`Global\…`), gilt über alle RDP-Sitzungen |
| 52 | Blockade durch Vorab-Anlegen des Mutex-Namens (Squatting) | Niedrig | **Geprüft**: Objekte in `Global\` darf nur anlegen, wer SeCreateGlobalPrivilege hat (Admins, Dienste) – normale Benutzer können den Start nicht verhindern. Schlägt das Anlegen aus anderen Gründen fehl, startet das Programm trotzdem |
| 53 | Fremdes Fenster mit gleichem Titel wird statt des eigenen nach vorn geholt | Niedrig | **Behoben**: Fenster wird nur angesprochen, wenn es zum Prozess der laufenden Instanz gehört (Prozess-ID geprüft) |
| 54 | Benutzername der anderen Sitzung in der Meldung | Info | Nur für Admins sichtbar (Programm läuft nur als Admin); Name wird bereinigt angezeigt |
| 55 | Server-zu-Server-Abfragen (`ASProxy/CrossForest`, Exchange Online/Hybrid) erschienen als EWS-„Benutzer“ mit SID und Microsoft-IP; die abgefragten Empfänger wirkten wie Postfachzugriffe | Niedrig (Fehlalarm) | **Behoben**: werden wie Office-Nebenzugriffe ausgefiltert, Fehlanmeldungen zählen weiter; gleiche Restbewertung wie Nr. 49 (Kennung fälschbar, aber ohne gültige Zugangsdaten nutzlos) |
| 56 | Neue Eingabe Nachrichtenverfolgung (Absender, Betreff, Connector): eingeschleuster Text | Niedrig | **Behoben**: alle Felder bereinigt wie die übrigen Logs (Steuer-/Bidi-/Nullbreiten-Zeichen entfernt, max. 256 Zeichen), IPs geprüft; Test mit Bidi-Zeichen im Betreff |
| 57 | Speicherflut (viele Absender, z. B. interner Spamfilter oder Massenmails) | Niedrig | **Behoben**: max. 5.000 Einträge (IP + Absender), der älteste fliegt raus; Einträge älter als 24 h werden verworfen; Test mit Überlauf |
| 58 | Falsche Dateien (Zustellung MSGTRKMD/MS/MA) mitgelesen | Info | **Behoben**: nur `MSGTRK` + Ziffer; Test vorhanden; symbolische Links werden weiterhin ignoriert |
| 59 | Fehler beim Lesen der Nachrichtenverfolgung überlagern die Hauptansicht | Info | **Behoben**: eigene Leseinstanz, Fehler erscheinen nur im Reiter |
| 60 | Datenschutz: Betreffzeilen der per SMTP eingelieferten Mails sichtbar | Info | Nur im Arbeitsspeicher, kein Export; Betreff-Protokollierung kann in Exchange abgeschaltet werden (Hinweis in der Anleitung) |
| 61 | Gefälschter Absender (eigene Domäne) über anonymen Relay aus dem internen Netz | Info | **Sichtbar gemacht**: genau solche Einlieferungen erscheinen als „ohne (Relay)“ mit IP; von außen mit gefälschter eigener Domäne bleibt es Internet-Post und wird nicht gezeigt |
| 62 | Fehlbewertung: normale Outlook-Mails erschienen als „SMTP-Einlieferung mit Konto“ (an echten Kundendaten festgestellt) | Mittel (Fehlanzeige) | **Behoben**: „Originating“ über „Default <Server>“ wird verworfen (so leitet Exchange Outlook-Mails intern weiter); Tests mit echten Werten |
| 63 | Neue Eingabe `einstellungen.txt` in `%APPDATA%` (vom Benutzer beschreibbar) | Niedrig | **Geprüft**: max. 64 KB, nur bekannte Schlüssel, Zahlen auf 1–10.000 begrenzt, max. 32 Ordner und 500 Ausnahmen, Pfade nur absolut, ohne Steuer-/Bidi-Zeichen, max. 1.024 Zeichen; Unbrauchbares fällt auf Voreinstellungen zurück; Speichern über Temp-Datei + Umbenennen; Tests mit kaputten Dateien |
| 64 | Ausnahmen könnten Angriffe verstecken (z. B. `0.0.0.0/0`) | Mittel | **Behoben**: Netze größer als /8 (IPv4) bzw. /32 (IPv6) werden abgelehnt; ausgenommene Fehlversuche bleiben im Reiter „Fehlanmeldungen“ sichtbar (markiert); Ausnahmen stehen sichtbar in den Einstellungen; Tests vorhanden |
| 65 | Schwellen so hoch gesetzt, dass nie ein Hinweis kommt | Info | **Bekannt**: bewusste Einstellung des Admins, sichtbar im Einstellungsfenster; Obergrenze 10.000 |
| 66 | Logordner als Freigabe eines fremden Rechners (`\\host\…`): das als Admin laufende Programm meldet sich dort per SMB an | Niedrig | **Bekannt, akzeptiert**: nur der Admin selbst kann Ordner eintragen (Einstellungsfenster bzw. eigenes `%APPDATA%`); Freigaben anderer Exchange-Server sind ein gewollter Anwendungsfall. Nur vertrauenswürdige Server eintragen |
| 67 | Speicherflut im Reiter „Fehlanmeldungen“ (Spraying mit zufälligen Namen) | Niedrig | **Behoben**: max. 5.000 Einträge, der älteste fliegt raus; 24 h Aufbewahrung; Test mit Überlauf |
| 68 | Quittieren blendet echte Angriffe aus | Info | **Begrenzt**: nur bis zum Neustart; ändert sich der Hinweis (mehr Versuche), erscheint er wieder; quittierte lassen sich jederzeit einblenden |
| 69 | Ordnerwechsel im laufenden Betrieb (alte und neue Daten gemischt) | Info | **Behoben**: bei Änderung werden Verbindungen, Fehlversuche und SMTP-Daten verworfen und neu eingelesen |
| 70 | Meldung bei neuem Hinweis | Info | **Geprüft**: nur Taskleisten-Blinken über die Fenster-API, keine Netzwerk- oder Fremdprozesse; nicht in der ersten Einleserunde (sonst bei jedem Start) |
| 71 | Neue Einstellung `sprache=` in `einstellungen.txt` | Info | **Geprüft**: nur `system`, `de`, `en` werden erkannt, alles andere gilt als „wie Windows“; Test mit unsinnigem Wert |
| 72 | Übersetzte Texte als Formatvorlage (Format-String-Angriff) | Info | **Geprüft**: beide Sprachfassungen sind feste Texte im Programm (`tf!` nimmt nur Literale an); Daten aus Logs, AD oder DNS sind immer nur Argumente |
| 73 | Englische Ländernamen aus der GeoIP-Datenbank (Fremddaten) | Niedrig | **Geprüft**: werden wie die deutschen bereinigt (Steuer-/Bidi-Zeichen, Länge); fehlt ein Name, kommt er aus der eingebauten Länderliste |
| 74 | Fenstertitel ist jetzt sprachunabhängig „Exchange-Monitor“ – den gleichen Titel trägt z. B. ein Explorer-Fenster des gleichnamigen Ordners; der zweite Start fand dann das falsche Fenster und holte nichts nach vorn | Niedrig | **Behoben** (im Test gefunden): alle Fenster mit diesem Titel werden durchsucht, nach vorn geholt wird nur das, dessen Prozess-ID zur anderen Instanz gehört; fremde Fenster werden nie angefasst |
| 75 | Sprachwechsel ändert die Texte der Hinweise: quittierte erscheinen wieder, neue Meldung möglich | Info | **Bekannt**: sicherer Fall (nichts wird versteckt); in der Anleitung beschrieben |
| 76 | Speicherflut beim Start bzw. bei großen Logschüben: bis zu 16 MB je Datei aus bis zu 48 Dateien je Ordner wurden in einem Durchlauf gelesen und alle Ereignisse gleichzeitig im Speicher gehalten (im Lasttest 325 MB Spitze, mit riesigen oder manipulierten Logs beliebig mehr) | Mittel | **Behoben** (im Lasttest gefunden): höchstens 24 MB je Leserunde, gelesen in 1-MB-Portionen mit wiederverwendetem Puffer; der Rest folgt in weiteren Runden ohne Pause. Test vorhanden |
| 77 | Verbindungstabelle behielt nach einem Schub ihre Spitzengröße (ein Vielfaches des Bedarfs) | Niedrig | **Behoben**: ungenutzter Platz wird nach dem Aufräumen zurückgegeben; Länderangaben werden geteilt statt je Verbindung kopiert |
| 78 | Obergrenzen (IPs je Benutzer, Gesamtzahl) werden aus Leistungsgründen nur nach neuen Verbindungen geprüft – umgehbar? | Info | **Geprüft**: jede neue Verbindung setzt eine Markierung, unabhängig davon, wie viele alte gleichzeitig wegfallen; Test vorhanden |
| 79 | Paralleles Zeichnen auf mehreren Kernen | Info | **Geprüft**: jeder Thread schreibt nur in seinen eigenen Bildstreifen (vom Compiler erzwungen); ungültige Geometrie wird weiter abgefangen; Ergebnis Pixel für Pixel wie bisher (Vergleichstest mit 3.000 Zufallsdreiecken) |
| 80 | Neuer CSV-Zerleger ohne Kopien und schnellere Bereinigung | Info | **Geprüft**: liefert für 20.000 Zufallszeilen (Anführungszeichen, Kommas, Unicode, Bidi-Zeichen) genau dasselbe wie bisher; Feldgrenze (128) und Längengrenze bleiben |
| 81 | GeoIP-Datenbank wird direkt aus der exe gelesen statt in den Speicher kopiert | Info | **Geprüft**: dieselben Prüfungen wie bisher; der Bereich der exe ist schreibgeschützt |
| 82 | Neuzeichnen nur noch bei Bedarf (statt jede Sekunde), nichts zeichnen bei minimiertem/verdecktem Fenster | Info | **Geprüft**: Logs, Hinweise und Taskleisten-Meldung laufen weiter alle 2 Sekunden, auch im Hintergrund |
| 18 | Renderer verarbeitet ungültige Geometrie (NaN, riesige Koordinaten, falsche Indizes) | Niedrig | **Geprüft**: wird verworfen bzw. auf das Fenster begrenzt, Test vorhanden |
| 19 | Flut von Fehlanmeldungen mit zufälligen Namen/IPs füllt die Zähler und blendet danach den echten Angreifer aus | Hoch | **Behoben** (im Test gefunden): bei voller Liste werden die unauffälligsten Einträge verdrängt statt neue abgelehnt; getestet mit 200.000 Störeinträgen → Angreifer-IP mit 500 Versuchen wird angezeigt |
| 20 | CSV-Export: Formel-Injection (z. B. User-Agent `=HYPERLINK(...)` wird in Excel ausgeführt) | Hoch | **Behoben**: Zellen mit `= + - @ \| %` und Tab/CR am Anfang bekommen ein `'` vorangestellt; getestet |
| 21 | CSV-Export überschreibt Dateien oder folgt vorab angelegten Links | Mittel | **Behoben**: Datei wird nur neu angelegt (`create_new`), nie überschrieben |
| 22 | Reverse-DNS: manipulierte PTR-Namen (Steuerzeichen, Überlänge), DNS-Anfragen nach außen | Mittel | **Behoben**: nur interne IPs, nur gültige Hostnamen-Zeichen, max. 253 Zeichen, Cache max. 10.000 Einträge |
| 23 | Benutzername aus der ActiveSync-URL (URL-kodiert, z. B. `%E2%80%AE`) | Niedrig | **Behoben**: wird dekodiert und danach bereinigt |
| 24 | „Ordner öffnen“ startet `explorer.exe` – PATH-Hijacking | Niedrig | **Behoben**: absoluter Pfad `%SystemRoot%\explorer.exe` |

`unsafe` nur für Windows-API-Aufrufe, gebündelt in `win.rs` (DLL-Suchpfad, Meldungsfenster, SID-Auflösung), `directory.rs` (LDAP), `instanz.rs` (Mutex, Sitzungen, Fenster vorholen) und `sprache.rs` (Anzeigesprache abfragen); alle Puffer mit fester Größe und geprüften Längen.

## Sicherheitslücke melden

Bitte nicht öffentlich als Issue, sondern direkt an den Autor (Christian Strunk) über GitHub.
