async function extract(source) {
  mermaid.initialize({ startOnLoad: false, securityLevel: 'strict' });
  const renderId = 'mm';
  const { svg: markup } = await mermaid.render(renderId, source);
  const host = document.getElementById('host');
  host.innerHTML = markup;
  const svg = host.querySelector('svg');
  const diagram = await mermaid.mermaidAPI.getDiagramFromText(source);
  const db = diagram.db;

  const round = (n) => Math.round(n * 100) / 100;
  const toRoot = (el) => svg.getScreenCTM().inverse().multiply(el.getScreenCTM());
  const point = (el, x, y) => {
    const p = new DOMPoint(x, y).matrixTransform(toRoot(el));
    return { x: round(p.x), y: round(p.y) };
  };
  const bounds = (el) => {
    const box = el.getBBox();
    const a = point(el, box.x, box.y);
    const b = point(el, box.x + box.width, box.y + box.height);
    return { x: a.x, y: a.y, w: round(b.x - a.x), h: round(b.y - a.y) };
  };
  const text = (raw) => (raw || '').replace(/<br\s*\/?>/gi, '\n');
  const missing = [];
  const find = (selector) => {
    const el = svg.querySelector(selector);
    if (!el) missing.push(selector);
    return el;
  };
  const byId = (id) => find('#' + CSS.escape(id));

  if (diagram.type.startsWith('flowchart')) {
    const subgraphs = db.getSubGraphs();
    const groupIds = new Set(subgraphs.map((s) => s.id));
    const nodes = [...db.getVertices().values()]
      .filter((v) => !groupIds.has(v.id))
      .flatMap((v) => {
        const el = byId(`${renderId}-${v.domId}`);
        return el ? [{ id: v.id, domId: v.domId, text: text(v.text || v.id), shape: v.type || 'square', ...bounds(el) }] : [];
      });
    const groups = subgraphs.flatMap((s) => {
      const el = byId(`${renderId}-${s.id}`);
      return el ? [{ id: s.id, title: text(s.title), ...bounds(el.querySelector('rect') || el) }] : [];
    });
    const edges = db.getEdges().flatMap((e) => {
      const el = find(`path[data-id="${CSS.escape(e.id)}"]`);
      if (!el) return [];
      const route = JSON.parse(atob(el.getAttribute('data-points'))).map((p) => point(el, p.x, p.y));
      return [{ id: e.id, from: e.start, to: e.end, label: text(e.text), stroke: e.stroke, type: e.type, points: route }];
    });
    return { kind: 'flowchart', missing, nodes, groups, edges };
  }

  if (diagram.type === 'sequence') {
    const messageById = new Map(db.getMessages().map((m) => ['i' + m.id, m]));
    const participants = [...db.getActors().entries()].flatMap(([id, actor]) => {
      const line = find(`line[data-et="life-line"][data-id="${CSS.escape(id)}"]`);
      if (!line) return [];
      const named = `[name="${CSS.escape(id)}"]`;
      const heads = ['actor-top', 'actor-bottom'].flatMap((side) => {
        const el = svg.querySelector(`rect.${side}${named}, g.${side}${named}`);
        return el ? [bounds(el)] : [];
      });
      const top = point(line, line.x1.baseVal.value, line.y1.baseVal.value);
      const bottom = point(line, line.x2.baseVal.value, line.y2.baseVal.value);
      return [{ id, label: text(actor.description), type: actor.type, heads, lifeline: [top, bottom] }];
    });
    const messages = [...svg.querySelectorAll('[data-et="message"]')].map((el) => {
      const message = messageById.get(el.getAttribute('data-id'));
      const length = el.getTotalLength();
      const steps = el.tagName === 'line' ? [0, 1] : [0, 0.25, 0.5, 0.75, 1];
      const route = steps.map((s) => {
        const p = el.getPointAtLength(s * length);
        return point(el, p.x, p.y);
      });
      return {
        id: el.getAttribute('data-id'),
        from: el.getAttribute('data-from'),
        to: el.getAttribute('data-to'),
        label: text(message.message),
        dashed: el.classList.contains('messageLine1'),
        type: message.type,
        points: route,
      };
    });
    const notes = [...svg.querySelectorAll('g[data-et="note"]')].map((el) => ({
      id: el.getAttribute('data-id'),
      text: text(messageById.get(el.getAttribute('data-id')).message),
      ...bounds(el.querySelector('rect')),
    }));
    const activations = [...svg.querySelectorAll('rect[class^="activation"]')].map(bounds);
    const frames = [...svg.querySelectorAll('g[data-et="control-structure"]')].map((el) => ({
      id: el.getAttribute('data-id'),
      title: [...el.querySelectorAll('.labelText, .loopText')].map((t) => t.textContent).join(' '),
      ...bounds(el),
    }));
    return { kind: 'sequence', missing, participants, messages, notes, activations, frames };
  }

  throw new Error('unsupported diagram type ' + diagram.type);
}
