// Equality helpers for silent reloads: a background refresh that returns what
// the screen already shows leaves the state as it is, so no row re-renders.

// Two lists hold the same rows, by a per-row key, in any order.
export function sameByKey<T>(a: T[], b: T[], key: (item: T) => string): boolean {
  if (a.length !== b.length) return false
  const keysA = a.map(key).sort()
  const keysB = b.map(key).sort()
  return keysA.every((k, i) => k === keysB[i])
}

// Two flat records (a stats payload) hold the same fields with the same
// primitive values; `null` only equals `null`.
export function shallowEqual<T extends object>(a: T | null, b: T | null): boolean {
  if (a === b) return true
  if (!a || !b) return false
  const keysA = Object.keys(a) as (keyof T)[]
  const keysB = Object.keys(b)
  return keysA.length === keysB.length && keysA.every((k) => a[k] === b[k])
}
