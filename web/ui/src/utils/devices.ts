import type { IconName } from '../components/icons'
import { ContractCopy } from '../contract/copy'

// A device's system in words, from the relay's `GOOS` token; the token itself
// for one the app has no words for.
export function osName(os: string | undefined): string {
  switch (os) {
    case 'darwin':
      return ContractCopy.foldersOsMacos
    case 'windows':
      return ContractCopy.foldersOsWindows
    case 'linux':
      return ContractCopy.foldersOsLinux
    case 'android':
      return ContractCopy.foldersOsAndroid
    case 'ios':
      return ContractCopy.foldersOsIos
    case undefined:
      return ContractCopy.foldersOsUnknown
    default:
      return os
  }
}

/** A device's icon, from the relay's `GOOS` token: a phone for Android and iOS, a computer for the rest. */
export function deviceIcon(os: string | undefined): IconName {
  return os === 'android' || os === 'ios' ? 'phone' : 'device'
}
