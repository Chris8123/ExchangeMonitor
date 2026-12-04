#!/usr/bin/env python3
"""Erzeugt Demo-Logdateien (erfundene Benutzer) für Screenshots und Tests der Oberfläche.

Aufruf:  python3 tools/demo.py <Zielordner>
Danach:  exoutlook --log-dir <Ziel>/Mapi --log-dir <Ziel>/RpcClientAccess --log-dir <Ziel>/Owa --log-dir <Ziel>/Eas --log-dir <Ziel>/Ews

Die IP-Bereiche passen zur Testdatenbank testdata/test.mmdb (80/91/176 = DE, 84 = NL, 45 = RU, 52 = US).
"""
import datetime as dt
import os
import random
import sys

ziel = sys.argv[1] if len(sys.argv) > 1 else "demo"
random.seed(11)
now = dt.datetime.now(dt.timezone.utc)
for d in ("RpcClientAccess", "Mapi", "MapiMailbox", "Owa", "Eas", "Ews"):
    os.makedirs(os.path.join(ziel, d), exist_ok=True)


def t(minuten, sekunden=0):
    return (now - dt.timedelta(minutes=minuten, seconds=sekunden)).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"


# --- Outlook (RPC Client Access) ---
rca_hdr = ("#Software: Microsoft Exchange Server\r\n#Log-type: RCA Logs\r\n"
           "#Fields: date-time,session-id,seq-number,client-name,organization-info,client-software,"
           "client-software-version,client-mode,client-ip,client-connection-info,server-ip,protocol\r\n")
outlook = [  # Benutzer, IP, vor Minuten, Modus
    ("a.becker", "192.168.10.21", 0, "Cached"),
    ("m.schneider", "192.168.10.23", 1, "Cached"),
    ("j.wolf", "192.168.10.31", 0, "Cached"),
    ("s.koch", "192.168.10.44", 2, "Classic"),
    ("t.hofmann", "192.168.10.52", 3, "Cached"),
    ("l.richter", "10.20.1.15", 1, "Cached"),
    ("k.braun", "10.20.1.33", 12, "Cached"),
    ("e.vogel", "10.20.1.40", 22, "Cached"),
    # drei Benutzer auf dem Terminalserver (gleiche IP)
    ("r.fuchs", "192.168.10.5", 0, "Online"),
    ("c.peters", "192.168.10.5", 1, "Online"),
    ("d.keller", "192.168.10.5", 2, "Online"),
]
zeilen = []
for user, ip, alter, modus in outlook:
    guid = "%032x" % random.getrandbits(128)
    for k in range(random.randint(4, 40)):
        zeilen.append(f"{t(alter, k * 3)},{k},0,/o=Firma/ou=Exchange Administrative Group (FYDIBOHF23SPDLT)/cn=Recipients/cn={guid}-{user},,"
                      f"OUTLOOK.EXE,16.0.18227.20162,,::1,,10.0.0.5,MapiHttp")
zeilen.sort()
with open(os.path.join(ziel, "RpcClientAccess", "RCA_demo.LOG"), "w", newline="") as f:
    f.write(rca_hdr + "\r\n".join(zeilen) + "\r\n")

# --- OWA / Handy (HttpProxy) ---
felder = ("DateTime,RequestId,MajorVersion,MinorVersion,BuildVersion,RevisionVersion,ClientRequestId,Protocol,UrlHost,"
          "UrlStem,ProtocolAction,AuthenticationType,IsAuthenticated,AuthenticatedUser,Organization,AnchorMailbox,UserAgent,"
          "ClientIpAddress,ServerHostName,HttpStatus").split(",") + [f"Feld{i}" for i in range(20, 64)] + ["UrlQuery"]
idx = {n: i for i, n in enumerate(felder)}
proxy_hdr = "#Software: Microsoft Exchange Server\r\n#Log-type: HttpProxy Logs\r\n#Fields: " + ",".join(felder) + "\r\n"


def proxy(ts, proto, ok, user, ua, ip, status="200", query="", anchor=""):
    r = [""] * len(felder)
    r[idx["AnchorMailbox"]] = anchor
    r[idx["DateTime"]], r[idx["Protocol"]], r[idx["IsAuthenticated"]] = ts, proto, "True" if ok else "False"
    r[idx["AuthenticatedUser"]], r[idx["UserAgent"]], r[idx["ClientIpAddress"]] = user, ua, ip
    r[idx["HttpStatus"]], r[idx["UrlQuery"]] = status, query
    # Wie Exchange: Felder mit Komma oder Anführungszeichen in Anführungszeichen setzen
    return ",".join('"' + v.replace('"', '""') + '"' if ("," in v or '"' in v) else v for v in r)


edge = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 Edg/131.0"
safari = "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_5) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Safari/605.1.15"
owa = [
    proxy(t(0, 30), "Owa", True, "FIRMA\\m.schneider", edge, "192.168.10.23"),
    proxy(t(2), "Owa", True, "FIRMA\\p.zimmer", edge, "91.64.12.7"),
    proxy(t(4), "Owa", True, "FIRMA\\h.krause", safari, "84.22.1.9"),
    proxy(t(1), "Owa", True, "FIRMA\\n.lang", edge, "45.83.12.7"),
    proxy(t(0, 5), "Owa", True, "FIRMA\\HealthMailbox7f3a1c2b", "AMProbe/Local/ClientAccess", "127.0.0.1"),
]
# Passwort-Spraying von einer IP auf viele Konten
owa += [proxy(t(0, i * 7), "Owa", False, f"FIRMA\\konto{i}", "python-requests/2.31", "185.220.101.7", "401") for i in range(25)]
with open(os.path.join(ziel, "Owa", "HttpProxy_demo.LOG"), "w", newline="") as f:
    f.write(proxy_hdr + "\r\n".join(owa) + "\r\n")

eas = [
    # Outlook-App mit altem Passwort: Fehlanmeldungen über zwei Microsoft-Server (40.104.x)
    *[proxy(t(0, i * 40), "Eas", False, "FIRMA\\r.berger", "Outlook-iOS-Android/1.0", f"40.104.{129 + i % 2}.13", "401",
            "?Cmd=Ping&DeviceType=Outlook") for i in range(60)],
    proxy(t(3), "Eas", True, "a.becker@firma.de", "Apple-iPhone15C2/2201.100", "80.187.112.4", query="?Cmd=Ping&DeviceType=iPhone"),
    proxy(t(9), "Eas", True, "FIRMA\\j.wolf", "Android-SAMSUNG-SM-S911B/101.10", "176.3.45.9", query="?Cmd=Sync&DeviceType=SAMSUNGSMS911B"),
    proxy(t(6), "Eas", True, "FIRMA\\k.braun", "Outlook-iOS-Android/1.0", "52.98.3.11", query="?Cmd=Ping&DeviceType=Outlook"),
]
with open(os.path.join(ziel, "Eas", "HttpProxy_demo.LOG"), "w", newline="") as f:
    f.write(proxy_hdr + "\r\n".join(eas) + "\r\n")

# EWS: viel Office-Nebenverkehr (wird ausgefiltert), Überwachung, dazu echte EWS-Clients
office = "Microsoft Office/16.0 (Windows NT 10.0; Microsoft Outlook 16.0.18227; Pro)"
ews = [proxy(t(0, i * 20), "Ews", True, "FIRMA\\a.becker", office, "192.168.10.31", anchor="Sid~S-1-5-21-1-2-3-1100") for i in range(40)]
ews += [
    proxy(t(0, 10), "Ews", True, "FIRMA\\HealthMailbox7f3a1c2b", "AMProbe/Local/ClientAccess", "127.0.0.1"),
    proxy(t(1), "Ews", True, "FIRMA\\t.vogel", "curl/8.13.0", "192.168.10.77", anchor="Smtp~verwaltung@firma.de"),
    proxy(t(2), "Ews", True, "FIRMA\\h.krause", "MacOutlook/16.92.24121512 (Intelx64 Mac OS X 15.1.1)", "192.168.10.45", anchor="Smtp~h.krause@firma.de"),
    proxy(t(3), "Ews", True, "FIRMA\\h.krause", "Mac OS X/14.5 (23F79); ExchangeWebServices/11.0 (300); Mail/16.0 (3774.600.62) und noch mehr Text", "192.168.10.46", anchor="Smtp~verwaltung@firma.de"),
    proxy(t(4), "Ews", True, "S-1-5-21-2165929637-2040929125-407340347-15208", "ASProxy/CrossForest (EmailDomain; ; 15.21.0688.009; MailTips)", "40.105.59.221", anchor="Smtp~rechnung@firma.de"),
    proxy(t(25), "Ews", True, "FIRMA\\svc-scan", "ExchangeServicesClient/15.0.913.15", "192.168.10.5", anchor="Smtp~info@firma.de"),
]
with open(os.path.join(ziel, "Ews", "HttpProxy_demo.LOG"), "w", newline="") as f:
    f.write(proxy_hdr + "\r\n".join(ews) + "\r\n")

# Outlook über MAPI/HTTP: echte Client-IP im Frontend-Log HttpProxy\Mapi
outlook_ua = "Microsoft Office/16.0 (Windows NT 10.0; Microsoft Outlook 16.0.18227; Pro)"
mapi = []
for user, ip, alter, _ in outlook:
    for k in range(random.randint(4, 30)):
        mapi.append(proxy(t(alter, k * 3), "Mapi", True, f"FIRMA\\{user}", outlook_ua, ip))
    mapi.append(proxy(t(alter), "Mapi", False, "", outlook_ua, ip, "401"))  # NTLM-Aushandlung, wird ignoriert
mapi.sort()
with open(os.path.join(ziel, "Mapi", "HttpProxy_demo.LOG"), "w", newline="") as f:
    f.write(proxy_hdr + "\r\n".join(mapi) + "\r\n")
print("Demo-Logs in", ziel)

# Outlook-Modus: MapiHttp\Mailbox (Kopfzeile ohne '#' vorweg, ClientMode als Zahl: 1 = Online, 2 = Cached)
mb_felder = ("DateTime,RequestId,MapiRequestId,ClientRequestId,RequestType,HttpStatusCode,ResponseCode,StatusCode,ReturnCode,"
             "TotalRequestLatency,DeploymentRing,MajorVersion,MinorVersion,BuildVersion,RevisionVersion,AuthenticatedUserEmail,UPN,"
             "Puid,TenantGuid,MailboxId,MDBGuid,ActAsUserEmail,ClientIP,SourceCafeServer,EdgeInfo,NetworkDeviceInfo,SessionCookie,"
             "SequenceCookie,MapiClientInfo,ClientSoftware,ClientSoftwareVersion,ClientMode,AuthenticationType,AuthModuleLatency,"
             "LiveIdBasicLog,LiveIdBasicError,LiveIdNegotiateError,OAuthLatency,OAuthError,OAuthErrorCategory,OAuthExtraInfo,"
             "AuthenticatedUser,RopIds,OperationSpecific,GenericInfo,GenericErrors").split(",")
mi = {n: i for i, n in enumerate(mb_felder)}

def guid(name):
    import hashlib
    h = hashlib.md5(name.encode()).hexdigest()
    return f"{h[:8]}-{h[8:12]}-{h[12:16]}-{h[16:20]}-{h[20:32]}"

# Wer öffnet zusätzlich welche Postfächer (Demo)
zusatz = {
    "j.wolf": [guid("Beratungsstelle"), guid("Verwaltung")],
    "a.becker": [guid("Verwaltung")],
    "m.schneider": [guid("Info"), guid("Raum Konferenz"), "a" * 8 + "-0000-0000-0000-000000000000"],
    "c.peters": [guid("Archiv:c.peters")],
}
with open(os.path.join(ziel, "verzeichnis.tsv"), "w") as f:
    for u, ip, alter, modus in outlook:
        f.write(f"{guid(u)}\t1\tFIRMA\\{u}\t{u.split('.')[1].capitalize()}, {u[0].upper()}.\t{u}@firma.de\n")
    f.write(f"A{guid('Archiv:c.peters')}\t1\tFIRMA\\c.peters\tPeters, C.\tc.peters@firma.de\n")
    f.write(f"{guid('Beratungsstelle')}\t2\tALTDOM\\beratungsstelle\tBeratungsstelle\tberatungsstelle@firma.de\n")
    for u in ["h.krause", "t.vogel"]:
        f.write(f"{guid(u)}\t1\tFIRMA\\{u}\t{u.split('.')[1].capitalize()}, {u[0].upper()}.\t{u}@firma.de\n")
    for n, typ in [("Verwaltung", 4), ("Info", 4), ("Raum Konferenz", 16)]:
        f.write(f"{guid(n)}\t{typ}\t\t{n}\t{n.lower().replace(' ', '.')}@firma.de\n")
mb = []
for user, ip, alter, modus in outlook:
    r = [""] * len(mb_felder)
    r[mi["DateTime"]], r[mi["AuthenticatedUserEmail"]], r[mi["ClientIP"]] = t(alter), f"FIRMA\\{user}", ip
    r[mi["ClientSoftware"]], r[mi["ClientSoftwareVersion"]] = "OUTLOOK.EXE", "16.0.18227.20162"
    r[mi["ClientMode"]], r[mi["AuthenticatedUser"]] = ("2" if modus == "Cached" else "1"), "Anonymous"
    # eigenes Postfach plus freigegebene (GUIDs passend zu tools/demo-verzeichnis.tsv)
    for g in [guid(user)] + zusatz.get(user, []):
        r[mi["MailboxId"]] = g + "@firma.de"
        mb.append(",".join(r))
with open(os.path.join(ziel, "MapiMailbox", "MapiHttp_demo.LOG"), "w", newline="") as f:
    f.write(",".join(mb_felder) + "\r\n#Software: Microsoft Exchange Server\r\n#Log-type: MapiHttp Logs\r\n#Fields: "
            + ",".join(mb_felder) + "\r\n" + "\r\n".join(mb) + "\r\n")

# Nachrichtenverfolgung (Reiter „SMTP-Einlieferung“)
os.makedirs(os.path.join(ziel, "MsgTrk"), exist_ok=True)
trk_felder = ("date-time,client-ip,client-hostname,server-ip,server-hostname,source-context,connector-id,source,event-id,"
              "internal-message-id,message-id,network-message-id,recipient-address,recipient-status,total-bytes,recipient-count,"
              "related-recipient-address,reference,message-subject,sender-address,return-path,message-info,directionality,"
              "tenant-id,original-client-ip,original-server-ip,custom-data").split(",")
ti = {n: i for i, n in enumerate(trk_felder)}


def trk(ts, conn, src, ev, richtung, orig, sender, betreff, anz=1):
    r = [""] * len(trk_felder)
    r[ti["date-time"]], r[ti["client-ip"]], r[ti["client-hostname"]] = ts, "10.10.7.5", "Exchange19.firma.local"
    r[ti["connector-id"]], r[ti["source"]], r[ti["event-id"]] = conn, src, ev
    r[ti["directionality"]], r[ti["original-client-ip"]], r[ti["sender-address"]] = richtung, orig, sender
    r[ti["message-subject"]], r[ti["recipient-count"]] = betreff, str(anz)
    return ",".join('"' + v.replace('"', '""') + '"' if ("," in v or '"' in v) else v for v in r)


trk_hdr = "#Software: Microsoft Exchange Server\r\n#Version: 15.02.1544.004\r\n#Log-type: Message Tracking Log\r\n#Fields: " + ",".join(trk_felder) + "\r\n"
zeilen = [trk(t(5 + 7 * i), "EXCHANGE19\\Client Proxy EXCHANGE19", "SMTP", "RECEIVE", "Originating", "10.10.7.113", "scanin@firma.de", f"Scan von KM_C300i ({i})") for i in range(8)]
zeilen += [trk(t(40), "EXCHANGE19\\Client Proxy EXCHANGE19", "SMTP", "RECEIVE", "Originating", "10.10.7.120", "scanin@firma.de", "Scan von KM_C250i")]
zeilen += [trk(t(12 + 30 * i), "EXCHANGE19\\Default EXCHANGE19", "SMTP", "RECEIVE", "Incoming", "192.168.10.90", "kopierer-eg@firma.de", "Fax-Eingang", 1) for i in range(3)]
zeilen += [trk(t(65), "EXCHANGE19\\Scanner extern", "SMTP", "RECEIVE", "Originating", "203.0.113.66", "a.becker@firma.de", "Angebot", 3)]
# soll NICHT erscheinen: normale Outlook-Mails (Postfachdienst -> Transport über Default, mit PC-IP)
zeilen += [trk(t(2 + i), "EXCHANGE19\\Default EXCHANGE19", "SMTP", "RECEIVE", "Originating", f"192.168.10.{30 + i}", f"user{i}@firma.de", "AW: Termin") for i in range(6)]
# soll NICHT erscheinen: Internet-Post, interner Spamfilter mit fremden Absendern, Outlook-Mails, Zustellungen
zeilen += [trk(t(3 + i), "EXCHANGE19\\Default EXCHANGE19", "SMTP", "RECEIVE", "Incoming", "198.51.100.100", f"news{i}@extern.de", "Newsletter") for i in range(5)]
zeilen += [trk(t(4), "EXCHANGE19\\Default EXCHANGE19", "SMTP", "RECEIVE", "Incoming", "192.168.10.2", "info@lieferant.de", "Rechnung")]
zeilen += [trk(t(6), "", "STOREDRIVER", "RECEIVE", "Originating", "", "j.wolf@firma.de", "Outlook-Mail")]
zeilen += [trk(t(6), "", "SMTP", "SEND", "Originating", "", "j.wolf@firma.de", "Outlook-Mail")]
with open(os.path.join(ziel, "MsgTrk", "MSGTRK2026120313-1.LOG"), "w", newline="") as f:
    f.write(trk_hdr + "\r\n".join(zeilen) + "\r\n")
with open(os.path.join(ziel, "MsgTrk", "MSGTRKMD2026120313-1.LOG"), "w", newline="") as f:
    f.write(trk_hdr + trk(t(2), "X\\Default", "SMTP", "RECEIVE", "Originating", "10.66.66.66", "falsch@firma.de", "darf nicht erscheinen") + "\r\n")
