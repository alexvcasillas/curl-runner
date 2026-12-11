---
"@curl-runner/cli": minor
---

**Let AI assistants drive the studio**

curl-runner studio can now act as an MCP server, so assistants such as Claude Code, Claude Desktop and Cursor can open collections, edit and run requests, sync and publish.

- **New:** `Settings › General › AI assistants` turns on a local, owner-only socket. It is off by default, and each program is asked once: `Allow once`, `Always allow` or `Deny`.
- **New:** tools for collections, files, runs, environments, sync, publish and share, and account settings. Secrets stay masked and paths stay inside the open collection.
- **New:** an `AI connected` badge shows in the title bar while an assistant is connected.
- **Fixed:** renaming a symlinked request file in the sidebar onto its own target no longer deletes the file.
