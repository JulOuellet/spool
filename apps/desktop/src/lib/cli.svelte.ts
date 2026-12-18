// Whether the `spool` command the managers use was built with the running spoold. One that
// was not may lack commands they are told to use.

import { api, type Health } from './api'
import { coalesced } from './coalesce'

// spoold asks the command each time, so a rebuilt one is noticed without a restart.
const RELOAD_MS = 60_000

export const cli = $state({ warning: null as string | null })

function warning({ build, cli }: Health): string | null {
  if (cli.state === 'ok') return null
  if (cli.state === 'missing') {
    return 'The managers have no spool command. Build it with `cargo build`.'
  }
  const found = cli.found ? ` (built from ${cli.found})` : ''
  return (
    `The managers' spool command${found} does not match spoold (built from ${build}). ` +
    'Rebuild both with `cargo build`, then restart spoold.'
  )
}

export const refreshCli = coalesced(async () => {
  try {
    cli.warning = warning(await api.health())
  } catch {
    // The board already says so when spoold cannot be reached.
  }
})

// Keeps the warning current. Returns a function that stops.
export function followCli(): () => void {
  const reload = setInterval(refreshCli, RELOAD_MS)
  return () => clearInterval(reload)
}
