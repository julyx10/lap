<div align="center">
  <img src="../docs/public/icon.png" alt="Lap Logo" width="120" style="border-radius: 20px">
  <h1>Lap – Privater lokaler Fotomanager</h1>
  <h3>Open-Source-Desktop-Fotomanager für macOS, Windows und Linux.</h3>
  <p>
    <a href="https://trendshift.io/repositories/24497?utm_source=repository-badge&amp;utm_medium=badge&amp;utm_campaign=badge-repository-24497" target="_blank" rel="noopener noreferrer"><img src="https://trendshift.io/api/badge/repositories/24497" alt="julyx10%2Flap | Trendshift" width="250" height="55"/></a>
  </p>
  <p>
    <a href="https://github.com/julyx10/lap/releases"><img src="https://img.shields.io/github/v/release/julyx10/lap" alt="GitHub release"></a>
    <a href="https://github.com/julyx10/lap/releases"><img src="https://img.shields.io/github/downloads/julyx10/lap/total" alt="GitHub all releases"></a>
    <a href="https://github.com/julyx10/lap/stargazers"><img src="https://img.shields.io/github/stars/julyx10/lap" alt="GitHub stars"></a>
  </p>
</div>

[English](../README.md) | [Česky](README.cs.md) | Deutsch | [Español](README.es.md) | [Français](README.fr.md) | [Italiano](README.it.md) | [Magyar](README.hu.md) | [Nederlands](README.nl.md) | [Polski](README.pl.md) | [Português](README.pt.md) | [Türkçe](README.tr.md) | [Русский](README.ru.md) | [Українська](README.uk.md) | [Tiếng Việt](README.vi.md) | [中文简体](README.zh-CN.md) | [中文繁體](README.zh-TW.md) | [日本語](README.ja.md) | [한국어](README.ko.md)

Lap ist ein kostenloser, quelloffener, lokal arbeitender Fotomanager für macOS, Windows und Linux. Organisieren Sie vorhandene Ordner, suchen Sie mit lokaler KI und verwalten Sie große Bibliotheken ohne Cloud-Konto oder Abonnement.

<div align="center">
  <p><strong><a href="https://julyx10.github.io/lap/">OFFIZIELLE WEBSITE</a> | <a href="https://julyx10.github.io/lap/demos/lap/index.html">DEMO</a></strong></p>
</div>

> [!IMPORTANT]
> Die derzeit einzige offizielle Website von Lap ist [julyx10.github.io/lap](https://julyx10.github.io/lap/).
> `lapphotos.com` ist keine offizielle Website, steht in keiner Verbindung zum Lap-Projekt und ist weder vom Projekt autorisiert noch empfohlen.

## Lap herunterladen

Laden Sie Lap nach Möglichkeit direkt von [GitHub Releases](https://github.com/julyx10/lap/releases) statt von Websites Dritter herunter.

| Plattform | Paket | Hinweis |
| :-- | :-- | :-- |
| **macOS (Apple Silicon / Intel)** | `_aarch64.dmg` / `_x64.dmg` | Von Apple notarisiert |
| **Windows 10/11 (x64 / ARM64)** | `_x64_en-US.msi` / `_arm64_en-US.msi` | Nicht signiert. Falls der Browser den Download blockiert, wählen Sie **Trotzdem behalten**. Falls SmartScreen das Installationsprogramm blockiert, wählen Sie **Weitere Informationen** → **Trotzdem ausführen**. |
| **Linux (x64 / ARM64)** | `_amd64.deb` / `_arm64.deb` | Für Debian-basierte Distributionen (Ubuntu, Debian, Linux Mint, etc.) |
| **Linux (x64 / ARM64)** | `_amd64.AppImage` / `_aarch64.AppImage` | Datei ausführbar machen und per Doppelklick starten |

### macOS mit Homebrew

```bash
brew install --cask lap
```

Über den Tap `julyx10/lap` installiert? Siehe [Migrationsanleitung](https://github.com/julyx10/lap/discussions/567).

## Screenshots

<p align="center">
  <img src="../docs/public/screenshots/lap_library.png" alt="Lokaler Fotobibliotheksmanager Lap" width="900">
  <img src="../docs/public/screenshots/lap_map_view.png" alt="Kartenansicht von Lap" width="900">
  <img src="../docs/public/screenshots/lap_compare.png" alt="Fotovergleich mit Histogrammen in Lap" width="900">
  <img src="../docs/public/screenshots/lap_people.png" alt="Gesichtserkennung und Altersanzeige in Lap" width="900">
</p>

## Warum Lap

- **Private, lokale KI.** Beschreiben Sie ein Foto, finden Sie ähnliche Bilder oder durchsuchen Sie Ihre Bibliothek nach Gesichtern. Alles läuft lokal.
- **Ihre Ordner unter Ihrer Kontrolle.** Öffnen Sie vorhandene Ordner direkt in Lap. Ihre Dateien bleiben am ursprünglichen Ort und im ursprünglichen Format.
- **Metadaten für verschiedene Apps.** Lap liest eingebettetes EXIF, IPTC und XMP sowie Begleitdateien (Bewertungen, Tags, Favoriten, Auswahlstatus, GPS und Datumsangaben). Bearbeitete Metadaten können in XMP-Begleitdateien gespeichert werden, während die Originaldateien unverändert bleiben.
- **Fotoauswahl.** Sofortvorschau mit der Leertaste, automatisches Weiterschalten nach der Bewertung, AF-Feldanzeige, Vierfachvergleich und Regeln zum Behalten von Duplikaten.
- **Für Bibliotheken mit über 100.000 Fotos und Videos.** Ein nativer Rust-Kern übernimmt Durchsuchen, Suchen und Scannen.
- **Kostenlos und quelloffen.** Ohne Abo oder Konto, in 19 Sprachen für macOS, Windows und Linux.

## Funktionen

- **Flexible Bibliotheksansichten** nach Datum, zuletzt hinzugefügt, Ordner, Ort, Kamera, Objektiv, Tags, Bewertungen und Gesichtern, mit Sortierung, Filtern und Suche.
- **Ordnerbasierter Workflow.** Mehrere Bibliotheken, Ordnerindizierung bei Bedarf, Neuverknüpfen von Alben, Import/Export per Drag-and-drop oder Copy-and-paste, Stapelumbenennung und Dateisynchronisierung, sicheres Verschieben, Kopieren und Löschen.
- **Lokale KI-Suche** mit Textanfragen, visueller Ähnlichkeit, Motiven, Gesichtsgruppierung und optionaler Suche in über 50 Sprachen.
- **Metadatenbearbeitung und XMP-Synchronisierung**: Eingebettetes EXIF/IPTC/XMP und Begleitdateien lesen, Textfelder, Aufnahmedaten, GPS und IPTC-Orte bearbeiten sowie über **Metadaten in XMP speichern** / **Metadaten aus XMP lesen** oder optionales automatisches Speichern in XMP synchronisieren.
- **Intelligente Alben.** Eigene Gruppierung und Sortierung, Ordnernamenfilter und durchsuchbare Werteauswahl.
- **Import nach Datum** in Tages-, Monats-, Jahres- oder einzelne Ordner, mit ursprünglichen Dateinamen und Überspringen von Duplikaten.
- **Sammlungen und Tags** zum gemeinsamen Organisieren ausgewählter Dateien, ohne Originale zu verschieben oder zu kopieren. Verschlagwortung mit Tag-Baum, Drag-and-drop und Zählung je Teilbaum.
- **Duplikatbereinigung.** Regeln nach Ordner, Format, Größe und Datum, optionaler Abgleich mit ignorierten JPEG-Metadaten, freigebbarer Speicherplatz und Stapellöschung.
- **Auswahl- und Vergleichswerkzeuge.** Sofortvorschau mit der Leertaste, automatisches Weiterschalten nach der Bewertung, AF-Feldanzeige, Vierfachvergleich mit Histogrammen und Regeln zum Behalten von Duplikaten.
- **Integrierte Bearbeitung** zum Zuschneiden, Geradedrehen in beliebigen Winkeln, Drehen, Spiegeln, Skalieren und für grundlegende Bildanpassungen.
- **Fotocollage** zum Zusammenstellen ausgewählter Fotos als Raster, bündiges Mosaik oder Fotostapel.
- **Apple Live Photos und Google Motion Photos** mit Bewegungswiedergabe und gemeinsamem Filter für intelligente Alben.
- **RAW + JPEG/HEIC-Paare** als ein Eintrag, dessen zugehörige Dateien bei Dateiaktionen zusammenbleiben. Bei RAW-Paaren können Sie eine oder beide Dateien löschen. Bleibt eine Datei erhalten, bleibt auch die gemeinsame XMP-Begleitdatei erhalten.
- **Wählbare RAW-Miniaturen und Vorschauen** aus RAW-Rendering oder eingebetteter Kameravorschau, mit einstellbarer Helligkeit und Anzeige von RAW+JPEG-Paaren.
- **Anpassbare Dateiinfo.** Auswählbare Felder, Kameraeinstellungen (MakerNotes), bedarfsweise geladene Details und AF-Felder im Viewer.
- **Interaktive Kartenansicht** für Fotos und Videos mit Standortdaten, gruppiert nach den aktuellen Filtern.
- **Offline-Albenansicht** hält Alben auf getrennten oder Netzwerkspeichern mit zwischengespeicherten Miniaturen sichtbar.
- **Reine Cloud-Dateien.** OneDrive-Dateien bei Bedarf und macOS-Platzhalter werden ohne automatischen Download indiziert und angezeigt.
- **Anpassbare helle und dunkle Designs**, optional an das Systemdesign angepasst.
- **Breite Formatunterstützung** für über 60 Bild-, RAW- und Videoformate. Affinity-Dokumente (eingebettete Vorschau).

## Metadaten und Datenhoheit

Lap arbeitet direkt mit Ordnern. Die meisten angezeigten Informationen stammen aus den Dateien. Organisationsdaten lassen sich in standardisierte XMP-Begleitdateien schreiben und in anderen Foto-Apps lesen.

Lap liest kompatible Metadaten aus Lightroom, digiKam, darktable und ACDSee. Die unterstützten Felder hängen von der Anwendung ab.

### Vorhandene Metadaten lesen

- Ihre Originalfotos und -videos bleiben stets normale Dateien in ihren vorhandenen Ordnern.
- Beim Indizieren liest Lap eingebettetes EXIF, IPTC und XMP mit Aufnahme- und Organisationsdaten. Unter **Einstellungen → Metadaten → Metadaten importieren** können Sie Organisationsdaten in die lokale Datenbank übernehmen. Lokale Änderungen bleiben erhalten.
- Unterstützte Werte aus XMP-Begleitdateien haben Vorrang vor eingebetteten Werten, auch bei GPS und Aufnahmedatum.

### Unterstützte Änderungen in XMP speichern

- Titel, Überschrift, Beschreibung, Urheber, Copyright, Aufnahmedatum, GPS-Koordinaten und IPTC-Ortsfelder lassen sich in Lap bearbeiten und werden in der lokalen Datenbank gespeichert.
- **Metadaten in XMP speichern** (oder optionales automatisches Speichern in XMP unter **Einstellungen → Metadaten**) schreibt Tags (einschließlich hierarchischer Stichwörter), Bewertungen, Favoriten, Auswahlstatus, bearbeitbare Textfelder, Aufnahmedaten, GPS und IPTC-Orte in Begleitdateien, während andere XMP-Eigenschaften und die Originaldateien unverändert bleiben. **Metadaten aus XMP lesen** lädt unterstützte Felder bei Bedarf erneut aus Begleitdateien.
- Wenn Sie Dateien **in Lap** umbenennen, verschieben, kopieren, löschen oder importieren, aktualisiert Lap gleichzeitig seinen lokalen Katalog. Unterstützte zusammengehörige Dateien wie Apple-Live-Photo-Komponenten, XMP- und AAE-Begleitdateien und aktivierte RAW- + JPEG/HEIC-Paare werden dabei zusammengehalten. Bei RAW-Paaren können Sie eine oder beide Dateien löschen. Bleibt eine Datei erhalten, bleibt auch die gemeinsame XMP-Begleitdatei erhalten.
- Das Speichern einer integrierten Bildbearbeitung schreibt das resultierende Bild an den gewählten Speicherort.

### Was in der Lap-Datenbank bleibt

Diese Bibliotheksdaten speichert Lap in der lokalen Datenbank oder Bibliothekskonfiguration.

- Sammlungen, intelligente Alben, deren Regeln sowie Gruppierung, Sortierung und Anordnung
- KI-Suchdaten, Gesichtsdaten, Miniaturen und weitere Index- bzw. Cache-Daten
- Tags, Bewertungen, Favoriten, Auswahlstatus und bearbeitbare Metadatenfelder werden lokal gespeichert und können in XMP geschrieben werden.

Änderungen bleiben bis zur Auswahl von **Metadaten in XMP speichern** (oder Aktivierung des automatischen Speicherns in XMP) für die unterstützten Felder in der Datenbank. Sammlungen, intelligente Alben, KI-Suchdaten und Gesichtsdaten sind nicht in XMP enthalten. Sichern Sie die Datenbank; das Kopieren der Originale allein bewahrt diese Organisation nicht.

### Arbeiten mit Dateien außerhalb von Lap

Lap kann Ordner erneut scannen und viele Änderungen im Dateisystem erkennen. Bei aktiviertem Metadatenimport prüft Lap auch XMP-Begleitdateien auf Änderungen. Werden Dateien jedoch außerhalb von Lap umbenannt, verschoben, ersetzt oder kopiert, können nur in Lap gespeicherte Organisationsdaten beeinträchtigt werden.

Benennen und verschieben Sie Dateien in Lap, um die Sammlungszuordnung zu erhalten. Wenn ein externer Ordner oder ein externes Laufwerk verschoben wird, können Sie das Album in Lap neu verknüpfen, um die Katalogdaten zu behalten. Um unterstützte Metadaten mit anderen Apps zu teilen, verwenden Sie **Metadaten in XMP speichern** (oder aktivieren Sie das automatische Speichern in XMP) und halten Sie die XMP-Begleitdateien bei den jeweiligen Dateien. Wenn Sie Dateien auch außerhalb von Lap verwalten, sichern Sie die Datenbank und Konfiguration von Lap zusammen mit Ihren Fotos. Den Datenbankort können Sie in **Einstellungen → Erweitert** verwalten und dort auch eine Sicherung erstellen.

Das Löschen der Datenbank oder Konfiguration von Lap entfernt diese lokale Organisation und Indexdaten, löscht jedoch nicht Ihre Originalmediendateien.

## Lap deinstallieren

Lap arbeitet direkt mit Ihren vorhandenen Fotoordnern. Die Deinstallation von Lap oder das Löschen der Datenbank- und Cache-Dateien löscht **nicht** Ihre Originalfotos.

Die normale Deinstallation entfernt die Anwendung. Um Lap vollständig zu entfernen, beenden Sie Lap zuerst, deinstallieren Sie die Anwendung und löschen Sie anschließend die lokale Datenbank, den Miniatur-Cache und die Konfigurationsdateien mit den Befehlen für Ihre Plattform.

### macOS

Wenn Sie Lap mit Homebrew installiert haben:

```bash
brew uninstall --cask lap
```

Bei einer manuellen Installation beenden Sie Lap und verschieben Sie `Lap.app` aus dem Ordner `Applications` in den Papierkorb.

So entfernen Sie alle Datenbank-, Cache- und Konfigurationsdateien von Lap:

```bash
rm -rf "$HOME/Library/Application Support/com.julyx10.lap" \
       "$HOME/Library/Caches/com.julyx10.lap" \
       "$HOME/Library/WebKit/com.julyx10.lap"
rm -f "$HOME/Library/Preferences/com.julyx10.lap.plist"
```

### Windows

Öffnen Sie **Einstellungen > Apps > Installierte Apps**, suchen Sie **Lap** und wählen Sie **Deinstallieren**.

Öffnen Sie anschließend PowerShell und entfernen Sie alle Datenbank-, Cache- und Konfigurationsdateien von Lap:

```powershell
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue "$env:LOCALAPPDATA\com.julyx10.lap"
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue "$env:APPDATA\com.julyx10.lap"
```

### Linux

Bei einer DEB-Installation deinstallieren Sie das Paket:

```bash
sudo apt remove lap
```

Ein lokal installiertes Arch-Paket entfernen Sie mit `sudo pacman -R lap`.

Bei einer AppImage-Installation beenden Sie Lap und löschen die heruntergeladene `.AppImage`-Datei.

Entfernen Sie anschließend alle Datenbank-, Cache- und Konfigurationsdateien von Lap:

```bash
rm -rf "$HOME/.local/share/com.julyx10.lap" \
       "$HOME/.cache/com.julyx10.lap" \
       "$HOME/.config/com.julyx10.lap"
```

Wenn Sie in den Lap-Einstellungen ein benutzerdefiniertes Verzeichnis für die Datenbank ausgewählt haben, löschen Sie dieses Verzeichnis separat, nachdem Sie geprüft haben, dass es nur Lap-Datenbankdateien enthält.

## Aus dem Quellcode erstellen

Anforderungen: Node.js 20+, pnpm, Rust stabil.

```bash
# macOS System-Abhängigkeiten
xcode-select --install
brew install nasm pkg-config autoconf automake libtool cmake

# Linux System-Abhängigkeiten
# sudo apt install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev \
#   patchelf nasm clang pkg-config autoconf automake libtool cmake

# Klonen und Erstellen
git clone --recursive https://github.com/julyx10/lap.git
cd lap
git submodule update --init --recursive
cargo install tauri-cli --version "^2.0.0" --locked
./scripts/download_models.sh            # Windows: .\scripts\download_models.ps1
./scripts/download_ffmpeg_sidecar.sh    # Windows: .\scripts\download_ffmpeg_sidecar.ps1
cd src-vite && pnpm install && cd ..
cargo tauri dev
```

Distributionspakete können das System-libheif (1.17 oder neuer) anstelle des gebündelten libheif und libde265 verwenden. Setzen Sie `LAP_SYSTEM_LIBHEIF=1` für den Build. Die Submodule `third_party/libheif` und `third_party/libde265` werden dann nicht benötigt. Die HEVC-Dekodierung hängt von den Codec-Plugins des System-libheif ab.

### Arch Linux (x86_64)

Ein experimentelles Rezept für den Arch-Bau aus dem Quellcode befindet sich in [`contrib/aur`](../contrib/aur/README.md). Es wurde noch nicht im AUR veröffentlicht, daher ist `yay -S lap` noch nicht verfügbar. So bauen und installieren Sie es lokal unter Arch Linux:

```bash
cd contrib/aur
makepkg -s
sudo pacman -U lap-<version>-x86_64.pkg.tar.zst
```

Das Rezept fixiert einen Upstream-Quellcommit und prüft die mitgelieferten KI-Modelle und FFmpeg-Werkzeuge per Prüfsumme. Der Arch-Build deaktiviert die In-App-Selbstaktualisierung, damit pacman weiterhin für Updates verantwortlich ist; die Builds anderer Plattformen behalten ihren vorhandenen Updater. Details zum Bau und ausstehende Release-Prüfungen finden Sie im Rezept-Leitfaden.

## Unterstützte Formate

Lap unterstützt über 60 Bild-, RAW- und Videoformate.

| Typ | Formate |
| :--- | :--- |
| Bilder | JPG/JPEG/JFIF, PNG, GIF, BMP, TIFF, WebP, HEIC/HEIF/HIF, AVIF, JXL, PSD, EXR, HDR/RGBE, TGA, JPEG 2000 (JP2/J2K/J2C/JPC/JPF/JPX), DDS, DPX, QOI |
| RAW-Fotos | CR2, CR3, CRW, NEF, NRW, ARW, SRF, SR2, RAF, RW2, ORF, PEF, DNG, SRW, RWL, MRW, 3FR, MOS, IIQ, DCR, KDC, ERF, MEF, RAW, MDC |
| Affinity-Dokumente | AF, AFPHOTO, AFDESIGN, AFPUB (eingebettete Vorschau) |
| Videos | MP4, MOV, M4V, MKV, AVI, FLV, TS/MTS/M2TS, WMV, WebM, 3GP, MPG/MPEG, VOB, MOD/TOD, HEVC, ASF. Die H.264-Wiedergabe wird auf allen Plattformen unterstützt, mit automatischer Kompatibilitätsverarbeitung, wenn die native Wiedergabe nicht verfügbar ist. HEVC/H.265 und VP9 werden nativ auf macOS unterstützt. |

### Videowiedergabe unter Linux

Falls Videos nicht abgespielt werden, installieren Sie die GStreamer-Plugins:

```bash
sudo apt install gstreamer1.0-libav gstreamer1.0-plugins-good
```

## Architektur

- Kern: Tauri + Rust
- Frontend: Vue + Vite + Tailwind CSS
- Daten: SQLite

### Wichtige Bibliotheken

| Bibliothek | Zweck |
| :-- | :-- |
| [LibRaw](https://github.com/LibRaw/LibRaw) | RAW-Bilddekodierung und Extraktion von Miniaturen |
| [libheif](https://github.com/strukturag/libheif) | HEIC/HEIF/HIF-Bilddekodierung und Vorschaugenerierung |
| [libjpeg-turbo](https://libjpeg-turbo.org/) | Schnelle JPEG-Dekodierung und Miniatur-Generierung |
| [FFmpeg](https://ffmpeg.org/) | Videoverarbeitung und Miniatur-Generierung |
| [exiftool-rs](https://github.com/Le-Syl21/exiftool-rs) | Rust-Portierung von ExifTool |
| [Video.js](https://videojs.com/) | Plattformübergreifende Benutzeroberfläche für die Videowiedergabe |
| [ONNX Runtime](https://onnxruntime.ai/) | Lokale KI-Modell-Inferenz-Engine |
| [CLIP](https://github.com/openai/CLIP) | Bild-Text-Ähnlichkeitssuche |
| [InsightFace](https://github.com/deepinsight/insightface) | Gesichtserkennung und -identifizierung |
| [Leaflet](https://leafletjs.com/) | Interaktive Karte für Fotos mit Geotags |
| [daisyUI](https://daisyui.com/) | UI-Komponentenbibliothek |

## Lizenz

GPL-3.0-oder-später. Siehe [LICENSE](../LICENSE).

## Datenschutz

Details zum Umgang mit Daten und zu optionalen Onlinediensten finden Sie in der [Datenschutzerklärung](../PRIVACY.md).
