// SPDX-License-Identifier: Apache-2.0
//! Version numbers of the driver and its package, such as 1.21.442.0 or 1.22.0.

use std::fmt;

/// Up to four numbers. Missing ones count as zero, so 1.22 and 1.22.0.0 are the same.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version(pub [u32; 4]);

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = [0; 4];
        for (place, part) in text.trim().split('.').enumerate() {
            *parts.get_mut(place)? = part.parse().ok()?;
        }
        Some(Self(parts))
    }
}

impl fmt::Display for Version {
    /// At least three numbers, the fourth only if it says something.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d] = self.0;
        write!(f, "{a}.{b}.{c}")?;
        if d != 0 {
            write!(f, ".{d}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_by_number() {
        let v = |text| Version::parse(text).unwrap();
        assert!(v("1.9.0") < v("1.21.442"));
        assert!(v("1.21.442.0") < v("1.22.0"));
        assert!(v("2.0") > v("1.22.0"));
        assert_eq!(v("1.22"), v("1.22.0.0"));
        assert_eq!(v("1.21.442.0").to_string(), "1.21.442");
        assert_eq!(v("1.2.3.4").to_string(), "1.2.3.4");
    }

    #[test]
    fn anything_else_is_no_version() {
        for text in [
            "",
            "1..2",
            "1.2.3.4.5",
            "v1.2",
            "1.2-beta",
            "-1.0",
            "99999999999.0",
        ] {
            assert_eq!(Version::parse(text), None, "{text}");
        }
    }
}
