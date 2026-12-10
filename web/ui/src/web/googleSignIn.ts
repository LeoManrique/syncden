// Google Identity Services: Google's script draws the "Sign in with Google"
// button and hands back an ID token, which the relay checks before it opens a
// session. https://developers.google.com/identity/gsi/web/reference/js-reference

const SCRIPT_URL = 'https://accounts.google.com/gsi/client'

interface CredentialResponse {
  credential: string
}

interface GoogleIdentity {
  initialize(options: { client_id: string; callback: (response: CredentialResponse) => void }): void
  renderButton(
    parent: HTMLElement,
    options: {
      type: 'standard'
      theme: 'outline' | 'filled_black'
      size: 'large'
      text: 'signin_with'
      shape: 'rectangular'
      width: number
    },
  ): void
}

declare global {
  interface Window {
    google?: { accounts: { id: GoogleIdentity } }
  }
}

// The script is loaded once per page; a failed load is forgotten so a retry
// tries again.
let loading: Promise<GoogleIdentity> | null = null

function loadGoogleIdentity(): Promise<GoogleIdentity> {
  loading ??= new Promise<GoogleIdentity>((resolve, reject) => {
    const script = document.createElement('script')
    script.src = SCRIPT_URL
    script.async = true
    const fail = (message: string) => {
      script.remove()
      loading = null
      reject(new Error(message))
    }
    script.onload = () => {
      if (window.google) resolve(window.google.accounts.id)
      else fail('the Google sign-in script loaded without its API')
    }
    script.onerror = () => fail('the Google sign-in script did not load')
    document.head.append(script)
  })
  return loading
}

// Google's button takes a width between 200 and 400 px.
const BUTTON_MIN_WIDTH = 200
const BUTTON_MAX_WIDTH = 400

/**
 * Draws Google's button into `parent`, as wide as the parent allows and in
 * the system's light or dark. `onCredential` receives the ID token of each
 * sign-in.
 */
export async function renderGoogleButton(
  parent: HTMLElement,
  clientId: string,
  onCredential: (idToken: string) => void,
): Promise<void> {
  const google = await loadGoogleIdentity()
  google.initialize({ client_id: clientId, callback: (response) => onCredential(response.credential) })
  const dark = window.matchMedia('(prefers-color-scheme: dark)').matches
  google.renderButton(parent, {
    type: 'standard',
    theme: dark ? 'filled_black' : 'outline',
    size: 'large',
    text: 'signin_with',
    shape: 'rectangular',
    width: Math.min(BUTTON_MAX_WIDTH, Math.max(BUTTON_MIN_WIDTH, parent.clientWidth)),
  })
}
