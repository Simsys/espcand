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

Das MCP2551 Modul erweist sich als geeignet und überträgt den 1ms GPIO Test erfolgreich.

Der Empfang von Telegrammen funktioniert an der Wärmepumpe ohne Fehler. Beim Senden treten immer noch 
Fehler auf. Nach einigen Versuchen wird klar, dass das Timing am CAN BUS zwischen ESP und Wärmepumpe
abweicht. Mit der Vorverlegung des Abtastzeitpunktes auf 60% konnten erstmals Telegramme ohne Fehlermeldung gesendet werden.

Eine weitere Analyse mit den capture Funktionen ergab, dass die Bitrate der Wärmepumpe nicht 20.000 kHz sondern 20.222 kHz beträgt. Das Timing wurde angepasst:

<=$cantiming?
=> $cantiming!,172,16,6,2,0

Die aktuell eingestellte CAN-Bitrate beträgt 20.222,45 bit/s.

| Timing-Parameter | Wert |
|---|---|
| ESP-Takt | 80 MHz |
| Prescaler (BRP) | 172 |
| TSEG1 | 16 |
| TSEG2 | 6 |
| SJW | 2 |
| Sample Point | 73,91 % |
| Bitdauer | 49,45 µs |


## Digitale TXD/RXD-Diagnose

Seit dem Capture-Patch können GPIO3 (TXD) und GPIO2 (RXD) gleichzeitig
über das GPIO-Eingangsregister abgetastet werden. Die TX-Ausgangsroute
bleibt unverändert; für die Dauer der Messung wird zusätzlich der
Eingangspuffer des TX-Pins eingeschaltet.

Registergrundlage: [ESP32-C3 Technical Reference Manual, Kapitel 3 und 5](https://documentation.espressif.com/esp32-c3_technical_reference_manual_en.pdf).
Die CPU-Abtastung ist eine Diagnosehilfe speziell für den 20-kbit/s-Bus,
kein Ersatz für ein lückenloses Hardware-Oszilloskop. Sie belegt den
CAN-Task für höchstens ca. 25 ms (zuzüglich Interruptlaufzeiten).
Die anschließende Übertragung ist auf 500 ms begrenzt. Daher die
Aufnahme nur gezielt einsetzen; normale CAN-Wiederholungen bleiben
unverändert möglich. Einzelheiten siehe CANterm-Befehlsreferenz.


### Passive Bitdauerbestimmung

`capture,rx` versetzt TWAI kurz in Listen-only (siehe ESP32-C3 TRM,
Kapitel 31). Anders als bei der aktiven Messung beeinflusst der ESP
den ACK-Slot während der Aufnahme nicht. Die RXD-Pulsdauern lassen
sich deshalb zur Bestimmung der realen Baudrate der anderen CAN-
Teilnehmer verwenden. Eine Messung kann mehrere aufeinanderfolgende
Telegramme erfassen oder mitten in einem Telegramm beginnen.
Bei der Auswertung werden Abtastlücken, der erste/letzte Puls und
ACK-Pegelwechsel als mögliche Störgrößen berücksichtigt.
