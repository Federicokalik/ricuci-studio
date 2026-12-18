// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Golden generator for ricuci-formats (ADR 0011).
//
// Runs the pinned TypeScript converter (the oracle, ADR 0005) on the test
// corpus and writes what it reads, writes and normalizes as line-based text
// files. `cargo xtask golden` builds the oracle and calls this script; do not
// run it by hand.
//
//   node dump.mjs --build <oracle build dir> --oracle <oracle checkout>
//                 --repo <workspace root> --out <golden dir> --sha <commit>
//                 [--corpus <public corpus dir>] [--private <dir>]
//
// Public mode (no --private): copies the public TS corpus into --corpus and
// writes the golden files into --out. Private mode: reads every file of
// <dir>, writes the golden files into --out (outside the repository) and
// copies nothing.

import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { basename, extname, join, relative } from 'node:path';
import { pathToFileURL } from 'node:url';

const VERSION = 'ricuci-golden 1';

// ---------------------------------------------------------------------------
// Arguments and oracle modules
// ---------------------------------------------------------------------------

function parseArgs(argv) {
  const args = {};
  for (let i = 0; i < argv.length; i += 2) {
    const key = argv[i];
    const value = argv[i + 1];
    if (!key?.startsWith('--') || value === undefined) {
      throw new Error(`bad argument list near ${key}`);
    }
    args[key.slice(2)] = value;
  }
  for (const required of ['build', 'oracle', 'repo', 'out', 'sha']) {
    if (args[required] === undefined) throw new Error(`missing --${required}`);
  }
  return args;
}

const args = parseArgs(process.argv.slice(2));
const load = (file) => import(pathToFileURL(join(args.build, file)).href);

const core = await load('index.js');
const settings = await load('writer-settings.js');
const charts = {
  HUS_THREADS: (await load('charts/hus-threads.js')).HUS_THREADS,
  JEF_THREADS: (await load('charts/jef-threads.js')).JEF_THREADS,
  PEC_THREADS: (await load('charts/pec-threads.js')).PEC_THREADS,
  SEW_THREADS: (await load('charts/sew-threads.js')).SEW_THREADS,
  SHV_THREADS: (await load('charts/shv-threads.js')).SHV_THREADS,
};
const PEC_BLANK = (await load('charts/pec-blank.js')).PEC_BLANK;
const VIP_COLOR_TABLE = (await load('charts/vip-table.js')).VIP_COLOR_TABLE;

const { read: READABLE, write: WRITABLE } = core.supportedFormats();

// ---------------------------------------------------------------------------
// Text encoding of the golden files
// ---------------------------------------------------------------------------

const COMMAND_LETTER = {
  STITCH: 'S',
  JUMP: 'J',
  TRIM: 'T',
  COLOR_CHANGE: 'C',
  STOP: 'H',
  END: 'E',
};

/** Shortest JS form of a number; reads back to the same f64. */
function num(v) {
  if (typeof v !== 'number' || !Number.isFinite(v)) {
    throw new Error(`not a finite number: ${v}`);
  }
  return String(v);
}

/** A string field: empty when absent, `=` plus the escaped text when present. */
function field(v) {
  if (v === undefined || v === null) return '';
  const text = String(v)
    .replaceAll('\\', '\\\\')
    .replaceAll('\t', '\\t')
    .replaceAll('\n', '\\n')
    .replaceAll('\r', '\\r');
  return `=${text}`;
}

function hex6(rgb) {
  return (rgb >>> 0).toString(16).padStart(6, '0');
}

function threadLine(t) {
  return ['thread', hex6(t.rgb), field(t.catalog), field(t.description), field(t.chart)].join(
    '\t',
  );
}

/** Lines describing a pattern: hoop, threads, extents, records. */
function patternLines(p) {
  const lines = [];
  if (p.hoop !== undefined) {
    lines.push(['hoop', num(p.hoop.width), num(p.hoop.height), field(p.hoop.name)].join('\t'));
  }
  for (const t of p.threads) lines.push(threadLine(t));
  const e = p.extents ?? core.computeExtents(p.stitches);
  lines.push(['extents', num(e.minX), num(e.minY), num(e.maxX), num(e.maxY)].join('\t'));
  lines.push(`records\t${p.stitches.length}`);
  for (const s of p.stitches) {
    const letter = COMMAND_LETTER[s.command];
    if (letter === undefined) throw new Error(`unknown command ${s.command}`);
    lines.push(`${num(s.x)} ${num(s.y)} ${letter}`);
  }
  return lines;
}

function errorLine(e) {
  const kind = e?.name ?? 'Error';
  const reason = e?.reason ?? '';
  return ['result', 'error', kind, reason].join('\t').trimEnd();
}

/** FNV-1a 64-bit, as 16 hex digits. */
function fnv64(bytes) {
  let h = 0xcbf29ce484222325n;
  for (const b of bytes) {
    h ^= BigInt(b);
    h = (h * 0x100000001b3n) & 0xffffffffffffffffn;
  }
  return h.toString(16).padStart(16, '0');
}

function writeText(path, lines) {
  mkdirSync(join(path, '..'), { recursive: true });
  writeFileSync(path, `${lines.join('\n')}\n`, 'utf8');
}

function clone(p) {
  return structuredClone(p);
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/** Reads `bytes` as `format` and returns the golden lines. */
function readGolden(id, format, bytes) {
  const detected = core.detectFormat(bytes) ?? 'none';
  const head = [VERSION, `source\t${id}`, `format\t${format}`, `detect\t${detected}`];
  try {
    const pattern = core.getReader(format)(bytes);
    return { pattern, lines: [...head, 'result\tok', ...patternLines(pattern)] };
  } catch (e) {
    return { pattern: undefined, lines: [...head, errorLine(e)] };
  }
}

// ---------------------------------------------------------------------------
// Writing and normalizing
// ---------------------------------------------------------------------------

/** Writer options of a variant. The JEF date is always pinned (ADR 0011). */
const VARIANTS = {
  default: { date: '20261218120000' },
  custom: {
    date: '20261218120000',
    label: 'Ricuci-è',
    hoop: { width: 1300, height: 1800, name: '130x180' },
    trims: 'pause',
  },
};

function optionsLine(options) {
  const parts = ['options'];
  if (options.label !== undefined) parts.push(`label${field(options.label)}`);
  if (options.date !== undefined) parts.push(`date${field(options.date)}`);
  if (options.hoop !== undefined) {
    parts.push(`hoop=${options.hoop.width}x${options.hoop.height}${field(options.hoop.name)}`);
  }
  if (options.trims !== undefined) parts.push(`trims=${options.trims}`);
  return parts.join('\t');
}

/**
 * Writes `pattern` in every writable format for every variant. Returns the
 * written files that should be read back.
 */
function writeGoldens(outDir, sourceId, input, pattern, variants, readBack) {
  const written = [];
  for (const variant of variants) {
    const options = VARIANTS[variant];
    for (const format of WRITABLE) {
      const stem = `${sourceId}.${variant}.${format}`;
      const meta = [
        VERSION,
        `source\t${sourceId}`,
        `input\t${input}`,
        `variant\t${variant}`,
        `format\t${format}`,
        optionsLine(options),
      ];
      try {
        const result = core.getWriter(format)(clone(pattern), structuredClone(options));
        const bytes = result.bytes;
        writeFileSync(join(outDir, 'write', stem), bytes);
        meta.push('result\tok');
        meta.push(['warnings', ...result.warnings.map((w) => w.code)].join('\t'));
        meta.push(`bytes\t${bytes.length}\t${fnv64(bytes)}`);
        if (readBack) written.push({ id: `write/${stem}`, format, bytes });
      } catch (e) {
        meta.push(errorLine(e));
      }
      writeText(join(outDir, 'write', `${stem}.txt`), meta);
    }
  }
  return written;
}

const SETTINGS = {
  dst: settings.DST_SETTINGS,
  exp: settings.EXP_SETTINGS,
  jef: settings.JEF_SETTINGS,
  pec: settings.PEC_SETTINGS,
  vp3: settings.VP3_SETTINGS,
  xxx: settings.XXX_SETTINGS,
  hus: settings.HUS_SETTINGS,
};

function settingsLine(name, s) {
  return [
    'settings',
    name,
    `maxStitch=${s.maxStitch ?? 'inf'}`,
    `maxJump=${s.maxJump ?? 'inf'}`,
    `fullJump=${s.fullJump ?? false}`,
    `round=${s.round ?? false}`,
    `explicitTrim=${s.explicitTrim ?? false}`,
  ].join('\t');
}

function normalizeGoldens(outDir, sourceId, input, pattern) {
  for (const [name, s] of Object.entries(SETTINGS)) {
    const lines = [VERSION, `source\t${sourceId}`, `input\t${input}`, settingsLine(name, s)];
    try {
      const n = core.normalize(clone(pattern), s);
      lines.push('result\tok');
      lines.push(['warnings', ...n.warnings.map((w) => w.code)].join('\t'));
      lines.push(...patternLines({ stitches: n.stitches, threads: n.threads }));
    } catch (e) {
      lines.push(errorLine(e));
    }
    writeText(join(outDir, 'normalize', `${sourceId}.${name}.txt`), lines);
  }
}

// ---------------------------------------------------------------------------
// Tables: charts, encoder settings, hoops
// ---------------------------------------------------------------------------

function tableLines() {
  const lines = [VERSION];
  for (const [name, chart] of Object.entries(charts)) {
    lines.push(`chart\t${name}\t${chart.length}`);
    chart.forEach((t, i) => {
      if (t === null) lines.push(`${i}\tnull`);
      else lines.push(`${i}\t${threadLine(t)}`);
    });
  }
  lines.push(`bytes\tPEC_BLANK\t${PEC_BLANK.length}`);
  for (let i = 0; i < PEC_BLANK.length; i += 16) {
    lines.push(PEC_BLANK.slice(i, i + 16).map((b) => b.toString(16).padStart(2, '0')).join(' '));
  }
  lines.push(`bytes\tVIP_COLOR_TABLE\t${VIP_COLOR_TABLE.length}`);
  for (let i = 0; i < VIP_COLOR_TABLE.length; i += 16) {
    lines.push(
      VIP_COLOR_TABLE.slice(i, i + 16).map((b) => b.toString(16).padStart(2, '0')).join(' '),
    );
  }
  for (const [name, s] of Object.entries(SETTINGS)) lines.push(settingsLine(name, s));
  for (const [brand, hoops] of Object.entries(core.HOOP_CATALOG)) {
    for (const h of hoops) lines.push(['hoop', brand, h.width, h.height, field(h.name)].join('\t'));
  }
  core.JEF_HOOPS.forEach((h, code) =>
    lines.push(['jefhoop', code, h.width, h.height, field(h.name)].join('\t')),
  );
  return lines;
}

// ---------------------------------------------------------------------------
// Corpus
// ---------------------------------------------------------------------------

/** Public files copied from the oracle: [path in oracle, name in corpus]. */
function publicTsFiles(oracle) {
  const files = [];
  const goldenDir = join(oracle, 'packages', 'core', 'test', 'golden', 'formats');
  for (const name of readdirSync(goldenDir).sort()) {
    const ext = extname(name).slice(1);
    if (READABLE.includes(ext)) files.push([join(goldenDir, name), name]);
  }
  const designs = join(oracle, 'apps', 'web', 'src', 'assets', 'designs');
  for (const name of readdirSync(designs).sort()) files.push([join(designs, name), name]);
  return files;
}

/** The synthetic IR sources of the oracle's own golden files. */
function syntheticSources(oracle) {
  const dir = join(oracle, 'packages', 'core', 'test', 'golden', 'formats');
  const out = [];
  for (const name of readdirSync(dir).sort()) {
    if (!name.endsWith('.ir.json')) continue;
    const dump = JSON.parse(readFileSync(join(dir, name), 'utf8'));
    const stitches = dump.stitches.map(([x, y, command]) => ({ x, y, command }));
    const threads = dump.threads.map((t) => {
      const thread = { rgb: t.rgb };
      if (t.description !== null && t.description !== '') thread.description = t.description;
      if (t.catalog !== null && t.catalog !== '') thread.catalog = String(t.catalog);
      return thread;
    });
    out.push({
      id: `ir-${basename(name, '.ir.json')}`,
      pattern: { stitches, threads, extents: core.computeExtents(stitches) },
    });
  }
  return out;
}

function listFiles(dir) {
  return readdirSync(dir)
    .filter((name) => statSync(join(dir, name)).isFile())
    .sort();
}

// ---------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------

/** Sources written to every format: corpus id → variants. */
const WRITE_SOURCES = {
  'ts/lobster.pes': ['default'],
  'ts/octopus.dst': ['default'],
  'ts/unicorn-6x10.jef': ['default'],
  'pe11/10-rect-fill.pes': ['default'],
  'pe11/15-rect-color.pes': ['default'],
  'pe11/20-rect-line-zigzag.pes': ['default', 'custom'],
  'pe11/22-outline-bezier.pes': ['default'],
  'pe11/41-two-rects.pes': ['default'],
};
/** Sources whose written files are also read back (small ones only). */
const SMALL = (id) => !id.startsWith('ts/');

function main() {
  const out = args.out;
  rmSync(out, { recursive: true, force: true });
  for (const sub of ['read', 'write', 'normalize', 'sources']) {
    mkdirSync(join(out, sub), { recursive: true });
  }

  const corpus = []; // { id, format, bytes }
  if (args.private !== undefined) {
    // Every readable file, subfolders included.
    const walkPrivate = (dir, prefix) => {
      for (const name of readdirSync(dir).sort()) {
        const path = join(dir, name);
        if (statSync(path).isDirectory()) {
          walkPrivate(path, `${prefix}${name}/`);
          continue;
        }
        const format = extname(name).slice(1).toLowerCase();
        if (!READABLE.includes(format)) continue;
        corpus.push({ id: `private/${prefix}${name}`, format, bytes: readFileSync(path) });
      }
    };
    walkPrivate(args.private, '');
  } else {
    if (args.corpus === undefined) throw new Error('missing --corpus');
    rmSync(args.corpus, { recursive: true, force: true });
    mkdirSync(args.corpus, { recursive: true });
    for (const [from, name] of publicTsFiles(args.oracle)) {
      copyFileSync(from, join(args.corpus, name));
    }
    copyFileSync(join(args.oracle, 'LICENSE'), join(args.corpus, 'LICENSE-MIT'));
    for (const name of listFiles(args.corpus)) {
      const format = extname(name).slice(1).toLowerCase();
      if (!READABLE.includes(format)) continue;
      corpus.push({ id: `ts/${name}`, format, bytes: readFileSync(join(args.corpus, name)) });
    }
    const pe11 = join(args.repo, 'samples', 'pe11');
    for (const name of listFiles(pe11)) {
      if (extname(name).toLowerCase() !== '.pes') continue;
      corpus.push({ id: `pe11/${name}`, format: 'pes', bytes: readFileSync(join(pe11, name)) });
    }
  }

  // 1. Read every corpus file.
  const patterns = new Map();
  for (const item of corpus) {
    const { pattern, lines } = readGolden(item.id, item.format, item.bytes);
    writeText(join(out, 'read', `${item.id}.txt`), lines);
    if (pattern !== undefined) patterns.set(item.id, pattern);
  }

  // 2. Write sources: synthetic IR plus selected corpus files (all files in
  //    private mode). Every source is stored as text: it is the writer input.
  const sources = [];
  if (args.private !== undefined) {
    for (const [id, pattern] of patterns) {
      sources.push({
        id: id.replaceAll('/', '-'),
        input: `read/${id}.txt`,
        pattern,
        variants: ['default'],
        small: true,
      });
    }
  } else {
    for (const s of syntheticSources(args.oracle)) {
      sources.push({ ...s, input: `sources/${s.id}.txt`, variants: ['default', 'custom'], small: true });
    }
    for (const [id, variants] of Object.entries(WRITE_SOURCES)) {
      const pattern = patterns.get(id);
      if (pattern === undefined) throw new Error(`write source ${id} did not read`);
      sources.push({
        id: id.replace('/', '-'),
        input: `read/${id}.txt`,
        pattern,
        variants,
        small: SMALL(id),
      });
    }
  }
  const readBack = [];
  for (const s of sources) {
    // Corpus sources are their read golden; only synthetic IR needs a file.
    if (s.input.startsWith('sources/')) {
      writeText(join(out, s.input), [VERSION, `source\t${s.id}`, ...patternLines(s.pattern)]);
    }
    readBack.push(...writeGoldens(out, s.id, s.input, s.pattern, s.variants, s.small));
    if (s.small) normalizeGoldens(out, s.id, s.input, s.pattern);
  }

  // 3. Read back what the oracle wrote, for the small sources.
  for (const item of readBack) {
    const { lines } = readGolden(item.id, item.format, item.bytes);
    writeText(join(out, 'read', `${item.id}.txt`), lines);
  }

  // 4. Tables and manifest.
  writeText(join(out, 'tables.txt'), tableLines());
  const manifest = [
    VERSION,
    `oracle\tembroidery-converter-kit\t${args.sha}`,
    `node\t${process.version}`,
  ];
  const walk = (dir) => {
    for (const name of readdirSync(dir).sort()) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) walk(path);
      else if (name !== 'MANIFEST.txt') {
        const rel = relative(out, path).replaceAll('\\', '/');
        manifest.push(`file\t${rel}\t${fnv64(readFileSync(path))}`);
      }
    }
  };
  walk(out);
  writeText(join(out, 'MANIFEST.txt'), manifest);

  let total = 0;
  const sizeOf = (dir) => {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) sizeOf(path);
      else total += statSync(path).size;
    }
  };
  sizeOf(out);
  if (args.corpus !== undefined && existsSync(args.corpus)) sizeOf(args.corpus);
  console.log(
    `golden: ${corpus.length} corpus files, ${sources.length} write sources, ` +
      `${(total / 1024 / 1024).toFixed(2)} MiB`,
  );
}

main();
