//! Bilingual (English + Spanish) space-tolerant OCR token matching for Evony at 540x960.

use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub struct OcrToken {
    pub text: String,
    pub x: i32,
    pub y: i32,
    pub conf: f32,
}

pub fn normalize(s: &str) -> String {
    s.to_lowercase()
        .replace('á', "a")
        .replace('é', "e")
        .replace('í', "i")
        .replace('ó', "o")
        .replace('ú', "u")
        .replace('ü', "u")
        .replace('ñ', "n")
        .trim()
        .to_string()
}

pub fn join_tokens(toks: &[OcrToken]) -> String {
    toks.iter()
        .map(|t| normalize(&t.text))
        .collect::<Vec<_>>()
        .join(" ")
}

fn variants(key: &str) -> &'static [&'static str] {
    match key {
        "alliance" => &["alliance", "alianza"],
        "mail" => &["mail", "correo", "mensajes"],
        "cancel" => &["cancel", "cancelar"],
        "confirm" => &["confirm", "confirmar"],
        "restart" => &["restart", "reiniciar"],
        "disconnect" => &[
            "disconnected",
            "someone login",
            "desconectado",
            "iniciado sesion",
            "otro dispositivo",
        ],
        "exit_game" => &["exit the game", "salir del juego"],
        "alliance_war" => &["alliance war", "guerra de alianza", "guerra de la alianza"],
        "war_sub" => &[
            "monster war",
            "rallying",
            "pvp war",
            "guerra de monstruos",
            "reuniendo",
            "guerra jcj",
        ],
        "join" => &["join", "unirse", "unir"],
        "joined" => &["joined", "unido", "unidos"],
        "auto_join" => &[
            "auto-join",
            "auto join",
            "autounirse",
            "unirse auto",
            "union automatica",
        ],
        "battle_logs" => &[
            "battle logs",
            "battle log",
            "registros de batalla",
            "registro de batalla",
            "informes de batalla",
        ],
        "monthly_card" => &[
            "rally monthly card",
            "monthly card",
            "rally card",
            "tarjeta mensual de rally",
            "tarjeta mensual",
            "tarjeta de rally",
            "privilege card",
            "tarjeta de privilegio",
            "auto-join card",
            "unlock auto-join",
            "desbloquear autounirse",
            "membership",
            "membresia",
        ],
        // RECONSTRUIDO (mejor estimación): used by
        // `is_insufficient_gems_or_store` below. Full phrases only —
        // never a bare "insufficient" or "not enough", so
        // "insufficient stamina" / "not enough stamina" do NOT match.
        "insufficient_gems" => &[
            "insufficient gems",
            "insufficient gem",
            "not enough gems",
            "not enough diamonds",
            "insufficient diamonds",
            "out of gems",
            "gemas insuficientes",
            "no tienes suficientes gemas",
            "gemas no suficientes",
            "diamantes insuficientes",
            "sin gemas",
            "buy gems",
            "buy diamonds",
            "comprar gemas",
            "comprar diamantes",
            "purchase gems",
            "recharge",
            "recargar",
            "recarga",
            "top up",
        ],
        "sale_popup" => &[
            "subscribe",
            "suscribirse",
            "purchase",
            "flash sale",
            "oferta relampago",
            "super value",
            "super valor",
            "limited offer",
            "oferta limitada",
            "on sale",
            "en oferta",
            "chf",
            "eur",
            "usd",
            "€",
            "$",
        ],
        "march" => &["march", "marchar"],
        "preset" => &["preset", "preajuste", "preestablecido"],
        "attack" => &["attack", "atacar"],
        "rally" => &["alliance war", "rally", "reunion", "guerra de alianza"],
        "city_buff" => &["city buff", "mejora de ciudad", "mejoras de ciudad", "mejoras de la ciudad", "beneficios de ciudad", "potenciadores de ciudad"],
        "truce_agreement" => &["truce agreement", "acuerdo de tregua", "tregua"],
        "monarch" => &["monarch", "monarca"],
        "use" => &["use", "usar"],
        "gather" => &["gather", "recolectar"],
        "search" => &["search", "buscar"],
        "alliance_help" => &["help all", "help", "ayudar a todos", "ayuda"],
        "alliance_gift" => &["alliance gift", "regalo de alianza"],
        "claim" => &["claim all", "claim", "reclamar todo", "reclamar", "recoger todo", "recoger", "collect"],
        "gift" => &["gift", "regalo", "regalos", "present", "presents"],
        "citizen" => &["citizen", "citizens", "ciudadano", "ciudadanos"],
        "santa" => &["santa", "santa claus", "papa noel", "father christmas"],
        "red_dot" => &["red dot", "punto rojo", "puntos rojos"],
        "open" => &["open", "abrir"],
        "use_item" => &["use item", "select an item", "usar objeto"],
        "food" => &["farm", "food", "granja", "comida"],
        "lumber" => &["sawmill", "lumber", "aserradero", "madera"],
        "stone" => &["quarry", "stone", "cantera", "piedra"],
        "ore" => &["mine", "ore", "mina", "hierro", "mineral"],
        "train" => &["train", "entrenar"],
        "speedup" => &["speed up", "speedup", "acelerar"],
        "finish_all" => &["finish all", "completelas todas", "terminar todo"],
        "levy" => &["levy", "free levy", "recaudar", "recaudado"],
        "beauty" => &["beauty", "belleza", "gift", "regalo"],
        "wheel" => &["spin 10", "10 tiradas", "spin", "tirar"],
        "black_market" => &["black market", "mercado negro", "refresh", "actualizar"],
        "stamina_50" => &["50 stamina", "stamina 50", "estamina 50", "100 stamina", "estamina 100"],
        _ => &[],
    }
}

pub fn has_any(text: &str, key: &str) -> bool {
    let norm = normalize(text);
    let flat = norm.replace(' ', "");
    variants(key)
        .iter()
        .any(|v| norm.contains(v) || flat.contains(&v.replace(' ', "")))
}

pub fn is_exact_any(text: &str, key: &str) -> bool {
    let norm = normalize(text);
    let flat = norm.replace(' ', "");
    variants(key)
        .iter()
        .any(|v| norm == *v || flat == v.replace(' ', ""))
}

pub fn find_token(
    toks: &[OcrToken],
    key: &str,
    min_conf: f32,
    xmin: i32,
    ymin: i32,
    exact: bool,
) -> Option<(i32, i32)> {
    for t in toks {
        if t.conf < min_conf || t.x < xmin || t.y < ymin {
            continue;
        }
        let matched = if exact {
            is_exact_any(&t.text, key)
        } else {
            has_any(&t.text, key)
        };
        if matched {
            return Some((t.x, t.y));
        }
    }
    None
}

pub fn is_city(toks: &[OcrToken]) -> bool {
    let low = join_tokens(toks);
    let flat = low.replace(' ', "");
    (has_any(&low, "alliance") || has_any(&low, "mail"))
        && !flat.contains("x:0")
        && !flat.contains("y:0")
}

pub fn is_worldmap(toks: &[OcrToken]) -> bool {
    let flat = join_tokens(toks).replace(' ', "");
    flat.contains("x:0") || flat.contains("y:0")
}

/// True when the Rally Monthly Card / Auto-Join upsell or privilege membership popup is on screen.
pub fn is_monthly_card(low: &str) -> bool {
    has_any(low, "monthly_card") || (has_any(low, "auto_join") && has_any(low, "sale_popup"))
}

// ===========================================================================
// RECONSTRUIDO — two functions the intact files call (`rally_manual.rs`,
// `vikings.rs`) but the overwritten `i18n.rs` did not contain. Inferred from
// their call sites; see the tests at the bottom of this file, which mirror
// the `rally_manual.rs` test screens.
// ===========================================================================

/// True when the screen is blocked by insufficient gems/diamonds or by a
/// gem-store / recharge popup. `low` is the already-joined, lowercased OCR
/// text (see `rally_manual.rs:577,602` and `vikings.rs:47,82`).
/// Only full gem/store phrases match: "insufficient stamina" and
/// "not enough stamina" deliberately do NOT match (those are handled by
/// `blocked()` in `rally_manual.rs`), and "store" is matched as a whole
/// word only, so "restore" never matches.
pub fn is_insufficient_gems_or_store(low: &str) -> bool {
    if has_any(low, "insufficient_gems") {
        return true;
    }
    normalize(low)
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| w == "store" || w == "tienda")
}

/// True when the screen is the dedicated Auto-Join screen (Auto-Join
/// settings / Stop / Start / remaining-time view), as opposed to the normal
/// Alliance War rally list, which merely shows the bottom Auto-Join footer
/// bar. Distinguisher, from the `rally_manual.rs` tests:
/// - ["Auto-Join", "Stop"] and ["Auto-Join", "Start"] ARE the Auto-Join
///   screen (`recovery()` must return `Leave` for them).
/// - ["Alliance War", "Monster War", "Auto-Join"] is NOT (`recovery()`
///   must return `Ready`, and `setup()` must not bail out on the normal
///   rally list).
/// Hence: Auto-Join text present AND no Alliance War header on screen.
pub fn is_auto_join_screen(toks: &[OcrToken]) -> bool {
    let low = join_tokens(toks);
    has_any(&low, "auto_join") && !has_any(&low, "alliance_war")
}

/// Parse right-column rally Join buttons strictly ABOVE the bottom Auto-Join bar (y <= 1640 ref).
pub fn parse_join_buttons(toks: &[OcrToken], wh: (u32, u32)) -> Vec<(i32, i32)> {
    let min_x = crate::scale_ui::scale_x(740, wh.0);
    let min_y = crate::scale_ui::scale_y(200, wh.1);
    let max_y = crate::scale_ui::scale_y(1640, wh.1);
    let mut pts: Vec<(i32, i32)> = toks
        .iter()
        .filter(|t| {
            t.conf >= 0.5
                && t.x >= min_x
                && t.y >= min_y
                && t.y <= max_y
                && is_exact_any(&t.text, "join")
                && !has_any(&t.text, "auto_join")
        })
        .map(|t| (t.x, t.y))
        .collect();
    pts.sort_by_key(|p| p.1);
    pts
}

pub fn extract_shield(toks: &[OcrToken]) -> Option<String> {
    // Only the truce row on the city buffs page can supply the timer.
    let reliable = |t: &&OcrToken| t.conf >= 0.70;
    let title = toks.iter().filter(reliable).find(|t| has_any(&t.text,"city_buff"))?;
    let mut rows = toks.iter().filter(reliable)
        .filter(|t| t.y > title.y && is_exact_any(&t.text,"truce_agreement"));
    let anchor = rows.next()?;
    if rows.next().is_some() { return None; }
    static TIMER: OnceLock<Regex> = OnceLock::new();
    let re = TIMER.get_or_init(|| Regex::new(
        r"(?i)\b(?:[0-9]+\s*(?:d|days?|días?)\s*[0-9]{1,2}:[0-9]{2}(?::[0-9]{2})?|[0-9]+:[0-9]{2}:[0-9]{2})\b"
    ).unwrap());
    let mut found = None;
    for t in toks.iter().filter(reliable) {
        // City Buff: Truce at y=110, its own green bar at 187,
        // next production row starts at 249 (540x960 reference).
        let row_height = anchor.y-title.y;
        let dy = t.y-anchor.y;
        if dy < -8 || dy > row_height * 13 / 10 || t.x < anchor.x-15 { continue; }
        for m in re.find_iter(&t.text) {
            if found.is_some() { return None; }
            let mut value = m.as_str().to_lowercase();
            // The OCR may return the day count as a separate word.
            if !value.contains('d') {
                let mut days=toks.iter().filter(reliable).filter(|n|
                    (n.y-t.y).abs() <= 12 && n.x<t.x && t.x-n.x<=180 &&
                    n.text.trim().to_lowercase().ends_with('d') &&
                    n.text.trim().to_lowercase().trim_end_matches('d').trim().parse::<u32>().is_ok());
                if let Some(day)=days.next() {
                    if days.next().is_some() {return None;}
                    value=format!("{} {}",day.text.trim(),value);
                }
            }
            parse_shield_hours(&value)?;
            found=Some(value);
        }
    }
    found
}

pub fn parse_shield_hours(s: &str) -> Option<f64> {
    static CLOCK: OnceLock<Regex> = OnceLock::new();
    let clock=CLOCK.get_or_init(||Regex::new(
        r"(?i)^(?:([0-9]+)\s*(?:d|days?|días?)\s*)?([0-9]{1,3}):([0-9]{2})(?::([0-9]{2}))?$"
    ).unwrap());
    let c=clock.captures(s.trim())?;
    if c.get(1).is_none() && c.get(4).is_none() {return None;}
    let d:u32=c.get(1).map_or("0",|x|x.as_str()).parse().ok()?;
    let h:u32=c[2].parse().ok()?;
    let m:u32=c[3].parse().ok()?;
    let sec:u32=c.get(4).map_or("0",|x|x.as_str()).parse().ok()?;
    if d>3 || (c.get(1).is_some() && h>=24) || m>=60 || sec>=60 {return None;}
    let total=((d*24+h)*60+m)*60+sec;
    (total<=72*3600).then_some(total as f64/3600.0)
}

#[test]
fn shield_row_and_three_day_limit() {
    let t=|text:&str,x,y| OcrToken{text:text.into(),x,y,conf:0.98};
    let screen=vec![t("City Buff",270,30),t("Truce Agreement",232,110),
        t("During Truce Agreement, your City",310,136),t("1d 07:41",302,187),
        t("Food Production",240,249),t("13:44:38",301,312)];
    assert_eq!(extract_shield(&screen).as_deref(),Some("1d 07:41"));
    let mut missing=screen.clone();
    missing.remove(3);
    assert_eq!(extract_shield(&missing),None);
    let mut v=vec![t("03:00:00",350,50),t("City Buff",270,100),t("Truce Agreement",120,220),t("1d 07:40:09",380,221)];
    assert_eq!(extract_shield(&v).as_deref(),Some("1d 07:40:09"));
    assert_eq!(extract_shield(&v[..3]),None);
    assert_eq!(extract_shield(&v[2..]),None);
    v.push(t("04:00:00",410,220));
    assert_eq!(extract_shield(&v),None);
    assert_eq!(parse_shield_hours("3d 00:00:00"),Some(72.0));
    assert_eq!(parse_shield_hours("72:00:00"),Some(72.0));
    for invalid in ["3d 00:00:01","6d 06:48:19","126:00:00","01:60:10","23:40:77"] {
        v.truncate(3); v.push(t(invalid,380,220));
        assert_eq!(extract_shield(&v),None);
        assert_eq!(parse_shield_hours(invalid),None);
    }
    v.truncate(3);v.push(t("6d",300,220));v.push(t("06:48:19",380,220));
    assert_eq!(extract_shield(&v),None);
}

pub const ALL_BOSSES: &[(&str, &[&str])] = &[
    ("lava_turtle", &["lava turtle", "tortuga de lava", "tortuga"]),
    ("fenrir", &["fenrir"]),
    ("garuda", &["garuda"]),
    ("terminator", &["terminator", "exterminador"]),
    ("ymir", &["ymir", "limir"]),
    ("cerberus", &["cerberus", "cerbero", "cerberos"]),
    ("hydra", &["hydra", "hidra"]),
    ("bayard", &["bayard", "bayardo", "bayar"]),
    ("pan", &["pan"]),
    ("viking", &["viking", "vikingo", "vikingos", "vikings"]),
    ("golem", &["golem"]),
    ("griffin", &["griffin", "grifo"]),
    ("ifrit", &["ifrit"]),
    ("kamaitachi", &["kamaitachi"]),
    ("pharaoh", &["pharaoh", "faraon"]),
    ("baphomet", &["baphomet", "bafomet"]),
    ("typhon", &["typhon", "tifon"]),
    ("sphinx", &["sphinx", "esfinge"]),
    ("witch", &["witch", "bruja"]),
    ("pumpkin", &["pumpkin", "calabaza"]),
    ("warlord", &["warlord", "senor de la guerra"]),
];

fn contains_boss_alias(norm: &str, alias: &str) -> bool {
    let mut start = 0;
    while let Some(rel) = norm[start..].find(alias) {
        let idx = start + rel;
        let end = idx + alias.len();
        let left_ok = norm[..idx]
            .chars()
            .next_back()
            .map_or(true, |c| !c.is_alphabetic());
        let right_ok = norm[end..]
            .chars()
            .next()
            .map_or(true, |c| !c.is_alphabetic());
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
        while start < norm.len() && !norm.is_char_boundary(start) {
            start += 1;
        }
    }
    false
}

pub fn canonical_boss(name: &str) -> Option<&'static str> {
    let norm = normalize(name);
    for (canon, aliases) in ALL_BOSSES {
        if aliases.iter().any(|a| contains_boss_alias(&norm, a)) {
            return Some(*canon);
        }
    }
    None
}

/// Require one unambiguous X/Y pair. Do not mix the map centre with a target.
pub fn target_coords(ts: &[OcrToken]) -> Option<(i32,i32)> {
    static PAIR: OnceLock<Regex> = OnceLock::new();
    let re = PAIR.get_or_init(|| Regex::new(r"(?i)\bx\s*[:：]\s*(\d{1,4})[\s,;/]*y\s*[:：]\s*(\d{1,4})\b").unwrap());
    let text = ts.iter().filter(|t|t.conf>=0.8).map(|t|t.text.as_str()).collect::<Vec<_>>().join(" ");
    let mut result = None;
    for pair in re.captures_iter(&text) {
        let pt = (pair[1].parse::<i32>().ok()?,pair[2].parse::<i32>().ok()?);
        if pt.0>1200 || pt.1>1200 || result.is_some_and(|prev|prev!=pt) {return None}
        result = Some(pt);
    }
    result
}

pub fn parse_map_coords(toks: &[OcrToken]) -> Option<(i32, i32)> {
    static RX: OnceLock<Regex> = OnceLock::new();
    static RY: OnceLock<Regex> = OnceLock::new();
    let txt = join_tokens(toks);
    let rx = RX.get_or_init(|| Regex::new(r"x\s*:\s*0*(\d{1,4})").unwrap());
    let ry = RY.get_or_init(|| Regex::new(r"y\s*:\s*0*(\d{1,4})").unwrap());
    let x: i32 = rx.captures(&txt)?[1].parse().ok()?;
    let y: i32 = ry.captures(&txt)?[1].parse().ok()?;
    Some((x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaceless_ocr_matches() {
        assert!(has_any("AllianceWar", "alliance_war"));
        assert!(has_any("TruceAgreement", "truce_agreement"));
        assert_eq!(canonical_boss("Nv.14 Cerbero"), Some("cerberus"));
        assert!((parse_shield_hours("2d 17:30").unwrap() - 65.5).abs() < 0.01);
    }

    #[test]
    fn detects_monthly_card_and_ignores_bottom_auto_join() {
        assert!(is_monthly_card("rally monthly card $9.99"));
        assert!(is_monthly_card("RallyMonthlyCard"));
        assert!(is_monthly_card("Tarjeta Mensual de Rally €9.99"));
        assert!(is_monthly_card("auto-join €4.99"));
        assert!(!is_monthly_card("alliance war monster war join joined"));

        // 540x960 frame: y=1640 ref -> 820px; bottom Auto-Join sits around y=910px
        let toks = vec![
            OcrToken { text: "Join".into(), x: 430, y: 260, conf: 0.95 },
            OcrToken { text: "Unirse".into(), x: 430, y: 420, conf: 0.91 },
            OcrToken { text: "Join".into(), x: 430, y: 905, conf: 0.96 }, // bottom Auto-Join bar -> ignored!
            OcrToken { text: "Auto-Join".into(), x: 410, y: 912, conf: 0.95 },
            OcrToken { text: "Join".into(), x: 120, y: 300, conf: 0.95 }, // left column -> ignored!
        ];
        let pts = parse_join_buttons(&toks, (540, 960));
        assert_eq!(pts, vec![(430, 260), (430, 420)]);
    }

    #[test]
    fn reconstructed_gems_store_and_auto_join_screen() {
        // RECONSTRUIDO: mirrors the rally_manual.rs test screens.
        // Insufficient gems / store popup -> blocked.
        assert!(is_insufficient_gems_or_store("insufficient gems"));
        assert!(is_insufficient_gems_or_store("Not enough gems"));
        assert!(is_insufficient_gems_or_store("Gemas insuficientes"));
        assert!(is_insufficient_gems_or_store("No tienes suficientes gemas"));
        assert!(is_insufficient_gems_or_store("buy gems"));
        assert!(is_insufficient_gems_or_store("go to store"));
        assert!(is_insufficient_gems_or_store("tienda de gemas"));
        // Stamina is a different blocker and must NOT match here.
        assert!(!is_insufficient_gems_or_store("not enough stamina"));
        assert!(!is_insufficient_gems_or_store("insufficient stamina"));
        assert!(!is_insufficient_gems_or_store("estamina insuficiente"));
        // "restore" must not match "store".
        assert!(!is_insufficient_gems_or_store("restore purchase"));
        assert!(!is_insufficient_gems_or_store("alliance war monster war join"));

        // Auto-Join screen vs normal rally list (tokens all at 410,910
        // like rally_manual.rs `screen()` helper).
        let screen = |words: &[&str]| -> Vec<OcrToken> {
            words
                .iter()
                .map(|s| OcrToken { text: s.to_string(), x: 410, y: 910, conf: 0.98 })
                .collect()
        };
        assert!(is_auto_join_screen(&screen(&["Auto-Join", "Stop"])));
        assert!(is_auto_join_screen(&screen(&["Auto-Join", "Start"])));
        assert!(is_auto_join_screen(&screen(&["Stop Auto-Join?", "Yes", "Cancel"])));
        assert!(is_auto_join_screen(&screen(&[
            "Auto-Join",
            "Remaining Auto-Join 03:14",
            "The Rally Monthly Card must be activated to use this feature.",
            "Cancel",
            "Go",
        ])));
        // Normal war list with the bottom Auto-Join footer is NOT the
        // Auto-Join screen.
        assert!(!is_auto_join_screen(&screen(&["Alliance War", "Monster War", "Auto-Join"])));
        assert!(!is_auto_join_screen(&screen(&["Alliance War", "Monster War"])));
    }

    #[test]
    fn gift_variants_cover_citizens_santa_and_red_dots() {
        // Bilingual EN/ES variants for the new "regalos" task (task 14).
        assert!(has_any("Ciudadanos en la puerta", "citizen"));
        assert!(has_any("Citizens arrived", "citizen"));
        assert!(has_any("Papa Noel", "santa"));
        assert!(has_any("Santa Claus", "santa"));
        assert!(has_any("Regalo", "gift"));
        assert!(has_any("Gift", "gift"));
        assert!(has_any("Reclamar", "claim"));
        assert!(has_any("Claim All", "claim"));
        assert!(has_any("Recoger", "claim"));
        assert!(has_any("punto rojo en la puerta", "red_dot"));

        // Safety: a purchase button must never match a gift/claim key.
        assert!(!has_any("Buy 99 gems", "claim"));
        assert!(!has_any("Buy 99 gems", "gift"));
        assert!(!has_any("Comprar", "claim"));
        assert!(!has_any("Comprar", "citizen"));
        assert!(!has_any("Comprar", "santa"));

        // The citizen token is found by OCR coordinates, like the other tasks.
        let toks = vec![
            OcrToken { text: "Ciudadanos".into(), x: 270, y: 480, conf: 0.92 },
            OcrToken { text: "Claim".into(), x: 400, y: 900, conf: 0.95 },
        ];
        assert_eq!(find_token(&toks, "citizen", 0.5, 0, 0, false), Some((270, 480)));
        assert_eq!(find_token(&toks, "claim", 0.5, 0, 0, false), Some((400, 900)));
    }
}
