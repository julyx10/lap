/**
 * Config Store - Global application configuration
*/
import { defineStore } from 'pinia';
import { i18n, loadLanguage } from '@/common/i18n';
let languageRequest = 0;
let pendingUserLanguageRequest = 0;
import { SIDEBAR, MAP_MARKER_SIZES } from '@/common/constants';
import { defaultFileInfoFields } from '@/common/fileInfoFields';

export const useConfigStore = defineStore('configStore', {
  state: () => ({
    main: {
      sidebarIndex: SIDEBAR.ALBUM, // toolbar index
      maxLibraryCount: 20,        // max library count
      maxCollectionCount: 100,    // max collection count
      selectionChunkSize: 200,    // virtual list fetch chunk size
    },

    content: {
      filmStripPaneHeight: 160,   // film strip pane height (px)
    },

    leftPanel: {
      show: false,                // left content panel expanded
      width: 320,                 // left pane width
    },

    libraryPanel: {
      today: true,
      recent: true,
      favorites: true,
      ratings: true,
      culling: true,
      subjects: true,
      collections: true,
    },

    collectionTray: {
      expanded: false,            // show collection tray in left pane
      height: 220,                // expanded tray height (px)
    },

    rightPanel: {
      show: false,                // show right panel
      width: 360,                 // panel width in px
      mode: 'info',               // right panel mode ('info' | 'dedup')
    },

    dedup: {
      keepRules: { preferFormat: 'raw', preferredDate: 'modifiedEarliest', preferredSize: 'largestDimensions' },
      ignoreJpegMetadata: false,
      activeTab: 'duplicates',   // active dedup tab ('duplicates' | 'similar')
      duplicateSetsHeight: 50,   // duplicate sets section height as a percentage
    },

    infoPanel: {
      fields: [...defaultFileInfoFields],
      hideEmptyFields: false,
      showPreview: true,         // show preview thumbnail
      showHistogram: false,      // show histogram below the preview thumbnail
      previewScale: 1,           // preview thumbnail scale (1, 0.5, 0.25)
      histogramChannels: 15,     // histogram channel mask (L=1, R=2, G=4, B=8; 0=none, 15=all)
      showOrganization: true,   // show catalog organization
      showSourceMetadata: false, // show original file metadata
      showBasicInfo: true,       // show basic info
      showMetadata: true,        // show metadata
      showCameraSettings: false, // show camera MakerNotes settings
      showMap: true,             // show map
      mapTheme: 0,               // 0: standard, 2: satellite
    },

    search: {
      maxSearchHistory: 20,     // max search history
      favoritesOnly: false,    // limit the current view to favorite files
      fileType: 0,              // filter file type bitmask (0: all, 1: image, 2: video, 4: raw)
      sortType: 0,              // sort type (default to time)
      sortOrder: 0,             // sort order(0: ascending, 1: descending)
      groupBy: 0,               // result grouping: 0=none, 1=folder, 2=day, 3=month, 4=rating, 5=location, 6=camera, 7=lens, 8=year, 9=file type, 10=culling
    },

    calendar: {
      view: 'years',      // years | months | days
    },

    camera: {
      isCamera: true,    // show cameras or lens
    },

    mediaViewer: {
      showAfAreas: false,   // remember AF overlay visibility across viewer sessions
      showFaces: false,     // remember People face-box overlay visibility
      isFullScreen: false,  // remember preview fullscreen independently of ImageViewer
      isZoomFit: true,      // true: zoom to fit container; false: original size(scale = 1)
      isPinned: true,       // pinned mode
      pinnedPosition: 'top', // 'top' | 'bottom'
    },

    video: {
      seekStepSeconds: 5,     // Video.js supports skip steps of 5, 10, or 30 seconds.
      muted: false,           // video muted
      volume: 1.0,            // video volume (0.0-1.0)
    },

    imageEditor: {
      tab: 'edit',               // image editor active tab ('edit' | 'adjust')
      custom: {
        brightness: 0,
        contrast: 0,
        saturation: 100,
        hue: 0,
        blur: 0,
        filter: '',
      },
      cropShape: 0,             // image editor crop shape (0: Custom, 1: 1:1, 2: 1:2, 3: 2:3, 4: 3:4, 5: 9:16) 
      saveAs: 0,                // image editor save as (0: Save edit version, 1: Save as new file)
      format: 0,                // image editor format (0: JPEG, 1: PNG, 2: WEBP)
      quality: 0,               // jpeg quality (0: High, 1: Medium, 2: Low), [90, 80, 60]
    },

    montage: {
      mode: 'grid',             // card | grid | mosaic | masonry | pile; default: grid
      pageKey: 'a4',            // preset or custom; default: a4
      customWidth: 3508,
      customHeight: 2480,
      landscape: true,          // true: landscape, false: portrait (preset sizes only)
      margin: 0,               // page margin in millimeters
      background: '#ffffff',   // background color in #RRGGBB; default: #ffffff (white)
      lastCustomBackground: '#7c2d12', // last custom swatch in #RRGGBB; default: #7c2d12
      spacing: 1,              // non-pile spacing: 0–5% of page width, step: 0.25%; default: 1%
      borderOn: true,          // border enabled: true | false; default: true
      borderColor: '#ffffff',
      lastCustomBorderColor: '#7c2d12',
      border: 1.5,             // border width: 0–4% of page width, step: 0.25%; default: 1.5%
      scaling: 1,              // card/grid: 0: Fit, 1: Crop to fill, 2: Stretch; default: 1
      captionField: 1,         // card caption: 0: None, 1: Name, 2: Size, 3: Dimension, 4: Time,
                              // 5: Location, 6: Camera, 7: Lens, 8: Capture settings, 9: Tags, 10: People; default: 1
      maxRotation: 12,         // pile random rotation: ±0–30 degrees, step: 1; default: ±12 degrees
      shadow: true,            // shadow enabled: true | false; default: true
      format: 0,               // export format: 0: JPEG, 1: PNG, 2: WEBP; default: 0
      quality: 0,              // JPEG quality: 0: High (90), 1: Medium (80), 2: Low (60); default: 0
    },

    imageViewer: {
      isSyncViewport: false,    // sync viewport
      showHistograms: false,    // show histograms in Compare
      isFullScreen: false,      // native fullscreen in image viewer window
    },

    libraryChangedVersion: 0,

    // Regional locale (BCP-47, e.g. "en-GB"), fetched once at startup.
    // Used when dateTimeFormat follows the system region.
    systemLocale: '',

    settings: {
      tabIndex: 0,               // settings tab index (0: general, 2: grid, 3: viewer, 4: RAW, 5: search, 6: advanced, 7: shortcuts, 8: about, 9: metadata; 1 reserved)

      // general settings
      language: 'en',             // default language
      languageInitialized: false, // match system language once, then preserve the saved choice
      dateTimeFormat: 0,          // date/time locale source (0: follow system region, 1: follow app language)
      appearance: 1,              // appearance (0: light; 1: dark; 2: follow system)
      lightThemeId: 'light',      // stable light theme id
      darkThemeId: 'dark',        // stable dark theme id
      customThemes: {},           // per-theme color overrides keyed by built-in theme id
      scale: 1,                   // root font-size scale
      showToolTip: true,          // show button tooltip
      statusBarFields: null,
      showStatusBar: true,        // show status bar
      autoCheckUpdates: true,      // automatically check for updates
      fileDeleteBehavior: 'trash',
      debugMode: false,           // debug mode

      // navigation settings
      folderSort: 0,              // folder_sort_options: 0=name asc, 1=name desc, 2=date asc(oldest first), 3=date desc(newest first)
      calendarSort: 0,            // 0=taken asc, 1=taken desc, 2=created asc, 3=created desc, 4=modified asc, 5=modified desc
      // Per-view category sort (category_sort_options: 0=name asc, 1=name desc, 2=count asc, 3=count desc).
      // Lens shares cameraSort (the lens list is a tab of the Camera view).
      tagSort: 0,
      locationSort: 0,
      personSort: 0,
      personMinFaces: 3,
      cameraSort: 0,
      showSubfolderFiles: false,  // show subfolder files (in album folder view)

      // RAW display settings
      groupRawJpegPairs: false,   // group matching RAW and JPEG/HEIC files
      rawPairDisplaySource: 'jpeg', // jpeg | raw (used when pairs are grouped)
      rawPreviewSource: 'embedded', // embedded | rendered | brightened
      
      // grid view settings
      thumbnailSize: 512,         // gallery thumbnail quality: 256, 512, or 1024
      mapProvider: 'global',      // global | tianditu
      tiandituToken: '',
      mapMarkerSize: 64,          // map photo marker size in px
      mapTheme: 0,                // full Map view theme (0: standard, 1: satellite); independent of infoPanel.mapTheme
      showGpxTracks: true,        // overlay GPX tracks found in the current folder/subfolders
      groupSequences: false,      // collapse burst, bracket, and timelapse sequences into one card in grid view
      grid: {
        sizePosition: 0,         // grid size slider position (0-1)
        style: 0,                // 0: card view, 1: tile view, 2: justified view, 3: masonry view
        cardLayout: 'grid',      // card view layout: 'grid' (uniform rectangular cells) | 'flow' (uncropped justified card rows)
        viewMode: 'grid',        // grid | filmstrip | map
        scaling: 1,              // 0: Fit Entire Image, 1: Crop to Fill, 2: Stretch to Fill
        thumbnailCorners: 0,     // 0: Follow theme, 1: Square
        spacing: 1,              // 0: Compact (existing spacing), 1: Comfortable, 2: Spacious
        labelPrimary: 1,         // card view: primary label (1: Name)
        labelSecondary: 3,       // card view: secondary label (3: Dimension)
        thumbnailBadge: 0,       // thumbnail badge (0: empty, 1: file format, 2: ISO, 3: shutter, 4: aperture, 5: focal length, 6: exposure)
        hoverInfoTooltip: false, // basic file info tooltip when the pointer rests on a thumbnail (toggle with H)
        previewPosition: 1,      // filmstrip view: preview position (0: top, 1: bottom, 2: left, 3: right)
      },
      
      // image view settings
      imageFitMode: 'fit',
      mouseWheelMode: 1,         // 0: previous/next, 1: zoom in/out (default)
      slideShowInterval: 1,      // slide show interval in seconds [1, 3, 5, 10, 30, 60]
      slideShowTransition: 0,    // 0: Slide, 1: Fade, 2: None, 3: Zoom, 4: Ken Burns
      slideShowTransitionSpeed: 1, // 0: Fast, 1: Normal, 2: Slow
      navigatorViewMode: 0,      // 0: Auto, 1: Always show, 2: Always hide
      navigatorViewSize: 240,    // navigator view size (160, 240, 320, 400)
      navigatorSharpnessGrid: false,
      viewBackground: 0,         // 0: default, 1: black, 2: dark gray, 3: medium gray, 4: light gray, 5: white
      autoPlayVideo: true,       // auto play video
      loopVideo: false,          // loop video (only effective when autoPlayVideo is off)
      // showComment: false,        // show comment
      externalApps: {
        image: { defaultId: null, apps: [] },
        video: { defaultId: null, apps: [] },
      },

      // image search settings
      imageSearch: {
        model: 0,                  // 0: default English-only model, 1: multilingual model
        thresholdIndex: 2,         // image search threshold index (default is Standard)
      },

      // similar photos settings
      similarPhotos: {
        groupingThresholdIndex: 1, // default: Strict
      },
      
      // face recognition settings
      face: {
        // Cluster threshold index: 0=Very High, 1=High, 2=Medium, 3=Low
        clusterThresholdIndex: 2, // Default: Medium
      },
      importXmpSidecars: true,
      defaultCreator: '',
      defaultCopyright: '',
    },
  }),

  getters: {
    externalAppsFor: (state) => (kind) => state.settings.externalApps?.[kind]?.apps || [],
    defaultExternalApp: (state) => (kind) => {
      const group = state.settings.externalApps?.[kind];
      return group?.apps?.find((app) => app.id === group.defaultId) || group?.apps?.[0] || null;
    },
    // Image search threshold values: [Strict, Focused, Standard, Broad]
    imageSearchThresholds: () => [0.32, 0.29, 0.26, 0.255],

    // Fixed threshold for image-to-image "Find related photos" search.
    similarImageSearchThreshold: () => 0.7,

    // Fixed default threshold for Smart Tags.
    smartTagSearchThreshold: () => 0.25,

    // Similar photo grouping thresholds
    // [Very strict, Strict, Moderate, Relaxed]
    similarPhotoGroupingThresholds: () => [0.97, 0.93, 0.9, 0.85],
    
    // Cluster threshold values: cosine distance (lower = stricter, higher = looser)
    // [Very High, High, Medium, Low]
    faceClusterThresholds: () => [0.35, 0.45, 0.55, 0.65],

  },

  actions: {
    // general settings
    setAppearance(appearance) {
      this.settings.appearance = appearance;
    },
    setLightThemeId(lightThemeId) {
      this.settings.lightThemeId = lightThemeId;
    },
    setDarkThemeId(darkThemeId) {
      this.settings.darkThemeId = darkThemeId;
    },
    setCustomThemes(customThemes) {
      this.settings.customThemes = (customThemes && typeof customThemes === 'object' && !Array.isArray(customThemes))
        ? customThemes
        : {};
    },
    setScale(scale) {
      this.settings.scale = scale;
    },
    setExternalApps(externalApps) {
      const normalizeGroup = (kind) => {
        const paths = new Set();
        const apps = [];
        for (const app of externalApps?.[kind]?.apps || []) {
          const path = String(app?.path || '').trim();
          if (!path || paths.has(path) || apps.length >= 5) continue;
          paths.add(path);
          apps.push({
            id: `${kind}:${path}`,
            name: String(app?.name || ''),
            path,
          });
        }
        const requestedDefaultId = String(externalApps?.[kind]?.defaultId || '');
        return {
          apps,
          defaultId: apps.some((app) => app.id === requestedDefaultId)
            ? requestedDefaultId
            : apps[0]?.id || null,
        };
      };
      this.settings.externalApps = {
        image: normalizeGroup('image'),
        video: normalizeGroup('video'),
      };
    },
    async setLanguage(language, { fromUser = false } = {}) {
      if (!fromUser && pendingUserLanguageRequest) return;
      const request = ++languageRequest;
      if (fromUser) {
        // Protect user intent before loading, including while startup probes the OS.
        this.settings.languageInitialized = true;
        pendingUserLanguageRequest = request;
      }
      try {
        await loadLanguage(language);
        if (request !== languageRequest) return;
        this.settings.language = language;
        i18n.global.locale.value = language;
      } catch (error) {
        console.error('Failed to switch language:', error);
      } finally {
        if (pendingUserLanguageRequest === request) pendingUserLanguageRequest = 0;
      }
    },
    setDateTimeFormat(dateTimeFormat) {
      this.settings.dateTimeFormat = dateTimeFormat;
    },
    setSystemLocale(systemLocale) {
      this.systemLocale = systemLocale || '';
    },
    setShowToolTip(showToolTip) {
      this.settings.showToolTip = showToolTip;
    },
    setShowStatusBar(showStatusBar) {
      this.settings.showStatusBar = showStatusBar;
    },
    setAutoCheckUpdates(autoCheckUpdates) {
      this.settings.autoCheckUpdates = autoCheckUpdates;
    },
    setDebugMode(debugMode) {
      this.settings.debugMode = debugMode;
    },
    setSettingsTabIndex(tabIndex) {
      this.settings.tabIndex = tabIndex;
    },
    setFolderSort(folderSort) {
      this.settings.folderSort = folderSort;
    },
    setShowSubfolderFiles(showSubfolderFiles) {
      this.settings.showSubfolderFiles = showSubfolderFiles;
    },

    // video settings
    setVideoMuted(videoMuted) {
      this.video.muted = videoMuted;
    },
    setVideoVolume(videoVolume) {
      this.video.volume = videoVolume;
    },

    // grid view settings
    setThumbnailSize(thumbnailSize) {
      this.settings.thumbnailSize = thumbnailSize;
    },
    setRawPairDisplaySource(source) {
      this.settings.rawPairDisplaySource = source === 'raw' ? 'raw' : 'jpeg';
    },
    setRawPreviewSource(source) {
      this.settings.rawPreviewSource = source === 'rendered' || source === 'brightened' ? source : 'embedded';
    },
    setMapProvider(mapProvider) {
      this.settings.mapProvider = mapProvider === 'tianditu' ? 'tianditu' : 'global';
    },
    setTiandituToken(tiandituToken) {
      this.settings.tiandituToken = String(tiandituToken || '').trim();
    },
    setMapMarkerSize(mapMarkerSize) {
      const size = Number(mapMarkerSize);
      this.settings.mapMarkerSize = MAP_MARKER_SIZES.includes(size) ? size : 64;
    },
    setGridStyle(gridStyle) {
      this.settings.grid.style = gridStyle;
    },
    setGridCardLayout(cardLayout) {
      this.settings.grid.cardLayout = cardLayout === 'flow' ? 'flow' : 'grid';
    },
    setGridScaling(gridScaling) {
      this.settings.grid.scaling = gridScaling;
    },
    setGridThumbnailCorners(thumbnailCorners) {
      this.settings.grid.thumbnailCorners = thumbnailCorners;
    },
    setGridSpacing(spacing) {
      this.settings.grid.spacing = spacing;
    },
    setGridLabelPrimary(gridLabelPrimary) {
      this.settings.grid.labelPrimary = gridLabelPrimary;
    },
    setGridLabelSecondary(gridLabelSecondary) {
      this.settings.grid.labelSecondary = gridLabelSecondary;
    },
    setGridThumbnailBadge(thumbnailBadge) {
      this.settings.grid.thumbnailBadge = thumbnailBadge;
    },
    setGridHoverInfoTooltip(hoverInfoTooltip) {
      this.settings.grid.hoverInfoTooltip = hoverInfoTooltip;
    },

    // image view settings
    setFilmStripViewPreviewPosition(filmStripViewPreviewPosition) {
      this.settings.grid.previewPosition = filmStripViewPreviewPosition;
    },
    setMouseWheelMode(mouseWheelMode) {
      this.settings.mouseWheelMode = mouseWheelMode;
    },
    setSlideShowInterval(slideShowInterval) {
      this.settings.slideShowInterval = slideShowInterval;
    },
    setSlideShowTransition(slideShowTransition) {
      this.settings.slideShowTransition = slideShowTransition;
    },
    setSlideShowTransitionSpeed(slideShowTransitionSpeed) {
      this.settings.slideShowTransitionSpeed = slideShowTransitionSpeed;
    },
    setAutoPlayVideo(autoPlayVideo) {
      this.settings.autoPlayVideo = autoPlayVideo;
    },
    setNavigatorViewMode(navigatorViewMode) {
      this.settings.navigatorViewMode = navigatorViewMode;
    },
    setNavigatorViewSize(navigatorViewSize) {
      this.settings.navigatorViewSize = navigatorViewSize;
    },
    setViewBackground(viewBackground) {
      this.settings.viewBackground = viewBackground;
    },
    cycleViewBackground() {
      this.settings.viewBackground = (Number(this.settings.viewBackground || 0) + 1) % 6;
    },
    // setShowComment(showComment) {
    //   this.settings.showComment = showComment;
    // },
    // image search settings
    setImageSearchModel(imageSearchModel) {
      this.settings.imageSearch.model = imageSearchModel;
    },
    setImageSearchThresholdIndex(imageSearchThresholdIndex) {
      this.settings.imageSearch.thresholdIndex = imageSearchThresholdIndex;
    },
    setSimilarPhotoGroupingThresholdIndex(index) {
      if (!this.settings.similarPhotos) this.settings.similarPhotos = { groupingThresholdIndex: 1 };
      this.settings.similarPhotos.groupingThresholdIndex = index;
    },

    setFaceClusterThresholdIndex(index) {
      if (!this.settings.face) {
        this.settings.face = { clusterThresholdIndex: index };
      } else {
        this.settings.face.clusterThresholdIndex = index;
      }
    },

    notifyLibrariesChanged() {
      this.libraryChangedVersion++;
    },

  },
  persist: {
    serializer: {
      serialize: JSON.stringify,
      deserialize: (value) => {
        const state = JSON.parse(value);
        const settings = state?.settings;
        if (settings) {
          // Existing installations already have a language choice; do not replace it.
          if (typeof settings.languageInitialized !== 'boolean' && typeof settings.language === 'string' && settings.language) {
            settings.languageInitialized = true;
          }
          settings.rawPreviewSource = ['rendered', 'brightened'].includes(settings.rawPreviewSource) ? settings.rawPreviewSource : 'embedded';
          settings.rawPairDisplaySource = settings.rawPairDisplaySource === 'raw' ? 'raw' : 'jpeg';
          delete settings.rawPairClipboardMode;
          if (settings.fileDeleteBehavior !== 'trash' && settings.fileDeleteBehavior !== 'permanent') {
            settings.fileDeleteBehavior = settings.deletePermanently === true ? 'permanent' : 'trash';
          }
          delete settings.deletePermanently;
          // Theme IDs replace the old numeric theme indexes. Old numeric
          // selections are intentionally ignored (no historical migration).
          if (typeof settings.lightThemeId !== 'string') settings.lightThemeId = 'light';
          if (typeof settings.darkThemeId !== 'string') settings.darkThemeId = 'dark';
          if (!settings.customThemes || typeof settings.customThemes !== 'object' || Array.isArray(settings.customThemes)) {
            settings.customThemes = {};
          }
          delete settings.lightTheme;
          delete settings.darkTheme;
          if (
            settings.slideShowTransitionSpeed === undefined &&
            settings.slideShowTransitionDuration !== undefined &&
            settings.slideShowTransitionDuration !== null &&
            settings.slideShowTransitionDuration !== ''
          ) {
            const legacyDuration = Number(settings.slideShowTransitionDuration);
            if (Number.isFinite(legacyDuration)) {
              if (legacyDuration <= 450) settings.slideShowTransitionSpeed = 0;
              else if (legacyDuration >= 1200) settings.slideShowTransitionSpeed = 2;
              else settings.slideShowTransitionSpeed = 1;
            }
          }
          delete settings.slideShowTransitionDuration;
        }
        const info = state?.infoPanel;
        if (info) {
          // The thumbnail is always shown now; only the histogram is optional.
          if (info.previewMode === 'histogram') info.showHistogram = true;
          else if (info.previewMode === 'thumbnail') info.showHistogram = false;
          delete info.previewMode;
          delete info.showThumbnail;
          delete info.previewRestore;
        }
        return state;
      },
    },
  }
});
