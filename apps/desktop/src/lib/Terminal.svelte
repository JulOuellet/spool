<script lang="ts">
  // A chat's terminal: a shell that spoold runs in the chat's folder. The shell keeps
  // running while this is not shown; on return spoold replays its recent output.
  import { FitAddon } from '@xterm/addon-fit'
  import { Terminal } from '@xterm/xterm'
  import '@xterm/xterm/css/xterm.css'
  import { onMount } from 'svelte'
  import { terminalUrl, type Scope } from './api'

  let { scope }: { scope: Scope } = $props()

  let host: HTMLElement
  // Whether the connection is gone: the shell exited, or spoold cannot be reached.
  let closed = $state(false)
  let reconnect = $state(() => {})

  onMount(() => {
    const css = getComputedStyle(document.documentElement)
    const color = (name: string) => css.getPropertyValue(name).trim()
    const terminal = new Terminal({
      fontFamily: 'ui-monospace, monospace',
      fontSize: 13,
      cursorBlink: true,
      theme: {
        background: color('--bg'),
        foreground: color('--text'),
        cursor: color('--accent'),
        selectionBackground: color('--border'),
        red: color('--danger'),
        green: color('--ready'),
        yellow: color('--warning'),
        cyan: color('--accent'),
      },
    })
    const fit = new FitAddon()
    terminal.loadAddon(fit)
    terminal.open(host)
    fit.fit()

    let socket: WebSocket
    const send = (message: object) => {
      if (socket.readyState === WebSocket.OPEN) socket.send(JSON.stringify(message))
    }
    const connect = () => {
      closed = false
      socket = new WebSocket(terminalUrl(scope, terminal.cols, terminal.rows))
      socket.binaryType = 'arraybuffer'
      socket.onmessage = (event) => terminal.write(new Uint8Array(event.data))
      socket.onclose = () => (closed = true)
    }
    connect()
    reconnect = () => {
      terminal.reset()
      connect()
      terminal.focus()
    }

    terminal.onData((data) => send({ type: 'input', data }))
    terminal.onResize(({ cols, rows }) => send({ type: 'resize', cols, rows }))
    const observer = new ResizeObserver(() => fit.fit())
    observer.observe(host)
    terminal.focus()

    return () => {
      observer.disconnect()
      socket.onclose = null
      socket.close()
      terminal.dispose()
    }
  })
</script>

<div class="terminal">
  <div class="host" bind:this={host}></div>
  {#if closed}
    <div class="closed">
      The shell has ended.
      <button onclick={reconnect}>Start a new one</button>
    </div>
  {/if}
</div>

<style>
  .terminal {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--bg);
  }

  .host {
    flex: 1;
    min-height: 0;
    margin: 0.6rem 0.2rem 0.6rem 0.8rem;
    overflow: hidden;
  }

  .closed {
    display: flex;
    align-items: center;
    gap: 0.7rem;
    padding: 0.6rem 1rem;
    font-size: 13px;
    color: var(--muted);
    border-top: 1px solid var(--border);
  }

  .closed button {
    padding: 0.15rem 0.6rem;
    font-size: 12px;
  }
</style>
