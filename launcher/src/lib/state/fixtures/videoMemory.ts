import type { Config, Definition, LaunchOptions } from '../../backend/types'
import { scenarios } from '../../backend/mock/scenarios'

/** The mock's configuration, on a Series X at the desktop's size unless `launch` says otherwise. */
export function testConfig(launch: Partial<LaunchOptions> = {}): Config {
  const { config } = scenarios.ready.bootstrap
  return { ...config, launch: { ...config.launch, console: 'series-x', resolution: 'default', ...launch } }
}

export function testDefinition(key: string, choices: string[], defaultDetail: string | null = null): Definition {
  return { key, label: key, description: '', choices, defaultDetail, advanced: false, launchOnly: false }
}
