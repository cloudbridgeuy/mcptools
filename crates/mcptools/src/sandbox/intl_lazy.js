(() => {
    const load = globalThis.__loadIntl;
    delete globalThis.__loadIntl;
    let loaded = false;
    const ensure = () => {
        if (loaded) return;
        loaded = true;
        load();
    };
    Object.defineProperty(globalThis, 'Intl', {
        configurable: true,
        get() {
            ensure();
            return globalThis.Intl;
        },
        set(value) {
            Object.defineProperty(globalThis, 'Intl', { value, writable: true, configurable: true });
        },
    });
    const lazy = (proto, name) => {
        Object.defineProperty(proto, name, {
            value(...args) {
                ensure();
                return proto[name].apply(this, args);
            },
            writable: true,
            configurable: true,
        });
    };
    lazy(Number.prototype, 'toLocaleString');
    lazy(Date.prototype, 'toLocaleString');
    lazy(Date.prototype, 'toLocaleDateString');
    lazy(Date.prototype, 'toLocaleTimeString');
})();
