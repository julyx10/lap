import type { HomeCopy } from './en'

export const zhHomeCopy: HomeCopy = {
  badgeReleased: 'v0.4.2 已发布',
  heroTitleLine1: '私密、本地优先的照片管理工具',
  heroTitleLine2: '由本地端侧 AI 驱动。',
  heroSub: '直接浏览与整理现有照片文件夹。支持自然语言描述、以图搜图与人脸聚类检索，零云端上传、无需账号、无订阅费用。',
  downloadFree: '免费下载',
  tryDemo: '在线体验 Demo',
  viewGithub: '查看 GitHub',
  demoPath: '/demos/lap/index.html#lang=zh',
  gettingStartedPath: '/guide/getting-started',
  copy: '复制',
  copied: '已复制',
  heroShotAlt: 'Lap 本地照片库管理界面',
  interfaceEyebrow: '界面预览',
  interfaceTitle: '为速度、清晰度与专注而设计',
  interfaceDesc: '切换视图，了解 Lap 如何胜任日常浏览、选片、地图探索与拼图创作。',
  featuresEyebrow: '核心特性',
  featuresTitle: '为认真的本地照片库准备的一切',
  featuresDesc: '围绕标准文件与 XMP 元数据构建，你的整理成果始终归你所有。',
  bento: [
    {
      wide: true,
      accent: true,
      tag: '端侧 AI',
      title: '私密语义搜索与人脸聚类',
      desc: '支持 50+ 语言自然语言描述搜索、视觉相似搜索，以及人物与分组聚类。通过本地硬件加速（macOS CoreML 与 Windows DirectML）运行，绝不将照片上传至云端。'
    },
    {
      wide: true,
      accent: false,
      tag: '零锁定',
      title: '文件夹优先，离线与云盘友好',
      desc: '直接打开现有文件夹，无需导入或复制原图。支持多图库、相册重新关联、外接硬盘离线缓存浏览，以及云端占位文件（OneDrive / macOS）免自动下载。'
    },
    {
      wide: false,
      accent: false,
      tag: '互通标准',
      title: '跨应用 XMP 元数据同步',
      descHtml: '读取内嵌 EXIF/IPTC/XMP 及附属文件，编辑拍摄日期、GPS、地点与文本信息，并写回标准 XMP 附属文件（<code>photo.ext.xmp</code> 或 <code>photo.xmp</code>），兼容 Lightroom、Capture One、darktable 与 digiKam。'
    },
    {
      wide: false,
      accent: false,
      tag: '摄影师工作流',
      title: '极速选片、RAW 配对与对焦点叠加',
      desc: '空格键即时预览、评分后自动切换下一张、自动对焦区域叠加、相机厂商 MakerNotes、四图对比与直方图、RAW+JPEG 成对管理，以及 Apple 实况照片 / Google 动态照片支持。'
    },
    {
      wide: false,
      accent: false,
      tag: '高效整理',
      title: '智能相册、层级标签与去重清理',
      desc: '创建基于规则的智能相册、拖拽排序层级标签树、按日期归档导入，并通过可配置的保留规则批量清理重复文件以释放空间。'
    },
    {
      wide: false,
      accent: false,
      tag: '创作工具',
      title: '内置编辑与照片拼图',
      desc: '在 Lap 内直接完成裁剪、任意角度拉直、旋转、翻转、缩放、快速调色，以及网格、自适应马赛克或照片堆叠拼图。'
    }
  ],
  downloadEyebrow: '下载安装',
  downloadTitle: '支持 macOS、Windows 与 Linux',
  downloadDesc: '免费开源，可直接从 GitHub Releases 下载官方安装包。',
  downloads: [
    {
      name: 'macOS',
      meta: 'Apple Silicon 与 Intel · 已公证',
      descHtml: '可通过 <code>_aarch64.dmg</code> / <code>_x64.dmg</code> 或 Homebrew cask 安装。',
      linkText: '下载 macOS 版 →'
    },
    {
      name: 'Windows',
      meta: 'Windows 10/11 · x64 与 ARM64',
      descHtml: '可通过 <code>_x64_en-US.msi</code> 或 <code>_arm64_en-US.msi</code> 安装包安装。',
      linkText: '下载 Windows 版 →'
    },
    {
      name: 'Linux',
      meta: 'x64 与 ARM64 · DEB 与 AppImage',
      descHtml: '提供适用于 Debian/Ubuntu 系的 <code>.deb</code> 安装包及便携式 <code>.AppImage</code>。',
      linkText: '下载 Linux 版 →'
    }
  ],
  ctaTitle: '立即在浏览器中体验 Lap',
  ctaDesc: '无需安装，直接用示例照片体验真实界面、地图视图、智能相册与元数据编辑。',
  ctaDemo: '启动在线演示',
  ctaGuide: '阅读快速开始',
  tabs: [
    {
      id: 'library',
      label: '图库与 AI 搜索',
      title: '流畅浏览 100,000+ 张本地照片',
      desc: '按文件夹、日期、相机、镜头、标签、评分或人物浏览，并支持 50+ 语言的本地端侧 AI 自然语言搜索。',
      imgPath: '/screenshots/lap_library.png',
      alt: 'Lap 照片库与 AI 搜索界面'
    },
    {
      id: 'map',
      label: '地图视图',
      title: '在交互式地图上重温足迹',
      desc: '在地图上聚合展示带地理坐标的照片与视频，并与当前搜索条件及图库筛选保持同步。',
      imgPath: '/screenshots/lap_map_view.png',
      alt: 'Lap 交互式地图视图与照片聚合'
    },
    {
      id: 'compare',
      label: '四图对比',
      title: '实时直方图辅助并排选片',
      desc: '最多同时对比四张照片，支持同步缩放、RGB 直方图，以及快速评分与留用/弃用标记。',
      imgPath: '/screenshots/lap_compare.png',
      alt: 'Lap 四图对比与直方图界面'
    },
    {
      id: 'preview',
      label: '即时预览',
      title: '空格键预览与对焦区域叠加',
      desc: '无需离开键盘，即可查看清晰度、相机 MakerNotes 参数、EXIF/IPTC/XMP 元数据与自动对焦点。',
      imgPath: '/screenshots/lap_preview.png',
      alt: 'Lap 即时照片预览与元数据查看器'
    },
    {
      id: 'collage',
      label: '照片拼图',
      title: '轻松排版，随时分享或打印',
      desc: '直接从图库中选择照片，生成整洁的网格、自适应马赛克或照片堆叠拼图。',
      imgPath: '/screenshots/lap_montage.png',
      alt: 'Lap 照片拼图工具'
    },
    {
      id: 'people',
      label: '人物',
      title: '本地人脸识别、人物分组与年龄显示',
      desc: '在本地检测并聚类人脸，按自定义分组整理人物、过滤未命名路人，还可设置生日以根据拍摄日期自动显示人物当时年龄。',
      imgPath: '/screenshots/lap_people.png',
      alt: 'Lap 本地人脸识别、人物分组与年龄显示'
    }
  ]
}

export const zhSiteConfig = {
  label: '简体中文',
  lang: 'zh-CN',
  link: '/zh/',
  title: 'Lap',
  description: '本地优先、AI 驱动的照片管理工具',
  nav: [
    { text: '首页', link: '/zh/' },
    { text: '指南', link: '/guide/introduction' },
    { text: '在线演示', link: '/demos/lap/index.html#lang=zh', target: '_self' },
    { text: '下载', link: 'https://github.com/julyx10/lap/releases' }
  ],
  langMenuLabel: '切换语言',
  darkModeSwitchLabel: '主题',
  returnToTopLabel: '回到顶部',
  footer: {
    message: '基于 GPL-3.0 许可证发布。',
    copyright: 'Copyright © 2026 Lap Contributors'
  }
}
