// Deleting an account, from the dashboard's Account page or the console's
// user page: the deletion is confirmed by typing the account's email.

/** Whether typed is the account's email, ignoring case and surrounding spaces, as the relay checks it. */
export function confirmsDeletion(typed: string, email: string): boolean {
  return typed.trim().toLowerCase() === email.toLowerCase()
}
