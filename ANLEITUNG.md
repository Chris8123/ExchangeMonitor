# Anleitung – Exchange-Monitor

Ausführliche Beschreibung für Betrieb und Fehlersuche. Überblick: [README](README.md) · Sicherheit: [SICHERHEIT.md](SICHERHEIT.md)

## Benutzung

1. `exoutlook.exe` auf den Exchange-Server (Postfachserver) kopieren, **in einen Ordner, in den nur
   Administratoren schreiben dürfen**, z. B. `C:\Program Files\exoutlook\`.
2. Doppelklick. Windows fragt per UAC nach Administratorrechten (die Logordner sind nur für Admins lesbar).
3. Fertig. Die Ansicht aktualisiert sich alle 2 Sekunden.

Standardmäßig werden gelesen (unter `%ExchangeInstallPath%Logging\`):

| Ordner | Typ |
|---|---|
| `HttpProxy\Mapi` | Outlook (Benutzer und echte Client-IP) |
| `MapiHttp\Mailbox` | Outlook-Version und Cached-/Online-Modus |
| `RPC Client Access` | Outlook-Version und Modus (ältere Exchange-Versionen) |
| `HttpProxy\Owa` | OWA |
| `HttpProxy\Eas` | Handy (ActiveSync) |

Andere Ordner (ersetzt die Standardordner):

```
exoutlook.exe --log-dir "D:\Logs\RPC Client Access" --log-dir "D:\Logs\HttpProxy\Owa"
exoutlook.exe --log-dir "\\EXCH01\c$\Program Files\Microsoft\Exchange Server\V15\Logging\RPC Client Access"
```

`--log-dir` kann mehrfach angegeben werden (z. B. für zwei Exchange-Server).

## Anzeige

Heller, aufgeräumter Stil, Seitenleiste mit Filtern und Export, Kacheln mit den aktuellen Zahlen, Tabelle als Karte. Unter Windows wird Segoe UI verwendet.

| Farbe | Bedeutung |
|---|---|
| Grün, fett | **aktiv** – Anfrage innerhalb der eingestellten Minuten (Outlook/OWA Standard 5, Handy Standard 30) |
| Gelb | **kürzlich** – letzte Anfrage vor höchstens 30 Minuten (Handy: doppeltes Aktiv-Fenster) |
| Grau | **inaktiv** – älter (nur sichtbar mit „Ältere anzeigen“) |

* Oben: Anzahl aktiver Personen (über alle Typen) und Verbindungen je Typ.
* Eine Zeile = Typ + Benutzer + IP. Derselbe Benutzer mit Outlook und Handy erscheint zweimal.
* Spalte „Client“: bei OWA der Browser, beim Handy der Gerätetyp und User-Agent.
* Klick auf einen Spaltenkopf sortiert, zweiter Klick dreht die Reihenfolge um.
* **Rechner:** Bei internen IPs (192.168.x, 10.x, 172.16–31.x) wird der Rechnername per DNS ermittelt.
  Externe IPs werden bewusst nicht aufgelöst (keine DNS-Anfragen nach außen).
* **Doppelklick** auf eine Zeile (oder einen Hinweis) öffnet die Details des Benutzers:
  oben Name und Anmeldekonto mit drei Kennzahlen (Verbindungen, fremde Postfächer, Fehlanmeldungen),
  darunter etwaige Hinweise, dann je Gerät eine Zeile (fett: Typ und Client, grau: IP, Rechner, Land, seit wann)
  und die geöffneten Postfächer – das eigene zuerst. Schließen mit **Esc** oder „Schließen“.
* **CSV exportieren** speichert die aktuelle Ansicht (mit Filter und Sortierung) im Ordner Dokumente
  als `Exchange-Verbindungen_<Datum>_<Uhrzeit>.csv` (Excel-tauglich, Semikolon, UTF-8).
* **Spalten:** Rechtsklick auf einen Spaltenkopf öffnet die Spaltenauswahl. Die Auswahl wird je Benutzer in
  `%APPDATA%\Exchange-Monitor\spalten.txt` gespeichert; „Alle Spalten anzeigen“ setzt sie zurück.
* **Kacheln:** Klick auf „Outlook aktiv“, „OWA aktiv“ oder „Handy aktiv“ zeigt nur diesen Typ,
  erneuter Klick (oder Klick auf „aktive Benutzer“) wieder alle. Die Zahlen gelten immer für alle Typen.
* Die Suche findet einen Benutzer über alle Typen (Kurzname, z. B. `meier`).
* Maus über den Benutzernamen zeigt den vollständigen Exchange-DN und „erstmals gesehen“.
* „Systemzugriffe ausblenden“: Exchange-Überwachung (HealthMailbox), Systemkonten, Zugriffe vom
  Server selbst (127.0.0.1) und RCA-Einträge, die nicht von Outlook stammen.

## Hinweise auf Auffälligkeiten

Oben rot angezeigt; betroffene Benutzer sind in der Tabelle rot markiert. Zeitraum jeweils 60 Minuten.
Die Schwellen lassen sich in den **Einstellungen** ändern (Voreinstellung in der Tabelle):

| Hinweis | Schwelle |
|---|---|
| Ein Benutzer mit vielen verschiedenen IP-Adressen | ab 5 IPs |
| Fehlgeschlagene Anmeldungen eines Benutzers (OWA/Handy) | ab 10 |
| Fehlgeschlagene Anmeldungen von einer IP (z. B. Passwort-Spraying) | ab 20 |

Als Fehlanmeldung zählt eine HttpProxy-Zeile mit `IsAuthenticated=False`, `HttpStatus=401` **und**
bekanntem Benutzernamen. Anonyme Vorab-Anfragen (Anmeldeseite, NTLM-Aushandlung) zählen nicht.
**Noch mit echten Logs zu prüfen:** Je nach Anmeldeart (Formular, Basic, NTLM) protokolliert Exchange
Fehlanmeldungen unterschiedlich. Wenn bei bewusst falschem Passwort nichts erscheint, bitte melden.

| Erfolgreiche Anmeldung aus einem Land, das nicht als erlaubt angehakt ist | jede |

**Erlaubte Länder** werden in der Seitenleiste unter „Erlaubte Länder …“ per Liste angehakt
(Suche nach Name oder Code, Knopf „DACH + Benelux“ stellt die Voreinstellung DE, AT, CH, BE, NL, LU wieder her).
Gespeichert wird in `%APPDATA%\Exchange-Monitor\erlaubte-laender.txt` (ein ISO-Code je Zeile). Eine alte
`erlaubte-laender.txt` neben der exe wird nur noch gelesen, falls es in `%APPDATA%` noch keine Liste gibt.

**Fehlanmeldungen über die Outlook-App** (iOS/Android) kommen von Microsoft-Servern, über die viele Apps
laufen. Sie zählen deshalb nur beim Benutzer („… über die Outlook-App – oft ein altes Passwort in der App“),
nicht als Hinweis auf die IP. Ausnahme: Kommen von einer IP App-Fehlanmeldungen auf 5 oder mehr verschiedene
Konten, gibt es weiterhin einen IP-Hinweis – die App-Kennung kann ein Angreifer vortäuschen.

Ausnahme: Die **Outlook-App für iOS/Android** holt Mails über Microsofts Cloud. Deren IPs (oft USA/Irland)
sagen nichts über den Standort und lösen keinen Hinweis aus (Spalte „Land“ neutral, Erklärung im Tooltip).

**Quittieren:** Jeder Hinweis hat einen Knopf „quittieren“. Er wird dann bis zum Neustart ausgeblendet und
zählt nicht mehr in der Kachel – ändert sich der Hinweis (z. B. weitere Fehlversuche), erscheint er wieder.
„… quittierte einblenden“ zeigt sie grau an.

**Ausnahmen** (Einstellungen): Für eingetragene Benutzer gibt es keine Hinweise; für eingetragene IPs bzw. Netze
(z. B. `203.0.113.10` oder `192.168.50.0/24`) zählen Anmeldungen und Fehlversuche nicht für Hinweise. Im Reiter
„Fehlanmeldungen“ erscheinen sie trotzdem, mit „Ausnahme“ markiert. Netze größer als /8 (IPv4) bzw. /32 (IPv6) werden
abgelehnt, damit nicht versehentlich alles ausgenommen wird.

**Meldung:** Taucht ein neuer Hinweis auf, während das Fenster im Hintergrund ist, blinkt das Symbol in der
Taskleiste (abschaltbar in den Einstellungen). Beim Programmstart wird nicht gemeldet.

## Reiter „Fehlanmeldungen“

Unten in der Seitenleiste: **„Fehlanmeldungen »“**. Alle fehlgeschlagenen Anmeldungen der letzten 24 Stunden,
je Benutzer, IP und Typ zusammengefasst: Rechner, Land, Anzahl Versuche, erstmals, zuletzt, Anmerkung
(„Outlook-App (Microsoft-Cloud)“ bzw. „Ausnahme“). Rot: Land nicht erlaubt bzw. Versuche ab der Hinweis-Schwelle.
Suche nach Benutzer, IP oder Rechner.

## Einstellungen (Zahnrad oben links)

* **Erscheinungsbild:** wie Windows, hell oder dunkel.
* **Sprache:** wie Windows, Deutsch oder English (siehe unten).
* **Logordner** (einer je Zeile) und **Ordner der Nachrichtenverfolgung**; unter jedem steht, ob er vorhanden ist.
  „Standardordner von Exchange einsetzen“ stellt die Voreinstellung wieder her. Änderungen gelten **sofort**
  (alles wird neu eingelesen). Wurden die Ordner per Befehlszeile (`--log-dir`, `--tracking-dir`) angegeben,
  gelten diese und sind hier nicht änderbar. Auch Freigaben eines anderen Servers (`\\server\d$\…`) sind möglich.
* **Hinweise ab:** die Schwellen aus der Tabelle oben, „Voreinstellung“ setzt sie zurück.
* **Ausnahmen** und **Meldung:** siehe oben.
* **Aktueller Stand:** Version, Speicherort der Einstellungen, Programm, Ordner, AD, GeoIP, erlaubte Länder,
  ausgeblendete Spalten.

Gespeichert wird mit „Übernehmen und speichern“ in `%APPDATA%\Exchange-Monitor\einstellungen.txt`;
„Abbrechen“, das Kreuz oder Esc verwerfen die Änderungen.

## EWS (Exchange Web Services)

Typ **EWS** zeigt Zugriffe über Exchange Web Services (Log `HttpProxy\Ews`): Outlook für Mac, Apple Mail,
Programme (Backup, CRM, Scan-to-Mail, Kalender-Abgleich) und Skripte.

* **Nicht** als eigene Zeile erscheinen die Nebenzugriffe von Office unter Windows (Outlook, Word, Excel holen
  darüber Abwesenheit, Frei/Gebucht, E-Mail-Infos), die Exchange-Überwachung (`AMProbe`) und
  Server-zu-Server-Abfragen von Exchange Online bzw. anderen Gesamtstrukturen (`ASProxy/CrossForest … MailTips`,
  Benutzer erscheint dort als SID, IP von Microsoft). Das sind über 99 %
  des EWS-Verkehrs. **Fehlgeschlagene Anmeldungen** darüber zählen trotzdem zur Fehlanmelde-Erkennung.
* **Hinweis „EWS-Zugriff per Skript“**, wenn ein Werkzeug wie curl, PowerShell, Python, wget, Go, Java oder
  bekannte Angriffswerkzeuge (Ruler, MailSniper) per EWS zugreift.
* **Zielpostfach:** Steht in `AnchorMailbox` eine Adresse (`Smtp~…`), erscheint sie in der Spalte „Postfächer“ –
  fremde Postfächer werden genannt, das eigene als „nur eigenes“.
* Kachel **„EWS aktiv“** und Checkbox **EWS** filtern wie bei Outlook/OWA/Handy. „Aktiv“ gilt wie bei Outlook/OWA.

## Geöffnete Postfächer (Spalte „Postfächer“)

Outlook baut für jedes geöffnete Postfach eine eigene Verbindung auf; Exchange schreibt dabei die
Postfach-GUID in `MapiHttp\Mailbox` (Spalte `MailboxId`). Das Programm sammelt diese GUIDs je Verbindung
und übersetzt sie über das Active Directory in Namen.

* **Spalte „Postfächer“** zeigt nur die *fremden* Postfächer, z. B. `Beratungsstelle, Verwaltung`.
  `nur eigenes` = nur das eigene Postfach (und ggf. das eigene Archiv). `–` = keine Outlook-Daten (OWA, Handy).
  Beim Überfahren: alle Postfächer mit Typ, letztem Zugriff und Anzahl.
* **Suche:** Postfachname eingeben (z. B. `beratung`) → es bleiben nur die Benutzer, die es geöffnet haben.
* **Detailansicht** (Doppelklick): Liste „Geöffnete Postfächer“ über alle Geräte des Benutzers, mit IP.
* **Eigenes Postfach** = das Konto, mit dem sich der Benutzer anmeldet, gehört zum Postfach
  (bei verknüpften Postfächern das Masterkonto, z. B. `ALTDOM\beratungsstelle`).
* **Typen:** Benutzer, Verknüpft, Freigegeben, Raum, Ressource, Öffentliche Ordner, Archiv, System.
* `unbekannt (1ebf05d5…)` = Postfach steht nicht im eigenen AD (z. B. andere Gesamtstruktur).

**Woher die Namen kommen:** Beim Start und danach stündlich liest das Programm per LDAP aus dem AD
(nur lesen, mit dem angemeldeten Konto, signiert und verschlüsselt): `displayName`, `mail`,
`msExchRecipientTypeDetails`, `msExchMailboxGuid`, `msExchArchiveGUID`, `msExchMasterAccountSid`, `objectSid`.
Es wird keine PowerShell gestartet und nichts gespeichert. Den Stand zeigt die Seitenleiste unten.
Ist das AD nicht erreichbar, steht in der Spalte nur die Anzahl („3 Postfächer“).

**Grenzen:**
* nur Outlook (MAPI über HTTP). OWA-Zugriffe auf fremde Postfächer und „Senden als“ stehen nicht in diesen Logs.
* Welche Ordner im Postfach geöffnet wurden, ist nicht erkennbar.
* Ist eine vertraute Domäne nicht mehr erreichbar (z. B. nach Abschalten einer alten Domäne), kann das Masterkonto
  verknüpfter Postfächer nicht aufgelöst werden; diese erscheinen dann auch beim Besitzer als fremd.
* **Datenschutz:** Die Anzeige zeigt, wer welche Postfächer öffnet. Nutzung ggf. mit Datenschutz/MAV abstimmen.

## Reiter „SMTP-Einlieferung“ (Kopierer, Scanner, Programme)

Unten in der Seitenleiste: **„SMTP-Einlieferung »“** – zurück mit **„« Verbindungen“**. Der Reiter ist bewusst
getrennt von der Hauptansicht (keine Kacheln, keine Hinweise).

Gezeigt wird, welche Geräte und Programme in den letzten 24 h Mails per SMTP eingeliefert haben – je IP und Absender:
Rechner, Land, Absender, **Anmeldung** („mit Konto“ bzw. „ohne (Relay)“), Connector, Anzahl Mails und Empfänger,
zuletzt, letzter Betreff (voll beim Überfahren). IPs außerhalb des eigenen Netzes sind orange.

* **Quelle:** Nachrichtenverfolgung `%ExchangeInstallPath%TransportRoles\Logs\MessageTracking` (nur `MSGTRK*.LOG`
  des Transportdienstes). Sie ist bei Exchange standardmäßig eingeschaltet – **beim Kunden ist nichts einzurichten**.
  Abweichender Ordner: Start mit `--tracking-dir <Pfad>`.
* **Was erscheint:** Einlieferungen **mit Konto** über „Client Proxy“ (Port 587) oder einen eigenen Connector sowie
  **ohne Anmeldung**, wenn sie aus dem eigenen Netz kommen **und** der Absender eine eigene
  Domäne hat (typischer anonymer Relay-Connector für Kopierer). Die eigenen Domänen ermittelt das Programm aus den
  Adressen im AD.
* **Was nicht erscheint:** Internet-Post, Mails aus Outlook/OWA (die gibt Exchange intern über „Default <Server>“
  weiter – mit der IP des PCs, daher ausgefiltert), ein interner Spamfilter mit fremden Absendern.
* **Grenze:** Geräte, die sich auf **Port 25 mit Konto** anmelden, laufen ebenfalls über „Default <Server>“ und sind
  von Outlook-Mails nicht zu unterscheiden – sie erscheinen nicht. Üblich sind Port 587 oder anonymer Relay.
* **Grenzen:** Anmeldefehler stehen nicht in der Nachrichtenverfolgung (nur erfolgreich eingelieferte Mails). Ohne AD
  werden Relay-Einlieferungen ohne Anmeldung nicht gezeigt. Jeder Server sieht nur seine eigene Nachrichtenverfolgung.
* **Datenschutz:** Die Spalte „Letzter Betreff“ zeigt Betreffzeilen. Ist die Betreff-Protokollierung abgeschaltet
  (`Set-TransportService -MessageTrackingLogSubjectLoggingEnabled $false`), bleibt sie leer.

## Nur einmal pro Server

Das Programm läuft auf einem Server nur einmal, auch wenn mehrere Admins per RDP angemeldet sind.

* Zweiter Start **in derselben Sitzung**: das offene Fenster kommt nach vorn (auch wenn es minimiert war).
* Zweiter Start **in einer anderen Sitzung**: Meldung „läuft bereits … (angemeldet: DOMÄNE\name), Sitzung n“.
  Dann dort verwenden oder dort schließen (bzw. die Sitzung abmelden).

## Hell / dunkel

Voreinstellung „wie Windows“: Das Programm übernimmt *Einstellungen → Personalisierung → Farben →
Standard-App-Modus* und wechselt sofort mit. Meldet Windows nichts (ältere Server-Versionen), bleibt es hell.
In den Einstellungen lässt es sich auch fest auf hell oder dunkel stellen.

## Sprache (Deutsch / English)

Voreinstellung „wie Windows“: Ist die Windows-Anzeigesprache des angemeldeten Benutzers Deutsch, erscheint die
Oberfläche auf Deutsch, sonst auf Englisch. In den Einstellungen lässt sie sich fest auf Deutsch oder English
stellen; die Umstellung wirkt sofort (auch Hinweise, Ländernamen, Datumsformat und CSV-Spaltenköpfe).
Gut zu wissen: Quittierte Hinweise erscheinen nach einem Sprachwechsel wieder, weil sich ihr Text ändert.

## GeoIP (Spalte „Land“)

* Datenquelle: **„IP to Country Lite“ von DB-IP.com**, Lizenz CC BY 4.0 – Namensnennung:
  „IP-Geolokalisierung von DB-IP.com“ (steht in der Statuszeile und im GeoIP-Fenster).
* Komplett **offline**: Es werden keine IP-Adressen an Dritte geschickt. Nur die Datenbank wird geladen.
* Die Datenbank ist **in die exe eingebaut** (Stand des Builds). Das Programm legt **keine Dateien** an
  und kann portabel z. B. vom USB-Stick gestartet werden.
* **Beim Start** prüft das Programm das Alter der eingebauten Datenbank:
  * aktuell (≤ 60 Tage) → wird still verwendet,
  * älter als 60 Tage oder nicht eingebaut → wird automatisch von `https://download.db-ip.com`
    geladen (aktueller Monat, sonst Vormonat), geprüft und **nur im Arbeitsspeicher** verwendet.
    Ein Fenster zeigt Fortschritt und Ergebnis. Nach jedem Neustart wird erneut geladen, bis eine neuere exe da ist.
  * Download fehlgeschlagen → die eingebaute Datenbank wird weiter verwendet bzw. die Spalte bleibt leer;
    das Fenster nennt den Grund und den Link für den manuellen Download.
* Liegt eine `dbip-country-lite.mmdb` neben der exe (ältere Versionen), wird sie nur gelesen und genutzt,
  wenn sie neuer als die eingebaute ist. Sie kann gelöscht werden.
* Zertifikate werden gegen den **Windows-Zertifikatsspeicher** geprüft (funktioniert auch mit
  SSL-Inspection der Firewall, wenn deren Zertifikat verteilt ist). Proxy über `HTTPS_PROXY`, falls nötig.
* Der Server braucht dafür ausgehend HTTPS zu `download.db-ip.com`.
* Interne IPs zeigen „intern“.

## Virenscanner

Die exe ist nicht signiert. Cloud-Analysen wie ESET LiveGuard sperren sie beim ersten Start unter Umständen, bis die
Cloud-Analyse fertig ist (einige Minuten). Alternativ im Virenscanner eine Ausnahme
per SHA-256-Hash anlegen oder die exe mit einem eigenen Codesignatur-Zertifikat signieren.

## Wichtig zu wissen

* Outlook hält bei MAPI über HTTP keine dauerhafte Verbindung. „Aktiv“ heißt deshalb:
  hat in den letzten X Minuten mit dem Server gesprochen.
* Exchange schreibt die Logs gepuffert. Neue Verbindungen erscheinen daher mit etwas Verzögerung.
* **Outlook:** Bei MAPI über HTTP nimmt der Exchange-Frontend-Dienst die Verbindung an und leitet sie intern
  weiter. Im RPC-Client-Access-Log steht deshalb nur die IP des Servers selbst (`::1`). Die echte Client-IP
  kommt aus `HttpProxy\Mapi`; Version und Modus (Cached/Online) aus `MapiHttp\Mailbox`. Exchange SE schreibt
  Outlook-Zugriffe nicht mehr ins RPC-Client-Access-Log (dort steht nur noch die eigene Überwachung).
* Bei Terminalservern, NAT oder Reverse-Proxy erscheint die IP des Terminalservers bzw. Proxys.
  Benutzer auf einem Terminalserver stehen einzeln in der Liste, alle mit derselben IP.
* **Handy:** Die Mail-App des Handys meldet sich mit der echten (öffentlichen) IP. Die **Outlook-App für
  iOS/Android** holt die Mails über Microsofts Cloud – dort steht dann eine Microsoft-IP.
* **Handy:** Ein Handy hält eine Anfrage (Ping) bis zu ca. 15–30 Minuten offen, ins Log kommt sie erst
  am Ende. Daher das eigene, längere Aktiv-Fenster.
* Nur **erfolgreich angemeldete** Zugriffe werden angezeigt. Fehlgeschlagene Anmeldungen fehlen bewusst.
* Das Tool schreibt nichts, öffnet keine Netzwerkports und speichert nichts. Nach dem Schließen ist alles weg.

## Grafik

Die Oberfläche wird komplett per Software gezeichnet (eigener Renderer, Ausgabe über GDI).
Es wird **keine Grafikkarte, kein DirectX und kein OpenGL** benötigt – läuft auf jeder Server-VM und über RDP.
