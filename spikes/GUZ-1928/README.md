# GUZ-1928 throwaway prototype

Not shipped code. Needs `bun`, Chrome, `mcptools` with the `tldraw` upstream, and a Mermaid 12.3.0 bundle (not committed).

```sh
dir=$(mktemp -d) && (cd "$dir" && npm pack mermaid@12.3.0 && tar xzf mermaid-12.3.0.tgz)
export MERMAID_JS="$dir/package/dist/mermaid.min.js"
bun render.ts diagrams/flow25.mmd geometry/flow25.json
bun dry-run.ts geometry/flow25.json
BOARD_ID=<board> bun tldraw.ts apply geometry/flow25.json f25 0 0 1.5 bound
```
