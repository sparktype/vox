---
name: vox-install
description: 'Install or repair the vox daemon (VoxCPM2 48kHz streaming), MCP tools (speak/install), and Claude/Codex/Grok host wiring. Prefer MCP install tool when available.'
---

# vox-install

## Preferred (when MCP already works)

Call MCP tool `install` on server `vox`:

- Claude: `mcp__vox__install`
- Grok: `vox__install` (`search_tool` / `use_tool`)
- Codex: tool `install` on server `vox`

Arguments:

- `hosts`: required array of the hosts to repair — `"claude"`, `"codex"`, `"grok"`, `"gemini"`
- `repair`: boolean, default **true**

Examples:
- Codex only: `{ "hosts": ["codex"], "repair": true }`
- Claude only: `{ "hosts": ["claude"], "repair": true }`
- Grok only: `{ "hosts": ["grok"], "repair": true }`

Use `status` to diagnose Vox. Select the hosts the user wants to repair and follow the returned `hostActions` and `nextStep`.

Then refresh the host (Codex/Claude: restart; Grok: `/mcps`). In Codex, review vox in `/hooks` (App: Review hooks); never write trust hashes on the user's behalf.

## Shell (first install or MCP timeout)

```bash
vox install --codex --repair
# other hosts: --claude | --grok; omit flags only for all hosts
```

Or use the installed binary: `'vox' install --codex --repair`. Keep the same `CODEX_HOME` for install, doctor and uninstall; default is `~/.codex`. Shared skills remain in `~/.agents/skills`.

## After install

1. **Run `vox init` right after install** (needs `uv`; builds the voice runtime and downloads the model, several GB). Until it finishes the daemon stays parked and nothing is spoken. The install result says "다음으로 `vox init`을 실행해 주세요." (MCP: `nextStep`) when the runtime is not ready
2. LaunchAgent running `vox daemon`; host MCP registration for `vox`
3. Skills: vox-install, vox-speak
4. Tools: speak + install (Grok: `vox__speak` / `vox__install`)
5. Check with `vox doctor`