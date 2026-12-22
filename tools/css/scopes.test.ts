import { expect, test } from 'bun:test';
import { appFiles, collisions } from './scopes';

const sheet = (owner: string, text: string) => ({
	file: `${owner.startsWith('aiden') ? 'app' : 'lib'}/${owner}/styles/test.css`,
	text,
});

test('Aiden app filter includes its installed stylesheet packs, not other apps', () => {
	const packs = [
		'aiden',
		'theme-geist',
		'kit',
		'surface',
		'termview',
		'markdown-view',
		'editor',
	];
	const included = packs.map(pack => `lib/${pack}/styles/example.css`);
	const files = [...included, 'app/aiden-app/styles/example.css', 'app/reel/styles/example.css'];
	expect(appFiles(files, 'aiden')).toEqual(included);
	expect(appFiles(files, undefined)).toEqual(files);
	expect(() => appFiles(files, 'unknown')).toThrow('Unknown app');
});

test("reports a bare class used by another crate's scoped selector", () => {
	const findings = collisions([
		sheet('aiden', `.sq-bar, .other { color: red; }`),
		sheet('surface', `.sf-picker { &.sq-bar, &.other { color: blue; } }`),
	]);
	expect(findings.map(f => f.className).sort()).toEqual(['other', 'sq-bar']);
	expect(findings[0].bare.file).toBe('app/aiden/styles/test.css');
	expect(findings[0].other.selector).toContain('.sf-picker');
});

test('finds sqlite toolbar and picker scope-bar collision before scoping', () => {
	const findings = collisions([
		sheet('aiden', `.sq-bar { display: flex }`),
		sheet('surface', `.sf-picker.sq-bar :is(.pk-head, .pk-scopes) { display: none }`),
	]);
	expect(findings.some(f => f.className === 'sq-bar')).toBe(true);
});

test('finds park and picker icon collision before scoping', () => {
	const findings = collisions([
		sheet('aiden', `.pk-ic { width: 20px }`),
		sheet('surface', `.pk-ic { width: 16px }`),
	]);
	expect(findings.some(f => f.className === 'pk-ic')).toBe(true);
});

test('distinguishes components in the same crate', () => {
	const findings = collisions([
		{ file: 'app/aiden/styles/park.css', text: '.pk-ic { color: red }' },
		{ file: 'app/aiden/styles/picker.css', text: '.pk-ic { color: blue }' },
	]);
	expect(findings.some(f => f.className === 'pk-ic')).toBe(true);
});

test('nested and conditional rules retain their parent scope', () => {
	const findings = collisions([
		sheet('aiden', `.aiden { @media (min-width: 1px) { & .sq-bar { color: red; } } }`),
		sheet('surface', `.sf-picker.sq-bar { color: blue; }`),
	]);
	expect(findings).toEqual([]);
});

test('does not mistake scoped descendant overrides for competing definitions', () => {
	expect(
		collisions([
			sheet('surface', `.pk-ic { color: blue; }`),
			sheet('aiden', `.pk-c .pk-ic { color: red; }`),
		])
	).toEqual([]);
});

test('ignores class names in negative selectors and attribute strings', () => {
	const findings = collisions([
		sheet('aiden', `.sq-bar { color: red; }`),
		sheet('surface', `.picker:not(.sq-bar), [data-name=".sq-bar"] { color: blue; }`),
	]);
	expect(findings).toEqual([]);
});
