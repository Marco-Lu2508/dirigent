//! Reading direction of each interface language (P5 look, PFL3).

use crate::Locale;

/// Reading direction of a language, as the `dir` attribute of `<html>` carries it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Left to right.
    Ltr,
    /// Right to left.
    Rtl,
}

impl Direction {
    /// The value of the HTML `dir` attribute.
    #[must_use]
    pub const fn attr(self) -> &'static str {
        match self {
            Self::Ltr => "ltr",
            Self::Rtl => "rtl",
        }
    }
}

impl Locale {
    /// The reading direction of this language: right to left for Arabic only.
    #[must_use]
    pub const fn direction(self) -> Direction {
        match self {
            Self::Ar => Direction::Rtl,
            _ => Direction::Ltr,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Direction;
    use crate::Locale;

    #[test]
    fn only_arabic_is_right_to_left() {
        assert_eq!(Locale::Ar.direction(), Direction::Rtl);
        let others = [
            Locale::En,
            Locale::De,
            Locale::Es,
            Locale::Fr,
            Locale::Pt,
            Locale::Ja,
            Locale::Ko,
            Locale::ZhHans,
            Locale::ZhHant,
        ];
        for locale in others {
            assert_eq!(locale.direction(), Direction::Ltr, "{}", locale.tag());
        }
    }

    #[test]
    fn attr_values_are_the_html_keywords() {
        assert_eq!(Direction::Ltr.attr(), "ltr");
        assert_eq!(Direction::Rtl.attr(), "rtl");
    }
}
