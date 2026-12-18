//! Redguard FNT text: glyph lookup, advance, wrapping and pixel output, following
//! redguard-preservation's FNT and subtitle documentation. Callers own where pixels
//! go (an RGBA overlay, a palette-indexed page, a movie frame) and their colours.
#![deny(clippy::unwrap_used)]

use serde::{Deserialize, Serialize};

/// An installed FNT font; glyphs are palette-indexed, index 0 is transparent.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Font {
    /// First encoded character code.
    pub start: u16,
    pub line_height: u16,
    pub glyphs: Vec<Glyph>,
    /// The font's own 6-bit palette (BPAL/FPAL); empty when the file has none.
    pub palette: Vec<[u8; 3]>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Glyph {
    pub enabled: bool,
    pub width: u16,
    pub height: u16,
    /// Pixel offset from the pen position to the glyph's top-left corner.
    pub offset: [i16; 2],
    /// Row-major palette indices, `width × height`.
    pub pixels: Vec<u8>,
}

#[cfg(feature = "native")]
impl From<&rgpre::import::fnt::FntFile> for Font {
    fn from(font: &rgpre::import::fnt::FntFile) -> Self {
        Self {
            start: font.header.character_start,
            line_height: font.header.line_height,
            glyphs: font
                .glyphs
                .iter()
                .map(|g| Glyph {
                    enabled: g.enabled != 0,
                    width: g.width,
                    height: g.height,
                    offset: [g.offset_left, g.offset_top],
                    pixels: g.pixels.clone(),
                })
                .collect(),
            palette: font.palette.colors.clone(),
        }
    }
}

impl Font {
    /// The enabled glyph for a character code; disabled and missing glyphs are `None`.
    pub fn glyph(&self, ch: u8) -> Option<&Glyph> {
        usize::from(ch)
            .checked_sub(usize::from(self.start))
            .and_then(|i| self.glyphs.get(i))
            .filter(|g| g.enabled)
    }

    /// Pen advance: glyph width + 1, plus the width of `!` for a space; 0 without a glyph.
    pub fn advance(&self, ch: u8) -> i32 {
        self.glyph(ch).map_or(0, |g| {
            let space = if ch == b' ' {
                self.glyph(b'!').map_or(0, |g| i32::from(g.width))
            } else {
                0
            };
            i32::from(g.width) + 1 + space
        })
    }

    pub fn width(&self, text: &str) -> i32 {
        text.bytes().map(|ch| self.advance(ch)).sum()
    }

    /// Breaks `text` into `\n`-separated lines: a token (optional leading space + word)
    /// joins the line while the running width stays strictly below `max_width`; after a
    /// break the running width keeps the dropped space's width, as the original does.
    pub fn wrap(&self, text: &str, max_width: i32) -> String {
        let mut out = String::new();
        let mut current = 0;
        let mut rest = text;
        while !rest.is_empty() {
            let lead = usize::from(rest.starts_with(' '));
            let end = rest[lead..].find(' ').map_or(rest.len(), |i| i + lead);
            let token = &rest[..end];
            let token_width = self.width(token);
            if current + token_width < max_width {
                out.push_str(token);
                current += token_width;
            } else {
                out.push('\n');
                out.push_str(&token[lead..]);
                current = token_width;
            }
            rest = &rest[end..];
        }
        out
    }

    /// Calls `plot(x, y, index)` for every opaque pixel of one line with its pen at
    /// `at`; glyphs sit at pen + offset. Coordinates are unclipped.
    pub fn draw(&self, text: &str, at: [i32; 2], mut plot: impl FnMut(i32, i32, u8)) {
        let mut pen = at[0];
        for ch in text.bytes() {
            self.draw_glyph(ch, [pen, at[1]], &mut plot);
            pen += self.advance(ch);
        }
    }

    /// Draws one character code with its pen at `at`, like `draw` for a single glyph.
    pub fn draw_char(&self, ch: u8, at: [i32; 2], mut plot: impl FnMut(i32, i32, u8)) {
        self.draw_glyph(ch, at, &mut plot);
    }

    fn draw_glyph(&self, ch: u8, at: [i32; 2], plot: &mut impl FnMut(i32, i32, u8)) {
        let Some(glyph) = self.glyph(ch) else {
            return;
        };
        let row = usize::from(glyph.width).max(1);
        for (i, &index) in glyph.pixels.iter().enumerate() {
            if index != 0 {
                plot(
                    at[0] + i32::from(glyph.offset[0]) + (i % row) as i32,
                    at[1] + i32::from(glyph.offset[1]) + (i / row) as i32,
                    index,
                );
            }
        }
    }

    /// Expand a font BPAL index by shifting its six-bit components left by two.
    /// Callers with a separately selected upload palette must use that palette.
    pub fn colour(&self, index: u8) -> [u8; 3] {
        self.palette
            .get(usize::from(index))
            .map_or([0; 3], |c| c.map(|v| v << 2))
    }

    /// Draws one line into straight-alpha RGBA like an NPC subtitle: per glyph a black
    /// copy at (+1, +1) with alpha `shadow`, then the glyph in its palette colours with
    /// alpha `main`. Alpha 254 and 255 replace the destination without blending,
    /// following preservation's subtitle glyph rule. Pixels outside
    /// `width × (rgba.len() / 4 / width)` are clipped.
    pub fn draw_shadowed(
        &self,
        rgba: &mut [u8],
        width: usize,
        text: &str,
        at: [i32; 2],
        style: impl Into<FontStyle>,
    ) {
        self.draw_shadowed_by(rgba, width, text, at, style, 1);
    }

    /// [`Self::draw_shadowed`] with the shadow copy `shadow_offset` pixels right and down.
    pub fn draw_shadowed_by(
        &self,
        rgba: &mut [u8],
        width: usize,
        text: &str,
        at: [i32; 2],
        style: impl Into<FontStyle>,
        shadow_offset: i32,
    ) {
        let mut pen = at[0];
        let glyphs = text.bytes().map(|ch| {
            let position = [pen, at[1]];
            pen += self.advance(ch);
            (ch, position)
        });
        self.draw_shadowed_glyphs(rgba, width, glyphs, style.into(), shadow_offset);
    }

    /// Draws HUD text with whole-glyph wrapping at the image width, following
    /// preservation's HUD shared rules. Overflow returns to the initial x and
    /// advances by the font's line height. Shadows and glyph offsets do not
    /// contribute to the wrap test. Disabled glyphs neither draw nor advance.
    pub fn draw_shadowed_wrapped(
        &self,
        rgba: &mut [u8],
        width: usize,
        text: &str,
        at: [i32; 2],
        style: impl Into<FontStyle>,
    ) {
        let mut pen = at;
        let glyphs = text.bytes().filter_map(|ch| {
            let glyph = self.glyph(ch)?;
            if pen[0] + i32::from(glyph.width) > width as i32 {
                pen[0] = at[0];
                pen[1] += i32::from(self.line_height);
            }
            let position = pen;
            pen[0] += self.advance(ch);
            Some((ch, position))
        });
        self.draw_shadowed_glyphs(rgba, width, glyphs, style.into(), 1);
    }

    fn draw_shadowed_glyphs(
        &self,
        rgba: &mut [u8],
        width: usize,
        glyphs: impl Iterator<Item = (u8, [i32; 2])>,
        FontStyle {
            color_scale,
            alpha: [main, shadow],
        }: FontStyle,
        shadow_offset: i32,
    ) {
        let height = rgba.len() / 4 / width;
        for (ch, at) in glyphs {
            for (offset, alpha, shadow_copy) in [(shadow_offset, shadow, true), (0, main, false)] {
                self.draw_glyph(ch, [at[0] + offset, at[1] + offset], &mut |x, y, index| {
                    if (0..width as i32).contains(&x) && (0..height as i32).contains(&y) {
                        let colour = if shadow_copy {
                            [0; 3]
                        } else {
                            self.colour(index).map(|channel| {
                                (f32::from(channel) * f32::from(color_scale) / 255.0).round() as u8
                            })
                        };
                        let at = (y as usize * width + x as usize) * 4;
                        if alpha >= 254 {
                            rgba[at..at + 3].copy_from_slice(&colour);
                            rgba[at + 3] = 255;
                        } else {
                            blend(&mut rgba[at..at + 4], colour, alpha);
                        }
                    }
                });
            }
        }
    }
}

/// Installed text colour scale and main/shadow alpha. SYSTEM.INI font styles are
/// `A,B`: A scales palette RGB, B is main alpha; shadow alpha is B × 200 / 256.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct FontStyle {
    pub color_scale: u8,
    pub alpha: [u8; 2],
}

impl<'de> Deserialize<'de> for FontStyle {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum StoredStyle {
            Style { color_scale: u8, alpha: [u8; 2] },
            LegacyAlpha([u8; 2]),
        }
        Ok(match StoredStyle::deserialize(deserializer)? {
            StoredStyle::Style { color_scale, alpha } => Self { color_scale, alpha },
            StoredStyle::LegacyAlpha(alpha) => alpha.into(),
        })
    }
}

/// Explicit alpha-only styles retain the palette's full colour, for example movie text.
impl From<[u8; 2]> for FontStyle {
    fn from(alpha: [u8; 2]) -> Self {
        Self {
            color_scale: 255,
            alpha,
        }
    }
}

impl std::str::FromStr for FontStyle {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let parts: Vec<u8> = value
            .split(',')
            .map(|part| {
                part.trim()
                    .parse::<u8>()
                    .map_err(|error| format!("{value}: {error}"))
            })
            .collect::<Result<_, _>>()?;
        let [color_scale, main] = parts[..] else {
            return Err(format!("{value}: expected two values"));
        };
        Ok(Self {
            color_scale,
            alpha: [main, (u16::from(main) * 200 / 256) as u8],
        })
    }
}

/// Main and shadow alpha for callers that supply their own text colour.
pub fn font_alpha(value: &str) -> Result<[u8; 2], String> {
    value.parse::<FontStyle>().map(|style| style.alpha)
}

/// Composites `colour` at `alpha` over the pixel (source-over, straight alpha).
fn blend(pixel: &mut [u8], colour: [u8; 3], alpha: u8) {
    let (sa, da) = (f32::from(alpha) / 255.0, f32::from(pixel[3]) / 255.0);
    let out = sa + da * (1.0 - sa);
    if out <= 0.0 {
        return;
    }
    for c in 0..3 {
        let mixed = (f32::from(colour[c]) * sa + f32::from(pixel[c]) * da * (1.0 - sa)) / out;
        pixel[c] = mixed.round() as u8;
    }
    pixel[3] = (out * 255.0).round() as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> Font {
        let glyph = |width, enabled| Glyph {
            enabled,
            width,
            height: 1,
            offset: [1, 2],
            pixels: vec![1; usize::from(width)],
        };
        Font {
            start: 32,
            line_height: 1,
            glyphs: vec![
                glyph(2, true),
                glyph(8, true),
                glyph(4, false),
                glyph(5, true),
            ],
            palette: vec![[0; 3], [63, 39, 1]],
        }
    }

    #[test]
    fn advance_adds_one_and_spaces_add_the_exclamation_width() {
        let font = font();
        assert_eq!(font.width(" !\"#"), 11 + 9 + 6);
        assert!(font.glyph(b'"').is_none(), "disabled glyphs are absent");
    }

    #[test]
    fn draw_places_glyphs_at_pen_plus_offset() {
        let mut plotted = Vec::new();
        font().draw(" #", [10, 20], |x, y, i| plotted.push((x, y, i)));
        assert_eq!(plotted[..3], [(11, 22, 1), (12, 22, 1), (22, 22, 1)]);
        assert_eq!(plotted.len(), 2 + 5);
    }

    #[test]
    fn wrap_breaks_below_the_width_and_drops_the_space() {
        // '#' is 6 wide; " #" is 17.
        assert_eq!(font().wrap("## ## ##", 30), "##\n##\n##");
        assert_eq!(font().wrap("## ##", 40), "## ##");
    }

    #[test]
    fn shadowed_text_draws_black_beneath_palette_colour() {
        let mut rgba = vec![0; 4 * 4 * 4];
        let mut font = font();
        font.glyphs[3].offset = [0, 0];
        font.glyphs[3].width = 1;
        font.glyphs[3].pixels = vec![1];
        font.draw_shadowed(&mut rgba, 4, "#", [1, 1], [255, 199]);
        assert_eq!(rgba[(4 + 1) * 4..][..4], [252, 156, 4, 255]);
        assert_eq!(rgba[(2 * 4 + 2) * 4..][..4], [0, 0, 0, 199]);
    }

    #[test]
    fn shadowed_text_disables_blending_at_the_original_alpha_boundary() {
        let font = Font {
            start: u16::from(b'A'),
            glyphs: vec![Glyph {
                enabled: true,
                width: 1,
                height: 1,
                pixels: vec![1],
                ..Default::default()
            }],
            palette: vec![[0; 3], [63, 0, 0]],
            ..Default::default()
        };
        for (alpha, expected) in [
            (253, [250, 0, 2, 255]),
            (254, [252, 0, 0, 255]),
            (255, [252, 0, 0, 255]),
        ] {
            let mut rgba = [0, 0, 252, 255];
            font.draw_shadowed(&mut rgba, 1, "A", [0, 0], [alpha, 0]);
            assert_eq!(rgba, expected, "main alpha {alpha}");
        }
        let mut overlay = [0; 4];
        font.draw_shadowed(&mut overlay, 1, "A", [0, 0], [254, 0]);
        assert_eq!(
            overlay,
            [252, 0, 0, 255],
            "opaque replacement survives overlay composition"
        );
    }

    #[test]
    fn wrapped_text_uses_glyph_width_without_shadow_or_advance_padding() {
        let font = Font {
            start: u16::from(b'A'),
            line_height: 3,
            glyphs: vec![
                Glyph {
                    enabled: true,
                    width: 2,
                    height: 1,
                    pixels: vec![1, 1],
                    ..Default::default()
                },
                Glyph {
                    enabled: false,
                    width: 20,
                    ..Default::default()
                },
            ],
            palette: vec![[0; 3], [63, 0, 0]],
        };
        let mut expected = vec![0; 8 * 8 * 4];
        font.draw_shadowed(&mut expected, 8, "A", [6, 0], [255, 199]);
        font.draw_shadowed(&mut expected, 8, "A", [6, 3], [255, 199]);
        let mut actual = vec![0; expected.len()];
        font.draw_shadowed_wrapped(&mut actual, 8, "ABA", [6, 0], [255, 199]);
        assert_eq!(actual, expected);
        let mut clipped = vec![0; 8 * 2 * 4];
        font.draw_shadowed_wrapped(&mut clipped, 8, "AAA", [6, 0], [255, 199]);
        assert_eq!(
            clipped,
            expected[..clipped.len()],
            "rows outside the image remain clipped"
        );
    }

    #[test]
    fn installed_text_styles_make_the_selected_topic_brighter_than_normal_and_used() {
        let font = Font {
            start: u16::from(b'A'),
            line_height: 1,
            glyphs: vec![Glyph {
                enabled: true,
                width: 1,
                height: 1,
                offset: [0, 0],
                pixels: vec![1],
            }],
            palette: vec![[0; 3], [60, 30, 15]],
        };
        let draw = |style: &str| {
            let mut pixel = [0; 4];
            font.draw_shadowed(
                &mut pixel,
                1,
                "A",
                [0, 0],
                style.parse::<FontStyle>().unwrap(),
            );
            pixel
        };
        assert_eq!(draw("255,255"), [240, 120, 60, 255]);
        assert_eq!(
            draw("85,255"),
            [80, 40, 20, 255],
            "normal style scales RGB, not opacity"
        );
        assert_eq!(draw("85,128"), [80, 40, 20, 128], "used style also blends");
    }

    #[test]
    fn installed_styles_retain_color_scale_and_independent_alpha() {
        assert_eq!(
            "255,255".parse::<FontStyle>().map(|style| style.alpha),
            Ok([255, 199])
        );
        assert_eq!(
            "125,255".parse::<FontStyle>().map(|style| style.alpha),
            Ok([255, 199]),
            "A does not enter the alpha"
        );
        assert_eq!(
            "255,180".parse::<FontStyle>().map(|style| style.alpha),
            Ok([180, 140]),
            "the movie copy"
        );
        assert!("255".parse::<FontStyle>().is_err());
    }
}
