//! Regional defaults inferred from a country code: temperature unit and clock format.

/// Countries where everyday weather and indoor temperatures are given in Fahrenheit.
const FAHRENHEIT_COUNTRIES: &[&str] = &["US", "BS", "BZ", "KY", "PW", "FM", "MH", "LR"];

/// Countries where clocks are normally read on a 12-hour AM/PM cycle.
const TWELVE_HOUR_COUNTRIES: &[&str] = &[
    "US", "CA", "AU", "NZ", "IN", "PH", "EG", "SA", "CO", "PK", "MY", "BD",
];

/// True when the given two-letter country code normally uses Fahrenheit.
///
/// Letter case does not matter; unknown or empty codes return `false`.
pub fn uses_fahrenheit(country_code: &str) -> bool {
    let code = country_code.trim();
    FAHRENHEIT_COUNTRIES
        .iter()
        .any(|entry| entry.eq_ignore_ascii_case(code))
}

/// True when the given two-letter country code normally uses a 12-hour clock.
///
/// Letter case does not matter; unknown or empty codes return `false`.
pub fn uses_12_hour_clock(country_code: &str) -> bool {
    let code = country_code.trim();
    TWELVE_HOUR_COUNTRIES
        .iter()
        .any(|entry| entry.eq_ignore_ascii_case(code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fahrenheit_countries_match_regardless_of_case() {
        for code in ["US", "BS", "BZ", "KY", "PW", "FM", "MH", "LR"] {
            assert!(uses_fahrenheit(code), "{code} should use Fahrenheit");
            assert!(
                uses_fahrenheit(&code.to_ascii_lowercase()),
                "lowercase {code} should use Fahrenheit"
            );
        }
        assert!(uses_fahrenheit("Us"));
        assert!(uses_fahrenheit(" kY "));
    }

    #[test]
    fn celsius_and_unknown_countries_do_not_use_fahrenheit() {
        for code in ["NL", "GB", "DE", "CA", "AU", "JP", "", "XX", "USA"] {
            assert!(!uses_fahrenheit(code), "{code} should not use Fahrenheit");
        }
    }

    #[test]
    fn twelve_hour_clock_countries_match_regardless_of_case() {
        for code in [
            "US", "CA", "AU", "NZ", "IN", "PH", "EG", "SA", "CO", "PK", "MY", "BD",
        ] {
            assert!(uses_12_hour_clock(code), "{code} should use 12-hour clock");
            assert!(
                uses_12_hour_clock(&code.to_ascii_lowercase()),
                "lowercase {code} should use 12-hour clock"
            );
        }
        assert!(uses_12_hour_clock("Au"));
        assert!(uses_12_hour_clock(" nz "));
    }

    #[test]
    fn twenty_four_hour_and_unknown_countries_do_not_use_12_hour_clock() {
        for code in ["NL", "DE", "FR", "GB", "JP", "BS", "", "ZZ", "CAN"] {
            assert!(
                !uses_12_hour_clock(code),
                "{code} should not use 12-hour clock"
            );
        }
    }
}
