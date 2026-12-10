import { afterEach, expect, test, vi } from 'vitest'
import { ApiError, createRequest } from './http.ts'
import { failureOf } from './loader.svelte.ts'

afterEach(() => {
  vi.unstubAllGlobals()
})

/** The error `request` throws when the call is answered with `body` and `status`. */
async function errorFor(status: number, body: string, contentType: string): Promise<ApiError> {
  vi.stubGlobal('fetch', async () => new Response(body, { status, headers: { 'Content-Type': contentType } }))
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  try {
    await createRequest()('GET', '/api/v1/anything')
  } catch (err) {
    return err as ApiError
  }
  throw new Error('the call did not fail')
}

test('a call that got no answer is unreachable', () => {
  expect(new ApiError(0, 'offline').unreachable).toBe(true)
})

test('a proxy that cannot reach the relay is unreachable', async () => {
  for (const status of [502, 503, 504]) {
    expect((await errorFor(status, 'Bad Gateway', 'text/plain')).unreachable).toBe(true)
  }
})

test('a failure the relay answers itself is not unreachable', async () => {
  const stripe = await errorFor(502, '{"error":"stripe said no","code":"stripe_failed"}', 'application/json')
  expect(stripe.unreachable).toBe(false)
  expect(stripe.code).toBe('stripe_failed')
  expect((await errorFor(503, '{"error":"billing is disabled"}', 'application/json')).unreachable).toBe(false)
})

test('a 500 is not unreachable, whoever answers it', async () => {
  expect((await errorFor(500, 'Internal Server Error', 'text/plain')).unreachable).toBe(false)
})

test('a page whose load the relay failed says it could not load, not that the relay is out of reach', async () => {
  expect(failureOf(await errorFor(500, '{"error":"boom"}', 'application/json'))).toBe('failed')
})
