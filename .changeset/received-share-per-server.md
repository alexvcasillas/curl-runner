---
"@curl-runner/cli": patch
---

**Received collections are tracked per server**

The studio now tells shared links apart by server and token, not token alone.

- **Fixed:** a link from another server that reuses a token your studio already knows no longer replaces your existing copy's record or sends its updates to that copy. Copies added with earlier versions keep working.
