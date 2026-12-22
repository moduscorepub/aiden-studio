// The byte streams of `kitten __benchmark__`, kitty's terminal throughput benchmark
// for tools/aiden/corpora.ts: `bun tools/aiden/kitten.ts NAME`
// writes benchmark NAME to stdout without end, as the kitten sends it with its defaults: the
// alternate screen, rendering paused with synchronized output (mode 2026), and between payload
// repetitions the screen cleared and the benchmark's line written. The kitten's random bytes are
// unseeded; these come from a fixed seed, so a corpus regenerates byte for byte.

const ASCII = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ  `~!@#$%^&*()_+-=[]{}\\|;:\'",<.>/?';
const CONTROL = '\n\t';
const CHINESE =
   '旦海司有幼雞讀松鼻種比門真目怪少：扒裝虎怕您跑綠蝶黃，位香法士錯乙音造活羽詞坡村目園尺封鳥朋；法松夕點我冬停雪因科對只貓息加黃住蝶，明鴨乾春呢風乙時昔孝助？小紅女父故去。' +
   '飯躲裝個哥害共買去隻把氣年，己你校跟飛百拉！快石牙飽知唱想土人吹象毛吉每浪四又連見、欠耍外豆雞秋鼻。住步帶。' +
   '打六申幾麼：或皮又荷隻乙犬孝習秋還何氣；幾裏活打能花是入海乙山節會。種第共後陽沒喜姐三拍弟海肖，行知走亮包，他字幾，的木卜流旦乙左杯根毛。' +
   '您皮買身苦八手牛目地止哥彩第合麻讀午。原朋河乾種果「才波久住這香松」兄主衣快他玉坐要羽和亭但小山吉也吃耳怕，也爪斗斥可害朋許波怎祖葉卜。' +
   '行花兩耍許車丟學「示想百吃門高事」不耳見室九星枝買裝，枝十新央發旁品丁青給，科房火；事出出孝肉古：北裝愛升幸百東鼻到從會故北「可休笑物勿三游細斗」娘蛋占犬。我羊波雨跳風。' +
   '牛大燈兆新七馬，叫這牙後戶耳、荷北吃穿停植身玩間告或西丟再呢，他禾七愛干寺服石安：他次唱息它坐屋父見這衣發現來，苗會開條弓世者吃英定豆哭；跳風掃叫美神。' +
   '寸再了耍休壯植己，燈錯和，蝶幾欠雞定和愛，司紅後弓第樹會金拉快喝夕見往，半瓜日邊出讀雞苦歌許開；發火院爸乙；四帶亮錯鳥洋個讀。';
const MISC =
   '‘’“”‹›«»‚„ 😀😛😇😈😉😍😎😮👍👎 —–§¶†‡©®™ →⇒•·°±−×÷¼½½¾' +
   '…µ¢£€¿¡¨´¸ˆ˜ ÀÁÂÃÄÅÆÇÈÉÊË ÌÍÎÏÐÑÒÓÔÕÖØ ŒŠÙÚÛÜÝŸÞßàá âãäåæçèéêëìí' +
   'îïðñòóôõöøœš ùúûüýÿþªºαΩ∞ ū̀n̂o᷵H̨a̠b̡͓̐c̡͓̐X̡͓̐';

let seed = 42;
/** A uniform integer in 0..n (mulberry32). */
function below(n: number) {
   seed = (seed + 0x6d2b79f5) | 0;
   let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
   t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
   return Math.floor((((t ^ (t >>> 14)) >>> 0) / 2 ** 32) * n);
}

/** `n` characters drawn uniformly from `alphabet` (ASCII, so `n` bytes). */
const random = (n: number, alphabet: string) => Array.from({ length: n }, () => alphabet[below(alphabet.length)]).join('');

/** 256 Ki cells, each `a` with three combining marks, no two cells alike. */
function uniqueUnicode() {
   const marks = 0x70;
   const cells: string[] = [];
   for (let i = 0; i < 256 * 1024; i++) {
      let cell = 'a';
      for (let q = i, k = 0; k < 3; k++, q = Math.floor(q / marks)) cell += String.fromCodePoint(0x300 + (q % marks));
      cells.push(cell);
   }
   return cells.join('');
}

/** About 1 MiB of SGR, cursor movement and erase sequences between short runs of text. */
function csi() {
   const chunks: string[] = [];
   let length = 0;
   while (length < 1024 * 1024 + 17) {
      const q = below(100);
      const chunk =
         q < 10 ? random(below(72) + 1, ASCII + CONTROL)
         : q < 30 ? '\x1b[m\x1b[?1h\x1b[H'
         : q < 40 ? '\x1b[1;2;3;4:3;31m'
         : q < 50 ? '\x1b[38:5:24;48:2:125:136:147m'
         : q < 60 ? '\x1b[58;5;44;2m'
         : q < 80 ? '\x1b[m\x1b[10A\x1b[3E\x1b[2K'
         : '\x1b[39m\x1b[10`a\x1b[100b\x1b[?1l';
      chunks.push(chunk);
      length += chunk.length;
   }
   return `${chunks.join('')}\x1b[m`;
}

/**
 * A 1024×1024 RGBA image of zeros transmitted uncompressed (kitty graphics, quiet, in 128 KiB
 * base64 chunks without padding), then deleted with its data. Keys as the kitten writes them:
 * defaults (`a=t`, `f=32`, `m=0`) left out.
 */
function images() {
   const dim = 1024;
   const data = Buffer.alloc(4 * dim * dim).toString('base64').replace(/=+$/, '');
   const chunk = 128 * 1024;
   const commands: string[] = [];
   for (let at = 0; at < data.length; at += chunk) {
      const keys = ['q=2'];
      if (at + chunk < data.length) keys.push('m=1');
      if (at === 0) keys.push(`s=${dim}`, `v=${dim}`, 'i=12345');
      commands.push(`\x1b_G${keys.join(',')};${data.slice(at, at + chunk)}\x1b\\`);
   }
   commands.push(`\x1b_Ga=d,q=2,d=I,s=${dim},v=${dim},i=12345\x1b\\`);
   return commands.join('');
}

/** The kitten's benchmarks by its names: the line it shows and the payload it repeats. */
const BENCHMARKS: Record<string, { title: string; payload: () => string }> = {
   ascii: { title: 'Only ASCII chars', payload: () => random(1024 * 2048 + 13, ASCII + CONTROL) },
   unicode: { title: 'Unicode chars', payload: () => (CHINESE + MISC + CONTROL).repeat(1024) },
   unique_unicode: { title: 'Unique multi-codepoint Unicode cells', payload: uniqueUnicode },
   csi: { title: 'CSI codes with few chars', payload: csi },
   images: { title: 'Images', payload: images },
   // OSC 6 is one terminals parse and ignore.
   long_escape_codes: { title: 'Long escape codes', payload: () => `\x1b]6;${random(8024, ASCII)}\x07`.repeat(1024) },
};

const name = process.argv[2] ?? '';
const benchmark = BENCHMARKS[name];
if (!benchmark) throw new Error(`usage: bun tools/aiden/kitten.ts NAME; NAME is one of ${Object.keys(BENCHMARKS).join(', ')}`);
const title = `\x1b[m\x1b[H\x1b[2JRunning: ${benchmark.title}\r\n`;
const [pause, resume] = ['\x1b[?2026h', '\x1b[?2026l'];
// The kitten's terminal state: cursor saved, the alternate screen cleared, the cursor hidden.
const start = Buffer.from(`\x1b7\x1b[?1049h\x1b[H\x1b[2J\x1b[?25l${title}${pause}`);
const repetition = Buffer.from(benchmark.payload() + title + resume + pause);
const out = Bun.stdout.writer();
try {
   out.write(start);
   for (;;) {
      out.write(repetition);
      await out.flush();
   }
} catch (error) {
   // The reader took all it wanted (`head -c`).
   if (!(error instanceof Error && 'code' in error && error.code === 'EPIPE')) throw error;
}
