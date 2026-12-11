//! Finding elements in a frame's registry and writing them as JSON: the one
//! place that knows element ids, windows, scopes and what is hidden.

use gpui_kit::base::test_support::{ElementSnapshot, snapshots};
use gpui_kit::{Bounds, ElementId, Pixels, Window};
use serde_json::{Value, json};
use std::fmt;

/// The approval prompt's root id: nothing under it is shown or clicked.
const APPROVAL: &str = "mcp-approval";
pub const ONLY_YOU: &str = "That control is only for you";
const MAIN: &str = "main";
/// Ids a "no such id" error lists at most.
const KNOWN_SHOWN: usize = 50;

/// Which part of the workspace window a call means.
#[derive(Debug, PartialEq)]
pub enum Sel {
    Main,
    /// A dialog open in the window, by its root id (`dialog-0`).
    Dialog(String),
}

/// What a call asks for, from its arguments.
#[derive(Debug)]
pub struct Query {
    sel: Sel,
    scope: Vec<ElementId>,
    id: Option<ElementId>,
    /// `id` as the caller wrote it, for messages.
    id_text: String,
    label: Option<String>,
    pub gone: bool,
}

/// An element found on a frame.
pub struct Found {
    pub snapshot: ElementSnapshot,
}

impl Found {
    /// The element as drawn now, or as it was if it's gone.
    pub fn after(&self, window: &Window) -> Value {
        let path = self.snapshot.path();
        snapshots(window)
            .iter()
            .find(|s| s.path() == path)
            .map_or_else(|| element_json(&self.snapshot), element_json)
    }
}

impl Query {
    /// `window`, `scope` and, when `need_id`, `id`.
    pub fn parse(args: &Value, need_id: bool) -> Result<Self, String> {
        let id = match args.get("id") {
            Some(v) => Some(parse_id(v)?),
            None if need_id => return Err("id is required".into()),
            None => None,
        };
        let scope = match args.get("scope") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => items.iter().map(parse_id).collect::<Result<_, _>>()?,
            Some(v) => vec![parse_id(v)?],
        };
        if id.iter().chain(&scope).any(is_approval) {
            return Err(ONLY_YOU.into());
        }
        let sel = match args.get("window") {
            None | Some(Value::Null) => Sel::Main,
            Some(Value::String(s)) if s == MAIN => Sel::Main,
            Some(Value::String(s)) if s.contains(APPROVAL) => return Err(ONLY_YOU.into()),
            Some(Value::String(s)) => Sel::Dialog(s.clone()),
            Some(_) => return Err("window must be a string".into()),
        };
        let id_text = args.get("id").map(Value::to_string).unwrap_or_default();
        Ok(Self {
            sel,
            scope,
            id,
            id_text,
            label: None,
            gone: false,
        })
    }

    /// `ui_wait_for`'s arguments: `id` and/or `label`, `gone`, `window`.
    pub fn parse_wait(args: &Value) -> Result<Self, String> {
        let mut q = Self::parse(args, false)?;
        q.label = args.get("label").and_then(Value::as_str).map(str::to_owned);
        q.gone = args.get("gone").and_then(Value::as_bool).unwrap_or(false);
        if q.id.is_none() && q.label.is_none() {
            return Err("give an id or a label to wait for".into());
        }
        Ok(q)
    }

    pub fn id_text(&self) -> &str {
        &self.id_text
    }

    pub fn window_name(&self) -> &str {
        match &self.sel {
            Sel::Main => MAIN,
            Sel::Dialog(name) => name,
        }
    }

    /// The named dialog must be open.
    pub fn check_window(&self, snaps: &[ElementSnapshot]) -> Result<(), String> {
        let Sel::Dialog(name) = &self.sel else {
            return Ok(());
        };
        if snaps.iter().any(|s| dialog_of(s.path()) == Some(name)) {
            return Ok(());
        }
        Err(format!(
            "No window named {name:?}. Open: {}",
            window_names(snaps).join(", ")
        ))
    }

    /// The named dialog's panel (its `surface`; the dialog itself spans
    /// the window's backdrop), or `None` for the whole window.
    pub fn area(&self, snaps: &[ElementSnapshot]) -> Option<Bounds<Pixels>> {
        let Sel::Dialog(name) = &self.sel else {
            return None;
        };
        let ends = |s: &&ElementSnapshot, tail: &[&str]| {
            let path = s.path();
            dialog_of(path) == Some(name)
                && path.len() >= tail.len()
                && path[path.len() - tail.len()..]
                    .iter()
                    .map(seg_name)
                    .eq(tail.iter().map(|t| Some(*t)))
        };
        snaps
            .iter()
            .find(|s| ends(s, &[name, "surface"]))
            .or_else(|| snaps.iter().find(|s| ends(s, &[name])))
            .map(ElementSnapshot::bounds)
    }

    fn holds(&self, path: &[ElementId]) -> bool {
        let in_window = match &self.sel {
            Sel::Main => !path.iter().any(is_dialog_instance),
            Sel::Dialog(name) => dialog_of(path) == Some(name),
        };
        // The scope's ids, in order, among the element's ancestors.
        let mut ancestors = path[..path.len().saturating_sub(1)].iter();
        in_window && self.scope.iter().all(|s| ancestors.any(|seg| seg == s))
    }

    /// The one element with this id: a visible one wins over hidden twins.
    pub fn find(&self, snaps: &[ElementSnapshot]) -> Result<Found, String> {
        let mut refused = false;
        let mut matches: Vec<&ElementSnapshot> = Vec::new();
        for s in snaps {
            let path = s.path();
            if path.last() != self.id.as_ref() || !self.holds(path) {
                continue;
            }
            if hidden(path) {
                refused = true;
            } else {
                matches.push(s);
            }
        }
        if matches.iter().any(|s| s.visible()) {
            matches.retain(|s| s.visible());
        }
        match matches[..] {
            [only] => Ok(Found {
                snapshot: only.clone(),
            }),
            [] if refused => Err(ONLY_YOU.into()),
            [] => Err(format!(
                "No element {} in {}{}. Known ids: {}",
                self.id_text,
                self.window_name(),
                self.scope_text(),
                known(snaps, self)
            )),
            _ => {
                let paths: Vec<String> = matches
                    .iter()
                    .map(|s| path_json(s.path()).to_string())
                    .collect();
                Err(format!(
                    "{} matches {} elements; give a scope. Matches: {}",
                    self.id_text,
                    matches.len(),
                    paths.join(", ")
                ))
            }
        }
    }

    /// The first visible element `ui_wait_for` waits for.
    pub fn first_visible(&self, snaps: &[ElementSnapshot]) -> Option<Value> {
        snaps
            .iter()
            .find(|s| {
                let path = s.path();
                s.visible()
                    && self.id.as_ref().is_none_or(|id| path.last() == Some(id))
                    && self.label.as_deref().is_none_or(|l| s.label() == Some(l))
                    && self.holds(path)
                    && !hidden(path)
            })
            .map(element_json)
    }

    fn scope_text(&self) -> String {
        if self.scope.is_empty() {
            String::new()
        } else {
            let scope: Vec<String> = self.scope.iter().map(ToString::to_string).collect();
            format!(" within {}", scope.join(" > "))
        }
    }
}

/// The elements `query` covers, top to bottom, then left to right.
pub fn list(snaps: &[ElementSnapshot], query: &Query) -> Vec<Value> {
    let mut shown: Vec<&ElementSnapshot> = snaps
        .iter()
        .filter(|s| query.holds(s.path()) && !hidden(s.path()))
        .collect();
    shown.sort_unstable_by(|a, b| {
        let (a, b) = (a.bounds().origin, b.bounds().origin);
        (a.y, a.x)
            .partial_cmp(&(b.y, b.x))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    shown.into_iter().map(element_json).collect()
}

/// `main`, then each open dialog's name.
pub fn window_names(snaps: &[ElementSnapshot]) -> Vec<String> {
    let mut dialogs: Vec<&str> = snaps.iter().filter_map(|s| dialog_of(s.path())).collect();
    dialogs.sort_unstable();
    dialogs.dedup();
    std::iter::once(MAIN)
        .chain(dialogs)
        .map(str::to_owned)
        .collect()
}

/// Every id path `query`'s window holds, sorted, for a "no such id" error.
fn known(snaps: &[ElementSnapshot], query: &Query) -> String {
    let mut paths: Vec<String> = snaps
        .iter()
        .filter(|s| query.holds(s.path()) && !hidden(s.path()))
        .map(|s| path_json(s.path()).to_string())
        .collect();
    paths.sort_unstable();
    paths.dedup();
    if paths.is_empty() {
        return "<none>".into();
    }
    let more = paths.len().saturating_sub(KNOWN_SHOWN);
    paths.truncate(KNOWN_SHOWN);
    let mut text = paths.join(", ");
    if more > 0 {
        text.push_str(&format!(" …and {more} more"));
    }
    text
}

pub fn element_json(s: &ElementSnapshot) -> Value {
    let b = s.bounds();
    json!({
        "id_path": path_json(s.path()),
        "role": s.role().map(|r| format!("{r:?}")),
        "label": s.label(),
        "value": s.value(),
        "placeholder": s.placeholder(),
        "checked": s.checked(),
        "selected": s.selected(),
        "expanded": s.expanded(),
        "focused": focused(s),
        "disabled": s.disabled(),
        "visible": s.visible(),
        "bounds": {
            "x": f32::from(b.origin.x),
            "y": f32::from(b.origin.y),
            "w": f32::from(b.size.width),
            "h": f32::from(b.size.height),
        },
    })
}

/// The ids a caller can name: element names, numbers and `[name, n]`.
/// GPUI's own segments (views, type names, code locations) are left out.
fn path_json(path: &[ElementId]) -> Value {
    path.iter()
        .filter_map(|seg| match seg {
            ElementId::Name(n) if !n.contains("::") => Some(json!(n.as_ref())),
            ElementId::Integer(i) => Some(json!(i)),
            ElementId::NamedInteger(n, i) => Some(json!([n.as_ref(), i])),
            _ => None,
        })
        .collect()
}

fn parse_id(v: &Value) -> Result<ElementId, String> {
    match v {
        Value::String(s) => Ok(ElementId::Name(s.clone().into())),
        Value::Number(n) => n
            .as_u64()
            .map(ElementId::Integer)
            .ok_or_else(|| format!("bad id {v}")),
        Value::Array(pair) => match &pair[..] {
            [Value::String(s), Value::Number(n)] => n
                .as_u64()
                .map(|n| ElementId::NamedInteger(s.clone().into(), n))
                .ok_or_else(|| format!("bad id {v}")),
            _ => Err(format!(
                "bad id {v}: use a string, a number or [name, number]"
            )),
        },
        _ => Err(format!(
            "bad id {v}: use a string, a number or [name, number]"
        )),
    }
}

fn seg_name(seg: &ElementId) -> Option<&str> {
    match seg {
        ElementId::Name(n) | ElementId::NamedInteger(n, _) => Some(n),
        _ => None,
    }
}

fn is_approval(seg: &ElementId) -> bool {
    seg_name(seg).is_some_and(|n| n.contains(APPROVAL))
}

/// Whether the frame draws any part of the approval prompt.
pub fn shows_approval(snaps: &[ElementSnapshot]) -> bool {
    snaps.iter().any(|s| hidden(s.path()) && s.visible())
}

fn hidden(path: &[ElementId]) -> bool {
    path.iter().any(is_approval)
}

fn is_dialog_instance(seg: &ElementId) -> bool {
    matches!(seg, ElementId::NamedInteger(n, _) if n == "dialog-instance")
}

/// The dialog an element is in: the `dialog-N` id below its dialog layer.
fn dialog_of(path: &[ElementId]) -> Option<&str> {
    let start = path.iter().position(is_dialog_instance)?;
    path[start..].iter().find_map(|seg| match seg {
        ElementId::Name(n)
            if n.strip_prefix("dialog-")
                .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())) =>
        {
            Some(n.as_ref())
        }
        _ => None,
    })
}

/// [`ElementSnapshot::focused`] panics on a focusable element whose focus
/// binding wasn't observed; that is `null` here, never a crash. The snapshot
/// tells only through its `Debug` text, read without allocating.
fn focused(s: &ElementSnapshot) -> Option<bool> {
    struct Missed(bool);
    impl fmt::Write for Missed {
        fn write_str(&mut self, chunk: &str) -> fmt::Result {
            if chunk == "<binding missed>" {
                self.0 = true;
                return Err(fmt::Error);
            }
            Ok(())
        }
    }
    let mut missed = Missed(false);
    let _ = fmt::write(&mut missed, format_args!("{s:?}"));
    if missed.0 { None } else { s.focused() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_parse_as_the_ui_tests_write_them() {
        assert_eq!(parse_id(&json!("a")).unwrap(), ElementId::Name("a".into()));
        assert_eq!(parse_id(&json!(3)).unwrap(), ElementId::Integer(3));
        assert_eq!(
            parse_id(&json!(["tree-row", 1])).unwrap(),
            ElementId::NamedInteger("tree-row".into(), 1)
        );
        assert!(parse_id(&json!({"a": 1})).is_err());
        assert!(parse_id(&json!([1, "a"])).is_err());
    }

    #[test]
    fn approval_ids_are_refused_before_any_lookup() {
        for args in [
            json!({"id": "mcp-approval"}),
            json!({"id": "x", "scope": ["mcp-approval"]}),
            json!({"id": ["mcp-approval-row", 0]}),
            json!({"id": "x", "window": "mcp-approval"}),
        ] {
            assert_eq!(Query::parse(&args, true).unwrap_err(), ONLY_YOU);
        }
    }

    #[test]
    fn dialogs_are_named_by_their_root_id() {
        let path = [
            ElementId::Name("root".into()),
            ElementId::NamedInteger("dialog-instance".into(), 0),
            ElementId::Name("dialog".into()),
            ElementId::Name("dialog-2".into()),
            ElementId::Name("ok".into()),
        ];
        assert_eq!(dialog_of(&path), Some("dialog-2"));
        assert_eq!(dialog_of(&path[..1]), None);
        let main = Query::parse(&json!({}), false).unwrap();
        assert!(!main.holds(&path));
        let dialog =
            Query::parse(&json!({"window": "dialog-2", "scope": "dialog"}), false).unwrap();
        assert!(dialog.holds(&path));
    }

    #[test]
    fn paths_keep_only_callable_ids() {
        let path = [
            ElementId::Name("gpui_component::root::Root".into()),
            ElementId::Name("workspace".into()),
            ElementId::NamedInteger("tree-row".into(), 1),
            ElementId::Integer(4),
        ];
        assert_eq!(path_json(&path), json!(["workspace", ["tree-row", 1], 4]));
    }

    #[test]
    fn wait_needs_an_id_or_a_label() {
        assert!(Query::parse_wait(&json!({"gone": true})).is_err());
        let q = Query::parse_wait(&json!({"label": "Saved", "gone": true})).unwrap();
        assert!(q.gone);
    }
}
