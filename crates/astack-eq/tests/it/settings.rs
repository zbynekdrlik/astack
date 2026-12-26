//! Bands set by Hz, dB and Q give the curves they gave when they came here
//! (`goldens/README.md`).

use astack_eq::settings::EqualiserSettings;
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
