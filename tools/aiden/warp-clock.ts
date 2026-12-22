// A Bun preload that runs a process's clocks `WARP_CLOCK_RATE` times faster than real time from
// the moment it loads: `Date.now()`, `new Date()`, `Date()` and `performance.now()` all advance
// that much faster, together. Timers (`setTimeout`, `Bun.sleep`) keep real time.
//
//   BUN_OPTIONS="--preload tools/aiden/warp-clock.ts" WARP_CLOCK_RATE=20 omp …
//
// tools/aiden/timelapse-video.ts runs omp under it, so a turn its fake model streams in a minute
// reads as the half hour the real one took: thinking times, the turn's duration, tokens per
// second and the TSP recording's timestamps.
const rate = Number(process.env.WARP_CLOCK_RATE ?? '1');
if (!(rate > 0)) throw new Error(`WARP_CLOCK_RATE: expected a positive number, got ${process.env.WARP_CLOCK_RATE}`);

const NativeDate = Date;
const realNow = performance.now.bind(performance);
const origin = realNow();
const wall = NativeDate.now();
performance.now = () => origin + (realNow() - origin) * rate;
/** The warped wall clock (whole epoch ms, as `Date.now()` gives): the real one at load plus warped time since. */
const now = () => Math.floor(wall + performance.now() - origin);
globalThis.Date = new Proxy(NativeDate, {
   construct: (target, args, newTarget) => Reflect.construct(target, args.length === 0 ? [now()] : args, newTarget),
   apply: () => new NativeDate(now()).toString(),
   get: (target, key, receiver) => (key === 'now' ? now : Reflect.get(target, key, receiver)),
});
