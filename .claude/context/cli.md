# CLI Programs

A command-line program is described by one TOML file. The MCP server turns its enabled commands into tools. The commands below only read the file and never run the program.

```bash
mcptools cli check ~/.config/mcptools/cli/rg.toml   # exit 1 and one line per failing field
mcptools cli schema                                 # JSON schema generated from the Rust types
mcptools cli argv rg --input '{"regexp":"-foo","PATH":"src"}'   # exact arguments as a JSON list
```

## File

```toml
binary = "rg"
version = "14.1.1"

[sandbox]
allowed_roots = ["/srv/project"]
cwd = "/srv/project"

[commands.rg]
exposure = "read_only"
double_dash = true
equals = ["--regexp"]
fixed = [{ flag = "--no-config" }, { flag = "--color", value = { choice = "never" } }]
flags = [
  { name = "-e, --regexp", value = { name = "PATTERN", kind = "literal" } },
  { name = "-f, --file", value = { name = "PATTERNFILE", kind = "file" } },
]
args = [{ one = { name = "PATH", kind = "directory" } }]
```

| Field | Meaning |
|-------|---------|
| `exposure` | `disabled` (default), `read_only` or `write` |
| `kind` | `literal`, `file`, `directory`, `number` or `{ choice = [...] }`. `free` and `path` mean unreviewed |
| `fixed[].value` | `literal`, `file`, `directory`, `number` or `choice`. `free` and `path` mean unreviewed |
| `equals` | Long flags reviewed as accepting `--flag=value` |
| `double_dash` | The program accepts `--` before positionals |
| `no_subcommands` | The operator declares that the command has no subcommands (default `false`). The help parser never sets it |
| `env_from` | Child variable to host variable, such as `{ GH_TOKEN = "MCPTOOLS_GH_READ_TOKEN" }`. Names only, never the value |
| `[sandbox]` | `allowed_roots` and `cwd`, required once any command is enabled |
| `[sandbox].timeout_secs` | Longest run, 1 to 30 (default 30) |
| `[sandbox].output_bytes` | Most bytes across stdout and stderr, 1 to 262144 (default 262144) |

## Checks

- An alias may not equal another command's path or another command's alias.
- Disabled commands only need to load. Every other check except those on `[sandbox]` applies to enabled commands only.
- Enabled commands may not use `passthrough`, `free` or `path`.
- A flag with an optional value, or a fixed value starting with `-`, must be listed in `equals`.
- `fd`, `rg`, `gh`, `ffprobe`, `ffmpeg` and `rex` have extra rules in `crates/core/src/cli/review.rs`. A write grant does not lift them.
- `gh auth status` may not use `-t` / `--show-token`, which prints the token. `rex new`, `rex split` and nested forms such as `rex window new` always fail, because they can start a shell.
- A `literal` or `choice` positional could name a subcommand, so it is refused when another command in the file, enabled or disabled, has a path or alias that extends this command's path or aliases. `double_dash` and `no_subcommands` do not lift this.
- For every program except `fd`, `rg` and `ffprobe`, which have no subcommands, a `literal` or `choice` positional also needs `no_subcommands = true`. This includes `gh` and `rex`, and the declaration lifts none of their other rules. `file`, `directory` and `number` positionals do not need it.
- Every enabled `rg` command needs a fixed `--no-config` without a value, because a config file could turn on `--pre`.
- `ffprobe` accepts only the listed flags and formats, each declared with one spelling, not two. It may not use `equals`, because it takes values as separate arguments. Every enabled `ffmpeg` command fails.

- `env_from` may map only `GH_TOKEN`, and only for `gh`. A call fails before the program starts if the host value is empty, has spaces around it or holds control characters.
- `allowed_roots` must be existing absolute folders other than `/`, and `cwd` must be an existing folder inside one of them.
- `file` and `directory` values in `fixed` and in flag defaults must exist inside a root. Relative paths start at `cwd`.
- Each flag spelling without dashes and each positional name must be unique in a command, because callers use them as input names.

## MCP tools

The MCP server reads every `cli/*.toml` next to the [config file](mcp-server.md#upstream-gateway) once, at startup. Restart the server after any change. This needs Unix.

1. Write `~/.config/mcptools/cli/gh.toml` and set `exposure` on each command to enable.
2. Run `mcptools cli check` on it.
3. For a credential, set the host variable where the server starts, such as `MCPTOOLS_GH_READ_TOKEN`. Never put the value in the file.
4. Restart the server.

```toml
binary = "gh"
version = "2.96.0"

[sandbox]
allowed_roots = ["/srv/project"]
cwd = "/srv/project"

[commands."gh pr view"]
exposure = "read_only"
summary = "Show one pull request"
env_from = { GH_TOKEN = "MCPTOOLS_GH_READ_TOKEN" }
args = [{ one = { name = "number", kind = "number" } }]
```

```js
const { exitCode, stdout, stderr } = await gh_pr_view({ number: 12 });
```

- The tool name is the command path with every other character as `_`: `gh pr view` becomes `gh_pr_view`. Aliases work as calls but are not listed.
- `read_only` commands are read tools. `write` commands need `allowWrites: true`. `disabled` commands are not listed, and calling one is refused. `deny_tools` and the other operator lists apply to the tool name, also when an alias is called.
- A misspelled name gets suggestions and never runs a program.
- The result is `{ exitCode, stdout, stderr }`. A nonzero `exitCode` is a normal result. `stdout` stays text, so parse JSON in the script.
- Output over the limit, a timeout and a program ended by a signal are errors, never a partial result.
- The program is looked up in the absolute folders of the server's `PATH`. It gets none of the server's environment except `env_from`, and credential values are removed from its output.
- A file is skipped with a warning on stderr if it is invalid, its program is missing or inside an allowed root, or one of its names is already a tool. Other files still load.
- At startup the server runs `<binary> --version` once in the background, without credentials and for at most 5 seconds. A version other than `version` only gives a warning.

## Process limits

One `execute` run has four program slots; a fifth call waits. All its programs share the run's deadline and output limit, and stop when the run ends, times out or is cancelled. Calls outside `execute` have only the limits in `[sandbox]` and the shared `tool_timeout_secs`.

A helper that runs as another user, such as through a setuid program, can outlive the call unnoticed once the main program has exited. Do not enable commands that start one.

## Calls

`cli argv <binary> <command...> --input <json>` reads `cli/<binary>.toml` next to the [config file](mcp-server.md#upstream-gateway), by default `~/.config/mcptools/cli/<binary>.toml`. It refuses any file that `cli check` refuses, and unknown or disabled commands. Aliases print as the command they belong to.

| Input | JSON |
|-------|------|
| Name | Flag without dashes, long or short (`regexp` or `e`), or positional name (`PATH`) |
| Flag without a value | `true` or `false` |
| `literal`, `choice`, `file`, `directory` | text |
| `number` | whole number |
| arity `many` | list |
| arity `optional` on a flag | the value, or `true` for the flag alone |

- Order: command, fixed flags, caller flags in file order, `--` if `double_dash` is set and there are positionals, then positionals.
- Unknown names, unlisted choices and fixed flags are refused.
- A value may start with `-` only on an `equals` flag, or as a positional when `double_dash` is set.
- An optional positional cannot be left out when a later one is given.
- Every `ffprobe` call must supply at least one input file, as a positional or through `-i`.
- Paths must exist inside a root and print as absolute paths. Errors name the argument, never where a path or link leads.
- `default` only documents what the program does. It is never added to the arguments.
- `output` describes the output. Put a flag such as `--json` in `fixed` or `flags` to pass it.
