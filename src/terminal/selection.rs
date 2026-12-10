//! Text selection state and extraction.

use crate::terminal::grid::Grid;
use crate::types::CellKind;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Point {
    pub row: usize,
    pub col: usize,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Selection {
    pub start: Point,
    pub end: Point,
    pub selecting: bool,
    pub active: bool,
}

impl Selection {
    pub fn begin(&mut self, p: Point) {
        self.start = p;
        self.end = p;
        self.selecting = true;
        self.active = true;
    }

    pub fn update(&mut self, p: Point) {
        if self.selecting {
            self.end = p;
        }
    }

    pub fn finish(&mut self) {
        self.selecting = false;
        if self.start == self.end {
            self.active = false;
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn ordered(&self) -> (Point, Point) {
        if (self.start.row, self.start.col) <= (self.end.row, self.end.col) {
            (self.start, self.end)
        } else {
            (self.end, self.start)
        }
    }

    /// Extract selected text from the grid, including scrollback.
    pub fn text(&self, grid: &Grid) -> String {
        if !self.active {
            return String::new();
        }
        let (a, b) = self.ordered();
        let mut out = String::new();
        for row in a.row..=b.row {
            let line = grid.line(row);
            let from = if row == a.row { a.col.min(line.len()) } else { 0 };
            let to = if row == b.row {
                (b.col + 1).min(line.len())
            } else {
                line.len()
            };
            for c in &line[from..to] {
                match c.kind {
                    CellKind::Char(ch) | CellKind::Wide(ch) => out.push(ch),
                    CellKind::Continuation => {}
                }
            }
            if line.iter().any(|c| !c.is_blank()) && row < b.row {
                out.push('\n');
            }
        }
        out
    }
}
