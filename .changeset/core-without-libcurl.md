---
"@curl-runner/cli": minor
---

**The converters run without libcurl**

`curl-runner-core` can now build without libcurl. The free converters at [curl-runner.com/tools](https://www.curl-runner.com/tools) use this to run the same code as `curl-runner convert`, compiled to WebAssembly.

- **New:** `curl-runner-core` has a `transport` feature, on by default. With `default-features = false` you get the parser and converters without libcurl, and the crate builds for `wasm32-unknown-unknown`.
- **New:** `render_env` returns the `.env` text a Postman import appends, without touching the filesystem.
