//! Color lookup tables from `.cube` files.

use std::path::Path;

/// Larger tables than any grading program writes by default.
const MAX_SIZE_3D: usize = 129;
const MAX_SIZE_1D: usize = 65_536;
/// Edge of the table a one-dimensional curve is turned into.
const BAKED_SIZE: usize = 65;

/// A cube of colors, red changing fastest, for inputs from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorLut {
    pub title: String,
    pub size: usize,
    pub values: Vec<[f32; 3]>,
}

impl ColorLut {
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
        // Titles are sometimes written in another encoding.
        Self::parse(&String::from_utf8_lossy(&bytes))
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut title = String::new();
        let mut size_1d = None;
        let mut size_3d = None;
        let mut low = [0.0_f32; 3];
        let mut high = [1.0_f32; 3];
        let mut rows: Vec<[f32; 3]> = Vec::new();
        for (index, line) in text.lines().enumerate() {
            let line = line.trim_start_matches('\u{feff}').trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let wrong = |what: &str| format!("line {}: {what}", index + 1);
            let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let rest = rest.trim();
            let size = |most: usize| {
                rest.parse()
                    .ok()
                    .filter(|size| (2..=most).contains(size))
                    .ok_or_else(|| wrong("the table's size is not usable"))
            };
            match word {
                "TITLE" => title = rest.trim_matches('"').to_owned(),
                "LUT_1D_SIZE" => size_1d = Some(size(MAX_SIZE_1D)?),
                "LUT_3D_SIZE" => size_3d = Some(size(MAX_SIZE_3D)?),
                "DOMAIN_MIN" => low = triple(rest).ok_or_else(|| wrong("expected 3 numbers"))?,
                "DOMAIN_MAX" => high = triple(rest).ok_or_else(|| wrong("expected 3 numbers"))?,
                "LUT_1D_INPUT_RANGE" | "LUT_3D_INPUT_RANGE" => {
                    let mut range = rest.split_whitespace().map(str::parse::<f32>);
                    let (Some(Ok(from)), Some(Ok(to))) = (range.next(), range.next()) else {
                        return Err(wrong("expected 2 numbers"));
                    };
                    (low, high) = ([from; 3], [to; 3]);
                }
                _ if word.starts_with(|c: char| c.is_ascii_alphabetic()) => {
                    return Err(wrong(&format!("{word} is not supported")));
                }
                _ => rows.push(triple(line).ok_or_else(|| wrong("expected 3 numbers"))?),
            }
        }
        if (0..3).any(|channel| high[channel] <= low[channel]) {
            return Err("the input range is empty".to_owned());
        }
        let rows_wanted = match (size_1d, size_3d) {
            (Some(size), None) => size,
            (None, Some(size)) => size * size * size,
            (None, None) => return Err("it says no table size".to_owned()),
            (Some(_), Some(_)) => return Err("two tables in one file are not supported".to_owned()),
        };
        if rows.len() != rows_wanted {
            return Err(format!(
                "it has {} colors instead of {rows_wanted}",
                rows.len()
            ));
        }
        let size = size_3d.unwrap_or(BAKED_SIZE);
        let values = match size_3d {
            Some(_) if low == [0.0; 3] && high == [1.0; 3] => rows,
            _ => (0..size * size * size)
                .map(|index| {
                    let steps = [index % size, index / size % size, index / (size * size)];
                    let input: [f32; 3] = std::array::from_fn(|channel| {
                        let value = steps[channel] as f32 / (size - 1) as f32;
                        ((value - low[channel]) / (high[channel] - low[channel])).clamp(0.0, 1.0)
                    });
                    match size_3d {
                        Some(size) => look_up(&rows, size, input),
                        None => std::array::from_fn(|channel| {
                            let at = input[channel] * (rows.len() - 1) as f32;
                            let from = (at as usize).min(rows.len() - 2);
                            let part = at - from as f32;
                            rows[from][channel] * (1.0 - part) + rows[from + 1][channel] * part
                        }),
                    }
                })
                .collect(),
        };
        Ok(Self {
            title,
            size,
            values,
        })
    }

    /// The color for encoded values from 0 to 1.
    pub fn sample(&self, color: [f32; 3]) -> [f32; 3] {
        look_up(
            &self.values,
            self.size,
            color.map(|value| value.clamp(0.0, 1.0)),
        )
    }

    /// Half floats with an opaque fourth channel, for a 3D texture.
    pub(crate) fn texels(&self) -> Vec<[u16; 4]> {
        self.values
            .iter()
            .map(|color| {
                let [r, g, b] = color.map(|value| half::f16::from_f32(value).to_bits());
                [r, g, b, half::f16::ONE.to_bits()]
            })
            .collect()
    }
}

fn triple(text: &str) -> Option<[f32; 3]> {
    let mut values = text.split_whitespace().map(str::parse::<f32>);
    let color = [
        values.next()?.ok()?,
        values.next()?.ok()?,
        values.next()?.ok()?,
    ];
    (values.next().is_none() && color.iter().all(|value| value.is_finite())).then_some(color)
}

/// Blends the eight entries around a color, as the graphics card does.
fn look_up(values: &[[f32; 3]], size: usize, color: [f32; 3]) -> [f32; 3] {
    let at = color.map(|value| value * (size - 1) as f32);
    let from = at.map(|value| (value as usize).min(size - 2));
    let mut result = [0.0; 3];
    for corner in 0..8_usize {
        let mut weight = 1.0;
        let mut index = 0;
        for (channel, stride) in [1, size, size * size].into_iter().enumerate() {
            let step = corner >> channel & 1;
            let part = at[channel] - from[channel] as f32;
            weight *= if step == 1 { part } else { 1.0 - part };
            index += (from[channel] + step) * stride;
        }
        for (result, value) in result.iter_mut().zip(values[index]) {
            *result += value * weight;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.002)
    }

    #[test]
    fn a_cube_changes_red_fastest_and_blends_between_entries() {
        let lut = ColorLut::parse(
            "# made by hand\nTITLE \"Swap\"\nLUT_3D_SIZE 2\n\
             0 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n1 1 1\n",
        )
        .unwrap();
        assert_eq!((lut.title.as_str(), lut.size), ("Swap", 2));
        // This table swaps red and blue.
        assert!(close(lut.sample([0.25, 0.5, 0.75]), [0.75, 0.5, 0.25]));
        assert_eq!(lut.texels()[1], [0, 0, 0x3c00, 0x3c00]);
    }

    #[test]
    fn curves_and_other_input_ranges_become_a_cube() {
        let curve = ColorLut::parse("LUT_1D_SIZE 3\n0 0 0\n0.2 0.5 0.8\n1 1 1\n").unwrap();
        assert!(close(curve.sample([0.5; 3]), [0.2, 0.5, 0.8]));
        assert!(close(curve.sample([1.0; 3]), [1.0; 3]));
        let wide = ColorLut::parse(
            "LUT_3D_SIZE 2\r\nDOMAIN_MIN -1 -1 -1\r\nDOMAIN_MAX 1 1 1\r\n\
             0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n",
        )
        .unwrap();
        assert!(close(wide.sample([0.0, 0.5, 1.0]), [0.5, 0.75, 1.0]));
    }

    #[test]
    fn a_broken_file_says_what_is_wrong() {
        for (text, problem) in [
            ("", "no table size"),
            ("LUT_3D_SIZE 1\n0 0 0\n", "line 1"),
            ("LUT_3D_SIZE 2\n0 0 0\n", "1 colors instead of 8"),
            ("LUT_3D_SIZE 2\n0 0\n", "line 2"),
            ("LUT_3D_SIZE 2\n0 0 nan\n", "line 2"),
            ("LUT_3D_SIZE 2\nDOMAIN_MAX 0 0 0\n", "input range"),
            ("SHAPER 2\n", "SHAPER"),
        ] {
            let error = ColorLut::parse(text).unwrap_err();
            assert!(error.contains(problem), "{text:?}: {error}");
        }
    }
}
