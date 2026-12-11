import { mount } from 'svelte'
import '@fontsource-variable/geist'
import './app.css'
import App from './App.svelte'

// Chromium draws a lasting fade cheaply; WebKitGTK does not (see --pulse in app.css).
document.documentElement.classList.toggle('smooth', navigator.userAgent.includes('Electron'))

const app = mount(App, {
  target: document.getElementById('app')!,
})

export default app
