# CAN-Hardware – ESP32-C3 und Tecalor
Stand: 16.12.2026. Anlagenbeobachtungen und vom Anwender bestätigte Messungen; keine neue Datenblattqualifikation.

## Aufbau
TTF 10 cool (2005), WPM/IWS/FEK, 20 kbit/s. ESP32-C3 WLAN-Bridge, TXD GPIO3, RXD GPIO2. Lokaler Referenzadapter gs_usb/can0. CAN-H, CAN-L und GND verbunden. Timing 250/13/2/2/0 (87,5 % Sample Point bei 80 MHz); ursprüngliches Timing 200/15/4/3/0 (80 %). Beide Timingvarianten beseitigten den beobachteten Sendefehler nicht.

## Befund
Zwei als SN65HVD230 beschriftete Module zeigten bei 20 kbit/s ID-abhängige Sendefehler, auch am lokalen USB-CAN-Adapter. 125, 50 und 25 kbit/s funktionierten im Blocking-Test; 20 kbit/s nicht zuverlässig. Entfernung der Modulterminierung, Powerbankversorgung und Triple Sampling beseitigten das Problem nicht. Empfang war weiterhin möglich.

Entscheidender Test: `can_gpio_test.rs`, TXD ohne CAN-Controller 1 ms dominant, anschließend 10 ms recessive; isolierter Testbus mit 120 Ohm. Nach ca. 220 µs wurde RXD wieder high und auch die dominante CAN-H-Aussteuerung brach ab. Damit ist eine zeitabhängige Abschaltung des getesteten Transceivermoduls nachgewiesen. Ob die Chips Originalteile sind, ist ungeklärt.

Bei 20 kbit/s dauert ein Bit 50 µs, fünf dominante Bits 250 µs. Für robuste Auslegung einschließlich langer dominanter Fehlersequenzen ist ein garantierter Timeout oberhalb von 550 µs (11 Bits) bzw. eine explizite Eignung für 20 kbit/s zu prüfen. Der Messbefund erklärt das ID-abhängige Verhalten; ein Firmwarefehler ist dafür nicht erforderlich.

## Ersatz und Abnahme
MCP2551-Modul bestellt, noch nicht getestet. 5-V-Versorgung erforderlich; RXD-Pegel vor Anschluss an ESP32 prüfen und geeignete Pegelanpassung vorsehen. TXD-Eingangspegel anhand des konkreten Datenblatts verifizieren. Modulbeschriftung allein belegt keine Echtheit. Terminierung am stromlosen, isolierten Modul messen; keine zusätzliche Terminierung an korrekt abgeschlossenem Anlagenbus.

1. GPIO-Dominanttest mit 1 ms wiederholen.
2. Lokalen USB-CAN-Test bei 20 kbit/s mit mehreren IDs (123, 124, 680) durchführen.
3. TX-Bestätigung, Empfang und Fehlerzähler kontrollieren.
4. Erst danach an der Wärmepumpe zunächst passiv empfangen und gezielt lesen.

Keine aktiven Schreibversuche bis zum erfolgreichen Hardwaretest und zur Verifikation der Parameter.
