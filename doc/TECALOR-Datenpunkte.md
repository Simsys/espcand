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
