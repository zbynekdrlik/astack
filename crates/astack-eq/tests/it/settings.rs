//! Bands set by Hz, dB and Q give the curves they gave when they came here
//! (`goldens/README.md`).

use astack_core::{Adjust, Insert};
use astack_eq::settings::{Equaliser, EqualiserSettings};
use serde_json::{Value, json};

#[test]
fn the_curves_stay_what_they_were() {
    let text = include_str!("../../goldens/settings.json");
    let goldens: Value = serde_json::from_str(text).unwrap();
    let hz = goldens["hz"].as_array().unwrap();
    let cases = goldens["cases"].as_array().unwrap();
    assert_eq!((hz.len(), cases.len()), (7, 16));
    for case in cases {
        let settings: EqualiserSettings =
            serde_json::from_value(json!({ "band": [case["band"]] })).unwrap();
        let rate = case["rate"].as_u64().unwrap() as u32;
        for (hz, wanted) in hz.iter().zip(case["db"].as_array().unwrap()) {
            let is = settings.response_db(rate, hz.as_f64().unwrap());
            let far = (is - wanted.as_f64().unwrap()).abs();
            assert!(far < 1e-9, "{case} at {hz}: {is}");
        }
    }
}

/// From another thread it is set by a trait that all devices have.
#[test]
fn a_mixer_sets_it_as_every_device() {
    let band = |db: f64, q: f64| -> EqualiserSettings {
        let band = json!({ "shape": "bell", "hz": 1000.0, "gain_db": db, "q": q });
        serde_json::from_value(json!({ "band": [band] })).unwrap()
    };
    assert!(Equaliser::check(&band(6.0, 1.0)).is_ok());
    assert!(Equaliser::check(&band(6.0, 0.0)).is_err());
    let heard = |mut equaliser: Equaliser| {
        let mut sound = [vec![0.0; 4800], vec![0.0; 4800]];
        sound.iter_mut().for_each(|side| side[2400] = 1.0);
        let [left, right] = &mut sound;
        equaliser.process([left, right], [&[], &[]]);
        sound
    };
    let made = || Equaliser::new(&band(0.0, 1.0), 96_000).unwrap();
    let (mut set, mut adjusted) = (made(), made());
    set.set(&band(6.0, 1.0), true).unwrap();
    adjusted.adjust(&band(6.0, 1.0), true);
    let adjusted = heard(adjusted);
    assert_eq!(adjusted, heard(set));
    assert_ne!(adjusted, heard(made()));
}
