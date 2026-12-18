<template>
  <div
    class="file-info-map-view group/map relative w-full h-full border border-base-content/30 rounded-box overflow-hidden"
    @mouseenter="uiStore.setMapActive(true)"
    @mouseleave="uiStore.setMapActive(false)"
  >
    <div ref="mapEl" :class="editable ? 'map-pin-cursor' : ''" style="width:100%; height:100%;"></div>
    <div class="absolute top-2 left-2 flex bg-base-100/30 hover:bg-base-100/70 rounded-box z-500 cursor-pointer opacity-0 pointer-events-none transition-opacity duration-150 group-hover/map:opacity-100 group-hover/map:pointer-events-auto">
      <TButton
        :icon="IconZoomOut"
        :tooltip="t('map.zoom_out')"
        :disabled="zoom <= 0"
        @click="zoomOut"
      />
      <TButton
        :icon="IconZoomIn"
        :tooltip="t('map.zoom_in')"
        :disabled="zoom >= activeMaxZoom"
        @click="zoomIn"
      />
      <TButton
        :icon="IconMapCenter"
        :tooltip="t('map.zoom_center')"
        @click="zoomCenter"
      />
      <TButton
        :icon="config.infoPanel.mapTheme === 0 ? IconMapDefault : IconMapSatellite"
        :tooltip="t(config.infoPanel.mapTheme === 0 ? 'map.standard' : 'map.satellite')"
        @click="toggleMap"
      />
      <TButton
        v-if="showAppleMapsButton"
        :icon="IconExternal"
        :tooltip="t('file_info.open_apple_maps')"
        @click="openAppleMaps"
      />
    </div>
  </div>
</template>

<script setup>
import { computed, onMounted, onBeforeUnmount, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { config } from '@/common/config'
import { openExternalUrl } from '@/common/api'
import { createTileLayerGroup, getGlobalMapTheme, getMapTheme } from '@/common/mapProviders'
import { isMac } from '@/common/utils'
import { useUIStore } from '@/stores/uiStore'

import { IconZoomIn, IconZoomOut, IconMapCenter, IconMapDefault, IconMapSatellite, IconExternal } from '@/common/icons'
import TButton from '@/components/TButton.vue'

import L from 'leaflet'
import 'leaflet/dist/leaflet.css'

// default marker icon
import markerIcon2x from 'leaflet/dist/images/marker-icon-2x.png'
import markerIcon from 'leaflet/dist/images/marker-icon.png'
import markerShadow from 'leaflet/dist/images/marker-shadow.png'

// Props: lat/lon from parent; no geolocation fallback
const props = defineProps({
  lat: {
    type: Number,
    required: false,
    default: null,
  },
  lon: {
    type: Number,
    required: false,
    default: null,
  },
  zoom: {
    type: Number,
    default: 13,
  },
  label: {
    type: String,
    default: 'Lap',
  },
  editable: {
    type: Boolean,
    default: false,
  },
  initialLat: {
    type: Number,
    default: null,
  },
  initialLon: {
    type: Number,
    default: null,
  },
  initialZoom: {
    type: Number,
    default: 10,
  },
})

const emit = defineEmits(['pick', 'zoom'])

const { t } = useI18n()
const uiStore = useUIStore()

const mapEl = ref(null)
let marker = null
let map = null
let layer = null
let tileErrorFallbackTriggered = false
let zoom = ref(props.zoom)
let activeMaxZoom = ref(19)
let resizeObserver = null
let isDraggingMarker = false
let skipNextView = false
const showAppleMapsButton = computed(() => isMac && validLatLon(props.lat, props.lon))

onMounted(() => {
  map = L.map(mapEl.value, {
    center: [0, 0],
    zoom: 2,
    // attributionControl: false,
    keyboard: false,
    zoomControl: false,
    // Allow wheel zoom inside the editable modal picker; disable in scrollable info sidebar.
    scrollWheelZoom: props.editable,
    maxZoom: 19,
  })
  map.attributionControl.setPrefix('')

  map.on('zoomend', () => {
    zoom.value = map.getZoom()
    emit('zoom', zoom.value)
  })

  map.on('click', (event) => {
    if (!props.editable) return
    skipNextView = true
    emit('pick', normalizeLatLng(event.latlng))
  })

  // delete default marker icon
  delete L.Icon.Default.prototype._getIconUrl
  // set default marker icon
  L.Icon.Default.mergeOptions({
    iconRetinaUrl: markerIcon2x,
    iconUrl: markerIcon,
    shadowUrl: markerShadow
  })

  resizeObserver = new ResizeObserver(() => {
    if (map) {
      map.invalidateSize()
    }
  })
  resizeObserver.observe(mapEl.value.parentElement)

  updateTheme()
  updateFromProps()
  window.addEventListener('keydown', handleMapKeyDown, true)
})

onBeforeUnmount(() => {
  uiStore.setMapActive(false)
  window.removeEventListener('keydown', handleMapKeyDown, true)
  if (map) map.remove()
  if (resizeObserver) resizeObserver.disconnect()
})

watch(() => [props.lat, props.lon, props.zoom], () => {
  updateFromProps()
})
watch(() => props.editable, (editable) => {
  if (map) {
    if (editable) map.scrollWheelZoom.enable()
    else map.scrollWheelZoom.disable()
  }
  if (!marker?.dragging) return
  if (editable) marker.dragging.enable()
  else marker.dragging.disable()
})
watch(() => [config.infoPanel.mapTheme, config.settings.mapProvider, config.settings.tiandituToken], updateTheme)

function normalizeLatLng(latlng) {
  const wrapped = latlng.wrap()
  const lat = Math.min(90, Math.max(-90, wrapped.lat))
  return { lat: Number(lat.toFixed(6)), lon: Number(wrapped.lng.toFixed(6)) }
}

function emitMarkerPosition() {
  if (!props.editable || !marker) return
  emit('pick', normalizeLatLng(marker.getLatLng()))
}

function initialFallbackView() {
  if (validLatLon(props.initialLat, props.initialLon)) {
    const fallbackZoom = Math.min(Math.max(Number(props.initialZoom) || 10, 2), activeMaxZoom.value)
    return { center: [props.initialLat, props.initialLon], zoom: fallbackZoom }
  }
  return { center: [0, 0], zoom: 2 }
}

function updateFromProps() {
  if (!map || isDraggingMarker) return
  const preserveView = skipNextView
  skipNextView = false
  if (validLatLon(props.lat, props.lon)) {
    const pos = [props.lat, props.lon]
    if (marker) {
      marker.setLatLng(pos)
    } else {
      marker = L.marker(pos, { draggable: props.editable }).addTo(map)
      marker.on('dragstart', () => {
        isDraggingMarker = true
      })
      marker.on('drag', emitMarkerPosition)
      marker.on('dragend', () => {
        isDraggingMarker = false
        skipNextView = true
        emitMarkerPosition()
      })
    }
    if (marker.dragging) {
      if (props.editable) marker.dragging.enable()
      else marker.dragging.disable()
    }
    if (!preserveView) {
      map.setView(pos, props.zoom)
    }
  } else {
    // remove marker if any and show fallback view
    if (marker) {
      map.removeLayer(marker)
      marker = null
    }
    if (!preserveView) {
      const fallback = initialFallbackView()
      map.setView(fallback.center, fallback.zoom)
    }
  }
}

// validate latitude and longitude
function validLatLon(lat, lon) {
  return lat !== null && lon !== null && Number.isFinite(Number(lat)) && Number.isFinite(Number(lon))
    && Number(lat) >= -90 && Number(lat) <= 90 && Number(lon) >= -180 && Number(lon) <= 180
}

function zoomIn() {
  if (map) { 
    if (zoom.value < activeMaxZoom.value) {
      map.setZoom(zoom.value + 1)
    }
  }
}

function zoomOut() {
  if (map) {
    if (zoom.value > 0) {
      map.setZoom(zoom.value - 1)
    }
  }
}

function zoomCenter() {
  if (!map) return
  if (validLatLon(props.lat, props.lon)) {
    map.setView([props.lat, props.lon], Math.max(map.getZoom(), props.zoom))
    return
  }
  const fallback = initialFallbackView()
  map.setView(fallback.center, fallback.zoom)
}

function toggleMap() {
  config.infoPanel.mapTheme = config.infoPanel.mapTheme === 0 ? 1 : 0;
  updateTheme();
}

function updateTheme() {
  const theme = getMapTheme(config.settings.mapProvider, config.settings.tiandituToken, config.infoPanel.mapTheme)
  applyTheme(theme, false)
}

function applyTheme(theme, isFallback) {
  if (!map) return
  if (layer) map.removeLayer(layer)

  activeMaxZoom.value = theme.maxZoom
  map.setMaxZoom(theme.maxZoom)
  if (map.getZoom() > theme.maxZoom) map.setZoom(theme.maxZoom)
  if (!isFallback) tileErrorFallbackTriggered = false

  const created = createTileLayerGroup(L, theme)
  const activeLayer = created.layer
  layer = activeLayer.addTo(map)
  created.tileLayers.forEach(tileLayer => {
    tileLayer.on('tileerror', () => {
      // Requests from a removed layer can still fail after a provider switch.
      // Ignore them so an old OSM request cannot replace the new provider.
      if (layer !== activeLayer || tileErrorFallbackTriggered || isFallback) return
      tileErrorFallbackTriggered = true
      applyTheme(getGlobalMapTheme(config.infoPanel.mapTheme), true)
    })
  })
}

async function openAppleMaps() {
  if (!showAppleMapsButton.value) return
  const label = props.label?.trim() || 'Lap'
  const url = `maps://?ll=${props.lat},${props.lon}&q=${encodeURIComponent(label)}`
  await openExternalUrl(url)
}

function handleMapKeyDown(event) {
  const target = event.target
  if (target?.tagName === 'INPUT' || target?.tagName === 'TEXTAREA' || target?.isContentEditable) {
    return
  }

  if (!uiStore.mapActive || event.metaKey || event.ctrlKey || event.altKey) {
    return
  }

  if (event.key === '=') {
    event.preventDefault()
    event.stopPropagation()
    zoomIn()
  } else if (event.key === '-') {
    event.preventDefault()
    event.stopPropagation()
    zoomOut()
  }
}

</script>
