//! The curl-runner converters for the browser: the docs site's
//! `/tools/curl-to-yaml` and `/tools/postman-to-yaml` pages run these on the
//! visitor's machine, so commands, collections and their secrets never leave
//! it. Same code as `curl-runner convert curl|file|postman`.
//!
//! Each export takes text and returns a JSON string: `{"ok":true,…}` or
//! `{"ok":false,"error":"…"}`. JSON keeps the JS glue tiny.

use curl_runner_core::convert::import::{render_env, slug};
use curl_runner_core::convert::postman::convert_postman;
use curl_runner_core::convert::{
    ConvertOptions, convert_curl_to_yaml, convert_script_to_yaml, extract_curl_commands,
};
use serde_json::{Value, json};
use wasm_bindgen::prelude::wasm_bindgen;

/// Where the Postman page tells people to put a secret's value.
const SECRET_NOTE: &str = "set it in .env.local";

/// Converts one curl command, or a shell script with several, to YAML.
#[wasm_bindgen(js_name = curlToYaml)]
pub fn curl_to_yaml(input: &str) -> String {
    curl_to_yaml_value(input).to_string()
}

/// Converts a Postman Collection v2.0/v2.1 export to request files and `.env`.
#[wasm_bindgen(js_name = postmanToYaml)]
pub fn postman_to_yaml(json: &str) -> String {
    postman_to_yaml_value(json).to_string()
}

/// The CLI version the converters come from.
#[wasm_bindgen(js_name = version)]
pub fn version() -> String {
    curl_runner_core::VERSION.to_string()
}

fn failure(error: impl ToString) -> Value {
    json!({ "ok": false, "error": error.to_string() })
}

fn curl_to_yaml_value(input: &str) -> Value {
    let input = input.trim();
    if input.is_empty() {
        return failure("Paste a curl command.");
    }
    let commands = extract_curl_commands(input).len();
    // The CLI reads any text as curl arguments; a page should say what's wrong.
    if commands == 0 && !starts_with_curl(input) {
        return failure("That doesn't look like a curl command. It should start with `curl`.");
    }
    let options = ConvertOptions::default();
    let result = if commands > 1 {
        convert_script_to_yaml(input, &options)
    } else {
        convert_curl_to_yaml(input, &options)
    };
    match result {
        Ok(r) if r.output.is_empty() => failure(
            r.warnings
                .first()
                .cloned()
                .unwrap_or_else(|| "No curl command found.".into()),
        ),
        Ok(r) => json!({ "ok": true, "yaml": r.output, "warnings": r.warnings }),
        Err(e) => failure(e),
    }
}

fn starts_with_curl(input: &str) -> bool {
    input
        .split_whitespace()
        .next()
        .is_some_and(|w| w == "curl" || w.ends_with("/curl"))
}

fn postman_to_yaml_value(json: &str) -> Value {
    let import = match convert_postman(json) {
        Ok(i) => i,
        Err(e) => return failure(e),
    };
    let files: Vec<Value> = import
        .files
        .iter()
        .map(|f| {
            json!({
                // Forward slashes on every OS: these are archive and display paths.
                "path": f.rel_path.components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/"),
                "name": f.name,
                "yaml": f.yaml,
            })
        })
        .collect();
    let env = render_env("", &import, &|_| SECRET_NOTE.to_string());
    json!({
        "ok": true,
        "name": import.name,
        // The folder `curl-runner convert postman` writes into by default.
        "folder": slug(&import.name, "postman-import"),
        "files": files,
        "env": env.text,
        "readme": import.readme,
        "folders": import.report.folders,
        "requests": import.report.requests,
        "attention": import.report.attention.iter().map(ToString::to_string).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: String) -> Value {
        serde_json::from_str(&s).unwrap()
    }

    #[test]
    fn converts_a_post_with_headers_quotes_and_a_json_body() {
        let out = parse(curl_to_yaml(
            r#"curl -X POST https://api.example.com/users -H 'Content-Type: application/json' -H "Authorization: Bearer abc" -d '{"name":"Alex O'"'"'Neil","tags":["a","b"]}'"#,
        ));
        assert_eq!(out["ok"], true, "{out}");
        let yaml = out["yaml"].as_str().unwrap();
        assert!(yaml.contains("method: POST"), "{yaml}");
        assert!(yaml.contains("https://api.example.com/users"), "{yaml}");
        assert!(yaml.contains("Content-Type: application/json"), "{yaml}");
        assert!(
            yaml.contains("type: bearer") && yaml.contains("token: abc"),
            "{yaml}"
        );
        assert!(yaml.contains("O'Neil"), "{yaml}");
    }

    #[test]
    fn converts_a_script_with_several_commands() {
        let out = parse(curl_to_yaml(
            "curl https://api.example.com/a\ncurl -X DELETE https://api.example.com/b\n",
        ));
        assert_eq!(out["ok"], true, "{out}");
        let yaml = out["yaml"].as_str().unwrap();
        assert!(yaml.contains("/a") && yaml.contains("/b"), "{yaml}");
        assert!(yaml.contains("method: DELETE"), "{yaml}");
    }

    #[test]
    fn rejects_empty_input_and_non_curl_text() {
        assert_eq!(parse(curl_to_yaml("  ")), failure("Paste a curl command."));
        let wget = parse(curl_to_yaml("wget https://example.com"));
        assert_eq!(wget["ok"], false);
        assert!(
            wget["error"]
                .as_str()
                .unwrap()
                .contains("start with `curl`")
        );
        assert_eq!(
            parse(curl_to_yaml("/usr/bin/curl https://example.com"))["ok"],
            true
        );
    }

    #[test]
    fn rejects_a_non_postman_document() {
        let out = parse(postman_to_yaml(r#"{"openapi":"3.0.0"}"#));
        assert_eq!(out["ok"], false);
        assert!(
            out["error"]
                .as_str()
                .unwrap()
                .contains("Not a Postman collection")
        );
        assert_eq!(parse(postman_to_yaml("not json"))["ok"], false);
    }

    #[test]
    fn converts_a_collection_to_files_env_and_report_without_secret_values() {
        let collection = r#"{
          "info": {"name": "Pet Store", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
          "variable": [
            {"key": "baseUrl", "value": "https://api.example.com"},
            {"key": "apiKey", "value": "sk_live_123"}
          ],
          "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "{{apiKey}}"}]},
          "item": [
            {"name": "Pets", "item": [
              {"name": "List pets", "request": {"method": "GET", "url": "{{baseUrl}}/pets"},
               "event": [{"listen": "test", "script": {"exec": ["pm.test('ok')"]}}]}
            ]}
          ]
        }"#;
        let out = parse(postman_to_yaml(collection));
        assert_eq!(out["ok"], true, "{out}");
        assert_eq!(out["name"], "Pet Store");
        assert_eq!(out["folder"], "pet-store");
        assert_eq!(out["requests"], 1);
        let files = out["files"].as_array().unwrap();
        assert_eq!(files.len(), 1);
        let path = files[0]["path"].as_str().unwrap();
        assert!(path.ends_with(".yaml") && !path.contains('\\'), "{path}");
        assert!(files[0]["yaml"].as_str().unwrap().contains("/pets"));
        assert!(
            !out.to_string().contains("sk_live_123"),
            "secret leaked: {out}"
        );
        assert!(
            out["env"]
                .as_str()
                .unwrap()
                .contains("# Imported from Postman: Pet Store")
        );
        assert!(!out["attention"].as_array().unwrap().is_empty());
    }

    #[test]
    fn reports_the_cli_version() {
        assert_eq!(version(), curl_runner_core::VERSION);
    }
}
