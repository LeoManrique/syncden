import { client } from './api/client'

// Logs a webview failure that has no UI region of its own to the browser
// console and to the host's `syncden-gui.log`. `scope` names the caller
// (`<store>.<method>`). Fire-and-forget.
export type LogLevel = 'warn' | 'error'

function report(level: LogLevel, scope: string, err: unknown): void {
  console[level](`${scope}:`, err)
  const message = err instanceof Error ? err.message : String(err)
  client.reportError(level, scope, message).catch(() => undefined)
}

// A degraded state the UI rides out: a refresh that failed and kept its
// last-known data, a host read that fell back to a default.
export function logWarn(scope: string, err: unknown): void {
  report('warn', scope, err)
}

// Something was lost: a first load, a mutation the user asked for, the
// listener registration.
export function logError(scope: string, err: unknown): void {
  report('error', scope, err)
}
