// The page's only way to the shell: it runs isolated from this script and from Node, and
// sees nothing but what is exposed here.

const { contextBridge, ipcRenderer } = require('electron')

contextBridge.exposeInMainWorld('spoolShell', {
  // Shows the system's folder dialog. Answers the chosen path, or null when cancelled.
  pickFolder: (startAt) => ipcRenderer.invoke('pick-folder', startAt),
})
