# Driving Claude Code from Flowba (stream-json)

Observed with Claude Code **2.1.336** on Windows (2026-12-03). Flowba runs one
headless child per session and talks to it in JSON lines. Anything not listed
here was not tested; do not rely on it.

## Launch
```
claude -p --input-format stream-json --output-format stream-json --verbose
       --include-partial-messages --forward-subagent-text
       --permission-prompt-tool stdio
       --permission-mode <mode> [--model <alias>] [--effort <level>]
       [--resume <session-id>] [--append-system-prompt <isolation prompt>]
```
- Modes Flowba offers: `default` (asks; `manual` is accepted as an alias and
  reported back as `default`), `acceptEdits`, `plan`, `auto`. Models: `fable`,
  `opus`, `sonnet`, `haiku` (omitted = Claude's default). Effort: `low`,
  `medium`, `high`, `xhigh`, `max` (omitted = Claude's default). Built by
  `claude_stream::launch_args`.
- `--verbose` is needed for `stream-json` output.
- Environment: `CLAUDE_CODE_ENABLE_TODO_TOOLS=1` (`claude_stream::launch_env`,
  left alone when the person set it). Headless mode leaves the step-list
  tools out: with 2.1.336 the `init` `tools` have no `TaskCreate`,
  `TaskUpdate`, `TaskList`, `TaskGet` (nor `TodoWrite`), so a hosted
  session never publishes a plan. The variable brings the `Task*` tools back
  and keeps the default set (verified: 116 -> 120 tools). `--tools` with an
  explicit list does the same, but `default` cannot be mixed with names, so
  it would have to name every built-in tool and would lose new ones; unknown
  names are ignored silently. `CLAUDE_CODE_ENABLE_TASKS=1` alone does not
  help.
- Keep **stdin open**: the child serves turns until stdin closes, then exits
  with code 0. Closing stdin is the clean shutdown.
- `--permission-prompt-tool stdio` is what makes Claude Code ask Flowba.
  Without it (`--permission-prompts host` alone) a tool that needs permission
  is **denied silently** ("you haven't granted it yet"): no request arrives.
- Read-only commands such as `echo` may be allowed by the user's own
  settings and never ask.
- The user's hooks run inside the child too (SessionStart, tools...), so
  Flowba's own hook records these sessions like any other. Hook output shows
  up as `system` events with `subtype` `hook_started` / `hook_response`
  (ignore them).

## Flowba -> Claude (stdin, one JSON per line)
- A user message:
  `{"type":"user","message":{"role":"user","content":"text"}}`
- Answer a permission request (allow):
  `{"type":"control_response","response":{"subtype":"success","request_id":"<id>","response":{"behavior":"allow","updatedInput":<the request's input>}}}`
- Deny: same, with `"response":{"behavior":"deny","message":"why"}`. Claude
  receives the message as the tool result (`is_error: true`) and the turn's
  `result` lists it under `permission_denials`.
- Allow and stop asking for this kind of action in this session: the allow
  response also carries `"updatedPermissions": <the request's
  permission_suggestions>`. Verified: after one such answer a second `Write`
  in the same turn did not ask. Only offered when the request has
  suggestions.
- Interrupt the running turn:
  `{"type":"control_request","request_id":"<id>","request":{"subtype":"interrupt"}}`
  Answers at once with `control_response` (`still_queued: []`); the turn ends
  with a `result` whose `stop_reason` is `null`. The process **stays alive**
  for the next message.
- Change the permission mode / model of the running session (checked
  2026-12-04, no message needed, answers `control_response` success):
  `{"type":"control_request","request_id":"<id>","request":{"subtype":"set_permission_mode","mode":"plan"}}`
  `{"type":"control_request","request_id":"<id>","request":{"subtype":"set_model","model":"fable"}}`
  (`"default"` goes back to Claude's own model). A mode change is followed by
  a `system` / `status` event with the new `permissionMode`.
- Change the effort: there is **no** `set_effort` (answers
  `control_response` with `subtype: "error"`, `unsupported_request`); the flag
  settings take it:
  `{"type":"control_request","request_id":"<id>","request":{"subtype":"apply_flag_settings","settings":{"effortLevel":"high"}}}`
  (`null` = Claude's default).
- A refused control request answers
  `{"type":"control_response","response":{"subtype":"error","request_id":"<id>","error":"..."}}`;
  Flowba writes those to `logs/claude.log`.

## Claude -> Flowba (stdout)
| `type` | meaning |
|---|---|
| `system` / `init` | first event: `session_id`, `cwd`, `tools`, model |
| `system` / `status` | `permissionMode` is the mode now in force (Claude changes it by itself, e.g. leaving plan mode); other fields ignored |
| `system` / `hook_*`, `commands_changed` | ignore |
| `stream_event` | partial output; `event.type` is `message_start`, `content_block_start`, `content_block_delta` (`delta.type` `text_delta` with `text`), `content_block_stop`, `message_delta` (has `stop_reason`), `message_stop` |
| `assistant` | a complete message; `message.content[]` blocks: `text`, `thinking` (empty text), `tool_use` (`id`, `name`, `input`) |
| `user` | tool results: `message.content[]` block `tool_result` (`tool_use_id`, `content`, `is_error`); `tool_use_result` is the structured result of the line's call (one `tool_result` per line in practice), e.g. `{"task":{"id":"1","subject":..}}` for `TaskCreate`, `{"success":true,"taskId":"1",..}` for `TaskUpdate` |
| `control_request` | Claude asks Flowba; see below |
| `rate_limit_event` | ignore |
| `result` | turn finished: `subtype`, `is_error`, `result`, `session_id`, `total_cost_usd`, `permission_denials[]`, `stop_reason` |

Every event carries `session_id`.

### Permission request
```
{"type":"control_request","request_id":"<id>","request":{
  "subtype":"can_use_tool","tool_name":"Write","display_name":"Write",
  "input":{...tool input...},"description":"spike.txt",
  "permission_suggestions":[{"type":"setMode","mode":"acceptEdits","destination":"session"}],
  "tool_use_id":"toolu_..."}}
```
Answer with the `control_response` above, using the same `request_id`.
`permission_suggestions` are the "allow always" options Claude offers.

### Sub-agents (checked 2026-12-04, Haiku, `Agent` tool)
The main agent's `tool_use` with `name: "Agent"` (input `description`,
`subagent_type`, `prompt`) launches it. Its `id` ties everything together:
- `system` / `task_started`: `task_id`, `tool_use_id`, `description`,
  `subagent_type`, `is_backgrounded` (true even for a plain call).
- `system` / `task_progress`: `tool_use_id`, `description` (what it does now,
  e.g. `Finding *`), `usage` {`total_tokens`, `tool_uses`, `duration_ms`},
  `last_tool_name`.
- `system` / `task_notification`: `tool_use_id`, `status` (`completed`...),
  `summary` (its report), `usage`.
- `task_updated`, `task_summary`, `background_tasks_changed`: ignored.
- Its own `assistant` / `user` / `stream_event` lines carry
  `parent_tool_use_id` = that id (plus `agent_id`). With
  `--forward-subagent-text` its text blocks arrive too. Flowba keeps them out
  of the main answer; it reads only their `tool_use` ids (to tell which
  sub-agent asks for a permission) and their text.
- Because it runs in the background, the main turn may end (`result`) while
  the sub-agent works; when it finishes Claude starts **another turn by
  itself**, with no user message (a second `init` and `result`).
- A recorded run (trimmed) is `tests/fixtures/claude_subagent.jsonl`.

### Worktrees (checked 2026-12-04, Haiku, `EnterWorktree`)
A session in a git repository gets `--append-system-prompt` with
`claude_stream::ISOLATION_PROMPT`: before its first change to the code,
Claude calls `EnterWorktree` with a kebab-case name for the task. Flowba
never makes the branch itself.
- `EnterWorktree` is a deferred tool in headless mode too (Claude loads it
  with `ToolSearch` first) and asks **no permission**.
- It creates `<repo>/.claude/worktrees/<name>` on branch `worktree-<name>`
  from HEAD, **locked**, and moves the session there: later tools and
  `pwd` run in it.
- Its `user` line carries `tool_use_result` {`worktreePath`,
  `worktreeBranch`, `message`} → `WorktreeEntered`. Flowba records it as the
  session's worktree and adds `.claude/worktrees/` to `.git/info/exclude`
  (the folder would otherwise show as untracked in the main checkout).
- `--resume` from the repository puts the session **back in its worktree**
  (`init` reports the worktree as `cwd`), so Continuar starts in the
  repository root.
- Removing it needs `git worktree remove --force --force` (locked); a folder
  deleted by hand must be unlocked before `git worktree prune`.
- `ExitWorktree` is not handled: Flowba keeps the record until the branch is
  removed.

## Findings that shape the design
- One process = one conversation; many turns, memory kept (asked to remember a
  number, then asked for it: correct).
- The turn ends with `result`; show "ready" then, not on process exit.
- Allow, deny and interrupt all behave as above; the file was written only
  after allow.
- Fixtures taken from real output (paths shortened) are in
  `tests/fixtures/claude_stream.jsonl`.
