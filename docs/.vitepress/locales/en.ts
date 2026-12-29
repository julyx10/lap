export interface ShowcaseTab {
  id: string
  label: string
  title: string
  desc: string
  imgPath: string
  alt: string
}

export interface BentoCard {
  wide: boolean
  accent: boolean
  tag: string
  title: string
  desc?: string
  descHtml?: string
}

export interface DownloadCard {
  name: string
  meta: string
  descHtml: string
  linkText: string
}

export interface HomeCopy {
  badgeReleased: string
  heroTitleLine1: string
  heroTitleLine2: string
  heroSub: string
  downloadFree: string
  tryDemo: string
  viewGithub: string
  demoPath: string
  gettingStartedPath: string
  copy: string
  copied: string
  heroShotAlt: string
  interfaceEyebrow: string
  interfaceTitle: string
  interfaceDesc: string
  featuresEyebrow: string
  featuresTitle: string
  featuresDesc: string
  bento: BentoCard[]
  downloadEyebrow: string
  downloadTitle: string
  downloadDesc: string
  downloads: DownloadCard[]
  ctaTitle: string
  ctaDesc: string
  ctaDemo: string
  ctaGuide: string
  tabs: ShowcaseTab[]
}

export const enHomeCopy: HomeCopy = {
  badgeReleased: 'v0.4.2 Released',
  heroTitleLine1: 'Private, local-first photo manager',
  heroTitleLine2: 'powered by on-device AI.',
  heroSub: 'Browse and organize your existing photo folders directly. Search by description, similarity, or face with zero cloud uploads, no account, and no subscription.',
  downloadFree: 'Download Free',
  tryDemo: 'Try Live Demo',
  viewGithub: 'View on GitHub',
  demoPath: '/demos/lap/index.html',
  gettingStartedPath: '/guide/getting-started',
  copy: 'Copy',
  copied: 'Copied',
  heroShotAlt: 'Lap local photo library manager',
  interfaceEyebrow: 'INTERFACE',
  interfaceTitle: 'Designed for speed, clarity, and focus',
  interfaceDesc: 'Switch views to see how Lap handles everyday browsing, culling, mapping, and collage creation.',
  featuresEyebrow: 'FEATURES',
  featuresTitle: 'Everything you need for a serious local library',
  featuresDesc: 'Built around standard files and XMP metadata so your organization always belongs to you.',
  bento: [
    {
      wide: true,
      accent: true,
      tag: 'On-Device AI',
      title: 'Private semantic search & face clustering',
      desc: 'Find photos by natural-language description (50+ languages), visual similarity, or people & groups. Runs locally with hardware acceleration (macOS CoreML & Windows DirectML)—never sends your photos to the cloud.'
    },
    {
      wide: true,
      accent: false,
      tag: 'Zero Lock-in',
      title: 'Folder-first workflow, offline & cloud-safe',
      desc: 'Open existing folders directly without importing or duplicating originals. Supports multiple libraries, album relinking, cached offline browsing for external drives, and cloud-only placeholders (OneDrive / macOS) without auto-downloading.'
    },
    {
      wide: false,
      accent: false,
      tag: 'Interoperable',
      title: 'Cross-app XMP metadata sync',
      descHtml: 'Read embedded EXIF/IPTC/XMP and sidecars, edit dates, GPS, locations, and text, and write back to standard XMP sidecars (<code>photo.ext.xmp</code> or <code>photo.xmp</code>) for Lightroom, Capture One, darktable, and digiKam.'
    },
    {
      wide: false,
      accent: false,
      tag: 'Photographers',
      title: 'Fast culling, RAW pairs & AF overlay',
      desc: 'Instant Space-bar preview, auto-advance after rating, autofocus area overlay, Camera Settings MakerNotes, four-pane comparison with histograms, RAW+JPEG pairing, and Apple Live / Google Motion Photos.'
    },
    {
      wide: false,
      accent: false,
      tag: 'Organization',
      title: 'Smart Albums, tags & dedup cleanup',
      desc: 'Build rule-based Smart Albums, drag-to-reorder hierarchical tag trees, organize imports by date, and reclaim disk space with configurable duplicate keep rules.'
    },
    {
      wide: false,
      accent: false,
      tag: 'Create',
      title: 'Built-in editing & photo collage',
      desc: 'Crop, straighten at any angle, rotate, flip, resize, apply quick adjustments, and compose grid, justified-mosaic, or picture-pile collages right inside Lap.'
    }
  ],
  downloadEyebrow: 'DOWNLOAD',
  downloadTitle: 'Available for macOS, Windows, and Linux',
  downloadDesc: 'Free and open source. Download official packages directly from GitHub Releases.',
  downloads: [
    {
      name: 'macOS',
      meta: 'Apple Silicon & Intel · Notarized',
      descHtml: 'Install via <code>_aarch64.dmg</code> / <code>_x64.dmg</code> or Homebrew cask.',
      linkText: 'Download for macOS →'
    },
    {
      name: 'Windows',
      meta: 'Windows 10/11 · x64 & ARM64',
      descHtml: 'Install via <code>_x64_en-US.msi</code> or <code>_arm64_en-US.msi</code> installer.',
      linkText: 'Download for Windows →'
    },
    {
      name: 'Linux',
      meta: 'x64 & ARM64 · DEB & AppImage',
      descHtml: 'Available as <code>.deb</code> for Debian/Ubuntu distros and portable <code>.AppImage</code>.',
      linkText: 'Download for Linux →'
    }
  ],
  ctaTitle: 'Try Lap in your browser right now',
  ctaDesc: 'Explore the real interface with sample photos, map view, smart albums, and metadata editing—no install required.',
  ctaDemo: 'Launch Interactive Demo',
  ctaGuide: 'Read Getting Started',
  tabs: [
    {
      id: 'library',
      label: 'Library & AI Search',
      title: 'Fast browsing across 100,000+ local photos',
      desc: 'Browse by folder, date, camera, lens, tags, ratings, or faces. Search naturally with on-device AI in 50+ languages.',
      imgPath: '/screenshots/lap_library.png',
      alt: 'Lap photo library and AI search interface'
    },
    {
      id: 'map',
      label: 'Map View',
      title: 'Explore your memories on an interactive map',
      desc: 'Cluster geotagged photos and videos on the map while keeping your active search and library filters in sync.',
      imgPath: '/screenshots/lap_map_view.png',
      alt: 'Lap interactive map view with photo clusters'
    },
    {
      id: 'compare',
      label: '4-Pane Compare',
      title: 'Side-by-side culling with live histograms',
      desc: 'Compare up to four shots simultaneously with synchronized zoom, RGB histograms, and instant rating or pick/reject flags.',
      imgPath: '/screenshots/lap_compare.png',
      alt: 'Lap four-pane photo comparison with histograms'
    },
    {
      id: 'preview',
      label: 'Instant Preview',
      title: 'Space-bar preview with autofocus area overlay',
      desc: 'Inspect sharpness, Camera Settings MakerNotes, EXIF/IPTC/XMP metadata, and autofocus points without leaving your keyboard.',
      imgPath: '/screenshots/lap_preview.png',
      alt: 'Lap instant photo preview and metadata inspector'
    },
    {
      id: 'collage',
      label: 'Photo Collage',
      title: 'Compose layouts ready to share or print',
      desc: 'Arrange selected photos into clean grid, justified-mosaic, or picture-pile collages directly from your library.',
      imgPath: '/screenshots/lap_montage.png',
      alt: 'Lap photo collage maker'
    },
    {
      id: 'people',
      label: 'People',
      title: 'On-device face recognition, groups, and age tracking',
      desc: 'Detect and cluster faces locally, organize people into custom groups, filter out unnamed passersby, and set birthdays to automatically display each person\'s age based on the photo\'s capture date.',
      imgPath: '/screenshots/lap_people.png',
      alt: 'Lap on-device face recognition, people groups, and age display'
    }
  ]
}

export const enSiteConfig = {
  label: 'English',
  lang: 'en-US',
  title: 'Lap',
  description: 'Local-first, AI-powered photo manager',
  nav: [
    { text: 'Home', link: '/' },
    { text: 'Guide', link: '/guide/introduction' },
    { text: 'Demo', link: '/demos/lap/index.html', target: '_self' },
    { text: 'Download', link: 'https://github.com/julyx10/lap/releases' }
  ],
  footer: {
    message: 'Released under the GPL-3.0 License.',
    copyright: 'Copyright © 2026 Lap Contributors'
  }
}
