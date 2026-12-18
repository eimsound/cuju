//! Font names and configuration syntaxes of Qt, GTK, KDE and Hyprland.

/// Whether `family` stands for "the default font" rather than naming one.
pub(super) fn is_generic_family(family: &str) -> bool {
    [
        "",
        "monospace",
        "mono",
        "sans",
        "sans serif",
        "sans-serif",
        "serif",
        "system-ui",
        "ui-sans-serif",
        "ui-monospace",
    ]
    .iter()
    .any(|generic| family.trim().eq_ignore_ascii_case(generic))
}

/// Family of a Qt font string such as `Hack,10,-1,5,50,0,0,0,0,0`.
pub(super) fn qt_family(font: &str) -> Option<String> {
    let family = font.split(',').next()?;
    let family = family.split(" [").next()?.trim();
    // `@Variant(...)` is a serialized QFont.
    (!family.is_empty() && !family.starts_with('@')).then(|| family.to_owned())
}

/// Family of a Pango font description such as `JetBrains Mono Medium 11` or `Noto Sans,  10`.
pub fn pango_family(description: &str) -> Option<String> {
    if let Some((family, _)) = description.split_once(',') {
        let family = family.trim();
        return (!family.is_empty()).then(|| family.to_owned());
    }
    let mut words: Vec<&str> = description
        .split_whitespace()
        .take_while(|word| !word.starts_with(['@', '#']))
        .collect();
    if words.len() > 1 && words.last().is_some_and(|word| is_font_size(word)) {
        words.pop();
    }
    drop_style_words(&mut words);
    (!words.is_empty()).then(|| words.join(" "))
}

/// The family left once the first half of a two-word style is taken off, as in `Inter Semi Bold`.
///
/// The name alone does not tell whether `Inter Semi` is a family, so it has to be tried first.
pub(super) fn without_style_prefix(family: &str) -> Option<String> {
    let mut words: Vec<&str> = family.split_whitespace().collect();
    let prefix = words.pop()?.to_ascii_lowercase();
    if words.is_empty() || !STYLE_PREFIXES.contains(&prefix.as_str()) {
        return None;
    }
    drop_style_words(&mut words);
    Some(words.join(" "))
}

fn drop_style_words(words: &mut Vec<&str>) {
    while words.len() > 1 && words.last().is_some_and(|word| is_style_word(word)) {
        words.pop();
    }
}

const STYLE_PREFIXES: [&str; 4] = ["semi", "demi", "extra", "ultra"];

fn is_font_size(word: &str) -> bool {
    word.strip_suffix("px").unwrap_or(word).parse::<f32>().is_ok()
}

/// Whether Pango reads `word` as a style, weight or width instead of part of the family.
fn is_style_word(word: &str) -> bool {
    let word = word.replace('-', "").to_ascii_lowercase();
    if matches!(
        word.as_str(),
        "normal" | "regular" | "book" | "medium" | "roman" | "italic" | "oblique"
    ) {
        return true;
    }
    let base = STYLE_PREFIXES
        .iter()
        .find_map(|prefix| word.strip_prefix(prefix))
        .unwrap_or(&word);
    matches!(
        base,
        "thin" | "light" | "bold" | "heavy" | "black" | "condensed" | "expanded"
    )
}

/// Last value of `key` in an INI file's `[section]`, without quotes.
pub(super) fn ini_value<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let header = format!("[{section}]");
    let mut in_section = false;
    let mut found = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_section = line == header;
        } else if in_section
            && let Some((name, value)) = line.split_once('=')
            // KConfig appends flags to the key, as in `font[$i]=`.
            && name.split('[').next().is_some_and(|name| name.trim() == key)
        {
            found = Some(value.trim().trim_matches('"'));
        }
    }
    found
}

/// Last value of `key` in a Hyprland configuration file; `a:b` names `b` inside `a { ... }`.
pub(super) fn hypr_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut scope: Vec<&str> = Vec::new();
    let mut found = None;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if let Some(category) = line.strip_suffix('{') {
            scope.push(category.trim());
        } else if line == "}" {
            scope.pop();
        } else if let Some((name, value)) = line.split_once('=') {
            scope.push(name.trim());
            if scope.join(":") == key {
                found = Some(value.trim());
            }
            scope.pop();
        }
    }
    found
}
