// The desktop shell: one Electron window showing the frontend.

const { app, BrowserWindow, net, protocol } = require('electron')
const path = require('node:path')
const { pathToFileURL } = require('node:url')

const DIST = path.join(__dirname, '..', 'dist')
const DEV_URL = 'http://localhost:5173'
const dev = process.argv.includes('--dev')

// A scheme of its own gives the built app an origin (`spool://app`) that spoold can
// tell from any other page; a `file://` page has none.
protocol.registerSchemesAsPrivileged([
  { scheme: 'spool', privileges: { standard: true, secure: true, supportFetchAPI: true } },
])

function serveDist(request) {
  const { pathname } = new URL(request.url)
  const file = path.join(DIST, pathname === '/' ? 'index.html' : decodeURIComponent(pathname))
  if (!file.startsWith(DIST + path.sep)) return new Response(null, { status: 404 })
  return net.fetch(pathToFileURL(file).toString())
}

app.whenReady().then(() => {
  protocol.handle('spool', serveDist)
  const window = new BrowserWindow({
    title: 'spool',
    width: 1400,
    height: 900,
    autoHideMenuBar: true,
    backgroundColor: '#1f1e1c',
    icon: path.join(__dirname, 'icon.png'),
  })
  window.loadURL(dev ? DEV_URL : 'spool://app/')
})

app.on('window-all-closed', () => app.quit())
