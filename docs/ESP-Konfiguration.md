# ESP-Konfiguration und Flash-Speicherung

Diese Referenz ersetzt die bisherigen Angaben zur Speicherung und Wiederherstellung des CAN-Timings in der CANterm-Befehlsreferenz.

| CANterm-Befehl | Wirkung |
|---|---|
| `save` | Aktuelles Timing und alle Positiv-/Negativfilter speichern und durch erneutes Lesen verifizieren. |
| `config?` | Aktuelle Konfiguration und Vergleich mit Flash anzeigen. |
| `config,saved?` | Gespeicherte Konfiguration direkt aus dem Flash lesen und anzeigen. |
| `cantiming?` | Aktuelles Timing anzeigen. |
| `cantiming,<prescaler>,<tseg1>,<tseg2>,<sjw>,<triple>` | Timing flüchtig ändern. |
| `canrate,B20K` | Vordefiniertes Timing flüchtig aktivieren. |
| `cantiming,default` | Firmware-Standardtiming flüchtig aktivieren. |
| `canreset` | CAN-Controller mit aktuellem Timing neu initialisieren. |

`cantiming,save` und `cantiming,restore` sind entfernt. Nur `save` schreibt die Laufzeitkonfiguration ins Flash. WLAN-Zugangsdaten und andere Build-Einstellungen sind nicht Teil dieser Laufzeitkonfiguration.

Beim Start werden Timing und Filter aus einer gültigen Flash-Konfiguration geladen. Ohne gültigen Datensatz gelten Firmware-Standardtiming und leere Filter. Alte Datensätze mit `canrate` werden weiterhin gelesen; ein explizites `cantiming` hat Vorrang. Neue Datensätze enthalten das tatsächliche Timing, nicht zusätzlich eine möglicherweise veraltete Baudratenauswahl. Filter-Laufzeitzähler werden nicht gespeichert.

## Antworten

Die Abfragen liefern `$config!,current` bzw. `$config!,saved`, gefolgt von `$cantiming!,...` und je einem `$pfilt,...`/`$nfilt,...` pro Filter. Keine Filterzeilen bedeuten leere Filterlisten, sofern ein gültiger Datensatz ausgegeben wurde. Der Vergleich endet mit einem Status und `$config!,end`:

- `$config!,unchanged`: aktuelle und gespeicherte Werte gleich.
- `$config!,unsaved`: Werte unterscheiden sich.
- `$config!,no_valid_saved_config`: kein gültiger Flash-Datensatz; Vergleich nicht möglich.
- `$config!,flash_read_error`: Flash konnte nicht gelesen werden.
- `$config!,save_ok`: Speichern und Rücklesen erfolgreich.

CANterm zeigt diese Statusmeldungen im Befehlsfenster verständlich an; das Log enthält unveränderte Protokollzeilen. Fehler beim Speichern werden als `$err,...` ausgegeben. Die Speicherung verwendet weiterhin den vorhandenen Flashbereich; sie ist nicht gegen Stromausfall während des Schreibens transaktional abgesichert.

## Testablauf

1. `config?` und `config,saved?` vergleichen.
2. Timing ändern (am Testbus), `config?` muss eine Abweichung melden, sofern ein gültiger alter Datensatz existiert.
3. `save`, Bestätigung abwarten; beide Abfragen müssen übereinstimmen.
4. Timing oder Filter erneut ändern, ohne zu speichern; ESP neu starten. Die zuvor gespeicherten Werte müssen wieder aktiv sein.
5. `cantiming,save` und `cantiming,restore` müssen einen ParseError liefern.

Host-Tests: im Verzeichnis `corelib` `cargo test config_snapshot` und `cargo test timing_commands` ausführen.
