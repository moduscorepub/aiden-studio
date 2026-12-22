// ui-bench renderer: builds one case's markup (../SPEC.md) with plain DOM calls, reports `ready`
// and `first_frame`, then drives the case's frames from requestAnimationFrame.

import {
   CARDS,
   FRAMES,
   GRID_COLS,
   GRID_HEAD,
   GRID_ROWS,
   ROW_HEIGHT,
   WINDOW,
   animPose,
   cardLabel,
   cents,
   fnv1a,
   grid,
   gridStep,
   list,
   listScroll,
   listTexts,
   startup,
   text,
   textWidth,
} from '../shared/data.js';

const params = new URLSearchParams(location.search);
const name = params.get('case');
const frames = params.has('frames') ? Number(params.get('frames')) : FRAMES[name];
const idleMs = Number(params.get('idleMs'));
const shot = params.has('shot');

// First contentful paint is the first frame with text in it, and every case's content has text
// while nothing before it does. Chromium queues the entry only once the compositor reports that
// frame presented, so this resolves after presentation, not after paint or commit.
const firstFrame = new Promise(resolve => {
   new PerformanceObserver((entries, observer) => {
      if (entries.getEntriesByName('first-contentful-paint').length === 0) return;
      observer.disconnect();
      resolve();
   }).observe({ type: 'paint', buffered: true });
});

// Fetch the faces while the tree is built; it is attached only once they are in, so the first
// frame already uses Geist (no invisible-text or fallback-font frame).
const fonts = Promise.all(
   (name === 'text' ? ['14px Geist', 'italic 14px Geist'] : ['14px Geist']).map(f =>
      document.fonts.load(f)
   )
);

const div = (className, content) => {
   const e = document.createElement('div');
   e.className = className;
   if (content !== undefined) e.textContent = content;
   return e;
};

function buildStartup() {
   const d = startup();
   const app = div('app');
   const body = div('body');
   const sidebar = div('sidebar');
   d.nav.forEach((label, i) => sidebar.append(div(i === 0 ? 'nav active' : 'nav', label)));
   const content = div('content');
   for (const section of d.sections) {
      content.append(div('section-title', section.title));
      for (const s of section.settings) {
         const setting = div('setting');
         const label = div('setting-text');
         label.append(div('setting-label', s.label), div('setting-desc', s.desc));
         const toggle = div(s.on ? 'toggle on' : 'toggle');
         toggle.append(div('knob'));
         setting.append(label, toggle);
         content.append(setting);
      }
   }
   body.append(sidebar, content);
   app.append(div('titlebar', d.title), body);
   return { app };
}

function listRow(r) {
   const row = div('row');
   const main = div('row-main');
   main.append(div('row-title', r.title), div('row-sub', r.sub));
   row.append(div(`avatar c${r.color}`, r.initials), main);
   if (r.badge) row.append(div('badge', r.badge));
   row.append(div('time', r.time));
   return row;
}

function rebindRow(row, r) {
   const avatar = row.firstChild;
   const main = avatar.nextSibling;
   const time = row.lastChild;
   const badge = main.nextSibling === time ? null : main.nextSibling;
   avatar.className = `avatar c${r.color}`;
   avatar.firstChild.data = r.initials;
   main.firstChild.firstChild.data = r.title;
   main.lastChild.firstChild.data = r.sub;
   if (!r.badge) badge?.remove();
   else if (badge) badge.firstChild.data = r.badge;
   else row.insertBefore(div('badge', r.badge), time);
   time.firstChild.data = r.time;
}

/** One viewport of overscan on either side. The full-height border box keeps scrollTop native. */
function virtualList(scroller, rows) {
   const buffer = Math.ceil(WINDOW.height / ROW_HEIGHT);
   const count = Math.min(rows.length, 3 * buffer);
   const items = document.createElement('div');
   items.style.height = `${rows.length * ROW_HEIGHT}px`;
   scroller.style.overflowAnchor = 'none';
   scroller.append(items);
   for (let i = 0; i < count; i++) items.append(listRow(rows[i]));

   let first = 0;
   return k => {
      const y = listScroll(k);
      scroller.scrollTop = y;
      const next = Math.min(rows.length - count, Math.max(0, Math.floor(y / ROW_HEIGHT) - buffer));
      if (next === first) return;
      // The benchmark scrolls forward. Move only outgoing rows, preserving DOM order.
      items.style.paddingTop = `${next * ROW_HEIGHT}px`;
      for (let i = Math.max(first + count, next); i < next + count; i++) {
         const row = items.firstChild;
         rebindRow(row, rows[i]);
         items.append(row);
      }
      first = next;
   };
}

function buildList() {
   const app = div('app');
   const scroller = div('list');
   app.append(scroller);
   const rows = list();
   if (name === 'list-idiomatic') {
      return { app, apply: virtualList(scroller, rows), texts: listTexts(rows) };
   }
   for (const r of rows) scroller.append(listRow(r));
   return {
      app,
      apply: k => {
         scroller.scrollTop = listScroll(k);
      },
   };
}

function buildText() {
   const app = div('app');
   const scroller = div('doc-scroll');
   const doc = div('doc');
   doc.style.width = `${textWidth(0)}px`;
   for (const section of text()) {
      doc.append(div('doc-h', section.heading));
      for (const runs of section.paragraphs) {
         const p = div('doc-p');
         for (const run of runs) {
            if (run.style === 'plain') p.append(run.text);
            else {
               const span = document.createElement('span');
               span.className = run.style;
               span.textContent = run.text;
               p.append(span);
            }
         }
         doc.append(p);
      }
   }
   scroller.append(doc);
   app.append(scroller);
   return {
      app,
      apply: k => {
         doc.style.width = `${textWidth(k)}px`;
      },
   };
}

function buildGrid() {
   const state = grid();
   const app = div('app');
   const table = div('grid');
   const head = div('grid-row grid-head');
   for (const h of GRID_HEAD) head.append(div('cell', h));
   table.append(head);
   const cells = [];
   const labels = [];
   for (let r = 0; r < GRID_ROWS; r++) {
      const row = div('grid-row');
      for (let c = 0; c < GRID_COLS; c++) {
         const cell = div('cell', cents(state.cents[r * GRID_COLS + c]));
         cells.push(cell);
         labels.push(cell.firstChild);
         row.append(cell);
      }
      table.append(row);
   }
   app.append(table);
   // A cell touched twice in one frame is written once, with its final value.
   const written = new Int32Array(cells.length).fill(-1);
   return {
      app,
      apply: k => {
         for (const i of gridStep(state, k)) {
            if (written[i] === k) continue;
            written[i] = k;
            labels[i].data = cents(state.cents[i]);
            cells[i].className = state.dirs[i] > 0 ? 'cell up' : 'cell down';
         }
      },
      // From the DOM, so it proves the cells show the final state.
      final: () => fnv1a(labels.map(t => t.data)),
   };
}

function buildAnim() {
   const app = div('app');
   const stage = div('stage');
   const cards = [];
   for (let i = 0; i < CARDS; i++) {
      const card = div(`card c${i % 8}`, cardLabel(i));
      cards.push(card);
      stage.append(card);
   }
   const pose = k => {
      for (let i = 0; i < CARDS; i++) {
         const p = animPose(i, k);
         const style = cards[i].style;
         style.transform = `translate(${p.x}px, ${p.y}px)`;
         style.opacity = String(p.opacity);
      }
   };
   pose(0);
   app.append(stage);
   return { app, apply: pose };
}

const BUILDERS = {
   startup: buildStartup,
   list: buildList,
   'list-idiomatic': buildList,
   text: buildText,
   grid: buildGrid,
   anim: buildAnim,
};

function* textNodes(root) {
   const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
   while (walker.nextNode()) yield walker.currentNode.data;
}

const ms = x => Math.round(x * 1000) / 1000;

/** Applies frames 0…frames-1, one per rAF callback, and reports `done` in the callback after. */
function run(apply, final) {
   const intervals = Array.from({ length: frames });
   let k = 0;
   let t0 = 0;
   let prev = 0;
   const tick = () => {
      const now = performance.now();
      if (k === 0) {
         t0 = now;
         bench.emit({ ev: 'start' });
      } else intervals[k - 1] = ms(now - prev);
      prev = now;
      if (k === frames) {
         const done = { ev: 'done', frames, wall_ms: ms(now - t0), intervals_ms: intervals };
         if (final) done.final = final();
         bench.emit(done);
         return;
      }
      requestAnimationFrame(tick);
      apply(k);
      k++;
   };
   requestAnimationFrame(tick);
}

const built = BUILDERS[name]();
const nodes = built.app.getElementsByTagName('*').length + 1;
const sum = fnv1a(built.texts ?? textNodes(built.app));
await fonts;
document.body.append(built.app);
bench.emit({ ev: 'ready', case: name, checksum: sum, nodes });

await firstFrame;
// The live window's device scale and content size (CSS px), for the harness to validate.
bench.emit({
   ev: 'first_frame',
   scale: window.devicePixelRatio,
   width: window.innerWidth,
   height: window.innerHeight,
});

if (shot) {
   requestAnimationFrame(() => {
      built.apply?.(0);
      requestAnimationFrame(() => requestAnimationFrame(() => bench.shot()));
   });
} else if (name === 'startup') {
   const t0 = performance.now();
   setTimeout(() => {
      bench.emit({ ev: 'done', frames: 0, wall_ms: ms(performance.now() - t0), intervals_ms: [] });
   }, idleMs);
} else run(built.apply, built.final);
