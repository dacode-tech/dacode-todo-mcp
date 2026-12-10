# dacode-todo-mcp

> **Purpose**: a deterministic task-graph MCP server — markdown TODO
> boards become typed, queryable graphs, and "what is next in repo X
> under epic Y" becomes a protocol call instead of a prose parse.

## What this is

Three sibling projects (dacode, camera, ikvm-html) each run a markdown
task board with real semantics — stable ids, decisions that gate
milestones, evidence-backed closure. Those boards are excellent audit
trails and poor query surfaces: every question is a prose parse, and
two readers can disagree about the answer.

This server keeps the semantics and makes the questions
machine-answerable. Tasks are typed nodes (`task`, `gate`, `finding`,
`debt`); dependencies are typed `blocks` edges (cycle-checked at write
time); decisions are dossiers that gate the work they block; waves
group tasks across epics for parallel worktree lanes; handovers record
a session's state against an epic or a wave; every
mutation is validated against a closure discipline — closing a task
without evidence is an error, blocking one without a note is an error,
signing a decision without a resolution is an error. The board's
culture becomes the API's contract.

Determinism is the product property: the same store state answers
byte-identically across runs, every returned list carries a documented
total order, and the on-disk format is pinned by golden files. One
binary, three crates — `todo-domain` (the pure graph, no I/O),
`todo-store` (the JSONL engine behind a single `Store` trait), and
`todo-mcp` (the server binary, which also carries the tool CLI as
subcommands: `progress`, `refresh`, `serve`, and the
`dump`/`verify`/`repair` inspector).

## Installing

Releases ship static Linux binaries (x86_64, aarch64 — any distro) as
tarballs and as `.deb`/`.rpm` packages, and a macOS Apple Silicon
binary. Windows is not supported yet (decision D28 — use WSL2 with the
Linux build).

```sh
curl -fsSL https://github.com/dacode-tech/dacode-todo-mcp/releases/latest/download/install.sh | sh
```

The script picks the tarball for the host, verifies it against the
release's `SHA256SUMS`, installs `~/.local/bin/todo-mcp` by rename
(the discipline below), signals a running daemon so it restarts on the
new binary, and prints the opencode `mcp` entry — global and
per-repository — reporting instead when your global config already has
one. It never writes a config. Knobs: `TODO_MCP_VERSION=v0.2.1` pins a
release, `TODO_MCP_INSTALL_DIR` moves the binary, `TODO_MCP_ROOT`
changes the store root in the printed entry, `TODO_MCP_NO_RESTART=1`
leaves the daemon alone; the script runs under any POSIX `sh` with
`curl` or `wget`.

Debian/Ubuntu and Fedora/RHEL — the packages install
`/usr/bin/todo-mcp` with no dependencies, so one package per
architecture fits every release of the family (`arm64`/`aarch64` for
ARM). There is no apt/yum repository: upgrade by installing the next
release's package, which stops the running daemons so the open
sessions respawn them from the new binary.

```sh
v=<version>         # from the releases page, e.g. 0.2.1 or 0.2.2-rc1
pkg=$(printf '%s' "$v" | tr - '~')   # package files spell -rc1 as ~rc1
base=https://github.com/dacode-tech/dacode-todo-mcp/releases/download/v$v

# Debian, Ubuntu
curl -fLO "$base/todo-mcp_${pkg}-1_amd64.deb"
sudo apt install "./todo-mcp_${pkg}-1_amd64.deb"

# Fedora, RHEL/Rocky/Alma 8+
sudo dnf install "$base/todo-mcp-${pkg}-1.x86_64.rpm"
```

A package-installed `/usr/bin/todo-mcp` and a script-installed
`~/.local/bin/todo-mcp` are independent; keep one — the opencode entry
runs whichever comes first on `PATH`.

Homebrew (macOS arm64, Linux) — once the `dacode-tech/homebrew-tap`
tap is published; until then use the script or a package:

```sh
brew install dacode-tech/tap/todo-mcp
```

After a `brew upgrade` on macOS, restart the daemon yourself —
`pkill -TERM -f 'todo-mcp .*--daemon'` — and open sessions reconnect
to the new binary. On Linux, close the open sessions first, then
restart the daemon: there the sessions started before the upgrade
would respawn the daemon from the old keg, which the upgrade removed
(U92).

Manually: download the tarball and `SHA256SUMS` from the
[releases page](https://github.com/dacode-tech/dacode-todo-mcp/releases),
check the sum, and copy `todo-mcp` into place by rename as below. If
macOS refuses a browser-downloaded copy, clear the quarantine flag —
`xattr -d com.apple.quarantine todo-mcp`; the install script and
Homebrew do not set it.

## Wiring it into opencode

From a checkout, build the release binary and install a stable copy —
the config names the copy, not the checkout's `target/` (which `cargo
clean` deletes).
The copy lands via a fresh inode (cp to a temp name, then `mv`), never
`cp` in place: on macOS, a signed binary modified in place while any
process executes it — the daemon, normally — leaves every NEW
execution SIGKILL'd on a stale code-signature cache:

```sh
cargo build --release -p todo-mcp
cp target/release/todo-mcp ~/.local/bin/todo-mcp.next
mv ~/.local/bin/todo-mcp.next ~/.local/bin/todo-mcp
```

Then add an `mcp` entry to your global opencode config
(`~/.config/opencode/opencode.jsonc`). The command names the
`todo-mcp` on your `PATH`, and the root's leading `~` expands against
`HOME` in the server itself — no user-specific path anywhere in the
entry, so the same shape works verbatim in a committed per-project
config:

```jsonc
"todo-mcp": {
  "type": "local",
  "command": [
    "todo-mcp",
    "--root",
    "~/.local/share/dacode-todo"
  ],
  "enabled": true
}
```

Updating it is the same commands plus one signal: replace the binary,
then SIGTERM the daemon (`pkill -TERM -f 'todo-mcp .* --daemon'`, or
the pid from `ps`). The rename leaves the running daemon on its old
inode, undisturbed, and the signal ends it gracefully: in-flight
queries are answered through the drain, the connections break at the
drain's bound, and every shim reconnects on its own — respawning the
daemon from the installed path, which now names the new inode. No
session restarts, no restart sweep: the client never learns the
connection broke (the shim re-initializes the daemon-side session on
the client's behalf), and a query sent during the reconnect window is
answered once it completes. The live view moves with the daemon — the
listener is the daemon's own, so the restart serves the new binary's
pages and the old wait-for-sessions-to-exit lag is gone. The
staleness tradeoff is deliberate and documented in the entry's
comment in the live config: the installed copy goes stale after pulls
until re-copied, and the store-format version gate
(`version_mismatch`) makes a too-old binary refuse a newer store
rather than guessing.

A per-project mcp entry may pass a default repo slug (the `--repo`
flag), and absent one the server derives the default from the directory
the client spawns it in — the registered checkout that is the longest
component-wise ancestor-or-equal of the working directory. Explicit
tool parameters always win: parameter > flag > cwd.

## Where the data lives

Under `~/.local/share/dacode-todo/` (the same path on macOS; no XDG
relocation game): one `registry.json` holding the repo list and the
slug→store mapping, plus `repos/<slug>/` per repository — an
append-only `event-log.jsonl` and its covering snapshot. Local,
non-relational, no cross-project shared database; cross-repo queries
iterate the registry and open per-repo stores.

Inspect a store without any MCP client (the installed binary; the repo
resolves `--repo` over the working-directory match):

```sh
todo-mcp dump   --root ~/.local/share/dacode-todo --repo dacode
todo-mcp verify --root ~/.local/share/dacode-todo --repo dacode
todo-mcp repair --root ~/.local/share/dacode-todo --repo dacode --dry-run
```

## The tool surface

Thirty-four tools over stdio, grouped: the registry
(`repo_register`/`repo_list`/`repo_show`/`repo_set_path`), epics, waves
(`wave_add`/`wave_list`/`wave_update` — the repo-scoped parallel-work
grouping, one optional wave per task), task CRUD and listing
(`task_list` filters by epic, wave, status, kind and
deferred-readiness, each row carrying its `blocked_by` blockers), the
`blocks`/`relates` edges (`task_link`/`task_unlink`), the questions the
system exists for (`next_task`, `next_items`, `status_summary` — each
taking an optional `wave` beside `epic`), decision dossiers, handover
recordings (`handover_add`/`handover_show`/`handover_list` — the
five-field session state, scoped to an epic or a wave), `search` (a
Rust regex over open and closed tasks and recorded handovers, with
optional field prefixes, canonical order and bounded snippets),
registered documents for stable citation, `graph_show` (a complete
handover dump of the graph), `import_md`, and the opt-in rewards
reflection (`reward_reflect`).
Writes return the new state, so a client never needs a
read-after-write round trip; errors are structured data with stable
codes, never bare strings.

**Work streams**: every selection tool takes an `epic` parameter, and
the selection tools plus `graph_show` take an optional `wave` beside
it — the two AND when both are given, for parallel worktree lanes. The
server's base instructions (delivered at initialize, so every session
of every adopted repo receives them) carry the rule — a session
assigned one epic passes it on every selection call, and parallel
sessions scoped to different epics of one repository never cross.
There is deliberately no flag or server-side default: the global mcp
entry serves every session the same command, so a flag cannot vary per
session.

**Tool failures**: the same base instructions carry the recovery rule.
Tool arguments are strict JSON — every string value quoted, enum
spellings exactly as the schema lists them (`high`/`medium`/`low`,
`in_work`, …). A failed call's error text is the remedy: argument
faults name the missing or unknown field, a misspelled value's
expected variants; a JSON parse error from the client means the
arguments were not valid JSON — an unquoted value, the value itself
usually right — so quote it. Correct the arguments and retry once;
the same failure twice means stop and tell the user — never work
around the tracker by editing files or guessing state.

The authoritative table — every tool, its parameters, the error code
list — is [docs/todo-mcp-design.md](docs/todo-mcp-design.md) §6. The
README groups; the spec is the contract.

## Adopting a repository

Register the repo (the path is its checkout — the importer reads the
board from there), import its board, verify, then cut over:

```jsonc
// repo_register: { "slug": "myrepo", "name": "myrepo", "path": "/abs/checkout" }
// import_md:     { "repo": "myrepo", "dialect": "dacode" }
```

The importer maps a board once, read-only: milestones and epics-in-prose
become epics, `U` items become tasks (status from the checkbox and
strikethrough state), open decisions become decision nodes with `blocks`
edges to the work they gate, dependency prose becomes edges where
mechanical. Importing in board id order reproduces the board's
numbering — `U1`…`Un` stays `U1`…`Un`.

Dialects: `dacode` (the three-file board under `docs/implementation/`,
pinned by a synthetic dacode-dialect fixture under
`crates/todo-mcp/tests/fixtures/`), `camera`, `ikvm-html`,
`ipmi-collector`, and `dacode-todo-mcp` (this repo's own board). Live
boards are never copied into this repository: the importer reads them
from their checkouts at import time, so the board stays the source of
record for prose the server does not model.

After an import is verified against its board, the server is that
repo's query surface and the markdown keeps the narrative — session
logs stay files. There is no live two-way sync: re-run `import_md`
after the board moves (the importer refuses a non-empty graph; the
   refresh is a re-register plus re-import — `todo-mcp refresh --root
   <root> --repo <slug>`).

### The cutover: making the server the tracker of record

The import leaves the board as the tracker. When a repo is ready to
switch, the playbook:

1. **Refresh before archiving** — the store must match the board's
   final state by construction, not by inference: `todo-mcp refresh
   --root <root> --repo <slug>` (a re-register plus re-import; it
   refuses once the board files are gone). Verify with `todo-mcp
   verify --root <root> --repo <slug>`.
2. **Back the board up beside the store** —
   `~/.local/share/dacode-todo/board-backup/<slug>/<date>/`, the board
   files copied byte-identical. The pre-cutover state now survives
   outside every repo.
3. **Retire the board in-repo** — remove the board files from the
   working set: `git mv` them to an archive directory (git records
   100% renames) or `git rm` them once the backup holds. Either way
   agents never read them again.
4. **Rewire the harness** — `todo-mcp*: allow` plus `todowrite: deny`
   on the working roles' front matter; the server is served by the
   global mcp entry, so no project entry (it would shadow the global
   one).
5. **Rewrite the instructions** — AGENTS.md's tracking sections, the
   agent prompts, the knowledge files: the cold start becomes
   `handover_show` → `decision_list` / `next_task` /
   `status_summary`; the exit gate becomes the store moving with
   evidence. Retire the board-reading commands and skill with the
   board.
6. **Record per-epic handovers in the store** — `handover_add` against
   the epic's scope, one recording per session: sessions are
   epic-scoped (the work-stream rule), so the recording a cold session
   reads first is its own epic's (`handover_show`; `handover_list`
   shows every scope). The recording carries the work-stream state in
   the handover shape (workspace, landed, next step, blocked on the
   user, unverified), written at the end of every session working that
   epic. A repo that predates D33's handover nodes may carry per-epic
   `docs/implementation/handover/E<n>.md` files: migrate the latest
   entry per file once and freeze them — this repo did (H1–H11,
   2026-12-09) — after which the files are history and the store is the
   handover source. A repo-level `HANDOVER.md`, where one exists,
   reduces to the stable onboarding — the wiring, the tool surface, the
   id vocabulary. The frozen files are not doc nodes and are not cited:
   the convention is carried by the base instructions and the repo's
   AGENTS.md. The id vocabulary lives in the onboarding
   layer: the store's task ids are the server's own numbering (a
   gapped board register cannot be reproduced), pre-cutover nodes
   carry `board:<id>` in `references`, and new work takes the next
   server id.
7. **Smoke** — a real opencode session in that repo driving the cold
   start end to end: the latest handover recording read, the server
   queried, the quick gates run, `next_task` answering the current
   work, every `todo-mcp_*` call allowed by the role override.

Two traps worth writing into the adopted repo's HANDOVER, both
measured: the harness mangles enum-typed MCP tool params (`status`,
`edge`, `kind` — reads are unaffected; enum-carrying writes fall back
to the server's stdio interface), and a stdio one-shot client can
leave its server process alive holding the store's write lock
(`ps aux | grep todo-mcp`; kill the orphans, not the opencode
children).

### Handover instructions in an adopted repo (D33)

A repo already on the store but carrying pre-D33 instructions still
says "append the handover to `docs/implementation/handover/E<n>.md`".
Replace that paragraph with this block. The cadence is unchanged —
produce at the end of the session, consume at cold start, report the
same five fields in chat — only the medium moves:

> **Handover.** At cold start, call `handover_show` with the live
> epic's id (or the wave's id): the latest recording per scope is
> current, and `handover_list` lists every scope. At session end, call
> `handover_add` against exactly one scope — the epic, or the wave for
> cross-epic work — with `workspace`, `landed`, `next_step`,
> `blocked_on` and `unverified`, and report the same five fields to the
> user. The `docs/implementation/handover/E<n>.md` files are frozen
> history after the one-time migration; never append to them.

The one-time migration per repo: upgrade to v0.2.0+ (the handover
tools), back up the data root, `handover_add` the latest entry from
each `E<n>.md` once, then freeze the files. `import_md` does not
migrate handovers. Once the binary carrying `search` is installed
(v0.2.1), add the duplicate check: before recording a follow-up,
finding or debt, search a distinctive phrase over tasks (closed
included) and handovers; update, link or close an existing node
instead of creating a near-duplicate.

## The progress page

`todo-mcp progress` renders the tracked graph to a page and a JSON
twin: the static invocation writes the rendered repo's
`.agents/cache/progress.{html,json}`, `--json` prints the document,
`--repo` renders another registered repo, and the render reads the
store lock-free (D19) — it works while a live session server holds
the write lock. `todo-mcp refresh` re-imports a board after it moves
(the store is a derived cache of the board until that repo cuts
over). The page is served live on 127.0.0.1 by `todo-mcp serve` — a
fresh render per request, the port published to `<root>/serve.port` —
and every session's server ensures that listener itself (D13), so the
page is up while at least one session (or a manual `serve`) is alive;
`serve --open` is the live view's discovery — it attaches to the
listener (or binds it) and opens the page.

## Verifying the wiring

The honest test is following this section on the machine that runs the
server:

```sh
cargo build --release -p todo-mcp
todo-mcp verify --root ~/.local/share/dacode-todo --repo dacode
todo-mcp progress --root ~/.local/share/dacode-todo --no-write
```

Green looks like `verify` exiting 0 with `status ok` and the render
printing the totals. Both answers hold while the daemon holds a
store's write handle (armed by a write tool call from any session —
the single-writer lock discipline, and the handle is cached for the
daemon's lifetime): the render reads lock-free, and `verify` answers
through the same lock-free read (D19) — the committed prefix, the
same report. The one reading that differs: beside a live writer an
unterminated final log line is an append in flight, not damage — the
torn-tail fault is reported only when no writer holds the handle,
which is when `verify`'s strict whole-log open runs. From inside
opencode, the equivalent is asking the agent for `repo_list` — the
tracked repos with their checkout paths.

## Reading more

- [docs/todo-mcp-design.md](docs/todo-mcp-design.md) — the spec,
  normative throughout: the domain model, the storage format, the tool
  surface, the determinism discipline.
- [docs/implementation/handover/](docs/implementation/handover/) — the
  frozen per-epic handover history (migrated into the store's H nodes;
  `handover_show` answers the live state). The store is the tracker of
  record; the pre-cutover markdown board is not part of the public tree.
- [docs/implementation/decisions.md](docs/implementation/decisions.md)
  — the sign-off record for every design decision.
- [AGENTS.md](AGENTS.md) — repository-wide instructions for agents
  working in this checkout.

## License

Dual-licensed under [MIT](LICENSE-MIT) or
[Apache-2.0](LICENSE-Apache-2.0) — your choice.
