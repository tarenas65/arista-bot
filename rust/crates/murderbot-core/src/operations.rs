//! Cuenta, eventos confirmados y decisiones sin efectos de entrada.
use crate::{
    engine::BotEngine,
    i18n::{self, OcrToken},
    models::*,
};
use chrono::{Local, NaiveDate, NaiveDateTime};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    io::Write,
    path::Path,
    sync::OnceLock,
};

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub crear: bool,
    pub una_t1: bool,
    pub buscar: bool,
    pub variantes: HashMap<String, Especial>,
    pub especiales: HashMap<String, Especial>,
    pub general_oro: String,
    pub oro_diario: u32,
    pub cultivar: bool,
    pub explorar: bool,
    pub x: u16,
    pub y: u16,
    pub mundo_unirse: bool,
}
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Especial {
    pub tipo: String,
    pub nivel: u8,
    pub cantidad: u32,
    pub principal: String,
    pub asistente: String,
    pub preset: u8,
    pub activo: bool,
}
impl Especial {
    pub fn formation(&self) -> SetterFormation {
        SetterFormation {
            tipo: self.tipo.clone(),
            nivel: self.nivel,
            cantidad: self.cantidad,
            principal: self.principal.clone(),
            asistente: self.asistente.clone(),
        }
    }
}
impl Plan {
    pub fn valid(&self) -> bool {
        (!self.explorar || ((1..=1200).contains(&self.x) && (1..=1200).contains(&self.y)))
            && (!self.cultivar || (!self.general_oro.trim().is_empty() && self.oro_diario > 0))
            && self.general_oro.len() <= 100
            && self.variantes.iter().all(|(k, f)| {
                !f.activo
                    && matches!(f.tipo.as_str(), "caballeria" | "arqueros" | "tierra")
                    && (k == &format!("mundo_{}", f.tipo) || k == &format!("alianza_{}", f.tipo))
                    && (14..=16).contains(&f.nivel)
                    && (1..=8).contains(&f.preset)
                    && f.cantidad <= 5_000_000
                    && f.principal.len() <= 200
                    && f.asistente.len() <= 200
            })
            && self.especiales.iter().all(|(k, f)| {
                matches!(k.as_str(), "mundo" | "alianza")
                    && (!f.activo
                        || ((14..=16).contains(&f.nivel)
                            && (1..=8).contains(&f.preset)
                            && f.formation().valid()
                            && !f.principal.trim().is_empty()
                            && !f.asistente.trim().is_empty()
                            && !f.principal.trim().eq_ignore_ascii_case(f.asistente.trim())))
            })
    }
}
#[derive(Serialize, Clone, Debug)]
pub struct Calendar {
    pub activo: bool,
    pub retirar: bool,
    pub inicio: String,
    pub fin: String,
    pub retirada: String,
}
pub fn calendar(now: NaiveDateTime) -> Calendar {
    let anchor = NaiveDate::from_ymd_opt(2027, 1, 2)
        .unwrap()
        .and_hms_opt(1, 0, 0)
        .unwrap();
    let mut start = anchor
        + chrono::Duration::days((now.date() - anchor.date()).num_days().div_euclid(14) * 14);
    if now >= start + chrono::Duration::days(2) {
        start += chrono::Duration::days(14);
    }
    let end = start + chrono::Duration::days(2);
    let recall = end - chrono::Duration::hours(2);
    let fmt = |n: NaiveDateTime| n.format("%d/%m/%Y %H:%M").to_string();
    Calendar {
        activo: now >= start && now < end,
        retirar: now >= recall && now < end,
        inicio: fmt(start),
        fin: fmt(end),
        retirada: fmt(recall),
    }
}
pub fn current() -> Calendar {
    calendar(Local::now().naive_local())
}
pub fn stamina(ts: &[OcrToken], wh: (u32, u32)) -> Option<(u32, u32)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let rx = RE.get_or_init(|| Regex::new(r"^\s*(\d{1,5})\s*/\s*(\d{1,4})\s*$").unwrap());
    let mut values = ts
        .iter()
        .filter(|t| {
            t.conf >= 0.76
                && (t.x as f64 / wh.0 as f64 - 0.51).abs() < 0.12
                && (0.023..0.078).contains(&(t.y as f64 / wh.1 as f64))
        })
        .filter_map(|t| {
            let m = rx.captures(&t.text)?;
            let n = m[1].parse().ok()?;
            let cap = m[2].parse().ok()?;
            (cap >= 10).then_some((n, cap))
        });
    let v = values.next()?;
    values.next().is_none().then_some(v)
}
pub fn exact(ts: &[OcrToken], words: &[&str]) -> Option<(i32, i32)> {
    let mut hits = ts
        .iter()
        .filter(|t| t.conf >= 0.85 && words.contains(&i18n::normalize(&t.text).as_str()));
    let t = hits.next()?;
    hits.next().is_none().then_some((t.x, t.y))
}
pub fn gold(ts: &[OcrToken], p: &Plan, spent: u32) -> Option<(u32, (i32, i32))> {
    if !p.cultivar || !p.valid() {
        return None;
    }
    let low = i18n::join_tokens(ts);
    if [
        "gem", "diamond", "diamante", "premium", "💎", "purchase", "comprar", "$",
    ]
    .iter()
    .any(|w| low.contains(w))
    {
        return None;
    }
    exact(ts, &[&i18n::normalize(p.general_oro.trim())])?;
    static PRICE: OnceLock<Regex> = OnceLock::new();
    let re = PRICE.get_or_init(|| Regex::new(r"^(?:gold|oro)\s*:?\s*([1-9][0-9]{0,8})$").unwrap());
    let mut costs = ts.iter().filter(|t| t.conf >= 0.91).filter_map(|t| {
        let m = re
            .captures(&i18n::normalize(&t.text))?
            .get(1)?
            .as_str()
            .parse::<u32>()
            .ok()?;
        Some(m)
    });
    let price = costs.next()?;
    if costs.next().is_some() || spent.checked_add(price)? > p.oro_diario {
        return None;
    }
    Some((
        price,
        exact(ts, &["cultivate with gold", "cultivar con oro"])?,
    ))
}
pub fn recall(ts: &[OcrToken], wh: (u32, u32)) -> Option<(i32, i32)> {
    let (x, y) = exact(ts, &["recall", "retirar", "regresar", "retirar tropas"])?;
    if x < wh.0 as i32 / 2 || i18n::join_tokens(ts).contains("gem") {
        return None;
    }
    ts.iter()
        .any(|t| {
            t.conf >= 0.85
                && t.x < x
                && (t.y - y).abs() <= wh.1 as i32 / 32
                && matches!(
                    i18n::normalize(&t.text).as_str(),
                    "gathering" | "recolectando" | "recoleccion" | "collecting resources"
                )
        })
        .then_some((x, y))
}

pub fn scout(ts: &[OcrToken], p: &Plan) -> Option<(i32, i32)> {
    if !p.explorar || !p.valid() || i18n::parse_map_coords(ts) != Some((p.x as i32, p.y as i32)) {
        return None;
    }
    let low = i18n::join_tokens(ts);
    if ["gem", "attack", "atacar", "buy", "comprar"]
        .iter()
        .any(|w| low.contains(w))
    {
        return None;
    }
    exact(ts, &["send scout", "enviar explorador"])
}
pub fn report(ts: &[OcrToken]) -> Option<String> {
    exact(
        ts,
        &[
            "scout report",
            "informe de exploracion",
            "informe del explorador",
        ],
    )?;
    let mut parts = Vec::new();
    for t in ts.iter().filter(|t| t.conf >= 0.8) {
        let s = i18n::normalize(&t.text);
        if [
            "troops", "tropas", "power", "poder", "defense", "defensa", "traps", "trampas",
        ]
        .iter()
        .any(|k| s.starts_with(k))
            && s.chars().any(|c| c.is_ascii_digit())
            && s.len() < 70
        {
            parts.push(s);
        }
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}
pub fn victory(ts: &[OcrToken]) -> Option<String> {
    static REPORT: OnceLock<Regex> = OnceLock::new();
    let re = REPORT.get_or_init(|| {
        Regex::new(r"(?i)(?:report id|id del informe|id de informe)\s*[:#]?\s*([0-9]{5,})\b")
            .unwrap()
    });
    let text = ts
        .iter()
        .filter(|t| t.conf >= 0.82)
        .map(|t| i18n::normalize(&t.text))
        .collect::<Vec<_>>()
        .join(" ");
    if text.contains("defeat")
        || text.contains("derrota ")
        || text.contains("pvp")
        || !(text.contains("victory") || text.contains("victoria"))
        || !(text.contains("monster")
            || text.contains("monstruo")
            || i18n::canonical_boss(&text).is_some())
    {
        return None;
    }
    let mut ids = re.captures_iter(&text);
    let id = ids.next()?;
    if ids.next().is_some() {
        return None;
    }
    Some(format!("boss:{}", &id[1]))
}
#[derive(Default)]
pub struct History {
    day: String,
    seen: HashSet<(String, String)>,
}
impl History {
    pub fn rollover(&mut self, rows: &mut HashMap<String, AccountRuntime>, day: String) {
        if self.day != day {
            for r in rows.values_mut() {
                r.rallies_hoy = 0;
                r.jefes_hoy = 0;
                r.oro_hoy = 0;
            }
            self.day = day;
        }
    }
    fn apply(&mut self, row: &mut AccountRuntime, id: &str, day: &str, event: &str) {
        if !self.seen.insert((id.to_string(), event.to_string())) {
            return;
        }
        let today = u32::from(day == self.day);
        if event.starts_with("boss:") {
            row.jefes_hoy += today;
            row.jefes_total += 1;
        } else if event.starts_with("join:") {
            row.rallies_hoy += today;
            row.rallies_total += 1;
        } else if today == 1 && event.starts_with("gold:") {
            row.oro_hoy = row.oro_hoy.saturating_add(
                event
                    .split(':')
                    .nth(1)
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0),
            );
        }
    }
    pub fn restore(&mut self, rows: &mut HashMap<String, AccountRuntime>, store: &Path) {
        self.day = Local::now().date_naive().to_string();
        let Ok(text) = std::fs::read_to_string(store.with_file_name("activity.jsonl")) else {
            return;
        };
        for line in text.lines() {
            if let Ok((id, day, event)) = serde_json::from_str::<(String, String, String)>(line) {
                if let Some(row) = rows.get_mut(&id) {
                    self.apply(row, &id, &day, &event);
                }
            }
        }
    }
}
impl BotEngine {
    pub async fn record_confirmed(&self, id: &str, event: String) -> bool {
        let day = Local::now().date_naive().to_string();
        let mut st = self.state.write().await;
        if st.config.dry_run
            || !st.accounts.get(id).is_some_and(|a| a.corriendo)
            || st.history.seen.contains(&(id.to_owned(), event.clone()))
        {
            return false;
        }
        let state = &mut *st;
        state.history.rollover(&mut state.runtime, day.clone());
        let Some(row) = state.runtime.get_mut(id) else {
            return false;
        };
        let line = serde_json::to_string(&(id, &day, &event)).unwrap();
        let result = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.store_path.with_file_name("activity.jsonl"))
            .and_then(|mut file| writeln!(file, "{line}"));
        if result.is_err() {
            return false;
        }
        state.history.apply(row, id, &day, &event);
        true
    }
    pub(crate) async fn still_live(&self, a: &AccountConfig) -> bool {
        let st = self.state.read().await;
        !st.config.dry_run
            && !a
                .collective_id
                .as_ref()
                .and_then(|id| st.collectives.get(id))
                .is_some_and(|col| col.parada_emergencia)
            && st.accounts.get(&a.id).is_some_and(|cur| {
                cur.corriendo
                    && cur.device == a.device
                    && serde_json::to_value(cur).ok() == serde_json::to_value(a).ok()
            })
    }
}

// The Evony march tray can use a blue double-chevron instead of a text label.
// Check both the row category and the two separate left-pointing strokes.
pub fn tray_return(frame: &murderbot_adb::RawFrame, ts: &[OcrToken]) -> Option<(i32, i32)> {
    let (w, h) = (frame.width as i32, frame.height as i32);
    if w < 360 || h < 640 || (w * 16 - h * 9).abs() > w / 3 {
        return None;
    }
    let px = |x: i32, y: i32| {
        let i = 4 * ((y * h / 960) * w + x * w / 540) as usize;
        frame.rgba.get(i..i + 3).unwrap_or(&[0, 0, 0])
    };
    let white = |x, y| {
        let v = px(x, y);
        v[0] > 175 && v[1] > 165 && v[2] > 105
    };
    let blue = |x, y| {
        let v = px(x, y);
        v[2] > 65 && v[2] > v[0].saturating_add(32) && v[1] > v[0].saturating_add(16)
    };
    for t in ts {
        let row = t.y * 960 / h;
        if t.conf < 0.87
            || t.x * 540 / w > 210
            || !(165..=535).contains(&row)
            || !matches!(
                i18n::normalize(&t.text).as_str(),
                "gathering" | "recolectando" | "recoleccion"
            )
        {
            continue;
        }
        for cy in row..=row + 13 {
            if !blue(257, cy - 12) || !blue(285, cy + 12) {
                continue;
            }
            let mut ok = 0;
            for x in [261, 273] {
                for dy in -7i32..=7 {
                    if (-2..=2).any(|dx| white(x + dy.abs() + dx, cy + dy)) {
                        ok += 1;
                    }
                }
            }
            if ok >= 26 && !white(270, cy) && !white(282, cy) {
                return Some((270 * w / 540, cy * h / 960));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn t(text: &str, x: i32, y: i32) -> OcrToken {
        OcrToken {
            text: text.into(),
            x,
            y,
            conf: 0.98,
        }
    }
    #[test]
    fn fortnight() {
        for (d, a, r) in [
            ("2026-12-26 01:00", false, false),
            ("2027-01-02 00:59", false, false),
            ("2027-01-02 01:00", true, false),
            ("2027-01-03 22:59", true, false),
            ("2027-01-03 23:00", true, true),
            ("2027-01-04 00:59", true, true),
            ("2027-01-04 01:00", false, false),
            ("2027-01-09 01:00", false, false),
            ("2027-01-16 01:00", true, false),
        ] {
            let c = calendar(NaiveDateTime::parse_from_str(d, "%Y-%m-%d %H:%M").unwrap());
            assert_eq!((c.activo, c.retirar), (a, r), "{d}");
        }
    }
    #[test]
    fn return_gatherers_only() {
        let mut v = vec![t("Recolectando", 120, 230), t("Retirar", 448, 234)];
        assert_eq!(recall(&v, (540, 960)), Some((448, 234)));
        v[0].text = "Attack".into();
        assert!(recall(&v, (540, 960)).is_none());
        v[0].text = "Gathering".into();
        v.push(t("Gems", 23, 90));
        assert!(recall(&v, (540, 960)).is_none());
    }
    #[test]
    fn stamina_not_troops() {
        for k in [1, 2, 3] {
            let wh = ((540 * k) as u32, (960 * k) as u32);
            assert_eq!(
                stamina(&[t("151/156", 270 * k, 49 * k)], wh),
                Some((151, 156))
            );
            assert_eq!(stamina(&[t("151/156", 270 * k, 800 * k)], wh), None);
            assert_eq!(
                stamina(
                    &[t("151/156", 270 * k, 49 * k), t("90/130", 272 * k, 50 * k)],
                    wh
                ),
                None
            );
        }
    }
    #[test]
    fn no_gems() {
        let p = Plan {
            cultivar: true,
            general_oro: "Elektra".into(),
            oro_diario: 1000,
            ..Default::default()
        };
        let mut v = vec![
            t("Elektra", 12, 20),
            t("Oro: 800", 90, 130),
            t("Cultivar con oro", 180, 370),
        ];
        assert!(gold(&v, &p, 0).is_some());
        assert!(gold(&v, &p, 201).is_none());
        v.push(t("Gemas", 99, 99));
        assert!(gold(&v, &p, 0).is_none());
        v[3].text = "Diamond".into();
        assert!(gold(&v, &p, 0).is_none());
    }
    #[test]
    fn never_attack() {
        let p = Plan {
            explorar: true,
            x: 321,
            y: 444,
            ..Default::default()
        };
        let mut v = vec![t("X:321 Y:444", 100, 110), t("Enviar explorador", 220, 750)];
        assert!(scout(&v, &p).is_some());
        v.push(t("Attack", 30, 220));
        assert!(scout(&v, &p).is_none());
        assert_eq!(
            report(&[t("Scout Report", 1, 1), t("Troops 500", 1, 2)]).as_deref(),
            Some("troops 500")
        );
    }
    #[test]
    fn rollover_and_dedup() {
        let mut rows = HashMap::from([("a".to_string(), AccountRuntime::default())]);
        let dir = std::env::temp_dir().join(format!("arista-counts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let date = Local::now().date_naive().to_string();
        let path = dir.join("activity.jsonl");
        let mut f = std::fs::File::create(&path).unwrap();
        for (d, e) in [
            ("2000-01-01", "join:a"),
            (&date, "join:b"),
            (&date, "boss:12345"),
            (&date, "boss:12345"),
            (&date, "gold:20:a"),
        ] {
            writeln!(f, "{}", serde_json::to_string(&("a", d, e)).unwrap()).unwrap();
        }
        drop(f);
        let mut h = History::default();
        h.restore(&mut rows, &dir.join("accounts_rust.json"));
        let r = &rows["a"];
        assert_eq!(
            (
                r.rallies_hoy,
                r.rallies_total,
                r.jefes_hoy,
                r.jefes_total,
                r.oro_hoy
            ),
            (1, 2, 1, 1, 20)
        );
        h.rollover(&mut rows, "next".into());
        let r = &rows["a"];
        assert_eq!(
            (
                r.rallies_hoy,
                r.rallies_total,
                r.jefes_hoy,
                r.jefes_total,
                r.oro_hoy
            ),
            (0, 2, 0, 1, 0)
        );
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
        assert_eq!(
            victory(&[t("Monster Victory Report ID: 12345", 1, 2)]),
            Some("boss:12345".into())
        );
        assert!(victory(&[t("Monster march", 22, 80)]).is_none());
    }
    #[test]
    fn special_limits() {
        let mut p = Plan::default();
        let f = Especial {
            tipo: "caballeria".into(),
            nivel: 16,
            cantidad: 5000000,
            principal: "A".into(),
            asistente: "B".into(),
            preset: 5,
            activo: true,
        };
        p.especiales.insert("mundo".into(), f);
        assert!(p.valid());
        p.especiales.get_mut("mundo").unwrap().nivel = 13;
        assert!(!p.valid());
    }
}
