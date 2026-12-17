//! The columns of a range and its rows as Arrow: names from the header, types from the first row after it.
//!
//! The inference is that of `ReadSheetBind` and `ReadSheetFunction` of duckdb_gsheets
//! (https://github.com/evidence-dev/duckdb_gsheets), MIT license, Copyright 2018-2024 Stichting DuckDB Foundation.

use std::collections::HashSet;
use std::sync::Arc;

use dbdcx::Error;
use dbdcx::arrow_array::builder::{BooleanBuilder, Float64Builder, StringBuilder};
use dbdcx::arrow_array::{ArrayRef, RecordBatch};
use dbdcx::arrow_schema::{DataType, Field, Schema, SchemaRef};
use serde::{Deserialize, Serialize};

/// Rows per output, unless their texts reach `OUTPUT_BYTES` first.
const OUTPUT_ROWS: usize = 8 * 1024;
/// Bytes of text per output. An output must not exceed 16 MiB, and a cell has at most 50000 characters.
const OUTPUT_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum Type {
    Bool,
    Double,
    Varchar,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: Type,
}

/// The columns of the rows of a range. With a header, the first row has the names, and there are as many columns as it
/// or the first row after it has cells, whichever is more. Without one, the names are `column1`, `column2` and so on.
/// The type of a column is that of its value in the first row after the header: `TRUE` and `FALSE` are Bool, numbers
/// Double, everything else, also a missing value, Varchar.
pub fn infer(rows: &[Vec<String>], header: bool, all_varchar: bool) -> Vec<Column> {
    let header = header.then(|| rows.first()).flatten().map(Vec::as_slice);
    let first = rows.get(usize::from(header.is_some())).map_or(&[][..], Vec::as_slice);
    let width = first.len().max(header.map_or(0, <[String]>::len));
    let kind = |index: usize| match first.get(index) {
        _ if all_varchar => Type::Varchar,
        Some(value) if value == "TRUE" || value == "FALSE" => Type::Bool,
        Some(value) if is_number(value) => Type::Double,
        _ => Type::Varchar,
    };
    let names = names(header, width).into_iter().enumerate();
    names
        .map(|(index, name)| Column {
            name,
            kind: kind(index),
        })
        .collect()
}

/// The names of the first `width` columns: those of the header, if there is one, and `column<n>` for a column without
/// one. A name that another column has already gets a number, e.g. `price_1`.
pub fn names(header: Option<&[String]>, width: usize) -> Vec<String> {
    let mut used = HashSet::new();
    let name = |index: usize| {
        let name = header
            .and_then(|header| header.get(index))
            .filter(|name| !name.is_empty());
        unique(
            name.cloned().unwrap_or_else(|| format!("column{}", index + 1)),
            &mut used,
        )
    };
    (0..width).map(name).collect()
}

/// The name, or with a number if another column has it already, e.g. `price_1`.
fn unique(name: String, used: &mut HashSet<String>) -> String {
    let mut unique = name.clone();
    let mut number = 0;
    while !used.insert(unique.clone()) {
        number += 1;
        unique = format!("{name}_{number}");
    }
    unique
}

/// What `std::stod` reads completely, as upstream checks: also with spaces before it, `inf` and `nan`, not hexadecimal,
/// and not a number beyond the range of a double, e.g. `1.80E+308`, which is too large for `std::stod`.
fn is_number(value: &str) -> bool {
    number(value.trim_start()).is_some()
}

/// A number, finite unless it says `inf` or `nan`.
fn number(text: &str) -> Option<f64> {
    let number: f64 = text.parse().ok()?;
    let unsigned = text.trim_start_matches(['+', '-']).to_ascii_lowercase();
    (number.is_finite() || unsigned.starts_with("inf") || unsigned.starts_with("nan")).then_some(number)
}

pub fn schema(columns: &[Column]) -> Schema {
    let field = |column: &Column| {
        let data_type = match column.kind {
            Type::Bool => DataType::Boolean,
            Type::Double => DataType::Float64,
            Type::Varchar => DataType::Utf8,
        };
        Field::new(&column.name, data_type, true)
    };
    Schema::new(columns.iter().map(field).collect::<Vec<_>>())
}

/// A value of a Bool column, as DuckDB casts text to a boolean.
fn bool_value(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "t" | "yes" | "y" | "1" => Some(true),
        "false" | "f" | "no" | "n" | "0" => Some(false),
        _ => None,
    }
}

/// A value of a Double column, as DuckDB casts text to a double: also with spaces around it.
fn double_value(value: &str) -> Option<f64> {
    number(value.trim())
}

enum Builder {
    Bool(BooleanBuilder),
    Double(Float64Builder),
    Varchar(StringBuilder),
}

/// Collects rows into outputs. Empty cells and cells after the end of a row are NULL; cells after the last column are
/// not read.
pub struct BatchBuilder {
    columns: Vec<Column>,
    schema: SchemaRef,
    builders: Vec<Builder>,
    rows: usize,
    bytes: usize,
    /// The rows before this output, for errors
    before: usize,
}

impl BatchBuilder {
    pub fn new(columns: &[Column]) -> Self {
        let mut builder = Self {
            columns: columns.to_vec(),
            schema: Arc::new(schema(columns)),
            builders: Vec::new(),
            rows: 0,
            bytes: 0,
            before: 0,
        };
        builder.reset();
        builder
    }

    fn reset(&mut self) {
        let builder = |column: &Column| match column.kind {
            Type::Bool => Builder::Bool(BooleanBuilder::new()),
            Type::Double => Builder::Double(Float64Builder::new()),
            Type::Varchar => Builder::Varchar(StringBuilder::new()),
        };
        self.builders = self.columns.iter().map(builder).collect();
        self.before += self.rows;
        self.rows = 0;
        self.bytes = 0;
    }

    /// Adds a row; an error if a value does not have the type of its column.
    pub fn add(&mut self, row: &[String]) -> Result<(), Error> {
        for (index, builder) in self.builders.iter_mut().enumerate() {
            let value = row.get(index).filter(|value| !value.is_empty());
            let invalid = |value: &str, kind: &str| {
                let (column, row) = (&self.columns[index].name, self.before + self.rows + 1);
                Error::new(format!(
                    "Could not convert string '{value}' to {kind} in column {column}, row {row} of the result"
                ))
            };
            match builder {
                Builder::Bool(builder) => match value {
                    Some(value) => builder.append_value(bool_value(value).ok_or_else(|| invalid(value, "BOOLEAN"))?),
                    None => builder.append_null(),
                },
                Builder::Double(builder) => match value {
                    Some(value) => builder.append_value(double_value(value).ok_or_else(|| invalid(value, "DOUBLE"))?),
                    None => builder.append_null(),
                },
                Builder::Varchar(builder) => {
                    builder.append_option(value);
                    self.bytes += value.map_or(0, String::len);
                }
            }
        }
        self.rows += 1;
        Ok(())
    }

    pub fn is_full(&self) -> bool {
        self.rows >= OUTPUT_ROWS || self.bytes >= OUTPUT_BYTES
    }

    /// The rows since the last output.
    pub fn finish(&mut self) -> Result<RecordBatch, Error> {
        let finish = |builder: &mut Builder| -> ArrayRef {
            match builder {
                Builder::Bool(builder) => Arc::new(builder.finish()),
                Builder::Double(builder) => Arc::new(builder.finish()),
                Builder::Varchar(builder) => Arc::new(builder.finish()),
            }
        };
        let arrays = self.builders.iter_mut().map(finish).collect();
        let batch = RecordBatch::try_new(self.schema.clone(), arrays).map_err(|e| Error::new(e.to_string()))?;
        self.reset();
        Ok(batch)
    }
}

#[cfg(test)]
mod tests {
    use dbdcx::arrow_array::Array;
    use dbdcx::arrow_array::cast::AsArray;
    use dbdcx::arrow_array::types::Float64Type;

    use super::*;

    fn rows(rows: &[&[&str]]) -> Vec<Vec<String>> {
        rows.iter()
            .map(|row| row.iter().map(|&cell| cell.into()).collect())
            .collect()
    }

    fn columns(columns: &[Column]) -> Vec<(&str, Type)> {
        columns
            .iter()
            .map(|column| (column.name.as_str(), column.kind))
            .collect()
    }

    #[test]
    fn the_first_row_after_the_header_has_the_types() {
        let values = rows(&[&["name", "age", "ok"], &["Alice", "30", "TRUE"], &["Bob", "x", "maybe"]]);
        let expected = [("name", Type::Varchar), ("age", Type::Double), ("ok", Type::Bool)];
        assert_eq!(columns(&infer(&values, true, false)), expected);
        let expected = [
            ("column1", Type::Varchar),
            ("column2", Type::Varchar),
            ("column3", Type::Varchar),
        ];
        assert_eq!(columns(&infer(&values, false, false)), expected);
        assert!(
            infer(&values, true, true)
                .iter()
                .all(|column| column.kind == Type::Varchar)
        );
    }

    #[test]
    fn the_header_or_the_first_row_has_the_width() {
        let values = rows(&[&["a", "", "a"], &["1", "2", "3", "true"]]);
        let expected = [
            ("a", Type::Double),
            ("column2", Type::Double),
            ("a_1", Type::Double),
            ("column4", Type::Varchar),
        ];
        assert_eq!(columns(&infer(&values, true, false)), expected);
        let values = rows(&[&["a", "b", "c"], &["1"]]);
        let expected = [("a", Type::Double), ("b", Type::Varchar), ("c", Type::Varchar)];
        assert_eq!(columns(&infer(&values, true, false)), expected);
        assert_eq!(columns(&infer(&rows(&[&["a", "b"]]), true, false)).len(), 2);
    }

    #[test]
    fn numbers_are_what_stod_reads() {
        let numbers = [
            "30",
            "-1.5",
            "1e5",
            "-9.22337E+18",
            " 7",
            ".5",
            "inf",
            "-Infinity",
            "NaN",
        ];
        for number in numbers {
            assert!(is_number(number), "{number}");
        }
        for text in ["", "7 ", "1,234", "$5", "30%", "0x1A", "TRUE", "1.80E+308", "-1e400"] {
            assert!(!is_number(text), "{text}");
        }
    }

    #[test]
    fn values_have_the_type_of_their_column() {
        let columns = [
            Column {
                name: "n".into(),
                kind: Type::Double,
            },
            Column {
                name: "b".into(),
                kind: Type::Bool,
            },
            Column {
                name: "s".into(),
                kind: Type::Varchar,
            },
        ];
        let mut builder = BatchBuilder::new(&columns);
        for row in rows(&[&["1.5", "TRUE", "x"], &[" 2 ", "false"], &[], &["", "", ""]]) {
            builder.add(&row).unwrap();
        }
        let batch = builder.finish().unwrap();
        let numbers: Vec<_> = batch.column(0).as_primitive::<Float64Type>().iter().collect();
        assert_eq!(numbers, [Some(1.5), Some(2.0), None, None]);
        let flags: Vec<_> = batch.column(1).as_boolean().iter().collect();
        assert_eq!(flags, [Some(true), Some(false), None, None]);
        let texts: Vec<_> = batch.column(2).as_string::<i32>().iter().collect();
        assert_eq!(texts, [Some("x"), None, None, None]);

        builder.add(&rows(&[&["1", "t"]])[0]).unwrap();
        let error = builder.add(&rows(&[&["abc"]])[0]).unwrap_err();
        assert_eq!(
            error.0,
            "Could not convert string 'abc' to DOUBLE in column n, row 6 of the result"
        );
        assert_eq!(batch.column(2).null_count(), 3);
    }
}
