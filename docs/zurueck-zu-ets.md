# Zurück zu ETS wechseln

[English version](back-to-ets.md)

Diese Anleitung zeigt, wie du ein Projekt nach der Arbeit mit KnxCraft wieder in
ETS weiterführst.

> **Stand: Dezember 2026, geprüft mit ETS 6.4.1.** KnxCraft ist noch in Entwicklung.
> Was noch fehlt oder nicht geprüft ist, steht unter
> [Noch offen](#noch-offen). Probiere den Wechsel zuerst an einer Kopie aus.

## Was zurückkommt und was nicht

ETS importiert keine Projektdatei, die KnxCraft bearbeitet hat, weil deren digitale
Signatur nicht mehr gültig ist. Zurück geht es deshalb über das ursprüngliche
ETS-Projekt.

| Inhalt | Weg zurück |
|---|---|
| Gruppenadressen mit Namen, Beschreibung, Datenpunkttyp, Zentralfunktion, Filter- und Sicherheitseinstellung | Import in ETS |
| Haupt- und Mittelgruppen | Import in ETS |
| Geänderte Geräteparameter und Verknüpfungen | Von Hand in ETS nachtragen |
| Neue oder entfernte Geräte | Von Hand in ETS nachtragen |
| Kommentare zu Gruppenadressen | Von Hand in ETS nachtragen |

## Vor dem Wechsel zu KnxCraft

1. Klicke in der ETS-Übersicht mit der rechten Maustaste auf das Projekt und wähle
   **Export**.
2. Bewahre diese `.knxproj`-Datei unverändert auf. Du brauchst sie für den Rückweg.
3. Arbeite in KnxCraft mit einer Kopie der Datei.

Projekte mit Passwort kann KnxCraft noch nicht öffnen.

## Der Weg zurück

### 1. Gruppenadressen aus KnxCraft exportieren

KnxCraft hat noch keine Bedienoberfläche. Führe diesen Befehl im Ordner des
Quellcodes aus. Du brauchst dafür [Rust](https://www.rust-lang.org/tools/install).

```
cargo run --example export_groups -- mein-projekt.knxproj gruppenadressen.xml
```

Eine vorhandene Datei wird nicht überschrieben.

### 2. Das ursprüngliche Projekt in ETS bereitstellen

- **Das Projekt ist noch in ETS:** Klicke mit der rechten Maustaste darauf und wähle
  **Duplizieren**. Arbeite mit der Kopie weiter.
- **Das Projekt ist nicht mehr in ETS:** Wähle **Projekt importieren** und öffne die
  aufbewahrte `.knxproj`-Datei.

### 3. Gruppenadressen in ETS importieren

1. Öffne das Projekt und wähle links die Ansicht **Gruppenadressen**.
2. Klicke mit der rechten Maustaste auf den obersten Eintrag **Gruppenadressen**.
3. Wähle **Gruppenadressen importieren** und öffne `gruppenadressen.xml`.

ETS vergleicht nach der Adresse, nicht nach dem Namen. Neue Adressen kommen dazu, und
die Daten vorhandener Adressen werden überschrieben.

### 4. Gruppenadressen nacharbeiten

Der Import löscht nichts. Prüfe deshalb:

- **In KnxCraft gelöschte Adressen** stehen noch in ETS. Lösche sie dort.
- **In KnxCraft geänderte Adressen**, zum Beispiel 1/0/5 statt 1/0/2, sind jetzt
  doppelt vorhanden. Verknüpfe die Geräte mit der neuen Adresse und lösche danach die
  alte.
- **Neu vergebene Adressen:** Hast du eine Adresse in KnxCraft für eine andere Funktion
  verwendet, können in ETS noch Geräte aus der alten Funktion damit verknüpft sein.
- **Abgeschaltete Zentralfunktion:** Sie bleibt in ETS eingeschaltet. Schalte sie dort
  ab.
- **Mehrere Datenpunkttypen:** ETS übernimmt nur den ersten.

### 5. Geräteeinstellungen nachtragen

Übertrage alle Änderungen an Geräten, Parametern und Verknüpfungen, die du in KnxCraft
gemacht hast, von Hand in ETS. Ohne diesen Schritt hat das ETS-Projekt noch den Stand
von vor dem Wechsel.

Dafür ist eine durchsuchbare HTML-Seite in Arbeit. Sie zeigt alle aktuellen Parameter
und markiert die Unterschiede zu einem Referenzprojekt, hier also zum ursprünglichen
ETS-Projekt.

### 6. Prüfen und erst dann programmieren

1. Prüfe einige Geräte stichprobenartig: Stimmen Parameter und Verknüpfungen?
2. Programmiere zuerst ein einzelnes, unkritisches Gerät und teste seine Funktion.
3. Programmiere danach die übrigen Geräte.

> **Achtung:** ETS überschreibt beim Programmieren die Einstellungen im Gerät. Fehlt
> eine Änderung aus Schritt 5, ist sie danach auch im Gerät verloren.

## Noch offen

- Ob Verknüpfungen zu Geräten den Import der Gruppenadressen überstehen, ist nicht
  geprüft. ETS behält die internen Nummern der Adressen, das Testprojekt enthielt aber
  keine Geräte.
- Der Import wurde nur mit dreistufigen Gruppenadressen geprüft.
- Der erneute Import der aufbewahrten Originaldatei wurde nicht eigens geprüft.
- Die HTML-Seite für Schritt 5 gibt es noch nicht.
- KnxCraft kann Geräte noch nicht ändern oder programmieren. Bis dahin entfällt
  Schritt 5.
