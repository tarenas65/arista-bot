use murderbot_core::models::{BossHuntTask, SetterFormation};

fn sample(n:u32)->SetterFormation {
    SetterFormation{tipo:"caballeria".into(),nivel:16,cantidad:n,principal:"Test".into(),asistente:String::new()}
}
#[test]
fn amount_only_increases_and_skips_over_limit() {
    let f=sample(100_000);
    assert_eq!(f.sized_march(200_000,1.,15.).unwrap().cantidad,100_000);
    assert_eq!(f.sized_march(200_000,18.,15.).unwrap().cantidad,138_000);
    assert_eq!(f.sized_march(200_000,18.001,15.).unwrap().cantidad,138_008);
    assert!(f.sized_march(137_999,18.,15.).is_none());
    assert!(f.sized_march(10_000_001,18.,15.).is_none());
    assert!(f.sized_march(10_000_000,f64::NAN,15.).is_none());
    assert_eq!(sample(10_000_000).sized_march(10_000_000,18.,15.).unwrap().cantidad,10_000_000);
}
#[test]
fn levels_use_only_saved_slots_with_separate_pan() {
    let mut h=BossHuntTask::default();
    for i in [1,2,4,6] {h.formaciones.insert(BossHuntTask::march_key(i),sample(i.into()));}
    h.formaciones.insert("ymir".into(),sample(999));
    h.formaciones.insert("pan_ground".into(),sample(765));
    for (n,i) in [(6,1),(5,2),(4,4),(3,6)] {
        let (f,slot)=h.ranked_formation("ymir",n,vec![4,5,3,6]).unwrap();
        assert_eq!(slot,i); assert_eq!(f.cantidad,u32::from(i));
    }
    assert!(h.ranked_formation("ymir",7,vec![5,6]).is_none());
    assert!(h.ranked_formation("pan_ranged",6,vec![6]).is_none());
    assert!(h.ranked_formation("pan",6,vec![6]).is_none());
    assert_eq!(h.ranked_formation("pan_ground",6,vec![6]).unwrap().0.cantidad,765);
}

#[test]
fn pan_modes_are_independent_and_preserve_custom() {
    let mut h = BossHuntTask::default();
    for (slot, (boss, kind)) in [(1, ("pan_ranged", "tierra")), (3, ("pan_ground", "caballeria")), (6, ("pan_mounted", "arqueros"))] {
        let mut f = sample(100_000);
        f.tipo = kind.into();
        h.formaciones.insert(BossHuntTask::march_key(slot), f.clone());
        f.cantidad = 333_333;
        h.formaciones.insert(boss.into(), f);
        assert_eq!(h.setter_march(boss, 1, 1., 0.).unwrap().0.cantidad, 333_333);
        h.pan_automatico.insert(boss.into());
        for tier in 1..=7 {
            let (selected, index) = h.setter_march(boss, tier, 1., 0.).unwrap();
            assert_eq!(selected.tipo, kind);
            assert_eq!(index, slot);
        }
        assert!(h.setter_march(boss, 8, 1., 0.).is_none());
        assert!(h.setter_march(boss, 1, 99., 10.).is_none());
        h.pan_automatico.remove(boss);
        assert_eq!(h.setter_march(boss, 7, 1., 0.).unwrap().0.cantidad, 333_333);
    }
    assert!(h.setter_march("pan", 1, 1., 0.).is_none());
    h.formaciones.insert("pan_ranged".into(), sample(1));
    assert!(h.setter_march("pan_ranged", 1, 1., 0.).is_none());
}

#[test]
fn smallest_sufficient_march_for_events_and_normal_bosses() {
    let mut h = BossHuntTask::default();
    let mut small = sample(1_000);
    small.nivel = 11;
    h.formaciones.insert("marcha_1".into(), small);
    h.maximos_marcha.insert("marcha_1".into(), 100_000);
    h.formaciones.insert("marcha_5".into(), sample(200_000));
    for boss in ["ymir", "hydra", "lava_turtle", "behemoth"] {
        assert_eq!(h.setter_march(boss, 1, 4.5, 0.).unwrap().1, 1);
        assert_eq!(h.setter_march(boss, 1, 4.5, 10.).unwrap().1, 5);
        assert!(h.setter_march(boss, 1, 35., 0.).is_none());
    }
}
