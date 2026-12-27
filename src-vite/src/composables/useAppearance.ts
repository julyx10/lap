import { computed, onScopeDispose, ref, watch } from 'vue';
import { useConfigStore } from '@/stores/configStore';
import { getSystemTheme } from '@/common/api';
import { applyTheme, findTheme, sanitizeThemeOverrides, type ThemeAppearance, type ThemeOverrides } from '@/common/themes';

// Keep the saved mode (0: light, 1: dark, 2: system) separate from the displayed mode.
export function useAppearance() {
  const config = useConfigStore();
  const media = window.matchMedia('(prefers-color-scheme: dark)');
  const systemDark = ref(media.matches);
  const isLinux = typeof navigator !== 'undefined' && /linux/i.test(navigator.userAgent || navigator.platform || '');
  let requestId = 0;
  let disposed = false;

  const syncSystemTheme = async (fallbackDark = media.matches) => {
    if (!isLinux || config.settings.appearance !== 2) return;
    const currentRequestId = ++requestId;
    const nativeTheme = await getSystemTheme();
    if (disposed || currentRequestId !== requestId || config.settings.appearance !== 2) return;
    systemDark.value = nativeTheme !== null ? nativeTheme === 'dark' : fallbackDark;
  };

  const onMediaChange = (event: MediaQueryListEvent) => {
    if (isLinux && config.settings.appearance === 2) {
      void syncSystemTheme(event.matches);
    } else {
      systemDark.value = event.matches;
    }
  };

  const onWindowFocus = () => {
    if (isLinux && config.settings.appearance === 2) {
      void syncSystemTheme();
    }
  };

  media.addEventListener('change', onMediaChange);
  if (isLinux) {
    window.addEventListener?.('focus', onWindowFocus);
  }
  onScopeDispose(() => {
    disposed = true;
    media.removeEventListener('change', onMediaChange);
    if (isLinux) {
      window.removeEventListener?.('focus', onWindowFocus);
    }
  });

  if (isLinux) {
    watch(
      () => config.settings.appearance,
      (mode) => {
        if (mode === 2) {
          void syncSystemTheme();
        }
      },
      { immediate: true },
    );
  }

  return computed(() => config.settings.appearance === 2
    ? (systemDark.value ? 1 : 0)
    : config.settings.appearance);
}

// App owns theme application for every window, including its loading screen.
export function useAppTheme() {
  const config = useConfigStore();
  const appearance = useAppearance();

  const resolved = computed<ThemeAppearance>(() => appearance.value === 0 ? 'light' : 'dark');
  const overrides = computed<ThemeOverrides>(() => sanitizeThemeOverrides(config.settings.customThemes));

  watch(
    [
      resolved,
      () => config.settings.lightThemeId,
      () => config.settings.darkThemeId,
      overrides,
    ],
    ([mode, lightThemeId, darkThemeId, map]) => {
      const selectedId = mode === 'light' ? lightThemeId : darkThemeId;
      const theme = findTheme(selectedId, mode);
      applyTheme(theme, map[theme.id]);
    },
    { immediate: true, deep: true },
  );
}
