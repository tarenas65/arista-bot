use murderbot_core::i18n::{extract_shield, parse_shield_hours, OcrToken};

#[test]
fn truce_row_ignores_event_and_production_clocks() {
    // English observations from OCR at 540 and 1080. Spanish equivalents
    // exercise localization using the same geometry.
    for (title, row, clock) in [
        ("CityBuff", "TruceAgreement", "1d07:41"),
        ("Mejoras de la ciudad", "Acuerdo de tregua", "1d 07:41:00"),
    ] {
        for scale in [1, 2] {
            let t = |s: &str, x, y| OcrToken {
                text: s.to_string(),
                x: x * scale,
                y: y * scale,
                conf: 0.97,
            };
            let mut rows = vec![
                t("03:00:00", 350, 45),
                t(title, 274, 32),
                t(row, 231, 110),
                t("11:30:23", 303, 312),
            ];
            assert!(extract_shield(&rows).is_none());
            rows.push(t(clock, 303, 186));
            let value = extract_shield(&rows).unwrap();
            assert!((parse_shield_hours(&value).unwrap() - (31.0 + 41.0 / 60.0)).abs() < 0.001);
        }
    }
}
