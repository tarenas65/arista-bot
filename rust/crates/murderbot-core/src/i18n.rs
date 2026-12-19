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
        "city_buff" => &["city buff", "mejora de ciudad"],
        "truce_agreement" => &["truce agreement", "acuerdo de tregua", "tregua"],
        "monarch" => &["monarch", "monarca"],
        "use" => &["use", "usar"],
        "gather" => &["gather", "recolectar"],
        "search" => &["search", "buscar"],
        "alliance_help" => &["help all", "help", "ayudar a todos", "ayuda"],
        "alliance_gift" => &["alliance gift", "regalo de alianza"],
        "claim" => &["claim all", "claim", "reclamar todo", "reclamar", "recoger todo"],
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
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"\b(?:\d+d\s*\d{1,2}:\d{2}|\d{1,2}:\d{2}:\d{2})\b").unwrap()
    });
    for t in toks {
        if t.conf < 0.5 {
            continue;
        }
        if let Some(m) = re.find(&t.text) {
            return Some(m.as_str().to_string());
        }
    }
    None
}

pub fn parse_shield_hours(s: &str) -> Option<f64> {
    static RE_DAY: OnceLock<Regex> = OnceLock::new();
    static RE_HMS: OnceLock<Regex> = OnceLock::new();
    let s = s.trim().to_lowercase();
    let r_day = RE_DAY.get_or_init(|| Regex::new(r"^(\d+)d\s*(\d{1,2}):(\d{2})$").unwrap());
    if let Some(c) = r_day.captures(&s) {
        let d: f64 = c[1].parse().ok()?;
        let h: f64 = c[2].parse().ok()?;
        let m: f64 = c[3].parse().ok()?;
        return Some(d * 24.0 + h + m / 60.0);
    }
    let r_hms = RE_HMS.get_or_init(|| Regex::new(r"^(\d{1,2}):(\d{2}):(\d{2})$").unwrap());
    if let Some(c) = r_hms.captures(&s) {
        let h: f64 = c[1].parse().ok()?;
        let m: f64 = c[2].parse().ok()?;
        let sec: f64 = c[3].parse().ok()?;
        return Some(h + m / 60.0 + sec / 3600.0);
    }
    None
}

pub const ALL_BOSSES: &[(&str, &[&str])] = &[
    ("ymir", &["ymir"]),
    ("cerberus", &["cerberus", "cerbero"]),
    ("hydra", &["hydra", "hidra"]),
    ("bayard", &["bayard", "bayardo"]),
    ("pan", &["pan"]),
    ("viking", &["viking", "vikingo"]),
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

pub fn canonical_boss(name: &str) -> Option<&'static str> {
    let norm = normalize(name);
    for (canon, aliases) in ALL_BOSSES {
        if aliases.iter().any(|a| norm.contains(a)) {
            return Some(*canon);
        }
    }
    None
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
}
