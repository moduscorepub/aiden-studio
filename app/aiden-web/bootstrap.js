const english = {
   connecting: 'Connecting…',
   ternFailed: 'Aiden could not start: {error}',
   ternStopped: 'Aiden stopped after an error: {error}\nReload the page to start it again.',
   stencilFailed: 'Aiden failed to start: {error}',
   gpuDisabled: 'this browser has no WebGPU, or it is turned off',
   gpuInsecure: 'WebGPU only runs on HTTPS and localhost pages, and {origin} is neither.\nServe Aiden over HTTPS (such as with `tailscale serve`) or open it at localhost.',
   openAddress: 'Open the address `aiden web serve` printed (it carries ?token=…).',
};

/** The first browser preference with a catalog, or English. */
export function chooseLanguage(preferred, catalogs) {
   for (const preference of preferred) {
      if (typeof preference !== 'string') continue;
      let locale;
      try {
         locale = new Intl.Locale(preference);
      } catch {
         continue;
      }
      const { language, script, region, baseName } = locale;
      const chinese =
         language === 'zh'
            ? (script ?? (['TW', 'HK', 'MO'].includes(region) ? 'Hant' : 'Hans'))
            : undefined;
      const candidates = [baseName, chinese && `zh-${chinese}`, language];
      if (language === 'pt') candidates.push(!region || region === 'BR' ? 'pt-BR' : 'pt-PT');
      if (language === 'no') candidates.push('nb');
      if (language === 'tl') candidates.push('fil');
      for (const candidate of candidates) {
         if (candidate && Object.hasOwn(catalogs, candidate)) return candidate;
      }
   }
   return 'en';
}

/** Loads shell copy independently of the WASM module and applies the document language. */
export async function bootstrap(preferred) {
   const catalogs = await fetch(new URL('./bootstrap.json', import.meta.url))
      .then(response => (response.ok ? response.json() : {}))
      .catch(() => ({}));
   let languages = navigator.languages ?? [navigator.language];
   if (typeof preferred === 'string' && preferred.trim().toLowerCase() !== 'auto') {
      try {
         languages = [new Intl.Locale(preferred.trim().replaceAll('_', '-')).baseName];
      } catch {
         // An unreadable saved setting is the same as following the browser.
      }
   }
   const locale = chooseLanguage(languages, catalogs);
   const root = document.documentElement;
   const rtl = /^(ar|fa|he|ur)(-|$)/.test(locale);
   root.lang = locale;
   root.dir = rtl ? 'rtl' : 'ltr';
   const isolate = value => (rtl ? `\u2068${value}\u2069` : value);
   return {
      locale,
      text: (key, values = {}) => {
         let pattern = catalogs[locale]?.[key] ?? english[key];
         if (rtl) pattern = pattern.replace(/`[^`]+`|\?token=…/g, isolate);
         return pattern.replace(/\{(\w+)\}/g, (_, name) => isolate(values[name]));
      },
   };
}
