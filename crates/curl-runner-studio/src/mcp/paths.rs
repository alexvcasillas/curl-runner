//! Paths MCP tools take: relative to the open collection, and never out of
//! it (no absolute paths, no `..`, no symlink that leads outside).

use std::path::{Component, Path, PathBuf};

/// `rel` inside `root`, as a path under `root`'s canonical form. Refuses
/// absolute paths, `..`, and paths whose canonical form leaves the root; a
/// path that doesn't exist yet is checked by its nearest existing parent.
// The file tools (Task 10) use it; tests already do.
#[cfg_attr(not(test), allow(dead_code))]
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let rel_path = Path::new(rel);
    if rel.trim().is_empty() {
        return Err("Give a path inside the collection, e.g. \"users/get.yaml\".".into());
    }
    if rel_path.is_absolute() || rel == "~" || rel.starts_with("~/") {
        return Err(format!(
            "{rel} is absolute: give a path relative to the collection's folder."
        ));
    }
    for c in rel_path.components() {
        match c {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir => {
                return Err(format!(
                    "{rel} leaves the collection: \"..\" isn't allowed."
                ));
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "{rel} is absolute: give a path relative to the collection's folder."
                ));
            }
        }
    }
    let root = root
        .canonicalize()
        .map_err(|e| format!("Couldn't read the collection's folder: {e}"))?;
    let outside = || format!("{rel} leads outside the collection.");
    // The nearest part that exists, canonical (symlinks followed), and
    // what is left to make.
    let mut existing = root.join(rel_path);
    let mut rest = Vec::new();
    let real = loop {
        match existing.canonicalize() {
            Ok(real) => break real,
            // A link to nowhere: following it would write outside.
            Err(_) if existing.symlink_metadata().is_ok() => return Err(outside()),
            Err(_) => {
                let Some(name) = existing.file_name() else {
                    return Err(outside());
                };
                rest.push(name.to_owned());
                if !existing.pop() {
                    return Err(outside());
                }
            }
        }
    };
    if !real.starts_with(&root) {
        return Err(outside());
    }
    Ok(rest.into_iter().rev().fold(real, |p, name| p.join(name)))
}

#[cfg(all(test, unix))]
mod tests {
    use super::resolve;

    #[test]
    fn rejects_absolute_parent_and_escaping_symlink() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.yaml"), "x").unwrap();
        let err = resolve(root.path(), "/etc/passwd").unwrap_err();
        assert!(err.contains("absolute"), "{err}");
        assert!(resolve(root.path(), "~/a.yaml").is_err());
        let err = resolve(root.path(), "a/../../b.yaml").unwrap_err();
        assert!(err.contains(".."), "{err}");
        assert!(resolve(root.path(), "").is_err());
        // A link to a folder outside, and through it.
        std::os::unix::fs::symlink(outside.path(), root.path().join("out")).unwrap();
        let err = resolve(root.path(), "out/secret.yaml").unwrap_err();
        assert!(err.contains("outside"), "{err}");
        assert!(resolve(root.path(), "out/new.yaml").is_err());
        assert!(resolve(root.path(), "out").is_err());
        // A dangling link: writing through it would land outside.
        std::os::unix::fs::symlink(
            outside.path().join("gone.yaml"),
            root.path().join("dangling.yaml"),
        )
        .unwrap();
        assert!(resolve(root.path(), "dangling.yaml").is_err());
    }

    #[test]
    fn accepts_new_file_inside() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("users")).unwrap();
        std::fs::write(root.path().join("users/get.yaml"), "x").unwrap();
        let real = root.path().canonicalize().unwrap();
        assert_eq!(
            resolve(root.path(), "users/get.yaml").unwrap(),
            real.join("users/get.yaml")
        );
        // Not there yet, nor its folder.
        assert_eq!(
            resolve(root.path(), "./orders/new/post.yaml").unwrap(),
            real.join("orders/new/post.yaml")
        );
        // `~` only means home on its own or before a `/`.
        assert_eq!(
            resolve(root.path(), "~draft.yaml").unwrap(),
            real.join("~draft.yaml")
        );
        // A link that stays inside is fine.
        std::os::unix::fs::symlink(real.join("users"), root.path().join("people")).unwrap();
        assert_eq!(
            resolve(root.path(), "people/get.yaml").unwrap(),
            real.join("users/get.yaml")
        );
    }
}
