type Reply = { id?: number; result?: any; error?: { message: string } }

export async function connect(flags: string[] = []) {
  const server = Bun.spawn(['mcptools', 'mcp', 'stdio', ...flags], { stdin: 'pipe', stdout: 'pipe', stderr: 'ignore' })
  const pending = new Map<number, (reply: Reply) => void>()
  let next = 0
  void (async () => {
    let buffer = ''
    for await (const chunk of server.stdout.pipeThrough(new TextDecoderStream())) {
      buffer += chunk
      const lines = buffer.split('\n')
      buffer = lines.pop() ?? ''
      for (const line of lines.filter(Boolean)) {
        const reply: Reply = JSON.parse(line)
        if (reply.id !== undefined) pending.get(reply.id)?.(reply)
      }
    }
  })()
  const send = (message: object) => {
    server.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...message }) + '\n')
    server.stdin.flush()
  }
  const request = (method: string, params: object) =>
    new Promise<any>((resolve, reject) => {
      const id = ++next
      const timer = setTimeout(() => reject(new Error(`${method} timed out`)), 120000)
      pending.set(id, (reply) => {
        clearTimeout(timer)
        reply.error ? reject(new Error(reply.error.message)) : resolve(reply.result)
      })
      send({ id, method, params })
    })
  await request('initialize', { protocolVersion: '2025-11-25', capabilities: {}, clientInfo: { name: 'spike', version: '0' } })
  send({ method: 'notifications/initialized' })
  return { request, close: () => server.kill() }
}
