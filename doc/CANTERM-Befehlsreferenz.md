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
- *Tecalor Live Data* Anzeige der Livewerte interpretiert.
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
| `save` | Gesamte aktuelle Konfiguration einschließlich Filter und Timing dauerhaft speichern. |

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

Die Abfragen liefern `$config!,current` bzw. `$config!,saved`, gefolgt von `$cantiming!,...` und je einem `$pfilt,...`/`$nfilt,...` pro Filter. Keine Filterzeilen bedeuten leere Filterlisten, sofern ein gültiger Datensatz ausgegeben wurde. Der Vergleich endet mit einem Status und `$config!,end`:

- `$config!,unchanged`: aktuelle und gespeicherte Werte gleich.
- `$config!,unsaved`: Werte unterscheiden sich.
- `$config!,no_valid_saved_config`: kein gültiger Flash-Datensatz; Vergleich nicht möglich.
- `$config!,flash_read_error`: Flash konnte nicht gelesen werden.
- `$config!,save_ok`: Speichern und Rücklesen erfolgreich.

CANterm zeigt diese Statusmeldungen im Befehlsfenster verständlich an; das Log enthält unveränderte Protokollzeilen. Fehler beim Speichern werden als `$err,...` ausgegeben. Die Speicherung verwendet weiterhin den vorhandenen Flashbereich; sie ist nicht gegen Stromausfall während des Schreibens transaktional abgesichert.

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
CAN-Sendefehler ist ein erneuter manueller Start erforderlich. Bei Buslastlimit
wird der Datenpunkt bis zum nächsten Intervall übersprungen. Keine Retries.
Manuelle Sendebefehle erfordern vorher `poll,stop`, um eine verspätete
TX-Bestätigung nicht einer automatischen Abfrage zuzuordnen.

Kontrollierte Elster-Schreibzugriffe mit `write,<Parametername>,<Wert>` (Dezimalpunkt) benötigen eine freie Live-Verbindung und `poll,stop`. Nur ausdrücklich in `tecalor.toml` mit `write_enabled = true`, `write_min` und `write_max` freigegebene Parameter sind zulässig. Die Grenzen gelten in der Anzeigeeinheit. Standardmäßig ist nichts freigegeben. Die Adresse und der Index müssen vor Freigabe am Gerät verifiziert werden. Zulässige Indexkandidaten: 0003, 0005–0008, 0013, 0068. Keine automatische Wiederholung.

Ablauf beim SChreiben: Lesen, TX-Bestätigung und passende Antwort abwarten, bei abweichendem Wert schreiben, TX-Bestätigung abwarten, erneut lesen und Rohwert vergleichen. Die zentrale Sendesteuerung gilt für alle drei Telegramme. F7 bricht ab; nach einem bereits gesendeten Schreibtelegramm kann die Änderung trotzdem wirksam sein. Keine automatische Rücksetzung. Die TX-Bestätigung allein ist keine Gerätebestätigung. Während der Transaktion sind andere Kommandos gesperrt. Manuelle rohe CAN-Sendebefehle bleiben Diagnosefunktionen und umgehen diese Freigabeliste.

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
| `log start can.log` | Aufzeichnung starten; Datei erstellen oder an vorhandene Datei anhängen. |
| `log stop` | Aufzeichnung beenden. |

Relative Dateipfade beziehen sich auf das Arbeitsverzeichnis von CANterm. Aufgezeichnet werden empfangene CAN-Frames, CAN-Diagnosemeldungen und Timing-Status-/Speicherbestätigungen. Seit dem Skript-Patch werden auch ausgehende Befehle (`TX,`), Skriptmarkierungen (`MARK,`) und ausgewählte Verbindungsereignisse (`INFO,`) protokolliert.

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

`script,<dateiname>` startet die im Skript hinterlegte Befehlsfolge bei bestehender TCP-Verbindung. Relative Pfade beziehen sich auf das Arbeitsverzeichnis. Leerzeilen und mit `#` beginnende Zeilen werden ignoriert. Befehle ohne `$`.

```text
# Beispiel für lokalen Testbus, nicht für die Wärmepumpe
mark,Testbeginn
fts,123,7,11223344556677
wait,1000
pause,Messung kontrollieren
mark,Testende
```

`wait,<ms>` wartet bis zu 86400000 ms; `mark,<text>` protokolliert eine Markierung; `pause,<text>` wartet auf F6. F6 pausiert/reaktiviert, F7 bricht ab. Manuelle Befehle sind während eines Skripts gesperrt. Abbruch bei Verbindungsverlust, Sendefehler, Bus-Off oder fehlender TX-Bestätigung nach 3 s. Makros müssen zu genau einem Befehl expandieren. Eine TX-Bestätigung ist keine Elster-Antwort.

### 4.7 Automatische Modulerkennung

Fragt den CAN Bus ab, um angeschlossene Module zu identifizieren.

| Befehl | Funktion |
| --- | --- |
| `discover` | 16 Adressgruppen, je 16 Adressen ab Gruppenbeginn |
| `discover,180` | Einzelne Adresse (hex) prüfen |
| `discover,full` | Alle zulässigen 11-Bit-Unicast-Adressen prüfen |

Nur bei aktiver Verbindung und ohne laufenden Scan oder Skript. Die eigene
Adresse (`own_can_id`) und Broadcast-Adressen werden ausgelassen. Zuerst wird
`000B` (Geräte-ID) gelesen. Bei einer Antwort folgen `0199` und `019A`
(Software-Nummer und -Version), auch wenn die Geräte-ID `8000` lautet.
Eine Antwort belegt eine logische Adresse, nicht zwingend ein separates Gerät.
Timeouts beweisen keine Abwesenheit. Keine Schreibtelegramme oder Wiederholungen.
Eine offene Anfrage, 2 s Timeout, 600 ms Pause nach Abschluss jeder Anfrage.
F6 pausiert weitere Anfragen, F7 bricht ab. CAN-Sendefehler führen zum Abbruch.
Ergebnisse einschließlich Timeouts werden in `discover-<timestamp>.csv` gespeichert;
Antworten erscheinen zusätzlich im Kommandofenster. Die CSV enthält eine Zeile
pro abgeschlossener Anfrage. Der Fortschrittsnenner wächst bei Antworten um zwei.
Ein vollständiger Scan kann rund 90 Minuten oder länger dauern. Zuerst eine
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

Index 00FA wird ausgelassen. Langformat mit sieben Bytes, Sender 680, eine offene Abfrage. Antwort muss Kommando 2, passende IDs und Index enthalten. TX-Bestätigung und Antwort können in beliebiger Reihenfolge eintreffen. Zwei Sekunden Timeout, mindestens 250 ms Abstand nach Abschluss. Keine Wiederholung. F6 pausiert neue Abfragen, offene Abfrage wird abgeschlossen; F7 beendet. Keine parallelen Skripte, Replay oder manuellen Befehle. Abbruch bei TX-Fehler, Bus-off, Verbindungsverlust oder fehlender TX-Bestätigung. CSV im Arbeitsverzeichnis, neue Datei je Scan, abgeschlossene Zeilen sofort gespeichert. Status ok, unsupported (8000), timeout (keine Antwort trotz TX-Bestätigung). Unvollständige letzte Abfrage bei Abbruch fehlt. Namen und Werte aus allgemeiner Elstertabelle sind nicht automatisch anlagenspezifisch bestätigt.

Erster Test: `scan,301,000B,000B`. Erst nach plausibler Antwort größere Bereiche scannen. Ein Timeout beweist nicht, dass ein Index nicht unterstützt wird. Sender-ID 680 muss unbenutzt sein.

Scanner und Modulerkennung verwenden dieselbe Sendesteuerung. Optionale
Einstellungen in `canterm/config.toml` (Standardwerte):

```toml
[elster_tx]
min_interval_ms = 600
response_timeout_ms = 2000
busload_window_ms = 250
busload_limit_percent = 11
max_busload_wait_ms = 2000
retries = 0
bitrate = 20000
```

Das Beobachtungsfenster muss zwischen 10 und 2500 ms liegen und durch 10
teilbar sein. `bitrate` muss zur tatsächlichen CAN-Bitrate passen.
Die Buslast wird aus empfangenen Frames mit pauschalem Stuffing-Zuschlag
in 10-ms-Buckets geschätzt; Fehlerframes und nicht weitergeleitete Frames
sind nicht enthalten. Bei anhaltend hoher Last wird die Suche abgebrochen,
nicht zwangsweise gesendet. Wartebeginn und Freigabe werden angezeigt.
Wiederholungen (0 bis 3) gelten nur für bestätigte Sendungen ohne Antwort;
TX-Fehler und fehlende TX-Bestätigungen führen weiterhin zum Abbruch.
Manuelle Sendungen und Skripte werden nicht gedrosselt. Replay beeinflusst
die Live-Buslast nicht. Die Steuerung nutzt monotone PC-Zeit.

## 5 Beteiligte Komponenten

| CAN-ID | Teilnehmer | Funktion |
|---|---|---|
| 0x180 | WPM | Wärmepumpenmanager |
| 0x301 | FEK | Fernbedienung mit Raumtemperaturfühler |
| 0x601 | IWS | Integrierte Wärmepumpensteuerung |
| 0x480 | Unbekannt | Vereinzelt im Log beobachtet |
| 0x680 | ESP32 / CANterm | Unser eigener Teilnehmer für aktive Abfragen |

