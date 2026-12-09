---
"@curl-runner/cli": patch
---

**Studio sign-in checks where the callback came from**

The studio only finishes a browser sign-in that it started itself.

- **Fixed:** each sign-in now carries a random `state` that the dashboard sends back with the `curl-runner://` link. The studio turns down links with a missing or different `state`, so a page can't sign your studio in to another account while a sign-in is pending. Self-hosted servers need the dashboard from this release for studio sign-in.
