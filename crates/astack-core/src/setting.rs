//! Settings as people make them: in decibels, and within a range.

/// A setting that cannot be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SettingError {
    pub what: &'static str,
    pub value: f64,
    pub from: f64,
    pub to: f64,
}

impl core::fmt::Display for SettingError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Self {
            what,
            value,
            from,
            to,
        } = self;
        write!(f, "{what} {value} is not between {from} and {to}")
    }
}

impl core::error::Error for SettingError {}

/// Fails for the first of `settings` (what, value, from, to) out of its range,
/// ends included; not a number always is.
///
/// # Errors
///
/// Names that setting and its range.
pub fn check(settings: &[(&'static str, f64, f64, f64)]) -> Result<(), SettingError> {
    for &(what, value, from, to) in settings {
        if !(from..=to).contains(&value) {
            return Err(SettingError {
                what,
                value,
                from,
                to,
            });
        }
    }
    Ok(())
}

/// The gain of `db` decibels.
#[must_use]
pub fn gain(db: f64) -> f64 {
    if db == 0.0 {
        1.0
    } else {
        10_f64.powf(db / 20.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_out_of_range_is_named() {
        let all = [
            ("an attack (ms) of", 0.0, 0.0, 1.0),
            ("a hold (ms) of", 2.5, 0.0, 2.0),
        ];
        assert_eq!(check(&all[..1]), Ok(()));
        let error = check(&all).unwrap_err();
        assert_eq!(
            error.to_string(),
            "a hold (ms) of 2.5 is not between 0 and 2"
        );
        assert!(check(&[("x", f64::NAN, 0.0, 1.0)]).is_err());
        assert!(check(&[("x", 1.0, 0.0, 1.0)]).is_ok());
    }

    #[test]
    fn decibels_are_a_gain() {
        assert_eq!((gain(0.0), gain(-0.0)), (1.0, 1.0));
        assert_eq!((gain(20.0), gain(-20.0)), (10.0, 0.1));
    }
}
