import { untrack } from 'svelte'
import { client } from '../api/client'
import { ContractPolicy } from '@syncden/ui/contract/policy'
import { logWarn } from '../log'
import { ReloadChain } from './reloadChain'
import { relayStore } from './relay.svelte'
import { windowStore } from './window.svelte'
import type { AccountDevice } from '@syncden/ui/contract/types'

// A device chip's two strings: what the chip shows and what its tooltip says.
export interface DeviceLabel {
  short: string
  full: string
}

// A folder other devices sync and this one does not: Home's "Add here" row
// and a chip of the Add folder sheet.
export interface RemoteFolder {
  id: string
  // The devices that have it, in the list's order.
  devices: AccountDevice[]
}

// How many of a device id's first characters name a device that never
// reported a hostname, the same width as the relay's conflict-copy names.
const SHORT_DEVICE_ID = 7

function sameDevices(a: AccountDevice[], b: AccountDevice[]): boolean {
  return a.length === b.length && JSON.stringify(a) === JSON.stringify(b)
}

// Every device on the account and the folders each syncs, this device first.
// Re-read on config, relay and resync events, and polled while a page that
// shows it is on screen. A failed read keeps the last list; a sign-out forgets it.
class DevicesStore {
  devices = $state.raw<AccountDevice[]>([])
  thisDeviceId = $state('')

  // The pages on screen that show the list (`watch` / `unwatch`).
  #watchers = $state(0)
  #timer: number | null = null
  // Bumped by `#forget()`: a response from before it belongs to the account
  // that was signed out and must not land.
  #epoch = 0

  // Through the chain: overlapping triggers are one round trip plus one
  // trailing run, and an older answer never lands over a newer one.
  readonly #chain = new ReloadChain(() => this.#fetch())

  // A page that shows the list appeared: the poll runs while one does.
  watch() {
    this.#watchers += 1
  }

  unwatch() {
    this.#watchers = Math.max(0, this.#watchers - 1)
  }

  // This device's row; undefined until the list's relay-backed load lands.
  get thisDevice(): AccountDevice | undefined {
    return this.devices.find((device) => device.this_device)
  }

  // Whether the list was read: it always holds this device then.
  get known(): boolean {
    return this.thisDevice !== undefined
  }

  // A device's name: its hostname, else its id's first characters.
  name(device: AccountDevice): string {
    return device.hostname || device.device_id.slice(0, SHORT_DEVICE_ID)
  }

  // The name the Activity chip gives a `from_device` id: "This device" for
  // this device, then the hostname, else the id's first characters (with the
  // whole id in `full`, the tooltip's).
  deviceLabel(id: string): DeviceLabel {
    if (id === this.thisDeviceId) return { short: 'This device', full: 'this device' }
    const hostname = this.devices.find((device) => device.device_id === id)?.hostname
    if (hostname) return { short: hostname, full: hostname }
    return { short: id.slice(0, SHORT_DEVICE_ID), full: id }
  }

  // The other devices that sync `folderId`, online ones first, then by name.
  others(folderId: string): AccountDevice[] {
    return this.devices
      .filter((device) => !device.this_device && device.folder_ids.includes(folderId))
      .sort((a, b) => {
        if (a.online !== b.online) return a.online ? -1 : 1
        return this.name(a).localeCompare(this.name(b), undefined, { numeric: true })
      })
  }

  // How many devices sync `folderId`, this one included; null when the list
  // names none (it is empty until its relay-backed load lands), so the
  // remote delete's copy names no number it cannot vouch for.
  deviceCount(folderId: string): number | null {
    const count = this.devices.filter((device) => device.folder_ids.includes(folderId)).length
    return count > 0 ? count : null
  }

  // The folders other devices sync and `local` does not hold, by id.
  remoteOnlyFolders(local: ReadonlySet<string>): RemoteFolder[] {
    const others = this.devices.filter((device) => !device.this_device)
    const ids = [...new Set(others.flatMap((device) => device.folder_ids))].filter((id) => !local.has(id)).sort()
    return ids.map((id) => ({ id, devices: others.filter((device) => device.folder_ids.includes(id)) }))
  }

  listen() {
    // A folder added or removed here changes this device's own folders; a
    // relay status change can follow another device's; a dropped stream
    // heals on resync.
    client.subscribe('config:changed', () => this.#reload())
    client.subscribe('relay:status-changed', () => this.#reload())
    client.subscribe('stream:resync', () => this.#reload())
    // Back in front: a device added or removed elsewhere meanwhile.
    windowStore.onFocus(() => {
      if (this.#timer !== null) this.#reload()
    })
  }

  // A sign-in loads the list, a sign-out forgets it; the poll follows the
  // watchers, the window and the sign-in.
  prime() {
    let wasSignedIn = false
    $effect.root(() => {
      $effect(() => {
        const signedIn = relayStore.status?.authenticated === true
        const on = signedIn && windowStore.visible && this.#watchers > 0
        // Sign-in, visibility and the watchers are this effect's only
        // dependencies: the actions below write other state of this store.
        untrack(() => {
          if (signedIn !== wasSignedIn) {
            if (signedIn) this.#reload()
            else this.#forget()
            wasSignedIn = signedIn
          }
          this.#setPolling(on)
        })
      })
    })
  }

  // The poll's first read runs the moment it starts.
  #setPolling(on: boolean) {
    if (on && this.#timer === null) {
      this.#reload()
      this.#timer = window.setInterval(() => this.#reload(), ContractPolicy.devicesPollIntervalMs)
    } else if (!on && this.#timer !== null) {
      window.clearInterval(this.#timer)
      this.#timer = null
    }
  }

  // Signed out there is no account to list.
  #reload() {
    if (relayStore.status?.authenticated !== true) return
    void this.#chain.request(true)
  }

  async #fetch(): Promise<void> {
    const epoch = this.#epoch
    try {
      const response = await client.getAccountDevices()
      if (epoch !== this.#epoch) return
      if (!sameDevices(this.devices, response.devices)) this.devices = response.devices
      this.thisDeviceId = response.this_device_id
    } catch (err) {
      logWarn('devices.refresh', err)
    }
  }

  // Drops the signed-out account's devices, including any response in flight.
  #forget() {
    this.#epoch += 1
    this.devices = []
    this.thisDeviceId = ''
  }
}

export const devicesStore = new DevicesStore()
