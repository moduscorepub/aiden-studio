import { expect, test } from 'bun:test';
import { lintStripes } from './stripes';

test('flags inset and border side stripes on cards, fields, and selected rows', () => {
	const css = `
.card {
	border-radius: 10px;
	&[data-tone='error'] {
		background: var(--bad-tint);
		box-shadow: inset 2px 0 0 var(--bad);
	}
}
.row.on {
	border-left: 2px solid var(--accent);
}
`;
	const findings = lintStripes('app/aiden-surface/styles/test.css', css);
	expect(findings.map(f => [f.kind, f.selector])).toEqual([
		['inset-stripe', ".card[data-tone='error']"],
		['border-stripe', '.row.on'],
	]);
});

test('allows square code/diff/stacktrace gutters, blockquotes, transparent placeholders, and L-corners', () => {
	const css = `
.sf-md blockquote {
	border-left: 2px solid var(--l3);
}
.sf-ln.mk {
	box-shadow: inset 2px 0 0 rgb(from var(--mk) r g b/70%);
}
.sf-dl.add > .sf-dg {
	box-shadow: inset 2px 0 0 var(--ok-ring);
}
.sf-st-ln.err {
	box-shadow: inset 2px 0 0 var(--bad);
}
.tab {
	border-left: 2px solid transparent;
}
.pixel-fold {
	border-left: 2px solid var(--t3);
	border-bottom: 2px solid var(--t3);
}
`;
	expect(lintStripes('app/aiden-surface/styles/test.css', css)).toEqual([]);
});

test('respects stripe-lint: allow opt-out comment on a declaration', () => {
	const css = `
.special {
	/* stripe-lint: allow intentional full-bleed marker */
	box-shadow: inset 2px 0 0 var(--accent);
}
`;
	expect(lintStripes('app/aiden/styles/test.css', css)).toEqual([]);
});
