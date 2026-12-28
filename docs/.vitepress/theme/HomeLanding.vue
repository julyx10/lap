<script setup>
import { ref, onMounted, onBeforeUnmount } from 'vue'
import { withBase } from 'vitepress'

const activeTab = ref(0)
const copied = ref(false)
const isZoomed = ref(false)
const zoomSrc = ref('')
const zoomAlt = ref('')

let revealObserver
let keyHandler

onMounted(() => {
  keyHandler = (e) => {
    if (e.key === 'Escape' && isZoomed.value) {
      isZoomed.value = false
    }
  }
  window.addEventListener('keydown', keyHandler)

  if (typeof IntersectionObserver !== 'undefined') {
    revealObserver = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) {
            entry.target.classList.add('is-visible')
            revealObserver.unobserve(entry.target)
          }
        }
      },
      { threshold: 0.12, rootMargin: '0px 0px -40px 0px' }
    )
    document.querySelectorAll('.lap-reveal').forEach((el) => revealObserver.observe(el))
  } else {
    document.querySelectorAll('.lap-reveal').forEach((el) => el.classList.add('is-visible'))
  }
})

onBeforeUnmount(() => {
  revealObserver?.disconnect()
  if (keyHandler) window.removeEventListener('keydown', keyHandler)
})

const showcaseTabs = [
  {
    id: 'library',
    label: 'Library & AI Search',
    title: 'Fast browsing across 100,000+ local photos',
    desc: 'Browse by folder, date, camera, lens, tags, ratings, or faces. Search naturally with on-device AI in 50+ languages.',
    img: withBase('/screenshots/lap_library.png'),
    alt: 'Lap photo library and AI search interface'
  },
  {
    id: 'map',
    label: 'Map View',
    title: 'Explore your memories on an interactive map',
    desc: 'Cluster geotagged photos and videos on the map while keeping your active search and library filters in sync.',
    img: withBase('/screenshots/lap_map_view.png'),
    alt: 'Lap interactive map view with photo clusters'
  },
  {
    id: 'compare',
    label: '4-Pane Compare',
    title: 'Side-by-side culling with live histograms',
    desc: 'Compare up to four shots simultaneously with synchronized zoom, RGB histograms, and instant rating or pick/reject flags.',
    img: withBase('/screenshots/lap_compare.png'),
    alt: 'Lap four-pane photo comparison with histograms'
  },
  {
    id: 'preview',
    label: 'Instant Preview',
    title: 'Space-bar preview with autofocus area overlay',
    desc: 'Inspect sharpness, Camera Settings MakerNotes, EXIF/IPTC/XMP metadata, and autofocus points without leaving your keyboard.',
    img: withBase('/screenshots/lap_preview.png'),
    alt: 'Lap instant photo preview and metadata inspector'
  },
  {
    id: 'collage',
    label: 'Photo Collage',
    title: 'Compose layouts ready to share or print',
    desc: 'Arrange selected photos into clean grid, justified-mosaic, or picture-pile collages directly from your library.',
    img: withBase('/screenshots/lap_montage.png'),
    alt: 'Lap photo collage maker'
  },
  {
    id: 'people',
    label: 'People',
    title: 'On-device face recognition, groups, and age tracking',
    desc: 'Detect and cluster faces locally, organize people into custom groups, filter out unnamed passersby, and set birthdays to automatically display each person\'s age based on the photo\'s capture date.',
    img: withBase('/screenshots/lap_people.png'),
    alt: 'Lap on-device face recognition, people groups, and age display'
  }
]

function openZoom(src, alt) {
  zoomSrc.value = src
  zoomAlt.value = alt
  isZoomed.value = true
}

async function copyBrew() {
  try {
    await navigator.clipboard.writeText('brew install --cask lap')
    copied.value = true
    setTimeout(() => { copied.value = false }, 1800)
  } catch {
    copied.value = false
  }
}
</script>

<template>
  <div class="lap-landing">
    <!-- 1. Centered Hero -->
    <section class="lap-hero">
      <div class="lap-hero-glow" aria-hidden="true"></div>
      <div class="lap-container lap-hero-inner">
        <a class="lap-badge lap-hero-stagger" style="--stagger: 0" :href="withBase('/guide/release-notes/v0.4.2')">
          <span class="lap-badge-dot"></span>
          <span>v0.4.2 Released</span>
          <span class="lap-badge-sep">·</span>
          <span>macOS · Windows · Linux</span>
          <span class="lap-badge-arrow">→</span>
        </a>

        <div class="lap-brand-row lap-hero-stagger" style="--stagger: 1">
          <img class="lap-hero-icon" :src="withBase('/icon.png')" alt="Lap logo" width="64" height="64" />
          <span class="lap-brand-name">Lap</span>
        </div>

        <h1 class="lap-hero-title lap-hero-stagger" style="--stagger: 2">
          Private, local-first photo manager<br />
          <span class="lap-gradient-text">powered by on-device AI.</span>
        </h1>

        <p class="lap-hero-sub lap-hero-stagger" style="--stagger: 3">
          Browse and organize your existing photo folders directly. Search by description, similarity, or face with zero cloud uploads, no account, and no subscription.
        </p>

        <div class="lap-hero-actions lap-hero-stagger" style="--stagger: 4">
          <a class="lap-btn lap-btn-primary" href="https://github.com/julyx10/lap/releases/latest">
            Download Free
          </a>
          <a class="lap-btn lap-btn-secondary" :href="withBase('/demos/lap/index.html')" target="_self">
            Try Live Demo
          </a>
          <a class="lap-btn lap-btn-ghost" href="https://github.com/julyx10/lap" target="_blank" rel="noopener">
            View on GitHub
          </a>
        </div>

        <div class="lap-brew-pill lap-hero-stagger" style="--stagger: 5">
          <code>brew install --cask lap</code>
          <button type="button" class="lap-copy-btn" @click="copyBrew">
            {{ copied ? 'Copied' : 'Copy' }}
          </button>
        </div>

        <div class="lap-hero-frame lap-hero-stagger" style="--stagger: 6" @click="openZoom(withBase('/screenshots/lap_library.png'), 'Lap main library interface')">
          <img
            :src="withBase('/screenshots/lap_library.png')"
            alt="Lap local photo library manager"
            class="lap-hero-shot"
          />
        </div>
      </div>
    </section>

    <!-- 2. Interactive Product Showcase -->
    <section class="lap-section lap-reveal">
      <div class="lap-container">
        <div class="lap-section-head">
          <p class="lap-eyebrow">INTERFACE</p>
          <h2 class="lap-section-title">Designed for speed, clarity, and focus</h2>
          <p class="lap-section-desc">
            Switch views to see how Lap handles everyday browsing, culling, mapping, and collage creation.
          </p>
        </div>

        <div class="lap-tabs" role="tablist">
          <button
            v-for="(tab, idx) in showcaseTabs"
            :key="tab.id"
            type="button"
            role="tab"
            :aria-selected="activeTab === idx"
            :class="['lap-tab', { active: activeTab === idx }]"
            @click="activeTab = idx"
          >
            {{ tab.label }}
          </button>
        </div>

        <div class="lap-showcase-card">
          <Transition name="lap-tab-fade" mode="out-in">
            <div :key="showcaseTabs[activeTab].id">
              <div class="lap-showcase-meta">
                <h3>{{ showcaseTabs[activeTab].title }}</h3>
                <p>{{ showcaseTabs[activeTab].desc }}</p>
              </div>
              <div
                class="lap-showcase-img-wrap"
                @click="openZoom(showcaseTabs[activeTab].img, showcaseTabs[activeTab].alt)"
              >
                <img
                  :src="showcaseTabs[activeTab].img"
                  :alt="showcaseTabs[activeTab].alt"
                  class="lap-showcase-img"
                />
              </div>
            </div>
          </Transition>
        </div>
      </div>
    </section>

    <!-- 4. Bento Feature Grid -->
    <section class="lap-section lap-reveal">
      <div class="lap-container">
        <div class="lap-section-head">
          <p class="lap-eyebrow">FEATURES</p>
          <h2 class="lap-section-title">Everything you need for a serious local library</h2>
          <p class="lap-section-desc">
            Built around standard files and XMP metadata so your organization always belongs to you.
          </p>
        </div>

        <div class="lap-bento">
          <article class="lap-card lap-card-wide lap-card-accent lap-reveal" style="--delay: 0ms">
            <div class="lap-card-tag">On-Device AI</div>
            <h3>Private semantic search &amp; face clustering</h3>
            <p>
              Find photos by natural-language description (50+ languages), visual similarity, or people &amp; groups. Runs locally with hardware acceleration (macOS CoreML &amp; Windows DirectML)—never sends your photos to the cloud.
            </p>
          </article>

          <article class="lap-card lap-card-wide">
            <div class="lap-card-tag">Zero Lock-in</div>
            <h3>Folder-first workflow, offline &amp; cloud-safe</h3>
            <p>
              Open existing folders directly without importing or duplicating originals. Supports multiple libraries, album relinking, cached offline browsing for external drives, and cloud-only placeholders (OneDrive / macOS) without auto-downloading.
            </p>
          </article>

          <article class="lap-card">
            <div class="lap-card-tag">Interoperable</div>
            <h3>Cross-app XMP metadata sync</h3>
            <p>
              Read embedded EXIF/IPTC/XMP and sidecars, edit dates, GPS, locations, and text, and write back to standard XMP sidecars (<code>photo.ext.xmp</code> or <code>photo.xmp</code>) for Lightroom, Capture One, darktable, and digiKam.
            </p>
          </article>

          <article class="lap-card">
            <div class="lap-card-tag">Photographers</div>
            <h3>Fast culling, RAW pairs &amp; AF overlay</h3>
            <p>
              Instant Space-bar preview, auto-advance after rating, autofocus area overlay, Camera Settings MakerNotes, four-pane comparison with histograms, RAW+JPEG pairing, and Apple Live / Google Motion Photos.
            </p>
          </article>

          <article class="lap-card">
            <div class="lap-card-tag">Organization</div>
            <h3>Smart Albums, tags &amp; dedup cleanup</h3>
            <p>
              Build rule-based Smart Albums, drag-to-reorder hierarchical tag trees, organize imports by date, and reclaim disk space with configurable duplicate keep rules.
            </p>
          </article>

          <article class="lap-card">
            <div class="lap-card-tag">Create</div>
            <h3>Built-in editing &amp; photo collage</h3>
            <p>
              Crop, straighten at any angle, rotate, flip, resize, apply quick adjustments, and compose grid, justified-mosaic, or picture-pile collages right inside Lap.
            </p>
          </article>
        </div>
      </div>
    </section>

    <!-- 5. Download by Platform -->
    <section class="lap-section lap-reveal">
      <div class="lap-container">
        <div class="lap-section-head">
          <p class="lap-eyebrow">DOWNLOAD</p>
          <h2 class="lap-section-title">Available for macOS, Windows, and Linux</h2>
          <p class="lap-section-desc">
            Free and open source. Download official packages directly from GitHub Releases.
          </p>
        </div>

        <div class="lap-download-grid">
          <div class="lap-dl-card">
            <h3>macOS</h3>
            <p class="lap-dl-meta">Apple Silicon &amp; Intel · Notarized</p>
            <p class="lap-dl-desc">Install via <code>_aarch64.dmg</code> / <code>_x64.dmg</code> or Homebrew cask.</p>
            <a class="lap-dl-link" href="https://github.com/julyx10/lap/releases/latest">Download for macOS →</a>
          </div>

          <div class="lap-dl-card">
            <h3>Windows</h3>
            <p class="lap-dl-meta">Windows 10/11 · x64 &amp; ARM64</p>
            <p class="lap-dl-desc">Install via <code>_x64_en-US.msi</code> or <code>_arm64_en-US.msi</code> installer.</p>
            <a class="lap-dl-link" href="https://github.com/julyx10/lap/releases/latest">Download for Windows →</a>
          </div>

          <div class="lap-dl-card">
            <h3>Linux</h3>
            <p class="lap-dl-meta">x64 &amp; ARM64 · DEB &amp; AppImage</p>
            <p class="lap-dl-desc">Available as <code>.deb</code> for Debian/Ubuntu distros and portable <code>.AppImage</code>.</p>
            <a class="lap-dl-link" href="https://github.com/julyx10/lap/releases/latest">Download for Linux →</a>
          </div>
        </div>
      </div>
    </section>

    <!-- 6. Bottom CTA -->
    <section class="lap-section lap-cta-section lap-reveal">
      <div class="lap-container">
        <div class="lap-cta-box">
          <h2>Try Lap in your browser right now</h2>
          <p>Explore the real interface with sample photos, map view, smart albums, and metadata editing—no install required.</p>
          <div class="lap-hero-actions">
            <a class="lap-btn lap-btn-primary" :href="withBase('/demos/lap/index.html')" target="_self">
              Launch Interactive Demo
            </a>
            <a class="lap-btn lap-btn-secondary" :href="withBase('/guide/getting-started')">
              Read Getting Started
            </a>
          </div>
        </div>
      </div>
    </section>
  </div>

  <!-- Lightbox -->
  <Transition name="lap-lightbox-fade">
    <div v-if="isZoomed" class="lap-lightbox" @click="isZoomed = false">
      <img :src="zoomSrc" :alt="zoomAlt" class="lap-lightbox-img" />
    </div>
  </Transition>
</template>
