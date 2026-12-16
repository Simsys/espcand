# Elster-CAN – Protokollreferenz
Stand: 16.12.2026. Grundlage: `corelib/src/elster.rs` (corelib-elster.patch), allgemeine Elstertabelle und Anlagenlogs.

## Adressierung
Standard-CAN-ID = Sender. Empfänger aus Datenbyte 0 und 1: `((b0 & 0xF0) << 3) | (b1 & 0x7F)` (vor Shift auf u16 erweitern). Bei b1 = 0x79 wird kein expliziter Empfänger decodiert. Kommando = b0 & 0x0F. Beobachtete IDs: WPM 180, FEK 301, IWS 601; eigener Testsender 680 (Hex).

| Format | Byte 0–1 | Byte 2 | Byte 3–4 | Byte 5–6 |
|---|---|---|---|---|
| Kurz | Adresse/Kommando | Index | Wert BE | optionales Padding |
| Lang | Adresse/Kommando | FA | Index BE | Wert BE |

Encoder: kurz 5 Byte, lang 7 Byte. Decoder akzeptiert 3–7 Byte, sofern Index vorhanden; fehlender Wert bleibt None. Index FA ist als Formatmarker reserviert. Read (Kommando 1) liefert im Decoder keinen Wert, auch wenn Nutzdaten vorhanden sind. Write-Encoder verwendet Kommando 0.

## Beispiele (Hex)
- Beobachtet: `180#60791601050000`: Index 0016, Wert 0105 = 261, Rücklauf 26,1 °C.
- Beobachtet: `601#60015201000000`: Empfänger 301, Index 0052, Wert 0100, Verdichter EIN laut lokaler Zuordnung.
- Konstruiert: `680#6101FA00050000`: Leseabfrage Index 0005 an FEK 301.
- Konstruiert: `301#D200FA000500D2`: mögliche Antwort mit Wert 00D2 (21,0 bei Zehntelskalierung). Nicht als erfolgreich gemessene Antwort verstehen.
- Konstruiert: `680#30000500D2`: Kurzformat-Schreibtelegramm an WPM 180, nur Encoderbeispiel, nicht zur Ausführung freigegeben.

## Antwortzuordnung
Anfrage Kommando 1, Antwort Kommando ungleich 1 mit Wert, Sender und Empfänger vertauscht, gleicher Index. Diese Softwareheuristik ist keine Garantie für eindeutige Transaktionszuordnung. 8000 gilt in `is_supported` als nicht unterstützt; keine allgemeine Aussage über jeden Rohdatentyp. TX-ACK bestätigt nur CAN-Übertragung.

## Tabellen und Scanner
`elster.toml` ist eine allgemeine Referenz aus Jürgs Tabelle, nicht anlagenspezifisch validiert. `tecalor.toml` hat eigenständige lokale Zuordnungen. Mehrwortwerte noch nicht zusammengesetzt. Scanner geplant: ausschließlich Lesen, jeweils eine offene Anfrage, begrenzte Rate, Timeout und Antwortzuordnung. Keine automatischen Schreibzugriffe. Drei corelib-Tests bestanden beim Anwender; aktive Abfragen an der Wärmepumpe noch nicht erfolgreich verifiziert.
