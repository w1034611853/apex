#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Simplified,
    Traditional,
    English,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Major {
    pub base: i64,
    pub division_span: i64,
    simplified: &'static str,
    traditional: &'static str,
    english: &'static str,
}

const MAJORS: &[Major] = &[
    Major {
        base: 0,
        division_span: 1000,
        simplified: "菜鸟",
        traditional: "菜鳥",
        english: "Rookie",
    },
    Major {
        base: 1000,
        division_span: 500,
        simplified: "青铜",
        traditional: "青銅",
        english: "Bronze",
    },
    Major {
        base: 3000,
        division_span: 500,
        simplified: "白银",
        traditional: "白銀",
        english: "Silver",
    },
    Major {
        base: 5000,
        division_span: 750,
        simplified: "黄金",
        traditional: "黃金",
        english: "Gold",
    },
    Major {
        base: 8000,
        division_span: 750,
        simplified: "白金",
        traditional: "鉑金",
        english: "Platinum",
    },
    Major {
        base: 11000,
        division_span: 1000,
        simplified: "钻石",
        traditional: "鑽石",
        english: "Diamond",
    },
    Major {
        base: 15000,
        division_span: 0,
        simplified: "大师",
        traditional: "大師",
        english: "Master",
    },
];

pub fn major(tier: &str) -> Option<Major> {
    let normalized = tier.trim().to_ascii_lowercase();
    MAJORS.iter().copied().find(|major| {
        [
            major.simplified,
            major.traditional,
            major.english,
            if major.base == 15000 { "猎杀" } else { "" },
            if major.base == 15000 { "獵殺" } else { "" },
            if major.base == 15000 { "predator" } else { "" },
            if major.base == 8000 { "铂金" } else { "" },
        ]
        .into_iter()
        .any(|name| !name.is_empty() && normalized.contains(&name.to_ascii_lowercase()))
    })
}

pub fn major_floor(tier: &str) -> Option<i64> {
    major(tier).map(|major| major.base)
}

pub fn division(tier: &str) -> Option<u8> {
    let tier = tier.trim();
    for (suffix, division) in [
        (" IV", 4),
        ("Ⅳ", 4),
        ("IV", 4),
        (" 4", 4),
        (" III", 3),
        ("Ⅲ", 3),
        ("III", 3),
        (" 3", 3),
        (" II", 2),
        ("Ⅱ", 2),
        ("II", 2),
        (" 2", 2),
        (" I", 1),
        ("Ⅰ", 1),
        ("I", 1),
        (" 1", 1),
    ] {
        if tier.len() > suffix.len()
            && tier
                .get(tier.len() - suffix.len()..)
                .is_some_and(|end| end.eq_ignore_ascii_case(suffix))
        {
            return Some(division);
        }
    }
    None
}

pub fn division_floor(tier: &str) -> Option<i64> {
    let major = major(tier)?;
    if major.base > 0 && major.base < 15000 {
        Some(major.base + i64::from(4 - division(tier)?) * major.division_span)
    } else {
        None
    }
}

pub fn bounds(tier: &str) -> Option<(i64, i64)> {
    let major = major(tier)?;
    match major.base {
        0 => Some((0, 999)),
        15000 => Some((15000, 999_999)),
        _ => {
            let minimum = division_floor(tier)?;
            Some((minimum, minimum + major.division_span - 1))
        }
    }
}

pub fn contains(tier: &str, points: i64) -> bool {
    let Some(major) = major(tier) else {
        return false;
    };
    if division(tier).is_some() || matches!(major.base, 0 | 15000) {
        return bounds(tier).is_some_and(|(low, high)| (low..=high).contains(&points));
    }
    let high = if major.base == 15000 {
        999_999
    } else {
        major.base + major.division_span * 4 - 1
    };
    (major.base..=high).contains(&points)
}

pub fn tier_for_points(points: i64, language: Language) -> Option<String> {
    let major = MAJORS.iter().rev().find(|major| points >= major.base)?;
    if points > 999_999 {
        return None;
    }
    let name = match language {
        Language::Simplified => major.simplified,
        Language::Traditional => major.traditional,
        Language::English => major.english,
    };
    if matches!(major.base, 0 | 15000) {
        return Some(name.into());
    }
    let division = 4 - (points - major.base) / major.division_span;
    let suffix = match division {
        4 => "IV",
        3 => "III",
        2 => "II",
        1 => "I",
        _ => return None,
    };
    Some(format!("{name} {suffix}"))
}

pub fn language_of(tier: &str) -> Language {
    if tier.is_ascii() {
        Language::English
    } else if tier.chars().any(|c| "鳥銅黃鉑鑽師殺".contains(c)) {
        Language::Traditional
    } else {
        Language::Simplified
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_2026_division_boundaries_match_the_game() {
        for &(base, span, simplified, english) in &[
            (1000, 500, "青铜", "Bronze"),
            (3000, 500, "白银", "Silver"),
            (5000, 750, "黄金", "Gold"),
            (8000, 750, "白金", "Platinum"),
            (11000, 1000, "钻石", "Diamond"),
        ] {
            for (index, suffix) in ["IV", "III", "II", "I"].into_iter().enumerate() {
                let low = base + index as i64 * span;
                for (language, name) in [
                    (Language::Simplified, simplified),
                    (Language::English, english),
                ] {
                    let tier = format!("{name} {suffix}");
                    assert_eq!(bounds(&tier), Some((low, low + span - 1)));
                    assert!(contains(&tier, low));
                    assert!(contains(&tier, low + span - 1));
                    assert!(!contains(&tier, low - 1));
                    assert!(!contains(&tier, low + span));
                    assert_eq!(tier_for_points(low, language).as_deref(), Some(&*tier));
                    assert_eq!(
                        tier_for_points(low + span - 1, language).as_deref(),
                        Some(&*tier)
                    );
                }
            }
        }
        assert_eq!(bounds("菜鸟"), Some((0, 999)));
        assert_eq!(bounds("Master"), Some((15000, 999_999)));
    }

    #[test]
    fn diamond_totals_cannot_be_overridden_by_a_stale_division() {
        for points in [11393, 11792, 11999] {
            assert_eq!(
                tier_for_points(points, Language::Simplified).as_deref(),
                Some("钻石 IV")
            );
            assert!(!contains("钻石 III", points));
            assert!(contains("钻石 IV", points));
        }
        assert_eq!(
            tier_for_points(12000, Language::Simplified).as_deref(),
            Some("钻石 III")
        );
        assert_eq!(
            tier_for_points(6179, Language::Simplified).as_deref(),
            Some("黄金 III")
        );
    }
}
