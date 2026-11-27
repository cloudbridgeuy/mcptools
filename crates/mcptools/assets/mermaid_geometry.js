async function mermaidGeometry(source) {
  mermaid.initialize({ startOnLoad: false, securityLevel: 'strict' });
  const { svg: markup } = await mermaid.render('m2t', source);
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
  const union = (list) => {
    const x = Math.min(...list.map((b) => b.x));
    const y = Math.min(...list.map((b) => b.y));
    const right = Math.max(...list.map((b) => b.x + b.w));
    const bottom = Math.max(...list.map((b) => b.y + b.h));
    return { x, y, w: round(right - x), h: round(bottom - y) };
  };
  const text = (raw) => (raw || '').replace(/<br\s*\/?>/gi, '\n');
  const missing = [];
  const find = (selector, root = svg) => {
    const el = root.querySelector(selector);
    if (!el) missing.push(selector);
    return el;
  };
  const lines = (el) => {
    const spans = [...el.querySelectorAll('tspan')];
    return spans.length ? spans.map((s) => s.textContent).join('\n') : el.textContent;
  };
  const sample = (el, steps) => {
    const length = el.getTotalLength();
    return Array.from({ length: steps + 1 }, (_, i) => {
      const p = el.getPointAtLength((i / steps) * length);
      return point(el, p.x, p.y);
    });
  };

  if (diagram.type.startsWith('flowchart')) {
    const subgraphs = db.getSubGraphs();
    const groupIds = new Set(subgraphs.map((s) => s.id));
    const nodes = [...db.getVertices().values()]
      .filter((v) => !groupIds.has(v.id))
      .flatMap((v) => {
        const el = find('#' + CSS.escape(v.domId));
        return el ? [{ id: v.id, text: text(v.text || v.id), shape: v.type || 'square', ...bounds(el) }] : [];
      });
    const groups = subgraphs.flatMap((s) => {
      const el = find('g.cluster#' + CSS.escape(s.id));
      return el ? [{ id: s.id, title: text(s.title), ...bounds(el.querySelector('rect') || el) }] : [];
    });
    const edges = db.getEdges().flatMap((e) => {
      const el = find('path#' + CSS.escape(e.id));
      if (!el) return [];
      const label = el.ownerSVGElement.querySelector('g.label[data-id="' + CSS.escape(e.id) + '"]');
      const holder = label && label.parentElement;
      const labelAt = holder && e.text ? bounds(holder.querySelector('.label') || holder) : null;
      return [
        {
          id: e.id,
          from: e.start,
          to: e.end,
          label: text(e.text),
          stroke: e.stroke,
          type: e.type,
          points: sample(el, Math.min(24, Math.max(2, Math.ceil(el.getTotalLength() / 30)))),
          labelAt: labelAt ? { x: round(labelAt.x + labelAt.w / 2), y: round(labelAt.y + labelAt.h / 2) } : null,
        },
      ];
    });
    return { kind: 'flowchart', missing, nodes, groups, edges };
  }

  if (diagram.type === 'sequence') {
    const lifelines = [...svg.querySelectorAll('line.actor-line')].map((line) => ({
      id: line.getAttribute('name'),
      line,
      top: point(line, line.x1.baseVal.value, line.y1.baseVal.value),
      bottom: point(line, line.x2.baseVal.value, line.y2.baseVal.value),
    }));
    const participants = [...db.getActors().entries()].flatMap(([id, actor]) => {
      const lifeline = lifelines.find((l) => l.id === id);
      if (!lifeline) {
        missing.push('actor-line[name=' + id + ']');
        return [];
      }
      const heads = ['actor-top', 'actor-bottom'].flatMap((side) => {
        const el = svg.querySelector('[name="' + CSS.escape(id) + '"].' + side);
        return el ? [bounds(el)] : [];
      });
      return [{ id, label: text(actor.description), type: actor.type, heads, lifeline: [lifeline.top, lifeline.bottom] }];
    });
    const nearest = (p) => lifelines.reduce((best, l) => (Math.abs(l.top.x - p.x) < Math.abs(best.top.x - p.x) ? l : best)).id;
    const texts = [...svg.querySelectorAll('text.messageText')];
    const strokes = [...svg.querySelectorAll('.messageLine0, .messageLine1')];
    if (texts.length !== strokes.length) missing.push('messageText/messageLine count mismatch');
    const messages = strokes.map((el, i) => {
      const route = sample(el, el.tagName === 'line' ? 1 : 8);
      const first = route[0];
      const last = route[route.length - 1];
      return {
        id: 'i' + i,
        from: nearest(first),
        to: nearest(last),
        label: texts[i] ? lines(texts[i]) : '',
        labelBox: texts[i] ? bounds(texts[i]) : null,
        dashed: el.classList.contains('messageLine1'),
        points: route,
      };
    });
    const notes = [...svg.querySelectorAll('rect.note')].map((rect, i) => ({
      id: 'n' + i,
      text: rect.parentElement.querySelector('text.noteText') ? lines(rect.parentElement.querySelector('text.noteText')) : '',
      ...bounds(rect),
    }));
    const activations = [...svg.querySelectorAll('rect[class^="activation"]')].map(bounds);
    const frames = [...svg.querySelectorAll('g')]
      .filter((g) => g.querySelector(':scope > line.loopLine'))
      .map((g, i) => {
        const loopLines = [...g.querySelectorAll(':scope > line.loopLine')];
        const box = union(loopLines.map(bounds));
        const kind = g.querySelector('text.labelText');
        const labels = [...g.querySelectorAll('text.loopText')].map((t) => ({ y: bounds(t).y, text: lines(t) }));
        const dividers = loopLines
          .filter((l) => (l.getAttribute('style') || '').includes('dasharray'))
          .map((l) => point(l, l.y1.baseVal.value, l.y1.baseVal.value).y);
        return {
          id: 'f' + i,
          title: [kind ? kind.textContent : '', labels[0] ? labels[0].text : ''].filter(Boolean).join(' '),
          ...box,
          sections: dividers.map((y, k) => ({ y, title: labels[k + 1] ? labels[k + 1].text : '' })),
        };
      });
    return { kind: 'sequence', missing, participants, messages, notes, activations, frames };
  }

  throw new Error('unsupported diagram type ' + diagram.type);
}
