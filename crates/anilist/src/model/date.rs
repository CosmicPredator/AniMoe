//! AniList date representations.
//!
//! The API returns dates as `FuzzyDate { year, month, day }` objects with
//! nullable fields and uses 8-digit `YYYYMMDD` integers (`FuzzyDateInt`) only
//! for query filter arguments. Unknown parts are zero.

use serde::{Deserialize, Serialize};

/// A parsed AniList date with unknown parts represented as `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FuzzyDate {
    pub year: Option<i32>,
    pub month: Option<u8>,
    pub day: Option<u8>,
}

/// 8-digit `YYYYMMDD` integer; `0` = unknown, trailing zeroes = unknown parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FuzzyDateInt(pub i32);

impl FuzzyDate {
    /// Expands an AniList `FuzzyDateInt` into an [`FuzzyDate`].
    ///
    /// The integer is `YYYYMMDD` with trailing zeroes for unknown parts;
    /// values with no month/day component are bare years (`2016` means
    /// year 2016, not month 20 of year 0). Returns `None` for `0` or
    /// negative values.
    pub fn from_int(value: FuzzyDateInt) -> Option<FuzzyDate> {
        let raw = value.0;
        if raw <= 0 {
            return None;
        }
        if raw < 10_000 {
            // Bare year: no month/day digits are present.
            return Some(FuzzyDate {
                year: Some(raw),
                month: None,
                day: None,
            });
        }
        let year = raw / 10_000;
        let month = (raw % 10_000) / 100;
        let day = raw % 100;
        Some(FuzzyDate {
            year: Some(year),
            month: if month > 0 { Some(month as u8) } else { None },
            day: if day > 0 { Some(day as u8) } else { None },
        })
    }

    /// Compacts into an `YYYYMMDD` integer with zero for unknown parts.
    pub fn to_int(self) -> FuzzyDateInt {
        FuzzyDateInt(
            self.year.unwrap_or(0) * 10_000
                + i32::from(self.month.unwrap_or(0)) * 100
                + i32::from(self.day.unwrap_or(0)),
        )
    }

    /// True when at least the year is known.
    pub fn is_known(self) -> bool {
        self.year.is_some()
    }
}

impl From<FuzzyDateInt> for Option<FuzzyDate> {
    fn from(value: FuzzyDateInt) -> Self {
        FuzzyDate::from_int(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_year_expands() {
        let date = FuzzyDate::from_int(FuzzyDateInt(2016)).expect("year-only date");
        assert_eq!(
            date,
            FuzzyDate {
                year: Some(2016),
                month: None,
                day: None
            }
        );
        assert_eq!(date.to_int(), FuzzyDateInt(20160000));
    }

    #[test]
    fn month_only_expands() {
        let date = FuzzyDate::from_int(FuzzyDateInt(19760500)).expect("month date");
        assert_eq!(
            date,
            FuzzyDate {
                year: Some(1976),
                month: Some(5),
                day: None
            }
        );
    }

    #[test]
    fn zero_is_unknown() {
        assert_eq!(FuzzyDate::from_int(FuzzyDateInt(0)), None);
        assert_eq!(FuzzyDate::from_int(FuzzyDateInt(00000000)), None);
        assert_eq!(FuzzyDate::from_int(FuzzyDateInt(-5)), None);
    }

    #[test]
    fn full_date_round_trips() {
        let date = FuzzyDate {
            year: Some(2014),
            month: Some(7),
            day: Some(3),
        };
        assert_eq!(FuzzyDate::from_int(date.to_int()), Some(date));
    }
}
