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
  const dbText = (raw) => text(raw).replace(/&?ﬂ°°(\d+)¶ß/g, '&#$1;').replace(/ﬂ°(\w+)¶ß/g, '&$1;');
  const trimLines = (raw) =>
    text(raw)
      .split('\n')
      .map((l) => l.trim())
      .join('\n')
      .trim();
  const unescapeMember = (raw) => text(raw).replace(/\\([+\-#~*$])/g, '$1').trim();
  const missing = [];
  const skipped = [];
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
  const edgeLabelCenter = (edgeId, hasText) => {
    if (!hasText) return null;
    const label = svg.querySelector('g.label[data-id="' + CSS.escape(edgeId) + '"]');
    const holder = label && label.parentElement;
    if (!holder) return null;
    const b = bounds(holder.querySelector('.label') || holder);
    return b.w > 0 || b.h > 0 ? { x: round(b.x + b.w / 2), y: round(b.y + b.h / 2) } : null;
  };

  if (diagram.type.startsWith('flowchart')) {
    const subgraphs = db.getSubGraphs();
    const groupIds = new Set(subgraphs.map((s) => s.id));
    const nodes = [...db.getVertices().values()]
      .filter((v) => !groupIds.has(v.id))
      .flatMap((v) => {
        const el = find('#' + CSS.escape(v.domId));
        return el ? [{ id: v.id, text: dbText(v.text || v.id), shape: v.type || 'square', ...bounds(el) }] : [];
      });
    const groups = subgraphs.flatMap((s) => {
      const el = find('g.cluster#' + CSS.escape(s.id));
      return el ? [{ id: s.id, title: dbText(s.title), ...bounds(el.querySelector('rect') || el) }] : [];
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
          label: dbText(e.text),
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
      return [{ id, label: dbText(actor.description), type: actor.type, heads, lifeline: [lifeline.top, lifeline.bottom] }];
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

  if (diagram.type === 'stateDiagram' || diagram.type.startsWith('state')) {
    const data = db.getData();
    const stateKind = (shape) => {
      switch (shape) {
        case 'stateStart':
          return 'start';
        case 'stateEnd':
          return 'end';
        case 'choice':
          return 'choice';
        case 'fork':
          return 'fork';
        case 'join':
          return 'join';
        case 'note':
          return 'note';
        case 'rect':
        case 'rounded':
        case 'rectWithTitle':
        case 'roundedWithTitle':
          return 'state';
        default:
          return shape || 'state';
      }
    };
    const groups = [];
    const nodes = [];
    for (const n of data.nodes || []) {
      if (n.isGroup) {
        if (n.shape === 'noteGroup') continue;
        if (n.shape === 'divider') {
          skipped.push('state concurrency divider');
          continue;
        }
        const el =
          svg.querySelector('g.statediagram-cluster#' + CSS.escape(n.id)) ||
          svg.querySelector('g.cluster#' + CSS.escape(n.id));
        if (!el) {
          missing.push('cluster#' + n.id);
          continue;
        }
        groups.push({ id: n.id, title: text(n.label || n.id), ...bounds(el) });
        continue;
      }
      const el = find('#' + CSS.escape(n.domId || n.id));
      if (!el) continue;
      const kind = stateKind(n.shape);
      let nodeText = '';
      if (kind === 'note') {
        nodeText = trimLines(n.label);
      } else if (kind === 'state') {
        const parts = [text(n.label), ...(n.description || []).map(text)].filter(Boolean);
        nodeText = parts.length ? parts.join('\n') : n.id;
      } else if (!['start', 'end', 'fork', 'join', 'choice'].includes(kind)) {
        nodeText = text(n.label || n.id);
      }
      nodes.push({ id: n.id, kind, text: nodeText, ...bounds(el) });
    }
    const edges = (data.edges || []).flatMap((e) => {
      const el = find('path#' + CSS.escape(e.id));
      if (!el) return [];
      const edgeText = text(e.label);
      return [
        {
          id: e.id,
          from: e.start,
          to: e.end,
          label: edgeText,
          note: (e.classes || '').includes('note-edge'),
          points: sample(el, Math.min(24, Math.max(2, Math.ceil(el.getTotalLength() / 30)))),
          labelAt: edgeLabelCenter(e.id, Boolean(edgeText)),
        },
      ];
    });
    return { kind: 'state', missing, skipped, nodes, groups, edges };
  }

  if (diagram.type === 'class' || diagram.type.startsWith('class')) {
    const data = db.getData();
    const findClassEl = (n) => {
      let el = n.domId ? svg.querySelector('#' + CSS.escape(n.domId)) : null;
      if (!el) {
        const prefix = 'classId-' + n.id + '-';
        el =
          [...svg.querySelectorAll('g.node')].find(
            (g) => g.id.startsWith(prefix) && /^\d+$/.test(g.id.slice(prefix.length))
          ) || null;
      }
      if (!el) missing.push('class:' + n.id);
      return el;
    };
    const namespaces = [];
    const classes = [];
    const notes = [];
    const noteIds = new Set();
    for (const n of data.nodes || []) {
      if (n.isGroup) {
        const el = find('g.cluster#' + CSS.escape(n.id));
        if (!el) continue;
        namespaces.push({ id: n.id, title: text(n.label || n.id), ...bounds(el.querySelector(':scope > rect') || el) });
        continue;
      }
      if (n.shape === 'classBox') {
        const el = findClassEl(n);
        if (!el) continue;
        classes.push({
          id: n.id,
          name: text(n.text || n.label || n.id),
          annotations: (n.annotations || []).map(text),
          attributes: (n.members || []).map((m) => unescapeMember(m.text || m.id)),
          methods: (n.methods || []).map((m) => unescapeMember(m.text || m.id)),
          ...bounds(el),
        });
      } else if (n.shape === 'note') {
        const el = find('#' + CSS.escape(n.id));
        if (!el) continue;
        noteIds.add(n.id);
        notes.push({ id: n.id, text: trimLines(n.label), ...bounds(el) });
      } else {
        skipped.push('class node shape ' + (n.shape || n.id));
      }
    }
    const terminals = [...svg.querySelectorAll('g.edgeTerminals')].map((el) => {
      const b = bounds(el);
      return {
        text: (el.textContent || '').trim(),
        center: { x: round(b.x + b.w / 2), y: round(b.y + b.h / 2) },
        used: false,
      };
    });
    const takeTerminal = (labelText, anchor) => {
      if (!labelText || !anchor) return null;
      let best = null;
      let bestDist = 120;
      for (const t of terminals) {
        if (t.used || t.text !== labelText) continue;
        const d = Math.hypot(t.center.x - anchor.x, t.center.y - anchor.y);
        if (d < bestDist) {
          bestDist = d;
          best = t;
        }
      }
      if (!best) return null;
      best.used = true;
      return best.center;
    };
    const relations = (data.edges || []).flatMap((e) => {
      const el = find('path#' + CSS.escape(e.id));
      if (!el) return [];
      const edgeText = text(e.label);
      const pts = sample(el, Math.min(24, Math.max(2, Math.ceil(el.getTotalLength() / 30))));
      const startCard = text(e.startLabelRight || e.startLabelLeft || '').trim();
      const endCard = text(e.endLabelLeft || e.endLabelRight || '').trim();
      return [
        {
          id: e.id,
          from: e.start,
          to: e.end,
          label: edgeText,
          startArrow: e.arrowTypeStart || 'none',
          endArrow: e.arrowTypeEnd || 'none',
          startCard,
          endCard,
          dashed: e.pattern === 'dashed' || e.pattern === 'dotted',
          note: e.id.startsWith('edgeNote') || noteIds.has(e.start) || noteIds.has(e.end),
          points: pts,
          labelAt: edgeLabelCenter(e.id, Boolean(edgeText)),
          startCardAt: takeTerminal(startCard, pts[0]),
          endCardAt: takeTerminal(endCard, pts[pts.length - 1]),
        },
      ];
    });
    return { kind: 'class', missing, skipped, classes, notes, namespaces, relations };
  }

  if (diagram.type === 'er' || diagram.type.startsWith('er')) {
    const data = db.getData();
    const entities = [];
    for (const n of data.nodes || []) {
      if (n.isGroup || (n.shape && n.shape !== 'erBox')) {
        skipped.push('er node shape ' + (n.shape || n.id));
        continue;
      }
      const el = find('#' + CSS.escape(n.id));
      if (!el) continue;
      entities.push({
        id: n.id,
        name: text(n.label || n.id),
        alias: text(n.alias || ''),
        attributes: (n.attributes || []).map((a) => ({
          type: text(a.type),
          name: text(a.name),
          keys: a.keys || [],
          comment: text(a.comment),
        })),
        ...bounds(el),
      });
    }
    const relationships = (data.edges || []).flatMap((e) => {
      const el = find('path#' + CSS.escape(e.id));
      if (!el) return [];
      const edgeText = text(e.label);
      return [
        {
          id: e.id,
          from: e.start,
          to: e.end,
          label: edgeText,
          fromCard: e.arrowTypeStart || '',
          toCard: e.arrowTypeEnd || '',
          identifying: e.pattern !== 'dashed' && e.pattern !== 'dotted',
          points: sample(el, Math.min(24, Math.max(2, Math.ceil(el.getTotalLength() / 30)))),
          labelAt: edgeLabelCenter(e.id, Boolean(edgeText)),
        },
      ];
    });
    return { kind: 'er', missing, skipped, entities, relationships };
  }

  throw new Error('unsupported diagram type ' + diagram.type);
}
