// The main process: one 1280×800 window showing index.html.
// `--shot PATH` renders the page offscreen instead (sRGB, scale 1), saves it as a 1280×800 PNG and
// exits; with `--at MS`, the frame MS milliseconds after the page's first frame.
const { app, BrowserWindow } = require('electron');
const fs = require('node:fs');
const path = require('node:path');

const flag = name => {
	const at = process.argv.indexOf(name);
	return at < 0 ? null : (process.argv[at + 1] ?? '');
};
const shot = flag('--shot') === null ? null : path.resolve(flag('--shot') || 'shot.png');
const frameAt = flag('--at') === null ? null : Number(flag('--at'));

// Runs in the page: lets MS pass from its first paint, then sets every CSS animation, transition
// and Web Animation to its state MS into the page and draws that. Animations already running at
// the first frame are taken to start at 0 (Chromium starts one style update's animations up to a
// few frames apart: compositor ones wait for the compositor); ones script started later keep
// their offset. Each is committed to inline style and cancelled, since a paused compositor
// animation can keep showing its last frame. Script-driven motion is caught as it runs.
const SEEK = `(async ms => {
	const frame = () => new Promise(done => requestAnimationFrame(done));
	await document.fonts.ready;
	await frame();
	const initial = new Set(document.getAnimations());
	const zero = performance.getEntriesByType('paint')[0]?.startTime ?? 0;
	while (document.timeline.currentTime < zero + ms) await frame();
	const running = document.getAnimations();
	for (const a of running) {
		const offset = initial.has(a) ? 0 : Math.max(0, (a.startTime ?? document.timeline.currentTime) - zero);
		a.pause();
		a.currentTime = ms - offset;
	}
	for (const a of running) {
		try {
			a.commitStyles();
		} catch {
			continue; // not rendered (display: none): nothing to show
		}
		a.cancel();
	}
	await frame();
	await frame();
})`;

process.env.ELECTRON_DISABLE_SECURITY_WARNINGS = 'true';
app.commandLine.appendSwitch('force-device-scale-factor', '1');
app.commandLine.appendSwitch('force-color-profile', 'srgb');
app.commandLine.appendSwitch('log-level', '3');

function fail(err) {
	process.stderr.write(`${err?.stack ?? err}\n`);
	app.exit(1);
}

async function open() {
	if (shot && process.platform === 'darwin') app.setActivationPolicy('accessory');
	const win = new BrowserWindow({
		width: 1280,
		height: 800,
		useContentSize: true,
		resizable: false,
		show: !shot,
		webPreferences: { offscreen: !!shot },
	});
	win.webContents.on('console-message', event => {
		if (event.level === 'warning' || event.level === 'error') {
			process.stderr.write(`${event.level}: ${event.message} (${event.sourceId}:${event.lineNumber})\n`);
		}
	});
	await win.loadFile(path.join(__dirname, 'index.html'));
	if (!shot) return;
	if (frameAt === null) {
		// Fonts loaded and two frames drawn: the page as it first appears.
		await win.webContents.executeJavaScript(
			'document.fonts.ready.then(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))))',
		);
	} else {
		if (!(frameAt >= 0)) throw new Error(`--at takes milliseconds, got ${flag('--at')}`);
		await win.webContents.executeJavaScript(`${SEEK}(${frameAt})`);
	}
	const image = await win.webContents.capturePage();
	fs.writeFileSync(shot, image.toPNG());
	app.exit(0);
}

app.whenReady().then(open).catch(fail);
app.on('window-all-closed', () => app.quit());
