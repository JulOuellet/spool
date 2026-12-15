// The desktop shell: one Electron window showing the frontend, and the system's folder
// dialog, which a page cannot open by itself.

const { app, BrowserWindow, dialog, ipcMain, net, protocol } = require('electron')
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

// Asked by the page through `preload.cjs`. The page learns one path, which the user chose.
async function pickFolder(event, startAt) {
  const window = BrowserWindow.fromWebContents(event.sender)
  const { canceled, filePaths } = await dialog.showOpenDialog(window, {
    title: 'Choose a folder',
    defaultPath: typeof startAt === 'string' ? startAt : undefined,
    properties: ['openDirectory', 'createDirectory'],
  })
  return canceled ? null : (filePaths[0] ?? null)
}

app.whenReady().then(() => {
  protocol.handle('spool', serveDist)
  ipcMain.handle('pick-folder', pickFolder)
  const window = new BrowserWindow({
    title: 'spool',
    width: 1400,
    height: 900,
    autoHideMenuBar: true,
    backgroundColor: '#1f1e1c',
    icon: path.join(__dirname, 'icon.png'),
    webPreferences: {
      preload: path.join(__dirname, 'preload.cjs'),
      // The page gets the bridge of the preload script and nothing of Node.
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
    },
  })
  window.loadURL(dev ? DEV_URL : 'spool://app/')
})

app.on('window-all-closed', () => app.quit())
