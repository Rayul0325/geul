//! What can be asked for. A word that is not known is an error, never ignored.
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    /// New paragraphs, one for each line of `text`.
    Insert { after: Option<String>, before: Option<String>, text: String, look: Option<Look>, like: Option<String>, #[serde(rename = "as")] name: Option<String> },
    /// Other words for a whole paragraph or cell; the look of its beginning stays.
    SetText { at: String, text: String, look: Option<Look> },
    /// Other words for a part, everywhere or in one place.
    Replace { find: String, with: String, at: Option<String>, times: Option<usize> },
    Delete { at: String, to: Option<String>, #[serde(default)] with_objects: bool },
    Move { at: String, to: Option<String>, after: Option<String>, before: Option<String> },
    Look { at: Many, look: Look, text: Option<String> },
    NewPage { before: String },
    Table { after: Option<String>, before: Option<String>, rows: Vec<Vec<String>>, widths: Option<Vec<f64>>, #[serde(default)] header: bool, look: Option<Look>, #[serde(rename = "as")] name: Option<String> },
    InsertRows { at: String, after: Option<u16>, before: Option<u16>, rows: Vec<Vec<String>>, look: Option<Look> },
    InsertCols { at: String, after: Option<u16>, before: Option<u16>, cols: Vec<Vec<String>>, look: Option<Look> },
    /// Shares of the width that the table has now.
    ColWidths { at: String, widths: Vec<f64> },
    DeleteRows { at: String, from: u16, to: Option<u16>, #[serde(default)] with_objects: bool },
    DeleteCols { at: String, from: u16, to: Option<u16>, #[serde(default)] with_objects: bool },
    DeleteTable { at: String, #[serde(default)] with_objects: bool },
    Merge { from: String, to: String, text: Option<String> },
    Split { at: String, rows: Option<u16>, cols: Option<u16> },
    Picture { after: Option<String>, before: Option<String>, file: String, width_mm: Option<f64>, align: Option<Align>, #[serde(default)] alt: String, #[serde(rename = "as")] name: Option<String> },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Many {
    One(String),
    All(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Look {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    /// points
    pub size: Option<f64>,
    /// `#rrggbb`
    pub color: Option<String>,
    pub font: Option<String>,
    pub align: Option<Align>,
    /// percent
    pub line_spacing: Option<i32>,
    /// points
    pub indent: Option<f64>,
    pub left: Option<f64>,
    pub space_before: Option<f64>,
    pub space_after: Option<f64>,
    /// Never the last line of a page while the next paragraph starts on the next one.
    pub keep_next: Option<bool>,
    /// `#rrggbb`, cells only
    pub fill: Option<String>,
}

impl Look {
    pub fn letters(&self) -> bool {
        self.bold.is_some() || self.italic.is_some() || self.underline.is_some() || self.strike.is_some() || self.size.is_some() || self.color.is_some() || self.font.is_some()
    }
    pub fn paragraph(&self) -> bool {
        self.align.is_some() || self.line_spacing.is_some() || self.indent.is_some() || self.left.is_some() || self.space_before.is_some() || self.space_after.is_some() || self.keep_next.is_some()
    }
}
