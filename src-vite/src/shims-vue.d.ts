declare module '*.vue' {
  import type { DefineComponent } from 'vue'
  const component: DefineComponent<{}, {}, any>
  export default component
}

declare module '*.png';

interface ImportMeta {
  env: Record<string, string | undefined>
}

declare module 'video.js/core' {
  const videojs: any
  export default videojs
}

declare module 'video.js/dist/video-js.min.css';
