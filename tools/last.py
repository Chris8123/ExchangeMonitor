#!/usr/bin/env python3
"""Lastdaten für Mess- und Leistungstests: große Logs wie auf einem Server mit vielen Benutzern.

Aufruf: python3 tools/last.py <Zielordner> [Benutzer] [MB je Datei]
Erzeugt HttpProxy\\Mapi, MapiHttp\\Mailbox, Owa, Eas und Ews mit erfundenen Daten.
"""
import datetime as dt
import os
import random
import sys

ziel = sys.argv[1] if len(sys.argv) > 1 else "last"
benutzer = int(sys.argv[2]) if len(sys.argv) > 2 else 1000
mb_je_datei = int(sys.argv[3]) if len(sys.argv) > 3 else 8
random.seed(7)
now = dt.datetime.now(dt.timezone.utc)

felder = ("DateTime,RequestId,MajorVersion,MinorVersion,BuildVersion,RevisionVersion,ClientRequestId,Protocol,UrlHost,"
          "UrlStem,ProtocolAction,AuthenticationType,IsAuthenticated,AuthenticatedUser,Organization,AnchorMailbox,UserAgent,"
          "ClientIpAddress,ServerHostName,HttpStatus").split(",") + [f"Feld{i}" for i in range(20, 64)] + ["UrlQuery"]
idx = {n: i for i, n in enumerate(felder)}
kopf = "#Software: Microsoft Exchange Server\r\n#Log-type: HttpProxy Logs\r\n#Fields: " + ",".join(felder) + "\r\n"
fueller = ["mbx01.firma.local", "Negotiate", "BackEnd=mbx02.firma.local", "15.2.1544.14", "OK", "ServerLocatorCall=1;",
           "CoreLatency=12;RoutingLatency=1;", "", "", "Cookie", "Server", "0", "1", "True"]

users = [f"user{i:04d}" for i in range(benutzer)]
ips = {u: f"10.{i // 250}.{i % 250 // 10}.{10 + i % 200}" for i, u in enumerate(users)}
outlook_ua = "Microsoft Office/16.0 (Windows NT 10.0; Microsoft Outlook 16.0.18227; Pro)"
eas_ua = "Apple-iPhone15C2/2205.240"
edge = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 Edg/131.0"


def zeit(sek):
    return (now - dt.timedelta(seconds=sek)).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"


def proxy(ts, proto, user, ua, ip, status="200", query="", anchor=""):
    r = [random.choice(fueller) for _ in felder]
    r[idx["DateTime"]], r[idx["Protocol"]], r[idx["IsAuthenticated"]] = ts, proto, "True" if status == "200" else "False"
    r[idx["AuthenticatedUser"]], r[idx["UserAgent"]], r[idx["ClientIpAddress"]] = user, ua, ip
    r[idx["HttpStatus"]], r[idx["UrlQuery"]], r[idx["AnchorMailbox"]] = status, query, anchor
    r[idx["RequestId"]] = "%032x" % random.getrandbits(128)
    return ",".join('"' + v.replace('"', '""') + '"' if ("," in v or '"' in v) else v for v in r)


def dateien(ordner, n, zeile):
    os.makedirs(os.path.join(ziel, ordner), exist_ok=True)
    groesse = mb_je_datei * 1024 * 1024
    for k in range(n):
        # Datei k deckt die Stunde k (rückwärts) ab
        zeilen, laenge = [], 0
        while laenge < groesse:
            z = zeile(k * 3600 + 3600 - laenge * 3600 // groesse)
            zeilen.append(z)
            laenge += len(z) + 2
        with open(os.path.join(ziel, ordner, f"HttpProxy_{k:03d}.LOG"), "w", newline="") as f:
            f.write(kopf + "\r\n".join(zeilen) + "\r\n")


dateien("Mapi", 24, lambda s: proxy(zeit(s), "Mapi", f"FIRMA\\{(u := random.choice(users))}", outlook_ua, ips[u]))
dateien("Owa", 6, lambda s: proxy(zeit(s), "Owa", f"FIRMA\\{(u := random.choice(users[:300]))}", edge, ips[u]))
dateien("Eas", 6, lambda s: proxy(zeit(s), "Eas", f"FIRMA\\{(u := random.choice(users[:600]))}", eas_ua,
                                  f"80.187.{random.randint(0, 255)}.{random.randint(1, 254)}", query=f"?Cmd=Sync&User={u}&DeviceType=iPhone"))
dateien("Ews", 6, lambda s: proxy(zeit(s), "Ews", f"FIRMA\\{(u := random.choice(users))}", "MacOutlook/16.92 (Intelx64 Mac OS X 15.1.1)",
                                  ips[u], anchor=f"Smtp~{u}@firma.de"))
print("Lastdaten in", ziel)
