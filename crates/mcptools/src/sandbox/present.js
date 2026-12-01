(() => {
    const call = globalThis.__present;
    delete globalThis.__present;
    const image = globalThis.__presentImage;
    delete globalThis.__presentImage;
    const run = (op, ...args) =>
        call(op, JSON.stringify(args.map((arg) => (arg === undefined ? null : arg))));
    const millis = (value) =>
        value instanceof Date ? value.getTime() : typeof value === 'string' ? Date.parse(value) : value;
    const timelineItems = (items) =>
        Array.isArray(items)
            ? items.map((item) => ({
                  label: String(item.label),
                  start: millis(item.start),
                  end: item.end == null ? null : millis(item.end),
              }))
            : items;
    const isRecord = (row) => row !== null && typeof row === 'object' && !Array.isArray(row);
    const tableOpts = (rows, opts) => {
        if (!Array.isArray(rows) || !rows.every(isRecord) || (opts && opts.columns)) return opts;
        const columns = [...new Set(rows.flatMap((row) => Object.keys(row)))];
        return { ...opts, columns };
    };
    const render = async (op, ...args) =>
        JSON.parse(await image(op, JSON.stringify(args.map((arg) => (arg === undefined ? null : arg)))));
    globalThis.present = Object.freeze({
        table: (rows, opts) => run('table', rows, tableOpts(rows, opts)),
        tree: (value, opts) => run('tree', value, opts),
        diff: (before, after, context) => run('diff', before, after, context),
        timeline: (items, width) => run('timeline', timelineItems(items), width),
        chart: (spec) => render('chart', spec),
        mermaid: (source, opts) => render('mermaid', source, opts),
        ascii: Object.freeze({
            bar: (data, opts) => run('bar', data, opts),
            line: (data, opts) => run('line', data, opts),
            sparkline: (data, opts) => run('sparkline', data, opts),
            histogram: (data, opts) => run('histogram', data, opts),
        }),
    });
})();
