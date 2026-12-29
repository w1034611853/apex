#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Simplified,
    Traditional,
    English,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Major {
    pub base: i64,
    simplified: &'static str,
    traditional: &'static str,
    english: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Division {
    pub tier: &'static str,
    pub division: u8,
    pub start_rp: i64,
    pub span_rp: i64,
}

const MAJORS: &[Major] = &[
    Major {
        base: 0,
        simplified: "菜鸟",
        traditional: "菜鳥",
        english: "Rookie",
    },
    Major {
        base: 1000,
        simplified: "青铜",
        traditional: "青銅",
        english: "Bronze",
    },
    Major {
        base: 3000,
        simplified: "白银",
        traditional: "白銀",
        english: "Silver",
    },
    Major {
        base: 5250,
        simplified: "黄金",
        traditional: "黃金",
        english: "Gold",
    },
    Major {
        base: 8250,
        simplified: "白金",
        traditional: "鉑金",
        english: "Platinum",
    },
    Major {
        base: 11750,
        simplified: "钻石",
        traditional: "鑽石",
        english: "Diamond",
    },
    Major {
        base: 15750,
        simplified: "大师",
        traditional: "大師",
        english: "Master",
    },
];

pub const DIVISIONS: &[Division] = &[
    Division { tier: "Rookie", division: 4, start_rp: 0, span_rp: 250 },
    Division { tier: "Rookie", division: 3, start_rp: 250, span_rp: 250 },
    Division { tier: "Rookie", division: 2, start_rp: 500, span_rp: 250 },
    Division { tier: "Rookie", division: 1, start_rp: 750, span_rp: 250 },
    Division {
        tier: "Bronze",
        division: 4,
        start_rp: 1000,
        span_rp: 500,
    },
    Division {
        tier: "Bronze",
        division: 3,
        start_rp: 1500,
        span_rp: 500,
    },
    Division {
        tier: "Bronze",
        division: 2,
        start_rp: 2000,
        span_rp: 500,
    },
    Division {
        tier: "Bronze",
        division: 1,
        start_rp: 2500,
        span_rp: 500,
    },
    Division {
        tier: "Silver",
        division: 4,
        start_rp: 3000,
        span_rp: 500,
    },
    Division {
        tier: "Silver",
        division: 3,
        start_rp: 3500,
        span_rp: 500,
    },
    Division {
        tier: "Silver",
        division: 2,
        start_rp: 4000,
        span_rp: 500,
    },
    Division {
        tier: "Silver",
        division: 1,
        start_rp: 4500,
        span_rp: 750,
    },
    Division {
        tier: "Gold",
        division: 4,
        start_rp: 5250,
        span_rp: 750,
    },
    Division {
        tier: "Gold",
        division: 3,
        start_rp: 6000,
        span_rp: 750,
    },
    Division {
        tier: "Gold",
        division: 2,
        start_rp: 6750,
        span_rp: 750,
    },
    Division {
        tier: "Gold",
        division: 1,
        start_rp: 7500,
        span_rp: 750,
    },
    Division {
        tier: "Platinum",
        division: 4,
        start_rp: 8250,
        span_rp: 750,
    },
    Division {
        tier: "Platinum",
        division: 3,
        start_rp: 9000,
        span_rp: 750,
    },
    Division {
        tier: "Platinum",
        division: 2,
        start_rp: 9750,
        span_rp: 1000,
    },
    Division {
        tier: "Platinum",
        division: 1,
        start_rp: 10750,
        span_rp: 1000,
    },
    Division {
        tier: "Diamond",
        division: 4,
        start_rp: 11750,
        span_rp: 1000,
    },
    Division {
        tier: "Diamond",
        division: 3,
        start_rp: 12750,
        span_rp: 1000,
    },
    Division {
        tier: "Diamond",
        division: 2,
        start_rp: 13750,
        span_rp: 1000,
    },
    Division {
        tier: "Diamond",
        division: 1,
        start_rp: 14750,
        span_rp: 1000,
    },
];

pub fn major(tier: &str) -> Option<Major> {
    let normalized = tier.trim().to_ascii_lowercase();
    MAJORS.iter().copied().find(|major| {
        [
            major.simplified,
            major.traditional,
            major.english,
            if major.base == 15750 { "猎杀" } else { "" },
            if major.base == 15750 { "獵殺" } else { "" },
            if major.base == 15750 { "predator" } else { "" },
            if major.base == 8250 { "铂金" } else { "" },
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

fn definition(tier: &str) -> Option<&'static Division> {
    let current = major(tier)?;
    let division = division(tier)?;
    DIVISIONS.iter().find(|item| {
        item.division == division && major(item.tier).is_some_and(|m| m.base == current.base)
    })
}

pub fn division_floor(tier: &str) -> Option<i64> {
    definition(tier).map(|division| division.start_rp)
}

pub fn division_span(tier: &str) -> Option<i64> {
    definition(tier).map(|division| division.span_rp)
}

pub fn bounds(tier: &str) -> Option<(i64, i64)> {
    let major = major(tier)?;
    match major.base {
        0 if division(tier).is_none() => Some((0, 999)),
        15750 => Some((15750, 999_999)),
        _ => {
            let division = definition(tier)?;
            Some((division.start_rp, division.start_rp + division.span_rp - 1))
        }
    }
}

pub fn contains(tier: &str, points: i64) -> bool {
    let Some(major) = major(tier) else {
        return false;
    };
    if division(tier).is_some() || matches!(major.base, 0 | 15750) {
        return bounds(tier).is_some_and(|(low, high)| (low..=high).contains(&points));
    }
    let high = MAJORS
        .iter()
        .find(|item| item.base > major.base)
        .map_or(999_999, |item| item.base - 1);
    (major.base..=high).contains(&points)
}

pub fn tier_for_points(points: i64, language: Language) -> Option<String> {
    if !(0..=999_999).contains(&points) {
        return None;
    }
    let current = MAJORS.iter().rev().find(|major| points >= major.base)?;
    let name = match language {
        Language::Simplified => current.simplified,
        Language::Traditional => current.traditional,
        Language::English => current.english,
    };
    if current.base == 15750 {
        return Some(name.into());
    }
    let division = DIVISIONS.iter().find(|division| {
        major(division.tier).is_some_and(|m| m.base == current.base)
            && (division.start_rp..division.start_rp + division.span_rp).contains(&points)
    })?;
    let suffix = match division.division {
        4 => "IV",
        3 => "III",
        2 => "II",
        1 => "I",
        _ => return None,
    };
    Some(format!("{name} {suffix}"))
}

pub fn reconcile_badge_with_anchor(
    anchor_points: i64,
    rp_delta: Option<i64>,
    badge_tier: &str,
    language: Language,
) -> Option<(String, Option<i64>)> {
    let (low, high) = bounds(badge_tier)?;
    if let Some(delta) = rp_delta.filter(|delta| (-200..=600).contains(delta)) {
        let points = anchor_points.checked_add(delta)?;
        let tier = tier_for_points(points, language)?;
        return Some((tier, Some(points)));
    }
    let reachable = (anchor_points - 100)..=(anchor_points + 500);
    if low <= *reachable.end() && high >= *reachable.start() {
        return Some((badge_tier.into(), None));
    }
    Some((tier_for_points(anchor_points, language)?, None))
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
    fn every_division_round_trips_across_both_boundaries() {
        let mut previous_end = None;
        for division in DIVISIONS {
            if let Some(end) = previous_end {
                assert_eq!(division.start_rp, end + 1, "{}", division.tier);
            }
            previous_end = Some(division.start_rp + division.span_rp - 1);
            for language in [
                Language::Simplified,
                Language::Traditional,
                Language::English,
            ] {
                let name = match language {
                    Language::Simplified => major(division.tier).unwrap().simplified,
                    Language::Traditional => major(division.tier).unwrap().traditional,
                    Language::English => major(division.tier).unwrap().english,
                };
                let tier = format!(
                    "{name} {}",
                    ["", "I", "II", "III", "IV"][division.division as usize]
                );
                let low = division.start_rp;
                let high = low + division.span_rp - 1;
                assert_eq!(bounds(&tier), Some((low, high)));
                assert_eq!(division_floor(&tier), Some(low));
                assert_eq!(division_span(&tier), Some(division.span_rp));
                for points in [low - 1, low, high, high + 1] {
                    assert_eq!(contains(&tier, points), (low..=high).contains(&points));
                    if let Some(inferred) = tier_for_points(points, language) {
                        assert!(contains(&inferred, points));
                        if (low..=high).contains(&points) {
                            assert_eq!(inferred, tier);
                        } else {
                            assert_ne!(inferred, tier);
                        }
                    }
                }
            }
        }
        assert_eq!(previous_end, Some(15749));
        assert_eq!(bounds("Master"), Some((15750, 999_999)));
        assert_eq!(
            tier_for_points(15749, Language::English).as_deref(),
            Some("Diamond I")
        );
        assert_eq!(
            tier_for_points(15750, Language::English).as_deref(),
            Some("Master")
        );
        assert_eq!(
            tier_for_points(15751, Language::English).as_deref(),
            Some("Master")
        );
    }

    #[test]
    fn key_2026_non_uniform_boundaries_are_explicit() {
        for (tier, low, high) in [
            ("菜鸟", 0, 999),
            ("Silver I", 4500, 5249),
            ("Platinum II", 9750, 10749),
            ("Platinum I", 10750, 11749),
            ("Diamond IV", 11750, 12749),
            ("Diamond III", 12750, 13749),
            ("Master", 15750, 999_999),
        ] {
            assert_eq!(bounds(tier), Some((low, high)));
            assert!(!contains(tier, low - 1));
            assert!(contains(tier, low));
            assert!(contains(tier, high));
            assert!(!contains(tier, high + 1));
        }
    }

    #[test]
    fn badge_continuity_rejects_jumps_but_allows_a_real_demotion() {
        for (badge, delta) in [
            ("白金 II", -48),
            ("白金 II", -30),
            ("白金 II", -4),
            ("黄金 I", -48),
        ] {
            assert_eq!(
                reconcile_badge_with_anchor(8500, Some(delta), badge, Language::Simplified),
                Some(("白金 IV".into(), Some(8500 + delta)))
            );
        }
        assert_eq!(
            reconcile_badge_with_anchor(8500, None, "白金 II", Language::Simplified),
            Some(("白金 IV".into(), None))
        );
        assert_eq!(
            reconcile_badge_with_anchor(8500, None, "黄金 I", Language::Simplified),
            Some(("白金 IV".into(), None))
        );
        assert_eq!(
            reconcile_badge_with_anchor(8260, Some(-48), "白金 II", Language::Simplified),
            Some(("黄金 I".into(), Some(8212)))
        );
    }

    #[test]
    fn totals_override_a_stale_division() {
        for points in [11750, 12310, 12749] {
            assert_eq!(
                tier_for_points(points, Language::Simplified).as_deref(),
                Some("钻石 IV")
            );
            assert!(!contains("钻石 III", points));
            assert!(contains("钻石 IV", points));
        }
        assert_eq!(
            tier_for_points(12750, Language::Simplified).as_deref(),
            Some("钻石 III")
        );
        assert_eq!(
            tier_for_points(6179, Language::Simplified).as_deref(),
            Some("黄金 III")
        );
    }
}
