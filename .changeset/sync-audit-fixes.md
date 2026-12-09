---
"@curl-runner/cli": patch
---

**Studio sync handles deletions, odd file names and big files**

Fixes from an end-to-end run of two-way sync with two teammates against a real server.

- **Fixed:** deleting a file a teammate had changed on the server now shows a conflict, so you choose between your deletion and their edit. Before, their copy came back without asking.
- **Fixed:** a file the server can't store (a name with `:` or `?`, `con.yaml`, a folder ending in a space, a NUL byte) now stays local and the rest of the collection syncs. Before, one such file stopped every sync.
- **Fixed:** a synced file that grows past 1 MB stays local instead of turning into a conflict that couldn't be resolved.
