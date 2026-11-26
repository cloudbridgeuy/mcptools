export type Point = { x: number; y: number }
export type Bounds = Point & { w: number; h: number }
export type FlowGeometry = {
  kind: 'flowchart'
  nodes: (Bounds & { id: string; text: string; shape: string })[]
  groups: (Bounds & { id: string; title: string })[]
  edges: { id: string; from: string; to: string; label: string; stroke: string; type: string; points: Point[] }[]
}
export type SequenceGeometry = {
  kind: 'sequence'
  participants: { id: string; label: string; type: string; heads: Bounds[]; lifeline: Point[] }[]
  messages: { id: string; from: string; to: string; label: string; dashed: boolean; points: Point[] }[]
  notes: (Bounds & { id: string; text: string })[]
  activations: Bounds[]
  frames: (Bounds & { id: string; title: string })[]
}
export type Geometry = FlowGeometry | SequenceGeometry
export type Op = Record<string, unknown>
export type Options = { prefix: string; scale: number; origin: Point; routes: 'bound' | 'path' }

const geoByShape: Record<string, string> = {
  circle: 'ellipse',
  doublecircle: 'ellipse',
  ellipse: 'ellipse',
  diamond: 'diamond',
  question: 'diamond',
  hexagon: 'hexagon',
  cloud: 'cloud',
}

function midpointOfLongestSegment(route: Point[]): Point {
  const segments = route.slice(1).map((end, i) => ({ start: route[i], end }))
  const length = ({ start, end }: { start: Point; end: Point }) => Math.hypot(end.x - start.x, end.y - start.y)
  const { start, end } = segments.reduce((best, next) => (length(next) > length(best) ? next : best))
  return { x: (start.x + end.x) / 2, y: (start.y + end.y) / 2 }
}

export function toOps(geometry: Geometry, { prefix, scale, origin, routes }: Options): Op[] {
  const at = (p: Point) => ({ x: Math.round(origin.x + p.x * scale), y: Math.round(origin.y + p.y * scale) })
  const box = (b: Bounds) => ({ at: at(b), w: Math.round(b.w * scale), h: Math.round(b.h * scale) })
  const dashed = (on: boolean) => (on ? { dash: 'dashed' } : {})
  const text = (value: string) => (value ? { text: value } : {})
  const id = (kind: string, key: string) => `${prefix}-${kind}-${key}`
  const shape = (shapeId: string, geo: string, b: Bounds, extra: Op = {}): Op => ({ op: 'add', kind: 'shape', geo, id: shapeId, ...box(b), size: 's', ...extra })
  const label = (shapeId: string, value: string, p: Point): Op => ({ op: 'add', kind: 'label', id: shapeId, text: value, at: at(p), size: 's' })

  if (geometry.kind === 'flowchart') {
    return [
      ...geometry.groups.flatMap((g) => [
        shape(id('g', g.id), 'rectangle', g, { dash: 'dashed', color: 'grey' }),
        label(id('gt', g.id), g.title, { x: g.x + 8, y: g.y + 4 }),
      ]),
      ...geometry.nodes.map((n) => shape(id('n', n.id), geoByShape[n.shape] ?? 'rectangle', n, text(n.text))),
      ...geometry.edges.flatMap((e): Op[] => {
        const route = e.points.filter((p, i) => i === 0 || Math.hypot(p.x - e.points[i - 1].x, p.y - e.points[i - 1].y) > 1)
        const edgeId = id('e', e.id)
        const dash = dashed(e.stroke === 'dotted')
        if (routes === 'bound' || route.length <= 2) {
          return [{ op: 'connect', id: edgeId, from: id('n', e.from), to: id('n', e.to), ...text(e.label), ...dash }]
        }
        const [elbow, tip] = route.slice(-2)
        return [
          ...(route.length > 2 ? [{ op: 'path', id: id('r', e.id), points: route.slice(0, -1).map(at), ...dash }] : []),
          { op: 'connect', id: edgeId, from: { point: at(elbow) }, to: { point: at(tip) }, ...dash },
          ...(e.label ? [label(id('et', e.id), e.label, midpointOfLongestSegment(route))] : []),
        ]
      }),
    ]
  }

  const centered = (head: Bounds, width: number): Bounds => ({ ...head, x: head.x + head.w / 2 - width / 2, w: width })
  return [
    ...geometry.frames.flatMap((f) => [
      shape(id('f', f.id), 'rectangle', f, { dash: 'dashed', color: 'grey' }),
      label(id('ft', f.id), f.title, { x: f.x + 6, y: f.y + 2 }),
    ]),
    ...geometry.participants.map((p): Op => ({ op: 'path', id: id('l', p.id), points: p.lifeline.map(at), dash: 'dashed' })),
    ...geometry.activations.map((a, i) => shape(id('a', String(i)), 'rectangle', a, { color: 'orange' })),
    ...geometry.participants.flatMap((p) =>
      p.heads.map((head, i) => shape(id('p', `${p.id}-${i}`), 'rectangle', centered(head, Math.max(head.w, 130)), { text: p.label, color: p.type === 'actor' ? 'violet' : 'blue' })),
    ),
    ...geometry.notes.map((n) => shape(id('note', n.id), 'rectangle', n, { text: n.text, color: 'yellow' })),
    ...geometry.messages.flatMap((m): Op[] => {
      if (m.from !== m.to) {
        return [{ op: 'connect', id: id('m', m.id), from: { point: at(m.points[0]) }, to: { point: at(m.points[m.points.length - 1]) }, ...text(m.label), ...dashed(m.dashed) }]
      }
      const right = Math.max(...m.points.map((p) => p.x))
      return [
        { op: 'path', id: id('m', m.id), points: m.points.map(at), ...dashed(m.dashed) },
        label(id('mt', m.id), m.label, { x: right + 4, y: m.points[0].y - 6 }),
      ]
    }),
  ]
}
