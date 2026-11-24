(() => {
    const hostFetch = globalThis.__fetch;
    const hostUrl = globalThis.__url;
    const hostEncode = globalThis.__encode;
    const hostDecode = globalThis.__decode;
    delete globalThis.__fetch;
    delete globalThis.__url;
    delete globalThis.__encode;
    delete globalThis.__decode;

    const urlCall = (op, ...args) => {
        const raw = hostUrl(op, JSON.stringify(args));
        return raw === undefined ? undefined : JSON.parse(raw);
    };
    const params = new WeakMap();

    class URLSearchParams {
        constructor(init = '') {
            const state = { list: [], onChange: null };
            params.set(this, state);
            if (init instanceof URLSearchParams) {
                state.list = params.get(init).list.map(([k, v]) => [k, v]);
            } else if (typeof init === 'string') {
                state.list = urlCall('parseQuery', init.startsWith('?') ? init.slice(1) : init);
            } else if (init !== null && typeof init === 'object' && typeof init[Symbol.iterator] === 'function') {
                for (const pair of init) {
                    const entry = Array.from(pair);
                    if (entry.length !== 2) throw new TypeError('URLSearchParams pairs must have two items');
                    state.list.push([String(entry[0]), String(entry[1])]);
                }
            } else if (init !== null && typeof init === 'object') {
                for (const key of Object.keys(init)) state.list.push([key, String(init[key])]);
            } else if (init !== undefined && init !== null) {
                state.list = urlCall('parseQuery', String(init));
            }
        }
        get size() { return params.get(this).list.length; }
        append(name, value) { this.#edit((list) => list.push([String(name), String(value)])); }
        delete(name) {
            const key = String(name);
            this.#edit((list) => list.splice(0, list.length, ...list.filter(([k]) => k !== key)));
        }
        get(name) {
            const found = params.get(this).list.find(([k]) => k === String(name));
            return found ? found[1] : null;
        }
        getAll(name) { return params.get(this).list.filter(([k]) => k === String(name)).map(([, v]) => v); }
        has(name) { return params.get(this).list.some(([k]) => k === String(name)); }
        set(name, value) {
            const key = String(name);
            const next = String(value);
            this.#edit((list) => {
                const index = list.findIndex(([k]) => k === key);
                if (index < 0) return list.push([key, next]);
                list[index][1] = next;
                list.splice(0, list.length, ...list.filter(([k], i) => k !== key || i === index));
            });
        }
        sort() { this.#edit((list) => list.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0))); }
        forEach(fn, thisArg) { for (const [k, v] of params.get(this).list) fn.call(thisArg, v, k, this); }
        keys() { return params.get(this).list.map(([k]) => k)[Symbol.iterator](); }
        values() { return params.get(this).list.map(([, v]) => v)[Symbol.iterator](); }
        entries() { return params.get(this).list.map(([k, v]) => [k, v])[Symbol.iterator](); }
        [Symbol.iterator]() { return this.entries(); }
        toString() { return urlCall('serializeQuery', params.get(this).list); }
        #edit(change) {
            const state = params.get(this);
            change(state.list);
            if (state.onChange) state.onChange(this.toString());
        }
    }

    const urls = new WeakMap();

    class URL {
        constructor(input, base) {
            const parts = urlCall('parse', String(input), base === undefined ? null : String(base));
            if (!parts) throw new TypeError(`Invalid URL: ${String(input)}`);
            const state = { parts, search: new URLSearchParams(parts.search.slice(1)) };
            params.get(state.search).onChange = (query) => {
                state.parts = urlCall('set', state.parts.href, 'search', query);
            };
            urls.set(this, state);
        }
        static canParse(input, base) {
            return urlCall('parse', String(input), base === undefined ? null : String(base)) !== undefined;
        }
        get searchParams() { return urls.get(this).search; }
        toString() { return this.href; }
        toJSON() { return this.href; }
    }
    for (const part of ['href', 'protocol', 'username', 'password', 'host', 'hostname', 'port', 'pathname', 'search', 'hash']) {
        Object.defineProperty(URL.prototype, part, {
            enumerable: true,
            configurable: true,
            get() { return urls.get(this).parts[part]; },
            set(value) {
                const state = urls.get(this);
                const next = urlCall('set', state.parts.href, part, String(value));
                if (!next) {
                    if (part === 'href') throw new TypeError(`Invalid URL: ${String(value)}`);
                    return;
                }
                state.parts = next;
                if (part === 'search' || part === 'href') {
                    params.get(state.search).list = urlCall('parseQuery', next.search.slice(1));
                }
            },
        });
    }
    Object.defineProperty(URL.prototype, 'origin', {
        enumerable: true,
        configurable: true,
        get() { return urls.get(this).parts.origin; },
    });

    const headerLists = new WeakMap();

    class Headers {
        constructor(init) {
            const map = new Map();
            headerLists.set(this, map);
            if (init === undefined || init === null) return;
            if (init instanceof Headers) {
                for (const [name, value] of init) this.append(name, value);
            } else if (typeof init[Symbol.iterator] === 'function') {
                for (const pair of init) {
                    const entry = Array.from(pair);
                    if (entry.length !== 2) throw new TypeError('Headers entries must be [name, value] pairs');
                    this.append(entry[0], entry[1]);
                }
            } else if (typeof init === 'object') {
                for (const name of Object.keys(init)) this.append(name, init[name]);
            } else {
                throw new TypeError('Headers init must be an object or iterable of pairs');
            }
        }
        append(name, value) {
            const key = String(name).toLowerCase();
            const map = headerLists.get(this);
            const text = String(value);
            map.set(key, map.has(key) ? `${map.get(key)}, ${text}` : text);
        }
        set(name, value) { headerLists.get(this).set(String(name).toLowerCase(), String(value)); }
        delete(name) { headerLists.get(this).delete(String(name).toLowerCase()); }
        get(name) {
            const map = headerLists.get(this);
            const key = String(name).toLowerCase();
            return map.has(key) ? map.get(key) : null;
        }
        has(name) { return headerLists.get(this).has(String(name).toLowerCase()); }
        forEach(fn, thisArg) { for (const [k, v] of this) fn.call(thisArg, v, k, this); }
        entries() { return [...headerLists.get(this)].sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0))[Symbol.iterator](); }
        keys() { return [...this].map(([k]) => k)[Symbol.iterator](); }
        values() { return [...this].map(([, v]) => v)[Symbol.iterator](); }
        [Symbol.iterator]() { return this.entries(); }
    }

    const bodies = new WeakMap();

    const bodyText = (body) => {
        if (body === undefined || body === null) return null;
        if (typeof body === 'string') return body;
        if (body instanceof URLSearchParams) return body.toString();
        throw new TypeError('body must be a string or URLSearchParams');
    };
    const bodyType = (body) => (body instanceof URLSearchParams ? 'application/x-www-form-urlencoded;charset=UTF-8' : null);

    class Body {
        async text() { return bodies.get(this) ?? ''; }
        async json() { return JSON.parse(await this.text()); }
    }

    class Response extends Body {
        #status;
        #statusText;
        #headers;
        constructor(body = null, init = {}) {
            super();
            const options = init ?? {};
            const status = options.status === undefined ? 200 : Number(options.status);
            if (!Number.isInteger(status) || status < 200 || status > 599) {
                throw new RangeError('Response status must be between 200 and 599');
            }
            this.#status = status;
            this.#statusText = options.statusText === undefined ? '' : String(options.statusText);
            this.#headers = new Headers(options.headers);
            const text = bodyText(body);
            const type = bodyType(body);
            if (type && !this.#headers.has('content-type')) this.#headers.set('content-type', type);
            bodies.set(this, text);
        }
        static json(data, init = {}) {
            const response = new Response(JSON.stringify(data), init);
            if (!response.headers.has('content-type')) response.headers.set('content-type', 'application/json');
            return response;
        }
        get status() { return this.#status; }
        get statusText() { return this.#statusText; }
        get ok() { return this.#status >= 200 && this.#status < 300; }
        get headers() { return this.#headers; }
        get url() { return ''; }
        get redirected() { return false; }
        get type() { return 'default'; }
        clone() {
            return new Response(bodies.get(this), { status: this.#status, statusText: this.#statusText, headers: this.#headers });
        }
    }

    class Event {
        constructor(type) { this.type = String(type); }
    }

    const listeners = new WeakMap();

    class EventTarget {
        constructor() { listeners.set(this, []); }
        addEventListener(type, fn, options) {
            if (typeof fn !== 'function') return;
            listeners.get(this).push({ type: String(type), fn, once: Boolean(options?.once) });
        }
        removeEventListener(type, fn) {
            const list = listeners.get(this);
            const index = list.findIndex((entry) => entry.type === String(type) && entry.fn === fn);
            if (index >= 0) list.splice(index, 1);
        }
        dispatchEvent(event) {
            for (const entry of listeners.get(this).slice()) {
                if (entry.type !== event.type) continue;
                if (entry.once) this.removeEventListener(entry.type, entry.fn);
                entry.fn.call(this, event);
            }
            const handler = this[`on${event.type}`];
            if (typeof handler === 'function') handler.call(this, event);
            return true;
        }
    }

    const signals = new WeakMap();
    const guard = Symbol('guard');

    class AbortSignal extends EventTarget {
        constructor(token) {
            if (token !== guard) throw new TypeError('Illegal constructor');
            super();
            signals.set(this, { aborted: false, reason: undefined });
            this.onabort = null;
        }
        static abort(reason) {
            const signal = new AbortSignal(guard);
            fire(signal, reason);
            return signal;
        }
        static timeout(ms) {
            const signal = new AbortSignal(guard);
            setTimeout(() => fire(signal, makeError('TimeoutError', 'The operation timed out.')), ms);
            return signal;
        }
        get aborted() { return signals.get(this).aborted; }
        get reason() { return signals.get(this).reason; }
        throwIfAborted() { if (this.aborted) throw this.reason; }
    }

    const makeError = (name, message) => {
        const error = new Error(message);
        error.name = name;
        return error;
    };

    const fire = (signal, reason) => {
        const state = signals.get(signal);
        if (state.aborted) return;
        state.aborted = true;
        state.reason = reason === undefined ? makeError('AbortError', 'This operation was aborted') : reason;
        signal.dispatchEvent(new Event('abort'));
    };

    class AbortController {
        #signal = new AbortSignal(guard);
        get signal() { return this.#signal; }
        abort(reason) { fire(this.#signal, reason); }
    }

    const requests = new WeakMap();

    class Request extends Body {
        #url;
        #method;
        #headers;
        #signal;
        constructor(input, init = {}) {
            super();
            const options = init ?? {};
            const source = input instanceof Request ? requests.get(input) : null;
            const raw = input instanceof Request ? input.url : String(input);
            const parts = urlCall('parse', raw, null);
            if (!parts) throw new TypeError(`Invalid URL: ${raw}`);
            this.#url = parts.href;
            this.#method = String(options.method ?? source?.method ?? 'GET').toUpperCase();
            this.#headers = new Headers(options.headers ?? source?.headers);
            this.#signal = options.signal ?? source?.signal ?? new AbortController().signal;
            const body = options.body !== undefined ? options.body : source?.body;
            const text = bodyText(body);
            if (text !== null && (this.#method === 'GET' || this.#method === 'HEAD')) {
                throw new TypeError('Request with GET/HEAD method cannot have body');
            }
            const type = bodyType(body);
            if (type && !this.#headers.has('content-type')) this.#headers.set('content-type', type);
            bodies.set(this, text);
            requests.set(this, { method: this.#method, headers: this.#headers, signal: this.#signal, body: text });
        }
        get url() { return this.#url; }
        get method() { return this.#method; }
        get headers() { return this.#headers; }
        get signal() { return this.#signal; }
        clone() { return new Request(this); }
    }

    const toHeaders = (input) => {
        const out = {};
        if (!input) return out;
        if (Array.isArray(input)) {
            for (const pair of input) {
                if (!Array.isArray(pair) || pair.length !== 2) {
                    throw new TypeError('fetch headers entries must be [name, value] pairs');
                }
                out[String(pair[0])] = String(pair[1]);
            }
            return out;
        }
        if (typeof input.forEach === 'function') {
            input.forEach((value, name) => {
                out[String(name)] = String(value);
            });
            return out;
        }
        if (typeof input === 'object') {
            for (const [name, value] of Object.entries(input)) {
                out[String(name)] = String(value);
            }
            return out;
        }
        throw new TypeError('fetch headers must be an object or iterable of pairs');
    };

    const abortRace = (signal) => {
        let listener;
        const aborted = new Promise((resolve) => {
            listener = resolve;
            signal.addEventListener('abort', listener, { once: true });
        });
        return { aborted, release: () => signal.removeEventListener('abort', listener) };
    };

    globalThis.fetch = async (input, init = {}) => {
        if (input === null || input === undefined) {
            throw new TypeError('fetch requires a URL or Request-like object');
        }
        let url;
        let baseMethod;
        let baseHeaders;
        let baseBody;
        let baseSignal;
        if (typeof input === 'string') {
            url = input;
        } else if (input instanceof Request) {
            const source = requests.get(input);
            url = input.url;
            baseMethod = source.method;
            baseHeaders = source.headers;
            baseBody = source.body;
            baseSignal = source.signal;
        } else if (typeof input === 'object' && typeof input.url === 'string') {
            url = input.url;
            baseMethod = input.method;
            baseHeaders = input.headers;
            baseBody = input.body;
        } else if (typeof input === 'object' && typeof input.href === 'string') {
            url = input.href;
        } else {
            throw new TypeError('fetch requires a URL string or Request-like object');
        }
        const opts = init && typeof init === 'object' ? init : {};
        const method = opts.method !== undefined
            ? String(opts.method)
            : (baseMethod !== undefined ? String(baseMethod) : 'GET');
        const headers = toHeaders(opts.headers !== undefined ? opts.headers : baseHeaders);
        const rawBody = opts.body !== undefined ? opts.body : baseBody;
        const args = { method, url, headers };
        const text = bodyText(rawBody);
        if (text !== null) {
            args.body = text;
            const type = bodyType(rawBody);
            if (type && !Object.keys(headers).some((name) => name.toLowerCase() === 'content-type')) {
                headers['content-type'] = type;
            }
        }
        const signal = opts.signal !== undefined ? opts.signal : baseSignal;
        let res;
        if (signal) {
            signal.throwIfAborted();
            const race = abortRace(signal);
            try {
                res = await hostFetch(args, race.aborted);
            } catch (error) {
                if (signal.aborted) throw signal.reason;
                throw error;
            } finally {
                race.release();
            }
        } else {
            res = await hostFetch(args);
        }
        return new Response(res.body, { status: res.status, statusText: res.statusText, headers: res.headers });
    };

    class TextEncoder {
        get encoding() { return 'utf-8'; }
        encode(input = '') { return new Uint8Array(hostEncode(String(input))); }
    }

    class TextDecoder {
        #fatal;
        #ignoreBom;
        constructor(label = 'utf-8', options = {}) {
            const name = String(label).trim().toLowerCase();
            if (name !== 'utf-8' && name !== 'utf8' && name !== 'unicode-1-1-utf-8') {
                throw new RangeError(`The encoding label provided ('${label}') is invalid.`);
            }
            this.#fatal = Boolean(options?.fatal);
            this.#ignoreBom = Boolean(options?.ignoreBOM);
        }
        get encoding() { return 'utf-8'; }
        get fatal() { return this.#fatal; }
        get ignoreBOM() { return this.#ignoreBom; }
        decode(input) {
            if (input === undefined) return '';
            const view = ArrayBuffer.isView(input)
                ? new Uint8Array(input.buffer, input.byteOffset, input.byteLength)
                : new Uint8Array(input);
            const skip = !this.#ignoreBom && view[0] === 0xef && view[1] === 0xbb && view[2] === 0xbf ? 3 : 0;
            const text = hostDecode(Array.from(view.subarray(skip)), this.#fatal);
            if (text === undefined) throw new TypeError('The encoded data was not valid utf-8');
            return text;
        }
    }

    Object.assign(globalThis, {
        URL, URLSearchParams, Headers, Request, Response, AbortController, AbortSignal, TextEncoder, TextDecoder,
    });
})();
