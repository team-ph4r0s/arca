// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! `check-tokens`: validates the locked Arca v1.0.0 4-theme palette (`Light`, `Paper`, `Dark`,
//! `OLED`), WCAG 2.1 AA contrast (`>= 4.5:1`), Android/iOS hex parity, and (under `--strict`)
//! absence of legacy glass symbols (`GlassBackdrop`, `GlassPanel`).

use std::collections::BTreeMap;
use std::path::Path;

use crate::util::{is_word, parse_args, read_text, say, walk_files};

/// Opaque RGB colour as `[r, g, b]`.
pub type Rgb = [u8; 3];
/// Parsed themes mapped from theme identifier to token colours.
pub type ThemeMap = BTreeMap<ThemeId, BTreeMap<Token, Rgb>>;

/// Minimum WCAG 2.1 AA contrast ratio for normal text.
pub const MIN_AA_RATIO: f64 = 4.5;

const ANDROID_THEME: &str = "android/app/src/main/java/org/arca/viewer/ui/Theme.java";
const LIGHT_XML: &str = "android/app/src/main/res/values/colors.xml";
const NIGHT_XML: &str = "android/app/src/main/res/values-night/colors.xml";
const IOS_THEMES: &[&str] = &[
    "app/Sources/ArcaKit/UI/DesignSystem/Theme.swift",
    "ios/Arca/Sources/Theme.swift",
    "ios/Arca/Theme.swift",
];
const VERDICT_KEYS: &[&str] = &["arca_safe", "arca_warn", "arca_danger", "arca_unknown"];
const FORBIDDEN_SYMBOLS: &[&str] = &["GlassBackdrop", "GlassPanel"];

/// Canonical Arca v1.0.0 theme identifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ThemeId {
    /// Cool light theme.
    Light,
    /// Warm paper light theme.
    Paper,
    /// Neutral slate dark theme.
    Dark,
    /// True-black OLED dark theme.
    Oled,
}

impl ThemeId {
    /// All four locked themes in canonical order.
    pub const ALL: [Self; 4] = [Self::Light, Self::Paper, Self::Dark, Self::Oled];
    /// Display name matching the design specification.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Paper => "Paper",
            Self::Dark => "Dark",
            Self::Oled => "OLED",
        }
    }
    /// Whether the theme uses the dark verdict palette.
    #[must_use]
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::Oled)
    }
    fn from_word(w: &str) -> Option<Self> {
        match w.to_ascii_lowercase().as_str() {
            "light" => Some(Self::Light),
            "paper" => Some(Self::Paper),
            "dark" => Some(Self::Dark),
            "oled" => Some(Self::Oled),
            _ => None,
        }
    }
}

/// Canonical Arca v1.0.0 core colour tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Token {
    /// Window background.
    Bg,
    /// Primary elevated surface.
    Surface,
    /// Alternate subtle surface.
    SurfaceAlt,
    /// Hairline divider/border.
    Border,
    /// Primary body text.
    Text,
    /// Secondary caption/hint text.
    TextSecondary,
    /// Brand accent colour.
    Accent,
    /// Text drawn on `Accent`.
    AccentText,
}

impl Token {
    /// Canonical token key name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Bg => "bg",
            Self::Surface => "surface",
            Self::SurfaceAlt => "surfaceAlt",
            Self::Border => "border",
            Self::Text => "text",
            Self::TextSecondary => "textSecondary",
            Self::Accent => "accent",
            Self::AccentText => "accentText",
        }
    }
    fn from_key(key: &str) -> Option<Self> {
        let n: String = key
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match n.as_str() {
            "bg" | "background" | "arcabg" => Some(Self::Bg),
            "surface" | "arcasurface" => Some(Self::Surface),
            "surfacealt" | "arcasurfacevariant" => Some(Self::SurfaceAlt),
            "border" | "outline" | "arcaoutline" => Some(Self::Border),
            "text" | "onsurface" | "arcaonsurface" => Some(Self::Text),
            "textsecondary" | "secondarytext" | "onsurfacevariant" | "arcaonsurfacevariant" => {
                Some(Self::TextSecondary)
            }
            "accent" | "primary" | "arcaprimary" => Some(Self::Accent),
            "accenttext" | "onaccent" | "onprimary" | "arcaonprimary" => Some(Self::AccentText),
            _ => None,
        }
    }
}

fn canonical_row(theme: ThemeId) -> [(Token, Rgb); 8] {
    let hex = match theme {
        ThemeId::Light => {
            [0xF7F8F9, 0xFFFFFF, 0xEEF1F3, 0xDCE2E6, 0x11181C, 0x4C5962, 0x0B6B63, 0xFFFFFF]
        }
        ThemeId::Paper => {
            [0xF5F0E6, 0xFBF8F1, 0xEDE5D6, 0xDDD4C3, 0x1F1D1A, 0x575047, 0x0B5D56, 0xFFFFFF]
        }
        ThemeId::Dark => {
            [0x111518, 0x191F24, 0x222A30, 0x2D3740, 0xEDF2F4, 0x9BA8B2, 0x4FD1C5, 0x072624]
        }
        ThemeId::Oled => {
            [0x000000, 0x0E1215, 0x171D22, 0x242D35, 0xF1F5F7, 0x95A3AD, 0x4FD1C5, 0x062220]
        }
    };
    let [bg, sf, sa, bd, tx, ts, ac, at] = hex;
    let c = |h: u32| {
        let [_, r, g, b] = h.to_be_bytes();
        [r, g, b]
    };
    [
        (Token::Bg, c(bg)),
        (Token::Surface, c(sf)),
        (Token::SurfaceAlt, c(sa)),
        (Token::Border, c(bd)),
        (Token::Text, c(tx)),
        (Token::TextSecondary, c(ts)),
        (Token::Accent, c(ac)),
        (Token::AccentText, c(at)),
    ]
}

/// Parses `#RRGGBB`, `0xRRGGBB`, `#FFRRGGBB`, or `0xFFRRGGBB` into an opaque [`Rgb`].
#[must_use]
pub fn parse_hex_rgb(raw: &str) -> Option<Rgb> {
    let t = raw.trim();
    let d =
        t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).or_else(|| t.strip_prefix('#'))?;
    if !matches!(d.len(), 6 | 8) || !d.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let [a, r, g, b] = u32::from_str_radix(d, 16).ok()?.to_be_bytes();
    (d.len() == 6 || a == 0xFF).then_some([r, g, b])
}

fn srgb_lin(c: u8) -> f64 {
    let v = f64::from(c) / 255.0;
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// WCAG 2.1 contrast ratio between two opaque colours.
#[must_use]
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    let lum = |[r, g, b]: Rgb| 0.2126 * srgb_lin(r) + 0.7152 * srgb_lin(g) + 0.0722 * srgb_lin(b);
    let (la, lb) = (lum(a), lum(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn fmt_hex([r, g, b]: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn extract_hex(value: &str) -> Option<Rgb> {
    let bytes = value.as_bytes();
    for (i, &ch) in bytes.iter().enumerate() {
        let rest = value.get(i..).unwrap_or_default();
        let (prefix, skip) = match (ch, bytes.get(i + 1)) {
            (b'#', _) => ("#", 1),
            (b'0', Some(b'x' | b'X')) => ("0x", 2),
            _ => continue,
        };
        let d: String = rest.chars().skip(skip).take_while(char::is_ascii_hexdigit).collect();
        let end_ok =
            rest.get(skip + d.len()..).and_then(|s| s.chars().next()).is_none_or(|c| !is_word(c));
        if end_ok && matches!(d.len(), 6 | 8) {
            return parse_hex_rgb(&format!("{prefix}{d}"));
        }
    }
    None
}

fn strip_comment(line: &str) -> &str {
    line.split_once("//").map_or(line, |(code, _)| code)
}

fn first_word(s: &str) -> &str {
    s.trim().split(|c: char| !is_word(c)).next().unwrap_or_default()
}

fn parse_java_table(src: &str) -> Option<ThemeMap> {
    let (kb, _) = src.split_once("KEYS = {")?.1.split_once("};")?;
    let keys: Vec<Option<Token>> = kb.split('"').skip(1).step_by(2).map(Token::from_key).collect();
    let pt = src.split_once("PALETTES = {")?.1;
    let (pb, _) = pt.split_once("\n    };").or_else(|| pt.split_once("};"))?;
    let (mut out, mut theme, mut row) = (ThemeMap::new(), None, None::<Vec<Rgb>>);
    for line in pb.lines() {
        let t = line.trim();
        if let Some(c) = t.strip_prefix("//") {
            theme = ThemeId::from_word(first_word(c));
            continue;
        }
        if t.starts_with('{') {
            row = Some(Vec::new());
        }
        if let Some(r) = row.as_mut() {
            r.extend(strip_comment(t).split(',').filter_map(extract_hex));
            if t.contains('}') {
                if let (Some(id), Some(cols)) = (theme.take(), row.take()) {
                    let e = out.entry(id).or_default();
                    for (k, rgb) in keys.iter().zip(cols) {
                        if let Some(tok) = k {
                            e.insert(*tok, rgb);
                        }
                    }
                } else {
                    row = None;
                }
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

fn block_header(t: &str) -> Option<ThemeId> {
    if let Some(c) = t.strip_prefix("//") {
        let c = c.trim();
        let c = c.strip_prefix("Theme:").or_else(|| c.strip_prefix("theme:")).unwrap_or(c);
        return ThemeId::from_word(first_word(c));
    }
    if let Some(r) = t.strip_prefix("case ") {
        return ThemeId::from_word(first_word(r.trim().strip_prefix('.').unwrap_or(r)));
    }
    let is_decl =
        ["let ", "var ", "final ", "const "].iter().any(|k| t.contains(k)) && !t.contains("KEYS");
    if is_decl {
        let lhs = t.split('=').next().unwrap_or(t);
        return lhs
            .split(|c: char| !is_word(c))
            .rfind(|w| !w.is_empty())
            .and_then(ThemeId::from_word);
    }
    None
}

fn flat_prefixed(ident: &str) -> Option<(ThemeId, Token)> {
    let (pre, rest) = ident.split_once('_').or_else(|| {
        let lower = ident.to_ascii_lowercase();
        ThemeId::ALL.into_iter().find_map(|id| {
            let n = id.name().to_ascii_lowercase();
            lower
                .starts_with(&n)
                .then(|| Some((ident.get(..n.len())?, ident.get(n.len()..)?)))
                .flatten()
        })
    })?;
    Some((ThemeId::from_word(pre)?, Token::from_key(rest)?))
}

fn parse_named_blocks(src: &str) -> ThemeMap {
    let (mut out, mut current) = (ThemeMap::new(), None);
    for line in src.lines() {
        let t = line.trim();
        if let Some(id) = block_header(t) {
            current = Some(id);
        }
        let code = strip_comment(t);
        for seg in code.split([',', ';']) {
            if let Some((lhs, rhs)) = seg.split_once('=').or_else(|| seg.split_once(':'))
                && let Some(rgb) = extract_hex(rhs)
            {
                let ident =
                    lhs.split(|c: char| !is_word(c)).rfind(|w| !w.is_empty()).unwrap_or_default();
                if let Some((id, tok)) = flat_prefixed(ident) {
                    out.entry(id).or_default().insert(tok, rgb);
                } else if let (Some(id), Some(tok)) = (current, Token::from_key(ident)) {
                    out.entry(id).or_default().insert(tok, rgb);
                }
            }
        }
        if matches!(code, "}" | ");" | ")") {
            current = None;
        }
    }
    out
}

/// Extracts v1.0.0 4-theme token definitions from a Java or Swift theme source file.
#[must_use]
pub fn parse_theme_source(src: &str) -> ThemeMap {
    parse_java_table(src).unwrap_or_else(|| parse_named_blocks(src))
}

fn parse_xml_verdicts(xml: &str) -> Vec<(String, Rgb)> {
    xml.lines()
        .filter_map(|line| {
            let (name, tail) = line.trim().strip_prefix("<color name=\"")?.split_once("\">")?;
            let (val, _) = tail.split_once("</color>")?;
            VERDICT_KEYS
                .contains(&name)
                .then(|| parse_hex_rgb(val).map(|rgb| (name.to_owned(), rgb)))
                .flatten()
        })
        .collect()
}

fn check_pair(
    label: &str,
    id: ThemeId,
    fn_: &str,
    fg: Rgb,
    bn: &str,
    bg: Rgb,
    errs: &mut Vec<String>,
) {
    let r = contrast_ratio(fg, bg);
    if r < MIN_AA_RATIO {
        errs.push(format!(
            "{label}: {} {fn_} ({}) on {bn} ({}) is {r:.2}:1 (< {MIN_AA_RATIO:.1}:1)",
            id.name(),
            fmt_hex(fg),
            fmt_hex(bg)
        ));
    }
}

/// Checks WCAG 2.1 AA contrast (`>= 4.5:1`) for required core pairs in `map`.
pub fn check_contrast(label: &str, map: &ThemeMap, errs: &mut Vec<String>) {
    const PAIRS: &[(Token, Token)] = &[
        (Token::Text, Token::Bg),
        (Token::Text, Token::Surface),
        (Token::TextSecondary, Token::Bg),
        (Token::TextSecondary, Token::Surface),
        (Token::AccentText, Token::Accent),
    ];
    for id in ThemeId::ALL {
        let Some(tokens) = map.get(&id) else { continue };
        for &(f, b) in PAIRS {
            if let (Some(&fg), Some(&bg)) = (tokens.get(&f), tokens.get(&b)) {
                check_pair(label, id, f.name(), fg, b.name(), bg, errs);
            }
        }
    }
}

fn check_platform(
    label: &str,
    map: &ThemeMap,
    lvs: &[(String, Rgb)],
    dvs: &[(String, Rgb)],
    errs: &mut Vec<String>,
) {
    for id in ThemeId::ALL {
        let Some(tokens) = map.get(&id) else {
            errs.push(format!("{label}: missing theme {}", id.name()));
            continue;
        };
        for (tok, want) in canonical_row(id) {
            match tokens.get(&tok) {
                Some(&got) if got == want => {}
                Some(&got) => errs.push(format!(
                    "{label}: {}.{} mismatch: got {}, want {}",
                    id.name(),
                    tok.name(),
                    fmt_hex(got),
                    fmt_hex(want)
                )),
                None => errs.push(format!("{label}: missing token {}.{}", id.name(), tok.name())),
            }
        }
        let vs = if id.is_dark() { dvs } else { lvs };
        for (vn, vc) in vs {
            for bt in [Token::Bg, Token::Surface] {
                if let Some(&bg) = tokens.get(&bt) {
                    check_pair(label, id, vn, *vc, bt.name(), bg, errs);
                }
            }
        }
    }
    check_contrast(label, map, errs);
}

fn check_parity(android: &ThemeMap, ios: &ThemeMap, errs: &mut Vec<String>) {
    for id in ThemeId::ALL {
        for (tok, _) in canonical_row(id) {
            if let (Some(&a), Some(&i)) =
                (android.get(&id).and_then(|m| m.get(&tok)), ios.get(&id).and_then(|m| m.get(&tok)))
                && a != i
            {
                errs.push(format!(
                    "parity mismatch for {}.{}: android {} vs ios {}",
                    id.name(),
                    tok.name(),
                    fmt_hex(a),
                    fmt_hex(i)
                ));
            }
        }
    }
}

fn contains_word(line: &str, word: &str) -> bool {
    let mut rest = line;
    while let Some(at) = rest.find(word) {
        let before = rest.get(..at).and_then(|s| s.chars().next_back()).is_none_or(|c| !is_word(c));
        let after = rest.get(at + word.len()..).unwrap_or_default();
        if before && after.chars().next().is_none_or(|c| !is_word(c)) {
            return true;
        }
        rest = after;
    }
    false
}

fn check_forbidden_symbols(root: &Path, errs: &mut Vec<String>) -> Result<(), String> {
    for rel in ["android/app/src/main/java", "app"] {
        let dir = root.join(rel);
        if !dir.is_dir() {
            continue;
        }
        for path in walk_files(&dir)? {
            if !matches!(path.extension().and_then(|e| e.to_str()), Some("java" | "kt" | "swift")) {
                continue;
            }
            let disp =
                path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            for (idx, line) in read_text(&path)?.lines().enumerate() {
                for sym in FORBIDDEN_SYMBOLS {
                    if contains_word(line, sym) {
                        errs.push(format!("{disp}:{}: forbidden legacy symbol `{sym}`", idx + 1));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Validates a repository rooted at `root`. Returns notes on success, or all errors.
///
/// # Errors
/// Token, contrast, parity, missing-file, or strict-mode symbol failures.
pub fn check_repo(root: &Path, strict: bool) -> Result<Vec<String>, Vec<String>> {
    let (mut notes, mut errs) = (Vec::new(), Vec::new());
    let lvs = read_text(&root.join(LIGHT_XML)).map(|s| parse_xml_verdicts(&s)).unwrap_or_default();
    let dvs = read_text(&root.join(NIGHT_XML)).map(|s| parse_xml_verdicts(&s)).unwrap_or_default();
    let mut load = |label: &str,
                    path: Option<std::path::PathBuf>,
                    skip_empty: bool|
     -> Option<ThemeMap> {
        let Some(p) = path else {
            if strict {
                errs.push(format!("missing required {label} theme file"));
            } else {
                notes.push(format!("{label} theme file not found; skipping"));
            }
            return None;
        };
        let text = match read_text(&p) {
            Ok(t) => t,
            Err(e) => {
                errs.push(e);
                return None;
            }
        };
        let map = parse_theme_source(&text);
        if skip_empty && map.is_empty() && !strict {
            notes.push(format!("{label} Theme.swift not yet migrated to v1.0.0 tokens; skipping"));
            return None;
        }
        check_platform(label, &map, &lvs, &dvs, &mut errs);
        Some(map)
    };
    let ap = root.join(ANDROID_THEME);
    let a = load("android", ap.is_file().then_some(ap), false);
    let ip = IOS_THEMES.iter().map(|r| root.join(r)).find(|p| p.is_file());
    let i = load("ios", ip, true);
    if let (Some(a), Some(i)) = (a.as_ref(), i.as_ref()) {
        check_parity(a, i, &mut errs);
    }
    if strict && let Err(e) = check_forbidden_symbols(root, &mut errs) {
        errs.push(e);
    }
    if errs.is_empty() { Ok(notes) } else { Err(errs) }
}

/// Entry point: `check-tokens <repo-root> [--strict]`.
///
/// # Errors
/// Invalid arguments or any failed token, contrast, parity, or strict-mode check.
pub fn run(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args, &[], &["strict"])?;
    let (Some(root), true) = (parsed.pos.first(), parsed.pos.len() == 1) else {
        return Err("usage: check-tokens <repo-root> [--strict]".into());
    };
    match check_repo(Path::new(root), parsed.flag("strict")) {
        Ok(notes) => {
            for note in notes {
                say(&format!("check-tokens: {note}"));
            }
            say("check-tokens ok: v1.0.0 4-theme palette and WCAG 2.1 AA contrast verified");
            Ok(())
        }
        Err(errs) => Err(format!("token check failed:\n  - {}", errs.join("\n  - "))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    const JAVA_OK: &str = "class Theme {\nprivate static final String[] KEYS = {\"arca_bg\",\"arca_surface\",\"arca_surface_variant\",\"arca_outline\",\"arca_on_surface\",\"arca_on_surface_variant\",\"arca_primary\",\"arca_on_primary\"};\nprivate static final int[][] PALETTES = {\n// Light\n{0xFFF7F8F9,0xFFFFFFFF,0xFFEEF1F3,0xFFDCE2E6,0xFF11181C,0xFF4C5962,0xFF0B6B63,0xFFFFFFFF},\n// Paper\n{0xFFF5F0E6,0xFFFBF8F1,0xFFEDE5D6,0xFFDDD4C3,0xFF1F1D1A,0xFF575047,0xFF0B5D56,0xFFFFFFFF},\n// Dark\n{0xFF111518,0xFF191F24,0xFF222A30,0xFF2D3740,0xFFEDF2F4,0xFF9BA8B2,0xFF4FD1C5,0xFF072624},\n// OLED\n{0xFF000000,0xFF0E1215,0xFF171D22,0xFF242D35,0xFFF1F5F7,0xFF95A3AD,0xFF4FD1C5,0xFF062220},\n};\n}\n";
    const SWIFT_OK: &str = "struct ArcaTheme {\nstatic let light = P(\nbg: 0xF7F8F9, surface: 0xFFFFFF, surfaceAlt: 0xEEF1F3, border: 0xDCE2E6, text: 0x11181C, textSecondary: 0x4C5962, accent: 0x0B6B63, accentText: 0xFFFFFF\n)\nstatic let paper = P(\nbg: 0xF5F0E6, surface: 0xFBF8F1, surfaceAlt: 0xEDE5D6, border: 0xDDD4C3, text: 0x1F1D1A, textSecondary: 0x575047, accent: 0x0B5D56, accentText: 0xFFFFFF\n)\nstatic let dark = P(\nbg: 0x111518, surface: 0x191F24, surfaceAlt: 0x222A30, border: 0x2D3740, text: 0xEDF2F4, textSecondary: 0x9BA8B2, accent: 0x4FD1C5, accentText: 0x072624\n)\nstatic let oled = P(\nbg: 0x000000, surface: 0x0E1215, surfaceAlt: 0x171D22, border: 0x242D35, text: 0xF1F5F7, textSecondary: 0x95A3AD, accent: 0x4FD1C5, accentText: 0x062220\n)\n}\n";
    const L_XML: &str = "<color name=\"arca_safe\">#14672F</color>\n<color name=\"arca_warn\">#7A4F00</color>\n<color name=\"arca_danger\">#A8201A</color>\n<color name=\"arca_unknown\">#364F6B</color>\n";
    const N_XML: &str = "<color name=\"arca_safe\">#6FDA94</color>\n<color name=\"arca_warn\">#FFC857</color>\n<color name=\"arca_danger\">#FF9188</color>\n<color name=\"arca_unknown\">#A5BFDD</color>\n";

    #[test]
    fn canonical_four_theme_fixture_passes() {
        let d = TempDir::new("tokens-ok");
        d.write(ANDROID_THEME, JAVA_OK);
        d.write(LIGHT_XML, L_XML);
        d.write(NIGHT_XML, N_XML);
        d.write("ios/Arca/Sources/Theme.swift", SWIFT_OK);
        assert!(check_repo(&d.0, true).is_ok());
        assert!((contrast_ratio([0, 0, 0], [255, 255, 255]) - 21.0).abs() < 0.01);
    }

    #[test]
    fn low_contrast_pair_fails() {
        let mut map = parse_theme_source(JAVA_OK);
        map.entry(ThemeId::Light).or_default().insert(Token::TextSecondary, [0xAA, 0xAA, 0xAA]);
        let mut errs = Vec::new();
        check_contrast("test", &map, &mut errs);
        assert!(errs.iter().any(|e| e.contains("Light textSecondary") && e.contains("bg")));
    }

    #[test]
    fn android_ios_mismatch_fails() {
        let d = TempDir::new("tokens-mismatch");
        d.write(ANDROID_THEME, JAVA_OK);
        d.write("ios/Arca/Theme.swift", &SWIFT_OK.replace("0x0B6B63", "0x0B6B64"));
        let res = check_repo(&d.0, false);
        assert!(
            matches!(res, Err(ref e) if e.iter().any(|m| m.contains("parity mismatch for Light.accent")))
        );
    }

    #[test]
    fn strict_detects_glass_backdrop() {
        let d = TempDir::new("tokens-glass");
        d.write(ANDROID_THEME, JAVA_OK);
        d.write("ios/Arca/Sources/Theme.swift", SWIFT_OK);
        d.write(
            "android/app/src/main/java/org/arca/viewer/ui/GlassBackdrop.java",
            "class GlassBackdrop {}\n",
        );
        assert!(check_repo(&d.0, false).is_ok());
        let res = check_repo(&d.0, true);
        assert!(matches!(res, Err(ref e) if e.iter().any(|m| m.contains("GlassBackdrop"))));
    }

    #[test]
    fn strict_detects_glass_panel_in_app_swift() {
        let d = TempDir::new("tokens-glass-swift");
        d.write(ANDROID_THEME, JAVA_OK);
        d.write("app/Sources/ArcaKit/UI/DesignSystem/Theme.swift", SWIFT_OK);
        d.write("app/Sources/ArcaKit/UI/LegacyPanel.swift", "struct GlassPanel {}\n");
        assert!(check_repo(&d.0, false).is_ok());
        let res = check_repo(&d.0, true);
        assert!(matches!(res, Err(ref e) if e.iter().any(|m| m.contains("GlassPanel"))));
    }

    #[test]
    fn unmigrated_ios_skips_unless_strict() {
        let d = TempDir::new("tokens-ios-skip");
        d.write(ANDROID_THEME, JAVA_OK);
        d.write("ios/Arca/Sources/Theme.swift", "struct LegacyTheme {}\n");
        assert!(
            matches!(check_repo(&d.0, false), Ok(ref n) if n.iter().any(|m| m.contains("skipping")))
        );
        assert!(check_repo(&d.0, true).is_err());
    }
}
