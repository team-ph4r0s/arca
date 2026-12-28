// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! `check-screenshots`: verifies captured PNG screenshots are valid, within an optional file-size
//! cap, meet minimum dimensions, and are not blank or uniformly solid (catching `FLAG_SECURE`
//! black captures and crashed white frames).

use std::ffi::OsStr;
use std::path::Path;

use arca_image::{ImageFormat, Limits, decode, flag};

use crate::util::{parse_args, read_file, say, walk_files};

/// Default minimum screenshot width in pixels.
pub const DEFAULT_MIN_WIDTH: u32 = 320;
/// Default minimum screenshot height in pixels.
pub const DEFAULT_MIN_HEIGHT: u32 = 480;
/// Target samples per axis when computing luminance variance.
const GRID_SAMPLES_PER_AXIS: usize = 64;
/// Minimum RGB luminance variance on the `[0, 255]` scale (std dev >= 2.0).
const MIN_LUMA_VARIANCE: f64 = 4.0;
/// Bytes per KiB for `--max-kb`.
const BYTES_PER_KB: u64 = 1024;

/// Validation constraints for a directory of PNG screenshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Optional maximum file size per PNG in KiB.
    pub max_kb: Option<u64>,
    /// Minimum original width in pixels.
    pub min_width: u32,
    /// Minimum original height in pixels.
    pub min_height: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self { max_kb: None, min_width: DEFAULT_MIN_WIDTH, min_height: DEFAULT_MIN_HEIGHT }
    }
}

/// Summary of a passing screenshot verification run.
#[derive(Debug, PartialEq, Eq)]
pub struct ScreenshotReport {
    /// Number of `.png` files verified.
    pub checked: usize,
}

fn is_png_path(path: &Path) -> bool {
    path.extension().and_then(OsStr::to_str).is_some_and(|e| e.eq_ignore_ascii_case("png"))
}

/// Computes the population variance of alpha-weighted Rec. 709 luminance over a 2D sample grid.
fn sampled_luma_variance(width: u32, height: u32, rgba: &[u8]) -> f64 {
    let Ok(w) = usize::try_from(width) else {
        return 0.0;
    };
    let Ok(h) = usize::try_from(height) else {
        return 0.0;
    };
    let Some(row_bytes) = w.checked_mul(4) else {
        return 0.0;
    };
    if w == 0 || h == 0 || rgba.len() < row_bytes.saturating_mul(h) {
        return 0.0;
    }

    let step_x = (w / GRID_SAMPLES_PER_AXIS).max(1);
    let step_y = (h / GRID_SAMPLES_PER_AXIS).max(1);

    let mut count = 0u32;
    let mut mean = 0.0f64;
    let mut m2 = 0.0f64;

    for row in rgba.chunks_exact(row_bytes).step_by(step_y) {
        for pixel in row.chunks_exact(4).step_by(step_x) {
            let [r, g, b, a] = *pixel else {
                continue;
            };
            let rgb_lum = 0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b);
            let lum = rgb_lum * (f64::from(a) / 255.0);
            let Some(next) = count.checked_add(1) else {
                break;
            };
            count = next;
            let delta = lum - mean;
            mean += delta / f64::from(count);
            let delta2 = lum - mean;
            m2 += delta * delta2;
        }
    }

    if count < 2 { 0.0 } else { m2 / f64::from(count) }
}

fn validate_png(path: &Path, opts: Options, limits: &Limits) -> Result<(), String> {
    let data = read_file(path)?;
    if let Some(max_kb) = opts.max_kb {
        let max_bytes = max_kb.checked_mul(BYTES_PER_KB).ok_or("--max-kb is too large")?;
        let size = u64::try_from(data.len()).unwrap_or(u64::MAX);
        if size > max_bytes {
            return Err(format!(
                "file size {size} bytes exceeds --max-kb {max_kb} ({max_bytes} bytes)"
            ));
        }
    }

    let img = decode(&data, limits).map_err(|e| format!("PNG decode failed: {e}"))?;
    if img.facts.format != ImageFormat::Png {
        return Err(format!("expected PNG format, found {}", img.facts.format.name()));
    }
    if img.facts.has(flag::DAMAGED) {
        return Err("PNG is damaged (invalid checksum or truncated data)".into());
    }
    if img.facts.width < opts.min_width || img.facts.height < opts.min_height {
        return Err(format!(
            "dimensions {}x{} below minimum {}x{}",
            img.facts.width, img.facts.height, opts.min_width, opts.min_height
        ));
    }

    let variance = sampled_luma_variance(img.width, img.height, &img.rgba);
    if variance < MIN_LUMA_VARIANCE {
        return Err(format!(
            "image appears blank or uniform (luminance variance {variance:.2} < {MIN_LUMA_VARIANCE:.2})"
        ));
    }

    Ok(())
}

/// Validates every `.png` file below `dir` against `opts`.
///
/// # Errors
/// One message per failing file, or a message when no `.png` files are found.
pub fn check_dir(dir: &Path, opts: Options) -> Result<ScreenshotReport, Vec<String>> {
    let files = match walk_files(dir) {
        Ok(list) => list,
        Err(e) => return Err(vec![e]),
    };
    let pngs: Vec<_> = files.into_iter().filter(|p| is_png_path(p)).collect();
    if pngs.is_empty() {
        return Err(vec![format!("{}: no .png files found", dir.display())]);
    }

    let limits = Limits::default();
    let mut errors = Vec::new();
    for path in &pngs {
        if let Err(reason) = validate_png(path, opts, &limits) {
            let label = path.strip_prefix(dir).unwrap_or(path).to_string_lossy().replace('\\', "/");
            errors.push(format!("{label}: {reason}"));
        }
    }

    if errors.is_empty() { Ok(ScreenshotReport { checked: pngs.len() }) } else { Err(errors) }
}

fn parse_u32_opt(raw: Option<&str>, name: &str, default: u32) -> Result<u32, String> {
    match raw {
        Some(v) => v.parse::<u32>().map_err(|_| format!("invalid --{name} value: {v}")),
        None => Ok(default),
    }
}

/// Entry point: `check-screenshots <dir> [--max-kb N] [--min-width W] [--min-height H]`.
///
/// # Errors
/// Misuse, missing directory, zero PNG files, or any screenshot failing validation.
pub fn run(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args, &["max-kb", "min-width", "min-height"], &[])?;
    let [dir_str] = parsed.pos.as_slice() else {
        return Err(
            "usage: check-screenshots <dir> [--max-kb N] [--min-width W] [--min-height H]".into()
        );
    };
    let max_kb = match parsed.opt("max-kb") {
        Some(v) => {
            let kb = v.parse::<u64>().map_err(|_| format!("invalid --max-kb value: {v}"))?;
            let _ = kb.checked_mul(BYTES_PER_KB).ok_or("--max-kb is too large")?;
            Some(kb)
        }
        None => None,
    };
    let opts = Options {
        max_kb,
        min_width: parse_u32_opt(parsed.opt("min-width"), "min-width", DEFAULT_MIN_WIDTH)?,
        min_height: parse_u32_opt(parsed.opt("min-height"), "min-height", DEFAULT_MIN_HEIGHT)?,
    };

    match check_dir(Path::new(dir_str), opts) {
        Ok(report) => {
            say(&format!("screenshots ok: {} PNG files verified", report.checked));
            Ok(())
        }
        Err(errors) => {
            let mut msg = String::from("screenshot validation failed:");
            for e in errors {
                msg.push_str("\n  - ");
                msg.push_str(&e);
            }
            Err(msg)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use arca_image::encode_png;

    use super::*;
    use crate::util::TempDir;

    fn write_bytes(dir: &TempDir, name: &str, bytes: &[u8]) -> Result<(), String> {
        fs::write(dir.0.join(name), bytes).map_err(|e| format!("{name}: {e}"))
    }

    fn make_solid(width: u32, height: u32, rgba: [u8; 4]) -> Result<Vec<u8>, String> {
        let w = usize::try_from(width).map_err(|e| e.to_string())?;
        let h = usize::try_from(height).map_err(|e| e.to_string())?;
        let count = w.checked_mul(h).ok_or("size overflow")?;
        let mut buf = Vec::with_capacity(count.saturating_mul(4));
        for _ in 0..count {
            buf.extend_from_slice(&rgba);
        }
        let (png, _) = encode_png(width, height, &buf).map_err(|e| e.to_string())?;
        Ok(png)
    }

    fn make_varied(width: u32, height: u32, noisy: bool) -> Result<Vec<u8>, String> {
        let w = usize::try_from(width).map_err(|e| e.to_string())?;
        let h = usize::try_from(height).map_err(|e| e.to_string())?;
        let count = w.checked_mul(h).ok_or("size overflow")?;
        let mut buf = Vec::with_capacity(count.saturating_mul(4));
        let mut seed = 0x9E37_79B9u32;
        for y in 0..h {
            for x in 0..w {
                if noisy {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    let r = u8::try_from(seed & 0xFF).unwrap_or(0);
                    let g = u8::try_from((seed >> 8) & 0xFF).unwrap_or(0);
                    let b = u8::try_from((seed >> 16) & 0xFF).unwrap_or(0);
                    buf.extend_from_slice(&[r, g, b, 255]);
                } else {
                    let bright = ((x / 16) + (y / 16)) % 2 == 0;
                    let v = if bright { 220u8 } else { 32u8 };
                    buf.extend_from_slice(&[v, v, v, 255]);
                }
            }
        }
        let (png, _) = encode_png(width, height, &buf).map_err(|e| e.to_string())?;
        Ok(png)
    }

    #[test]
    fn valid_varied_png_passes() -> Result<(), String> {
        let tmp = TempDir::new("shot-ok");
        write_bytes(&tmp, "home.png", &make_varied(320, 480, false)?)?;
        let report = check_dir(&tmp.0, Options::default()).map_err(|e| e.join("; "))?;
        assert_eq!(report.checked, 1);
        Ok(())
    }

    #[test]
    fn tiny_png_fails() -> Result<(), String> {
        let tmp = TempDir::new("shot-tiny");
        write_bytes(&tmp, "small.png", &make_varied(120, 120, false)?)?;
        let Err(errors) = check_dir(&tmp.0, Options::default()) else {
            return Err("expected failure for tiny PNG".into());
        };
        assert!(errors.iter().any(|e| e.contains("small.png") && e.contains("120x120")));
        Ok(())
    }

    #[test]
    fn solid_black_png_fails() -> Result<(), String> {
        let tmp = TempDir::new("shot-black");
        write_bytes(&tmp, "secure.png", &make_solid(320, 480, [0, 0, 0, 255])?)?;
        let Err(errors) = check_dir(&tmp.0, Options::default()) else {
            return Err("expected failure for solid black PNG".into());
        };
        assert!(errors.iter().any(|e| e.contains("secure.png") && e.contains("blank")));
        Ok(())
    }

    #[test]
    fn oversize_png_fails_max_kb() -> Result<(), String> {
        let tmp = TempDir::new("shot-big");
        let bytes = make_varied(320, 480, true)?;
        assert!(bytes.len() > 1024);
        write_bytes(&tmp, "noisy.png", &bytes)?;
        let opts = Options { max_kb: Some(1), ..Options::default() };
        let Err(errors) = check_dir(&tmp.0, opts) else {
            return Err("expected failure for oversize PNG".into());
        };
        assert!(errors.iter().any(|e| e.contains("noisy.png") && e.contains("--max-kb 1")));
        Ok(())
    }

    #[test]
    fn empty_dir_and_corrupt_png_fail() -> Result<(), String> {
        let empty = TempDir::new("shot-empty");
        let Err(empty_errs) = check_dir(&empty.0, Options::default()) else {
            return Err("expected failure for empty directory".into());
        };
        assert!(empty_errs.iter().any(|e| e.contains("no .png files")));

        let bad = TempDir::new("shot-corrupt");
        write_bytes(&bad, "broken.png", b"not a png at all")?;
        let Err(bad_errs) = check_dir(&bad.0, Options::default()) else {
            return Err("expected failure for corrupt PNG".into());
        };
        assert!(bad_errs.iter().any(|e| e.contains("broken.png") && e.contains("decode failed")));
        Ok(())
    }
}
