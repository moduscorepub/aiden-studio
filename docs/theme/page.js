// Page chrome the stock mdBook theme lacks, read from what each page already carries
// (styled by `custom.css`, `.tn-*`):
// - "Copy page" and ".md" in the menu bar, from the `text/markdown` alternate link
//   `head.hbs` writes on chapters (the print and 404 pages have none, so no actions);
// - the sidebar part a chapter sits in, as a kicker over its title;
// - the neighboring chapters' titles on the pager cards under the page;
// - printing in the light palette, whatever theme is on screen, with every figure downloaded.
(() => {
	const svg = (cls, body) =>
		`<svg class="${cls}" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;
	// House icons (Aiden's icon set).
	const COPY = svg(
		'tn-i-copy',
		'<rect x="5.25" y="5.25" width="8.5" height="8.5" rx="1.5"/><path d="M10.75 5.25v-1.5a1.5 1.5 0 0 0-1.5-1.5h-5.5a1.5 1.5 0 0 0-1.5 1.5v5.5a1.5 1.5 0 0 0 1.5 1.5h1.5"/>'
	);
	const CHECK = svg('tn-i-check', '<path d="m3.5 8.5 3 3 6-7"/>');
	const MARKDOWN = svg(
		'tn-i-md',
		'<rect x="1.75" y="3.75" width="12.5" height="8.5" rx="1.75"/><path d="M4.25 9.75v-3.5l1.5 1.75 1.5-1.75v3.5M10.75 6.25v3.5M9.25 8.25l1.5 1.5 1.5-1.5"/>'
	);

	const sidebar = document.getElementById('mdbook-sidebar');

	pageActions();
	kicker();
	pager();
	printing();

	function pageActions() {
		const alt = document.querySelector('link[rel="alternate"][type="text/markdown"]');
		const bar = document.querySelector('#mdbook-menu-bar .right-buttons');
		if (!alt || !bar) return;

		const group = document.createElement('div');
		group.className = 'tn-actions';
		group.innerHTML =
			`<button type="button" class="tn-action" title="Copy this page as Markdown">${COPY}${CHECK}` +
			'<span class="tn-action-label" aria-live="polite">Copy page</span></button>' +
			`<a class="tn-action" title="View this page as Markdown" aria-label="View page as Markdown">${MARKDOWN}` +
			'<span class="tn-action-label tn-action-md">.md</span></a>';
		const [copy, view] = group.children;
		const label = copy.querySelector('.tn-action-label');
		view.href = alt.href;
		bar.prepend(group);

		// Fetched once, on first hover or click; a failed fetch is retried on the next click.
		let markdown;
		const load = () =>
			(markdown ??= fetch(alt.href)
				.then(res => {
					if (!res.ok) throw new Error(`${alt.href}: ${res.status} ${res.statusText}`);
					return res.text();
				})
				.catch(err => {
					markdown = undefined;
					throw err;
				}));
		copy.addEventListener('pointerenter', () => load().catch(() => {}), { once: true });

		let reset;
		const show = (state, text) => {
			clearTimeout(reset);
			copy.dataset.state = state;
			label.textContent = text;
			reset = setTimeout(() => {
				delete copy.dataset.state;
				label.textContent = 'Copy page';
			}, 1800);
		};

		copy.addEventListener('click', async () => {
			try {
				// Handing the clipboard a pending item keeps Safari's user activation alive
				// across the fetch; `writeText` after an await would be refused there.
				if (typeof ClipboardItem === 'function') {
					const blob = load().then(text => new Blob([text], { type: 'text/plain' }));
					await navigator.clipboard.write([new ClipboardItem({ 'text/plain': blob })]);
				} else {
					await navigator.clipboard.writeText(await load());
				}
				show('done', 'Copied');
			} catch (err) {
				console.error('Copy page failed:', err);
				show('fail', 'Copy failed');
			}
		});
	}

	function kicker() {
		const title = document.querySelector('#mdbook-content main > h1:first-child');
		let item = sidebar?.querySelector('a.active')?.closest('ol.chapter > li');
		while (item && !item.classList.contains('part-title')) item = item.previousElementSibling;
		const part = item?.textContent.trim();
		if (!title || !part || part === title.textContent.trim()) return;

		const p = document.createElement('p');
		p.className = 'tn-kicker';
		p.textContent = part;
		title.before(p);
	}

	function pager() {
		const chapters = sidebar ? [...sidebar.querySelectorAll('ol.chapter a[href]')] : [];
		for (const link of document.querySelectorAll('.nav-wrapper .mobile-nav-chapters')) {
			const dir = document.createElement('span');
			dir.className = 'tn-pager-dir';
			dir.textContent = link.relList.contains('prev') ? 'Previous' : 'Next';
			link.replaceChildren(dir);

			const chapter = chapters.find(a => a.href === link.href);
			if (!chapter) continue;
			const name = document.createElement('span');
			name.className = 'tn-pager-title';
			name.textContent = chapter.textContent.trim();
			link.append(name);
			// The card's text names it now ("Next Blocks"), not "Next chapter".
			link.removeAttribute('aria-label');
			link.removeAttribute('title');
		}
	}

	function printing() {
		const html = document.documentElement.classList;
		let dark;
		addEventListener('beforeprint', () => {
			loadFigures();
			dark = ['navy', 'coal', 'ayu'].find(theme => html.contains(theme));
			if (dark) html.replace(dark, 'light');
		});
		addEventListener('afterprint', () => {
			if (dark) html.replace('light', dark);
			dark = undefined;
		});

		// Figures load lazily (`custom.css`), and the browser lays the page out for paper right after
		// `beforeprint`, before a download started there lands. So the print page (which prints on
		// `load`, and `load` waits for downloads already started) and ⌘P / Ctrl+P fetch them first;
		// a print from the browser's menu can't be held, so only the next one has them.
		if (location.pathname.endsWith('/print.html')) loadFigures();
		const mac = /Mac|iPhone|iPad/.test(navigator.platform);
		addEventListener('keydown', e => {
			if (!(mac ? e.metaKey : e.ctrlKey) || e.altKey || e.shiftKey) return;
			if (e.key.toLowerCase() !== 'p') return;
			const pending = loadFigures();
			if (!pending.length) return;
			e.preventDefault();
			Promise.all(pending).then(() => print());
		});
	}

	// Starts every figure's download; one promise per image not loaded yet, settled once it is.
	function loadFigures() {
		const pending = [];
		for (const img of document.querySelectorAll('.tn-figure img')) {
			img.loading = 'eager';
			if (!img.complete) pending.push(img.decode().catch(() => {}));
		}
		return pending;
	}
})();
