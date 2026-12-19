# Introduction

**Lap** is a local-first photo manager built for people who want fast browsing, practical organization tools, and private on-device search.

## Why Lap?

Most photo apps force a tradeoff: either you get a simple folder viewer with very limited tools, or you upload your library to a cloud service that scans everything for you.

Lap is designed to avoid that compromise.

It works directly with your existing folders, keeps your library on your own device, and adds modern search and organization features without turning your photo collection into a cloud product.

### Key Features

- **Local First**: Your photos stay on your own disk. No mandatory cloud upload, no cloud indexing.
- **Fast Browsing**: Built with Rust and Tauri, with a rebuilt scanner and optimized local database for large libraries.
- **AI Search on Device**: Search with natural language, similar-image search, face clustering, and smart tags, all processed locally.
- **Multilingual Search**: Search in 50+ languages with optional multilingual models, available as an additional download when needed.
- **Interactive Map View**: Explore geotagged photos and videos in clusters that follow your current filters.
- **Live and Motion Photos**: Play Apple Live Photos and supported Google Motion Photos, with a unified Smart Album filter.
- **Practical Organization**: Use Smart Albums, collections, hierarchical tags, ratings, and bulk duplicate cleanup to organize your library.
- **Metadata & XMP Sync**: Read embedded EXIF/IPTC/XMP and sidecars, edit text, capture dates, GPS, and IPTC locations, and sync via manual or opt-in automatic XMP writeback.
- **Flexible Viewing**: Browse by date, use random sorting, switch between Grid, Filmstrip, and Map, compare four images, and customize thumbnail size and corners for your display.
- **RAW Support**: Group RAW + JPEG/HEIC pairs and choose RAW rendering or embedded previews for thumbnails and viewing.
- **Broad Video Support**: Open MP4, MOV, AVI, MKV, and 20+ other video formats across platforms.
- **Built-in Editing Tools**: Crop, rotate, straighten horizons, adjust colors, and save changes without leaving the app.
- **Photo Collage**: Arrange selected photos in grid, mosaic, or picture-pile layouts, then export or print the result.
- **Offline Albums**: Browse cached thumbnails and metadata when removable or network storage is disconnected.
- **Nineteen UI Languages**: Choose from nineteen interface languages, with dates formatted using your system region by default.
- **Folder-Based Workflow**: Lap reflects your real folder structure instead of forcing an import-only library model.
- **Date-Organized Import**: Import into day, month, year, or single-folder layouts, preserving filenames and skipping duplicate content.

![Lap Map View showing geotagged photos](/screenshots/lap_map_view.png)

## Getting Started

Lap is currently available for macOS, Linux, and Windows.

- [Download the latest release](https://github.com/julyx10/lap/releases)
- macOS: Install with Homebrew: `brew install --cask lap`, or download the `_aarch64.dmg` / `_x64.dmg` file manually.
- Linux: Install the `_amd64.deb` or `_arm64.deb` package on Debian-based distributions, or run the `_amd64.AppImage` / `_aarch64.AppImage` package.
- Windows: Download the `_x64_en-US.msi` or `_arm64_en-US.msi` installer and complete the setup wizard.
- [Check out what's new in v0.4.2](/guide/release-notes/v0.4.2)

## Interactive Demo

[Try Lap in your browser](../demos/lap/index.html){target="_self"}. Guides can link directly to a demo panel or settings page:

- [Smart Albums](../demos/lap/index.html#panel=smart-albums){target="_self"}
- [Search settings](../demos/lap/index.html#settings=search){target="_self"}
- [Duplicates](../demos/lap/index.html#view=duplicates){target="_self"}
- [Map view](../demos/lap/index.html#view=map){target="_self"}
- [Filmstrip view](../demos/lap/index.html#view=filmstrip){target="_self"}
- [Dutch demo](../demos/lap/index.html#lang=nl){target="_self"}

Supported `panel` values: `library`, `albums`, `smart-albums`, `calendar`, `tags`, `people`, `location`, `camera`.
Supported `settings` values: `general`, `grid`, `image-view`, `raw`, `metadata`, `search`, `advanced`, `shortcuts`, `about`.
Supported `view` values: `duplicates` (opens the right-hand duplicates pane), `map`, `filmstrip`.
Use a supported UI language code for `lang`. Parameters can be combined, for example `#panel=tags&lang=nl`.
Links are applied when the demo opens; unknown values are ignored.
