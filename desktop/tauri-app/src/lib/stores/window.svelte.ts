import { client } from '../api/client'
import { isWindowVisibility } from '../api/shape'
import { logWarn } from '../log'
import type { WindowVisibility } from '../api/host'

// Whether the window is in front of the user: the gate for the polls that
// read the relay (billing, the account's devices), which pause while nobody
// can see what they would show.
class WindowStore {
  // The window is visible to the user, as the host reports it.
  visible = $state(true)
  #focused = false
  #focusObservers: (() => void)[] = []

  // Called when the window comes back to the front: the moment a change made
  // in the browser (a checkout, a device removed) lands.
  onFocus(observer: () => void) {
    this.#focusObservers.push(observer)
  }

  listen() {
    // The host's sample, because the page's own visibility and focus are
    // unreliable in a webview. A sample this build cannot read keeps the last one.
    client.subscribe('window:visibility', (sample: unknown) => {
      if (isWindowVisibility(sample)) this.#apply(sample)
      else logWarn('window.window:visibility payload shape', sample)
    })
  }

  // The host publishes on change only; the sample as of now is read back.
  prime() {
    return client.getWindowVisibility().then(
      (sample) => this.#apply(sample),
      (err) => logWarn('window.visibility', err),
    )
  }

  #apply({ visible, focused }: WindowVisibility) {
    this.visible = visible
    const regained = focused && !this.#focused
    this.#focused = focused
    if (regained) for (const observer of this.#focusObservers) observer()
  }
}

export const windowStore = new WindowStore()
