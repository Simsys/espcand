# CANterm – Befehlsreferenz

Stand: 16.12.2026 · einschließlich Skript-, Elster- und Replay-Patches

## 1. Bedienung

Befehle in CANterm ohne führendes `$` eingeben und mit Enter bestätigen. CANterm ergänzt `$` und einen Zeilenumbruch (LF) für die TCP-Übertragung. Direkte TCP-Clients müssen beides selbst ergänzen. Lokale Befehle werden nicht übertragen. Die Zieladresse einschließlich TCP-Port steht in `config.toml` (Port im Projekt: 1234).

| Befehl / Taste | Funktion |
|---|---|
| `help` | Zeigt die in `config.toml` definierten Makros und die Logging-Befehle an; keine vollständige Firmware-Hilfe. |
| `echo` | Prüft die TCP-Kommunikation; Antwort `$echo`. |
| Enter | Eingabe ausführen. |
| Strg+C | CANterm beenden. |
| Pfeil links/rechts, Backspace | Eingabe bearbeiten. |

## 2. CAN-Telegramme senden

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

## 3. Baudrate und Bittiming

| Befehl | Funktion |
|---|---|
| `canrate,B20K` | Vordefiniertes Timing für 20 kbit/s aktivieren. |
| `cantiming?` | Aktuell wirksames Timing abfragen. |
| `cantiming,250,13,2,2,0` | Individuelles Timing unmittelbar aktivieren. |
| `cantiming,save` | Aktuelles Timing und aktuelle Filter dauerhaft im Flash speichern. |
| `cantiming,restore` | Zuletzt gespeichertes Timing aktivieren; Filter bleiben unverändert. |
| `cantiming,default` | Firmware-Standardtiming aktivieren; Flash bleibt unverändert. |
| `canreset` | CAN-Controller mit dem aktuellen Timing neu initialisieren. Kein beabsichtigter ESP32-Neustart. |
| `save` | Filter und gespeichertes Timing sichern; nach `canrate` auch das dadurch neu gewählte Timing übernehmen. |

Zulässige Baudraten für `canrate`: `B10K`, `B20K`, `B50K`, `B100K`, `B125K`, `B250K`, `B500K`, `B1000K` (Großschreibung beachten).

### Individuelles Timing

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

Antwortbeispiele: `$cantiming!,250,13,2,2,0` (aktives Timing), `$cantiming,saved` (Speicherung erfolgreich). Ungültige Eingaben können `$err,ParseError` auslösen.

### Speicherung und Neustart

Nach einem Neustart gilt das zuletzt gespeicherte Timing; ohne gültige gespeicherte Konfiguration das Firmware-Standardtiming. Bei älteren Flash-Konfigurationen wird das Timing aus der gespeicherten Baudrate abgeleitet. `cantiming,default` verwendet die beim Firmware-Build vorgegebene Baudrate. Es gibt keine automatische Rückkehr bei ausbleibendem CAN-Empfang.

Wichtig: Ein individuelles `cantiming,...` wird durch das allgemeine `save` nicht übernommen; hierfür `cantiming,save` verwenden. Das ältere Kommando `canrate` mit anschließendem `save` bleibt unterstützt. Die Timing-Speicherung sichert auch die aktuellen Filter.

## 4. Empfangsfilter

| Befehl | Funktion |
|---|---|
| `filt?` | Alle aktiven Filter anzeigen; bei leerer Liste erfolgt keine Filterantwort. |
| `clearfilt` | Alle Positiv- und Negativfilter löschen. |
| `pfilt,<ms>,<Maske>` | Positivfilter hinzufügen; Mindestabstand je ID in Millisekunden. 0 = keine zeitliche Begrenzung. |
| `nfilt,<Maske>` | Negativfilter hinzufügen; passende IDs von der Weiterleitung ausschließen. |
| `save` | Aktuelle Filter dauerhaft speichern. |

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

## 5. Logging

| Befehl | Funktion |
|---|---|
| `log start can.log` | Aufzeichnung starten; Datei erstellen oder an vorhandene Datei anhängen. |
| `log stop` | Aufzeichnung beenden. |

Relative Dateipfade beziehen sich auf das Arbeitsverzeichnis von CANterm. Aufgezeichnet werden empfangene CAN-Frames, CAN-Diagnosemeldungen und Timing-Status-/Speicherbestätigungen. Seit dem Skript-Patch werden auch ausgehende Befehle (`TX,`), Skriptmarkierungen (`MARK,`) und ausgewählte Verbindungsereignisse (`INFO,`) protokolliert.

```text
1797069096.961,$rf,301,7,c0011200df0000
```

Zeitstempel: Unix-Zeit in Sekunden mit drei Nachkommastellen, gemessen beim Empfang am PC, nicht am CAN-Controller. Für neue Versuche einen neuen Dateinamen wählen, um Aufzeichnungen nicht zu vermischen.

## 6. Diagnosemeldungen (keine Eingabebefehle)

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
| `$cantiming,saved` | Timing erfolgreich gespeichert. |
| `$err,ParseError` | Ungültiges Kommando oder Parameter. |
| `$err,FlashStorageError` | Fehler beim Schreiben in den Flash. |
| `$err,BufIsFull` | Puffer bzw. Filterliste voll. |
| `$err,BitrateNotSupported` | Nicht unterstützte Baudrate. |

TEC = Transmit Error Counter; REC = Receive Error Counter. Zustände und geänderte Zähler werden ungefähr alle 100 ms geprüft. Bus-Off-Recovery wird nach etwa einer Sekunde eingeleitet. Meldungen können bei voller Diagnosewarteschlange verloren gehen.

Fehlergründe für `txerr`/`rxerr` (je nach Operation): `aborted`, `timeout` (1 s Sendezeitlimit), `busoff`, `invalid_frame`, `dlc`, `length`, `overrun`, `bit`, `stuff`, `crc`, `form`, `ack`, `other`. Ein Timeout garantiert nicht, dass der Frame niemals auf dem Bus erscheint.

Zähler für `canerr`: `bit`, `form`, `stuff`, `ack`, `other`, `arbitration` (Arbitrierungsverlust), `overrun`, `queue_full`. Die Werte sind Zählerstände, keine Differenzen. Arbitrierungsverlust allein ist kein physikalischer Busfehler.

## 7. Konfigurierbare Makros

In `config.toml` lassen sich Befehlsfolgen unter `[commands]` definieren. Im Gegensatz zur interaktiven Eingabe enthalten die Makro-Kommandos das führende `$`.

```toml
[commands]
generic = { help = "Receive generic datagrams", cmds = ["$pfilt,0,1**_****_****"] }
specific = { help = "Receive specific datagrams", cmds = ["$pfilt,0,0**_****_****"] }
```

`generic` und `specific` sind im hochgeladenen Projekt enthaltene Makros. Sie fügen jeweils einen Positivfilter für Standard-IDs hinzu, deren höchstes ID-Bit 1 bzw. 0 ist. Sie löschen vorhandene Filter nicht. `help` listet die konfigurierten Makros auf.

## 8. Interne Protokollelemente

`$magic,<Kennung>` und `$end` markieren die interne Flash-Konfiguration. Sie sind keine Bedienbefehle. `$rf` und die Diagnosemeldungen sind Ausgaben. Ein eingehendes `$err,<Fehlername>` wird von der Bridge zurückgesendet und ist kein regulärer Bedienbefehl.

## 9. Beispiel: Timing-Experiment

```text
cantiming?
log start timing_test.log
cantiming,250,13,2,2,0
cantiming?
```

Zunächst passiven Empfang und Diagnosemeldungen prüfen. Bei Problemen `cantiming,restore` verwenden. Erst nach erfolgreichem Test `cantiming,save` ausführen. Abschließend `log stop`.

## Quellen und Prüfstand

Projektarchiv `espcand-current(1).zip` mit angewendetem `espcand-cantiming.patch`; insbesondere `corelib/src/utils/mod.rs`, `can_frame.rs`, `corelib/src/filter/`, `esp/src/main.rs`, `config.rs`, `can.rs`, `canterm/src/main.rs`, `interpret.rs`, `list_widget.rs` und `canterm/config.toml`.

Die Referenz beschreibt den Quellcode nach Anwendung des Patches. Timing und Skriptsteuerung wurden vom Anwender getestet; Elster-Unit-Tests bestanden. Replay-Laufzeittest steht noch aus. Die Timing-Berechnung setzt einen TWAI-Takt von 80 MHz voraus.

## 10. Skriptsteuerung

`script,<dateiname>` startet eine Befehlsfolge bei bestehender TCP-Verbindung. Relative Pfade beziehen sich auf das Arbeitsverzeichnis. Leerzeilen und mit `#` beginnende Zeilen werden ignoriert. Befehle ohne `$`.

```text
# Beispiel für lokalen Testbus, nicht für die Wärmepumpe
mark,Testbeginn
fts,123,7,11223344556677
wait,1000
pause,Messung kontrollieren
mark,Testende
```

`wait,<ms>` wartet bis zu 86400000 ms; `mark,<text>` protokolliert eine Markierung; `pause,<text>` wartet auf F6. F6 pausiert/reaktiviert, F7 bricht ab. Manuelle Befehle sind während eines Skripts gesperrt. Abbruch bei Verbindungsverlust, Sendefehler, Bus-Off oder fehlender TX-Bestätigung nach 3 s. Makros müssen zu genau einem Befehl expandieren. Eine TX-Bestätigung ist keine Elster-Antwort.

## 11. Elster-Anzeige

F8 schaltet die Darstellung neu empfangener Telegramme zwischen Rohdaten und Elster-Interpretation um. `elster.toml` enthält die allgemeine Tabelle; `tecalor.toml` definiert die anlagenspezifische Live-Anzeige. Beide werden beim Start aus dem Arbeitsverzeichnis geladen. Das Log bleibt im Rohformat. Mehrwortwerte werden noch nicht zusammengesetzt.

## 12. Replay

| Befehl | Wirkung |
|---|---|
| `replay,can.log` | Originalgeschwindigkeit |
| `replay,can.log,10` | Zehnfach |
| `replay,can.log,0` | Ohne zeitliche Wartezeiten |
| F6 | Pause/Fortsetzen |
| F7 | Stop |
| F8 | Elster-Anzeige umschalten |
| `live` | Nach Ende/Stop wieder verbinden |

Geschwindigkeit: 0 oder 0,01 bis 10000. Replay trennt die TCP-Verbindung und verarbeitet die aufgezeichneten Ereignisse lokal; keine CAN-Sendung. Nach Ende bleibt CANterm offline. Eingabeformat: Unix-Zeitstempel, Komma, Ereignis. Rückläufige Zeitstempel werden auf den bisherigen Zeitoffset begrenzt. ZIP-Dateien vorher entpacken. Die Verfallszeit der Live-Werte basiert weiterhin auf realer Zeit.

## 13. ECC-Diagnose

`$canecc,16,06,11`: Anzahl erfasster Fehler und erster/letzter ECC-Rohwert (hexadezimal). Im beobachteten Versuch bezeichnet 06 einen TX-Bitfehler im Identifierbereich und 11 einen Fehler im Bereich des aktiven Error-Flags. Ereignisse können zusammenfallen; Anzahl nicht mit TEC gleichsetzen.

Ergänzende Quellen: `canterm-script.patch`, `canterm-elster-table.patch`, `canterm-replay.patch`, `espcand-ecc.patch`.
