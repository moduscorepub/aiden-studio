#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# ///
"""Translate new UI strings and repair broken translations in every crate's locales.

Every catalog (`{lib,app}/**/locales/*.toml`) gives each string a `[key]` table with one
`tag = "text"` line per language, English among them. Strings with no translation are
translated; existing translations go to the model with their English and are kept unless they
are wrong (garbled, wrong meaning, untranslated, corrupted, or with altered placeholders, ICU
syntax, code spans or commands). The model can ask, with its `context` tool, for the code that
uses a string and the strings around it, instead of getting that by default.

Every answer is checked before it is written: ICU arguments must match English, code spans and
`aiden …` commands must survive, and no corrupted characters may appear; failures go back to the
model once with the reason. Written values replace the exact value span in the TOML, and new
ones go into their key's table in tag order, so comments and layout stay.

A ledger (SQLite, `--state`) records each (English, translation) pair reviewed, so a rerun only
sends new strings, strings whose English or translation changed since, and ones not yet reviewed;
identical pairs across files share one cached decision. Safe to rerun after new text lands or
after an interrupted run.

    just translate --dry-run              # what a run would send, per language
    just translate                        # every language
    just translate --langs de,fr --files app/aiden/
    just translate --seed --langs ar      # mark current text as reviewed, no calls

Talks to an Anthropic Messages API (`--endpoint`, default the local proxy on :4000);
`ANTHROPIC_API_KEY` is sent when set.
"""

import argparse
import concurrent.futures as cf
import glob
import hashlib
import json
import os
import re
import sqlite3
import sys
import time
import tomllib
import urllib.error
import urllib.request
from collections import defaultdict

NAMES = {
	"ar": "Arabic", "bg": "Bulgarian", "bn": "Bengali", "cs": "Czech", "da": "Danish",
	"de": "German", "el": "Greek", "es": "Spanish", "et": "Estonian", "fa": "Persian",
	"fi": "Finnish", "fil": "Filipino", "fr": "French", "he": "Hebrew", "hi": "Hindi",
	"hr": "Croatian", "hu": "Hungarian", "id": "Indonesian", "it": "Italian", "ja": "Japanese",
	"kk": "Kazakh", "ko": "Korean", "lt": "Lithuanian", "ms": "Malay", "nb": "Norwegian Bokmål",
	"nl": "Dutch", "pl": "Polish", "pt-BR": "Brazilian Portuguese", "pt-PT": "European Portuguese",
	"ro": "Romanian", "ru": "Russian", "si": "Sinhala", "sk": "Slovak", "sr": "Serbian",
	"sv": "Swedish", "th": "Thai", "tr": "Turkish", "uk": "Ukrainian", "ur": "Urdu",
	"vi": "Vietnamese", "zh-Hans": "Simplified Chinese", "zh-Hant": "Traditional Chinese",
}

SYSTEM = (
	"You maintain the {lang} UI translation of Aiden, a terminal app (tabs, blocks, sessions, hosts, "
	"agents, Git, SQLite). Each line is `id<TAB>English<TAB>current {lang}`; an empty current is a "
	"new string to translate. Keep a current translation unless it is wrong: garbled, wrong meaning, "
	"untranslated, corrupted, or with altered {{placeholders}}, ICU plural/select syntax, `code`, "
	"commands or brand names. Don't reword acceptable translations. Keep placeholders, ICU syntax "
	"(plural branches in {lang}'s CLDR categories), `code`, commands and brand names verbatim; `\\n` "
	"is a line break. A trailing ⚠ names a problem the current translation has: fix it. Call "
	"context with the ids whose wording depends on where they appear. End with submit, listing "
	"only new and changed lines."
)

TOOLS = [
	{
		"name": "context",
		"description": "Where strings appear: the code that uses each and its neighbouring strings.",
		"input_schema": {
			"type": "object",
			"properties": {"ids": {"type": "array", "items": {"type": "integer"}}},
			"required": ["ids"],
		},
	},
	{
		"name": "submit",
		"description": "Final answer: every new line translated, plus the current lines you changed.",
		"input_schema": {
			"type": "object",
			"properties": {
				"items": {
					"type": "array",
					"items": {
						"type": "object",
						"properties": {"id": {"type": "integer"}, "tr": {"type": "string"}},
						"required": ["id", "tr"],
					},
				}
			},
			"required": ["items"],
		},
	},
]

# ---------------------------------------------------------------------------- locale files


BARE = re.compile(r"[A-Za-z0-9_-]+")
TAG_LINE = re.compile(r"[ \t]*([A-Za-z0-9_-]+)[ \t]*=[ \t]*")
BASIC = re.compile(r'"(?:[^"\\\n]|\\.)*"')


def _skip(s, i):
	while i < len(s) and s[i] in " \t":
		i += 1
	return i


def _key(s, i):
	"""A (dotted) TOML key at `i` → (parts, end)."""
	parts = []
	while True:
		i = _skip(s, i)
		if s[i] == '"':
			j = _basic_end(s, i)
			parts.append(json.loads(s[i:j]))
		elif s[i] == "'":
			j = s.index("'", i + 1) + 1
			parts.append(s[i + 1 : j - 1])
		else:
			m = BARE.match(s, i)
			parts.append(m.group())
			j = m.end()
		i = _skip(s, j)
		if i < len(s) and s[i] == ".":
			i += 1
			continue
		return parts, i


def _value_end(s, i):
	if s.startswith('"""', i):
		j = i + 3
		while True:
			k = s.index('"""', j)
			bs, m = 0, k - 1
			while s[m] == "\\":
				bs, m = bs + 1, m - 1
			if bs % 2 == 0:
				while s.startswith('"', k + 3):
					k += 1
				return k + 3
			j = k + 1
	if s[i] == '"':
		return BASIC.match(s, i).end()
	if s.startswith("'''", i):
		k = s.index("'''", i + 3)
		while s.startswith("'", k + 3):
			k += 1
		return k + 3
	if s[i] == "'":
		return s.index("'", i + 1) + 1
	j = s.find("\n", i)
	return len(s) if j == -1 else j


def _lines(text):
	"""(offset, end of line, kind, name, value start) per entry line of a catalog: kind `[` for a
	`[key]` header (name: the flattened key), `=` for a `tag = "text"` line (name: the tag). A line
	ends after its newline, or after the one ending a multi-line value."""
	i, n = 0, len(text)
	while i < n:
		j = text.find("\n", i)
		end = n if j == -1 else j + 1
		k = _skip(text, i)
		if text.startswith("[", k):
			parts, _ = _key(text, k + 1)
			yield i, end, "[", ".".join(parts), None
		elif m := TAG_LINE.match(text, i):
			v = m.end()
			if text.startswith(('"""', "'''"), v):
				j = text.find("\n", _value_end(text, v))
				end = n if j == -1 else j + 1
			yield i, end, "=", m.group(1), v
		i = end


def columns(table, path=()):
	"""A parsed catalog's strings → {flattened key: {tag: text}}: each string's last key part is
	its language tag."""
	out = {}
	for k, v in table.items():
		if isinstance(v, dict):
			for key, row in columns(v, path + (k,)).items():
				out.setdefault(key, {}).update(row)
		elif isinstance(v, str):
			out.setdefault(".".join(path), {})[k] = v
	return out


def toml_str(v):
	"""`v` as a TOML basic string."""
	out = []
	for ch in v:
		if ch == "\\":
			out.append("\\\\")
		elif ch == '"':
			out.append('\\"')
		elif ch == "\n":
			out.append("\\n")
		elif ch == "\t":
			out.append("\\t")
		elif ch == "\r":
			out.append("\\r")
		elif ord(ch) < 0x20 or ch == "\x7f":
			out.append(f"\\u{ord(ch):04x}")
		else:
			out.append(ch)
	return '"' + "".join(out) + '"'


class Catalog:
	"""One locale file: `values` ({key: {tag: text}}) and its text split at each `[key]` header, so
	an edit rewrites only the table it touches."""

	def __init__(self, fp):
		self.fp = fp
		text = open(fp, encoding="utf-8").read()
		self.values = columns(tomllib.loads(text))
		self.chunks, self.where, start = [], {}, 0
		for i, _, kind, name, _ in _lines(text):
			if kind == "[":
				self.chunks.append(text[start:i])
				self.where[name], start = len(self.chunks), i
		self.chunks.append(text[start:])
		self.order = list(self.where)
		self.dirty = False

	def set(self, key, lang, value):
		"""Writes `lang`'s `value` into `key`'s table: over its line, or as a new line before the
		first tag sorting after it (English stays first)."""
		n = self.where[key]
		chunk = self.chunks[n]
		lines = list(_lines(chunk))
		entries = [(name, i, end, v) for i, end, kind, name, v in lines if kind == "="]
		hit = next((e for e in entries if e[0] == lang), None)
		if hit:
			v = hit[3]
			chunk = chunk[:v] + toml_str(value) + chunk[_value_end(chunk, v) :]
		else:
			at = next((i for name, i, _, _ in entries if name != "en" and name > lang), None)
			if at is None:
				at = entries[-1][2] if entries else lines[0][1]
			line = f"{lang} = {toml_str(value)}"
			if chunk[:at].endswith("\n"):
				line += "\n"
			else:
				line = "\n" + line
			chunk = chunk[:at] + line + chunk[at:]
		written = columns(tomllib.loads(chunk)).get(key, {}).get(lang)
		if written != value:
			raise ValueError(f"{self.fp} {key}: wrote {written!r} for {lang}, wanted {value!r}")
		self.chunks[n] = chunk
		self.values.setdefault(key, {})[lang] = value
		self.dirty = True

	def save(self):
		if self.dirty:
			open(self.fp, "w", encoding="utf-8").write("".join(self.chunks))
			self.dirty = False

	def context(self, key, lang):
		code = "(not found)"
		for p, text in _crate_sources(_crate(self.fp)):
			k = text.find(f'"{key}"')
			if k != -1:
				lines = text.split("\n")
				n = text.count("\n", 0, k)
				code = f"{p}:{n + 1}\n" + "\n".join(l.strip()[:160] for l in lines[max(0, n - 3) : n + 3])
				break
		parent = key.rpartition(".")[0]
		peers = [k for k in self.order if k.rpartition(".")[0] == parent]
		i = peers.index(key)
		near = [f"{k}: {self.values[k].get('en', '')!r} → {self.values[k].get(lang, '')!r}" for k in peers[max(0, i - 4) : i + 5] if k != key]
		out = f"key {key} in {self.fp}\ncode: {code}\nneighbours:\n" + "\n".join(near)
		if "›" in self.values[key]["en"] and os.path.exists(PREFS):
			pages = {k.removeprefix("prefs.pages."): row.get(lang) for k, row in catalog(PREFS).values.items() if k.startswith("prefs.pages.")}
			out += "\nSettings page titles: " + ", ".join(f"{k[:-6]}={v}" for k, v in pages.items() if k.endswith("_title") and v)
		return out


PREFS = "app/aiden/locales/prefs.toml"
_catalogs = {}


def catalog(fp):
	"""The one `Catalog` of `fp`, so edits and context reads share it."""
	if fp not in _catalogs:
		_catalogs[fp] = Catalog(fp)
	return _catalogs[fp]


# ---------------------------------------------------------------------------- checks


class IcuError(Exception):
	pass


def icu_args(s):
	"""Arguments of a aiden_i18n message → {name: kind}, as `lib/i18n/src/format.rs` records
	them: `any`, `number`, `plural`, `selectordinal` or `select` (`{{`/`}}` are literal braces).

	Raises IcuError on syntax aiden_i18n rejects, including incompatible uses of one argument."""
	args = {}

	def record(name, kind):
		old = args.get(name)
		if old is None or old == kind:
			args[name] = kind
		elif "any" in (old, kind):
			args[name] = kind if old == "any" else old
		elif {old, kind} <= {"number", "plural", "selectordinal"}:
			args[name] = "plural" if "plural" in (old, kind) else "selectordinal"
		else:
			raise IcuError(f"incompatible uses of {name}")

	def message(i, depth):
		escaped = 0
		while i < len(s):
			if s.startswith("{{", i):
				escaped, i = escaped + 1, i + 2
				continue
			if (depth == 0 or escaped) and s.startswith("}}", i):
				escaped, i = max(0, escaped - 1), i + 2
				continue
			if s[i] == "{":
				i = argument(i + 1)
				continue
			if s[i] == "}":
				if depth == 0:
					raise IcuError("unbalanced }")
				return i
			i += 1
		if depth:
			raise IcuError("unclosed {")
		return i

	def argument(i):
		m = re.compile(r"\s*([A-Za-z_]\w*)\s*").match(s, i)
		if not m:
			raise IcuError("bad argument")
		name, i = m.group(1), m.end()
		if i < len(s) and s[i] == "}":
			record(name, "any")
			return i + 1
		if i >= len(s) or s[i] != ",":
			raise IcuError("expected , or }")
		m2 = re.compile(r",\s*([^{},]*?)\s*(?=[{},])").match(s, i)
		kind = m2.group(1) if m2 else ""
		if kind not in ("number", "plural", "selectordinal", "select"):
			raise IcuError(f"unknown argument type {kind!r}")
		record(name, kind)
		i = m2.end()
		if kind == "number":
			m3 = re.compile(r",\s*([^{},]*?)\s*(?=})").match(s, i)
			if m3:
				if m3.group(1) not in ("integer", "percent", "bytes"):
					raise IcuError(f"unknown number style {m3.group(1)!r}")
				i = m3.end()
			if i >= len(s) or s[i] != "}":
				raise IcuError("unclosed number argument")
			return i + 1
		if i < len(s) and s[i] == ",":
			i += 1
		while True:
			i = re.compile(r"\s*(offset:\s*\d+\s*)?").match(s, i).end()
			if i < len(s) and s[i] == "}":
				return i + 1
			m4 = re.compile(r"(=\d+|[\w-]+)\s*\{").match(s, i)
			if not m4:
				raise IcuError("bad branch")
			i = message(m4.end(), 1) + 1

	message(0, 0)
	return args


def _kinds(args):
	return ", ".join(f"{name}: {kind}" for name, kind in sorted(args.items()))


CORRUPT = re.compile(r"Ã[\u00a0-\u00bf]|â€|Â[\u00a0-\u00bf\s]|\ufffd|\u25a1")


def problem(en, value):
	"""Why `value` can't stand for English `en`, or None."""
	if not value.strip() and en.strip():
		return "empty"
	try:
		got = icu_args(value)
	except IcuError as err:
		return f"ICU syntax: {err}"
	try:
		want = icu_args(en)
	except IcuError:
		want = got
	if got != want:
		return f"arguments ({_kinds(got)}) must be ({_kinds(want)})"
	if CORRUPT.search(value):
		return "corrupted characters"
	for code in re.findall(r"`([^`]+)`", en):
		if code not in value:
			return f"code span `{code}` must stay verbatim"
	for cmd in re.findall(r"`(aiden [a-z][\w-]*)", en):
		if cmd not in value:
			return f"command `{cmd}` must stay verbatim"
	return None


# ---------------------------------------------------------------------------- context tool

_sources = {}


def _crate_sources(crate):
	if crate not in _sources:
		files = []
		for p in glob.glob(f"{crate}/**/*.rs", recursive=True):
			try:
				files.append((p, open(p, encoding="utf-8").read()))
			except (OSError, UnicodeDecodeError):
				pass
		_sources[crate] = files
	return _sources[crate]


def _crate(fp):
	m = re.match(r"((?:lib|app)/[^/]+)", fp)
	return m.group(1) if m else os.path.dirname(fp)


# ---------------------------------------------------------------------------- model


def post(args, body):
	headers = {"content-type": "application/json", "anthropic-version": "2023-06-01"}
	if os.environ.get("ANTHROPIC_API_KEY"):
		headers["x-api-key"] = os.environ["ANTHROPIC_API_KEY"]
	data = json.dumps(body).encode()
	for attempt in range(5):
		try:
			req = urllib.request.Request(args.endpoint, data=data, headers=headers)
			with urllib.request.urlopen(req, timeout=600) as r:
				return json.load(r)
		except urllib.error.HTTPError as err:
			if err.code not in (408, 429, 500, 502, 503, 504, 529) or attempt == 4:
				raise RuntimeError(f"HTTP {err.code}: {err.read()[:300]!r}") from err
		except (urllib.error.URLError, TimeoutError, ConnectionError):
			if attempt == 4:
				raise
		time.sleep(2 ** attempt * 3)
	raise RuntimeError("unreachable")


def esc(s):
	return s.replace("\t", " ").replace("\n", "\\n")


def ask(args, lang, batch):
	"""One batch through the model → {index: new value}. `batch` items: (en, current, catalog, path).

	Raises RuntimeError when the model never submits, so the batch stays pending."""
	def line(i, en, cur):
		why = cur and problem(en, cur)
		return f"{i}\t{esc(en)}\t{esc(cur)}" + (f"\t⚠ {why}" if why else "")

	msgs = [{"role": "user", "content": "\n".join(line(i, en, cur) for i, (en, cur, _, _) in enumerate(batch))}]
	system = SYSTEM.format(lang=NAMES.get(lang, lang))
	answer, retried = {}, False
	for _ in range(6):
		res = post(args, {"model": args.model, "max_tokens": 16000, "system": system, "tools": TOOLS, "tool_choice": {"type": "any"}, "messages": msgs})
		uses = [b for b in res.get("content", []) if b.get("type") == "tool_use"]
		if not uses:
			break
		msgs.append({"role": "assistant", "content": res["content"]})
		results, done = [], False
		for use in uses:
			if use["name"] == "context":
				ids = [i for i in use["input"].get("ids", []) if isinstance(i, int) and 0 <= i < len(batch)]
				text = "\n\n".join(f"{i}: {batch[i][2].context(batch[i][3], lang)}" for i in ids) or "no such ids"
				results.append({"type": "tool_result", "tool_use_id": use["id"], "content": text})
			elif use["name"] == "submit":
				errors = []
				for item in use["input"].get("items", []):
					i, value = item.get("id"), item.get("tr")
					if not isinstance(i, int) or not 0 <= i < len(batch) or not isinstance(value, str):
						continue
					en, cur, _, _ = batch[i]
					if "\n" in en or "\\n" not in en:
						value = value.replace("\\n", "\n")
					if value == cur:
						continue
					why = problem(en, value)
					if why:
						errors.append(f"{i}: {why}")
					else:
						answer[i] = value
				if errors and not retried:
					retried = True
					results.append({"type": "tool_result", "tool_use_id": use["id"], "is_error": True, "content": "Rejected, fix and submit these again:\n" + "\n".join(errors)})
				else:
					done = True
					results.append({"type": "tool_result", "tool_use_id": use["id"], "content": "ok"})
		if done:
			return answer
		msgs.append({"role": "user", "content": results})
	raise RuntimeError("the model did not submit")


# ---------------------------------------------------------------------------- ledger


def digest(*parts):
	return hashlib.sha1("\0".join(parts).encode()).hexdigest()[:20]


def open_state(path):
	os.makedirs(os.path.dirname(path), exist_ok=True)
	db = sqlite3.connect(path)
	db.executescript(
		"""
		CREATE TABLE IF NOT EXISTS reviewed (lang TEXT, file TEXT, key TEXT, en TEXT, tr TEXT, PRIMARY KEY (lang, file, key));
		CREATE TABLE IF NOT EXISTS decided (lang TEXT, en TEXT, cur TEXT, out TEXT, PRIMARY KEY (lang, en, cur));
		"""
	)
	return db


# ---------------------------------------------------------------------------- run


def main():
	ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
	ap.add_argument("--langs", help="comma-separated languages (default: all)")
	ap.add_argument("--files", default="", help="only catalogs whose path contains this")
	ap.add_argument("--model", default="claude-sonnet-5-5")
	ap.add_argument("--endpoint", default="http://localhost:4000/v1/messages")
	ap.add_argument("--jobs", type=int, default=24, help="batches in flight")
	ap.add_argument("--batch", type=int, default=60, help="strings per request")
	ap.add_argument("--state", default=os.path.expanduser("~/.cache/aiden-i18n/state.sqlite"))
	ap.add_argument("--dry-run", action="store_true", help="count what would be sent; no calls")
	ap.add_argument("--seed", action="store_true", help="record current translations as reviewed; no calls")
	args = ap.parse_args()
	os.chdir(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
	everything = [catalog(fp) for fp in sorted(fp for top in ("lib", "app") for fp in glob.glob(f"{top}/**/locales/*.toml", recursive=True))]
	cats = [cat for cat in everything if args.files in cat.fp]
	# Every language some catalog translates, English aside.
	langs = args.langs.split(",") if args.langs else sorted({tag for cat in everything for row in cat.values.values() for tag in row} - {"en"})
	db = open_state(args.state)

	# Pending strings per language, deduplicated by (English, current).
	work = {}
	for lang in langs:
		seen = {(f, k): (e, t) for f, k, e, t in db.execute("SELECT file, key, en, tr FROM reviewed WHERE lang = ?", (lang,))}
		groups = defaultdict(list)
		for cat in cats:
			for key in cat.order:
				row = cat.values.get(key, {})
				en = row.get("en")
				if en is None:
					continue
				cur = row.get(lang, "")
				# A translation that fails the checks is never taken as reviewed.
				if cur and seen.get((cat.fp, key)) == (digest(en), digest(cur)) and not problem(en, cur):
					continue
				groups[(en, cur)].append((cat, key))
		work[lang] = groups
	total = sum(len(g) for g in work.values())
	for lang, groups in work.items():
		new = sum(1 for (_, cur) in groups if not cur)
		print(f"{lang}: {len(groups)} to send ({new} new, {len(groups) - new} to review)")
	print(f"total: {total} unique strings")
	if args.dry_run or not total:
		return

	def record(lang, cat, key, en, value):
		db.execute("INSERT OR REPLACE INTO reviewed VALUES (?, ?, ?, ?, ?)", (lang, cat.fp, key, digest(en), digest(value)))

	if args.seed:
		for lang, groups in work.items():
			for (en, cur), where in groups.items():
				for cat, key in where:
					if cur:
						record(lang, cat, key, en, cur)
		db.commit()
		print("seeded")
		return

	# Cached decisions first; the rest go to the model in batches.
	stats = defaultdict(lambda: defaultdict(int))
	log = open(os.path.join(os.path.dirname(args.state), "changes.jsonl"), "a", encoding="utf-8")

	def settle(lang, en, cur, where, value):
		"""Applies one decision (`value` None: keep) to every place the pair occurs."""
		if value is not None:
			for cat, key in where:
				cat.set(key, lang, value)
				log.write(json.dumps({"lang": lang, "file": cat.fp, "key": key, "en": en, "before": cur, "after": value}, ensure_ascii=False) + "\n")
			stats[lang]["translated" if not cur else "fixed"] += len(where)
		else:
			stats[lang]["kept"] += len(where)
		for cat, key in where:
			record(lang, cat, key, en, value if value is not None else cur)

	batches = []
	for lang, groups in work.items():
		pending = []
		for (en, cur), where in groups.items():
			row = db.execute("SELECT out FROM decided WHERE lang = ? AND en = ? AND cur = ?", (lang, digest(en), digest(cur))).fetchone()
			if row is None or (row[0] is None and (not cur or problem(en, cur))) or (row[0] is not None and problem(en, row[0])):
				pending.append((en, cur, where))
			else:
				settle(lang, en, cur, where, row[0])
		for i in range(0, len(pending), args.batch):
			batches.append((lang, pending[i : i + args.batch]))

	def save():
		"""Writes edited catalogs, then the ledger that assumes them."""
		for cat in cats:
			cat.save()
		db.commit()

	save()
	print(f"{len(batches)} requests")

	done = 0
	with cf.ThreadPoolExecutor(args.jobs) as pool:
		futures = {pool.submit(ask, args, lang, [(en, cur, where[0][0], where[0][1]) for en, cur, where in b]): (lang, b) for lang, b in batches}
		for fut in cf.as_completed(futures):
			lang, b = futures[fut]
			done += 1
			try:
				answer = fut.result()
			except Exception as err:  # noqa: BLE001 - one failed request must not end the run
				stats[lang]["failed"] += len(b)
				print(f"[{done}/{len(batches)}] {lang}: request failed: {err}", file=sys.stderr)
				continue
			for i, (en, cur, where) in enumerate(b):
				value = answer.get(i)
				if value is None and not cur:
					stats[lang]["untranslated"] += 1
					continue
				settle(lang, en, cur, where, value)
				db.execute("INSERT OR REPLACE INTO decided VALUES (?, ?, ?, ?)", (lang, digest(en), digest(cur), value))
			save()
			log.flush()
			s = stats[lang]
			print(f"[{done}/{len(batches)}] {lang}: +{s['translated']} new, {s['fixed']} fixed, {s['kept']} kept", file=sys.stderr)

	for lang in langs:
		s = stats[lang]
		if s:
			print(f"{lang}: {s['translated']} translated, {s['fixed']} fixed, {s['kept']} kept, {s['untranslated']} left untranslated, {s['failed']} failed")


if __name__ == "__main__":
	main()
