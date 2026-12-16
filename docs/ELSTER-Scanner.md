# CANterm Elster-Scanner

Nur im Live-Betrieb mit freier Sender-ID 680 verwenden. Vorher mit einem geeigneten Transceiver bei 20 kbit/s prüfen. Keine Schreibtelegramme.

| Befehl | Funktion |
|---|---|
| `scan,180` | WPM, Index 0000–0200 |
| `scan,301` | FEK, gleicher Bereich |
| `scan,601` | IWS, gleicher Bereich |
| `scan,301,0000,000B` | Inklusiver Hex-Bereich |
| `scan,301,table` | Bekannte Indizes aus elster.toml |

Index 00FA wird ausgelassen. Langformat mit sieben Bytes, Sender 680, eine offene Abfrage. Antwort muss Kommando 2, passende IDs und Index enthalten. TX-Bestätigung und Antwort können in beliebiger Reihenfolge eintreffen. Zwei Sekunden Timeout, mindestens 250 ms Abstand nach Abschluss. Keine Wiederholung. F6 pausiert neue Abfragen, offene Abfrage wird abgeschlossen; F7 beendet. Keine parallelen Skripte, Replay oder manuellen Befehle. Abbruch bei TX-Fehler, Bus-off, Verbindungsverlust oder fehlender TX-Bestätigung. CSV im Arbeitsverzeichnis, neue Datei je Scan, abgeschlossene Zeilen sofort gespeichert. Status ok, unsupported (8000), timeout (keine Antwort trotz TX-Bestätigung). Unvollständige letzte Abfrage bei Abbruch fehlt. Namen und Werte aus allgemeiner Elstertabelle sind nicht automatisch anlagenspezifisch bestätigt.

Erster Test: `scan,301,000B,000B`. Erst nach plausibler Antwort größere Bereiche scannen. Ein Timeout beweist nicht, dass ein Index nicht unterstützt wird. Sender-ID 680 muss unbenutzt sein.
