import { ContractPolicy } from '@syncden/ui/contract/policy'

// The character a run of anything else collapses to; one of the contract's
// extra id characters, so it is excluded from the kept set below.
const JOINER = '-'

// Derives a default folder id from a path's last segment: NFC-normalised and
// lowercased, keeping ASCII letters, digits and the contract's extra id
// characters but the hyphen. Every other run, hyphens included, becomes one
// hyphen, trimmed at the ends.
export function slugifyFolderId(path: string): string {
  const folderName = path.split(/[\\/]/).filter(Boolean).pop() ?? ''
  let slug = ''
  for (const ch of folderName.normalize('NFC').toLowerCase()) {
    const keep = /^[a-z0-9]$/.test(ch) || (ch !== JOINER && ContractPolicy.folderIdExtraChars.includes(ch))
    if (keep) slug += ch
    else if (!slug.endsWith(JOINER)) slug += JOINER
  }
  return slug.replace(new RegExp(`^${JOINER}+|${JOINER}+$`, 'g'), '')
}
