---
"@curl-runner/cli": patch
---

**Shared links open faster in the studio**

Opening a shared collection link no longer downloads the whole collection just to show its card.

- **Improved:** the link's card now carries the collection's inputs and top folders, so the studio fetches only the card. Older servers still work: the studio falls back to the snapshot.
