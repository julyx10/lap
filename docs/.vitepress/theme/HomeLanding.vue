<script setup>
import { computed, ref, onMounted, onBeforeUnmount } from 'vue'
import { useData, withBase } from 'vitepress'
import { getHomeCopy } from '../locales'

const { lang } = useData()
const copy = computed(() => getHomeCopy(lang.value))
const showcaseTabs = computed(() =>
  copy.value.tabs.map((tab) => ({
    ...tab,
    img: withBase(tab.imgPath)
  }))
)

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
          <span>{{ copy.badgeReleased }}</span>
          <span class="lap-badge-sep">·</span>
          <span>macOS · Windows · Linux</span>
          <span class="lap-badge-arrow">→</span>
        </a>

        <div class="lap-brand-row lap-hero-stagger" style="--stagger: 1">
          <img class="lap-hero-icon" :src="withBase('/icon.png')" alt="Lap logo" width="64" height="64" />
          <span class="lap-brand-name">Lap</span>
        </div>

        <h1 class="lap-hero-title lap-hero-stagger" style="--stagger: 2">
          {{ copy.heroTitleLine1 }}<br />
          <span class="lap-gradient-text">{{ copy.heroTitleLine2 }}</span>
        </h1>

        <p class="lap-hero-sub lap-hero-stagger" style="--stagger: 3">
          {{ copy.heroSub }}
        </p>

        <div class="lap-hero-actions lap-hero-stagger" style="--stagger: 4">
          <a class="lap-btn lap-btn-primary" href="https://github.com/julyx10/lap/releases/latest">
            {{ copy.downloadFree }}
          </a>
          <a class="lap-btn lap-btn-secondary" :href="withBase(copy.demoPath)" target="_self">
            {{ copy.tryDemo }}
          </a>
          <a class="lap-btn lap-btn-ghost" href="https://github.com/julyx10/lap" target="_blank" rel="noopener">
            {{ copy.viewGithub }}
          </a>
        </div>

        <div class="lap-brew-pill lap-hero-stagger" style="--stagger: 5">
          <code>brew install --cask lap</code>
          <button type="button" class="lap-copy-btn" @click="copyBrew">
            {{ copied ? copy.copied : copy.copy }}
          </button>
        </div>

        <div class="lap-hero-frame lap-hero-stagger" style="--stagger: 6" @click="openZoom(withBase('/screenshots/lap_library.png'), copy.heroShotAlt)">
          <img
            :src="withBase('/screenshots/lap_library.png')"
            :alt="copy.heroShotAlt"
            class="lap-hero-shot"
          />
        </div>
      </div>
    </section>

    <!-- 2. Interactive Product Showcase -->
    <section class="lap-section lap-reveal">
      <div class="lap-container">
        <div class="lap-section-head">
          <p class="lap-eyebrow">{{ copy.interfaceEyebrow }}</p>
          <h2 class="lap-section-title">{{ copy.interfaceTitle }}</h2>
          <p class="lap-section-desc">
            {{ copy.interfaceDesc }}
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
          <p class="lap-eyebrow">{{ copy.featuresEyebrow }}</p>
          <h2 class="lap-section-title">{{ copy.featuresTitle }}</h2>
          <p class="lap-section-desc">
            {{ copy.featuresDesc }}
          </p>
        </div>

        <div class="lap-bento">
          <article
            v-for="(card, idx) in copy.bento"
            :key="card.tag"
            :class="['lap-card', { 'lap-card-wide': card.wide, 'lap-card-accent': card.accent, 'lap-reveal': idx === 0 }]"
            :style="idx === 0 ? '--delay: 0ms' : undefined"
          >
            <div class="lap-card-tag">{{ card.tag }}</div>
            <h3>{{ card.title }}</h3>
            <p v-if="card.descHtml" v-html="card.descHtml"></p>
            <p v-else>{{ card.desc }}</p>
          </article>
        </div>
      </div>
    </section>

    <!-- 5. Download by Platform -->
    <section class="lap-section lap-reveal">
      <div class="lap-container">
        <div class="lap-section-head">
          <p class="lap-eyebrow">{{ copy.downloadEyebrow }}</p>
          <h2 class="lap-section-title">{{ copy.downloadTitle }}</h2>
          <p class="lap-section-desc">
            {{ copy.downloadDesc }}
          </p>
        </div>

        <div class="lap-download-grid">
          <div v-for="dl in copy.downloads" :key="dl.name" class="lap-dl-card">
            <h3>{{ dl.name }}</h3>
            <p class="lap-dl-meta">{{ dl.meta }}</p>
            <p class="lap-dl-desc" v-html="dl.descHtml"></p>
            <a class="lap-dl-link" href="https://github.com/julyx10/lap/releases/latest">{{ dl.linkText }}</a>
          </div>
        </div>
      </div>
    </section>

    <!-- 6. Bottom CTA -->
    <section class="lap-section lap-cta-section lap-reveal">
      <div class="lap-container">
        <div class="lap-cta-box">
          <h2>{{ copy.ctaTitle }}</h2>
          <p>{{ copy.ctaDesc }}</p>
          <div class="lap-hero-actions">
            <a class="lap-btn lap-btn-primary" :href="withBase(copy.demoPath)" target="_self">
              {{ copy.ctaDemo }}
            </a>
            <a class="lap-btn lap-btn-secondary" :href="withBase(copy.gettingStartedPath)">
              {{ copy.ctaGuide }}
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
