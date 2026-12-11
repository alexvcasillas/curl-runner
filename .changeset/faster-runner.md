---
"@curl-runner/cli": minor
---

**A faster runner**

Measured speed-ups across the CLI, from a performance audit.

- **Breaking:** parallel runs with no `maxConcurrency` now keep at most 50 requests in flight, where before every request started at once. 20,000 requests used to take about 7 s, with most of them failing; they now run in under a second and all pass. Set `maxConcurrency` higher if you need more.
- **Improved:** problem checks read a file once instead of once per problem. A 500 KB file with 3,000 warnings went from 72 s to 32 ms.
- **Improved:** JSON response bodies are parsed only when a check, a stored value or the output needs them. Large unread bodies run about 25× faster and use about 14× less memory.
- **Improved:** secrets are redacted in a single pass, so runs with many tokens no longer slow down as they grow.
- **Improved:** output is written once per request, not once per line. Detailed output of a 10 MB body went from about 4 s to 0.5 s. Results still appear as each request finishes.
- **Improved:** the npm launcher starts the binary with fewer extra processes (about 36 ms → 15 ms), and release builds are smaller and use less CPU.
- **Improved:** HTTPS runs start about 25 ms sooner.
