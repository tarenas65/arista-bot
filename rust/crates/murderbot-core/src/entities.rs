use crate::{
    i18n::{normalize, target_coords, OcrToken},
    models::MapEntityCatalogEntry,
};
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    id: u64,
    group: String,
    kind: String,
    x: i32,
    y: i32,
    finder: String,
    owner: Option<String>,
    expires: i64,
    done: bool,
}
#[derive(Default, Debug)]
pub struct Inbox {
    next: u64,
    rows: Vec<Finding>,
}
impl Inbox {
    pub fn sweep(&mut self, now: i64) {
        self.rows.retain(|e| e.expires > now);
    }
    pub fn list(&self, group: &str, now: i64) -> Vec<&Finding> {
        self.rows
            .iter()
            .filter(|e| e.group == group && !e.done && e.expires > now)
            .collect()
    }
    pub fn report(&mut self, group: &str, kind: &str, x: i32, y: i32, finder: &str, now: i64) {
        self.sweep(now);
        // Keep completed entries hidden until expiry to suppress repeated frames.
        if self
            .rows
            .iter()
            .any(|e| e.group == group && e.kind == kind && (e.x, e.y) == (x, y))
        {
            return;
        }
        self.next += 1;
        self.rows.push(Finding {
            id: self.next,
            group: group.into(),
            kind: kind.into(),
            x,
            y,
            finder: finder.into(),
            owner: None,
            expires: now + 1800,
            done: false,
        });
    }
    pub fn change(&mut self, group: &str, id: u64, user: &str, action: &str, now: i64) -> bool {
        let Some(row) = self
            .rows
            .iter_mut()
            .find(|e| e.group == group && e.id == id && !e.done && e.expires > now)
        else {
            return false;
        };
        match (action, row.owner.as_deref()) {
            ("reservar", None) => row.owner = Some(user.into()),
            ("liberar", Some(u)) if u == user => row.owner = None,
            ("recogida", Some(u)) if u == user => row.done = true,
            _ => return false,
        }
        true
    }
}

// Read only explicit name + position labels, or an unambiguous visit card.
// The map's viewport coordinates alone are never evidence of a location.
pub fn visible<'a>(
    ts: &[OcrToken],
    catalog: &'a [MapEntityCatalogEntry],
) -> Vec<(&'a str, i32, i32)> {
    let mut labels = Vec::new();
    let mut result = Vec::new();
    for t in ts.iter().filter(|t| t.conf >= 0.88) {
        let text = normalize(&t.text);
        for e in catalog {
            for name in e
                .nombre_es
                .split(['(', ')'])
                .map(normalize)
                .filter(|n| !n.is_empty())
            {
                if text == name {
                    labels.push(e.id.as_str());
                    break;
                }
                if let Some(rest) = text.strip_prefix(&name) {
                    if rest.trim_start().starts_with("x:") {
                        if let Some((x, y)) = target_coords(std::slice::from_ref(t)) {
                            result.push((e.id.as_str(), x, y));
                        }
                        break;
                    }
                }
            }
        }
    }
    if result.is_empty()
        && labels.len() == 1
        && ts.iter().any(|t| {
            t.conf >= 0.88
                && matches!(
                    normalize(&t.text).as_str(),
                    "visitar" | "visit" | "explore" | "explorar" | "recoger" | "collect"
                )
        })
    {
        if let Some((x, y)) = target_coords(ts) {
            result.push((labels[0], x, y));
        }
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ownership_and_expiry() {
        let mut q = Inbox::default();
        q.report("c", "pyramid", 1, 2, "farm", 0);
        q.report("c", "pyramid", 1, 2, "farm2", 100);
        assert_eq!(q.list("c", 101).len(), 1);
        assert!(!q.change("d", 1, "a", "reservar", 102));
        assert!(q.change("c", 1, "a", "reservar", 103));
        assert!(!q.change("c", 1, "b", "reservar", 104));
        assert!(!q.change("c", 1, "b", "recogida", 105));
        assert!(q.change("c", 1, "a", "liberar", 106));
        assert!(q.change("c", 1, "b", "reservar", 107));
        assert!(q.change("c", 1, "b", "recogida", 108));
        q.report("c", "pyramid", 1, 2, "farm", 109);
        assert!(q.list("c", 110).is_empty());
        q.report("c", "pyramid", 1, 2, "farm", 1800);
        assert_eq!(q.list("c", 1801).len(), 1);
        assert!(!q.change("c", 2, "a", "reservar", 3600));
    }
    #[test]
    fn explicit_positions() {
        let cat = crate::models::default_entity_catalog();
        let tok = |s: &str| OcrToken {
            text: s.into(),
            conf: 0.98,
            x: 1,
            y: 2,
        };
        assert!(visible(&[tok("Noria"), tok("X:4 Y:8")], &cat).is_empty());
        assert_eq!(
            visible(&[tok("Noria"), tok("X:4 Y:8"), tok("Visit")], &cat),
            vec![("ferris_wheel", 4, 8)]
        );
        assert_eq!(
            visible(&[tok("Pyramid X:3 Y:7"), tok("Noria X:4 Y:8")], &cat).len(),
            2
        );
        assert!(visible(
            &[tok("Noria"), tok("X:4 Y:8"), tok("Visit"), tok("Pyramid")],
            &cat
        )
        .is_empty());
    }
}
