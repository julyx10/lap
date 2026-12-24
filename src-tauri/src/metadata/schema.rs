//! Field registry. Source names, encodings, priorities and write capabilities live here.
//! Parsers and catalog merging consume these definitions without duplicating aliases.

/// Bump when changed mappings must backfill unchanged catalog entries.
pub(crate) const IMPORT_PREFIX: &str = "embedded-v12:";

pub const NS_LR: &str = "http://ns.adobe.com/lightroom/1.0/";
pub const NS_DIGIKAM: &str = "http://www.digikam.org/ns/1.0/";
pub const NS_ACDSEE: &str = "http://ns.acdsee.com/iptc/1.0/";
pub const NS_MWG_RS: &str = "http://www.metadataworkinggroup.com/schemas/regions/";
pub const NS_ST_AREA: &str = "http://ns.adobe.com/xmp/sType/Area#";
pub const NS_ST_DIM: &str = "http://ns.adobe.com/xap/1.0/sType/Dimensions#";
pub const NS_MICROSOFT_PHOTO_1_2: &str = "http://ns.microsoft.com/photo/1.2/";

#[derive(Clone, Copy)]
pub(super) enum Encoding {
    Flat,
    Path(char),
    Categories,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum WriteRule {
    Always,
    IfPresentOrPaths,
    IfPresent,
    Preserve,
}

pub(super) struct Format {
    pub(super) uri: &'static str,
    pub(super) prefix: &'static str,
    pub(super) property: &'static str,
    pub(super) backend_name: &'static str,
    pub(super) encoding: Encoding,
    pub(super) container: &'static str,
    pub(super) write: WriteRule,
}

pub(super) const FORMATS: &[Format] = &[
    // A test-only schema proves that the parser/writer need no per-app changes.
    #[cfg(test)]
    Format {
        uri: "urn:lap:test-keywords",
        prefix: "testtags",
        property: "paths",
        backend_name: "TestPaths",
        encoding: Encoding::Path('>'),
        container: "Bag",
        write: WriteRule::IfPresent,
    },
    Format {
        uri: NS_DC,
        prefix: "dc",
        property: "subject",
        backend_name: "Subject",
        encoding: Encoding::Flat,
        container: "Bag",
        write: WriteRule::Always,
    },
    Format {
        uri: NS_LR,
        prefix: "lr",
        property: "hierarchicalSubject",
        backend_name: "HierarchicalSubject",
        encoding: Encoding::Path('|'),
        container: "Bag",
        write: WriteRule::IfPresentOrPaths,
    },
    Format {
        uri: NS_DIGIKAM,
        prefix: "digiKam",
        property: "TagsList",
        backend_name: "TagsList",
        encoding: Encoding::Path('/'),
        container: "Seq",
        write: WriteRule::IfPresent,
    },
    Format {
        uri: NS_ACDSEE,
        prefix: "acdsee",
        property: "categories",
        backend_name: "Categories",
        encoding: Encoding::Categories,
        container: "",
        write: WriteRule::IfPresent,
    },
];

#[derive(Clone, Copy)]
pub(super) enum SystemEncoding {
    WindowsUtf16,
    FinderTags,
    PlistString,
    Utf8,
    CommaSeparated,
    RatingTen,
}

pub(super) struct SystemMapping {
    pub(super) source: &'static str,
    pub(super) field: CatalogField,
    pub(super) encoding: SystemEncoding,
}

pub(super) const WINDOWS_FIELDS: &[SystemMapping] = &[
    SystemMapping {
        source: "XPKeywords",
        field: CatalogField::Tags,
        encoding: SystemEncoding::WindowsUtf16,
    },
    SystemMapping {
        source: "XPComment",
        field: CatalogField::Description,
        encoding: SystemEncoding::WindowsUtf16,
    },
];

// Kept in one table so source names, decoders and destinations stay together.
pub(super) const MACOS_FIELDS: &[SystemMapping] = &[
    SystemMapping {
        source: "com.apple.metadata:_kMDItemUserTags",
        field: CatalogField::Tags,
        encoding: SystemEncoding::FinderTags,
    },
    SystemMapping {
        source: "com.apple.metadata:kMDItemFinderComment",
        field: CatalogField::Description,
        encoding: SystemEncoding::PlistString,
    },
];
pub(super) const LINUX_FIELDS: &[SystemMapping] = &[
    SystemMapping {
        source: "user.xdg.tags",
        field: CatalogField::Tags,
        encoding: SystemEncoding::CommaSeparated,
    },
    SystemMapping {
        source: "user.xdg.comment",
        field: CatalogField::Description,
        encoding: SystemEncoding::Utf8,
    },
    SystemMapping {
        source: "user.baloo.rating",
        field: CatalogField::Rating,
        encoding: SystemEncoding::RatingTen,
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DetailSection {
    Source,
    Capture,
    Location,
    CameraSettings,
}

impl DetailSection {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "source" => Some(Self::Source),
            "capture" => Some(Self::Capture),
            "location" => Some(Self::Location),
            "cameraSettings" => Some(Self::CameraSettings),
            _ => None,
        }
    }
}

/// When `Some`, restricts tag matching strictly to `(family0, family1, tag_name)`
/// triples in priority order, preventing MakerNotes from shadowing standard EXIF.
pub(super) type MakerSource = (&'static str, &'static str, &'static str);

/// Detail keys are the existing frontend contract. Original descriptions remain
/// separate from editable catalog descriptions.
pub(super) struct DetailField {
    pub key: &'static str,
    pub backend_names: &'static [&'static str],
    pub xmp: Option<XmpProperty>,
    pub stored: bool,
    pub descriptive: bool,
    pub section: Option<DetailSection>,
    pub maker_sources: Option<&'static [MakerSource]>,
}

pub(super) const DETAIL_FIELDS: &[DetailField] = &[
    DetailField {
        key: "title",
        backend_names: &["Title", "ObjectName"],
        xmp: Some(XmpProperty {
            uri: NS_DC,
            prefix: "dc",
            name: "title",
        }),
        stored: true,
        descriptive: true,
        section: Some(DetailSection::Source),
        maker_sources: None,
    },
    DetailField {
        key: "headline",
        backend_names: &["Headline"],
        xmp: Some(XmpProperty { uri: NS_PHOTOSHOP, prefix: "photoshop", name: "Headline" }),
        stored: true,
        descriptive: true,
        section: Some(DetailSection::Source),
        maker_sources: None,
    },
    DetailField {
        key: "creator",
        backend_names: &["Creator", "By-line", "Artist"],
        xmp: Some(XmpProperty {
            uri: NS_DC,
            prefix: "dc",
            name: "creator",
        }),
        stored: true,
        descriptive: true,
        section: Some(DetailSection::Source),
        maker_sources: None,
    },
    DetailField {
        key: "copyright",
        backend_names: &["Rights", "CopyrightNotice", "Copyright"],
        xmp: Some(XmpProperty {
            uri: NS_DC,
            prefix: "dc",
            name: "rights",
        }),
        stored: true,
        descriptive: true,
        section: Some(DetailSection::Source),
        maker_sources: None,
    },
    DetailField {
        key: "description",
        backend_names: &["Description", "Caption-Abstract", "ImageDescription"],
        xmp: Some(XmpProperty {
            uri: NS_DC,
            prefix: "dc",
            name: "description",
        }),
        stored: true,
        descriptive: true,
        section: Some(DetailSection::Source),
        maker_sources: None,
    },
    DetailField {
        key: "credit",
        backend_names: &["Credit"],
        xmp: Some(XmpProperty {
            uri: NS_PHOTOSHOP,
            prefix: "photoshop",
            name: "Credit",
        }),
        stored: false,
        descriptive: true,
        section: Some(DetailSection::Source),
        maker_sources: None,
    },
    DetailField {
        key: "source",
        backend_names: &["Source"],
        xmp: Some(XmpProperty {
            uri: NS_PHOTOSHOP,
            prefix: "photoshop",
            name: "Source",
        }),
        stored: false,
        descriptive: true,
        section: Some(DetailSection::Source),
        maker_sources: None,
    },
    DetailField {
        key: "usageTerms",
        backend_names: &["UsageTerms"],
        xmp: Some(XmpProperty {
            uri: "http://ns.adobe.com/xap/1.0/rights/",
            prefix: "xmpRights",
            name: "UsageTerms",
        }),
        stored: false,
        descriptive: true,
        section: Some(DetailSection::Source),
        maker_sources: None,
    },
    DetailField {
        key: "rightsUrl",
        backend_names: &["WebStatement"],
        xmp: Some(XmpProperty {
            uri: "http://ns.adobe.com/xap/1.0/rights/",
            prefix: "xmpRights",
            name: "WebStatement",
        }),
        stored: false,
        descriptive: true,
        section: Some(DetailSection::Source),
        maker_sources: None,
    },
    DetailField {
        key: "software",
        backend_names: &["CreatorTool", "Software"],
        xmp: Some(XmpProperty {
            uri: NS_XMP,
            prefix: "xmp",
            name: "CreatorTool",
        }),
        stored: true,
        descriptive: true,
        section: Some(DetailSection::Source),
        maker_sources: None,
    },
    DetailField {
        key: "flash",
        backend_names: &["Flash"],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::Capture),
        maker_sources: None,
    },
    DetailField {
        key: "whiteBalance",
        backend_names: &["WhiteBalance"],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::Capture),
        maker_sources: None,
    },
    DetailField {
        key: "exposureMode",
        backend_names: &["ExposureMode"],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::Capture),
        maker_sources: None,
    },
    DetailField {
        key: "exposureProgram",
        backend_names: &["ExposureProgram"],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::Capture),
        maker_sources: None,
    },
    DetailField {
        key: "meteringMode",
        backend_names: &["MeteringMode"],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::Capture),
        maker_sources: None,
    },
    DetailField {
        key: "focalLength35mm",
        backend_names: &["FocalLengthIn35mmFormat"],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::Capture),
        maker_sources: None,
    },
    DetailField {
        key: "timeZone",
        backend_names: &["OffsetTimeOriginal"],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::Capture),
        maker_sources: None,
    },
    DetailField {
        key: "sublocation",
        backend_names: &["Location", "Sub-location"],
        xmp: Some(XmpProperty {
            uri: NS_IPTC_CORE,
            prefix: "Iptc4xmpCore",
            name: "Location",
        }),
        stored: true,
        descriptive: true,
        section: Some(DetailSection::Location),
        maker_sources: None,
    },
    DetailField {
        key: "city",
        backend_names: &["City"],
        xmp: Some(XmpProperty {
            uri: NS_PHOTOSHOP,
            prefix: "photoshop",
            name: "City",
        }),
        stored: true,
        descriptive: true,
        section: Some(DetailSection::Location),
        maker_sources: None,
    },
    DetailField {
        key: "state",
        backend_names: &["State", "Province-State"],
        xmp: Some(XmpProperty {
            uri: NS_PHOTOSHOP,
            prefix: "photoshop",
            name: "State",
        }),
        stored: true,
        descriptive: true,
        section: Some(DetailSection::Location),
        maker_sources: None,
    },
    DetailField {
        key: "country",
        backend_names: &["Country", "Country-PrimaryLocationName"],
        xmp: Some(XmpProperty {
            uri: NS_PHOTOSHOP,
            prefix: "photoshop",
            name: "Country",
        }),
        stored: true,
        descriptive: true,
        section: Some(DetailSection::Location),
        maker_sources: None,
    },
    DetailField {
        key: "countryCode",
        backend_names: &["CountryCode", "Country-PrimaryLocationCode"],
        xmp: Some(XmpProperty {
            uri: NS_IPTC_CORE,
            prefix: "Iptc4xmpCore",
            name: "CountryCode",
        }),
        stored: true,
        descriptive: true,
        section: Some(DetailSection::Location),
        maker_sources: None,
    },
    DetailField {
        key: "direction",
        backend_names: &["GPSImgDirection"],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::Location),
        maker_sources: None,
    },
    DetailField {
        key: "directionRef",
        backend_names: &["GPSImgDirectionRef"],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::Location),
        maker_sources: None,
    },
    // Camera Settings (MakerNotes-scoped, read-only, never stored in catalog rows)
    // --- Fujifilm ---
    DetailField {
        key: "filmSimulation",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "FujiFilm", "FilmMode")]),
    },
    DetailField {
        key: "dynamicRange",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[]),
    },
    DetailField {
        key: "highlightTone",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "FujiFilm", "HighlightTone")]),
    },
    DetailField {
        key: "shadowTone",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "FujiFilm", "ShadowTone")]),
    },
    DetailField {
        key: "grainEffect",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Olympus", "FilmGrainEffect")]),
    },
    DetailField {
        key: "colorChromeEffect",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "FujiFilm", "ColorChromeEffect")]),
    },
    DetailField {
        key: "colorChromeFxBlue",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "FujiFilm", "ColorChromeFXBlue")]),
    },
    // --- Canon ---
    DetailField {
        key: "pictureStyle",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Canon", "PictureStyle")]),
    },
    DetailField {
        key: "autoLightingOptimizer",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[
            ("MakerNotes", "Canon", "AutoLightingOptimizer"),
            ("MakerNotes", "CanonCustom", "AutoLightingOptimizer"),
        ]),
    },
    DetailField {
        key: "highlightTonePriority",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[
            ("MakerNotes", "Canon", "HighlightTonePriority"),
            ("MakerNotes", "CanonCustom", "HighlightTonePriority"),
        ]),
    },
    // --- Nikon ---
    DetailField {
        key: "pictureControl",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Nikon", "PictureControlName")]),
    },
    DetailField {
        key: "activeDLighting",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Nikon", "ActiveD-Lighting")]),
    },
    // --- Sony ---
    DetailField {
        key: "creativeStyle",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Sony", "CreativeStyle")]),
    },
    DetailField {
        key: "pictureProfile",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Sony", "PictureProfile")]),
    },
    DetailField {
        key: "pictureEffect",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Sony", "PictureEffect")]),
    },
    DetailField {
        key: "dynamicRangeOptimizer",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Sony", "DynamicRangeOptimizer")]),
    },
    // --- Panasonic / Leica ---
    DetailField {
        key: "photoStyle",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Panasonic", "PhotoStyle")]),
    },
    DetailField {
        key: "intelligentDRange",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Panasonic", "IntelligentD-Range")]),
    },
    // --- Olympus / OM System ---
    DetailField {
        key: "pictureMode",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Olympus", "PictureMode")]),
    },
    DetailField {
        key: "artFilter",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Olympus", "ArtFilter")]),
    },
    DetailField {
        key: "gradation",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Olympus", "Gradation")]),
    },
    // --- Ricoh / Pentax ---
    DetailField {
        key: "imageTone",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Pentax", "ImageTone")]),
    },
    DetailField {
        key: "dynamicRangeExpansion",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Pentax", "DynamicRangeExpansion")]),
    },
    DetailField {
        key: "shadowCorrection",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Pentax", "ShadowCorrection")]),
    },
    DetailField {
        key: "highlightCorrection",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[("MakerNotes", "Pentax", "HighlightCorrection")]),
    },
    // --- Shared cross-brand Camera Settings ---
    DetailField {
        key: "contrast",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[
            ("MakerNotes", "FujiFilm", "Contrast"),
            ("MakerNotes", "Canon", "Contrast"),
            ("MakerNotes", "Nikon", "Contrast"),
            ("MakerNotes", "Sony", "Contrast"),
            ("MakerNotes", "Panasonic", "Contrast"),
            ("MakerNotes", "Leica", "Contrast"),
            ("MakerNotes", "Olympus", "PictureModeContrast"),
            ("MakerNotes", "Olympus", "ContrastSetting"),
            ("MakerNotes", "Pentax", "Contrast"),
        ]),
    },
    DetailField {
        key: "saturation",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[
            ("MakerNotes", "FujiFilm", "Saturation"),
            ("MakerNotes", "Canon", "Saturation"),
            ("MakerNotes", "Nikon", "Saturation"),
            ("MakerNotes", "Sony", "Saturation"),
            ("MakerNotes", "Panasonic", "Saturation"),
            ("MakerNotes", "Leica", "Saturation"),
            ("MakerNotes", "Olympus", "PictureModeSaturation"),
            ("MakerNotes", "Olympus", "CustomSaturation"),
            ("MakerNotes", "Pentax", "Saturation"),
        ]),
    },
    DetailField {
        key: "sharpness",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[
            ("MakerNotes", "FujiFilm", "Sharpness"),
            ("MakerNotes", "Canon", "Sharpness"),
            ("MakerNotes", "Nikon", "Sharpness"),
            ("MakerNotes", "Sony", "Sharpness"),
            ("MakerNotes", "Panasonic", "Sharpness"),
            ("MakerNotes", "Olympus", "PictureModeSharpness"),
            ("MakerNotes", "Olympus", "SharpnessSetting"),
            ("MakerNotes", "Pentax", "Sharpness"),
        ]),
    },
    DetailField {
        key: "noiseReduction",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[
            ("MakerNotes", "FujiFilm", "NoiseReduction"),
            ("MakerNotes", "Canon", "HighISONoiseReduction"),
            ("MakerNotes", "CanonCustom", "HighISONoiseReduction"),
            ("MakerNotes", "Nikon", "HighISONoiseReduction"),
            ("MakerNotes", "Sony", "HighISONoiseReduction"),
            ("MakerNotes", "Panasonic", "NoiseReduction"),
            ("MakerNotes", "Olympus", "NoiseFilter"),
            ("MakerNotes", "Olympus", "NoiseReduction"),
            ("MakerNotes", "Pentax", "HighISONoiseReduction"),
            ("MakerNotes", "Pentax", "NoiseReduction"),
            ("MakerNotes", "Ricoh", "NoiseReduction"),
        ]),
    },
    DetailField {
        key: "clarity",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[
            ("MakerNotes", "FujiFilm", "Clarity"),
            ("MakerNotes", "Nikon", "Clarity"),
            ("MakerNotes", "Pentax", "ClarityControl"),
        ]),
    },
    DetailField {
        key: "whiteBalanceShift",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[
            ("MakerNotes", "FujiFilm", "WhiteBalanceFineTune"),
            ("MakerNotes", "Nikon", "WhiteBalanceFineTune"),
            ("MakerNotes", "Sony", "WBShiftAB_GM"),
            ("MakerNotes", "Olympus", "WhiteBalanceFineTune"),
        ]),
    },
    DetailField {
        key: "focusMode",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[
            ("MakerNotes", "FujiFilm", "FocusMode"),
            ("MakerNotes", "Canon", "FocusMode"),
            ("MakerNotes", "Nikon", "FocusMode"),
            ("MakerNotes", "Sony", "FocusMode"),
            ("MakerNotes", "Panasonic", "FocusMode"),
            ("MakerNotes", "Olympus", "FocusMode"),
            ("MakerNotes", "Pentax", "FocusMode"),
        ]),
    },
    DetailField {
        key: "driveMode",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[
            ("MakerNotes", "FujiFilm", "DriveMode"),
            ("MakerNotes", "Canon", "ContinuousDrive"),
            ("MakerNotes", "Nikon", "ReleaseMode"),
            ("MakerNotes", "Nikon", "ShootingMode"),
            ("MakerNotes", "Sony", "ReleaseMode"),
            ("MakerNotes", "Olympus", "DriveMode"),
            ("MakerNotes", "Pentax", "DriveMode"),
        ]),
    },
    DetailField {
        key: "imageStabilization",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[
            ("MakerNotes", "FujiFilm", "ImageStabilization"),
            ("MakerNotes", "Canon", "ImageStabilization"),
            ("MakerNotes", "Nikon", "VibrationReduction"),
            ("MakerNotes", "Nikon", "ImageStabilization"),
            ("MakerNotes", "Sony", "ImageStabilization"),
            ("MakerNotes", "Panasonic", "ImageStabilization"),
            ("MakerNotes", "Olympus", "ImageStabilization"),
            ("MakerNotes", "Pentax", "ShakeReduction"),
        ]),
    },
    DetailField {
        key: "shutterCount",
        backend_names: &[],
        xmp: None,
        stored: false,
        descriptive: false,
        section: Some(DetailSection::CameraSettings),
        maker_sources: Some(&[
            ("MakerNotes", "Nikon", "ShutterCount"),
            ("MakerNotes", "Sony", "ShutterCount"),
            ("MakerNotes", "Pentax", "ShutterCount"),
        ]),
    },
    DetailField {
        key: "iccProfile",
        backend_names: &["ProfileDescription"],
        xmp: None,
        stored: true,
        descriptive: false,
        section: None,
        maker_sources: None,
    },
    DetailField {
        key: "colorSpace",
        backend_names: &["ColorSpace"],
        xmp: None,
        stored: true,
        descriptive: false,
        section: None,
        maker_sources: None,
    },
];

// Canonical XMP Namespace URIs
/// Lap-owned schema. URI identity is stable and need not resolve to a web page.
pub const NS_LAP: &str = "https://github.com/julyx10/lap/ns/1.0/";
pub const NS_XMP: &str = "http://ns.adobe.com/xap/1.0/";
pub const NS_XMP_DM: &str = "http://ns.adobe.com/xmp/1.0/DynamicMedia/";
pub const NS_DARKTABLE: &str = "http://darktable.sf.net/";
pub const NS_DC: &str = "http://purl.org/dc/elements/1.1/";
pub const NS_EXIF: &str = "http://ns.adobe.com/exif/1.0/";
pub const NS_PHOTOSHOP: &str = "http://ns.adobe.com/photoshop/1.0/";
pub const NS_IPTC_CORE: &str = "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/";
pub const NS_RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// Catalog fields have stable dirty bits shared by imports, edit tracking and export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CatalogField {
    Rating,
    Culling,
    Description,
    Tags,
    Favorite,
}

impl CatalogField {
    pub const fn mask(self) -> i32 {
        match self {
            Self::Rating => 1,
            Self::Culling => 2,
            Self::Description => 4,
            Self::Tags => 8,
            Self::Favorite => 16,
        }
    }

    pub const fn column(self) -> Option<&'static str> {
        match self {
            Self::Rating => Some("rating"),
            Self::Culling => Some("culling_flag"),
            Self::Description => Some("comments"),
            Self::Favorite => Some("is_favorite"),
            Self::Tags => None,
        }
    }
}

// Explicit edits are tracked separately from fields populated by import.
pub(crate) const EDITABLE_XMP_TEXT: [(&str, &str, i32); 9] = [
    ("e_title", "title", 32),
    ("e_headline", "headline", 64),
    ("e_artist", "creator", 128),
    ("e_copyright", "copyright", 256),
    ("e_sublocation", "sublocation", 2048),
    ("e_city", "city", 4096),
    ("e_state", "state", 8192),
    ("e_country", "country", 16384),
    ("e_country_code", "countryCode", 32768),
];
pub(crate) const IPTC_LOCATION_COLUMNS: [&str; 5] = [
    "e_sublocation",
    "e_city",
    "e_state",
    "e_country",
    "e_country_code",
];
pub(crate) const CAPTURE_DATE_BIT: i32 = 512;
pub(crate) const GPS_BIT: i32 = 1024;
pub(crate) const FACE_REGION_BIT: i32 = 65536;

pub(super) const CATALOG_FIELDS: &[CatalogField] = &[
    CatalogField::Rating,
    CatalogField::Culling,
    CatalogField::Description,
    CatalogField::Tags,
    CatalogField::Favorite,
];

#[derive(Clone, Copy)]
pub(super) struct XmpProperty {
    pub uri: &'static str,
    pub prefix: &'static str,
    pub name: &'static str,
}

impl XmpProperty {
    pub fn matches(self, uri: &str, name: &str) -> bool {
        self.uri == uri && self.name == name
    }

    pub fn qualified_name(self) -> String {
        format!("{}:{}", self.prefix, self.name)
    }

    pub fn text_xml(self, escaped_value: &str) -> String {
        let name = self.qualified_name();
        format!("<{name}>{escaped_value}</{name}>")
    }
}

pub(super) const FAVORITE: XmpProperty = XmpProperty {
    uri: NS_LAP,
    prefix: "lap",
    name: "Favorite",
};
pub(super) const RATING: XmpProperty = XmpProperty {
    uri: NS_XMP,
    prefix: "xmp",
    name: "Rating",
};
pub(super) const PICK: XmpProperty = XmpProperty {
    uri: NS_XMP_DM,
    prefix: "xmpDM",
    name: "pick",
};
pub(super) const GOOD: XmpProperty = XmpProperty {
    uri: NS_XMP_DM,
    prefix: "xmpDM",
    name: "good",
};
pub(super) const REJECTED: XmpProperty = XmpProperty {
    uri: NS_DARKTABLE,
    prefix: "darktable",
    name: "rejected",
};
pub(super) const DIGIKAM_PICK: XmpProperty = XmpProperty {
    uri: NS_DIGIKAM,
    prefix: "digiKam",
    name: "PickLabel",
};
pub(super) const LABEL: XmpProperty = XmpProperty {
    uri: NS_XMP,
    prefix: "xmp",
    name: "Label",
};
// First present value wins, including explicit clears.
pub(super) const DESCRIPTION: &[XmpProperty] = &[
    XmpProperty {
        uri: NS_DC,
        prefix: "dc",
        name: "description",
    },
    XmpProperty {
        uri: NS_PHOTOSHOP,
        prefix: "photoshop",
        name: "Caption",
    },
    XmpProperty {
        uri: NS_EXIF,
        prefix: "exif",
        name: "UserComment",
    },
];

// Standard descriptions precede legacy caption/comment aliases.
pub(super) const EMBEDDED_DESCRIPTION: &[&str] =
    &["Description", "Caption-Abstract", "ImageDescription"];
pub(super) const LEGACY_DESCRIPTION: &[&str] = &["Caption", "UserComment"];
pub(super) const SOURCE_PRIORITY: &[&str] = &["XMP", "IPTC", "EXIF"];
pub(super) const IPTC_KEYWORDS: (&str, &str) = ("IPTC", "Keywords");

/// Native EXIF selectors and backend aliases share the same identity.
#[derive(Clone, Copy)]
pub(crate) enum CaptureField {
    Make,
    Model,
    DateTimeOriginal,
    DateTimeDigitized,
    Software,
    Artist,
    Copyright,
    ImageDescription,
    LensMake,
    LensModel,
    ExposureBiasValue,
    ExposureTime,
    FNumber,
    FocalLength,
    PhotographicSensitivity,
    Flash,
    Orientation,
    GPSLatitude,
    GPSLongitude,
    GPSLatitudeRef,
    GPSLongitudeRef,
    GPSAltitude,
}

impl CaptureField {
    fn definition(self) -> (exif::Tag, &'static str) {
        match self {
            Self::Make => (exif::Tag::Make, "Make"),
            Self::Model => (exif::Tag::Model, "Model"),
            Self::DateTimeOriginal => (exif::Tag::DateTimeOriginal, "DateTimeOriginal"),
            Self::DateTimeDigitized => (exif::Tag::DateTimeDigitized, "CreateDate"),
            Self::Software => (exif::Tag::Software, "Software"),
            Self::Artist => (exif::Tag::Artist, "Artist"),
            Self::Copyright => (exif::Tag::Copyright, "Copyright"),
            Self::ImageDescription => (exif::Tag::ImageDescription, "ImageDescription"),
            Self::LensMake => (exif::Tag::LensMake, "LensMake"),
            Self::LensModel => (exif::Tag::LensModel, "LensModel"),
            Self::ExposureBiasValue => (exif::Tag::ExposureBiasValue, "ExposureBiasValue"),
            Self::ExposureTime => (exif::Tag::ExposureTime, "ExposureTime"),
            Self::FNumber => (exif::Tag::FNumber, "FNumber"),
            Self::FocalLength => (exif::Tag::FocalLength, "FocalLength"),
            Self::PhotographicSensitivity => (
                exif::Tag::PhotographicSensitivity,
                "PhotographicSensitivity",
            ),
            Self::Flash => (exif::Tag::Flash, "Flash"),
            Self::Orientation => (exif::Tag::Orientation, "Orientation"),
            Self::GPSLatitude => (exif::Tag::GPSLatitude, "GPSLatitude"),
            Self::GPSLongitude => (exif::Tag::GPSLongitude, "GPSLongitude"),
            Self::GPSLatitudeRef => (exif::Tag::GPSLatitudeRef, "GPSLatitudeRef"),
            Self::GPSLongitudeRef => (exif::Tag::GPSLongitudeRef, "GPSLongitudeRef"),
            Self::GPSAltitude => (exif::Tag::GPSAltitude, "GPSAltitude"),
        }
    }

    pub fn exif(self) -> exif::Tag {
        self.definition().0
    }
    pub fn backend_name(self) -> &'static str {
        self.definition().1
    }
}

pub(super) const TECHNICAL_GROUPS: &[&str] =
    &["EXIF", "XMP", "ICC_Profile", "PNG", "File", "QuickTime"];
pub(super) const BIT_DEPTH_NAMES: &[&str] = &["BitsPerSample", "BitDepth"];
pub(super) const BIT_DEPTH_GROUPS: &[&str] = &["EXIF", "PNG", "File"];
pub(super) const LENS_ID: (&str, &str) = ("Composite", "LensID");

/// Apple image marker aliases, in discovery order.
pub(crate) const APPLE_CONTENT_IDENTIFIER_MARKERS: &[&str] = &[
    "com.apple.quicktime.content.identifier",
    "ContentIdentifier",
];

/// ffprobe format and stream tag aliases, in discovery order.
pub(crate) const APPLE_VIDEO_CONTENT_IDENTIFIER_KEYS: &[&str] = &[
    "com.apple.quicktime.content.identifier",
    "content.identifier",
    "live-photo-info",
];
