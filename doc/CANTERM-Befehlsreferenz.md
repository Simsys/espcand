# CANterm – Hilfe

Stand: 16.12.2026 · einschließlich Skript-, Elster- und Replay-Patches


## 1. Übersicht 

```
┌ Received CAN Messages ────────────┐┌ Tecalor Live Data ───────────────┐
│                                   ││Aussen IST           ---          │
│                                   ││Vorlauf IST          ---          │
│                                   ││Puffer SOLL *        ---          │
│                                   ││Ruecklauf SOLL *     ---          │
│                                   ││Ruecklauf IST        ---          │
│                                   ││Warmwasser IST       ---          │
│                                   ││Warmwasser SOLL      ---          │
│                                   ││Raum SOLL eff.       ---          │
│                                   ││Raum IST             ---          │
│                                   ││Ladepumpe            ---          │
│                                   ││WW-Anforderung?      ---          │
└───────────────────────────────────┘└──────────────────────────────────┘
┌ Commands and Messages ────────────────────────────────────────────────┐
│<Connecting; replay,<file>[,<speed>] works offline>                    │
│<Reconnected>                                                          │
│=> $canstate,active,0,0                                                │
│                                                                       │
└───────────────────────────────────────────────────────────────────────┘
┌ User Input ───────────────────────────────────────────────────────────┐
│                                                                       │
└───────────────────────────────────────────────────────────────────────┘
```
Die CANterm Oberfläche gliedert sich in 4 Teilbereiche:
- *Received CAN Messages* Hier werden Empfangene und gesendete CAN Telegramme angezeigt. Der Inhalt
  dies Fensters kann mit Zeitstempeln auch gelogt werden.
- *Tecalor Live Data* Anzeige der Livewerte interpretiert, mit automatisch ausgerichteten Namens-, Wert- und Einheitenspalten.
- *Commands and Messages* Informationen und Nachrichten vom verbunden ESP Device oder CANterm selbst.
- *User Input* Eingabezeile


## 2. Bedienung

Befehle in CANterm ohne führendes `$` eingeben und mit Enter bestätigen. CANterm ergänzt `$` und einen Zeilenumbruch (LF) für die TCP-Übertragung. Direkte TCP-Clients müssen beides selbst ergänzen. Lokale Befehle werden nicht übertragen. Die Zieladresse einschließlich TCP-Port steht in `config.toml`.

| Befehl / Taste | Funktion |
|---|---|
| F1 / Esc | Formatierte Hilfe öffnen / schließen. |
| ↑ / ↓, PageUp / PageDown | Hilfe scrollen. |
| Home / End | Anfang / Ende der Hilfe. |
| `help` | Zeigt die in `config.toml` definierten Makros an. |
| `echo` | Prüft die TCP-Kommunikation; Antwort `$echo`. |
| Enter | Eingabe abschließen und ausführen. |
| Strg+C | CANterm beenden. |
| Pfeil links/rechts, Backspace | Eingabe bearbeiten. |

F1 öffnet die beim Build eingebundene Markdown-Referenz. F1 oder Esc schließt sie. CAN-Empfang, Logging, Skripte, Scanner und Replay laufen weiter. F6 und F7 bleiben auch in der Hilfe aktiv. Die normale Eingabe bleibt erhalten. Nach Änderungen an dieser Datei CANterm neu bauen.

## 3 Kommunikation mit dem Remote System (ESP32 am CAN Bus)

### 3.1 CAN-Telegramme senden

```text
fts,<ID>,<Info>,<Daten>
fts,123,7,11223344556677
```

Alle drei Felder sind hexadezimal, ohne `0x`, vorzugsweise mit Kleinbuchstaben. Die Daten bestehen aus zwei Hex-Zeichen je Byte. Das Info-Byte enthält die Datenlänge (DLC, Bits 0–3, 0 bis 8), Bit 6 für Remote-Frames und Bit 7 für Extended-IDs. Bits 4 und 5 bleiben null.

| Beispiel | Bedeutung |
|---|---|
| `fts,123,7,11223344556677` | Standard-ID 0x123, sieben Datenbytes. |
| `fts,123,2,aabb` | Standard-ID 0x123, zwei Datenbytes. |
| `fts,1234567,82,aabb` | Extended-ID 0x1234567, zwei Datenbytes. |
| `fts,123,42,` | Standard-Remote-Frame mit DLC 2, ohne Nutzdaten. |

Standard-IDs: 0 bis 0x7FF; Extended-IDs: 0 bis 0x1FFFFFFF. Nur gültige IDs und DLC-Werte verwenden. `$txok,123` bestätigt den CAN-Sendevorgang, nicht die Verarbeitung durch die Zielanwendung. `$txerr,...` meldet einen Sendefehler.

**Hinweis:** An der Wärmepumpe nur verifizierte Telegramme senden. Bei Bitfehlern weitere Sendeversuche zunächst einstellen.

#### Diagnose: TXD/RXD aufzeichnen

```text
capture,<ID>,<DLC>,<Daten>
capture,123,7,11223344556677
capture,680,7,6101fa000b0000
```

Der Befehl entspricht einem einzelnen `fts`-Auftrag mit zusätzlicher
digitaler Aufzeichnung von TXD (GPIO3) und RXD (GPIO2). Nur Standard-
Datenframes und 20 kbit/s werden akzeptiert. Der CAN-Controller muss
error-active sein. Normale CAN-Wiederholungen bleiben möglich.

CANterm speichert die Messung automatisch als `capture-<Zeit>-<Nr>.csv`
im aktuellen Verzeichnis, auch ohne aktives Logging. Das Datenformat
enthält eine gemeinsame Zeitachse in Mikrosekunden, beide Pegel und
die maximale zeitliche Unsicherheit der jeweiligen Abtastung. Fünf
Sekunden ohne weitere Messdaten oder ein TCP-Verbindungsabbruch führen
zur Kennzeichnung einer begonnenen Datei als unvollständig.

Zuerst am isolierten USB-CAN-Adapter testen, bei gestopptem Poller
(`poll,stop`) und ohne Skript, Scanner oder Schreibvorgang. An der
Wärmepumpe nur eine bestätigte Leseanfrage verwenden, keine Testdaten
oder Schreibversuche. Bei Fehlern nicht wiederholt senden.

Die Abtastung beginnt vor dem Sendeauftrag und endet etwa 10 ms nach
dem ersten beobachteten dominanten TXD-Pegel bzw. nach spätestens
ca. 25 ms. Der erste dominante TXD-Pegel muss bei aktivem Bus nicht der
SOF des eigenen Frames sein (ACK oder Error Frame möglich).
Interrupts bleiben aktiv; Lücken größer als 10 µs werden auch ohne
Pegelwechsel gespeichert. Die Messung bildet keine analoge Busspannung
ab und kann bei einer Unterbrechung kurze Pegelwechsel verpassen.

CSV-Spalten:

| Spalte | Bedeutung |
|---|---|
| sequence | Fortlaufende Nummer ab 0. |
| time_us | Zeit seit Beginn der Messung in µs. |
| txd | TXD-Pegel, 0 dominant, 1 rezessiv. |
| rxd | RXD-Pegel, 0 dominant, 1 rezessiv. |
| gap_us | Konservative Zeitspanne seit der vorherigen Abtastung; nicht Pulsdauer. |

Die Kommentarzeilen am Dateianfang enthalten das gesendete Telegramm,
Status, Triggerzeit und größte Abtastlücke. `complete=true` bedeutet
vollständige Übertragung einer regulär beendeten Aufnahme, nicht
Lückenfreiheit. Bei `initial_low`, `no_trigger`, `short` oder
`truncated` ist die Aufnahme nur eingeschränkt auswertbar.
Die Funktion verändert weder das CAN-Timing noch die Flash-Konfiguration.

#### Passive Messung der Bus-Baudrate

```text
capture,rx
```

Der ESP wechselt vorübergehend in den TWAI-Listen-only-Modus. Während
dieser Messung erzeugt er weder CAN-Sendetelegramme noch ACK- oder
Error-Frames. Auf RXD-Aktivität wird bis zu drei Sekunden gewartet;
danach werden ungefähr 20 ms digital aufgezeichnet. Je nach Buslast
enthält die Aufzeichnung Teile eines oder mehrerer Telegramme.
Der Telegrammanfang bzw. erste Puls kann fehlen oder verkürzt sein,
weil der Trigger auf einen bereits niedrigen RXD-Pegel reagieren kann.
Für die Baudratenbestimmung sind die inneren Flankenabstände maßgeblich.

CANterm speichert die Aufnahme im bestehenden CSV-Format mit
`# frame=rx`. Die Zeitstempel sind in µs; Bereiche mit Abtastlücken
und der erste/letzte Puls sind bei der Bitdauerbestimmung auszuschließen.

Anschließend (auch bei Timeout) wird der Controller mit dem zuvor
aktiven Bittiming in den Normalmodus zurückgeschaltet. Das Timing
im Flash bleibt unverändert. Die Neuinitialisierung setzt die
CAN-Fehlerzähler zurück; die Weiterleitung normaler Empfangsframes
ist während der Messung unterbrochen.

Nur auf dem bestehenden Bus mit weiteren aktiven Teilnehmern verwenden:
Der ESP bestätigt in Listen-only keine Telegramme. Poller, Scanner und
Skripte vorher stoppen. Bei `no_rx_activity` war innerhalb der Wartezeit
kein dominanter RXD-Pegel erkennbar; in diesem Fall entsteht keine CSV.

### 3.2 Baudrate und Bittiming einstellen

| Befehl | Funktion |
|---|---|
| `canrate,B20K` | Vordefiniertes Timing für 20 kbit/s aktivieren. |
| `cantiming?` | Aktuell wirksames Timing abfragen. |
| `cantiming,250,13,2,2,0` | Individuelles Timing unmittelbar aktivieren. |
| `cantiming,default` | Firmware-Standardtiming aktivieren; Flash bleibt unverändert. |
| `canreset` | CAN-Controller mit dem aktuellen Timing neu initialisieren. Kein ESP32-Neustart. |

Zulässige Baudraten für `canrate`: `B10K`, `B20K`, `B50K`, `B100K`, `B125K`, `B250K`, `B500K`, `B1000K` (Großschreibung beachten).

#### Individuelles Timing

```text
cantiming,<Prescaler>,<TSEG1>,<TSEG2>,<SJW>,<TripleSampling>
```

Alle Werte dezimal. Die Validierung im Patch akzeptiert:

| Parameter | Zulässige Werte / Bedeutung |
|---|---|
| Prescaler | 2–256, gerade; darüber bis 512, durch 4 teilbar. |
| TSEG1 | 1–16 Time Quanta (TQ). |
| TSEG2 | 1–8 TQ. |
| SJW | 1–4 TQ, höchstens TSEG2. |
| TripleSampling | 0 = einfach, 1 = dreifach (TSEG1 mindestens 2). |

Diese Grenzen beschreiben die Softwarevalidierung, nicht eine Garantie für jedes Hardware-Timing.

Bei 80 MHz TWAI-Takt und physischen Timing-Werten gilt:

- Baudrate = 80 MHz / (Prescaler × (1 + TSEG1 + TSEG2))
- Sample Point = (1 + TSEG1) / (1 + TSEG1 + TSEG2) × 100 %

| Einstellung für 20 kbit/s | Kommando |
|---|---|
| Bisheriges Timing, 80 % Sample Point | `cantiming,200,15,4,3,0` |
| Experimentelles Timing, 87,5 % Sample Point | `cantiming,250,13,2,2,0` |

Antwortbeispiele: `$cantiming!,250,13,2,2,0` (Timing; bei Konfigurationsabfragen gemäß vorangehendem current/saved-Marker), `$config!,save_ok` (Speicherung erfolgreich). Ungültige Eingaben können `$err,ParseError` auslösen.

### 3.3 Empfangsfilter

| Befehl | Funktion |
|---|---|
| `filt?` | Alle aktiven Filter anzeigen; bei leerer Liste erfolgt keine Filterantwort. |
| `clearfilt` | Alle Positiv- und Negativfilter löschen. |
| `pfilt,<ms>,<Maske>` | Positivfilter hinzufügen; Mindestabstand je ID in Millisekunden. 0 = keine zeitliche Begrenzung. |
| `nfilt,<Maske>` | Negativfilter hinzufügen; passende IDs von der Weiterleitung ausschließen. |
| `save` | Gesamte aktuelle Konfiguration einschließlich Filter, Timing und MQTT-Einstellungen dauerhaft speichern. |

Masken: 11 Bits für Standard-IDs oder 29 Bits für Extended-IDs. `0` und `1` müssen übereinstimmen, `*` ist beliebig, `_` dient nur der Lesbarkeit. Maximal zehn Filter je Typ. Zeitbegrenzte Positivfilter verwalten bis zu 16 unterschiedliche IDs je Filter; weitere IDs können verworfen werden.

```text
clearfilt
pfilt,0,001_1000_0000
```

Nur Standard-ID 0x180 weiterleiten.

```text
pfilt,1000,011_0000_0001
nfilt,100_1000_0000
```

ID 0x301 zusätzlich mit mindestens 1000 ms Abstand zulassen; ID 0x480 ausschließen. Negativfilter haben Vorrang. Ohne Positivfilter werden alle nicht ausgeschlossenen IDs weitergeleitet. Filter wirken auf die Weiterleitung zum PC, nicht auf das Senden oder die CAN-Diagnose.

### 3.4 Speicherung und Neustart

Nach einem Neustart gilt das zuletzt gespeicherte Timing; ohne gültige gespeicherte Konfiguration das Firmware-Standardtiming. Bei älteren Flash-Konfigurationen wird das Timing aus der gespeicherten Baudrate abgeleitet. `cantiming,default` verwendet die beim Firmware-Build vorgegebene Baudrate. Es gibt keine automatische Rückkehr bei ausbleibendem CAN-Empfang.

| Parameter | Zulässige Werte / Bedeutung |
|---|---|
| `save` | Schreibt die aktuelle Konfiguration ins Flash |
| `config?` | Zeigt die aktuelle Konfiguration und den Vergleich mit Flash |
| `config,saved?` | liest die gespeicherte Konfiguration direkt aus dem Flash. Die früheren   Timing-Speicher- und Restore-Befehle entfallen.  |

Die Abfragen liefern `$config!,current` bzw. `$config!,saved`, gefolgt von `$cantiming!,...`, je einem `$pfilt,...`/`$nfilt,...` pro Filter sowie Modus, MQTT-Host-Einstellungen und Datenpunkten. Das Passwort wird nicht ausgegeben. Keine Filterzeilen bedeuten leere Filterlisten, sofern ein gültiger Datensatz ausgegeben wurde. Der Vergleich endet mit einem Status und `$config!,end`:

- `$config!,unchanged`: aktuelle und gespeicherte Werte gleich.
- `$config!,unsaved`: Werte unterscheiden sich.
- `$config!,no_valid_saved_config`: kein gültiger Flash-Datensatz; Vergleich nicht möglich.
- `$config!,flash_read_error`: Flash konnte nicht gelesen werden.
- `$config!,save_ok`: Speichern und Rücklesen erfolgreich.

CANterm zeigt diese Statusmeldungen im Befehlsfenster verständlich an; das Log enthält die Protokollzeilen mit Ausnahme maskierter MQTT-Passwörter. Fehler beim Speichern werden als `$err,...` ausgegeben. Die Konfiguration wird gemeinsam im neuen Flashbereich mit zwei Slots, Generation und CRC gesichert.

### 3.4.1 MQTT-Verbindung

MQTT und Analyse verwenden dasselbe ESP-Image. Der MQTT-Client (MQTT 3.1.1)
läuft in einem unabhängigen Task und verbindet sich im Modus `mqtt` automatisch
mit dem konfigurierten Broker. CANterm bleibt in beiden Modi zugänglich.
Im Analysemodus ist der MQTT-Client deaktiviert. Im MQTT-Modus werden die
hochgeladenen Datenpunkte unabhängig von CANterm ausgewertet und veröffentlicht.
Passiv empfangene Werte werden auch ohne CANterm erfasst. Der ESP pollt autonom
nur bei bestehender MQTT-Verbindung, aktivem CAN-Controller, Bitrate nahe 20 kbit/s
und ohne CANterm-Verbindung. Eine CANterm-Verbindung pausiert das autonome Polling;
Antworten auf erfolgreiche CANterm-Leseanfragen mit der eigenen Adresse werden
weiter ausgewertet. Nur während einer tatsächlich noch offenen autonomen
Leseanfrage (max. 2 s) kann CANterm die Meldung `mqtt_poll_pending` erhalten.
Der ESP prüft fällige Abfragen alle 5 ms und sendet nach der passenden Antwort
die nächste fällige Anfrage. Keine 600-ms-Pause, Buslastgrenze oder zusätzliche
2-s-Schutzzeit mehr. Bei einem TX-Fehler gibt es 100 ms Fehlerpause.
Ein MQTT-Schreibbefehl sendet genau ein Schreibtelegramm ohne Vor-/Rücklesen.
Der Wert wird bei erfolgreichem CAN-TX übernommen; reguläres Polling bleibt aktiv.
Home Assistant MQTT Auto Discovery ist aktiv. Automatische Zeitsynchronisation folgt später.

| Befehl | Funktion |
|---|---|
| `mode?` | Aktuell ausgewählten Modus abfragen. |
| `mode,analysis` | Analysemodus auswählen (Standard). |
| `mode,mqtt` | MQTT-Client aktivieren und automatisch verbinden. |
| `mqtt?` | Host-Konfiguration, Passwortstatus und Datenpunktanzahl anzeigen. |
| `mqtt,status?` | Verbindungszustand, letzter Fehler und Zähler abfragen. |
| `mqtt,test` | Sofortige Test-Publikation anfordern, falls verbunden. |
| `mqtt,discovery` | Alle Home Assistant Discovery-Konfigurationen erneut publizieren, falls verbunden. Automatisch bei MQTT-Verbindungsaufbau und Änderungen der Datenpunktliste. |
| `mqtt,host,<name>` | IPv4-Adresse oder DNS-Hostname setzen. |
| `mqtt,port,<port>` | Broker-Port setzen; Standard 1883. |
| `mqtt,user,<name>` | MQTT-Benutzer setzen, leer löscht ihn. |
| `mqtt,password,<passwort>` | Passwort setzen, leer löscht es. |
| `mqtt,client_id,<id>` | MQTT Client-ID setzen; Standard espcand. |
| `mqtt,topic,<prefix>` | Topic-Präfix setzen; Standard tecalor. |
| `mqtt,own_id,<hex>` | Eigene CAN-Adresse für autonome Abfragen; Standard 680. Wird auch mit mqtt,upload aus config.toml übernommen. |
| `mqtt,clear` | Broker-Einstellungen auf Standard zurücksetzen (inkl. Passwort); CAN-Adresse bleibt erhalten. |
| `mqtt,upload` | Lokaler CANterm-Befehl: aktuelle tecalor.toml und eigene CAN-Adresse vollständig hochladen. |
| `mqtt-data?` | Alle aktiven Datenpunktdefinitionen anzeigen. |
| `mqtt-data,count?` | Anzahl und Kapazität anzeigen (zunächst maximal 32). |
| `mqtt-data,delete,<name>` | Einen Datenpunkt löschen. |
| `mqtt-data,clear` | Alle Datenpunkte löschen. |
| `save` | Alles gemeinsam und dauerhaft speichern. |
| `config?` / `config,saved?` | Aktive bzw. gespeicherte Konfiguration vergleichen. |

Beispiel für einen ersten Test:

```text
poll,stop
mode,analysis
mqtt,host,192.168.1.10
mqtt,port,1883
mqtt,user,espcand
mqtt,client_id,tecalor
mqtt,topic,tecalor
# Passwort separat in CANterm eingeben:
# mqtt,password,<Passwort>
mode,mqtt
mqtt,status?
mqtt,test
mqtt,status?
save
config,saved?
```

Die Beispieladresse muss durch die eigene Broker-Adresse ersetzt werden.
Die Client-ID muss innerhalb des Brokers eindeutig sein. Zeilen mit # sind
Hinweise, keine Eingabebefehle. Bei einem Broker ohne Anmeldung Benutzer
und Passwort leer lassen; ansonsten beides konfigurieren. Ein Passwort
ohne Benutzernamen wird nicht übertragen. Das Passwort ggf. separat eingeben. Die Eingabe wird in CANterm maskiert;
Befehlsfenster und Logging enthalten nur einen Platzhalter. Abfragen liefern
ausschließlich `password_set,0` bzw. `password_set,1`. Das bestehende TCP-Protokoll
hat jedoch weder Authentifizierung noch Verschlüsselung, auch die MQTT-Verbindung
ist unverschlüsselt (kein TLS), und der Flash speichert die Zugangsdaten
unverschlüsselt. Nur in einem vertrauenswürdigen
lokalen Netz verwenden; keine Weiterleitung des TCP-Ports ins Internet.
Ein gespeichertes Passwort wird durch Löschen und `save` logisch entfernt,
kann aber im älteren Flash-Slot noch vorhanden sein.

MQTT-Statusbeispiel:

```text
$mqtt!,status,connected,none,1,1,2
```

Die Felder nach status sind Zustand, letzter Fehler, Anzahl Verbindungsversuche,
angenommene MQTT-Verbindungen (CONNACK) und bestätigte Testpublikationen (PUBACK).
Die Zähler gelten seit ESP-Neustart. Zustände: disabled, no_host, no_user,
starting, waiting_network, resolving, connecting, handshake, connected, retry.
Beispiele für Fehler: dns_error, dns_timeout, tcp_connect, credentials,
unauthorized, receive_timeout. Bei Fehlern erfolgt nach einem begrenzten
Abbruch ein erneuter Verbindungsversuch (5 s Wartezeit); alle Netzwerkoperationen
haben Timeouts. Änderungen am aktiven Brokerprofil oder Modus wirken sofort
(auch ohne save). Nur save macht sie dauerhaft.

| MQTT-Topic (Standardpräfix tecalor) | Inhalt |
|---|---|
| `tecalor/availability` | online/offline, retained, QoS 1; offline ist das Last Will beim Broker. |
| `tecalor/data/<name>` | Formatierter Datenpunkt, retained, QoS 1; nur bei gültigem Wert. |
| `tecalor/valid/<name>` | Einzelpunkt-Status online/offline, retained, QoS 1. |
| `tecalor/test` | Testzähler nur auf mqtt,test; nicht retained, QoS 1. |
| `tecalor/connection` | Verbindungszähler seit Boot, Versuche, letzter Fehler; bei erfolgreicher Verbindung, retained. |

Das Last Will wird auch beim Abschalten/Ändern des MQTT-Modus durch Abbruch
der alten TCP-Verbindung ausgelöst. Bei Netzverlust kann die Offline-Meldung
bis zum Broker-Keepalive-Timeout dauern. Bei einer fehlenden PUBACK-Bestätigung
kann eine Testnummer beim Reconnect erneut erscheinen.
`mqtt,test` quittiert die Anforderung mit `$mqtt!,test,queued` oder
`$mqtt!,test,not_connected`; erst der steigende PUBACK-Zähler bestätigt
die Verarbeitung durch den Broker. Ob der Subscriber das Topic erhält,
separat prüfen (Topic-/ACL-Konfiguration).

Für einen Verbindungstest mit einem bereits authentifizierten MQTT-Terminalclient
das Topic `tecalor/#` abonnieren. Bei einem Broker ohne Anmeldung:
```bash
mosquitto_sub -h BROKER_IP -p 1883 -t 'tecalor/#' -v
```
Danach mqtt,test ausführen. Im nächsten Test auf mode,analysis umschalten,
offline am Subscriber und disabled per mqtt,status? prüfen; anschließend
mode,mqtt und die neue online-Meldung prüfen. Falls gewünscht, Broker kurz
stoppen/starten, um den automatischen Reconnect zu testen.

Der Upload liest die Datei erneut, validiert alle Zeilen vor der Übertragung,
wartet auf jede Bestätigung und ersetzt die Liste erst nach erfolgreichem
Commit. Nur bei angehaltenem Poller und ohne Scan, Skript oder Schreiboperation.
Ein Fehler oder Verbindungsabbruch verwirft den Zwischenspeicher.
Bei ausbleibender Commit-Bestätigung kann die Änderung bereits übernommen
sein; bitte `mqtt-data?` prüfen. Der Upload wartet maximal 3 Sekunden pro
Bestätigung; währenddessen ist die CANterm-Eingabe kurz blockiert.
Er speichert nicht automatisch (erst `save`).

Manuelle Definitionen und Transaktionsbefehle siehe `doc/protocol.md`.
Die bisherigen CAN-Einstellungen werden beim ersten Start aus dem alten
Flashbereich übernommen, sofern noch keine gültige neue Konfiguration
existiert. Nach `save` liegen alle Einstellungen gemeinsam im neuen
Partitionseintrag espcfg (2 Slots zu 12 KiB, CRC32 und Generation).
Beim ersten Flashen muss daher die aktualisierte partitions.csv mit
übertragen werden; der bestehende Runner tut dies.

### 3.5. Diagnosemeldungen (keine Eingabebefehle)

| Meldung | Bedeutung |
|---|---|
| `$rf,301,7,c0011200df0000` | Empfangener CAN-Frame; Felder wie bei `fts`. |
| `$txok,123` | Sendevorgang erfolgreich. |
| `$txerr,123,aborted` | Sendevorgang fehlgeschlagen bzw. abgebrochen. |
| `$rxerr,overrun` | CAN-Empfangsfehler. |
| `$canstate,active,0,0` | Error-Active; TEC und REC dezimal. |
| `$canstate,passive,136,0` | Error-Passive; mindestens ein Fehlerzähler ≥128. |
| `$canstate,busoff,255,0` | Bus-Off (Zählerwerte beispielhaft). |
| `$canstate,recovering,255,0` | Bus-Off-Recovery eingeleitet. |
| `$canerr,bit,17` | Geänderter Fehlerzähler, hier 17 Bitfehler. |
| `$cantiming!,200,15,4,3,0` | Aktuelle Timing-Konfiguration. |
| `$config!,save_ok` | Gesamte Konfiguration erfolgreich gespeichert und rückgelesen. |
| `$err,ParseError` | Ungültiges Kommando oder Parameter. |
| `$err,FlashStorageError` | Fehler beim Schreiben in den Flash. |
| `$err,BufIsFull` | Puffer bzw. Filterliste voll. |
| `$err,BitrateNotSupported` | Nicht unterstützte Baudrate. |

TEC = Transmit Error Counter; REC = Receive Error Counter. Zustände und geänderte Zähler werden ungefähr alle 100 ms geprüft. Bus-Off-Recovery wird nach etwa einer Sekunde eingeleitet. Meldungen können bei voller Diagnosewarteschlange verloren gehen.

Fehlergründe für `txerr`/`rxerr` (je nach Operation): `aborted`, `timeout` (1 s Sendezeitlimit), `busoff`, `invalid_frame`, `dlc`, `length`, `overrun`, `bit`, `stuff`, `crc`, `form`, `ack`, `other`. Ein Timeout garantiert nicht, dass der Frame niemals auf dem Bus erscheint.

Zähler für `canerr`: `bit`, `form`, `stuff`, `ack`, `other`, `arbitration` (Arbitrierungsverlust), `overrun`, `queue_full`. Die Werte sind Zählerstände, keine Differenzen. Arbitrierungsverlust allein ist kein physikalischer Busfehler.

### 3.6. Interne Protokollelemente

`$magic,<Kennung>` und `$end` markieren die interne Flash-Konfiguration. Sie sind keine Bedienbefehle. `$rf` und die Diagnosemeldungen sind Ausgaben. Ein eingehendes `$err,<Fehlername>` wird von der Bridge zurückgesendet und ist kein regulärer Bedienbefehl.

## 4 Weitere Funktionen von CANterm

### 4.1 Anzeige der empfangenen Telegramme

#### 4.1.1 Elster Interpretation

Das Fenster **CAN Data Traffic** zeigt empfangene (`$rf`, blau) und zum ESP übertragene CAN-Sendebefehle (`$fts`, grün), auch bei Skripten, Scans, Polling, Schreibzugriffen und Replay. Ein Sendebefehl ist noch keine CAN-Sendebestätigung; `$txok` und `$txerr` erscheinen weiterhin im Kommandofenster. Beim Start ist **Elster Decoder** aktiv. F8 schaltet die gesamte sichtbare Telegrammhistorie zwischen Elster-Interpretation und **Raw** um; der aktive Modus steht am unteren Fensterrand. Nicht dekodierbare Telegramme bleiben im Rohformat. `elster.toml` enthält die allgemeine "Elster-Tabelle". Das Log bleibt im Rohformat. Mehrwortwerte werden noch nicht zusammengesetzt.

#### 4.1.2 Anlagenspezifische Interpretation und Funktion

`tecalor.toml` definiert die anlagenspezifische Live-Anzeige. `timeout` in `tecalor.toml` ist optional, in Sekunden (positive Ganzzahl), Standard 600. Nach Überschreiten wird der letzte Wert gelb mit `!` angezeigt; er bleibt sichtbar. Im Livebetrieb gilt monotone Laufzeit, im Replay der letzte verarbeitete Originalzeitstempel (auch TX und Diagnose). Zwischen Datensätzen, bei Pause und nach Replay-Ende bleibt die Replay-Zeit stehen. Wechsel zu live oder neues Replay setzt die Werte zurück.

Zyklische Abfragen von Werten können ebenfalls in `tecalor.toml` definiert werden. `poll,start` aktiviert, `poll,stop` deaktiviert, `poll?` zeigt kumulierte Abfragestatistik. Die Funktion ist nach Programmstart ausgeschaltet. Nur Datenpunkte mit `poll_enabled = true`
werden gelesen. Scanner, Discovery, Skript und Replay haben Vorrang; während
einer offenen Poll-Abfrage müssen andere Befehle nach Abschluss erneut eingegeben
werden. F7 stoppt Polling, wenn keine andere Funktion aktiv ist. Eine offene
Abfrage wird auch nach `poll,stop` abgeschlossen. Bei Verbindungsverlust oder
CAN-Sendefehler ist ein erneuter manueller Start erforderlich. Keine künstliche
Buslastdrosselung und keine Retries.
Manuelle Sendebefehle erfordern vorher `poll,stop`, um eine verspätete
TX-Bestätigung nicht einer automatischen Abfrage zuzuordnen.

Kontrollierte Elster-Schreibzugriffe mit `write,<Parametername>,<Wert>` (Dezimalpunkt) benötigen eine freie Live-Verbindung und `poll,stop`. Nur ausdrücklich in `tecalor.toml` mit `write_enabled = true` freigegebene Parameter (numerische Werte zusätzlich mit `write_min` und `write_max`) sind zulässig. Die Grenzen gelten in der Anzeigeeinheit. Standardmäßig ist nichts freigegeben. Die Adresse und der Index müssen vor Freigabe am Gerät verifiziert werden. Zulässige numerische Indexkandidaten: 0003, 0005–0008, 0013, 0068. Enum-Schreibzugriffe sind für FEK 301/0112 (Betriebsart) und WPM 180/025F (Kühlfreigabe) erlaubt. Keine automatische Wiederholung.

`write,cooling_enabled,on` bzw. `write,cooling_enabled,off` setzt die Flächenkühlungsfreigabe (025F, FLAECHENKUEHLUNG) auf 0100 bzw. 0000. Polling alle 300 Sekunden, Timeout 900 Sekunden. Die Freigabe zeigt nicht den tatsächlichen Kühlbetrieb an; die interne Regelung und Taupunktüberwachung bleiben unverändert.

Ablauf beim Schreiben: Ein Schreibtelegramm senden und TX-Bestätigung abwarten. Kein Vor- oder Rücklesen. Die konfigurierte CANterm-Sendesteuerung bleibt für Diagnosebefehle bestehen. F7 bricht ab; nach einem bereits gesendeten Schreibtelegramm kann die Änderung trotzdem wirksam sein. Keine automatische Rücksetzung. Die TX-Bestätigung allein ist keine Gerätebestätigung. Während der Transaktion sind andere Kommandos gesperrt. Manuelle rohe CAN-Sendebefehle bleiben Diagnosefunktionen und umgehen diese Freigabeliste.

Die 21 ausgewählten Datenpunkte verwenden englische snake_case-Namen. Alte deutsche Schreibbefehle sind nicht mehr gültig.

| Datenpunkt | Abfrageintervall (s) | Timeout (s) |
|---|---:|---:|
| `outdoor_temperature` | passiv | 400 |
| `flow_temperature` | 30 | 90 |
| `return_temperature` | passiv | 400 |
| `source_temperature` | 30 | 90 |
| `flow_target_temperature` | passiv | 540 |
| `dhw_temperature` | passiv | 400 |
| `dhw_target_temperature` | 60 | 180 |
| `room_temperature` | passiv | 120 |
| `room_effective_target_temperature` | passiv | 540 |
| `room_humidity` | passiv | 120 |
| `hot_gas_temperature` | 30 | 90 |
| `dew_point_temperature` | 60 | 180 |
| `dhw_temperature_setting` | 300 | 900 |
| `room_day_target_temperature` | 300 | 900 |
| `room_night_target_temperature` | 300 | 900 |
| `operating_mode` | 300 | 900 |
| `cooling_enabled` | 300 | 900 |
| `charging_pump_running` | passiv | 400 |
| `compressor_running` | passiv | 540 |
| `compressor_runtime` | 900 | 2700 |
| `error_code` | 60 | 180 |

Schreibbeispiele: `write,dhw_temperature_setting,47.5`, `write,room_day_target_temperature,21`, `write,room_night_target_temperature,15`, `write,operating_mode,auto` (off/auto/day/night), `write,cooling_enabled,on` (off/on). Die Laufzeit wird in Stunden ohne Offset angezeigt; die Abweichung zur WPM-Anzeige ist noch ungeklärt.

#### Datum und Uhrzeit des WPM

| Befehl | Funktion |
|---|---|
| `datetime?` | Datum und Uhrzeit des WPM lesen |
| `datetime,2026-12-18,12:30:00` | Lokales Datum und Uhrzeit manuell einstellen |
| `datetime,sync` | Lokale Systemzeit des Linux-PC übernehmen |

Vorher `poll,stop`; eine noch offene Abfrage abwarten. Die Befehle
benötigen eine freie Live-Verbindung und werden lokal von CANterm
ausgeführt (nicht in Skripten). Das Polling anschließend bei Bedarf
mit `poll,start` wieder aktivieren.

Der WPM (180) liefert Stunde/Minute in 0009 (Minute im High-Byte),
Datum in 0124/0123/0122 (Jahr ab 2000, Monat, Tag im High-Byte) und
Sekunden in 0127 (High-Byte). Das kombinierte Datum 000A ließ sich
im Versuch nicht schreiben; der Wochentag wird vom WPM selbst berechnet.

Beim Lesen wird die Minute zu Beginn und am Ende geprüft. Bei einem
Minutenwechsel wird die Lesegruppe einmal wiederholt. Beim Einstellen
werden gültige Daten der Jahre 2000–2099 akzeptiert, Schaltjahre geprüft
und abweichende Datumsfelder einzeln geschrieben und zurückgelesen.
Bei einem Monats-/Jahreswechsel wird ein Tag größer als 28 zuerst
vorübergehend auf 1 gestellt, um ungültige Zwischendaten zu vermeiden.
Stunde/Minute und Sekunden werden danach geschrieben. Die abschließende
Zeitkontrolle berücksichtigt den Zeitablauf ab dem Sekunden-Schreibauftrag
(Toleranz ±3 Sekunden). Eine erfolgreiche Meldung lautet z.B.
`<Datetime: Verified: 2026-12-18 12:30:03 (deviation +0 s)>`.

`datetime,sync` liest die lokale PC-Zeit über den Linux-Befehl `date`
(einschließlich Zeitzone/Sommerzeit des PCs) und ermittelt die Zeitfelder
erneut kurz vor dem jeweiligen Schreibauftrag. Der PC muss korrekt
synchronisiert sein. Bei einem Ziel-Minuten-/Datumswechsel zwischen
Schreibaufträgen oder einem WPM kurz vor Mitternacht wird abgebrochen;
danach den Befehl erneut ausführen. Die gesamte Transaktion ist auf
90 Sekunden begrenzt. Es gibt keine automatische tägliche Einstellung
und keine NTP-/Zeitzonenlogik auf dem ESP in diesem Stand.

Die vorhandene Elster-Sendesteuerung gilt für alle Teilaufträge.
Bei Timeout, falschem Rücklesewert, CAN-Fehler, Verbindungsabbruch oder F7
werden keine weiteren Schreibaufträge gesendet. Bereits erfolgte
Änderungen bleiben wirksam; Datum und Uhrzeit kontrollieren und
gegebenenfalls neu synchronisieren. Es erfolgt keine automatische
Rücksetzung oder Wiederholung eines Schreibzugriffs.


### 4.2 Telegrammstatistik

| Befehl / Taste | Funktion |
|---|---|
| F9 / Esc | Statistik öffnen / schließen |
| Pfeile, PageUp / PageDown, Home / End | Statistik scrollen |
| s (im Statistikfenster) | Sortierung: Adresse, Anzahl, maximales Intervall |
| `stats,save,<dateiname>` | CSV exportieren (neue Datei, kein Überschreiben) |
| `stats,clear` | Statistik zurücksetzen |

Die Statistik erfasst decodierbare empfangene Elster-Telegramme unabhängig von F8.
Gruppierung: Sender, Empfänger (einschließlich Broadcast-Gruppe), Index und Typ.
Die Tabelle zeigt Anzahl, minimale/mittlere/maximale Intervalle in Sekunden,
letzten Rohwert, Rohwertbereich (unsigned hex) und Anzahl verschiedener Rohwerte.
CSV enthält zusätzlich erste/letzte Unix-Zeit und alle Rohwerthäufigkeiten
(`HEX:Anzahl`, durch Semikolon getrennt). `8000` wird als Rohwert mitgezählt.
Leseanforderungen haben keinen Rohwert. Rückwärts laufende Zeitstempel liefern
kein Intervall. Livebetrieb verwendet PC-Empfangszeit, Replay Originalzeitstempel.
Beim Start eines Replay und beim Wechsel zurück zu live wird die Statistik gelöscht,
um Zeitachsen nicht zu vermischen. Vorher bei Bedarf exportieren. Die Statistik
bleibt nach Replay-Ende erhalten. F6/F7 funktionieren auch im Statistikfenster.
Empfang und Logging laufen weiter. Keine zusätzlichen CAN-Sendungen.

### 4.3 Logging

| Befehl | Funktion |
|---|---|
| `log,start,can.log` | Aufzeichnung starten; Datei erstellen oder an vorhandene Datei anhängen. |
| `log,stop` | Aufzeichnung beenden. |

Logging-Befehle werden manuell eingegeben, nicht innerhalb von Skripten. Die frühere Syntax mit Leerzeichen ist nicht mehr gültig. Relative Dateipfade beziehen sich auf das Arbeitsverzeichnis von CANterm. Aufgezeichnet werden empfangene CAN-Frames, CAN-Diagnosemeldungen und Timing-Status-/Speicherbestätigungen. Seit dem Skript-Patch werden auch ausgehende Befehle (`TX,`), Skriptmarkierungen (`MARK,`) und ausgewählte Verbindungsereignisse (`INFO,`) protokolliert.

```text
1797069096.961,$rf,301,7,c0011200df0000
```

Zeitstempel: Unix-Zeit in Sekunden mit drei Nachkommastellen, gemessen beim Empfang am PC, nicht am CAN-Controller. Für neue Versuche einen neuen Dateinamen wählen, um Aufzeichnungen nicht zu vermischen.

### 4.4 Replay von Logdateien

| Befehl | Wirkung |
|---|---|
| `replay,can.log` | Originalgeschwindigkeit |
| `replay,can.log,10` | Zehnfach |
| `replay,can.log,0` | Ohne zeitliche Wartezeiten |
| F6 | Pause/Fortsetzen |
| F7 | Stop |
| F8 | CAN Data Traffic: Elster Decoder / Raw |
| `live` | Nach Ende/Stop wieder verbinden |

Geschwindigkeit: 0 oder 0,01 bis 10000. Replay trennt die TCP-Verbindung und verarbeitet die aufgezeichneten Ereignisse lokal; keine CAN-Sendung. Nach Ende bleibt CANterm offline. Eingabeformat: Unix-Zeitstempel, Komma, Ereignis. Rückläufige Zeitstempel werden auf den bisherigen Zeitoffset begrenzt. ZIP-Dateien vorher entpacken. Die Verfallszeit der Live-Werte basiert weiterhin auf realer Zeit.

### 4.5 Konfigurierbare Makros

In `config.toml` lassen sich Befehlsfolgen unter `[commands]` definieren. Im Gegensatz zur interaktiven Eingabe enthalten die Makro-Kommandos das führende `$`.

```toml
[commands]
generic = { help = "Receive generic datagrams", cmds = ["$pfilt,0,1**_****_****"] }
specific = { help = "Receive specific datagrams", cmds = ["$pfilt,0,0**_****_****"] }
```

`generic` und `specific` sind Beispielmakros. Sie fügen jeweils einen Positivfilter für Standard-IDs hinzu, deren höchstes ID-Bit 1 bzw. 0 ist. Sie löschen vorhandene Filter nicht. `help` listet die konfigurierten Makros auf.

### 4.6 Steuerung per Skript

`script,<dateiname>` startet die im Skript hinterlegte Befehlsfolge bei bestehender TCP-Verbindung und gestopptem Polling (`poll,stop`; offene Abfrage abwarten). Relative Pfade beziehen sich auf das Arbeitsverzeichnis. Leerzeilen und mit `#` beginnende Zeilen werden ignoriert. Befehle ohne `$`.

```text
# Beispiel für lokalen Testbus, nicht für die Wärmepumpe
mark,Testbeginn
fts,123,7,11223344556677
wait,1000
pause,Messung kontrollieren
mark,Testende
```

`wait,<ms>` wartet bis zu 86400000 ms; `mark,<text>` protokolliert eine Markierung; `pause,<text>` wartet auf F6. F6 pausiert/reaktiviert, F7 bricht ab. Manuelle Befehle sind während eines Skripts gesperrt. Abbruch bei Verbindungsverlust, Sendefehler, Bus-Off oder fehlender TX-Bestätigung nach 3 s. Makros müssen zu genau einem Befehl expandieren. Eine TX-Bestätigung ist keine Elster-Antwort.

Alle Varianten von `scan` und `discover` können direkt im Skript stehen.
Sie werden lokal von CANterm ausgeführt und nicht als Befehle zum ESP gesendet.
Der nächste Skriptschritt beginnt erst nach vollständigem Abschluss der Suche;
zusätzliche `wait`-Befehle sind nicht notwendig.

```text
# Kühlparameter lesen
mark,Kuehlparameter WPM
scan,180,0287,0289
scan,180,025B,0264
mark,Kuehlparameter FEK
scan,301,0287,0289
scan,301,025B,0264
mark,Kuehlparameter IWS
scan,601,0287,0289
discover,301
mark,Ende
```

Jeder Scan und jede Modulerkennung erzeugt eine eigene CSV-Datei wie bei
manueller Eingabe. Bei aktivem Logging werden Start, Ende und Dateiname
als Skriptmarkierungen festgehalten. F6 pausiert weitere Abfragen und die
Skriptfortsetzung; eine bereits offene Abfrage wird abgeschlossen.
F7 bricht sowohl die Suche als auch das Skript ab. Fehler beim Starten,
CSV-Schreiben, endgültiger CAN-Sendefehler nach den Scan-Wiederholungen oder
Verbindungsverlust beenden das gesamte Skript.
Normale Datenpunkt-Timeouts trotz TX-Bestätigung und nicht unterstützte
Indizes bleiben CSV-Ergebnisse; das Skript läuft danach weiter.


### 4.7 Automatische Modulerkennung

Fragt den CAN Bus ab, um angeschlossene Module zu identifizieren.

| Befehl | Funktion |
| --- | --- |
| `discover` | 16 Adressgruppen, je 16 Adressen ab Gruppenbeginn |
| `discover,180` | Einzelne Adresse (hex) prüfen |
| `discover,full` | Alle zulässigen 11-Bit-Unicast-Adressen prüfen |

Nur bei aktiver Verbindung und gestopptem Polling. Manuell nur ohne laufenden Scan oder Skript; alternativ als sequenzieller Skriptschritt. Die eigene
Adresse (`own_can_id`) und Broadcast-Adressen werden ausgelassen. Zuerst wird
`000B` (Geräte-ID) gelesen. Bei einer Antwort folgen `0199` und `019A`
(Software-Nummer und -Version), auch wenn die Geräte-ID `8000` lautet.
Eine Antwort belegt eine logische Adresse, nicht zwingend ein separates Gerät.
Timeouts beweisen keine Abwesenheit. Keine Schreibtelegramme.
Eine offene Anfrage; nach TX-Bestätigung und passender Antwort geht es ohne
zusätzliche Pause weiter. Ohne Antwort gilt der konfigurierte Timeout
(Standard 2 s). Standardmäßig keine Wiederholungen.
F6 pausiert weitere Anfragen, F7 bricht ab. Vorübergehende TX-Fehler und
fehlende TX-Bestätigungen werden bis zu zweimal wiederholt (siehe Scanner).
Ergebnisse einschließlich Timeouts werden in `discover-<timestamp>.csv` gespeichert;
Antworten erscheinen zusätzlich im Kommandofenster. Die CSV enthält eine Zeile
pro abgeschlossener Anfrage. Der Fortschrittsnenner wächst bei Antworten um zwei.
Ein vollständiger Discover kann bei vielen unbeantworteten Adressen weiterhin
rund 68 Minuten dauern (2031 Adressen × 2 s plus Verarbeitungszeit). Zuerst eine
bekannte Adresse prüfen, beispielsweise `discover,301`.

### 4.8 Modul-Scanner

Der Scanner sucht Datenpunkte des angegebenen Moduls. Nur im Live-Betrieb mit freier Sender-ID 680 verwenden. Vorher mit einem geeigneten Transceiver bei 20 kbit/s prüfen. Keine Schreibtelegramme.

| Befehl | Funktion |
|---|---|
| `scan,180` | WPM, Index 0000–0200 |
| `scan,301` | FEK, gleicher Bereich |
| `scan,601` | IWS, gleicher Bereich |
| `scan,301,0000,000B` | Inklusiver Hex-Bereich |
| `scan,301,table` | Bekannte Indizes aus elster.toml |

Index 00FA wird ausgelassen. Langformat mit sieben Bytes, Sender 680, eine offene Abfrage. Antwort muss Kommando 2, passende IDs und Index enthalten. TX-Bestätigung und Antwort können in beliebiger Reihenfolge eintreffen. Bei fehlender Antwort gilt der konfigurierte Timeout (Standard 2 s). Nach TX-Bestätigung und passender Antwort oder nach Ablauf des Antwort-Timeouts wird die nächste Anfrage ohne zusätzliche Pause gestartet. Bei bestätigtem TX, aber fehlender Antwort standardmäßig keine Wiederholung. F6 pausiert neue Abfragen, offene Abfrage wird abgeschlossen; F7 beendet. Auch als sequenzieller Skriptschritt erlaubt; vorher Polling stoppen. Keine parallelen Scans, Replay oder manuellen Befehle. Abbruch bei Bus-off, Verbindungsverlust, ungültigem Sendebefehl oder nach ausgeschöpften TX-Wiederholungen. CSV im Arbeitsverzeichnis, neue Datei je Scan, abgeschlossene Zeilen sofort gespeichert. Status ok, unsupported (8000), timeout (keine Antwort trotz TX-Bestätigung). Unvollständige letzte Abfrage bei Abbruch fehlt. Namen und Werte aus allgemeiner Elstertabelle sind nicht automatisch anlagenspezifisch bestätigt.

Erster Test: `scan,301,000B,000B`. Erst nach plausibler Antwort größere Bereiche scannen. Ein Timeout beweist nicht, dass ein Index nicht unterstützt wird. Sender-ID 680 muss unbenutzt sein.

Scanner, Modulerkennung und normales CANterm-Polling verwenden keine
künstliche Sendepause oder Buslastbegrenzung. Die CAN-Arbitrierung übernimmt
den Buszugriff; immer nur eine Anfrage ist offen.

Für Scan und Discover gelten aus `canterm/config.toml` nur
`response_timeout_ms` und `retries`:

```toml
[elster_tx]
response_timeout_ms = 2000
retries = 0
```

`retries` steuert Wiederholungen bei bestätigten Sendungen ohne Elster-Antwort
(Standard 0; maximal 2 wirksam). Der bisher zulässige Wert 3 wird
aus Kompatibilitätsgründen weiterhin akzeptiert, aber auf 2 begrenzt.

Fehlende TX-Bestätigungen und vorübergehende TX-Fehler werden unabhängig
von `retries` automatisch bis zu zweimal wiederholt, also maximal drei
Sendeversuche pro Index insgesamt. Bei explizitem vorübergehendem TX-Fehler
folgt eine Fehlerpause von 100 ms; bei `mqtt_poll_pending` mindestens 2 s.
Bei fehlender TX-Bestätigung wurde bereits der Antwort-Timeout abgewartet,
daher keine zusätzliche Pause. Die Wiederholung gilt nur für die identische
Leseanfrage; Ziel, Index und Wiederholungsnummer erscheinen im Kommandofenster.
Nach dem dritten TX-Fehler wird mit Ziel und Index abgebrochen, bisherige
CSV-Ergebnisse bleiben erhalten. Bus-off, ungültiger Sendebefehl und
Verbindungsverlust bleiben sofortige Abbruchgründe. Schreibzugriffe sind
von der Wiederholung ausgenommen. Ein bestehendes config.toml kann
unverändert bleiben.

**Übrige Sendesteuerung (Schreib- und Datum/Uhrzeit-Befehle)**

Die folgenden optionalen Einstellungen bleiben für `write,...` und
`datetime,...` relevant; Scan, Discover und Polling ignorieren sie:

```toml
min_interval_ms = 600
busload_window_ms = 250
busload_limit_percent = 11
max_busload_wait_ms = 2000
bitrate = 20000
```

Alle Einstellungen gehören zum selben Abschnitt `[elster_tx]`.
Das Beobachtungsfenster muss zwischen 10 und 2500 ms liegen und durch 10
teilbar sein. `bitrate` dient der Buslastberechnung, nicht der CAN-Konfiguration.
Manuelle rohe Sendungen und gewöhnliche Sendeschritte in Skripten werden
nicht gedrosselt; Scan- und Discovery-Schritte nutzen dasselbe schnelle
Verfahren wie manuell gestartete Suchen. Replay beeinflusst die Live-Buslast
nicht. Die Steuerung nutzt monotone PC-Zeit.

## 5 Beteiligte Komponenten

| CAN-ID | Teilnehmer | Funktion |
|---|---|---|
| 0x180 | WPM | Wärmepumpenmanager |
| 0x301 | FEK | Fernbedienung mit Raumtemperaturfühler |
| 0x601 | IWS | Integrierte Wärmepumpensteuerung |
| 0x480 | Unbekannt | Vereinzelt im Log beobachtet |
| 0x680 | ESP32 / CANterm | Unser eigener Teilnehmer für aktive Abfragen |


### MQTT-Datenpunkte testen

1. ESP und CANterm aktualisieren.
2. In CANterm `poll,stop`, `mqtt,upload`, `mqtt-data,count?` und `mode,mqtt` ausführen.
3. MQTT Explorer öffnen, CANterm schließen. Nach einigen Sekunden sollten auch
   aktiv abgefragte Werte erscheinen. Passive Werte können mehrere Minuten benötigen.
4. Zum dauerhaften Speichern CANterm wieder öffnen und `save` ausführen; anschließend
   CANterm schließen.

Beispiele: `tecalor/data/outdoor_temperature` (z. B. 6.4),
`tecalor/data/compressor_running` (on/off), `tecalor/data/operating_mode` (auto).
Numerische Werte sind ohne Einheit, Dezimaltrennzeichen ist der Punkt.
Enum-Werte entsprechen den konfigurierten Namen. Unbekannte Enum-Werte,
ungültige Rohwerte oder abgelaufene Timeouts werden als offline gekennzeichnet;
der zugehörige retained Datenwert wird gelöscht. Beim MQTT-Reconnect bleibt
die globale Availability bis zum Auffrischen aller Werte/Validitätsmeldungen
offline, damit HA keine alten retained Werte als gültig übernimmt. Dabei werden
alle Datenpunkte neu publiziert. Im Dauerbetrieb werden Werte nur bei Änderung
und Gültigkeitsmeldungen nur beim Wechsel online/offline publiziert.
Bei einer Änderung der Datenpunktliste wird
die alte Liste im laufenden ESP bereinigt und die neue publiziert.
Die neue Standardliste enthält 21 Datenpunkte; zum Entfernen von
`buffer_target_temperature` in einer bestehenden Flash-Konfiguration
`mqtt,upload`, dann `save` ausführen. Die alte HA-Discovery wird entfernt.
Broker-Retained-Topics aus früheren ESP-Neustarts oder anderen Präfixen werden
nicht automatisch gesucht oder gelöscht. Die globale Availability ist zusätzlich
zu jedem Einzelpunkt-Status zu beachten.

### Home Assistant MQTT Auto Discovery

Beim MQTT-Verbindungsaufbau und bei Änderungen der Datenpunktdefinitionen
meldet der ESP alle Datenpunkte automatisch unter dem Standard-Discovery-Präfix
`homeassistant/` an. Keine YAML-Konfiguration und kein erneuter Datenpunkt-Upload
sind nötig, wenn die Punkte bereits gespeichert sind. Voraussetzung ist, dass
die MQTT-Integration in Home Assistant denselben Broker nutzt und der Discovery-
Präfix `homeassistant` aktiv ist. Der ESP-Brokerbenutzer benötigt Publish-Rechte
für die Discovery-Domänen sensor, binary_sensor, number, select und switch.
Für Schreibzugriffe benötigt er zusätzlich Subscribe-Rechte auf `<prefix>/set/+`
und Publish-Rechte auf `<prefix>/write_available`, `<prefix>/write_result`
und `<prefix>/connection`.

In **Einstellungen → Geräte & Dienste → MQTT → Geräte** erscheint ein gemeinsames
Gerät **Tecalor TTF10** (TTF 10 cool). Die Factory-MAC des ESP dient als stabile
Gerätekennung; eine Änderung von Broker-Client-ID oder Topic-Präfix erzeugt
bei demselben ESP keine neue Gerätekennung. Entitätsnamen sind die englischen
Datenpunktnamen aus `tecalor.toml`, z. B. `sensor.tecalor_outdoor_temperature`
und `binary_sensor.tecalor_compressor_running`. Home Assistant kann bei
Namenskonflikten andere Entitäts-IDs vergeben.

- Zahlen: Sensoren mit konfigurierter Einheit; Temperatur- und
  Luftfeuchte-Messwerte unterstützen die passenden Messwertklassen.
- Bool: Binärsensoren mit Zustand on/off (Verdichter und Ladepumpe).
- Enum: Sensoren mit Zustandsnamen; schreibbare Enum-Punkte werden als select
  (Betriebsart) oder switch (Kühlfreigabe) angelegt.
- Schreibbare Temperaturvorgaben werden als number angelegt. Alte Sensor-
  Discovery-Topics dieser Punkte werden gelöscht; entsprechend ändern sich die
  Entitäts-IDs (ggf. Dashboards und Automationen anpassen).
- Verfügbarkeit erfordert sowohl `<prefix>/availability=online` als auch
  `<prefix>/valid/<name>=online`. Ungültige oder alte Werte sind unavailable.
- Die Discovery-Nachrichten werden retained mit QoS 1 publiziert; ein Home-
  Assistant-Neustart benötigt daher bei erhaltenen Broker-Nachrichten keine
  neue ESP-Verbindung. `mqtt,discovery` erzwingt eine erneute Anmeldung.

Bei der Änderung oder Löschung von Datenpunkten räumt der laufende ESP
seine bekannten, nicht mehr gültigen Discovery-Topics auf. Retained-Konfigurationen
aus früheren ESP-Neustarts (wenn eine Löschung zuvor nicht beim Broker ankam)
oder auf einem alten Broker können manuell entfernt werden müssen. Hierzu
nur das entsprechende einzelne `homeassistant/…/config`-Topic mit leerem
retained Payload löschen. Keine anderen Discovery-Topics löschen.

Zum Test CANterm schließen, damit das autonome Polling läuft. Noch nicht
empfangene Werte werden in HA zunächst als nicht verfügbar angezeigt.


### Home Assistant: Einstellungen schreiben

| Datenpunkt | Zulässige MQTT-Nutzlast |
|---|---|
| room_day_target_temperature | 15–24 °C |
| room_night_target_temperature | 12–22 °C |
| dhw_temperature_setting | 45–50 °C |
| operating_mode | off, auto, day, night |
| cooling_enabled | on, off |

Temperaturauflösung 0,1 °C. Topic: `<prefix>/set/<name>`, z. B.
`tecalor/set/room_day_target_temperature`, Nutzlast `21.5` (retain=false).
Die Konfiguration muss den Datenpunkt als rw enthalten. CANterm schließen,
damit der ESP schreiben darf. `<prefix>/write_available=online` signalisiert
die Freigabe. Der ESP sendet einmal, ohne Vorlesen oder sofortiges Rücklesen.
Bei erfolgreichem CAN-TX übernimmt er den Wert; reguläre Pollintervalle bleiben
aktiv. CAN-TX bestätigt die Übertragung, nicht die Anwendung durch die FEK/WPM.
`<prefix>/write_result` liefert beispielsweise
`room_day_target_temperature,sent,00D7`. Bei Timeout, CAN-Fehler,
Verbindungs- oder Moduswechsel wird nicht automatisch erneut geschrieben.
Bei einem Fehler während TX kann die Änderung bereits ausgeführt worden sein.
Retained-Wiederholungen beim Abonnieren und DUP-Pakete werden nicht ausgeführt.
MQTT 3.1.1 übermittelt das Retain-Flag des Senders bei Live-Nachrichten nicht;
deshalb stets retain=false verwenden und die Broker-Schreibrechte beschränken.

**HA-Aktivitäten:** Eine reine Wiederholung desselben gültigen Werts erzeugt
keinen neuen Datenwert. Tatsächliche Verfügbarkeitswechsel (MQTT-Reconnect,
Timeout, CANterm übernimmt Sendekanal) bleiben sichtbar. Bei mehreren
zeitgleichen Einträgen den Verlauf von `tecalor/availability`,
`tecalor/write_available` und `tecalor/connection` im MQTT Explorer prüfen.
