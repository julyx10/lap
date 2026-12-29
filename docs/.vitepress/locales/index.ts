import { enHomeCopy, enSiteConfig, type HomeCopy } from './en'
import { zhHomeCopy, zhSiteConfig } from './zh'

const homeCopyByPrefix: Record<string, HomeCopy> = {
  en: enHomeCopy,
  zh: zhHomeCopy
}

export function getHomeCopy(lang: string): HomeCopy {
  const prefix = (lang || 'en').toLowerCase().split('-')[0]
  return homeCopyByPrefix[prefix] ?? enHomeCopy
}

export { enSiteConfig, zhSiteConfig }
export type { HomeCopy }
