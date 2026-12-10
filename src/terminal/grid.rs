//! Grid buffer with scrollback.

use std::collections::VecDeque;

use crate::types::Cell;

#[derive(Clone, Debug)]
pub struct Row {
    pub cells: Vec<Cell>,
}

impl Row {
    pub fn new(cols: usize) -> Self {
        Self {
            cells: vec![Cell::default(); cols],
        }
    }

    pub fn resize(&mut self, cols: usize) {
        self.cells.resize(cols, Cell::default());
    }

    pub fn clear(&mut self) {
        self.cells.fill(Cell::default());
    }
}

pub struct Grid {
    pub visible: Vec<Row>,
    pub scrollback: VecDeque<Row>,
    pub cols: usize,
    pub rows: usize,
    pub limit: usize,
    /// Number of scrollback lines currently scrolled up (0 = live view).
    pub view_offset: usize,
}

impl Grid {
    pub fn new(cols: usize, rows: usize, limit: usize) -> Self {
        Self {
            visible: (0..rows).map(|_| Row::new(cols)).collect(),
            scrollback: VecDeque::with_capacity(limit.min(4096)),
            cols,
            rows,
            limit,
            view_offset: 0,
        }
    }

    pub fn row(&self, y: usize) -> &[Cell] {
        &self.visible[y].cells
    }

    pub fn row_mut(&mut self, y: usize) -> &mut [Cell] {
        &mut self.visible[y].cells
    }

    /// Total addressable lines: scrollback first, then the visible screen.
    pub fn total_lines(&self) -> usize {
        self.scrollback.len() + self.rows
    }

    /// Fetch a line counting from the oldest scrollback line.
    pub fn line(&self, idx: usize) -> &[Cell] {
        let sb = self.scrollback.len();
        if idx < sb {
            &self.scrollback[idx].cells
        } else {
            &self.visible[idx - sb].cells
        }
    }

    /// The currently displayed line at screen row `y`, accounting for
    /// scrollback position.
    pub fn displayed_line(&self, y: usize) -> &[Cell] {
        let sb = self.scrollback.len();
        if self.view_offset == 0 {
            self.visible[y].cells.as_slice()
        } else {
            let start = sb.saturating_sub(self.view_offset);
            let idx = start + y;
            if idx < sb {
                self.scrollback[idx].cells.as_slice()
            } else {
                self.visible[idx - sb].cells.as_slice()
            }
        }
    }

    /// Scroll the region [top, bottom] up by `n` lines. Lines pushed off the
    /// top go into scrollback only when the region starts at row 0.
    pub fn scroll_up(&mut self, top: usize, bottom: usize, n: usize) {
        if n == 0 || top > bottom {
            return;
        }
        for _ in 0..n {
            if top == 0 {
                let row = self.visible.remove(0);
                if self.limit > 0 {
                    if self.scrollback.len() >= self.limit {
                        self.scrollback.pop_front();
                    }
                    self.scrollback.push_back(row);
                }
            }
            let blank = Row::new(self.cols);
            self.visible.insert(bottom, blank);
            if self.visible.len() > self.rows {
                self.visible.truncate(self.rows);
            }
        }
    }

    /// Scroll the region [top, bottom] down by `n` lines.
    pub fn scroll_down(&mut self, top: usize, bottom: usize, n: usize) {
        if n == 0 || top > bottom {
            return;
        }
        for _ in 0..n {
            let blank = Row::new(self.cols);
            if top == 0 && self.view_offset == 0 && !self.scrollback.is_empty() {
                let row = self.scrollback.pop_back().unwrap_or_else(|| Row::new(self.cols));
                self.visible.pop();
                self.visible.insert(0, row);
            } else {
                self.visible.remove(bottom);
                self.visible.insert(top, blank);
            }
        }
    }

    /// Insert `n` blank lines at `row`, shifting the region down.
    pub fn insert_lines(&mut self, row: usize, bottom: usize, n: usize) {
        for _ in 0..n {
            self.visible.remove(bottom);
            self.visible.insert(row, Row::new(self.cols));
        }
    }

    /// Delete `n` lines at `row`, shifting the region up.
    pub fn delete_lines(&mut self, row: usize, bottom: usize, n: usize) {
        for _ in 0..n {
            self.visible.remove(row);
            self.visible.insert(bottom, Row::new(self.cols));
        }
    }

    /// Resize the grid. Columns are truncated/extended; rows likewise.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        if cols != self.cols {
            for row in &mut self.visible {
                row.resize(cols);
            }
            for row in &mut self.scrollback {
                row.resize(cols);
            }
            self.cols = cols;
        }
        if rows > self.rows {
            for _ in self.rows..rows {
                self.visible.push(Row::new(cols));
            }
        } else if rows < self.rows {
            self.visible.truncate(rows);
        }
        self.rows = rows;
        self.view_offset = 0;
    }

    pub fn scroll_to_bottom(&mut self) {
        self.view_offset = 0;
    }

    pub fn scroll_up_view(&mut self, n: usize) {
        self.view_offset = (self.view_offset + n).min(self.scrollback.len());
    }

    pub fn scroll_down_view(&mut self, n: usize) {
        self.view_offset = self.view_offset.saturating_sub(n);
    }
}
