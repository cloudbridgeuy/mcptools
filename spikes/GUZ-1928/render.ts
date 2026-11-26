import { mkdtempSync, rmSync, writeFileSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

const [input, output] = process.argv.slice(2)
const mermaidJs = process.env.MERMAID_JS
if (!input || !output || !mermaidJs) throw new Error('usage: MERMAID_JS=<mermaid.min.js> bun render.ts <in.mmd> <out.json>')
const chrome = process.env.CHROME ?? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
const work = mkdtempSync(join(tmpdir(), 'guz1928-'))
const source = JSON.stringify(readFileSync(input, 'utf8')).replaceAll('<', '\\u003c')
const page = `<!doctype html><meta charset="utf-8"><body><div id="host"></div><pre id="out"></pre>
<script src="${pathToFileURL(resolve(mermaidJs))}"></script>
<script>${readFileSync(join(import.meta.dir, 'extract.js'), 'utf8')}
const emit = (v) => { document.getElementById('out').textContent = btoa(unescape(encodeURIComponent(JSON.stringify(v)))) };
extract(${source}).then(emit, (e) => emit({ error: String(e.stack || e) }));
</script>`
writeFileSync(join(work, 'page.html'), page)
const started = performance.now()
const run = Bun.spawnSync([chrome, '--headless=new', '--no-first-run', `--user-data-dir=${join(work, 'profile')}`, '--virtual-time-budget=20000', '--dump-dom', String(pathToFileURL(join(work, 'page.html')))], { timeout: 60000 })
const encoded = run.stdout.toString().match(/<pre id="out">([^<]+)<\/pre>/)?.[1]
rmSync(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 })
if (!encoded) throw new Error('no geometry in Chrome output')
const geometry = JSON.parse(Buffer.from(encoded, 'base64').toString('utf8'))
if (geometry.error) throw new Error(geometry.error)
writeFileSync(output, JSON.stringify(geometry, null, 1))
const counts = Object.fromEntries(Object.entries(geometry).filter(([, v]) => Array.isArray(v)).map(([k, v]) => [k, (v as unknown[]).length]))
console.log(JSON.stringify({ input, ms: Math.round(performance.now() - started), ...counts }))
