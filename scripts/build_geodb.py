#!/usr/bin/env python3
"""
Build compact binary geodb (cities.bin.gz) and per-locale translation packs
(geo_i18n/<locale>.json.gz) from official GeoNames dumps
(cities1000.zip + admin1CodesASCII.txt + alternateNamesV2.zip)
or legacy src-tauri/data/cities.csv.

Binary format (LAPG v1, little-endian):
  Header (20 bytes):
    magic:           4s  ("LAPG")
    version:         u16 (1)
    flags:           u16 (0)
    record_count:    u32
    string_count:    u32
    string_blob_len: u32
  String table:
    offsets:         u32[string_count + 1]
    blob:            u8[string_blob_len]  (UTF-8)
  Records (28 bytes each):
    lat:             f32
    lon:             f32
    geoname_id:      u32
    name_id:         u32
    admin1_id:       u32
    admin2_id:       u32
    cc_id:           u32
"""

from __future__ import annotations

import argparse
import csv
import gzip
import io
import json
import struct
import time
import zipfile
from pathlib import Path

MAGIC = b"LAPG"
VERSION = 1

# Map Lap locale -> GeoNames isolanguage codes in priority order
LOCALE_TO_GEONAMES: dict[str, list[str]] = {
    "ar": ["ar"],
    "cs": ["cs"],
    "de": ["de"],
    "es": ["es"],
    "fr": ["fr"],
    "hu": ["hu"],
    "it": ["it"],
    "ja": ["ja"],
    "ko": ["ko"],
    "nl": ["nl"],
    "pl": ["pl"],
    "pt": ["pt"],
    "ru": ["ru"],
    "tr": ["tr"],
    "uk": ["uk"],
    "vi": ["vi"],
    "zh-CN": ["zh-CN", "zh"],
    "zh-TW": ["zh-TW", "zh-Hant", "zh"],
}

ALL_GEONAMES_LANGS = {lang for langs in LOCALE_TO_GEONAMES.values() for lang in langs}


class StringPool:
    def __init__(self) -> None:
        self._map: dict[str, int] = {"": 0}
        self._list: list[bytes] = [b""]

    def intern(self, s: str) -> int:
        if not s:
            return 0
        idx = self._map.get(s)
        if idx is not None:
            return idx
        idx = len(self._list)
        self._map[s] = idx
        self._list.append(s.encode("utf-8"))
        return idx

    def pack(self) -> tuple[int, bytes, bytes]:
        offsets = bytearray()
        blob = bytearray()
        pos = 0
        for item in self._list:
            offsets.extend(struct.pack("<I", pos))
            blob.extend(item)
            pos += len(item)
        offsets.extend(struct.pack("<I", pos))
        return len(self._list), bytes(offsets), bytes(blob)


def write_gzip_bytes(dst: Path, data: bytes, level: int = 9) -> None:
    dst.parent.mkdir(parents=True, exist_ok=True)
    with dst.open("wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", compresslevel=level, fileobj=raw, mtime=0) as f:
            f.write(data)


def pack_lapg(records_bytes: bytes, count: int, pool: StringPool) -> bytes:
    string_count, offsets, blob = pool.pack()
    header = struct.pack("<4sHHIII", MAGIC, VERSION, 0, count, string_count, len(blob))
    return header + offsets + blob + records_bytes


def build_from_csv(csv_path: Path, out_gz: Path) -> None:
    t0 = time.perf_counter()
    pool = StringPool()
    records = bytearray()
    count = 0

    with csv_path.open("r", encoding="utf-8", newline="") as f:
        reader = csv.DictReader(f)
        for row in reader:
            lat = float(row["lat"])
            lon = float(row["lon"])
            name_id = pool.intern(row.get("name", ""))
            admin1_id = pool.intern(row.get("admin1", ""))
            admin2_id = pool.intern(row.get("admin2", ""))
            cc_id = pool.intern(row.get("cc", ""))
            records.extend(
                struct.pack("<ffIIIII", lat, lon, 0, name_id, admin1_id, admin2_id, cc_id)
            )
            count += 1

    raw = pack_lapg(bytes(records), count, pool)
    write_gzip_bytes(out_gz, raw, level=9)
    t1 = time.perf_counter()
    print(f"Built {out_gz} from CSV: {count:,} records, {len(raw)/1024/1024:.2f} MB raw -> {out_gz.stat().st_size/1024/1024:.2f} MB gz ({(t1-t0)*1000:.0f} ms)")


def build_from_geonames(geonames_dir: Path, out_dir: Path) -> None:
    t0 = time.perf_counter()
    admin1_path = geonames_dir / "admin1CodesASCII.txt"
    cities_zip = geonames_dir / "cities1000.zip"
    alt_zip = geonames_dir / "alternateNamesV2.zip"

    # 1. Load admin1CodesASCII.txt: code ("CC.ADMIN1") -> (name_ascii, geoname_id)
    admin1_by_code: dict[str, tuple[str, int]] = {}
    target_ids: set[int] = set()
    admin1_id_to_key: dict[int, str] = {}

    with admin1_path.open("r", encoding="utf-8") as f:
        for line in f:
            parts = line.rstrip("\n").split("\t")
            if len(parts) < 4:
                continue
            code, name_utf8, name_ascii, gid_str = parts[0], parts[1], parts[2], parts[3]
            cc = code.split(".", 1)[0]
            canonical = name_ascii or name_utf8
            gid = int(gid_str)
            admin1_by_code[code] = (canonical, gid)
            target_ids.add(gid)
            admin1_id_to_key[gid] = f"{cc}|{canonical}"

    # 2. Load cities1000.txt from zip
    pool = StringPool()
    records = bytearray()
    count = 0
    city_id_to_key: dict[int, str] = {}

    with zipfile.ZipFile(cities_zip, "r") as zf:
        with zf.open("cities1000.txt") as raw_f:
            for line_bytes in raw_f:
                parts = line_bytes.decode("utf-8").rstrip("\n").split("\t")
                if len(parts) < 15:
                    continue
                gid = int(parts[0])
                name = parts[2] or parts[1]  # asciiname fallback to utf8 name
                lat = float(parts[4])
                lon = float(parts[5])
                cc = parts[8]
                admin1_code = parts[10]
                admin2_code = parts[11]
                admin1_entry = admin1_by_code.get(f"{cc}.{admin1_code}")
                admin1 = admin1_entry[0] if admin1_entry else ""
                admin2 = admin2_code if admin2_code and not admin2_code.isdigit() else ""

                name_id = pool.intern(name)
                admin1_id = pool.intern(admin1)
                admin2_id = pool.intern(admin2)
                cc_id = pool.intern(cc)
                records.extend(
                    struct.pack("<ffIIIII", lat, lon, gid, name_id, admin1_id, admin2_id, cc_id)
                )
                count += 1
                target_ids.add(gid)
                city_id_to_key[gid] = f"{cc}|{name}"

    out_gz = out_dir / "cities.bin.gz"
    raw = pack_lapg(bytes(records), count, pool)
    write_gzip_bytes(out_gz, raw, level=9)
    t1 = time.perf_counter()
    print(
        f"Built {out_gz}: {count:,} cities, {len(raw)/1024/1024:.2f} MB raw -> "
        f"{out_gz.stat().st_size/1024/1024:.2f} MB gz ({(t1-t0):.1f}s)"
    )

    # 3. Stream alternateNamesV2.txt and collect best localized name per (geoname_id, lang)
    # Priority tuple: (isPreferredName, not isShortName, not isColloquial, not isHistoric)
    best_by_lang: dict[str, dict[int, tuple[tuple[int, int, int, int], str]]] = {
        lang: {} for lang in ALL_GEONAMES_LANGS
    }

    t2 = time.perf_counter()
    with zipfile.ZipFile(alt_zip, "r") as zf:
        with zf.open("alternateNamesV2.txt") as raw_f:
            for line_bytes in raw_f:
                parts = line_bytes.decode("utf-8").rstrip("\n").split("\t")
                if len(parts) < 8:
                    continue
                lang = parts[2]
                if lang not in ALL_GEONAMES_LANGS:
                    continue
                gid = int(parts[1])
                if gid not in target_ids:
                    continue
                alt_name = parts[3].strip()
                if not alt_name:
                    continue
                is_pref = 1 if parts[4] == "1" else 0
                is_short = 1 if parts[5] == "1" else 0
                is_colloq = 1 if parts[6] == "1" else 0
                is_hist = 1 if parts[7] == "1" else 0
                if is_hist:
                    continue
                score = (is_pref, 1 - is_short, 1 - is_colloq, 1 - is_hist)
                lang_map = best_by_lang[lang]
                prev = lang_map.get(gid)
                if prev is None or score > prev[0]:
                    lang_map[gid] = (score, alt_name)

    t3 = time.perf_counter()
    print(f"Parsed alternateNamesV2.zip in {(t3-t2):.1f}s")

    # 4. Emit per-locale compact JSON.gz files: { "a": { "CC|Admin1": "..." }, "c": { "CC|City": "..." } }
    i18n_dir = out_dir / "geo_i18n"
    total_i18n_bytes = 0
    for locale, geo_langs in LOCALE_TO_GEONAMES.items():
        admin1_map: dict[str, str] = {}
        city_map: dict[str, str] = {}

        for gid, key in admin1_id_to_key.items():
            canonical = key.split("|", 1)[1]
            for gl in geo_langs:
                hit = best_by_lang[gl].get(gid)
                if hit and hit[1] != canonical:
                    admin1_map[key] = hit[1]
                    break

        for gid, key in city_id_to_key.items():
            canonical = key.split("|", 1)[1]
            for gl in geo_langs:
                hit = best_by_lang[gl].get(gid)
                if hit and hit[1] != canonical:
                    city_map[key] = hit[1]
                    break

        payload = json.dumps(
            {"a": admin1_map, "c": city_map},
            ensure_ascii=False,
            separators=(",", ":"),
        ).encode("utf-8")
        out_locale = i18n_dir / f"{locale}.json.gz"
        write_gzip_bytes(out_locale, payload, level=9)
        sz = out_locale.stat().st_size
        total_i18n_bytes += sz
        print(
            f"  {locale:6s}: {len(admin1_map):4,} admin1, {len(city_map):5,} cities -> "
            f"{sz/1024:6.1f} KB gz"
        )

    print(f"Total i18n packs ({len(LOCALE_TO_GEONAMES)} locales): {total_i18n_bytes/1024/1024:.2f} MB gz")


def main() -> None:
    parser = argparse.ArgumentParser(description="Build compact binary geodb and i18n packs")
    parser.add_argument("--csv", type=Path, default=Path("src-tauri/data/cities.csv"))
    parser.add_argument("--geonames-dir", type=Path, default=None)
    parser.add_argument("--out-dir", type=Path, default=Path("src-tauri/data"))
    args = parser.parse_args()

    if args.geonames_dir:
        build_from_geonames(args.geonames_dir, args.out_dir)
    else:
        build_from_csv(args.csv, args.out_dir / "cities.bin.gz")


if __name__ == "__main__":
    main()
