#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GameMode {
    Ranked,
    Pubs,
    Mixtape,
    Ltm,
    #[default]
    Unknown,
}

impl GameMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ranked => "ranked",
            Self::Pubs => "pubs",
            Self::Mixtape => "mixtape",
            Self::Ltm => "ltm",
            Self::Unknown => "unknown",
        }
    }

    pub fn is_ranked(self) -> bool {
        self == Self::Ranked
    }

    pub fn is_explicitly_non_ranked(self) -> bool {
        matches!(self, Self::Pubs | Self::Mixtape | Self::Ltm)
    }

    pub fn with_ranked_evidence(self, ranked: bool) -> Self {
        if ranked && !self.is_explicitly_non_ranked() {
            Self::Ranked
        } else {
            self
        }
    }
}

pub fn parse_summary_game_mode(text: &str) -> GameMode {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if compact == "排位" {
        GameMode::Ranked
    } else {
        parse_game_mode(text)
    }
}

pub fn parse_game_mode(text: &str) -> GameMode {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let english: String = text
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    let has = |names: &[&str]| names.iter().any(|name| compact.contains(name));
    let has_en = |names: &[&str]| names.iter().any(|name| english.contains(name));
    if has(&["排位赛", "排位賽"]) || has_en(&["ranked"]) {
        GameMode::Ranked
    } else if has(&["三人组", "三人組", "双人组", "雙人組", "普通匹配"])
        || has_en(&["pubs", "trios", "duos", "battle royale", "battleroyale"])
    {
        GameMode::Pubs
    } else if has(&[
        "团队死斗",
        "團隊死鬥",
        "控制",
        "子弹时间",
        "子彈時間",
        "混战",
        "混戰",
    ]) || has_en(&["teamdeathmatch", "tdm", "control", "gunrun", "mixtape"])
    {
        GameMode::Mixtape
    } else if has(&["外卡", "限时", "限時"]) || has_en(&["wildcard", "ltm"]) {
        GameMode::Ltm
    } else {
        GameMode::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_all_supported_mode_labels() {
        for (text, expected) in [
            ("排位赛", GameMode::Ranked),
            ("RANKED", GameMode::Ranked),
            ("三人组", GameMode::Pubs),
            ("Duos", GameMode::Pubs),
            ("Battle Royale Trios", GameMode::Pubs),
            ("团队死斗", GameMode::Mixtape),
            ("TDM", GameMode::Mixtape),
            ("Control", GameMode::Mixtape),
            ("Gun Run", GameMode::Mixtape),
            ("Mixtape", GameMode::Mixtape),
            ("外卡", GameMode::Ltm),
            ("Wildcard", GameMode::Ltm),
            ("LTM", GameMode::Ltm),
            ("未知", GameMode::Unknown),
        ] {
            assert_eq!(parse_game_mode(text), expected, "{text}");
        }
    }

    #[test]
    fn summary_header_accepts_the_real_2026_ranked_label_only_in_context() {
        assert_eq!(parse_summary_game_mode("排位"), GameMode::Ranked);
        assert_eq!(
            parse_summary_game_mode("正在匹配排位赛联盟"),
            GameMode::Ranked
        );
        assert_eq!(parse_summary_game_mode("普通匹配"), GameMode::Pubs);
        assert_eq!(parse_game_mode("排位"), GameMode::Unknown);
    }

    #[test]
    fn ranked_evidence_always_wins_over_a_non_ranked_label() {
        assert_eq!(GameMode::Pubs.with_ranked_evidence(true), GameMode::Pubs);
        assert_eq!(
            GameMode::Ranked.with_ranked_evidence(false),
            GameMode::Ranked
        );
    }
}
