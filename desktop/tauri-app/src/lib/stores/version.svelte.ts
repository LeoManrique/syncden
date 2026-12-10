import { client } from '../api/client'
import { logWarn } from '../log'

class VersionStore {
  version = $state('')

  async init() {
    try {
      this.version = await client.getVersion()
    } catch (err) {
      logWarn('version.init', err)
    }
  }
}

export const versionStore = new VersionStore()
