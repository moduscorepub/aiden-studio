// Deterministic content and per-frame state for every ui-bench case.
//
// This file is the contract between the three implementations: the Electron app imports it,
// the harness recomputes each case's checksum from it, and `data.rs` is its byte-for-byte Rust
// port (included by the AidenKit and GPUI apps). Change both files together; a mismatch shows up
// as a checksum error in the harness.

/** Window content size in logical pixels, at device scale 1. */
export const WINDOW = Object.freeze({ width: 1280, height: 800 });

/** Every case, in the order the harness runs them. */
export const CASES = Object.freeze(['startup', 'list', 'list-idiomatic', 'text', 'grid', 'anim']);

/** Frames each animated case runs (`startup` has none: it idles, then reports). */
export const FRAMES = Object.freeze({
   startup: 0,
   list: 600,
   'list-idiomatic': 600,
   text: 360,
   grid: 600,
   anim: 600,
});

/** Avatar and card backgrounds, indexed `i % 8` (CSS classes `.c0`…`.c7`). */
export const PALETTE = Object.freeze([
   '#3b82f6',
   '#22c55e',
   '#eab308',
   '#ef4444',
   '#a855f7',
   '#06b6d4',
   '#f97316',
   '#ec4899',
]);

/** 128 words; every one starts with an ASCII letter, a few carry Latin-1 accents. */
export const WORDS = Object.freeze(
   [
      'alpha anchor apple arrow atlas autumn badge basket beacon bird blossom border bridge bright buffer cabin',
      'café canvas carbon castle cedar channel circle cloud cobalt comet copper coral cotton crystal delta desert',
      'déjà ember engine falcon façade feather fern field flame forest frame garden glacier glass granite harbor',
      'hazel horizon island ivory jalapeño jasmine kernel kettle lantern layer lemon linen lotus magnet maple marble',
      'meadow mirror motion naïve needle nickel north oasis ocean olive orbit paper pebble pepper piñata pixel',
      'planet prism quartz quiet rabbit raven résumé ribbon river rocket saddle scarlet shadow signal silver sketch',
      'socket spark spiral aiden stone summer tangle thread thunder timber tower travel tulip umbra valley velvet',
      'vessel violet walnut willow window winter wonder yarrow zenith zephyr marrow lattice compass harvest meridian cascade',
   ]
      .join(' ')
      .split(' ')
);

/** mulberry32: the only randomness any case uses. */
export class Rng {
   constructor(seed) {
      this.state = seed >>> 0;
   }

   /** Next value in [0, 2^32). */
   u32() {
      this.state = (this.state + 0x6d2b79f5) >>> 0;
      let t = this.state;
      t = Math.imul(t ^ (t >>> 15), t | 1);
      t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
      return (t ^ (t >>> 14)) >>> 0;
   }

   /** Integer in [0, n): `(u32 * n) >> 32`, exact in f64 for n < 2^21. */
   int(n) {
      return Math.floor((this.u32() * n) / 4294967296);
   }

   word() {
      return WORDS[this.int(WORDS.length)];
   }

   /** `n` words joined by single spaces. */
   words(n) {
      const out = [];
      for (let i = 0; i < n; i++) out.push(this.word());
      return out.join(' ');
   }
}

/** Uppercases the first (always ASCII) letter. */
export const cap = word => word[0].toUpperCase() + word.slice(1);

const pad2 = n => String(n).padStart(2, '0');

// ── startup: a settings page ─────────────────────────────────────────────────

export const NAV = Object.freeze([
   'General',
   'Appearance',
   'Keyboard',
   'Profiles',
   'Terminal',
   'Editor',
   'Git',
   'Agents',
   'Plugins',
   'Network',
   'Privacy',
   'About',
]);
export const SECTIONS = Object.freeze(['Window', 'Text', 'Behavior', 'Advanced']);
export const SETTINGS_PER_SECTION = 6;

export function startup() {
   const rng = new Rng(7);
   return {
      title: 'Settings',
      nav: NAV,
      sections: SECTIONS.map((title, s) => {
         const settings = [];
         for (let j = 0; j < SETTINGS_PER_SECTION; j++) {
            settings.push({
               label: `${title} option ${j + 1}`,
               desc: cap(rng.words(8)),
               on: (s * SETTINGS_PER_SECTION + j) % 3 === 0,
            });
         }
         return { title, settings };
      }),
   };
}

// ── list / list-idiomatic: 10,000 rows scrolled 120 px per frame ────────────

export const LIST_ROWS = 10_000;
export const ROW_HEIGHT = 56;
export const SCROLL_PER_FRAME = 120;
export const BADGES = Object.freeze(['new', 'urgent', 'review', 'draft', 'merged', 'stale']);

export function list() {
   const rng = new Rng(42);
   const rows = [];
   for (let i = 0; i < LIST_ROWS; i++) {
      const a = rng.word();
      const b = rng.word();
      const n = 10 + rng.int(20);
      const sub = rng.words(n);
      const hh = rng.int(24);
      const mm = rng.int(60);
      const badge = i % 3 === 0 ? BADGES[rng.int(BADGES.length)] : null;
      rows.push({
         initials: (a[0] + b[0]).toUpperCase(),
         title: `${cap(a)} ${cap(b)}`,
         sub,
         badge,
         time: `${pad2(hh)}:${pad2(mm)}`,
         color: i % 8,
      });
   }
   return rows;
}

/** Full list checksum input in display order, independent of which rows are mounted. */
export function* listTexts(rows) {
   for (const r of rows) {
      yield r.initials;
      yield r.title;
      yield r.sub;
      if (r.badge) yield r.badge;
      yield r.time;
   }
}

/** Scroll offset (px) of the list at frame k; 600 frames reach 72,000 of its 560,000 px. */
export const listScroll = k => k * SCROLL_PER_FRAME;

// ── text: ~18,000 words of styled prose reflowed to a new width every frame ──

export const TEXT_SECTIONS = 60;
export const TEXT_PARAGRAPHS = 5;

/** Sections of `{ heading, paragraphs }`; a paragraph is runs of `{ style, text }`. */
export function text() {
   const rng = new Rng(1234);
   const sections = [];
   for (let s = 0; s < TEXT_SECTIONS; s++) {
      const headingWords = 3 + rng.int(4);
      const heading = `${s + 1}. ${cap(rng.words(headingWords))}`;
      const paragraphs = [];
      for (let p = 0; p < TEXT_PARAGRAPHS; p++) {
         const n = 40 + rng.int(41);
         const runs = [];
         const plain = t => {
            if (!t) return;
            const last = runs.at(-1);
            if (last?.style === 'plain') last.text += t;
            else runs.push({ style: 'plain', text: t });
         };
         for (let j = 0; j < n; j++) {
            let word = rng.word();
            const roll = rng.int(100);
            if (j % 12 === 0) word = cap(word);
            const tail = (j % 12 === 11 || j === n - 1 ? '.' : '') + (j === n - 1 ? '' : ' ');
            const style = roll < 6 ? 'bold' : roll < 12 ? 'italic' : roll < 16 ? 'code' : 'plain';
            if (style === 'plain') plain(word + tail);
            else {
               runs.push({ style, text: word });
               plain(tail);
            }
         }
         paragraphs.push(runs);
      }
      sections.push({ heading, paragraphs });
   }
   return sections;
}

/** Document width (px) at frame k: 480 → 800 → 480 over 120 frames. */
export const textWidth = k => 480 + Math.round((320 * (1 - Math.cos((2 * Math.PI * k) / 120))) / 2);

// ── grid: 640 ticker cells, 160 updates per frame ───────────────────────────

export const GRID_ROWS = 40;
export const GRID_COLS = 16;
export const GRID_UPDATES = 160;
/** Column headers `A`…`P`. */
export const GRID_HEAD = Object.freeze(
   Array.from({ length: GRID_COLS }, (_, c) => String.fromCharCode(65 + c))
);

/** A cell's text: integer cents as `D.CC`. */
export const cents = c => `${Math.floor(c / 100)}.${pad2(c % 100)}`;

/** Initial state: `cents` per cell (row-major), `dirs` 0 (none), 1 (up, `.up`) or -1 (down, `.down`). */
export function grid() {
   const rng = new Rng(12345);
   const cells = new Uint32Array(GRID_ROWS * GRID_COLS);
   for (let i = 0; i < cells.length; i++) cells[i] = 10_000 + rng.int(90_000);
   return { cents: cells, dirs: new Int8Array(cells.length) };
}

/** Applies frame k's updates in place; returns the touched cell indices in order (may repeat). */
export function gridStep(state, k) {
   const rng = new Rng(1000 + k);
   const changed = [];
   for (let j = 0; j < GRID_UPDATES; j++) {
      const idx = rng.int(GRID_ROWS * GRID_COLS);
      const delta = rng.int(201) - 100;
      state.cents[idx] = Math.max(100, state.cents[idx] + delta);
      state.dirs[idx] = delta >= 0 ? 1 : -1;
      changed.push(idx);
   }
   return changed;
}

// ── anim: 1,000 cards on Lissajous paths ────────────────────────────────────

export const CARDS = 1000;
export const CARD_W = 72;
export const CARD_H = 44;
export const cardLabel = i => `#${i}`;

/** Card i's top-left offset (px, in the 1280×800 stage) and opacity at frame k. */
export function animPose(i, k) {
   const t = k / 60;
   return {
      x: ((WINDOW.width - CARD_W) / 2) * (1 + Math.sin(1.3 * t + i * 0.61)),
      y: ((WINDOW.height - CARD_H) / 2) * (1 + Math.sin(1.7 * t + i * 0.37)),
      opacity: 0.55 + 0.45 * Math.sin(2.1 * t + i * 0.13),
   };
}

// ── checksums ────────────────────────────────────────────────────────────────

/** Every text string a case shows, in document order. */
export function* texts(name) {
   switch (name) {
      case 'startup': {
         const d = startup();
         yield d.title;
         yield* d.nav;
         for (const s of d.sections) {
            yield s.title;
            for (const x of s.settings) {
               yield x.label;
               yield x.desc;
            }
         }
         return;
      }
      case 'list':
      case 'list-idiomatic':
         yield* listTexts(list());
         return;
      case 'text':
         for (const s of text()) {
            yield s.heading;
            for (const p of s.paragraphs) for (const r of p) yield r.text;
         }
         return;
      case 'grid':
         yield* GRID_HEAD;
         for (const c of grid().cents) yield cents(c);
         return;
      case 'anim':
         for (let i = 0; i < CARDS; i++) yield cardLabel(i);
         return;
      default:
         throw new Error(`unknown case ${name}`);
   }
}

/** FNV-1a (32-bit) over each string's UTF-8 bytes followed by `\n`, as 8 lowercase hex digits. */
export function fnv1a(strings) {
   const enc = new TextEncoder();
   let h = 0x811c9dc5;
   const eat = b => {
      h ^= b;
      h = Math.imul(h, 0x01000193) >>> 0;
   };
   for (const s of strings) {
      for (const b of enc.encode(s)) eat(b);
      eat(0x0a);
   }
   return h.toString(16).padStart(8, '0');
}

/** What an app reports as `checksum` in its `ready` event. */
export const checksum = name => fnv1a(texts(name));

/** What the grid app reports as `final` in its `done` event: every cell's text after `frames`. */
export function gridFinalChecksum(frames = FRAMES.grid) {
   const state = grid();
   for (let k = 0; k < frames; k++) gridStep(state, k);
   return fnv1a(Array.from(state.cents, cents));
}
