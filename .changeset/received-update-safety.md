---
"@curl-runner/cli": patch
---

**Safer updates of shared collections in the studio**

Updating a received collection to a teammate's new version no longer risks losing an edit or leaving a half-done folder behind.

- **Fixed:** saving while an update is being applied is held: the tab stays unsaved and saving again a moment later keeps the edit. Before, the save went into the folder being replaced.
- **Fixed:** if the studio quit in the middle of an update, it puts your copy back on the next launch and clears the leftover hidden folders.
- **Fixed:** a version you just updated to is no longer offered again.
- **Improved:** **Duplicate to my workspace** copies files in the background, so a large collection doesn't freeze the window.
