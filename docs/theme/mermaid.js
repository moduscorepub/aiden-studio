// Renders ```mermaid fences (mdBook has no built-in support): each
// `code.language-mermaid` block is swapped for a `pre.mermaid` and drawn by
// Mermaid, loaded from the CDN only on pages that have a diagram, in the
// palette of the theme it lands in (`custom.css`).
(() => {
	const blocks = document.querySelectorAll('pre > code.language-mermaid');
	if (!blocks.length) return;
	const html = document.documentElement.classList;
	const light = html.contains('light') || html.contains('rust');
	for (const code of blocks) {
		const pre = document.createElement('pre');
		pre.className = 'mermaid';
		pre.textContent = code.textContent;
		code.parentElement.replaceWith(pre);
	}
	// Aiden panes for nodes, periwinkle rims, quiet edges (hex only: Mermaid derives shades).
	const themeVariables = {
		fontFamily: getComputedStyle(document.documentElement).fontFamily,
		fontSize: '14px',
		...(light
			? {
					darkMode: false,
					background: '#fbfbfd',
					primaryColor: '#ffffff',
					primaryTextColor: '#111216',
					primaryBorderColor: '#b7bdf4',
					lineColor: '#7c808a',
					textColor: '#3a3d45',
					clusterBkg: '#f3f4fb',
					clusterBorder: '#d3d7f7',
					titleColor: '#50545d',
					edgeLabelBackground: '#fbfbfd',
				}
			: {
					darkMode: true,
					background: '#08090d',
					primaryColor: '#151820',
					primaryTextColor: '#f5f6f8',
					primaryBorderColor: '#4a5385',
					lineColor: '#7b818e',
					textColor: '#c9cdd5',
					clusterBkg: '#0d1018',
					clusterBorder: '#2c3352',
					titleColor: '#b3b8c3',
					edgeLabelBackground: '#0b0e16',
				}),
	};
	import('https://cdn.jsdelivr.net/npm/mermaid@11/dist/mermaid.esm.min.mjs').then(({ default: mermaid }) => {
		mermaid.initialize({ startOnLoad: false, theme: 'base', themeVariables });
		mermaid.run({ querySelector: 'pre.mermaid' });
	});
})();
