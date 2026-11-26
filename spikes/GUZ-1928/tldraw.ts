import { appendFileSync, mkdirSync, writeFileSync } from 'node:fs'
import { connect } from './mcp'
import { toOps, type Options } from './map'

const boardId = process.env.BOARD_ID
if (!boardId || boardId === 'ejDjHwTfds2RJqpR50rzo') throw new Error('set BOARD_ID to the spike board')
const [command, ...args] = process.argv.slice(2)
mkdirSync('runs', { recursive: true })
const client = await connect(['--code-mode'])

async function call(name: string, input: Record<string, unknown>) {
  const request = { boardId, ...input }
  const started = performance.now()
  const result = await client.request('tools/call', { name: 'call_tool', arguments: { name, input: request, allowWrites: name === 'tldraw_apply_ops' } })
  const ms = Math.round(performance.now() - started)
  const images = (result.content ?? []).filter((c: any) => c.type === 'image')
  const text = (result.content ?? []).filter((c: any) => c.type === 'text').map((c: any) => c.text).join('\n')
  appendFileSync('runs/calls.jsonl', JSON.stringify({ name, ms, bytes: JSON.stringify(request).length, ops: (input.ops as unknown[])?.length, isError: !!result.isError, text: text.slice(0, 4000) }) + '\n')
  return { ms, text, images, isError: !!result.isError }
}

if (command === 'apply') {
  const [file, prefix, x, y, scale, routes, size] = args
  const ops = toOps(await Bun.file(file).json(), { prefix, scale: Number(scale), origin: { x: Number(x), y: Number(y) }, routes: routes as Options['routes'] })
  const batch = Number(size ?? ops.length)
  const runId = `${prefix}-${crypto.randomUUID()}`
  for (let i = 0; i < ops.length; i += batch) {
    const reply = await call('tldraw_apply_ops', { ops: ops.slice(i, i + batch), runId, batchKey: crypto.randomUUID() })
    console.log(JSON.stringify({ from: i, ops: Math.min(batch, ops.length - i), ms: reply.ms, isError: reply.isError }))
    console.log(reply.text.slice(0, 3000))
    if (reply.isError) break
  }
} else if (command === 'call') {
  const [name, input, image] = args
  const reply = await call(name, JSON.parse(input ?? '{}'))
  console.log(JSON.stringify({ ms: reply.ms, isError: reply.isError, images: reply.images.length }))
  console.log(reply.text.slice(0, 6000))
  if (image && reply.images[0]) writeFileSync(image, Buffer.from(reply.images[0].data, 'base64'))
} else {
  throw new Error('usage: apply <geometry.json> <prefix> <x> <y> <scale> <bound|path> [batch] | call <tool> <json> [image.png]')
}
client.close()
