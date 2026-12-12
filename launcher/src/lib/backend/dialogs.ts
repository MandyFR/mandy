import { open } from '@tauri-apps/plugin-dialog'

export interface Dialogs {
  pickFolder(start?: string, title?: string): Promise<string | null>
  pickFiles(filters: { name: string; extensions: string[] }[]): Promise<string[]>
}

export function createDialogs(): Dialogs {
  return {
    async pickFolder(start, title) {
      const picked = await open({ directory: true, multiple: false, defaultPath: start, title })
      return typeof picked === 'string' ? picked : null
    },
    async pickFiles(filters) {
      const picked = await open({ directory: false, multiple: true, filters })
      if (picked === null) return []
      return Array.isArray(picked) ? picked : [picked]
    },
  }
}
