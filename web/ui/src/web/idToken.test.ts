import { expect, test } from 'vitest'
import { subjectOf } from './idToken.ts'

function base64url(text: string): string {
  return btoa(text).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}

function tokenWith(claims: object): string {
  return `${base64url('{"alg":"RS256"}')}.${base64url(JSON.stringify(claims))}.signature`
}

test('an ID token names its Google account', () => {
  expect(subjectOf(tokenWith({ sub: '1234567890', email: 'a@example.com' }))).toBe('1234567890')
})

test('a payload needing base64url padding still reads', () => {
  expect(subjectOf(tokenWith({ sub: 'ab' }))).toBe('ab')
})

test('a payload using base64url characters still reads', () => {
  expect(subjectOf(tokenWith({ sub: '1', name: '>>>???' }))).toBe('1')
})

test('a token without a payload names nobody', () => {
  expect(subjectOf('not-a-token')).toBeNull()
})

test('a payload that is not JSON names nobody', () => {
  expect(subjectOf(`x.${base64url('nope')}.y`)).toBeNull()
})

test('a payload without a subject names nobody', () => {
  expect(subjectOf(tokenWith({ email: 'a@example.com' }))).toBeNull()
})
