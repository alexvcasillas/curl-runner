---
"@curl-runner/cli": patch
---

**Synced collections keep syncing when opened offline**

The studio no longer forgets that a folder syncs with Cloud just because it can't reach the server.

- **Fixed:** opening a synced folder while offline used to show it as local only and drop your edits from the sync. It now shows `Offline · N changes waiting` and sends them once you're back online.
- **Improved:** signed out, the Share button now says `Sign in to share` instead of saying sharing is coming soon.
