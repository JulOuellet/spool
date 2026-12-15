// What the Electron shell offers the page beyond a browser (`electron/preload.cjs`). In a
// plain browser, such as the dev server opened by hand, there is none of it.

interface Shell {
  // Shows the system's folder dialog. Answers the chosen path, or null when cancelled.
  pickFolder(startAt?: string): Promise<string | null>
}

const shell = (window as { spoolShell?: Shell }).spoolShell

export const canPickFolder = shell !== undefined

export async function pickFolder(startAt?: string): Promise<string | null> {
  return (await shell?.pickFolder(startAt)) ?? null
}
