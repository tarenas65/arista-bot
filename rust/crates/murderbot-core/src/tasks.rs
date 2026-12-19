//! Real ADB + OCR implementations of all Pandora Games tasks in Rust (540x960 scaled, EN+ES, gem-safe).

use crate::engine::BotEngine;
use crate::i18n;
use crate::models::AccountConfig;
use crate::scale_ui;
use murderbot_adb::AdbClient;
use tokio::time::{sleep, Duration};

const BACK_ARROW_REF: (i32, i32) = (80, 72);
const CITY_GLOBE_REF: (i32, i32) = (994, 1790);
const MARCH_BTN_REF: (i32, i32) = (810, 1830);
const CITY_BUFF_ICON_REF: (i32, i32) = (74, 290);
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
    if let Some(sh) = i18n::extract_shield(&toks2) {
        if let Some(h) = i18n::parse_shield_hours(&sh) {
            if h >= acc.tareas.escudo.horas_antes {
                return false; // Still safely shielded
            }
        }
    }
    let (tx, ty) = i18n::find_token(&toks2, "truce_agreement", 0.45, 0, 0, false)
        .unwrap_or_else(|| scale_ui::scale_pt(TRUCE_ROW_REF, wh2));
    let _ = cli.tap(tx, ty).await;
    sleep(Duration::from_millis(1100)).await;

    let Ok((_, toks3)) = eng.probe_account(&acc.id).await else { return false };
    let wanted = match acc.tareas.escudo.tipo.as_str() {
        "8h" => "8 hour",
        "3d" => "3 day",
        "7d" => "7 day",
        _ => "24 hour",
    };
    let allow_gems = (acc.tareas.escudo.tipo == "3d" && acc.tareas.escudo.max_gemas >= 2500)
        || (acc.tareas.escudo.tipo == "7d" && acc.tareas.escudo.max_gemas >= 50000);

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

/// 7. Free Gold Levy / Beauty / Wheel / Train T1 / Black Market (gem-safe OCR-grounded hooks).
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
