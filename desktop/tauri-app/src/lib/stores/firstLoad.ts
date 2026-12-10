import { isDaemonUnreachable } from '../api/client'
import { ContractPolicy } from '@syncden/ui/contract/policy'

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms))
}

// The gating first load: retries a daemon that cannot be reached yet until the
// contract's deadline, and surfaces a daemon-side failure at once.
export async function firstLoad<T>(read: () => Promise<T>): Promise<T> {
  const deadline = Date.now() + ContractPolicy.firstLoadDeadlineMs
  for (;;) {
    try {
      return await read()
    } catch (err) {
      if (!(isDaemonUnreachable(err) && Date.now() < deadline)) throw err
    }
    await sleep(ContractPolicy.firstLoadRetryIntervalMs)
  }
}
