// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::table::{Column, ColumnSort, DataTable, TableDelegate, TableState};
use component::{Sizable, h_flex};
use gpui_kit::*;

pub struct TableColumn<T> {
    pub column: Column,
    pub compare: Option<fn(&T, &T) -> std::cmp::Ordering>,
    pub cell: fn(&T, &mut Window, &mut App) -> AnyElement,
}

pub struct Rows<T> {
    columns: Vec<TableColumn<T>>,
    rows: Vec<T>,
    order: Vec<usize>,
}

impl<T> Rows<T> {
    pub fn new(columns: Vec<TableColumn<T>>, rows: Vec<T>) -> Self {
        Self { columns, rows, order: vec![] }
    }
}

impl<T: 'static> TableDelegate for Rows<T> {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, index: usize, _: &App) -> Column {
        let spec = &self.columns[index];
        if spec.compare.is_some() { spec.column.clone().sortable() } else { spec.column.clone() }
    }
    fn perform_sort(&mut self, column: usize, sort: ColumnSort, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        self.order.clear();
        if sort != ColumnSort::Default
            && let Some(compare) = self.columns[column].compare
        {
            self.order.extend(0..self.rows.len());
            self.order.sort_by(|&a, &b| {
                let order = compare(&self.rows[a], &self.rows[b]);
                if sort == ColumnSort::Descending { order.reverse() } else { order }
            });
        }
        cx.notify();
    }
    fn render_td(&mut self, row: usize, column: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let index = self.order.get(row).copied().unwrap_or(row);
        (self.columns[column].cell)(&self.rows[index], window, cx)
    }
}

pub fn table_panel<D: TableDelegate>(state: &Entity<TableState<D>>, cx: &App) -> DataTable<D> {
    DataTable::new(state).bordered(true).with_size(crate::settings_page::row_height(cx))
}

pub fn row_actions(actions: Vec<AnyElement>) -> Div {
    h_flex().flex_nowrap().flex_shrink_0().gap_1().children(actions)
}
