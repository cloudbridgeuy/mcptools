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
| `version_args` | Arguments that print the version (default `["--version"]`). The first is `version`, `--version`, `-version`, `-V` or `-v`; every later one starts with `-` |
| `flags[].required` | A call without this flag, or with a blank value, is refused (default `false`) |
| `kind` | `literal`, `file`, `directory`, `number`, `json_object` or `{ choice = [...] }`. `free` and `path` mean unreviewed |
| `fixed[].value` | `literal`, `file`, `directory`, `number` or `choice`. `free` and `path` mean unreviewed |
| `equals` | Long flags reviewed as accepting `--flag=value` |
| `double_dash` | The program accepts `--` before positionals |
| `no_subcommands` | The operator declares that the command has no subcommands (default `false`). The help parser never sets it |
| `allow_restricted` | Opts in to a restricted command whose restriction can be lifted (default `false`). See [Restricted commands](#restricted-commands) |
| `env_from` | Child variable to host variable, such as `{ GH_TOKEN = "MCPTOOLS_GH_READ_TOKEN" }`. Names only, never the value |
| `[sandbox]` | `allowed_roots` and `cwd`, required once any command is enabled |
| `[sandbox].inherit_env` | Server variables passed to calls and to the version check, such as `["HOME"]` (default none) |
| `[sandbox].timeout_secs` | Longest run, 1 to 30 (default 30) |
| `[sandbox].output_bytes` | Most bytes across stdout and stderr, 1 to 262144 (default 262144) |

## Checks

- An alias may not equal another command's path or another command's alias.
- Disabled commands only need to load. Every other check except those on `[sandbox]` applies to enabled commands only.
- Enabled commands may not use `passthrough`, `free` or `path`.
- A flag with an optional value, or a fixed value starting with `-`, must be listed in `equals`.
- `fd`, `rg`, `gh`, `ffprobe` and `ffmpeg` have extra rules in `crates/core/src/cli/review.rs`. Restricted commands are listed in the table in `crates/core/src/cli/restrictions.rs`. A write grant does not lift either.
- `gh auth status` may not use `-t` / `--show-token`, which prints the token. `rex new`, `rex run`, `rex do` and nested forms such as `rex window new` always fail, because they can start a shell. See [Rex](#rex).
- A `literal`, `choice` or `json_object` positional could name a subcommand, so it is refused when another command in the file, enabled or disabled, has a path or alias that extends this command's path or aliases. `double_dash` and `no_subcommands` do not lift this.
- For every program except `fd`, `rg` and `ffprobe`, which have no subcommands, a `literal`, `choice` or `json_object` positional also needs `no_subcommands = true`. This includes `gh` and `rex`, and the declaration lifts none of their other rules. `file`, `directory` and `number` positionals do not need it.
- Every enabled `rg` command needs a fixed `--no-config` without a value, because a config file could turn on `--pre`.
- `ffprobe` accepts only the listed flags and formats, each declared with one spelling, not two. It may not use `equals`, because it takes values as separate arguments. Every enabled `ffmpeg` command fails.

- `env_from` may map only `GH_TOKEN`, and only for `gh`. A call fails before the program starts if the host value is empty, has spaces around it or holds control characters.
- `inherit_env` may not list a name that starts with `LD_` or `DYLD_`, has `TOKEN`, `KEY`, `SECRET` or `PASSWORD` between underscores, or is a child variable in `env_from`. Inherited values are not removed from the output, so credentials belong in `env_from`. `gh` may not use `inherit_env`, because it would pick up your own login or settings.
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
- The program is looked up in the absolute folders of the server's `PATH`. It gets none of the server's environment except `env_from` and `inherit_env`. If an `inherit_env` variable is unset or empty, the program is not started and the error names the variable. `env_from` values are removed from the output; `inherit_env` values are not.
- A file is skipped with a warning on stderr if it is invalid, its program is missing or inside an allowed root, or one of its names is already a tool. Other files still load.
- At startup the server runs the program with `version_args` once in the background, without credentials and for at most 5 seconds. A version other than `version` only gives a warning.

## Restricted commands

Some commands are refused even with a write grant. The table in `crates/core/src/cli/restrictions.rs` lists them. For a few, `allow_restricted = true` lifts the restriction if the command also meets the conditions in the table; `cli check` names each missing one. The setting is refused on every other command, and an alias never gets it. Today only `rex` has entries.

## Rex

**Risk:** `rex send` types into a real terminal. Whoever can call it can run any command as you, outside the sandbox: `allowed_roots`, the time limit and the output limit do not apply to what the terminal runs. `rex send-key`, `rex split` and the floating layer carry a similar risk, and `rex capture` shows everything on the screen, secrets included. `allowWrites` is not a barrier, because the caller sets it itself. Enable these commands only if you trust every agent that uses this server.

`rex` needs `version_args = ["version"]`, and `inherit_env = ["HOME"]` to find its server. `allow_restricted = true` is accepted only on these commands, and each must have `exposure = "write"`, `rex capture` included:

| Command | Extra rules |
|---------|-------------|
| `rex capture`, `rex send`, `rex send-key` | Need one `-b, --block` flag with one `literal` or `choice` value, exposed with `required = true` or fixed. Without it `rex` could use the focused block, which may be the one you are typing in |
| `rex split` | Same block rule. No positionals, and no `--shell`, `--env`, `--interactive` or `--wait` |
| `rex api call session.new_layer` | One required `json_object` positional. The method is part of the command path, so the caller cannot change it |

- `do`, `run`, `cp`, `open`, `new`, `server`, every other API method and `-S, --server` stay refused, also as an alias or as a `block`, `window` or `session` form.
- `--autostart=false` must be fixed on every `rex` command.
- On these commands, a switch with a value, such as `--focus=false`, must be listed in `equals`.
- `rex send` without `TEXT` reads an empty input, never the server's. `TEXT` gets no newline; call `rex_send_key` with `enter` afterwards.

```toml
binary = "rex"
version = "1.0.1"
version_args = ["version"]

[sandbox]
allowed_roots = ["/srv/project"]
cwd = "/srv/project"
inherit_env = ["HOME"]

[commands."rex ls"]
exposure = "read_only"
summary = "List sessions"
equals = ["--autostart"]
fixed = [{ flag = "--autostart", value = { choice = "false" } }, { flag = "--json" }]

[commands."rex block ls"]
exposure = "read_only"
summary = "List the blocks of a session"
equals = ["--autostart"]
fixed = [{ flag = "--autostart", value = { choice = "false" } }, { flag = "--json" }]
flags = [{ name = "-s, --session", value = { name = "SESSION", kind = "literal" } }]

[commands."rex capture"]
exposure = "write"
allow_restricted = true
summary = "Print the screen and scrollback of a block"
equals = ["--autostart"]
fixed = [{ flag = "--autostart", value = { choice = "false" } }]
flags = [
  { name = "-b, --block", required = true, value = { name = "BLOCK", kind = "literal" } },
  { name = "--trim" },
  { name = "--unwrap" },
]

[commands."rex send"]
exposure = "write"
allow_restricted = true
summary = "Type text into a block"
double_dash = true
no_subcommands = true
equals = ["--autostart"]
fixed = [{ flag = "--autostart", value = { choice = "false" } }]
flags = [{ name = "-b, --block", required = true, value = { name = "BLOCK", kind = "literal" } }]
args = [{ one = { name = "TEXT", kind = "literal" } }]

[commands."rex send-key"]
exposure = "write"
allow_restricted = true
summary = "Press keys in a block, such as enter or ctrl+c"
no_subcommands = true
equals = ["--autostart"]
fixed = [{ flag = "--autostart", value = { choice = "false" } }]
flags = [{ name = "-b, --block", required = true, value = { name = "BLOCK", kind = "literal" } }]
args = [{ one = { name = "KEY", kind = "literal", arity = "many" } }]

[commands."rex split"]
exposure = "write"
allow_restricted = true
summary = "Open a shell next to a block"
equals = ["--autostart", "--focus"]
fixed = [
  { flag = "--autostart", value = { choice = "false" } },
  { flag = "--focus", value = { choice = "false" } },
  { flag = "--json" },
]
flags = [
  { name = "-b, --block", required = true, value = { name = "BLOCK", kind = "literal" } },
  { name = "--split", value = { name = "DIRECTION", kind = { choice = ["right", "left", "above", "below"] } } },
  { name = "--ratio", value = { name = "PCT", kind = "number" } },
  { name = "-c, --cwd", value = { name = "DIR", kind = "directory" } },
  { name = "--label", value = { name = "TEXT", kind = "literal" } },
]

[commands."rex api call session.new_layer"]
exposure = "write"
allow_restricted = true
summary = "Open a floating layer of new blocks"
no_subcommands = true
equals = ["--autostart"]
fixed = [{ flag = "--autostart", value = { choice = "false" } }]
args = [{ one = { name = "ARGS", kind = "json_object" } }]
```

Pass `allowWrites: true` to `execute` itself, next to `code`. Inside a call it is an unknown argument and the call fails.

```js
await rex_send({ block: "logs", TEXT: "make test" });
await rex_send_key({ block: "logs", KEY: ["enter"] });
await rex_api_call_session_new_layer({
  ARGS: JSON.stringify({
    session_id: "session:<uuid>",
    bounds: [0.1, 0.1, 0.8, 0.6],
    layout: { block: { flavor: "com.superlogical.terminal.shell", label: "scratch" } },
  }),
});
```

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
| `json_object` | text holding one JSON object. `@file`, `-`, lists and invalid JSON are refused |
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
