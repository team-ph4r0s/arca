//! Shared string table (`sharedStrings.xml`) and number formats (`styles.xml`).

use std::collections::BTreeMap;

use crate::numfmt::{self, Format};
use crate::xml::{Flow, Handler, Tag, XmlError, unescape};

// ---------------------------------------------------------------------------
// sharedStrings.xml
// ---------------------------------------------------------------------------

pub(super) struct SstHandler {
    pub(super) out: Vec<String>,
    cur: String,
    in_si: bool,
    in_t: bool,
    bytes: usize,
    max_bytes: usize,
    max_items: usize,
    max_one: usize,
    pub(super) truncated: bool,
}

impl SstHandler {
    pub(super) fn new(policy: &crate::PreviewPolicy) -> Self {
        Self {
            out: Vec::new(),
            cur: String::new(),
            in_si: false,
            in_t: false,
            bytes: 0,
            max_bytes: policy.max_chars.saturating_mul(4),
            max_items: policy.max_items,
            max_one: policy.max_cell_bytes,
            truncated: false,
        }
    }
}

impl Handler for SstHandler {
    fn start(&mut self, tag: &Tag<'_>, _empty: bool) -> Flow {
        match tag.local() {
            "si" => {
                self.in_si = true;
                self.cur.clear();
            }
            "t" if self.in_si => self.in_t = true,
            // Phonetic guides (furigana) duplicate the text.
            "rPh" => return Flow::SkipChildren,
            _ => {}
        }
        Flow::Continue
    }

    fn end(&mut self, local: &str) {
        match local {
            "t" => self.in_t = false,
            "si" => {
                self.in_si = false;
                if self.out.len() >= self.max_items || self.bytes >= self.max_bytes {
                    self.truncated = true;
                    // Keep indices aligned for the entries that fit.
                    return;
                }
                let s = std::mem::take(&mut self.cur);
                self.bytes = self.bytes.saturating_add(s.len());
                self.out.push(s);
            }
            _ => {}
        }
    }

    fn text(&mut self, raw: &str, cdata: bool) -> Result<(), XmlError> {
        if self.in_t && self.cur.len() < self.max_one {
            if cdata {
                self.cur.push_str(raw);
            } else {
                self.cur.push_str(&unescape(raw)?);
            }
        }
        Ok(())
    }

    fn done(&self) -> bool {
        self.truncated
    }
}

// ---------------------------------------------------------------------------
// styles.xml
// ---------------------------------------------------------------------------

#[derive(Default)]
pub(super) struct StylesHandler {
    pub(super) custom: BTreeMap<u32, String>,
    pub(super) xfs: Vec<u32>,
    in_xfs: bool,
}

impl Handler for StylesHandler {
    fn start(&mut self, tag: &Tag<'_>, _empty: bool) -> Flow {
        match tag.local() {
            "numFmt" => {
                if let (Some(id), Some(code)) = (
                    tag.attr("numFmtId").and_then(|v| v.parse::<u32>().ok()),
                    tag.attr("formatCode"),
                ) {
                    self.custom.insert(id, code.into_owned());
                }
            }
            "cellXfs" => self.in_xfs = true,
            "xf" if self.in_xfs => {
                self.xfs.push(tag.attr("numFmtId").and_then(|v| v.parse().ok()).unwrap_or(0));
            }
            _ => {}
        }
        Flow::Continue
    }

    fn end(&mut self, local: &str) {
        if local == "cellXfs" {
            self.in_xfs = false;
        }
    }

    fn text(&mut self, _raw: &str, _cdata: bool) -> Result<(), XmlError> {
        Ok(())
    }
}

/// Number formats by style index.
pub(super) struct Formats {
    custom: BTreeMap<u32, String>,
    xfs: Vec<u32>,
    cache: BTreeMap<u32, Format>,
}

impl Formats {
    pub(super) fn new() -> Self {
        Self { custom: BTreeMap::new(), xfs: Vec::new(), cache: BTreeMap::new() }
    }

    pub(super) fn load(&mut self, custom: BTreeMap<u32, String>, xfs: Vec<u32>) {
        self.custom = custom;
        self.xfs = xfs;
    }

    pub(super) fn for_style(&mut self, style_idx: usize) -> Option<&Format> {
        let id = self.xfs.get(style_idx).copied().unwrap_or(0);
        if id == 0 {
            return None;
        }
        if !self.cache.contains_key(&id) {
            let code = self.custom.get(&id).map(String::as_str).or_else(|| numfmt::builtin(id))?;
            self.cache.insert(id, numfmt::parse(code));
        }
        self.cache.get(&id)
    }
}
