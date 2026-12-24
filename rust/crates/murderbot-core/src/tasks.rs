//! Real ADB + OCR implementations of all Pandora Games tasks in Rust (540x960 scaled, EN+ES, gem-safe).

use crate::engine::BotEngine;
use crate::i18n;
use crate::models::{AccountConfig, AccountRuntime, GlobalConfig};
use serde::Serialize;
use crate::scale_ui;
use murderbot_adb::AdbClient;
use tokio::time::{sleep, Duration};

const BACK_ARROW_REF: (i32, i32) = (80, 72);
const CITY_GLOBE_REF: (i32, i32) = (994, 1790);
const MARCH_BTN_REF: (i32, i32) = (810, 1830);
pub(crate) const CITY_BUFF_ICON_REF: (i32, i32) = (54, 212);
const TRUCE_ROW_REF: (i32, i32) = (540, 340);
const AVATAR_REF: (i32, i32) = (70, 60);
const STAMINA_PLUS_REF: (i32, i32) = (492, 1410);
const SLIDER_START_REF: (i32, i32) = (290, 1010);
const SLIDER_END_REF: (i32, i32) = (870, 1010);
const SEARCH_ICON_REF: (i32, i32) = (74, 1520);
const MAP_CENTER_REF: (i32, i32) = (540, 960);
const ITEMS_ICON_REF: (i32, i32) = (880, 1800);
const QUESTS_ICON_REF: (i32, i32) = (200, 1800);
const PRESET_SLOTS_REF: &[(i32, i32)] = &[
    (100, 1700), (210, 1700), (320, 1700), (430, 1700),
    (540, 1700), (650, 1700), (760, 1700), (870, 1700),
];

/// Ensure the account is on the bare City screen (never taps Quit or Buy).
pub async fn ensure_city(eng: &BotEngine, acc: &AccountConfig, cli: &AdbClient) -> Option<(u32, u32)> {
    for attempt in 0..6 {
        let Ok((frame, toks)) = eng.probe_account(&acc.id).await else { return None };
        let wh = (frame.width, frame.height);
        let low = i18n::join_tokens(&toks);
        if i18n::has_any(&low, "disconnect") {
            return None;
        }
        if eng.dismiss_popup(cli, wh, &toks).await {
            continue;
        }
        if i18n::is_city(&toks) {
            return Some(wh);
        }
        if i18n::is_worldmap(&toks) {
            let (gx, gy) = scale_ui::scale_pt(CITY_GLOBE_REF, wh);
            let _ = cli.tap(gx, gy).await;
            sleep(Duration::from_millis(1300)).await;
            continue;
        }
        if attempt % 2 == 0 {
            let (bx, by) = scale_ui::scale_pt(BACK_ARROW_REF, wh);
            let _ = cli.tap(bx, by).await;
        } else {
            let _ = cli.back().await;
        }
        sleep(Duration::from_millis(850)).await;
    }
    None
}

/// 1. Auto-Shield (Truce Agreement): checks timer & applies owned item (or gem shield within `max_gemas`).
pub async fn run_shield_renew(eng: &BotEngine, acc: &AccountConfig, cli: &AdbClient) -> bool {
    let Ok((frame, toks)) = eng.probe_account(&acc.id).await else { return false };
    let wh = (frame.width, frame.height);
    let low = i18n::join_tokens(&toks);
    if !i18n::has_any(&low, "city_buff") && !i18n::has_any(&low, "truce_agreement") {
        let Some(cwh) = ensure_city(eng, acc, cli).await else { return false };
        let (ix, iy) = scale_ui::scale_pt(CITY_BUFF_ICON_REF, cwh);
        let _ = cli.tap(ix, iy).await;
        sleep(Duration::from_millis(1100)).await;
    }
    let Ok((frame2, toks2)) = eng.probe_account(&acc.id).await else { return false };
    let wh2 = (frame2.width, frame2.height);
    // Unknown or ambiguous readings must never trigger spending.
    let Some(sh) = i18n::extract_shield(&toks2) else { return false };
    let Some(h) = i18n::parse_shield_hours(&sh) else { return false };
    if h >= acc.tareas.escudo.horas_antes { return false; }
    let (tx, ty) = i18n::find_token(&toks2, "truce_agreement", 0.45, 0, 0, false)
        .unwrap_or_else(|| scale_ui::scale_pt(TRUCE_ROW_REF, wh2));
    let _ = cli.tap(tx, ty).await;
    sleep(Duration::from_millis(1100)).await;

    let Ok((_, toks3)) = eng.probe_account(&acc.id).await else { return false };
    let wanted = match acc.tareas.escudo.tipo.as_str() {
        "8h" => "8 hour",
        "3d" => "3 day",
        "7d" => return false,
        _ => "24 hour",
    };
    let allow_gems = acc.tareas.escudo.tipo == "3d" && acc.tareas.escudo.max_gemas >= 2500;

    let row_y = toks3.iter().find_map(|t| {
        let n = i18n::normalize(&t.text).replace(' ', "");
        if n.contains(&wanted.replace(' ', "")) { Some(t.y) } else { None }
    });
    if let Some(ry) = row_y {
        let min_x = scale_ui::scale_x(680, wh2.0);
        let tol = scale_ui::scale_y(110, wh2.1);
        for t in &toks3 {
            if t.x < min_x || (t.y - ry).abs() > tol {
                continue;
            }
            let n = i18n::normalize(&t.text);
            let is_buy = n.contains("buy") || n.contains("comprar") || n.contains("gem");
            if is_buy && !allow_gems {
                continue;
            }
            if i18n::has_any(&n, "use") || (is_buy && allow_gems) {
                let _ = cli.tap(t.x, t.y).await;
                sleep(Duration::from_millis(1000)).await;
                eng.log(&acc.nombre, format!("✔ Escudo {} aplicado", acc.tareas.escudo.tipo)).await;
                return true;
            }
        }
    }
    let (bx, by) = scale_ui::scale_pt(BACK_ARROW_REF, wh);
    let _ = cli.tap(bx, by).await;
    false
}

/// 2. Auto-Stamina: checks Monarch profile stamina; tops up with owned items only (gem-safe).
pub async fn run_stamina(eng: &BotEngine, acc: &AccountConfig, cli: &AdbClient) -> bool {
    let Some(wh) = ensure_city(eng, acc, cli).await else { return false };
    let (ax, ay) = scale_ui::scale_pt(AVATAR_REF, wh);
    let _ = cli.tap(ax, ay).await;
    sleep(Duration::from_millis(1000)).await;

    let Ok((_, toks)) = eng.probe_account(&acc.id).await else { return false };
    if !i18n::has_any(&i18n::join_tokens(&toks), "monarch") {
        return false;
    }
    // Parse "cur/cap" stamina
    let y_lo = scale_ui::scale_y(1320, wh.1);
    let y_hi = scale_ui::scale_y(1490, wh.1);
    let mut low_stamina = false;
    for t in &toks {
        if t.y >= y_lo && t.y <= y_hi && t.text.contains('/') {
            let parts: Vec<&str> = t.text.split('/').collect();
            if parts.len() == 2 {
                let cur: u32 = parts[0].chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(999);
                let cap: u32 = parts[1].chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(100).max(1);
                if (cur * 100 / cap) < acc.tareas.estamina.minimo_pct as u32 {
                    low_stamina = true;
                }
            }
        }
    }
    if !low_stamina {
        let (bx, by) = scale_ui::scale_pt(BACK_ARROW_REF, wh);
        let _ = cli.tap(bx, by).await;
        return false;
    }

    let (px, py) = scale_ui::scale_pt(STAMINA_PLUS_REF, wh);
    let _ = cli.tap(px, py).await;
    sleep(Duration::from_millis(1000)).await;
    let Ok((_, toks2)) = eng.probe_account(&acc.id).await else { return false };
    let min_x = scale_ui::scale_x(720, wh.0);
    let mut uses: Vec<(i32, i32)> = toks2
        .iter()
        .filter(|t| t.x >= min_x && i18n::has_any(&t.text, "use") && t.text.contains('('))
        .map(|t| (t.x, t.y))
        .collect();
    uses.sort_by_key(|p| p.1);
    if let Some(&(ux, uy)) = uses.first() {
        let _ = cli.tap(ux, uy).await;
        sleep(Duration::from_millis(600)).await;
        let (sx0, sy0) = scale_ui::scale_pt(SLIDER_START_REF, wh);
        let (sx1, sy1) = scale_ui::scale_pt(SLIDER_END_REF, wh);
        let _ = cli.swipe(sx0, sy0, sx1, sy1, 350).await;
        sleep(Duration::from_millis(700)).await;
        let Ok((_, toks3)) = eng.probe_account(&acc.id).await else { return false };
        if let Some((cx, cy)) = i18n::find_token(&toks3, "use", 0.5, 0, scale_ui::scale_y(1150, wh.1), true) {
            let _ = cli.tap(cx, cy).await;
            eng.log(&acc.nombre, "✔ Estamina recargada con objeto propio").await;
            return true;
        }
    }
    false
}

/// 3. Resource Tile Gathering (blocked automatically when SvS is ON).
pub async fn run_gather(eng: &BotEngine, acc: &AccountConfig, cli: &AdbClient) -> u32 {
    if crate::operations::current().activo || eng.state.read().await.config.svs {return 0;}
    let Ok((frame, toks)) = eng.probe_account(&acc.id).await else { return 0 };
    let wh = (frame.width, frame.height);
    if !i18n::is_worldmap(&toks) {
        if i18n::is_city(&toks) {
            let (gx, gy) = scale_ui::scale_pt(CITY_GLOBE_REF, wh);
            let _ = cli.tap(gx, gy).await;
            sleep(Duration::from_millis(1400)).await;
        } else {
            return 0;
        }
    }
    let (sx, sy) = scale_ui::scale_pt(SEARCH_ICON_REF, wh);
    let _ = cli.tap(sx, sy).await;
    sleep(Duration::from_millis(900)).await;
    let Ok((_, toks2)) = eng.probe_account(&acc.id).await else { return 0 };

    let res_key = acc.tareas.recolectar.recursos.first().map(|s| match i18n::normalize(s).as_str() {
        "madera" | "lumber" => "lumber",
        "piedra" | "stone" => "stone",
        "hierro" | "ore" => "ore",
        _ => "food",
    }).unwrap_or("food");

    if let Some((rx, ry)) = i18n::find_token(&toks2, res_key, 0.45, 0, 0, false) {
        let _ = cli.tap(rx, ry).await;
        sleep(Duration::from_millis(500)).await;
    }
    if let Some((bx, by)) = i18n::find_token(&toks2, "search", 0.5, 0, scale_ui::scale_y(1100, wh.1), false) {
        let _ = cli.tap(bx, by).await;
        sleep(Duration::from_millis(1400)).await;
    } else {
        return 0;
    }
    let (cx, cy) = scale_ui::scale_pt(MAP_CENTER_REF, wh);
    let _ = cli.tap(cx, cy).await;
    sleep(Duration::from_millis(900)).await;
    let Ok((_, toks3)) = eng.probe_account(&acc.id).await else { return 0 };
    if let Some((gx, gy)) = i18n::find_token(&toks3, "gather", 0.5, 0, 0, false) {
        let _ = cli.tap(gx, gy).await;
        sleep(Duration::from_millis(900)).await;
        let slot = (acc.tareas.recolectar.preset as usize).saturating_sub(1);
        if let Some(&pref) = PRESET_SLOTS_REF.get(slot) {
            let (px, py) = scale_ui::scale_pt(pref, wh);
            let _ = cli.tap(px, py).await;
            sleep(Duration::from_millis(300)).await;
        }
        if crate::operations::current().activo || eng.state.read().await.config.svs || !eng.still_live(acc).await {return 0;}
        let (mx, my) = scale_ui::scale_pt(MARCH_BTN_REF, wh);
        let _ = cli.tap(mx, my).await;
        eng.log(&acc.nombre, format!("✔ Marcha enviada a recolectar ({})", res_key)).await;
        return 1;
    }
    0
}

/// 4. Alliance Help ('Help All') & Alliance Gifts ('Claim All').
pub async fn run_alliance_help(eng: &BotEngine, acc: &AccountConfig, cli: &AdbClient) -> bool {
    let Some(wh) = ensure_city(eng, acc, cli).await else { return false };
    let Ok((_, toks)) = eng.probe_account(&acc.id).await else { return false };
    let Some((ax, ay)) = i18n::find_token(
        &toks, "alliance", 0.5, scale_ui::scale_x(700, wh.0), scale_ui::scale_y(1300, wh.1), false
    ) else { return false };
    let _ = cli.tap(ax, ay - scale_ui::scale_y(10, wh.1)).await;
    sleep(Duration::from_millis(1100)).await;
    let Ok((_, toks2)) = eng.probe_account(&acc.id).await else { return false };
    let mut did = false;
    if let Some((hx, hy)) = i18n::find_token(&toks2, "alliance_help", 0.5, 0, 0, false) {
        let _ = cli.tap(hx, hy).await;
        sleep(Duration::from_millis(900)).await;
        if let Ok((_, htoks)) = eng.probe_account(&acc.id).await {
            if let Some((bx, by)) = i18n::find_token(&htoks, "alliance_help", 0.5, 0, scale_ui::scale_y(1300, wh.1), false) {
                let _ = cli.tap(bx, by).await;
                did = true;
                eng.log(&acc.nombre, "✔ Ayuda de alianza enviada (Help All)").await;
            }
        }
        let (bx, by) = scale_ui::scale_pt(BACK_ARROW_REF, wh);
        let _ = cli.tap(bx, by).await;
    }
    did
}

/// 5. Daily Activities / Quests ('Claim All').
pub async fn run_daily_rewards(eng: &BotEngine, acc: &AccountConfig, cli: &AdbClient) -> bool {
    let Some(wh) = ensure_city(eng, acc, cli).await else { return false };
    let (qx, qy) = scale_ui::scale_pt(QUESTS_ICON_REF, wh);
    let _ = cli.tap(qx, qy).await;
    sleep(Duration::from_millis(1000)).await;
    let Ok((_, toks)) = eng.probe_account(&acc.id).await else { return false };
    let mut claimed = false;
    if let Some((cx, cy)) = i18n::find_token(&toks, "claim", 0.5, 0, 0, false) {
        let _ = cli.tap(cx, cy).await;
        claimed = true;
        eng.log(&acc.nombre, "✔ Recompensas diarias reclamadas").await;
    }
    let (bx, by) = scale_ui::scale_pt(BACK_ARROW_REF, wh);
    let _ = cli.tap(bx, by).await;
    claimed
}

/// 6. Open Inventory Chests ('Open' buttons only — never Buy).
pub async fn run_open_chests(eng: &BotEngine, acc: &AccountConfig, cli: &AdbClient) -> bool {
    let Some(wh) = ensure_city(eng, acc, cli).await else { return false };
    let (ix, iy) = scale_ui::scale_pt(ITEMS_ICON_REF, wh);
    let _ = cli.tap(ix, iy).await;
    sleep(Duration::from_millis(1000)).await;
    let Ok((_, toks)) = eng.probe_account(&acc.id).await else { return false };
    let mut opened = false;
    if let Some((ox, oy)) = i18n::find_token(&toks, "open", 0.55, scale_ui::scale_x(700, wh.0), 0, true) {
        let _ = cli.tap(ox, oy).await;
        opened = true;
        eng.log(&acc.nombre, "✔ Cofres de inventario abiertos").await;
    }
    let (bx, by) = scale_ui::scale_pt(BACK_ARROW_REF, wh);
    let _ = cli.tap(bx, by).await;
    opened
}

/// 7. Collect red dots / free gifts in the city (task 14, "regalos").
/// Priority order from the design: citizens at the castle gate, the "?"
/// gift and the gift above the castle entrance (both surface as `gift` /
/// `claim` OCR tokens), the Santa Claus seasonal event, then any other
/// unclaimed gift. A literal "?" token and a red dot itself carry no OCR
/// text, so they are reached through the Claim/Free/Open button that opens
/// after tapping the gift icon — image-based red-dot detection is future
/// work, this version is OCR-token based.
/// Gem-safe: only taps Claim / Free / Open / Collect buttons, never
/// Buy / Comprar / gem-priced buttons (checked per token, not just per
/// screen). Max 3 attempts per target, max 12 gifts per call.
pub async fn run_collect_gifts(eng: &BotEngine, acc: &AccountConfig, cli: &AdbClient) -> u32 {
    const MAX_GIFTS_PER_CALL: u32 = 12;
    const MAX_ATTEMPTS_PER_TARGET: u8 = 3;

    let Some(wh) = ensure_city(eng, acc, cli).await else { return 0 };

    // (i18n token key, log label) in priority order.
    let targets: &[(&str, &str)] = &[
        ("citizen", "ciudadanos en la puerta"),
        ("santa", "evento Santa Claus / Papá Noel"),
        ("gift", "regalo"),
        ("claim", "regalo por reclamar"),
    ];

    let mut collected: u32 = 0;
    'targets: for &(key, label) in targets {
        for _attempt in 0..MAX_ATTEMPTS_PER_TARGET {
            if collected >= MAX_GIFTS_PER_CALL {
                break 'targets;
            }
            let Ok((frame, toks)) = eng.probe_account(&acc.id).await else { return collected };
            let wh_now = (frame.width, frame.height);
            if eng.dismiss_popup(cli, wh_now, &toks).await {
                sleep(Duration::from_millis(700)).await;
                continue;
            }
            let Some((tx, ty, text)) = find_safe_gift_token(&toks, key) else {
                break; // No token for this target — move on to the next one.
            };
            // Tapping a Claim/Open button IS collecting; tapping a gift icon
            // opens a window where a Claim/Open button should then appear.
            let was_claim = i18n::has_any(&text, "claim") || i18n::has_any(&text, "open");
            let _ = cli.tap(tx, ty).await;
            sleep(Duration::from_millis(900)).await;

            let mut got = was_claim;
            if let Ok((_, toks2)) = eng.probe_account(&acc.id).await {
                if !eng.dismiss_popup(cli, wh_now, &toks2).await {
                    if let Some((cx, cy, _)) = find_safe_gift_token(&toks2, "claim")
                        .or_else(|| find_safe_gift_token(&toks2, "open"))
                    {
                        let _ = cli.tap(cx, cy).await;
                        sleep(Duration::from_millis(600)).await;
                        got = true;
                    }
                }
            }
            if got {
                collected += 1;
                eng.log(&acc.nombre, format!("✔ Regalo recogido: {}", label)).await;
                // Close any gift window left open so the next sweep starts
                // from the bare city screen; ensure_city at the next attempt
                // also recovers if this back-arrow tap did nothing.
                if let Ok((_, toks3)) = eng.probe_account(&acc.id).await {
                    if !i18n::is_city(&toks3) {
                        let (bx, by) = scale_ui::scale_pt(BACK_ARROW_REF, wh);
                        let _ = cli.tap(bx, by).await;
                        sleep(Duration::from_millis(600)).await;
                    }
                }
            }
        }
    }
    let _ = ensure_city(eng, acc, cli).await;
    collected
}

/// Find the first OCR token matching `key` that is safe to tap for a free
/// gift: confidence >= 0.5 and not a Buy / purchase / gem-priced button.
fn find_safe_gift_token(toks: &[i18n::OcrToken], key: &str) -> Option<(i32, i32, String)> {
    for t in toks {
        if t.conf < 0.5 {
            continue;
        }
        if !i18n::has_any(&t.text, key) {
            continue;
        }
        if is_buy_like(&t.text) {
            continue;
        }
        return Some((t.x, t.y, t.text.clone()));
    }
    None
}

fn is_buy_like(text: &str) -> bool {
    let n = i18n::normalize(text);
    n.contains("buy")
        || n.contains("comprar")
        || n.contains("gem")
        || i18n::has_any(&n, "sale_popup")
        || i18n::has_any(&n, "monthly_card")
}

/// 8. Free Gold Levy / Beauty / Wheel / Train T1 / Black Market (gem-safe OCR-grounded hooks).
pub async fn run_ocr_menu_task(
    eng: &BotEngine,
    acc: &AccountConfig,
    cli: &AdbClient,
    token_key: &str,
    label: &str,
) -> bool {
    let Ok((_, toks)) = eng.probe_account(&acc.id).await else { return false };
    if let Some((tx, ty)) = i18n::find_token(&toks, token_key, 0.55, 0, 0, false) {
        let _ = cli.tap(tx, ty).await;
        sleep(Duration::from_millis(900)).await;
        eng.log(&acc.nombre, format!("✔ {} ejecutado", label)).await;
        return true;
    }
    false
}

// ---------------------------------------------------------------------------
// Simulación de recolección (solo Dry Run, sin marchas ni gemas)
// RECONSTRUIDO (pass 3): `murderbot-web` (main.rs:3067) llama a
// `evaluate_gather_simulation(acc, rt, &st.config, rally_prio)` y mete el
// resultado tal cual en el JSON de /api/recoleccion/simular. Es una función
// pura y síncrona: calcula SOLO el plan de marchas (qué recurso y qué nivel
// por marcha), nunca tiempos ni cantidades, porque el estado del juego
// (qué baldosas hay, cuánta tropa cabe) no es un dato de entrada.
// No toca ADB, no toca la pantalla, no gasta nada.
// ---------------------------------------------------------------------------

/// Una marcha planificada por la simulación.
#[derive(Debug, Clone, Serialize)]
pub struct GatherSimulatedMarch {
    /// Número de marcha, desde 1, en el orden en que saldrían.
    pub marcha_num: u8,
    /// Id del recurso ("mineral" | "madera" | "piedra" | "comida").
    pub recurso_id: String,
    /// Nombre en español ("Mineral", "Madera", "Piedra", "Comida").
    pub recurso_es: String,
    /// Nivel de la baldosa.
    pub nivel: u8,
    /// Nota en español con los generales de esa marcha.
    pub nota_generales: String,
}

/// Informe de la simulación de recolección de una cuenta. Los nombres de
/// campo son el contrato con el panel (`ui.html:2602-2645`) y con el test
/// de `murderbot-web` (main.rs:3598-3606): no se renombran.
#[derive(Debug, Clone, Serialize)]
pub struct GatherSimulationReport {
    /// Nombre de la cuenta (acc.nombre, no el id).
    pub cuenta: String,
    /// Colectivo de la cuenta, si tiene.
    pub colectivo: Option<String>,
    /// "LISTA" | "INACTIVA" | "ESPERA_RALLY" | "BLOQUEADA_SVS" |
    /// "BLOQUEADA_BURBUJA".
    pub estado: String,
    /// Explicación en español del estado.
    pub motivo: String,
    /// Marchas de recolección planificadas.
    pub marchas_para_recoleccion: u8,
    /// Marchas totales de la instancia.
    pub marchas_totales: u8,
    /// Marchas reservadas para rallies.
    pub reserva_marchas_rally: u8,
    /// Las marchas planificadas, en orden.
    pub marchas_simuladas: Vec<GatherSimulatedMarch>,
    /// Qué pasaría si falta el general principal.
    pub sim_si_falta_jindeok: String,
    /// Qué pasaría si falta el general asistente.
    pub sim_si_falta_asistente: String,
}

fn gather_res_es(recurso_id: &str) -> &'static str {
    match recurso_id {
        "mineral" => "Mineral",
        "madera" => "Madera",
        "piedra" => "Piedra",
        "comida" => "Comida",
        _ => "Recurso",
    }
}

/// Planifica la recolección de una cuenta sin enviar ninguna marcha.
///
/// Reglas (en orden, la primera que se cumple manda en `estado`/`motivo`):
/// 1. Recolección pausada -> INACTIVA, 0 marchas.
/// 2. Prioridad de rallies activa y "no interferir con rallies" -> ESPERA_RALLY.
/// 3. Burbuja con menos de 3 h y "no interferir con burbuja" -> BLOQUEADA_BURBUJA.
///    Si no se sabe la burbuja (`rt` es None o no hay lectura), NO se bloquea:
///    el test de `murderbot-web` corre sin runtime y espera 3 marchas.
/// 4. SvS activo -> BLOQUEADA_SVS, pero el plan sigue listado (son marchas
///    planificadas, no enviadas; en Live el motor no las enviaría).
///    MEJOR ESTIMACIÓN: ningún test fija el `estado` con SvS; el panel
///    pinta cualquier estado que no sea LISTA/INACTIVA en dorado.
/// 5. En cualquier otro caso -> LISTA, con el plan completo.
///
/// El plan reparte las marchas por turnos (round-robin) sobre
/// `prioridad_recursos`: en cada vuelta, un nivel por recurso, del nivel
/// más alto al más bajo (o al revés si `prioridad_nivel` es
/// "menor_a_mayor"). MEJOR ESTIMACIÓN: el test solo fija la primera marcha
/// (mineral, nivel 18); el reparto de las marchas 2..N no está fijado en
/// ningún archivo.
///
/// Un general que falta NUNCA bloquea el plan: solo se anota en
/// `sim_si_falta_*` (igual que `rally_manual::simulate_join_generals_plan`).
pub fn evaluate_gather_simulation(
    acc: &AccountConfig,
    rt: Option<&AccountRuntime>,
    config: &GlobalConfig,
    rally_prio: bool,
) -> GatherSimulationReport {
    let g = &acc.tareas.recolectar;
    let total = g.marchas_totales;
    let reserva = g.reserva_marchas_rally;
    let planned = g.por_vuelta.min(total.saturating_sub(reserva));

    // Qué pasaría si falta un general (nunca bloquea, solo se anota).
    let sim_si_falta_jindeok = if g.general_principal.trim().is_empty() {
        "Sin general principal configurado: envía tropa sin general (no bloquea)".to_string()
    } else if g.sustituta_principal.trim().is_empty() {
        format!(
            "Si falta {} → envía tropa sin general (no bloquea)",
            g.general_principal
        )
    } else {
        format!(
            "Si falta {} → usa sustituta {} (no bloquea)",
            g.general_principal, g.sustituta_principal
        )
    };
    let sim_si_falta_asistente = if g.general_asistente.trim().is_empty() {
        "Sin asistente configurado".to_string()
    } else if g.fallback_sin_general == "favorito" {
        format!(
            "Si falta {} → favorito libre (o sin asistente, no bloquea)",
            g.general_asistente
        )
    } else {
        format!(
            "Si falta {} → envía tropa sin asistente (no bloquea)",
            g.general_asistente
        )
    };

    let nota_generales = if g.general_asistente.trim().is_empty() {
        format!("{} (sin asistente)", g.general_principal)
    } else {
        format!("{} + {}", g.general_principal, g.general_asistente)
    };

    let base = |estado: &str, motivo: String, marchas: u8, lista: Vec<GatherSimulatedMarch>| {
        GatherSimulationReport {
            cuenta: acc.nombre.clone(),
            colectivo: acc.collective_id.clone(),
            estado: estado.to_string(),
            motivo,
            marchas_para_recoleccion: marchas,
            marchas_totales: total,
            reserva_marchas_rally: reserva,
            marchas_simuladas: lista,
            sim_si_falta_jindeok: sim_si_falta_jindeok.clone(),
            sim_si_falta_asistente: sim_si_falta_asistente.clone(),
        }
    };

    if !g.activa {
        return base(
            "INACTIVA",
            "Recolección pausada en esta instancia".to_string(),
            0,
            Vec::new(),
        );
    }
    if rally_prio && g.no_interferir_rallies {
        return base(
            "ESPERA_RALLY",
            "Prioridad de rallies activa en el colectivo: la recolección espera para no interferir con los rallies".to_string(),
            0,
            Vec::new(),
        );
    }
    if g.no_interferir_burbuja {
        if let Some(h) = rt.and_then(|r| r.shield_hours) {
            if h < 3.0 {
                return base(
                    "BLOQUEADA_BURBUJA",
                    "Burbuja con menos de 3 h: la recolección no saldría por seguridad (SvS / burbuja)".to_string(),
                    0,
                    Vec::new(),
                );
            }
        }
    }

    // Plan de marchas (round-robin por recurso, niveles según prioridad).
    let mut marchas: Vec<GatherSimulatedMarch> = Vec::new();
    let ascending = g.prioridad_nivel == "menor_a_mayor";
    let mut levels_by_res: Vec<(String, Vec<u8>)> = Vec::new();
    for r in &g.prioridad_recursos {
        if let Some(lvls) = g.niveles_por_recurso.get(r) {
            let mut v = lvls.clone();
            v.retain(|&n| (1..=18).contains(&n));
            v.sort_unstable();
            v.dedup();
            if ascending {
                // Ya ordenado de menor a mayor.
            } else {
                v.reverse();
            }
            if !v.is_empty() {
                levels_by_res.push((r.clone(), v));
            }
        }
    }
    let mut idx = 0usize;
    while (marchas.len() as u8) < planned && !levels_by_res.is_empty() {
        let mut progressed = false;
        for (res_id, lvls) in levels_by_res.iter_mut() {
            if (marchas.len() as u8) >= planned {
                break;
            }
            if idx < lvls.len() {
                marchas.push(GatherSimulatedMarch {
                    marcha_num: (marchas.len() + 1) as u8,
                    recurso_id: res_id.clone(),
                    recurso_es: gather_res_es(res_id).to_string(),
                    nivel: lvls[idx],
                    nota_generales: nota_generales.clone(),
                });
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
        idx += 1;
    }

    if config.svs || crate::operations::current().activo {
        return base(
            "BLOQUEADA_SVS",
            format!(
                "SvS activo: en Live la recolección no saldría por seguridad; plan de {} marcha(s) listado solo como simulación",
                marchas.len()
            ),
            planned,
            marchas,
        );
    }
    base(
        "LISTA",
        format!(
            "Lista: {} marcha(s) planificada(s) · {}",
            marchas.len(),
            nota_generales
        ),
        planned,
        marchas,
    )
}
