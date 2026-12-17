# Tecalor TTF 10 cool – Datenpunktreferenz
Stand: 16.12.2026. Grundlage: aktuelle `tecalor.toml`, Nachtlog `can(1).zip`, bestätigte Anlagenbeobachtungen.

Alle IDs, Präfixe, Indizes und Masken hexadezimal. Offset nullbasiert; Werte 16 Bit Big Endian. `8000` wird nur bei entsprechend konfiguriertem `invalid` als ungültig behandelt. Bool: mindestens ein maskiertes Bit gesetzt.

| Anzeige | CAN-ID | Präfix | Index | Offset | Darstellung | Treffer Nachtlog | Status |
|---|---|---|---|---:|---|---:|---|
| Aussen IST | 180 | 60790C | 000C | 3 | 0.1 × i16 °C | 530 | bestätigt |
| Vorlauf IST | — | — | 000F | 3 | 0.1 × i16 °C | 0 | offen |
| Puffer SOLL * | 301 | 300002 | 0002 | 3 | 0.1 × i16 °C | 538 | plausibel / offen |
| Ruecklauf SOLL * | 301 | C00104 | 0004 | 3 | 0.1 × i16 °C | 432 | plausibel / offen |
| Ruecklauf IST | 180 | 607916 | 0016 | 3 | 0.1 × i16 °C | 512 | bestätigt |
| Warmwasser IST | 180 | 60790E | 000E | 3 | 0.1 × i16 °C | 562 | bestätigt |
| Warmwasser SOLL | — | — | 0013 | 3 | 0.1 × i16 °C | 0 | offen |
| Raum SOLL eff. | 301 | C00112 | 0012 | 3 | 0.1 × i16 °C | 312 | bestätigt |
| Raum IST | 301 | C00111 | 0011 | 3 | 0.1 × i16 °C | 1418 | bestätigt |
| Ladepumpe | 180 | 607953 | 0053 | 3 | bool / 0100 | 471 | bestätigt |
| WW-Anforderung? | 180 | 60795E | 005E | 3 | bool / 0100 | 471 | plausibel / offen |
| Verdichter | 601 | 600152 | 0052 | 3 | bool / 0100 | 318 | bestätigt |
| Relaisstatus | 180 | 6079FA0A20 | 0A20 | 5 | hex | 487 | Rohwert beobachtet |
| WW-Ladung Bit4? | 180 | 6079FA0A20 | 0A20 | 5 | bool / 0010 | 487 | plausibel / offen |
| Raumfeuchte? | 301 | C00175 | 0075 | 3 | 0.1 × i16 % | 1545 | plausibel / offen |
| Heizstatus FEK? | 301 | C00158 | 0058 | 3 | hex | 313 | plausibel / offen |
| Zeitprogramm? | 301 | 30006E | 006E | 3 | hex | 467 | plausibel / offen |
| Heizfreigabe? | 180 | 6079FA0A20 | 0A20 | 5 | bool / 0020 | 487 | plausibel / offen |

## Interpretationsgrenzen
- Ladepumpe 180/607953 und Verdichter 601/600152: vom Anwender bestätigt; nicht vertauschen.
- Raum SOLL eff. enthält die FEK-Korrektur; nicht mit dem digitalen Grundsollwert gleichsetzen.
- 0058 heißt in der allgemeinen Tabelle MISCHER_ZU; beobachtet wurden 01 reduziert und 02 Tag. Kein Beweis für die gewählte Betriebsart. 006E ist Kandidat für Zeitprogrammstatus.
- 0075 FEUCHTE: Prozentinterpretation und Skalierung noch unabhängig prüfen.
- 0A20: Rohstatus beobachtet, Masken 0010 und 0020 sind Hypothesen, keine gesicherten Schaltzustände.
- 000F: FE70 entspricht bei Temperaturinterpretation −40 °C; nicht als gültige Vorlauftemperatur übernehmen.
- 0004 ist in der allgemeinen Tabelle VORLAUFSOLLTEMP; die lokale Benennung Rücklauf SOLL bleibt eine Hypothese.
- Heizkurve und Raumeinfluss bleiben im WPM/FEK; keine ESP-Regelung. Schreibzugriffe noch nicht freigegeben.

Logprüfung: 18726 Empfangsframes; Treffer zählen Präfix und CAN-ID, nicht semantische Bestätigung.

## Gültigkeitsdauer der Tecalor-Datenpunkte

`timeout` in `tecalor.toml` ist optional, in Sekunden (positive Ganzzahl), Standard 600. Nach Überschreiten wird der letzte Wert gelb mit `!` angezeigt; er bleibt sichtbar. Im Livebetrieb gilt monotone Laufzeit, im Replay der letzte verarbeitete Originalzeitstempel (auch TX und Diagnose). Zwischen Datensätzen, bei Pause und nach Replay-Ende bleibt die Replay-Zeit stehen. Wechsel zu live oder neues Replay setzt die Werte zurück.

Vorläufige Timeouts aus der Nachtstatistik (keine garantierten Sendeintervalle):

| Datenpunkt | Timeout (s) |
|---|---:|
| Aussen IST | 400 |
| Puffer SOLL * | 400 |
| Vorlauf SOLL | 540 |
| Ruecklauf IST | 400 |
| Warmwasser IST | 400 |
| Raum SOLL eff. | 540 |
| Raum IST | 120 |
| Ladepumpe | 400 |
| WW-Anforderung? | 400 |
| Verdichter | 540 |
| Relaisstatus | 400 |
| WW-Ladung Bit4? | 400 |
| Raumfeuchte? | 120 |
| Heizstatus FEK? | 540 |
| Zeitprogramm? | 400 |
| Heizfreigabe? | 400 |

Vorlauf SOLL bezeichnet hier den vorhandenen FEK-Index 0004; die physikalische Zuordnung bleibt zu prüfen.

### Aktive Datenpunkte

Alternativ zu `can_id` und `prefix`: `receiver`, `index`, `poll_interval`
(Sekunden, 1–86400), `poll_enabled` (Standard false). Skalierung, Maske und
Timeout gelten wie bei passiven Werten. Warmwasser SOLL ist als unbestätigter,
deaktivierter Kandidat eingetragen. Nur passende Elster-Respond-Telegramme
zur offenen Anfrage werden übernommen; 0x8000 bedeutet nicht unterstützt.
Antworttimeout lässt den letzten Wert bis zum individuellen Timeout stehen.
Aktive Werte werden beim Replay derzeit nicht rekonstruiert.

## Schreibfreigabe

Optionale Felder `write_enabled` (Standard false), `write_min`, `write_max` in einem aktiven Datenpunkt. Grenzen in Anzeigeeinheiten, nur exakt als Rohwert darstellbare Werte zulässig. Keine Freigabe vor Verifikation von Adresse, Index, Skalierung und Grenzen an der konkreten Anlage. Polling muss für Schreibtransaktionen gestoppt sein. Siehe CANterm-Befehlsreferenz.
