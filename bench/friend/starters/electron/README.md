# app

An Electron app (plain HTML, CSS and JavaScript; no framework, no bundler) with one 1280×800 window. `main.js` opens the window on `index.html`, styled by `style.css`. Geist is loaded from `fonts/` with weights 100–900 (`font-family: Geist`).

- `./shot [PATH] [MS]` renders the window and saves it, 1280×800, to `shot.png` (or PATH): as it first appears, or its frame MS milliseconds after the first (CSS animations, transitions and Web Animations are set exactly to MS; script-driven motion runs in real time).
- `bun run start` opens the window.

Electron's API: `node_modules/electron/electron.d.ts`.
