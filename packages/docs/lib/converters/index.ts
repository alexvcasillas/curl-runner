// The curl-runner converters, compiled from crates/curl-runner-wasm by
// scripts/build-converters.sh. They run in the visitor's browser: nothing they
// convert is sent anywhere.
import init, { curlToYaml, initSync, postmanToYaml, version } from './wasm.js';

export const CONVERTERS_WASM_PATH = '/converters/converters.wasm';

export type Failure = { ok: false; error: string };

export type CurlResult = { ok: true; yaml: string; warnings: string[] } | Failure;

export interface PostmanFile {
  /** Relative path inside the import folder, with `/` separators. */
  path: string;
  name: string;
  yaml: string;
}

export type PostmanResult =
  | {
      ok: true;
      name: string;
      /** The folder `curl-runner convert postman` writes into by default. */
      folder: string;
      files: PostmanFile[];
      /** `.env` text; secrets appear as commented placeholders, never values. */
      env: string;
      readme: string | null;
      folders: number;
      requests: number;
      /** What the import couldn't finish, one sentence each. */
      attention: string[];
    }
  | Failure;

export interface Converters {
  curlToYaml(input: string): CurlResult;
  postmanToYaml(json: string): PostmanResult;
  /** The CLI version the converters come from. */
  version: string;
}

function wrap(): Converters {
  return {
    curlToYaml: (input) => JSON.parse(curlToYaml(input)) as CurlResult,
    postmanToYaml: (json) => JSON.parse(postmanToYaml(json)) as PostmanResult,
    version: version(),
  };
}

let loading: Promise<Converters> | undefined;

/** Fetches and starts the module once per page; later calls share it. */
export function loadConverters(url: string = CONVERTERS_WASM_PATH): Promise<Converters> {
  loading ??= init({ module_or_path: url }).then(wrap, (error: unknown) => {
    loading = undefined;
    throw error;
  });
  return loading;
}

/** Starts the module from bytes already in memory (tests, workers). */
export function loadConvertersSync(bytes: BufferSource): Converters {
  initSync({ module: bytes });
  return wrap();
}
