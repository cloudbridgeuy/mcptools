import { toOps } from './map'

for (const file of process.argv.slice(2)) {
  const geometry = await Bun.file(file).json()
  for (const routes of ['bound', 'path'] as const) {
    const ops = toOps(geometry, { prefix: 'x', scale: 1.5, origin: { x: 0, y: 0 }, routes })
    const byOp = Object.groupBy(ops, (o) => `${o.op}${o.kind ? ':' + o.kind : ''}`)
    console.log(JSON.stringify({ file: file.split('/').pop(), routes, ops: ops.length, bytes: JSON.stringify(ops).length, byOp: Object.fromEntries(Object.entries(byOp).map(([k, v]) => [k, v!.length])) }))
  }
}
