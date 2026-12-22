// Exposes the two IPC calls the renderer needs; everything else stays behind context isolation.
'use strict';

const { contextBridge, ipcRenderer } = require('electron');

contextBridge.exposeInMainWorld('bench', {
   /** Sends one protocol event to the main process, which prints it on stdout. */
   emit: ev => ipcRenderer.send('ev', ev),
   /** Asks the main process to capture the page to `--shot` and exit. */
   shot: () => ipcRenderer.invoke('shot'),
});
