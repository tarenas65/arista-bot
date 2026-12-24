use murderbot_core::{
    collectives::*,
    i18n::{target_coords, OcrToken},
    models::{default_boss_catalog, SearchOrigin, SearchZone},
};
fn token(s: &str) -> OcrToken {
    OcrToken {
        text: s.into(),
        conf: 0.98,
        x: 200,
        y: 200,
    }
}

#[test]
fn radius_is_inclusive_and_circular() {
    for origen in [SearchOrigin::Buscador, SearchOrigin::Alianza] {
        let zone = SearchZone {
            origen,
            x: 600,
            y: 600,
            radio_km: 200,
        };
        assert!(zone.contains(600, 600));
        assert!(zone.contains(720, 760));
        assert!(!zone.contains(720, 761));
        assert!(!zone.contains(800, 800));
        assert!(!zone.contains(-1, 600));
    }
}

#[test]
fn unambiguous_victory_only() {
    let cat = default_boss_catalog();
    let mut ts = vec![token("Ymir Lv.5"), token("X:0720 Y:0760")];
    assert_eq!(target_coords(&ts), Some((720, 760)));
    assert!(defeated_target(&ts, &cat).is_none());
    ts.push(token("Victoria"));
    assert_eq!(
        defeated_target(&ts, &cat),
        Some(("ymir".into(), 5, (720, 760)))
    );
    ts.push(token("X:001 Y:002"));
    assert!(defeated_target(&ts, &cat).is_none());
}

#[test]
fn exclusive_claim_and_individual_expiry() {
    let mut col = CollectiveConfig::default();
    col.id = "group".into();
    col.server_id = "397".into();
    col.activo = true;
    col.filtros.nivel_min = 1;
    col.filtros.nivel_max = 20;
    col.filtros.jefes_permitidos.clear();
    let mut q = CollectiveQueues::default();
    for i in 0..85 {
        q.enqueue(
            &col,
            "397",
            "cerberus",
            5,
            100 + i * 4,
            120,
            BossSource::VisualScout,
            "scout",
            Some(1800),
            1000 + i as i64,
        )
        .unwrap();
    }
    let first = q.list("group")[0].clone();
    assert!(q.claim_visible("group", &first.id, "A", 1200));
    assert!(!q.claim_visible("group", &first.id, "B", 1200));
    assert!(!q.finish_at("group", "cerberus", 4, (100, 120)));
    assert!(q.finish_at("group", "cerberus", 5, (100, 120)));
    q.sweep(2800);
    assert_eq!(q.list("group").len(), 84);
    q.sweep(2801);
    assert_eq!(q.list("group").len(), 83);
    q.sweep(2884);
    assert!(q.list("group").is_empty());
}
