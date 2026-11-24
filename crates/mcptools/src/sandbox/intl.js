(() => {
    const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
    const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
    const CURRENCIES = { USD: '$', EUR: '€', GBP: '£', JPY: '¥' };
    const NNBSP = ' ';
    const requireLocale = (locales) => {
        const tag = Array.isArray(locales) ? locales[0] : locales;
        if (tag !== undefined && !/^en(-US)?$/i.test(String(tag))) {
            throw new RangeError(`Incorrect locale information provided: ${tag}`);
        }
        return 'en-US';
    };
    const pad = (n, width = 2) => String(n).padStart(width, '0');
    const part = (type, value) => ({ type, value });
    const merge = (parts) => parts.reduce((out, p) => {
        const last = out[out.length - 1];
        if (last && last.type === 'literal' && p.type === 'literal') last.value += p.value;
        else out.push({ ...p });
        return out;
    }, []);
    const join = (parts) => parts.map((p) => p.value).join('');
    const literal = (value) => part('literal', value);

    const groupParts = (digits, grouping) => {
        const parts = [];
        const first = digits.length % 3 || 3;
        for (let i = 0; i < digits.length; i += i === 0 ? first : 3) {
            if (i > 0 && grouping) parts.push(part('group', ','));
            parts.push(part('integer', digits.slice(i, i === 0 ? first : i + 3)));
        }
        return grouping ? parts : [part('integer', digits)];
    };

    class NumberFormat {
        #o;
        constructor(locales, options = {}) {
            requireLocale(locales);
            const style = options.style ?? 'decimal';
            if (!['decimal', 'percent', 'currency'].includes(style)) throw new RangeError(`Value ${style} out of range for Intl.NumberFormat options property style`);
            const currency = options.currency?.toUpperCase();
            if (style === 'currency' && !currency) throw new TypeError('Currency code is required with currency style.');
            const defMin = style === 'currency' ? (currency === 'JPY' ? 0 : 2) : 0;
            const defMax = style === 'currency' ? defMin : style === 'percent' ? 0 : 3;
            const min = options.minimumFractionDigits ?? Math.min(defMin, options.maximumFractionDigits ?? defMin);
            const max = options.maximumFractionDigits ?? Math.max(defMax, min);
            if (min > max) throw new RangeError('maximumFractionDigits value is out of range.');
            const resolved = { locale: 'en-US', numberingSystem: 'latn', style };
            if (style === 'currency') Object.assign(resolved, { currency, currencyDisplay: 'symbol', currencySign: 'standard' });
            Object.assign(resolved, { minimumIntegerDigits: 1, minimumFractionDigits: min, maximumFractionDigits: max, useGrouping: options.useGrouping ?? true });
            this.#o = resolved;
        }
        formatToParts(value) {
            const o = this.#o;
            let n = Number(value);
            if (Number.isNaN(n)) return [part('nan', 'NaN')];
            if (o.style === 'percent') n *= 100;
            const parts = [];
            if (n < 0 || Object.is(n, -0)) parts.push(part('minusSign', '-'));
            if (o.style === 'currency') parts.push(part('currency', CURRENCIES[o.currency] ?? `${o.currency} `));
            const abs = Math.abs(n);
            if (!Number.isFinite(abs)) parts.push(part('infinity', '∞'));
            else {
                const [int, frac = ''] = abs.toFixed(o.maximumFractionDigits).split('.');
                const trimmed = frac.replace(/0+$/, '').padEnd(o.minimumFractionDigits, '0');
                parts.push(...groupParts(int, o.useGrouping));
                if (trimmed) parts.push(part('decimal', '.'), part('fraction', trimmed));
            }
            if (o.style === 'percent') parts.push(part('percentSign', '%'));
            return parts;
        }
        format(value) { return join(this.formatToParts(value)); }
        resolvedOptions() { return { ...this.#o }; }
        static supportedLocalesOf(locales) { return [requireLocale(locales)]; }
    }

    const hour12Of = (h) => (h % 12 === 0 ? 12 : h % 12);
    const DATE_FIELDS = ['weekday', 'year', 'month', 'day'];
    const TIME_FIELDS = ['hour', 'minute', 'second'];

    const numeric = (style, value) => (style === '2-digit' ? pad(value % 100) : String(value));

    const dateParts = (o, f) => {
        const wd = o.weekday ? part('weekday', o.weekday === 'long' ? DAYS[f.W] : DAYS[f.W].slice(0, 3)) : null;
        const year = o.year ? part('year', numeric(o.year, f.Y)) : null;
        const day = o.day ? part('day', o.day === '2-digit' ? pad(f.D) : String(f.D)) : null;
        const textual = o.month === 'long' || o.month === 'short';
        const out = [];
        const push = (...items) => items.forEach((p) => p && out.push(p));
        if (textual) {
            const month = part('month', o.month === 'long' ? MONTHS[f.M] : MONTHS[f.M].slice(0, 3));
            if (wd) push(wd, literal(', '));
            push(month);
            if (day) push(literal(' '), day);
            if (year) push(literal(day ? ', ' : ' '), year);
            return out;
        }
        const month = o.month ? part('month', o.month === '2-digit' ? pad(f.M + 1) : String(f.M + 1)) : null;
        const numericFields = [month, day, year].filter(Boolean);
        if (wd) {
            push(wd);
            if (numericFields.length) push(literal(', '));
        }
        numericFields.forEach((p, i) => { if (i) push(literal('/')); push(p); });
        return out;
    };

    const timeParts = (o, f) => {
        const hour12 = o.hour12;
        const out = [];
        if (o.hour) {
            const h = hour12 ? hour12Of(f.h) : f.h;
            out.push(part('hour', o.hour === '2-digit' || (!hour12 && o.minute) ? pad(h) : String(h)));
        }
        if (o.minute) {
            if (out.length) out.push(literal(':'));
            out.push(part('minute', o.hour || o.minute === '2-digit' ? pad(f.m) : String(f.m)));
        }
        if (o.second) {
            if (out.length) out.push(literal(':'));
            out.push(part('second', o.minute || o.second === '2-digit' ? pad(f.s) : String(f.s)));
        }
        if (o.hour && hour12) out.push(literal(NNBSP), part('dayPeriod', f.h < 12 ? 'AM' : 'PM'));
        if (o.timeZoneName) out.push(literal(' '), part('timeZoneName', o.timeZoneName === 'long' ? 'Coordinated Universal Time' : 'UTC'));
        return out;
    };

    const expandStyles = (options) => {
        const o = { ...options };
        const dateStyles = {
            full: { weekday: 'long', month: 'long', day: 'numeric', year: 'numeric' },
            long: { month: 'long', day: 'numeric', year: 'numeric' },
            medium: { month: 'short', day: 'numeric', year: 'numeric' },
            short: { month: 'numeric', day: 'numeric', year: '2-digit' },
        };
        const timeStyles = {
            full: { hour: 'numeric', minute: '2-digit', second: '2-digit', timeZoneName: 'long' },
            long: { hour: 'numeric', minute: '2-digit', second: '2-digit', timeZoneName: 'short' },
            medium: { hour: 'numeric', minute: '2-digit', second: '2-digit' },
            short: { hour: 'numeric', minute: '2-digit' },
        };
        for (const [key, table] of [['dateStyle', dateStyles], ['timeStyle', timeStyles]]) {
            if (o[key] === undefined) continue;
            if (!table[o[key]]) throw new RangeError(`Value ${o[key]} out of range for Intl.DateTimeFormat options property ${key}`);
            Object.assign(o, table[o[key]]);
        }
        return o;
    };

    const ALLOWED_VALUES = {
        weekday: ['long', 'short'],
        year: ['numeric', '2-digit'],
        month: ['numeric', '2-digit', 'long', 'short'],
        day: ['numeric', '2-digit'],
        hour: ['numeric', '2-digit'],
        minute: ['numeric', '2-digit'],
        second: ['numeric', '2-digit'],
        timeZoneName: ['short', 'long'],
        hourCycle: ['h12', 'h23'],
        calendar: ['gregory'],
        numberingSystem: ['latn'],
        dateStyle: ['full', 'long', 'medium', 'short'],
        timeStyle: ['full', 'long', 'medium', 'short'],
    };
    const KNOWN_OPTIONS = [...Object.keys(ALLOWED_VALUES), 'hour12', 'timeZone', 'localeMatcher', 'formatMatcher'];
    const unsupported = (detail) => new RangeError(`Unsupported Intl.DateTimeFormat option${detail}`);

    const validateOptions = (options) => {
        for (const key of Object.keys(options)) {
            if (options[key] !== undefined && !KNOWN_OPTIONS.includes(key)) throw unsupported(`: ${key}`);
        }
        for (const [key, allowed] of Object.entries(ALLOWED_VALUES)) {
            if (options[key] !== undefined && !allowed.includes(options[key])) {
                throw unsupported(` value: ${key}=${options[key]}`);
            }
        }
    };

    const validateCombination = (o) => {
        const has = (k) => o[k] !== undefined;
        const fields = DATE_FIELDS.concat(TIME_FIELDS).filter(has).join('+');
        const reject = () => { throw unsupported(` combination: ${fields}${has('timeZoneName') ? '+timeZoneName' : ''}`); };
        if (has('day') && !has('month') && (has('year') || has('weekday'))) reject();
        if (has('year') && has('weekday') && !has('month') && !has('day')) reject();
        if (has('hour') && has('second') && !has('minute')) reject();
        if (has('timeZoneName') && !TIME_FIELDS.some(has)) reject();
    };

    class DateTimeFormat {
        #o;
        #glue;
        constructor(locales, options = {}) {
            requireLocale(locales);
            const tz = options.timeZone ?? 'UTC';
            if (!/^(utc|gmt|etc\/utc|etc\/gmt)$/i.test(tz)) throw new RangeError(`Invalid time zone specified: ${tz}`);
            validateOptions(options);
            const o = expandStyles(options);
            if ((options.dateStyle || options.timeStyle) && [...DATE_FIELDS, ...TIME_FIELDS, 'timeZoneName'].some((k) => options[k] !== undefined)) {
                throw new TypeError("Can't set option when dateStyle or timeStyle is used");
            }
            validateCombination(o);
            if (!DATE_FIELDS.concat(TIME_FIELDS).some((k) => o[k] !== undefined)) Object.assign(o, { year: 'numeric', month: 'numeric', day: 'numeric' });
            o.hour12 = o.hour12 ?? (o.hourCycle ? o.hourCycle === 'h12' || o.hourCycle === 'h11' : true);
            this.#glue = options.dateStyle === 'full' || options.dateStyle === 'long' ? ' at ' : ', ';
            this.#o = { ...o, locale: 'en-US', calendar: 'gregory', numberingSystem: 'latn', timeZone: 'UTC' };
        }
        formatToParts(date = new Date()) {
            const d = new Date(typeof date === 'number' ? date : date.valueOf());
            if (Number.isNaN(d.getTime())) throw new RangeError('Invalid time value');
            const f = { Y: d.getUTCFullYear(), M: d.getUTCMonth(), D: d.getUTCDate(), W: d.getUTCDay(), h: d.getUTCHours(), m: d.getUTCMinutes(), s: d.getUTCSeconds() };
            const o = this.#o;
            const date_ = dateParts(o, f);
            const time = timeParts(o, f);
            return merge(date_.length && time.length ? [...date_, literal(this.#glue), ...time] : [...date_, ...time]);
        }
        format(date) { return join(this.formatToParts(date)); }
        resolvedOptions() { return { ...this.#o }; }
        static supportedLocalesOf(locales) { return [requireLocale(locales)]; }
    }

    class PluralRules {
        #type;
        constructor(locales, options = {}) {
            requireLocale(locales);
            const type = options.type ?? 'cardinal';
            if (type !== 'cardinal' && type !== 'ordinal') throw new RangeError(`Value ${type} out of range for Intl.PluralRules options property type`);
            this.#type = type;
        }
        select(value) {
            const n = Number(value);
            if (this.#type === 'cardinal') return n === 1 ? 'one' : 'other';
            if (!Number.isInteger(n)) return 'other';
            const tens = Math.abs(n) % 100;
            if (tens >= 11 && tens <= 13) return 'other';
            return ({ 1: 'one', 2: 'two', 3: 'few' })[Math.abs(n) % 10] ?? 'other';
        }
        resolvedOptions() { return { locale: 'en-US', type: this.#type }; }
        static supportedLocalesOf(locales) { return [requireLocale(locales)]; }
    }

    const hidden = (target, props) => Object.defineProperties(target, Object.fromEntries(
        Object.entries(props).map(([k, value]) => [k, { value, writable: true, configurable: true }]),
    ));
    const Intl = {};
    Object.defineProperty(Intl, Symbol.toStringTag, { value: 'Intl', configurable: true });
    hidden(Intl, { NumberFormat, DateTimeFormat, PluralRules });
    Object.defineProperty(globalThis, 'Intl', { value: Intl, writable: true, configurable: true });

    const DATE_TIME = { year: 'numeric', month: 'numeric', day: 'numeric', hour: 'numeric', minute: '2-digit', second: '2-digit' };
    const TIME = { hour: 'numeric', minute: '2-digit', second: '2-digit' };
    const hasAny = (o, keys) => keys.some((k) => o?.[k] !== undefined);
    const withDefaults = (defaults, keys) => (options) => (
        options?.dateStyle || options?.timeStyle || hasAny(options, keys) ? options : { ...options, ...defaults }
    );
    const patch = (proto, name, make) => hidden(proto, {
        [name](locales, options) { return make(locales, options).format(this); },
    });
    patch(Number.prototype, 'toLocaleString', (l, o) => new NumberFormat(l, o));
    patch(Date.prototype, 'toLocaleString', (l, o) => new DateTimeFormat(l, withDefaults(DATE_TIME, [...DATE_FIELDS, ...TIME_FIELDS])(o)));
    patch(Date.prototype, 'toLocaleDateString', (l, o) => new DateTimeFormat(l, withDefaults({ year: 'numeric', month: 'numeric', day: 'numeric' }, DATE_FIELDS)(o)));
    patch(Date.prototype, 'toLocaleTimeString', (l, o) => new DateTimeFormat(l, withDefaults(TIME, TIME_FIELDS)(o)));
})();
