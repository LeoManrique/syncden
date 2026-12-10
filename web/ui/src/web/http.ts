// The web apps' calls to the relay. The relay serves each app on its own
// origin (and a dev server proxies /api to it), so the session cookie goes
// with every request and no URL is configured.

/**
 * A failed call. `status` is the HTTP status, or 0 when the relay could not
 * be reached. The relay's own message stays in the console: pages show a
 * sentence of their own.
 */
export class ApiError extends Error {
  readonly status: number
  /** The relay's typed error code (`not_an_operator`), or "". */
  readonly code: string
  /** For a write refused for its fields (`invalid_fields`), what is wrong with each; otherwise empty. */
  readonly fields: Record<string, string>
  /** Whether the answer came from something in front of the relay, not the relay's own error body. */
  readonly fromProxy: boolean

  constructor(status: number, message: string, code = '', fields: Record<string, string> = {}, fromProxy = false) {
    super(message)
    this.name = 'ApiError'
    this.status = status
    this.code = code
    this.fields = fields
    this.fromProxy = fromProxy
  }

  /**
   * The relay was not reached: no answer at all, or the proxy in front of it
   * saying it is down or not answering (a 502, 503 or 504 without the relay's
   * error body). The relay's own failures, a 500 or a 502 `stripe_failed`
   * among them, are answers a page reports as such.
   */
  get unreachable(): boolean {
    return this.status === 0 || (this.fromProxy && UNREACHABLE_STATUSES.has(this.status))
  }
}

// What a proxy answers for a relay it cannot reach.
const UNREACHABLE_STATUSES = new Set([502, 503, 504])

export type Method = 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE'

/** Sends one call and returns its JSON answer, throwing an ApiError. */
export type Request = <T>(method: Method, path: string, body?: unknown) => Promise<T>

/**
 * Makes the app's `request`. `onRefused` hears the status of every refused
 * call before it throws, which is where an app learns its session ended.
 */
export function createRequest(onRefused: (status: number) => void = () => {}): Request {
  return async function request<T>(method: Method, path: string, body?: unknown): Promise<T> {
    const init: RequestInit = { method, credentials: 'same-origin', headers: {} }
    if (body !== undefined) {
      init.headers = { 'Content-Type': 'application/json' }
      init.body = JSON.stringify(body)
    }

    let res: Response
    try {
      res = await fetch(path, init)
    } catch (err) {
      throw new ApiError(0, err instanceof Error ? err.message : String(err))
    }

    if (!res.ok) {
      const { message, code, fields, fromRelay } = await errorOf(res)
      console.warn(`${method} ${path}: ${res.status} ${message}`)
      onRefused(res.status)
      throw new ApiError(res.status, message, code, fields, !fromRelay)
    }
    if (res.status === 204) return undefined as T
    return (await res.json()) as T
  }
}

// The relay answers an error as `{error, code}`, with `fields` for a write
// refused for its fields; a proxy in front of it may answer with anything,
// which `fromRelay` tells apart.
async function errorOf(
  res: Response,
): Promise<{ message: string; code: string; fields: Record<string, string>; fromRelay: boolean }> {
  try {
    const body = (await res.json()) as { error?: unknown; code?: unknown; fields?: unknown }
    return {
      message: typeof body.error === 'string' ? body.error : res.statusText,
      code: typeof body.code === 'string' ? body.code : '',
      fields: fieldsOf(body.fields),
      fromRelay: typeof body.error === 'string',
    }
  } catch {
    // Not JSON: the status says enough.
    return { message: res.statusText, code: '', fields: {}, fromRelay: false }
  }
}

// The field messages of an error body, keeping only string messages.
function fieldsOf(raw: unknown): Record<string, string> {
  if (typeof raw !== 'object' || raw === null) return {}
  return Object.fromEntries(Object.entries(raw).filter((entry): entry is [string, string] => typeof entry[1] === 'string'))
}
