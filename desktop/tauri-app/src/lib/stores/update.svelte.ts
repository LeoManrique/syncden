import { client } from '../api/client'
import { ContractPolicy } from '@syncden/ui/contract/policy'
import { logWarn } from '../log'
import { platformStore } from './platform.svelte'
import type { UpdateInfo } from '../api/host'

/**
 * One-shot update check. A failed check reads as "already current", so a
 * check that found nothing is repeated when the network comes back, up to the
 * contract's cap.
 */
class UpdateStore {
  info = $state<UpdateInfo | null>(null)
  dismissed = $state(false)

  private rechecks = 0
  private checking = false
  private onOnline: (() => void) | null = null

  /**
   * Whether the app offers the install one-liner, a Unix shell script.
   * Windows and an unknown host get the release page instead.
   */
  get offersInstallCommand() {
    return platformStore.name !== '' && platformStore.name !== 'windows'
  }

  /**
   * A newer version is out and its notice was not closed: Home's foot line
   * and the sign-in screen show it.
   */
  get showsNotice() {
    return this.info?.available === true && !this.dismissed
  }

  async init() {
    await this.check()
    // A check made offline found nothing: check again once back online.
    if (!this.info) {
      this.onOnline = () => void this.recheck()
      window.addEventListener('online', this.onOnline)
    }
  }

  /**
   * One re-check per `online` edge, never overlapping a check in flight;
   * the watch ends with the contract's budget.
   */
  private async recheck() {
    if (this.info || this.checking || this.rechecks >= ContractPolicy.updateMaxRechecks) return
    this.rechecks += 1
    await this.check()
    if (this.rechecks >= ContractPolicy.updateMaxRechecks) this.stopWatching()
  }

  private async check() {
    this.checking = true
    try {
      const info = await client.checkForUpdate()
      if (!info?.available) return
      // The platform first: the notice paints as soon as `info` lands and
      // must not flash the release link before switching to the command.
      await platformStore.load()
      this.info = info
      this.stopWatching()
    } catch (err) {
      logWarn('update.check', err)
    } finally {
      this.checking = false
    }
  }

  private stopWatching() {
    if (!this.onOnline) return
    window.removeEventListener('online', this.onOnline)
    this.onOnline = null
  }

  dismiss() { this.dismissed = true }
}

export const updateStore = new UpdateStore()
