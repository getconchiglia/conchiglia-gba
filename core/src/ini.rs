//! Reads the settings, which have the form of those of nds-bootstrap: `NAME = value`.

/// The value with this name, without the spaces around it. Later ones win.
pub fn get<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let lines = text.lines().filter_map(|line| line.split_once('='));
    let values = lines.filter(|(key, _)| key.trim().eq_ignore_ascii_case(name));
    values
        .map(|(_, value)| value.trim())
        .next_back()
        .filter(|value| !value.is_empty())
}

/// What follows the name of the card, such as `sd:` or `fat:`.
pub fn on_card(path: &str) -> &str {
    path.split_once(':').map_or(path, |(_, rest)| rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_settings() {
        let text = "[CONCHIGLIA-GBA]\r\nGBA_PATH = sd:/a = b.gba \r\nsav_path=x\n; C = 1\nD =\nD";
        assert_eq!(get(text, "GBA_PATH"), Some("sd:/a = b.gba"));
        assert_eq!(get(text, "SAV_PATH"), Some("x"));
        assert_eq!(get(text, "D"), None);
        assert_eq!(get(text, "C"), None);
        assert_eq!(get("A = 1\nA = 2", "A"), Some("2"));
        assert_eq!(on_card("sd:/a:b"), "/a:b");
        assert_eq!(on_card("/a"), "/a");
    }
}
