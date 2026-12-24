//! Manual rally joining. All coordinates in decision rules refer to 540 x 960.
use crate::{
    engine::BotEngine,
    i18n::{self, has_any, is_exact_any, join_tokens, normalize, OcrToken},
    models::{AccountConfig, RallyTask},
    scale_ui::scale_pt,
};
use murderbot_adb::{AdbClient, RawFrame};
use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;
use tokio::time::{sleep, Duration};

type Size = (u32, u32);
type Point = (i32, i32);
fn pos(t: &OcrToken, wh: Size) -> Point {
    (t.x * 540 / wh.0 as i32, t.y * 960 / wh.1 as i32)
}

fn blocked(low: &str) -> bool {
    [
        "monthly_card",
        "disconnect",
        "exit_game",
        "cancel",
        "sale_popup",
    ]
    .iter()
    .any(|k| has_any(low, k))
        || [
            "not enough stamina",
            "insufficient stamina",
            "estamina insuficiente",
            "march queues full",
            "no available march",
            "no hay marchas",
        ]
        .iter()
        .any(|s| low.contains(s))
}
/// The permanent footer button is present even when native Auto-Join is off.
pub fn native_active(ts: &[OcrToken]) -> bool {
    let low = join_tokens(ts);
    let flat = low.replace([' ', '-'], "");
    if [
        "stopautojoin",
        "detenerautounirse",
        "detenerunionautomatica",
    ]
    .iter()
    .any(|key| flat.contains(key))
    {
        return true;
    }
    for key in [
        "remainingautojoin",
        "autojoinremaining",
        "tiemporestantedeautounirse",
        "unionautomaticarestante",
    ] {
        if let Some((_, rest)) = flat.split_once(key) {
            let time = rest.trim_start_matches(|c: char| !c.is_ascii_digit());
            let field = time
                .split(|c: char| !c.is_ascii_digit() && c != ':')
                .next()
                .unwrap_or("");
            if timer(field).is_some_and(|n| n > 0) {
                return true;
            }
        }
    }
    false
}

// The list and the march form share the Alliance War title and Rallying banner.
fn join_form(ts: &[OcrToken]) -> bool {
    let flat = join_tokens(ts).replace(' ', "");
    [
        "selectapreset",
        "seleccionaunpreajuste",
        "seleccionaunpreset",
        "seleccionaunaformacion",
    ]
    .iter()
    .any(|key| flat.contains(key))
        && label(ts, &["reset", "restablecer", "reiniciar", "limpiar"]).is_some()
}
fn one_unit(ts: &[OcrToken], wh: Size) -> bool {
    static COUNT: OnceLock<Regex> = OnceLock::new();
    let re = COUNT.get_or_init(|| Regex::new(r"^1/[1-9][0-9.,]*$").unwrap());
    ts.iter().any(|t| {
        t.conf >= 0.7
            && matches!(pos(t, wh), (75..=250, 780..=825))
            && re.is_match(&t.text.replace(' ', ""))
    })
}
pub fn canonical_general_key(raw: &str) -> String {
    let flat = normalize(raw).replace(' ', "");
    match flat.as_str() {
        "nathangreen" | "nathangreene" | "nathanielgreen" | "nathanielgreene" | "nathanaelgreen" | "nathanaelgreene" => {
            "nathanaelgreene".to_string()
        }
        "baibars" | "balibars" | "baybars" | "baibar" | "baybar" => "baibars".to_string(),
        "reinajindeok" | "queenjindeok" | "jindeok" => "jindeok".to_string(),
        "shimazuyoshihiro" | "yoshihiro" | "shimazu" => "shimazuyoshihiro".to_string(),
        "cayomario" | "gaiusmarius" | "gaius" | "marius" => "gaiusmarius".to_string(),
        "princesalucy" | "princesslucy" | "lucy" => "princesslucy".to_string(),
        "constanzai" | "constancei" | "constanza" | "constance" => "constancei".to_string(),
        _ => flat
            .replace("nathaniel", "nathanael")
            .replace("nathangreen", "nathanaelgreene")
            .replace("balibars", "baibars")
            .replace("baybars", "baibars")
            .replace("reinajindeok", "jindeok")
            .replace("queenjindeok", "jindeok")
            .replace("cayomario", "gaiusmarius")
            .replace("princesalucy", "princesslucy")
            .replace("constanzai", "constancei"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneralPickOutcome {
    ExactTarget,
    FavoriteFallback,
    NoGeneral,
}

/// Pure deterministic planner for Simular and unit tests: given an instance's RallyTask config
/// and the generals/favorites currently free on that account, returns
/// `(chosen_main, chosen_assistant, literal_spanish_log)` — NEVER blocks joining a rally.
pub fn simulate_join_generals_plan(
    c: &RallyTask,
    available_generals: &[&str],
    available_favorites: &[&str],
) -> (Option<String>, Option<String>, String) {
    let main_target = c.general_principal_union.trim();
    let asst_target = c.general_asistente_union.trim();
    let allow_fav = c.join_fallback_is_favorite();

    let find_in = |list: &[&str], target: &str| -> Option<String> {
        if target.is_empty() {
            return None;
        }
        let tk = canonical_general_key(target);
        list.iter()
            .find(|&&g| {
                let gk = canonical_general_key(g);
                !gk.is_empty() && (gk == tk || gk.contains(&tk) || tk.contains(&gk))
            })
            .map(|s| (*s).to_string())
    };

    let (main_gen, main_note) = if let Some(found) = find_in(available_generals, main_target) {
        (Some(found.clone()), format!("Principal: {found}"))
    } else if allow_fav {
        if let Some(fav) = available_favorites.first() {
            (
                Some((*fav).to_string()),
                format!("Falta '{main_target}' → principal por favorito '{fav}'"),
            )
        } else {
            (
                None,
                format!("Falta '{main_target}' y sin favoritos libres → envía tropa sin general (no bloquea)"),
            )
        }
    } else {
        (
            None,
            format!("Falta '{main_target}' → envía tropa sin general (no bloquea)"),
        )
    };

    if main_gen.is_none() {
        return (None, None, main_note);
    }

    if asst_target.is_empty() && !c.usar_asistente_favorito {
        return (main_gen, None, format!("{main_note} · sin asistente configurado"));
    }

    let main_key = main_gen.as_deref().map(canonical_general_key).unwrap_or_default();
    let remaining_gens: Vec<&str> = available_generals
        .iter()
        .copied()
        .filter(|g| canonical_general_key(g) != main_key)
        .collect();
    let remaining_favs: Vec<&str> = available_favorites
        .iter()
        .copied()
        .filter(|g| canonical_general_key(g) != main_key)
        .collect();

    let (asst_gen, asst_note) = if let Some(found) = find_in(&remaining_gens, asst_target) {
        (Some(found.clone()), format!("Asistente: {found}"))
    } else if allow_fav || c.usar_asistente_favorito {
        if let Some(fav) = remaining_favs.first() {
            (
                Some((*fav).to_string()),
                format!("Falta asistente '{asst_target}' → asistente por favorito '{fav}'"),
            )
        } else {
            (
                None,
                format!("Falta asistente '{asst_target}' y sin favoritos libres → envía sin asistente (no bloquea)"),
            )
        }
    } else {
        (
            None,
            format!("Falta asistente '{asst_target}' → envía sin asistente (no bloquea)"),
        )
    };

    (main_gen, asst_gen, format!("{main_note} · {asst_note}"))
}

fn general_name(ts: &[OcrToken], wh: Size) -> Option<String> {
    let name = ts.iter().find(|t| {
        t.conf >= 0.7
            && matches!(pos(t, wh), (145..=420, 514..=548))
            && t.text.chars().filter(|c| c.is_alphabetic()).count() >= 3
    })?;
    Some(canonical_general_key(&name.text))
}
fn preferred_ready(ts: &[OcrToken], wh: Size, c: &RallyTask) -> bool {
    join_form(ts)
        && one_unit(ts, wh)
        && !needs_update(ts, false)
        && general_name(ts, wh).is_some_and(|name| {
            (!c.general_principal_union.trim().is_empty()
                && name == canonical_general_key(&c.general_principal_union))
                || c.generales_estamina
                    .iter()
                    .any(|n| name == canonical_general_key(n))
        })
}
fn rally_slot(preset: u8, wh: Size) -> Option<Point> {
    let x = [56, 116, 177, 238, 299, 360, 421, 482].get(preset.checked_sub(1)? as usize)?;
    Some(scale_pt((2 * x, 210), wh))
}

pub fn war(ts: &[OcrToken]) -> bool {
    if join_form(ts) {
        return false;
    }
    let low = join_tokens(ts);
    !renewal(ts)
        && !native_active(ts)
        && !blocked(&low)
        && has_any(&low, "alliance_war")
        && has_any(&low, "war_sub")
}

/// Check the green tick on the left of Monster War. Never toggle an uncertain checkbox.
/// Uses both the calibrated static tick region and a region relative to the detected
/// Monster War label so slight DPI/aspect shifts on instances like TOMAS R3 do not cause false negatives.
pub fn monsters_enabled(f: &RawFrame, ts: &[OcrToken]) -> bool {
    let wh = (f.width, f.height);
    let Some(lbl) = ts.iter().find(|t| {
        t.conf >= 0.45
            && matches!(pos(t, wh), (70..=270, 125..=195))
            && {
                let flat = normalize(&t.text).replace([' ', '.', ':', ','], "");
                flat.contains("monsterwar") || flat.contains("guerrademonstruos")
            }
    }) else {
        return false;
    };
    let count_green = |x0: i32, x1: i32, y0: i32, y1: i32| -> usize {
        let mut green = 0usize;
        for y in y0.max(0)..y1.min(960) {
            for x in x0.max(0)..x1.min(540) {
                let (px, py) = scale_pt((2 * x, 2 * y), wh);
                let i = 4 * (py as usize * f.width as usize + px as usize);
                if let Some([r, g, b]) = f.rgba.get(i..i + 3) {
                    if *g > 110 && *g > r.saturating_add(28) && *g > b.saturating_add(35) {
                        green += 1;
                    }
                }
            }
        }
        green
    };
    if count_green(54, 83, 146, 172) >= 6 {
        return true;
    }
    let (lx, ly) = pos(lbl, wh);
    count_green(lx - 108, lx - 38, ly - 18, ly + 18) >= 6
}

/// Returns a literal Spanish diagnostic reason if the screen displays a blocking condition
/// (insufficient stamina, full march queues, closed/full rally, disconnect, popup).
pub fn detect_blocker_reason(ts: &[OcrToken]) -> Option<&'static str> {
    let low = join_tokens(ts);
    if ["not enough stamina", "insufficient stamina", "estamina insuficiente"]
        .iter()
        .any(|s| low.contains(s))
    {
        return Some("estamina insuficiente");
    }
    if [
        "march queues full",
        "no available march",
        "no hay marchas",
        "march limit",
        "limite de marchas",
        "colas de marcha llenas",
    ]
    .iter()
    .any(|s| low.contains(s))
    {
        return Some("huecos de marcha llenos");
    }
    if [
        "rally is full",
        "rally full",
        "rally has started",
        "rally closed",
        "rally no longer exists",
        "el rally esta lleno",
        "reunion llena",
        "el rally ya comenzo",
        "already marched",
    ]
    .iter()
    .any(|s| low.contains(s))
    {
        return Some("rally cerrado/lleno");
    }
    if has_any(&low, "disconnect") {
        return Some("cuenta desconectada");
    }
    if has_any(&low, "monthly_card") {
        return Some("popup Rally Monthly Card");
    }
    None
}

pub fn march(ts: &[OcrToken], wh: Size) -> Option<Point> {
    let low = join_tokens(ts);
    if blocked(&low)
        || ((has_any(&low, "alliance_war") || has_any(&low, "war_sub")) && !join_form(ts))
        || ["auto_join", "battle_logs"]
            .iter()
            .any(|k| has_any(&low, k))
    {
        return None;
    }
    ts.iter()
        .find(|t| {
            t.conf >= 0.65
                && matches!(pos(t, wh), (275..=539, 825..=959))
                && is_exact_any(&t.text, "march")
        })
        .map(|t| (t.x, t.y))
}

fn timer(text: &str) -> Option<u32> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let c = RE
        .get_or_init(|| {
            Regex::new(r"(?:^|[^\d:])(?:(\d{1,2}):)?([0-5]?\d):([0-5]\d)(?:$|[^\d:])").unwrap()
        })
        .captures(text)?;
    Some(
        c.get(1).map_or(0, |h| h.as_str().parse::<u32>().unwrap()) * 3600
            + c[2].parse::<u32>().ok()? * 60
            + c[3].parse::<u32>().ok()?,
    )
}

pub const SEARCH_LIMIT: usize = 6;

#[derive(Clone, Debug)]
struct RallyKey {
    target: Option<String>,
    leader: Option<String>,
    boss: Option<&'static str>,
    seconds: Option<u32>,
}

impl RallyKey {
    fn same(&self, other: &Self) -> bool {
        if let (Some(a), Some(b)) = (&self.target, &other.target) {
            return a == b;
        }
        if let (Some(a), Some(b)) = (&self.leader, &other.leader) {
            return a == b && self.boss == other.boss;
        }
        self.boss == other.boss
            && match (self.seconds, other.seconds) {
                (Some(a), Some(b)) => a.abs_diff(b) <= 5,
                (a, b) => a == b,
            }
    }
}

#[derive(Default)]
pub struct RallySearch {
    seen: Vec<RallyKey>,
    previous: Vec<(String, i32)>,
    pub swipes: usize,
}

impl RallySearch {
    pub fn count(&self) -> usize {
        self.seen.len()
    }

    pub fn next<'a>(
        &mut self,
        cards: &'a [Card],
        task: &RallyTask,
        age: Duration,
    ) -> Option<&'a Card> {
        // Only consume the chosen row. Another reachable row can be used after confirmation.
        let mut matched = [false; SEARCH_LIMIT];
        let mut candidates = Vec::new();
        for card in cards {
            if let Some(i) = self
                .seen
                .iter()
                .enumerate()
                .position(|(i, k)| !matched[i] && k.same(&card.key))
            {
                matched[i] = true;
                continue;
            }
            if self.seen.len() + candidates.len() >= SEARCH_LIMIT {
                break;
            }
            if card.eligible(task) && card.in_time(age) {
                candidates.push(card);
            } else if card.monster || card.key.target.is_some() {
                matched[self.seen.len()] = true;
                self.seen.push(card.key.clone());
            }
        }
        let card = candidates.into_iter().min_by_key(|card| card.margin())?;
        self.seen.push(card.key.clone());
        Some(card)
    }

    pub fn advance(&mut self, ts: &[OcrToken], wh: Size) -> bool {
        if self.count() >= SEARCH_LIMIT || self.swipes >= SEARCH_LIMIT || !war(ts) {
            return false;
        }
        // Attacking and clipped cards have no Join button. Their labels still indicate content.
        let mut rows = Vec::new();
        for t in ts {
            let (x, y) = pos(t, wh);
            if t.conf < 0.5 || !(190..=870).contains(&y) {
                continue;
            }
            let flat = normalize(&t.text).replace(' ', "");
            if (x >= 370 && (is_exact_any(&flat, "join") || is_exact_any(&flat, "joined")))
                || matches!(
                    flat.as_str(),
                    "rallying"
                        | "attacking"
                        | "reuniendo"
                        | "atacando"
                        | "bossmonster"
                        | "monstruojefe"
                        | "jefemonstruo"
                )
                || (x >= 320 && coordinates(&flat).is_some())
            {
                rows.push((flat, y));
            }
        }
        rows.sort_by_key(|r| r.1);
        if rows.is_empty() || rows.iter().all(|(_, y)| *y < 520) {
            return false;
        }
        if self.previous.len() == rows.len()
            && self
                .previous
                .iter()
                .zip(&rows)
                .all(|((a, y), (b, z))| a == b && y.abs_diff(*z) < 12)
        {
            return false;
        }
        self.previous = rows;
        self.swipes += 1;
        true
    }
}

// OCR sometimes attaches the map pin as an extra digit before XXXX:YYYY.
fn coordinates(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"([0-9]{4}:[0-9]{4})$").unwrap());
    re.find(text).map(|m| m.as_str().to_owned())
}

fn parse_explicit_duration_secs(text: &str) -> Option<u32> {
    static RE_MIN: OnceLock<Regex> = OnceLock::new();
    static RE_HR: OnceLock<Regex> = OnceLock::new();
    let low = normalize(text);
    let re_min = RE_MIN.get_or_init(|| {
        Regex::new(r"(?:^|[^0-9])(5|10|30|60)\s*(?:min(?:utos?|s)?|m)(?:$|[^a-z0-9])").unwrap()
    });
    let mut found: Option<u32> = None;
    for cap in re_min.captures_iter(&low) {
        if let Ok(m) = cap[1].parse::<u32>() {
            let secs = m * 60;
            found = Some(found.map_or(secs, |prev| prev.max(secs)));
        }
    }
    let re_hr = RE_HR.get_or_init(|| {
        Regex::new(r"(?:^|[^0-9])1\s*(?:hour|hora|hr|h)(?:$|[^a-z0-9])").unwrap()
    });
    if re_hr.is_match(&low) {
        found = Some(found.map_or(3600, |prev| prev.max(3600)));
    }
    found
}

#[derive(Debug, Clone)]
struct ObservedRally {
    max_remaining_secs: u32,
    explicit_duration_secs: Option<u32>,
    last_seen_ts: i64,
}

/// Tracks rallies seen across scans (scoped per collective/account) so a 10m/30m/60m rally
/// whose remaining countdown later drops below 5:00 (300s) is STILL remembered as original > 5 min
/// and NEVER joined.
#[derive(Default, Debug)]
pub struct RallyDurationTracker {
    entries: HashMap<String, ObservedRally>,
}

impl RallyDurationTracker {
    pub fn observe_cards(&mut self, scope: &str, cards: &mut [Card], now: i64) {
        self.entries.retain(|_, v| now - v.last_seen_ts <= 3900);
        for card in cards.iter_mut() {
            let Some(sid) = card.stable_id() else {
                continue;
            };
            let key = format!("{scope}|{sid}");
            let entry = self.entries.entry(key).or_insert(ObservedRally {
                max_remaining_secs: 0,
                explicit_duration_secs: None,
                last_seen_ts: now,
            });
            entry.last_seen_ts = now;
            if let Some(s) = card.seconds {
                if s > entry.max_remaining_secs {
                    entry.max_remaining_secs = s;
                }
            }
            if let Some(d) = card.explicit_duration_secs {
                entry.explicit_duration_secs =
                    Some(entry.explicit_duration_secs.map_or(d, |prev| prev.max(d)));
            }
            if entry.max_remaining_secs > crate::models::ENFORCED_RALLY_MAX_SECONDS
                || entry
                    .explicit_duration_secs
                    .is_some_and(|d| d != crate::models::ENFORCED_RALLY_MAX_SECONDS)
            {
                card.observed_original_gt_5min = true;
            }
        }
    }
}

/// Pure OCR locator for the exact requested rally duration button (e.g. `5 min`) inside the
/// Launch Rally / Iniciar Guerra de Alianza dialog. Uses strict numeric boundaries so "15 min"
/// or "50 min" can never match "5 min".
pub fn find_rally_duration_option(ts: &[OcrToken], wh: Size, minutes: u16) -> Option<Point> {
    let low = join_tokens(ts);
    if ts.is_empty() || blocked(&low) || i18n::is_insufficient_gems_or_store(&low) {
        return None;
    }
    let pattern = format!(
        r"(?:^|[^0-9]){}\s*(?:min(?:utos?|s)?|m)(?:$|[^a-z0-9])",
        minutes
    );
    let re = Regex::new(&pattern).ok()?;
    let mut matches = ts.iter().filter(|t| {
        t.conf >= 0.65 && {
            let (_, y) = pos(t, wh);
            (180..=780).contains(&y)
        } && re.is_match(&normalize(&t.text))
    });
    let hit = matches.next()?;
    if matches.next().is_some() {
        return None; // Ambiguous duplicate duration label
    }
    Some((hit.x, hit.y))
}

/// Pure OCR locator for the rally confirmation button in the rally duration dialog.
/// Never falls back to a blind hardcoded screen coordinate.
pub fn find_rally_duration_confirm(ts: &[OcrToken], wh: Size) -> Option<Point> {
    let low = join_tokens(ts);
    if ts.is_empty() || blocked(&low) || i18n::is_insufficient_gems_or_store(&low) {
        return None;
    }
    let mut matches = ts.iter().filter(|t| {
        t.conf >= 0.65
            && pos(t, wh).1 >= 480
            && (is_exact_any(&t.text, "rally")
                || is_exact_any(&t.text, "confirm")
                || matches!(
                    normalize(&t.text).as_str(),
                    "start rally" | "iniciar rally" | "iniciar" | "launch" | "alliance war" | "guerra de alianza"
                ))
    });
    let hit = matches.next()?;
    Some((hit.x, hit.y))
}

/// Visual + OCR verification after tapping the 5-minute option in the Launch Rally dialog.
/// Ensures:
/// 1) The requested duration (5 min) is STILL present and unambiguous in OCR,
/// 2) The explicit confirm button is present in OCR (never blind-confirm),
/// 3) If pixel highlights distinguish radio/button options, no OTHER duration (10/30/60 min)
///    is more strongly highlighted than the requested 5-minute option.
pub fn verify_rally_duration_selected(
    frame: &RawFrame,
    ts: &[OcrToken],
    minutes: u16,
) -> Result<Point, String> {
    let wh = (frame.width, frame.height);
    let Some(opt_pt) = find_rally_duration_option(ts, wh, minutes) else {
        return Err(format!(
            "Opción de duración {minutes} min no verificada en OCR del diálogo de rally"
        ));
    };
    let Some(confirm_pt) = find_rally_duration_confirm(ts, wh) else {
        return Err("Botón de confirmación de rally no verificado en OCR".into());
    };

    // Sample highlight score (warm gold/green/bright radio/button pixels) around the chosen option
    // vs any other visible duration option (10/30/60 min).
    let highlight_score = |pt: Point| -> usize {
        let rx = (frame.width as i32 * 52 / 540).max(12);
        let ry = (frame.height as i32 * 22 / 960).max(8);
        let x0 = (pt.0 - rx).max(0);
        let x1 = (pt.0 + rx).min(frame.width as i32);
        let y0 = (pt.1 - ry).max(0);
        let y1 = (pt.1 + ry).min(frame.height as i32);
        let mut score = 0usize;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = 4 * (y as usize * frame.width as usize + x as usize);
                if let Some([r, g, b]) = frame.rgba.get(i..i + 3) {
                    let is_green = *g > 130 && *g > r.saturating_add(30) && *g > b.saturating_add(30);
                    let is_gold = *r > 165 && *g > 130 && *b < 110 && r.saturating_sub(*b) > 60;
                    if is_green || is_gold {
                        score += 1;
                    }
                }
            }
        }
        score
    };

    let wanted_score = highlight_score(opt_pt);
    let mut other_scores = Vec::new();
    for other_m in [5u16, 10, 30, 60] {
        if other_m == minutes {
            continue;
        }
        if let Some(op) = find_rally_duration_option(ts, wh, other_m) {
            other_scores.push((other_m, highlight_score(op)));
        }
    }
    if let Some((other_m, other_s)) = other_scores
        .iter()
        .copied()
        .max_by_key(|&(_, s)| s)
    {
        // If another duration option clearly has an active green/gold selection highlight and ours does not, abort!
        if other_s >= 15 && other_s > wanted_score.saturating_mul(2).saturating_add(10) {
            return Err(format!(
                "Duración {other_m} min aparece seleccionada en lugar de {minutes} min (score {other_s} vs {wanted_score}) — cancelado"
            ));
        }
    }
    Ok(confirm_pt)
}

#[derive(Debug)]
pub struct Card {
    key: RallyKey,
    pub point: Point,
    pub joined: bool,
    pub target_text: String,
    boss: Option<&'static str>,
    monster: bool,
    seconds: Option<u32>,
    travel: Option<u32>,
    pub explicit_duration_secs: Option<u32>,
    pub observed_original_gt_5min: bool,
}
impl Card {
    pub fn stable_id(&self) -> Option<String> {
        if let Some(ref target) = self.key.target {
            return Some(format!(
                "t:{}:{}:{}",
                target,
                self.key.leader.as_deref().unwrap_or(""),
                self.boss.unwrap_or("")
            ));
        }
        if let Some(ref leader) = self.key.leader {
            return Some(format!("l:{}:{}", leader, self.boss.unwrap_or("")));
        }
        None
    }

    /// True ONLY when this rally is verified as an original 5-minute rally (never 10m/30m/60m
    /// even if its remaining countdown has ticked below 5:00).
    pub fn original_duration_is_5min(&self) -> bool {
        if self.observed_original_gt_5min {
            return false;
        }
        if self
            .explicit_duration_secs
            .is_some_and(|d| d != crate::models::ENFORCED_RALLY_MAX_SECONDS)
        {
            return false;
        }
        self.seconds
            .is_some_and(|s| s > 0 && s <= crate::models::ENFORCED_RALLY_MAX_SECONDS)
    }

    fn margin(&self) -> Option<u32> {
        self.seconds?.checked_sub(self.travel?)
    }

    pub fn in_time(&self, age: Duration) -> bool {
        // One second for the last partial tick and dispatch. Never wait out this margin.
        self.margin()
            .is_some_and(|s| Duration::from_secs(s.into()) > age + Duration::from_secs(1))
    }

    pub fn timing(&self) -> String {
        match (self.seconds, self.travel) {
            (Some(left), Some(travel)) => format!("quedan {left} s · viaje {travel} s"),
            _ => "relojes sin verificar".into(),
        }
    }

    pub fn eligible(&self, c: &RallyTask) -> bool {
        let eff_max = c.effective_max_segundos();
        !self.joined
            && self.original_duration_is_5min()
            && (self.monster || (!c.solo_jefes && c.jefes_permitidos.is_empty()))
            && (c.jefes_permitidos.is_empty()
                || c.jefes_permitidos.iter().any(|s| {
                    s.eq_ignore_ascii_case("todos")
                        || self.boss.is_some_and(|b| s.eq_ignore_ascii_case(b))
                }))
            && self.in_time(Duration::ZERO)
            && self.seconds.is_some_and(|n| n <= eff_max)
    }

    /// Literal reason why a visible rally card was NOT joined (for latency & skip diagnostics).
    pub fn skip_reason(&self, c: &RallyTask, age: Duration) -> Option<String> {
        if self.joined {
            return Some("ya unido (Joined)".into());
        }
        if self.observed_original_gt_5min {
            return Some(
                "duración original > 5 min (rally de 10/30/60 min detectado previamente aunque queden ≤5 min)".into(),
            );
        }
        if let Some(d) = self.explicit_duration_secs {
            if d != crate::models::ENFORCED_RALLY_MAX_SECONDS {
                return Some(format!(
                    "duración original {} min (solo se permiten rallies de 5 min)",
                    d / 60
                ));
            }
        }
        if !self.monster && (c.solo_jefes || !c.jefes_permitidos.is_empty()) {
            return Some("no reconocido como monstruo/jefe PvE".into());
        }
        if !c.jefes_permitidos.is_empty()
            && !c.jefes_permitidos.iter().any(|s| {
                s.eq_ignore_ascii_case("todos")
                    || self.boss.is_some_and(|b| s.eq_ignore_ascii_case(b))
            })
        {
            return Some(format!(
                "filtrado por jefes_permitidos (jefe={})",
                self.boss.unwrap_or("desconocido")
            ));
        }
        let eff_max = c.effective_max_segundos();
        match (self.seconds, self.travel) {
            (None, _) | (_, None) => Some("relojes de rally o viaje sin leer en OCR".into()),
            (Some(s), Some(_t)) if s > crate::models::ENFORCED_RALLY_MAX_SECONDS => Some(format!(
                "duración original > 5 min (quedan {s}s > 300s)"
            )),
            (Some(s), Some(_t)) if s > eff_max => Some(format!(
                "supera max_segundos ({s}s > {eff_max}s)"
            )),
            (Some(s), Some(t)) if !self.in_time(age) => Some(format!(
                "sin tiempo para llegar (quedan {s}s <= viaje {t}s + latencia {}s)",
                age.as_secs()
            )),
            _ => None,
        }
    }

    pub fn boss_label(&self) -> &'static str {
        self.boss.unwrap_or("monstruo")
    }
    pub fn confirmations(&self, cards: &[Card]) -> usize {
        cards
            .iter()
            .filter(|c| c.joined && c.boss == self.boss)
            .count()
    }
}

pub fn parse_rally_cards(ts: &[OcrToken], wh: Size) -> Vec<Card> {
    let mut out = vec![];
    for button in ts.iter().filter(|t| {
        t.conf >= 0.5
            && matches!(pos(t, wh), (370..=539, 190..=870))
            && (is_exact_any(&t.text, "join") || is_exact_any(&t.text, "joined"))
    }) {
        let y = pos(button, wh).1;
        let mut band = String::new();
        let mut target = String::new();
        let mut seconds: Option<u32> = None;
        let mut travel: Option<u32> = None;
        let mut target_xy = None;
        let mut leader_xy = None;
        for t in ts {
            let (x, ty) = pos(t, wh);
            if t.conf < 0.5 || ty < 190 || !(y - 260..=y + 30).contains(&ty) {
                continue;
            }
            let text = normalize(&t.text);
            band.push_str(&format!(" {text}"));
            if x >= 220 {
                target.push_str(&format!(" {text}"));
            }
            if let Some(xy) = coordinates(&text.replace(' ', "")) {
                if x >= 320 {
                    target_xy = Some(xy);
                } else if x < 220 {
                    leader_xy = Some(xy);
                }
            }
            // The countdown under Join is travel time, not the rally deadline.
            if t.conf >= 0.65 && (ty - y).abs() <= 30 {
                if let Some(value) = timer(&text.replace(' ', "")) {
                    if x < 370 {
                        seconds = Some(seconds.map_or(value, |n| n.min(value)));
                    } else if ty >= y - 3 {
                        travel = Some(travel.map_or(value, |n| n.max(value)));
                    }
                }
            }
        }
        let boss = i18n::canonical_boss(&target);
        let explicit_duration_secs = parse_explicit_duration_secs(&band);
        let flat = band.replace(' ', "");
        let monster = !flat.contains("pvp")
            && !flat.contains("jcj")
            && (boss.is_some()
                || ["bossmonster", "monstruojefe", "jefemonstruo"]
                    .iter()
                    .any(|s| flat.contains(s)));
        out.push(Card {
            key: RallyKey {
                target: target_xy,
                leader: leader_xy,
                boss,
                seconds,
            },
            point: (button.x, button.y),
            joined: is_exact_any(&button.text, "joined"),
            target_text: target,
            boss,
            monster,
            seconds,
            travel,
            explicit_duration_secs,
            observed_original_gt_5min: false,
        });
    }
    out.sort_by_key(|c| c.point.1);
    out
}

fn label<'a>(ts: &'a [OcrToken], names: &[&str]) -> Option<&'a OcrToken> {
    ts.iter()
        .find(|t| t.conf >= 0.65 && names.contains(&normalize(&t.text).as_str()))
}

const MAIN: &[&str] = &[
    "main general",
    "general principal",
    "select general",
    "seleccionar general",
    "sin general",
    "no general",
];
const BUSY: &[&str] = &[
    "marching",
    "wall",
    "duty",
    "marchando",
    "en marcha",
    "muralla",
    "servicio",
    "ocupado",
    "busy",
    "unavailable",
    "no disponible",
    "returning",
    "regresando",
    "wounded",
    "herido",
];
const EMPTY: &[&str] = &[
    "no general",
    "sin general",
    "no main general",
    "sin general principal",
    "select general",
    "seleccionar general",
];
const NO_FREE: &[&str] = &[
    "no favorites",
    "sin favoritos",
    "no available generals",
    "no hay generales disponibles",
    "no favorite generals",
    "no hay generales favoritos",
];
fn filtered(ts: &[OcrToken]) -> bool {
    label(
        ts,
        &[
            "favorite generals",
            "generales favoritos",
            "favorites only",
            "solo favoritos",
            "no favorites",
            "sin favoritos",
            "no favorite generals",
            "no hay generales favoritos",
        ],
    )
    .is_some()
}
/// Look for a specific named free general (e.g. Nathan Green / Nathaniel Greene or Baibars)
/// in the currently visible general list (works on both All Generals and Favorites screens).
fn named_general<'a>(ts: &'a [OcrToken], wh: Size, target_name: &str) -> Option<&'a OcrToken> {
    let target = target_name.trim();
    if target.is_empty() {
        return None;
    }
    let target_norm = normalize(target);
    let target_key = canonical_general_key(target);
    ts.iter()
        .filter(|t| {
            t.conf >= 0.7
                && pos(t, wh).0 >= 320
                && matches!(normalize(&t.text).as_str(), "select" | "seleccionar")
        })
        .find(|button| {
            let row = ts
                .iter()
                .filter(|t| (pos(t, wh).1 - pos(button, wh).1).abs() <= 65)
                .map(|t| normalize(&t.text))
                .collect::<Vec<_>>()
                .join(" ");
            if BUSY.iter().any(|s| row.contains(s)) {
                return false;
            }
            let row_key = canonical_general_key(&row);
            row.contains(&target_norm)
                || (!target_key.is_empty() && row_key.contains(&target_key))
        })
}

fn favorite<'a>(ts: &'a [OcrToken], wh: Size, preferred: &[String]) -> Option<&'a OcrToken> {
    if !filtered(ts) {
        return None;
    }
    ts.iter()
        .filter(|t| {
            t.conf >= 0.7
                && pos(t, wh).0 >= 320
                && matches!(normalize(&t.text).as_str(), "select" | "seleccionar")
        })
        .filter_map(|button| {
            let row = ts
                .iter()
                .filter(|t| (pos(t, wh).1 - pos(button, wh).1).abs() <= 65)
                .map(|t| normalize(&t.text))
                .collect::<Vec<_>>()
                .join(" ");
            if BUSY.iter().any(|s| row.contains(s)) {
                return None;
            }
            let row_key = canonical_general_key(&row);
            let priority = preferred
                .iter()
                .position(|n| {
                    !n.trim().is_empty()
                        && (row.contains(&normalize(n)) || row_key.contains(&canonical_general_key(n)))
                })
                .unwrap_or(usize::MAX);
            Some(((priority, button.y), button))
        })
        .min_by_key(|v| v.0)
        .map(|v| v.1)
}

fn preset_control<'a>(ts: &'a [OcrToken], preset: u8, actions: &[&str]) -> Option<&'a OcrToken> {
    let roman =
        ["i", "ii", "iii", "iv", "v", "vi", "vii", "viii"].get(preset.checked_sub(1)? as usize)?;
    let numbers = [preset.to_string(), roman.to_string()];
    let matches_slot = |text: &str| {
        ["preset", "preajuste", "formacion"]
            .iter()
            .any(|prefix| numbers.iter().any(|n| text == format!("{prefix} {n}")))
    };
    // A list of numbered presets does not identify which one is active.
    let mut titles = ts
        .iter()
        .filter(|t| t.conf >= 0.7)
        .map(|t| normalize(&t.text))
        .filter(|text| {
            ["preset ", "preajuste ", "formacion "]
                .iter()
                .any(|prefix| text.starts_with(prefix))
        });
    let active = titles.next().is_some_and(|title| matches_slot(&title)) && titles.next().is_none();
    ts.iter().find(|t| {
        let text = normalize(&t.text);
        t.conf >= 0.7
            && actions.iter().any(|action| {
                (active && (text == *action || text == format!("{action} preset")))
                    || text
                        .strip_prefix(action)
                        .and_then(|v| v.strip_prefix(' '))
                        .is_some_and(matches_slot)
            })
    })
}
fn needs_update(ts: &[OcrToken], used: bool) -> bool {
    used || label(ts, EMPTY).is_some() || label(ts, BUSY).is_some()
}

fn total(ts: &[OcrToken], n: u8) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"^(?:total troops|troops|tropas|total de tropas)\s*:?\s*([01])(?:\s*/\s*[\d.,]+)?$",
        )
        .unwrap()
    });
    ts.iter().any(|t| {
        t.conf >= 0.7
            && re
                .captures(&normalize(&t.text))
                .is_some_and(|c| c[1] == n.to_string())
    })
}

fn troop_plus<'a>(ts: &'a [OcrToken], wh: Size, kind: &str) -> Option<&'a OcrToken> {
    let names: &[&str] = match normalize(kind).as_str() {
        "caballo" | "caballo 1" => &[
            "mounted",
            "cavalry",
            "caballeria",
            "caballo",
            "mounted troops",
        ],
        "arquero" | "arquero 1" => &["ranged", "archers", "arqueros", "ranged troops"],
        "terrestre" | "terrestre 1" => &[
            "ground",
            "infantry",
            "terrestre",
            "infanteria",
            "ground troops",
        ],
        _ => return None,
    };
    ts.iter().find(|b| {
        let (x, y) = pos(b, wh);
        if b.text.trim() != "+" || b.conf < 0.7 || x < 320 || !(200..810).contains(&y) {
            return false;
        }
        let mut tier = false;
        let mut allowed = false;
        for t in ts.iter().filter(|t| (pos(t, wh).1 - y).abs() <= 18) {
            let text = normalize(&t.text);
            if ["siege", "asedio", "maquina"]
                .iter()
                .any(|s| text.contains(s))
            {
                return false;
            }
            if t.conf < 0.7 {
                continue;
            }
            tier |= matches!(text.as_str(), "t1" | "tier 1" | "nivel 1");
            for name in names {
                if text == *name {
                    allowed = true
                }
                if text == format!("{name} t1") || text == format!("t1 {name}") {
                    allowed = true;
                    tier = true;
                }
            }
        }
        allowed && tier
    })
}

pub async fn tap(cli: &AdbClient, pt: Point) -> Option<()> {
    cli.tap(pt.0, pt.1).await.ok()?;
    sleep(Duration::from_millis(700)).await;
    Some(())
}

impl BotEngine {
    async fn rally_screen(&self, cli: &AdbClient) -> Option<(Size, Vec<OcrToken>)> {
        let (f, ts) = self.fast_ocr(cli, None).await.ok()?;
        if ts.is_empty()
            || renewal(&ts)
            || blocked(&join_tokens(&ts))
            || i18n::is_auto_join_screen(&ts)
        {
            self.dismiss_popup(cli, (f.width, f.height), &ts).await;
            return None;
        }
        Some(((f.width, f.height), ts))
    }
    pub async fn setup(&self, cli: &AdbClient) -> Option<(Size, Vec<OcrToken>)> {
        // Poll immediately. While Join is opening, the previous footer can still be visible.
        for _ in 0..5 {
            let (f, ts) = self.fast_ocr(cli, None).await.ok()?;
            let wh = (f.width, f.height);
            if renewal(&ts) || blocked(&join_tokens(&ts)) || i18n::is_auto_join_screen(&ts) {
                return None;
            }
            if march(&ts, wh).is_some() {
                return Some((wh, ts));
            }
        }
        None
    }
    async fn formation(&self, cli: &AdbClient, c: &RallyTask) -> Option<(Size, Vec<OcrToken>)> {
        if c.modo_seleccion != "preset" {
            return self.setup(cli).await;
        }
        let (wh, ts) = self.rally_screen(cli).await?;
        if march(&ts, wh).is_none() {
            preset_control(&ts, c.preset, &["save", "guardar"])?;
        }
        Some((wh, ts))
    }

    /// Selects the requested named general (e.g. Nathan Green for main, Baibars for assistant),
    /// or optionally falls back to a free favorite general if `allow_fav_fallback` is true.
    /// NEVER fails/blocks the march when the general is missing or busy: returns `NoGeneral` cleanly.
    async fn select_general_for_slot(
        &self,
        cli: &AdbClient,
        slot: &[&str],
        c: &RallyTask,
        target_name: &str,
        allow_fav_fallback: bool,
    ) -> Option<(GeneralPickOutcome, Size, Vec<OcrToken>)> {
        let (init_wh, init_ts) = self.formation(cli, c).await?;
        let Some(button) = label(&init_ts, slot) else {
            return Some((GeneralPickOutcome::NoGeneral, init_wh, init_ts));
        };
        cli.tap(button.x, button.y).await.ok()?;

        // Wait briefly for the general picker list to appear
        let mut opened_fav = false;
        let mut list = None;
        for _ in 0..6 {
            let (wh, ts) = self.rally_screen(cli).await?;
            let has_select = ts.iter().any(|t| {
                t.conf >= 0.7
                    && pos(t, wh).0 >= 320
                    && matches!(normalize(&t.text).as_str(), "select" | "seleccionar")
            });
            if filtered(&ts) || (!target_name.trim().is_empty() && has_select) {
                list = Some((wh, ts));
                break;
            }
            if !opened_fav && (allow_fav_fallback || target_name.trim().is_empty()) {
                if let Some(tab) = label(&ts, &["favorites", "favoritos"]) {
                    cli.tap(tab.x, tab.y).await.ok()?;
                    opened_fav = true;
                }
            }
        }
        let Some((mut wh, mut ts)) = list else {
            let _ = cli.back().await;
            sleep(Duration::from_millis(600)).await;
            let (wh, ts) = self.formation(cli, c).await?;
            return Some((GeneralPickOutcome::NoGeneral, wh, ts));
        };

        let mut previous = None;
        let mut fallback_btn_seen = false;
        for _ in 0..8 {
            // 1) Try exact target general first (Nathan Green / Baibars / custom)
            if let Some(select) = named_general(&ts, wh, target_name) {
                cli.tap(select.x, select.y).await.ok()?;
                for _ in 0..5 {
                    let (wh, after) = self.rally_screen(cli).await?;
                    if filtered(&after) {
                        continue;
                    }
                    if march(&after, wh).is_some()
                        || preset_control(&after, c.preset, &["save", "guardar"]).is_some()
                    {
                        if slot == MAIN && label(&after, EMPTY).is_some() {
                            continue;
                        }
                        return Some((GeneralPickOutcome::ExactTarget, wh, after));
                    }
                }
                let _ = cli.back().await;
                sleep(Duration::from_millis(600)).await;
                let (wh, ts) = self.formation(cli, c).await?;
                return Some((GeneralPickOutcome::NoGeneral, wh, ts));
            }

            // 2) If configured to fall back to a favorite general and we are on Favorites tab
            if allow_fav_fallback && filtered(&ts) {
                if let Some(select) = favorite(&ts, wh, &c.generales_estamina) {
                    cli.tap(select.x, select.y).await.ok()?;
                    for _ in 0..5 {
                        let (wh, after) = self.rally_screen(cli).await?;
                        if filtered(&after) {
                            continue;
                        }
                        if march(&after, wh).is_some()
                            || preset_control(&after, c.preset, &["save", "guardar"]).is_some()
                        {
                            if slot == MAIN && label(&after, EMPTY).is_some() {
                                continue;
                            }
                            return Some((GeneralPickOutcome::FavoriteFallback, wh, after));
                        }
                    }
                    let _ = cli.back().await;
                    sleep(Duration::from_millis(600)).await;
                    let (wh, ts) = self.formation(cli, c).await?;
                    return Some((GeneralPickOutcome::NoGeneral, wh, ts));
                }
            }

            let page = join_tokens(&ts);
            let at_end = label(&ts, NO_FREE).is_some() || previous.as_ref() == Some(&page);
            if at_end {
                // If target wasn't found in All list and favorite fallback is enabled, try Favorites tab once
                if allow_fav_fallback && !filtered(&ts) && !fallback_btn_seen {
                    if let Some(tab) = label(&ts, &["favorites", "favoritos"]) {
                        fallback_btn_seen = true;
                        previous = None;
                        cli.tap(tab.x, tab.y).await.ok()?;
                        sleep(Duration::from_millis(550)).await;
                        (wh, ts) = self.rally_screen(cli).await?;
                        continue;
                    }
                }
                cli.back().await.ok()?;
                sleep(Duration::from_millis(700)).await;
                let (wh, ts) = self.formation(cli, c).await?;
                return Some((GeneralPickOutcome::NoGeneral, wh, ts));
            }

            previous = Some(page);
            let (x, y) = scale_pt((540, 1440), wh);
            cli.swipe(x, y, x, scale_pt((540, 640), wh).1, 420)
                .await
                .ok()?;
            sleep(Duration::from_millis(600)).await;
            (wh, ts) = self.rally_screen(cli).await?;
        }

        let _ = cli.back().await;
        sleep(Duration::from_millis(600)).await;
        let (wh, ts) = self.formation(cli, c).await?;
        Some((GeneralPickOutcome::NoGeneral, wh, ts))
    }

    async fn single_t1(&self, cli: &AdbClient, acc: &AccountConfig) -> Option<Point> {
        let c = &acc.tareas.rally;
        let preset = c.modo_seleccion == "preset";
        let main_target = c.general_principal_union.trim();
        let asst_target = c.general_asistente_union.trim();
        let allow_fav = c.join_fallback_is_favorite();

        let (main_outcome, mut wh, mut ts) = if preset || !main_target.is_empty() || allow_fav || c.usar_generales_favoritos {
            self.select_general_for_slot(cli, MAIN, c, main_target, allow_fav)
                .await?
        } else {
            let (wh, ts) = self.formation(cli, c).await?;
            (GeneralPickOutcome::NoGeneral, wh, ts)
        };

        let alone = main_outcome == GeneralPickOutcome::NoGeneral;
        if alone {
            for remove in [
                &[
                    "remove assistant",
                    "remove assistant general",
                    "quitar asistente",
                ][..],
                &[
                    "remove general",
                    "remove main general",
                    "quitar general",
                    "quitar general principal",
                ][..],
            ] {
                if let Some(button) = label(&ts, remove) {
                    let _ = tap(cli, (button.x, button.y)).await;
                    if let Some((nwh, nts)) = self.formation(cli, c).await {
                        wh = nwh;
                        ts = nts;
                    }
                }
            }
            let msg = if allow_fav {
                format!(
                    "⚠ [JOINER] Falta general principal '{}' y sin favoritos libres -> enviando tropa T1 sin general (unión no bloqueada)",
                    if main_target.is_empty() { "configurado" } else { main_target }
                )
            } else {
                format!(
                    "⚠ [JOINER] Falta general principal '{}' (fallback=sin_general) -> enviando tropa T1 sin general (unión no bloqueada)",
                    if main_target.is_empty() { "configurado" } else { main_target }
                )
            };
            self.log(&acc.nombre, msg).await;
        } else {
            let main_desc = match main_outcome {
                GeneralPickOutcome::ExactTarget => main_target.to_string(),
                GeneralPickOutcome::FavoriteFallback => format!("favorito libre (faltaba '{main_target}')"),
                GeneralPickOutcome::NoGeneral => "sin general".to_string(),
            };
            if !asst_target.is_empty() || c.usar_asistente_favorito {
                let asst_res = self
                    .select_general_for_slot(
                        cli,
                        &["assistant general", "general asistente"],
                        c,
                        asst_target,
                        allow_fav || c.usar_asistente_favorito,
                    )
                    .await;
                match asst_res {
                    Some((GeneralPickOutcome::ExactTarget, nwh, nts)) => {
                        wh = nwh;
                        ts = nts;
                        self.log(
                            &acc.nombre,
                            format!("✔ [JOINER] Generales seleccionados: principal={main_desc} + asistente={asst_target}"),
                        )
                        .await;
                    }
                    Some((GeneralPickOutcome::FavoriteFallback, nwh, nts)) => {
                        wh = nwh;
                        ts = nts;
                        self.log(
                            &acc.nombre,
                            format!("✔ [JOINER] Generales seleccionados: principal={main_desc} + asistente=favorito libre (faltaba '{asst_target}')"),
                        )
                        .await;
                    }
                    Some((GeneralPickOutcome::NoGeneral, nwh, nts)) => {
                        wh = nwh;
                        ts = nts;
                        self.log(
                            &acc.nombre,
                            format!("⚠ [JOINER] Falta asistente '{asst_target}' -> enviando tropa con principal={main_desc} sin asistente (unión no bloqueada)"),
                        )
                        .await;
                    }
                    None => {
                        self.log(
                            &acc.nombre,
                            format!("⚠ [JOINER] No se pudo abrir asistente '{asst_target}' -> continúa envío con principal={main_desc} sin bloquear"),
                        )
                        .await;
                    }
                }
            } else {
                self.log(
                    &acc.nombre,
                    format!("✔ [JOINER] General principal seleccionado: {main_desc} (sin asistente configurado)"),
                )
                .await;
            }
        }
        if preset
            && (if alone {
                label(&ts, EMPTY).is_some()
            } else {
                general_name(&ts, wh).is_some() && !needs_update(&ts, false)
            })
            && join_form(&ts)
            && one_unit(&ts, wh)
            && preset_control(&ts, c.preset, &["save", "guardar"]).is_none()
        {
            return march(&ts, wh);
        }
        let clear = label(&ts, &["clear", "reset", "limpiar", "restablecer"])?;
        tap(cli, (clear.x, clear.y)).await?;
        for page in 0..=6 {
            let (wh, ts) = self.formation(cli, c).await?;
            if !total(&ts, 0) {
                return None;
            }
            if let Some(plus) = troop_plus(&ts, wh, &c.tropa_t1) {
                tap(cli, (plus.x, plus.y)).await?;
                let (wh, after) = self.formation(cli, c).await?;
                if total(&after, 1) && troop_plus(&after, wh, &c.tropa_t1).is_some() {
                    if alone && label(&after, EMPTY).is_none() {
                        return None;
                    }
                    if !preset {
                        return march(&after, wh);
                    }
                    if !alone && label(&after, EMPTY).is_some() {
                        return None;
                    }
                    let save = preset_control(&after, c.preset, &["save", "guardar"])?;
                    {
                        let state = self.state.read().await;
                        let current = state.accounts.get(&acc.id)?;
                        if state.config.dry_run
                            || !current.corriendo
                            || !current.tareas.rally.activa
                            || current.tareas.rally.preset != c.preset
                            || current.tareas.rally.modo_seleccion != "preset"
                        {
                            return None;
                        }
                    }
                    tap(cli, (save.x, save.y)).await?;
                    // Reload the slot so a failed save cannot leave us marching the draft.
                    let (wh, saved) = self.load_preset(cli, c.preset).await?;
                    if !total(&saved, 1) || alone != label(&saved, EMPTY).is_some() {
                        return None;
                    }
                    return march(&saved, wh);
                }
                return None;
            }
            if page < 6 {
                let (x, y) = scale_pt((320, 1460), wh);
                cli.swipe(x, y, x, scale_pt((320, 850), wh).1, 420)
                    .await
                    .ok()?;
                sleep(Duration::from_millis(600)).await;
            }
        }
        None
    }
    async fn load_preset(&self, cli: &AdbClient, preset: u8) -> Option<(Size, Vec<OcrToken>)> {
        let (wh, ts) = self.setup(cli).await?;
        let pt = if join_form(&ts) {
            rally_slot(preset, wh)?
        } else {
            scale_pt(
                *crate::engine::PRESET_SLOTS_REF.get(preset.checked_sub(1)? as usize)?,
                wh,
            )
        };
        tap(cli, pt).await?;
        self.setup(cli).await
    }
    pub async fn preset_march(&self, cli: &AdbClient, preset: u8) -> Option<Point> {
        let (wh, ts) = self.load_preset(cli, preset).await?;
        march(&ts, wh)
    }
    pub async fn prepare_rally(
        &self,
        cli: &AdbClient,
        acc: &AccountConfig,
        used: bool,
    ) -> Option<Point> {
        let c = &acc.tareas.rally;
        match c.modo_seleccion.as_str() {
            "manual_t1" => self.single_t1(cli, acc).await,
            "preset" => {
                let (wh, current) = self.setup(cli).await?;
                if !join_form(&current) {
                    return None;
                }
                let (x, y) = rally_slot(c.preset, wh)?;
                // Load the configured troop before accepting even a matching general.
                cli.tap(x, y).await.ok()?;
                let (wh, mut ts) = self.setup(cli).await?;
                if !join_form(&ts) {
                    return None;
                }
                if !one_unit(&ts, wh) || general_name(&ts, wh).is_none() {
                    (_, ts) = self.setup(cli).await?;
                }
                if !join_form(&ts) {
                    return None;
                }
                if one_unit(&ts, wh)
                    && general_name(&ts, wh).is_some()
                    && (!needs_update(&ts, used) || preferred_ready(&ts, wh, c))
                {
                    return march(&ts, wh);
                }
                self.log(
                    &acc.nombre,
                    format!(
                        "Preset {} · buscando favorito libre (una tropa: {}, general: {})",
                        c.preset,
                        one_unit(&ts, wh),
                        general_name(&ts, wh).is_some()
                    ),
                )
                .await;
                if let Some(edit) = preset_control(&ts, c.preset, &["edit", "editar"]) {
                    tap(cli, (edit.x, edit.y)).await?;
                }
                self.single_t1(cli, acc).await
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const WH: Size = (540, 960);
    fn t(text: &str, x: i32, y: i32) -> OcrToken {
        OcrToken {
            text: text.into(),
            x,
            y,
            conf: 0.95,
        }
    }

    #[test]
    fn native_counter_is_distinct_from_footer() {
        let mut ts = vec![
            t("Alliance War", 272, 31),
            t("PvPWar", 141, 104),
            t("MonsterWar", 149, 159),
            t("Battle Logs", 149, 915),
            t("Auto-Join", 391, 915),
        ];
        assert!(war(&ts));
        assert!(parse_rally_cards(&ts, WH).is_empty());
        ts.push(t("Remaining Auto-Join: 00:01:00", 180, 860));
        assert!(native_active(&ts));
        assert!(!war(&ts));
        assert!(!native_active(&[t(
            "Remaining Auto-Join: 00:00:00",
            100,
            200
        )]));
        assert!(native_active(&[
            t("Tiempo restante de autounirse", 100, 200),
            t("04:22", 300, 200)
        ]));
    }
    #[test]
    fn monster_tick_requires_label_and_pixels() {
        let mut f = RawFrame {
            width: 540,
            height: 960,
            rgba: vec![0; 540 * 960 * 4],
        };
        let ts = [t("MonsterWar", 149, 159)];
        assert!(!monsters_enabled(&f, &ts));
        for x in 60..72 {
            f.rgba[(158 * 540 + x) * 4 + 1] = 170;
        }
        assert!(monsters_enabled(&f, &ts));
        assert!(!monsters_enabled(&f, &[]));
    }
    #[test]
    fn live_alliance_war_formation_is_not_a_rally_list() {
        let mut ts = vec![
            t("AllianceWar", 273, 30),
            t("Selecta Preset", 298, 153),
            t("Rallying", 270, 204),
            t("Main General", 227, 495),
            t("Nathanael Greene", 254, 532),
            t("1/1,324,150", 187, 804),
            t("8,093/38", 410, 848),
            t("Reset", 196, 920),
            t("March", 405, 920),
        ];
        let c = RallyTask {
            generales_estamina: vec!["Nathaniel Greene".into()],
            ..Default::default()
        };
        assert!(!war(&ts));
        assert_eq!(march(&ts, WH), Some((405, 920)));
        assert!(preferred_ready(&ts, WH, &c));
        assert_eq!(rally_slot(5, WH), Some((299, 105)));
        assert_eq!(rally_slot(5, (1080, 1920)), Some((598, 210)));
        assert_eq!(rally_slot(9, WH), None);
        ts[5].text = "11/1,324,150".into();
        assert!(!preferred_ready(&ts, WH, &c));
        ts.push(t("Auto-Join", 405, 920));
        assert!(march(&ts, WH).is_none());
    }
    #[test]
    fn march_only_on_verified_setup() {
        let m = t("March", 405, 915);
        assert_eq!(march(&[m.clone()], WH), Some((405, 915)));
        assert_eq!(
            march(&[t("Marchar", 810, 1830)], (1080, 1920)),
            Some((810, 1830))
        );
        for bad in [
            "Auto-Join",
            "Battle Logs",
            "Alliance War",
            "RallyMonthlyCard",
            "Cancel",
            "Not enough stamina",
        ] {
            assert!(march(&[m.clone(), t(bad, 5, 5)], WH).is_none());
        }
        for bad in [
            t("March", 390, 600),
            t("Marching", 405, 915),
            t("Create Presets", 405, 915),
        ] {
            assert!(march(&[bad], WH).is_none());
        }
    }
    #[test]
    fn scroll_reaches_sixth_rally_without_counting_overlap() {
        let c = RallyTask::default();
        let mut scan = RallySearch::default();
        for first in 1..=5 {
            let mut ts = vec![t("AllianceWar", 270, 30), t("MonsterWar", 145, 158)];
            for (n, y) in [(first, 460), (first + 1, 775)] {
                ts.push(t("Boss Monster", 270, y - 80));
                ts.push(t(&format!("90545:{n:04}"), 425, y - 70));
                ts.push(t(&format!("00:02:0{}", 6 - first), 200, y));
                ts.push(t("00:00:13", 450, y + 18));
                ts.push(t(if n == 6 { "Join" } else { "Joined" }, 450, y));
            }
            let cards = parse_rally_cards(&ts, WH);
            assert_eq!(scan.next(&cards, &c, Duration::ZERO).is_some(), first == 5);
            assert_eq!(scan.count(), first + 1);
            assert_eq!(scan.advance(&ts, WH), first < 5);
        }
        assert_eq!(scan.swipes, 4);
        let seventh = parse_rally_cards(
            &[
                t("Join", 450, 460),
                t("Boss Monster", 270, 380),
                t("0545:0007", 420, 390),
                t("01:00", 180, 460),
                t("00:04", 450, 478),
            ],
            WH,
        );
        assert!(scan.next(&seventh, &c, Duration::ZERO).is_none());
    }
    #[test]
    fn scroll_handles_attacking_but_stops_at_end_and_excludes_footer() {
        let mut scan = RallySearch::default();
        let mut ts = vec![
            t("AllianceWar", 270, 30),
            t("MonsterWar", 145, 158),
            t("Auto-Join", 400, 920),
        ];
        assert!(!scan.advance(&ts, WH));
        ts.extend([t("Attacking", 270, 530), t("00:00:24", 205, 780)]);
        assert!(scan.advance(&ts, WH));
        ts[4].text = "00:00:23".into();
        assert!(!scan.advance(&ts, WH));
        assert!(parse_rally_cards(&ts, WH).is_empty());
    }
    #[test]
    fn checks_both_clocks_and_prioritizes_the_tightest_viable_arrival() {
        let c = RallyTask {
            max_segundos: 0,
            ..Default::default()
        };
        let mut ts = vec![
            t("Boss Monster", 270, 380),
            t("Join", 459, 461),
            t("00:04:24", 204, 471),
            t("00:00:13", 459, 479),
            t("Boss Monster", 270, 690),
            t("Join", 459, 775),
            t("00:00:18", 204, 785),
            t("00:00:13", 459, 793),
        ];
        let cards = parse_rally_cards(&ts, WH);
        assert_eq!(cards[0].margin(), Some(251));
        assert_eq!(cards[1].margin(), Some(5));
        assert!(cards[1].in_time(Duration::from_millis(3999)));
        assert!(!cards[1].in_time(Duration::from_secs(4)));
        assert_eq!(
            RallySearch::default()
                .next(&cards, &c, Duration::ZERO)
                .unwrap()
                .point
                .1,
            775
        );
        assert_eq!(
            RallySearch::default()
                .next(&cards, &c, Duration::from_secs(4))
                .unwrap()
                .point
                .1,
            461
        );
        ts[7].text = "00:00:19".into();
        assert!(!parse_rally_cards(&ts, WH)[1].eligible(&c));
        ts.pop();
        assert!(!parse_rally_cards(&ts, WH)[1].eligible(&c));
        ts.remove(2);
        assert!(!parse_rally_cards(&ts, WH)[0].eligible(&c));
    }
    #[test]
    fn travel_time_does_not_revive_expired_rally() {
        let cards = parse_rally_cards(
            &[
                t("Boss Monster", 270, 760),
                t("Join", 450, 840),
                t("00:00:00", 205, 850),
                t("00:00:12", 450, 859),
            ],
            WH,
        );
        assert_eq!(cards.len(), 1);
        assert!(!cards[0].eligible(&RallyTask::default()));
    }
    #[test]
    fn distinct_cards_and_filters() {
        let mut ts = vec![
            t("Epic Cerberus", 350, 240),
            t("Joined", 444, 460),
            t("00:09:14", 100, 470),
            t("Tortuga de lava", 350, 550),
            t("Unirse", 444, 775),
            t("03:14", 100, 785),
            t("00:00:13", 450, 793),
            t("Join", 400, 912),
        ];
        let cards = parse_rally_cards(&ts, WH);
        assert_eq!(cards.len(), 2);
        let mut c = RallyTask::default();
        assert!(!cards[0].eligible(&c));
        assert_eq!(cards[0].seconds, Some(554));
        assert_eq!(cards[1].seconds, Some(194));
        assert!(cards[1].eligible(&c));
        c.jefes_permitidos = vec!["cerberus".into()];
        assert!(!cards[1].eligible(&c));
        c.jefes_permitidos = vec!["lava_turtle".into()];
        assert!(cards[1].eligible(&c));
        c.max_segundos = 190;
        assert!(!cards[1].eligible(&c));
        ts[4].text = "Unido".into();
        assert_eq!(cards[1].confirmations(&cards), 0);
        assert_eq!(cards[1].confirmations(&parse_rally_cards(&ts, WH)), 1);
        assert_eq!(i18n::canonical_boss("Pandora"), None);
    }
    #[test]
    fn reject_unknown_expired_or_pvp() {
        for text in ["00:00", "00:72", "", "01:00:00", "PvP 03:00"] {
            let cards = parse_rally_cards(
                &[
                    t("Join", 400, 420),
                    t("Boss Monster", 300, 260),
                    t(text, 200, 430),
                    t("00:00:04", 445, 438),
                ],
                WH,
            );
            assert!(!cards[0].eligible(&RallyTask::default()));
        }
    }
    #[test]
    fn one_t1_no_siege() {
        let mut ts = vec![
            t("Mounted T1", 200, 450),
            t("+", 450, 450),
            t("Troops: 1/100,000", 120, 155),
        ];
        assert!(troop_plus(&ts, WH, "Caballo 1").is_some());
        assert!(troop_plus(&ts, WH, "siege").is_none());
        assert!(total(&ts, 1));
        assert!(!total(&[t("Troops: 10", 120, 155)], 1));
        for name in [
            "Mounted T10",
            "Siege T1",
            "Máquinas de asedio T1",
            "Mounted",
        ] {
            ts[0].text = name.into();
            assert!(troop_plus(&ts, WH, "caballo").is_none());
        }
    }
    #[test]
    fn favorite_must_be_free() {
        let mut ts = vec![
            t("Favorite Generals", 210, 50),
            t("Greene", 155, 210),
            t("Select", 400, 220),
            t("Spartacus", 155, 400),
            t("Select", 400, 410),
        ];
        let names = ["Spartacus".into()];
        assert_eq!(favorite(&ts, WH, &names).unwrap().y, 410);
        ts.push(t("Duty", 240, 420));
        assert_eq!(favorite(&ts, WH, &names).unwrap().y, 220);
        ts.remove(0);
        assert!(favorite(&ts, WH, &names).is_none());
    }
    #[test]
    fn first_join_uses_saved_general_then_refreshes() {
        let ready = [t("Main General", 100, 110), t("Greene", 100, 140)];
        assert!(!needs_update(&ready, false));
        assert!(needs_update(&ready, true));
        for state in ["Marching", "Ocupado", "Sin general", "Select General"] {
            assert!(needs_update(&[t(state, 100, 100)], false));
        }
    }
    #[test]
    fn only_save_the_configured_preset() {
        let actions = ["save", "guardar"];
        let ts = [t("Preset V", 100, 60), t("Guardar", 400, 900)];
        assert!(preset_control(&ts, 5, &actions).is_some());
        assert!(preset_control(&ts, 4, &actions).is_none());
        assert!(preset_control(&ts[1..], 5, &actions).is_none());
        let ambiguous = [
            t("Preset IV", 100, 60),
            t("Preset V", 200, 60),
            t("Save", 400, 900),
        ];
        assert!(preset_control(&ambiguous, 5, &actions).is_none());
        let direct = [t("Save Preset 5", 400, 900)];
        assert!(preset_control(&direct, 5, &actions).is_some());
        assert!(preset_control(&direct, 0, &actions).is_none());
    }
    #[test]
    fn favorites_rotate_and_can_run_out() {
        let mut ts = vec![
            t("Generales favoritos", 200, 50),
            t("Greene", 110, 220),
            t("Seleccionar", 420, 220),
            t("Spartacus", 110, 430),
            t("Seleccionar", 420, 430),
        ];
        assert_eq!(favorite(&ts, WH, &[]).unwrap().y, 220);
        ts.push(t("En marcha", 120, 245));
        assert_eq!(favorite(&ts, WH, &[]).unwrap().y, 430);
        ts.push(t("Ocupado", 120, 460));
        assert!(favorite(&ts, WH, &[]).is_none());
        assert!(filtered(&ts) && label(&ts, BUSY).is_some());
        assert!(!filtered(&[t("Favoritos", 250, 120)]));
        assert!(filtered(&[t("Sin favoritos", 250, 120)]));
    }
    #[test]
    fn legacy_accounts_keep_presets() {
        let c: RallyTask = serde_json::from_str(r#"{"activa":false,"preset":5}"#).unwrap();
        assert_eq!(c.modo_seleccion, "preset");
        assert_eq!(c.preset, 5);
        assert!(!c.activa);
        // New defaults apply automatically to legacy accounts
        assert_eq!(c.general_principal_union, "Nathan Green");
        assert_eq!(c.general_asistente_union, "Baibars");
        assert_eq!(c.fallback_sin_general, "sin_general");
    }

    #[test]
    fn join_generals_nathan_green_baibars_ocr_and_never_block_fallback() {
        assert_eq!(canonical_general_key("Nathan Green"), "nathanaelgreene");
        assert_eq!(canonical_general_key("Nathaniel Greene"), "nathanaelgreene");
        assert_eq!(canonical_general_key("Baibars"), "baibars");
        assert_eq!(canonical_general_key("Balibars"), "baibars");

        // Named OCR matching picks Nathaniel Greene and Baibars when free, skips when busy
        let ts = vec![
            t("Generales", 200, 50),
            t("Nathaniel Greene", 130, 220),
            t("Seleccionar", 420, 220),
            t("Baibars", 130, 420),
            t("Seleccionar", 420, 420),
        ];
        assert_eq!(named_general(&ts, WH, "Nathan Green").unwrap().y, 220);
        assert_eq!(named_general(&ts, WH, "Baibars").unwrap().y, 420);

        // Default config: Nathan Green + Baibars, fallback = sin_general (never blocks!)
        let mut cfg = RallyTask::default();
        let (m1, a1, log1) = simulate_join_generals_plan(&cfg, &["Nathaniel Greene", "Baibars"], &["Spartacus"]);
        assert_eq!(m1.as_deref(), Some("Nathaniel Greene"));
        assert_eq!(a1.as_deref(), Some("Baibars"));
        assert!(log1.contains("Baibars"));

        // Missing Baibars -> sends with Nathan Green without assistant (never blocks)
        let (m2, a2, log2) = simulate_join_generals_plan(&cfg, &["Nathaniel Greene"], &["Spartacus"]);
        assert_eq!(m2.as_deref(), Some("Nathaniel Greene"));
        assert_eq!(a2, None);
        assert!(log2.contains("sin asistente") && log2.contains("no bloquea"));

        // Missing Nathan Green with default fallback=sin_general -> sends troop without general (never blocks)
        let (m3, a3, log3) = simulate_join_generals_plan(&cfg, &["Baibars"], &["Spartacus"]);
        assert_eq!(m3, None);
        assert_eq!(a3, None);
        assert!(log3.contains("sin general") && log3.contains("no bloquea"));

        // Configurable fallback=favorito -> uses free favorite when Nathan Green is missing
        cfg.fallback_sin_general = "favorito".into();
        let (m4, a4, log4) = simulate_join_generals_plan(&cfg, &["Baibars"], &["Spartacus"]);
        assert_eq!(m4.as_deref(), Some("Spartacus"));
        assert_eq!(a4.as_deref(), Some("Baibars"));
        assert!(log4.contains("favorito"));

        // Fallback=favorito but no favorites free -> still sends troop without general (never blocks!)
        let (m5, a5, log5) = simulate_join_generals_plan(&cfg, &[], &[]);
        assert_eq!(m5, None);
        assert_eq!(a5, None);
        assert!(log5.contains("sin general") && log5.contains("no bloquea"));
    }

    #[test]
    fn ten_minute_rally_remembered_and_rejected_even_when_remaining_drops_under_5_min() {
        let mut tracker = RallyDurationTracker::default();
        let cfg = RallyTask::default();

        // t=1000: 10-min rally appears with 09:40 remaining (580s > 300s) -> rejected and remembered!
        let ts_early = vec![
            t("Ymir Lv5", 350, 260),
            t("0512:0488", 420, 320),
            t("0500:0500", 120, 320),
            t("Join", 450, 460),
            t("00:09:40", 200, 465),
            t("00:00:15", 450, 478),
        ];
        let mut cards_early = parse_rally_cards(&ts_early, WH);
        tracker.observe_cards("srv239", &mut cards_early, 1000);
        assert!(!cards_early[0].original_duration_is_5min());
        assert!(!cards_early[0].eligible(&cfg));

        // t=1305: same rally now has ONLY 04:35 remaining (275s <= 300s) -> STILL rejected!
        let ts_late = vec![
            t("Ymir Lv5", 350, 260),
            t("0512:0488", 420, 320),
            t("0500:0500", 120, 320),
            t("Join", 450, 460),
            t("00:04:35", 200, 465),
            t("00:00:15", 450, 478),
        ];
        let mut cards_late = parse_rally_cards(&ts_late, WH);
        tracker.observe_cards("srv239", &mut cards_late, 1305);
        assert!(cards_late[0].observed_original_gt_5min);
        assert!(!cards_late[0].original_duration_is_5min());
        assert!(!cards_late[0].eligible(&cfg));
        assert!(cards_late[0]
            .skip_reason(&cfg, Duration::ZERO)
            .unwrap()
            .contains("duración original > 5 min"));

        // Explicit 10 min label on first sighting with 04:30 left -> also rejected!
        let ts_explicit = vec![
            t("Ymir Lv5 10 min", 350, 260),
            t("0600:0600", 420, 320),
            t("Join", 450, 460),
            t("00:04:30", 200, 465),
            t("00:00:15", 450, 478),
        ];
        let mut cards_exp = parse_rally_cards(&ts_explicit, WH);
        tracker.observe_cards("srv239", &mut cards_exp, 1310);
        assert_eq!(cards_exp[0].explicit_duration_secs, Some(600));
        assert!(!cards_exp[0].eligible(&cfg));

        // Genuine 5-min rally (04:50 remaining, never seen >300s) -> eligible!
        let ts_5m = vec![
            t("Ymir Lv5", 350, 260),
            t("0700:0700", 420, 320),
            t("Join", 450, 460),
            t("00:04:50", 200, 465),
            t("00:00:15", 450, 478),
        ];
        let mut cards_5m = parse_rally_cards(&ts_5m, WH);
        tracker.observe_cards("srv239", &mut cards_5m, 1315);
        assert!(cards_5m[0].original_duration_is_5min());
        assert!(cards_5m[0].eligible(&cfg));
    }

    #[test]
    fn setter_duration_verification_cancels_when_missing_or_wrong_highlight() {
        let mut frame = RawFrame {
            width: 540,
            height: 960,
            rgba: vec![0; 540 * 960 * 4],
        };
        // Missing 5 min option -> error (must cancel, never blind-confirm)
        let no_5m = vec![
            t("10 min", 270, 420),
            t("30 min", 270, 490),
            t("Rally", 270, 620),
        ];
        assert!(find_rally_duration_option(&no_5m, WH, 5).is_none());
        assert!(verify_rally_duration_selected(&frame, &no_5m, 5).is_err());

        // "15 min" must NEVER match "5 min"
        let tricky = vec![t("15 min", 270, 360), t("Rally", 270, 620)];
        assert!(find_rally_duration_option(&tricky, WH, 5).is_none());

        // Missing confirm button -> error
        let no_confirm = vec![t("5 min", 270, 360), t("10 min", 270, 430)];
        assert!(find_rally_duration_confirm(&no_confirm, WH).is_none());
        assert!(verify_rally_duration_selected(&frame, &no_confirm, 5).is_err());

        // Both 5 min and Rally present, neutral pixels -> ok
        let good = vec![
            t("5 min", 270, 360),
            t("10 min", 270, 430),
            t("Rally", 270, 620),
        ];
        assert_eq!(verify_rally_duration_selected(&frame, &good, 5).unwrap(), (270, 620));

        // If 10 min is visually highlighted (green/gold) while 5 min is NOT -> rejected!
        for y in 420..440 {
            for x in 240..300 {
                let i = 4 * (y * 540 + x);
                frame.rgba[i] = 20;
                frame.rgba[i + 1] = 200;
                frame.rgba[i + 2] = 20;
            }
        }
        assert!(verify_rally_duration_selected(&frame, &good, 5).is_err());

        // Now highlight 5 min instead -> accepted!
        frame.rgba.fill(0);
        for y in 350..370 {
            for x in 240..300 {
                let i = 4 * (y * 540 + x);
                frame.rgba[i] = 20;
                frame.rgba[i + 1] = 200;
                frame.rgba[i + 2] = 20;
            }
        }
        assert_eq!(verify_rally_duration_selected(&frame, &good, 5).unwrap(), (270, 620));
    }
}

/// A renewal can cover an active countdown. The footer alone is not evidence.
pub fn renewal(ts: &[OcrToken]) -> bool {
    let low = join_tokens(ts);
    let flat = low.replace([' ', '-'], "");
    let card = [
        "rallymonthlycard",
        "rallycard",
        "tarjetamensualderally",
        "tarjetaderally",
        "tarjetamensualdereunion",
    ]
    .iter()
    .any(|key| flat.contains(key));
    let context = card
        || has_any(&low, "auto_join")
        || (has_any(&low, "alliance_war") && has_any(&low, "monthly_card"));
    let expired = [
        "renew",
        "expired",
        "activate",
        "requiresanactive",
        "renovar",
        "renueva",
        "caduc",
        "vencid",
        "expir",
        "activar",
        "activada",
    ]
    .iter()
    .any(|key| flat.contains(key));
    (context && (expired || has_any(&low, "cancel")) && (card || has_any(&low, "monthly_card")))
        || (i18n::is_auto_join_screen(ts)
            && [
                "renew", "renovar", "renueva", "expired", "caduc", "vencid", "expir",
            ]
            .iter()
            .any(|key| flat.contains(key)))
}

#[derive(Debug, PartialEq)]
enum Recovery {
    Cancel(Point),
    Back,
    Leave,
    Ready,
    Unknown,
}

fn recovery(ts: &[OcrToken]) -> Recovery {
    let low = join_tokens(ts);
    if ts.is_empty() || has_any(&low, "disconnect") {
        return Recovery::Unknown;
    }
    let auto = i18n::is_auto_join_screen(ts);
    let cancel = label(ts, &["cancel", "cancelar"]);
    if renewal(ts) || has_any(&low, "monthly_card") || (auto && cancel.is_some()) {
        return cancel.map_or(Recovery::Back, |b| Recovery::Cancel((b.x, b.y)));
    }
    if war(ts) {
        return Recovery::Ready;
    }
    if auto && !has_any(&low, "sale_popup") && !has_any(&low, "alliance_war") {
        return Recovery::Leave;
    }
    if i18n::is_city(ts)
        || i18n::is_worldmap(ts)
        || (has_any(&low, "alliance_war") && !has_any(&low, "auto_join"))
    {
        return Recovery::Ready;
    }
    Recovery::Unknown
}

impl BotEngine {
    pub async fn recover_renewal(
        &self,
        cli: &AdbClient,
        mut wh: Size,
        initial: &[OcrToken],
    ) -> bool {
        if !renewal(initial) || has_any(&join_tokens(initial), "disconnect") {
            return false;
        }
        let changed = {
            let mut state = self.state.write().await;
            if state.config.dry_run {
                return false;
            }
            let Some(account) = state.accounts.values_mut().find(|a| a.device == cli.device) else {
                return false;
            };
            if !account.corriendo {
                return false;
            }
            account
                .tareas
                .rally
                .disable_expired_autojoin(chrono::Local::now().timestamp_millis())
                .then(|| account.nombre.clone())
        };
        if let Some(name) = changed {
            self.log(
                &name,
                "⚠ Auto-Join desactivado en Arista. La Rally Monthly Card requiere renovación.",
            )
            .await;
            if let Err(e) = self.persist_store().await {
                self.log(
                    &name,
                    format!("⚠ Auto-Join desactivado solo en memoria. Error al guardar: {e}"),
                )
                .await;
            }
        }
        let mut ts = initial.to_vec();
        let mut cancelled = false;
        for _ in 0..6 {
            match recovery(&ts) {
                Recovery::Cancel(pt) if !cancelled => {
                    cancelled = true;
                    if tap(cli, pt).await.is_none() {
                        break;
                    }
                }
                Recovery::Cancel(_) | Recovery::Back => {
                    if cli.back().await.is_err() {
                        break;
                    }
                    sleep(Duration::from_millis(650)).await;
                }
                Recovery::Leave => {
                    if tap(cli, scale_pt(crate::engine::BACK_ARROW_REF, wh))
                        .await
                        .is_none()
                    {
                        break;
                    }
                }
                Recovery::Ready => {
                    self.log(&cli.device, "Aviso de renovación cerrado").await;
                    return true;
                }
                Recovery::Unknown if !has_any(&join_tokens(&ts), "disconnect") => {
                    sleep(Duration::from_millis(450)).await
                }
                _ => break,
            }
            let Ok((f, next)) = self.fast_ocr(cli, None).await else {
                break;
            };
            wh = (f.width, f.height);
            ts = next;
        }
        self.log(
            &cli.device,
            "No se pudo verificar la salida de Auto-Join. Se omite este intento",
        )
        .await;
        false
    }
}

#[cfg(test)]
mod renewal_tests {
    use super::*;
    fn screen(words: &[&str]) -> Vec<OcrToken> {
        words
            .iter()
            .map(|s| OcrToken {
                text: s.to_string(),
                x: 410,
                y: 910,
                conf: 0.98,
            })
            .collect()
    }
    #[test]
    fn renewal_only_cancels_and_leaves() {
        let popup = screen(&[
            "Auto-Join",
            "Remaining Auto-Join 03:14",
            "The Rally Monthly Card must be activated to use this feature.",
            "Cancel",
            "Go",
        ]);
        assert!(renewal(&popup));
        assert!(native_active(&popup));
        assert_eq!(recovery(&popup), Recovery::Cancel((410, 910)));
        assert_eq!(recovery(&screen(&["Auto-Join", "Stop"])), Recovery::Leave);
        assert_eq!(
            recovery(&screen(&["Stop Auto-Join?", "Yes", "Cancel"])),
            Recovery::Cancel((410, 910))
        );
        assert_eq!(recovery(&screen(&["Auto-Join", "Start"])), Recovery::Leave);
        let list = screen(&["Alliance War", "Monster War", "Auto-Join"]);
        assert!(!renewal(&list));
        assert!(!renewal(&screen(&[
            "Alliance War",
            "Monster War",
            "Auto-Join",
            "Rally expired"
        ])));
        assert_eq!(recovery(&list), Recovery::Ready);
    }
    #[test]
    fn never_renew_or_stop_an_unrelated_feature() {
        for words in [
            &["Rally Monthly Card expired", "Renew"],
            &["Tarjeta mensual de rally caducada", "Renovar"],
        ] {
            let ts = screen(words);
            assert!(renewal(&ts));
            assert_eq!(recovery(&ts), Recovery::Back);
        }
        assert_eq!(recovery(&screen(&["Stop", "Buy"])), Recovery::Unknown);
        assert_eq!(
            recovery(&screen(&["Auto-Join", "Start", "Renew"])),
            Recovery::Back
        );
        assert!(!renewal(&screen(&["Monthly Card", "Subscription"])));
    }

    #[test]
    fn renewal_preserves_manual_choice_across_restart() {
        for active in [true, false] {
            let mut r = RallyTask {
                activa: active,
                use_builtin_autojoin: true,
                ..Default::default()
            };
            assert!(!r.manual_enabled());
            assert!(r.disable_expired_autojoin(100));
            assert!(!r.disable_expired_autojoin(200));
            let saved: RallyTask =
                serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
            assert!(!saved.use_builtin_autojoin);
            assert_eq!(saved.autojoin_disabled_at, Some(100));
            assert_eq!(saved.manual_enabled(), active);
        }
    }
}

// Custom formations are exclusive to the setter. Never use joiner fallbacks.
use crate::models::SetterFormation;
fn setter_total(ts:&[OcrToken], n:u32)->bool{
    static RE:OnceLock<Regex>=OnceLock::new();
    let re=RE.get_or_init(||Regex::new(r"^(?:totaltroops|troops|tropas|totaldetropas):?([0-9]+)(?:/[0-9]+)?$").unwrap());
    let mut totals=ts.iter().filter(|t|t.conf>=0.85).filter_map(|t|{
        let v=normalize(&t.text).replace([' ',',','.'],"");
        re.captures(&v)?.get(1)?.as_str().parse::<u32>().ok()
    });
    totals.next()==Some(n) && totals.next().is_none()
}
fn setter_row(ts:&[OcrToken],wh:Size,f:&SetterFormation,n:u32)->Option<Point>{
    let names:&[&str]=match f.tipo.as_str(){
        "arqueros"=>&["ranged troops","archers","ranged","arqueros"],
        "tierra"=>&["ground troops","ground","infantry","tierra","infanteria","terrestre"],
        "caballeria"=>&["mounted troops","mounted","cavalry","caballeria"],
        _=>return None,
    };
    let mut matches=ts.iter().filter(|t|{
        let (x,y)=pos(t,wh);
        if t.conf<0.85 || x<300 || !(190..820).contains(&y) || t.text.trim().replace([',','.'],"").parse::<u32>()!=Ok(n){return false}
        let mut troop=false;
        let mut tier=false;
        for l in ts.iter().filter(|l|l.conf>=0.8 && (pos(l,wh).1-y).abs()<=16 && pos(l,wh).0<300) {
            let text=normalize(&l.text);
            let mut s=text.as_str();
            for name in names {
                if let Some(rest)=s.strip_prefix(name){troop=true;s=rest.trim();break}
            }
            if [format!("t{}",f.nivel),format!("tier {}",f.nivel),format!("nivel {}",f.nivel)].contains(&s.to_owned()){tier=true}
            else if !s.is_empty() && (s.starts_with('t') || s.contains("siege") || s.contains("asedio")){return false}
        }
        troop&&tier
    });
    let b=matches.next()?;
    matches.next().is_none().then_some((b.x,b.y))
}
fn slot_verified(ts:&[OcrToken],wh:Size,slot:&[&str],name:&str)->bool{
    let Some(header)=label(ts,slot) else{return false};
    let (x,y)=pos(header,wh);
    ts.iter().any(|t|{
        let (tx,ty)=pos(t,wh);
        t.conf>=0.85 && (x-tx).abs()<150 && (10..=55).contains(&(ty-y)) &&
        if name.trim().is_empty(){matches!(normalize(&t.text).as_str(),"empty"|"none"|"sin general"|"vacante"|"ninguno"|"vacío"|"vacio")}
        else{normalize(&t.text)==normalize(name)}
    })
}
const ASSISTANT:&[&str]=&["assistant general","general asistente"];
fn verified_setter(ts:&[OcrToken],wh:Size,f:&SetterFormation)->Option<Point>{
    if !(f.valid()||f.valid_march()) || !setter_total(ts,f.cantidad) || !slot_verified(ts,wh,MAIN,&f.principal)
        || !slot_verified(ts,wh,ASSISTANT,&f.asistente) || label(ts,BUSY).is_some(){return None}
    setter_row(ts,wh,f,f.cantidad)?;
    march(ts,wh)
}
impl BotEngine{
    pub(crate) async fn setter_formation(&self,cli:&AdbClient,acc:&AccountConfig,f:&SetterFormation)->Option<Point>{
        if !(f.valid()||f.valid_march()){return None}
        let mut c=acc.tareas.rally.clone();
        c.modo_seleccion="manual".into();
        let (mut wh,mut ts)=self.setup(cli).await?;
        if !setter_total(&ts,f.cantidad)||setter_row(&ts,wh,f,f.cantidad).is_none(){
            if !setter_total(&ts,0){
                let reset=label(&ts,&["reset","restablecer","reiniciar"])?;
                tap(cli,(reset.x,reset.y)).await?;
                (wh,ts)=self.setup(cli).await?;
            }
            if !setter_total(&ts,0){return None}
            let point=setter_row(&ts,wh,f,0)?;
            tap(cli,point).await?;
            // Enter only digits in a focused game editor. No generic confirmation tap.
            let focus=cli.shell("dumpsys input_method | grep -E 'mInputShown|mCurAttribute'").await.ok()?;
            if !focus.contains("mInputShown=true") || !focus.contains("com.topgamesinc.evony"){return None}
            cli.shell(&format!("input text {}",f.cantidad)).await.ok()?;
            cli.back().await.ok()?;
            sleep(Duration::from_millis(650)).await;
        }
        for (slot,name) in [(MAIN,&f.principal),(ASSISTANT,&f.asistente)]{
            (wh,ts)=self.setup(cli).await?;
            if slot_verified(&ts,wh,slot,name){continue}
            if name.trim().is_empty(){
                let remove=label(&ts,&["remove assistant","remove assistant general","quitar asistente"])?;
                tap(cli,(remove.x,remove.y)).await?;
            }else{
                let (outcome,_,_)=self.select_general_for_slot(cli,slot,&c,name,false).await?;
                if outcome!=GeneralPickOutcome::ExactTarget{return None}
            }
        }
        (wh,ts)=self.setup(cli).await?;
        verified_setter(&ts,wh,f)
    }
}
#[cfg(test)]
mod setter_tests{
 use super::*;
 #[test] fn exact_setter_only(){
    let f=SetterFormation{tipo:"arqueros".into(),nivel:16,cantidad:5_000_000,principal:"Elektra".into(),asistente:"Baibars".into()};
    let t=|s:&str,x,y|OcrToken{text:s.into(),x,y,conf:0.99};
    let ts=vec![t("Main General",250,200),t("Elektra",250,230),t("Assistant General",250,300),t("Baibars",250,330),t("Archers",80,520),t("T16",200,520),t("5,000,000",400,520),t("Total troops: 5000000",270,802),t("March",425,920)];
    assert_eq!(verified_setter(&ts,(540,960),&f),Some((425,920)));
    for i in [1,3,4,5,6,7,8]{
        let mut bad=ts.clone();bad[i].text="Otro".into();
        assert_eq!(verified_setter(&bad,(540,960),&f),None);
    }
    for (lv,n,ok) in [(9,1,false),(10,1,true),(16,5000000,true),(17,1,false),(10,0,false),(10,5000001,false)]{
        assert_eq!(SetterFormation{nivel:lv,cantidad:n,..f.clone()}.valid(),ok)
    }
 }
}

// Return a real March button only after the total and the selected T1 row agree.
pub(crate) fn checked_t1(ts:&[OcrToken],wh:Size)->Option<Point>{
    if !one_unit(ts,wh) || !join_form(ts){return None}
    let mut rows=ts.iter().filter(|t|t.conf>=0.8 && (160..770).contains(&pos(t,wh).1) &&
        t.text.to_lowercase().split_whitespace().any(|s|s=="t1"));
    let ok=rows.any(|t|{
        let y=pos(t,wh).1;
        let row:Vec<_>=ts.iter().filter(|n|n.conf>=0.75 && (pos(n,wh).1-y).abs()<=13).collect();
        let text=row.iter().map(|n|normalize(&n.text)).collect::<Vec<_>>().join(" ");
        !["siege","asedio","maquina"].iter().any(|k|text.contains(k)) &&
        ["mounted","cavalry","caballo","caballeria","archer","arquero","ranged","ground","tierra","infanteria","warrior","guerrero"].iter().any(|k|text.contains(k)) &&
        row.iter().any(|n|pos(n,wh).0>255 && n.text.trim()=="1")
    });
    if !ok{return None}
    march(ts,wh)
}
impl Card{
    pub(crate) fn safe_join(&self,c:&RallyTask,age:Duration,world:bool)->bool{
        let text=normalize(&self.target_text);
        if ["pvp","jcj","player city","ciudad de jugador","castle attack"].iter().any(|k|text.contains(k)){return false}
        let special=world && (text.contains("world boss")||text.contains("jefe del mundo"));
        (self.monster || special) && self.stable_id().is_some() && self.in_time(age)
        && !self.joined && self.original_duration_is_5min()
        && (special || self.eligible(c))
    }
}
pub(crate) fn last_setter(ts:&[OcrToken],wh:Size,f:&SetterFormation)->Option<Point>{
    if f.principal.trim().is_empty(){return None}
    verified_setter(ts,wh,f)
}
#[cfg(test)]
mod section_b_checks{
    use super::*;
    fn t(s:&str,x:i32,y:i32)->OcrToken{OcrToken{text:s.into(),x,y,conf:0.98}}
    #[test] fn strict_pve_deadline(){
        let mut v=vec![t("Ymir Lv5",350,260),t("0512:0488",420,320),t("0500:0500",120,320),
            t("Join",450,460),t("00:00:25",200,465),t("00:00:15",450,478)];
        let valid=|v:&[OcrToken],age|parse_rally_cards(v,(540,960))[0].safe_join(&RallyTask::default(),Duration::from_secs(age),false);
        assert!(valid(&v,2));assert!(!valid(&v,9));
        v[0].text="PvP Ymir".into(); assert!(!valid(&v,0));
        v[0].text="Ymir Lv5".into();v.pop();assert!(!valid(&v,0));
    }
    #[test] fn only_one_t1(){
        let mut v=vec![t("Select a preset",220,110),t("Reset",100,710),t("1/200000",135,801),
            t("Mounted T1",105,400),t("1",365,400),t("March",425,900)];
        assert!(checked_t1(&v,(540,960)).is_some());
        v[2].text="2/200000".into();assert!(checked_t1(&v,(540,960)).is_none());
        v[2].text="1/200000".into();v.pop();assert!(checked_t1(&v,(540,960)).is_none());
    }
}
