//! A fake of the Google Sheets API v4 with one spreadsheet: the sheets that the tests of duckdb_gsheets read
//! (https://github.com/evidence-dev/duckdb_gsheets, test/sql/read_gsheet.test and types.test, MIT license, Copyright
//! 2018-2024 Stichting DuckDB Foundation), made up from their expected results, and a large one.
//!
//! It answers like the API: formatted values, without empty rows and cells at the end, the errors as JSON.

#![allow(dead_code)]

use std::sync::LazyLock;

use serde_json::{Value, json};

pub const SPREADSHEET: &str = "11QdEasMWbETbFVxry-SsD8jVcdYIT1zBQszcF84MdE8";
pub const TOKEN: &str = "the-access-token";
pub const API_KEY: &str = "the-api-key";
/// Rows of the sheet `numbers`
pub const NUMBERS: usize = 20_000;

/// The columns and rows of a new sheet.
const GRID: (usize, usize) = (26, 1000);

struct Sheet {
    id: i64,
    title: &'static str,
    rows: Vec<Vec<String>>,
}

fn sheet(id: i64, title: &'static str, rows: &[&[&str]]) -> Sheet {
    let rows = rows
        .iter()
        .map(|row| row.iter().map(|&cell| cell.into()).collect())
        .collect();
    Sheet { id, title, rows }
}

const PEOPLE: &[&[&str]] = &[
    &["name", "age", "city"],
    &["Alice", "30", "Toronto"],
    &["Bob", "25", "New York"],
    &["Charlie", "45", "Chicago"],
    &["Drake"],
    &[],
    &["Archie", "99"],
];

static SHEETS: LazyLock<Vec<Sheet>> = LazyLock::new(|| {
    let numbers = (0..NUMBERS).map(|n| vec![n.to_string(), format!("the name of number {n}")]);
    let numbers = std::iter::once(vec!["n".into(), "name".into()]).chain(numbers);
    vec![
        sheet(0, "Sheet1", PEOPLE),
        sheet(
            644613997,
            "Sheet2",
            &[
                &["code", "high", "low", "city", "region"],
                &["AGA", "57.5", "27", "Agana GU", "Pacific"],
                &["ALB", "49", "21.5", "Albany NY", "Northeast"],
                &["ABQ", "30", "15.5", "Albuquerque NM", "Southwest"],
                &["ANC", "26.5", "26", "Anchorage AK", "Pacific"],
                &["ATL", "53", "14.5", "Atlanta GA", "Southeast"],
                &["BAL", "19", "11", "Baltimore MD", "Mid-Atlantic"],
                &["BOI", "19.5", "15", "Boise ID", "Northwest"],
                &["BOS", "35.5", "23", "Boston MA", "Northeast"],
                &["BNY", "56", "24.5", "Brooklyn NY", "Northeast"],
                &["BUF", "32.5", "23", "Buffalo NY", "Northeast"],
                &["BUR", "40", "27.5", "Burbank CA", "Pacific"],
            ],
        ),
        sheet(5, "Sheet1!", PEOPLE),
        sheet(
            732080485,
            "34-blank-number",
            &[
                &["id", "value", "text"],
                &["1", "value1", "blabla1"],
                &["2", "value2", "blabla2"],
                &["3", "value3", "blabla3"],
                &["", "value4", "blabla4"],
            ],
        ),
        sheet(
            1746330494,
            "47-blanks-in-first-row",
            &[
                &["a", "b", "c", "d"],
                &["woot", "blah"],
                &["more wooting", "more blah", "", "should get this!"],
            ],
        ),
        sheet(
            1961167280,
            "47-missing-cells",
            &[
                &["a", "b", "c", "d", "flag", "number", "e"],
                &["woot", "blah", "", "", "TRUE", "123", "should get this!"],
                &["more wooting", "more blah", "should handle blank to the right"],
                &[
                    "more wooting",
                    "more blah",
                    "",
                    "",
                    "FALSE",
                    "456.789",
                    "should get this!",
                ],
            ],
        ),
        sheet(
            1108445818,
            "47-missing-headers",
            &[
                &["first", "second", "", "fourth"],
                &["woot", "blah", "", "should get this!"],
                &["more wooting", "more blah", "", "should get this!"],
            ],
        ),
        sheet(62, "62-header_only", &[&["a", "b"]]),
        sheet(63, "62-empty", &[]),
        sheet(
            1295634987,
            "types",
            &[
                &[
                    "bool",
                    "tinyint",
                    "bigint",
                    "hugeint",
                    "date",
                    "time",
                    "timestamp",
                    "float",
                    "double",
                ],
                &[
                    "FALSE",
                    "-128",
                    "-9.22337E+18",
                    "-1.70141E+38",
                    "5877642-06-25 (BC)",
                    "0:00:00",
                    "290309-12-22 (BC) 00:00:00",
                    "-3.40E+38",
                    "-1.80E+308",
                ],
                &[
                    "TRUE",
                    "127",
                    "9223372036854775807",
                    "170141183460469231731687303715884105727",
                    "5881580-07-10",
                    "24:00:00",
                    "294247-01-10 04:00:54.775806",
                    "3.40E+38",
                    "1.80E+308",
                ],
            ],
        ),
        sheet(7, "not a number later", &[&["n"], &["1"], &["2"], &["three"]]),
        Sheet {
            id: 8,
            title: "numbers",
            rows: numbers.collect(),
        },
    ]
});

/// A response of the fake.
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

fn json(status: u16, value: Value) -> Response {
    Response {
        status,
        body: value.to_string().into_bytes(),
    }
}

/// An error like those of the API.
fn error(status: u16, message: &str) -> Response {
    let reason = match status {
        400 => "INVALID_ARGUMENT",
        401 => "UNAUTHENTICATED",
        _ => "NOT_FOUND",
    };
    json(
        status,
        json!({"error": {"code": status, "message": message, "status": reason}}),
    )
}

/// Answers a request to the API. Its URL is that of the API from `/v4/` on, after any origin.
pub fn respond(method: &str, url: &str, headers: &[(String, String)]) -> Response {
    let Some((_, path)) = url.split_once("/v4/") else {
        return error(404, "not an URL of the API");
    };
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let parameters: Vec<_> = query.split('&').filter_map(|pair| pair.split_once('=')).collect();
    let parameter = |name: &str| {
        parameters
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| decode(value))
    };
    let authorization = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
        .map(|(_, value)| value.as_str());
    let token = authorization == Some(&format!("Bearer {TOKEN}"));
    if !token && parameter("key").as_deref() != Some(API_KEY) {
        return error(401, "Request is missing required authentication credential.");
    }
    if method != "GET" {
        return error(400, "only GET");
    }
    let segments: Vec<_> = path.split('/').collect();
    match segments.as_slice() {
        ["spreadsheets", id] if *id == SPREADSHEET => spreadsheet(),
        ["spreadsheets", id, "values", range] if *id == SPREADSHEET => values(&decode(range)),
        ["spreadsheets", ..] => error(404, "Requested entity was not found."),
        _ => error(404, "not an URL of the API"),
    }
}

/// The sheets. The API leaves out fields with their default value, e.g. the id and the index 0.
fn spreadsheet() -> Response {
    let property = |value: i64| (value != 0).then_some(value);
    let sheet = |(index, sheet): (i64, &Sheet)| {
        let mut properties = json!({"title": sheet.title});
        if let Some(id) = property(sheet.id) {
            properties["sheetId"] = id.into();
        }
        if let Some(index) = property(index) {
            properties["index"] = index.into();
        }
        json!({"properties": properties})
    };
    let sheets: Vec<_> = (0..).zip(SHEETS.iter()).map(sheet).collect();
    json(200, json!({"spreadsheetId": SPREADSHEET, "sheets": sheets}))
}

/// The values of a range: `Sheet1`, `'Sheet 1'!A2:B7`, `Sheet1!B:C`, `Sheet1!2:7` or `Sheet1!A2`.
fn values(range: &str) -> Response {
    let invalid = || error(400, &format!("Unable to parse range: {range}"));
    let (title, cells) = match range.strip_prefix('\'') {
        Some(quoted) => match quoted.split_once("'!") {
            Some((title, cells)) => (title.replace("''", "'"), Some(cells)),
            None => (quoted.strip_suffix('\'').unwrap_or(quoted).replace("''", "'"), None),
        },
        None => match range.split_once('!') {
            Some((title, cells)) => (title.into(), Some(cells)),
            None => (range.into(), None),
        },
    };
    let Some(sheet) = SHEETS.iter().find(|sheet| sheet.title == title) else {
        return invalid();
    };
    let (columns, rows) = (GRID.0, GRID.1.max(sheet.rows.len()));
    let (start, end) = match cells.map(|cells| cells.split_once(':').unwrap_or((cells, cells))) {
        Some((start, end)) => match (cell(start), cell(end)) {
            (Some((c0, r0)), Some((c1, r1))) => (
                (c0.unwrap_or(0), r0.unwrap_or(0)),
                (c1.unwrap_or(columns - 1), r1.unwrap_or(rows - 1)),
            ),
            _ => return invalid(),
        },
        None => ((0, 0), (columns - 1, rows - 1)),
    };
    let mut values: Vec<Vec<String>> = (start.1..=end.1)
        .map(|row| {
            let row = sheet.rows.get(row).map_or(&[][..], Vec::as_slice);
            let mut cells: Vec<_> = (start.0..=end.0)
                .map(|column| row.get(column).cloned().unwrap_or_default())
                .collect();
            while cells.last().is_some_and(String::is_empty) {
                cells.pop();
            }
            cells
        })
        .collect();
    while values.last().is_some_and(Vec::is_empty) {
        values.pop();
    }
    // Like the API: in quotes only if the title needs them
    let plain = title.chars().all(|c| c.is_ascii_alphanumeric()) && !title.starts_with(|c: char| c.is_ascii_digit());
    let title = if plain {
        title
    } else {
        format!("'{}'", title.replace('\'', "''"))
    };
    let range = format!(
        "{title}!{}{}:{}{}",
        letters(start.0),
        start.1 + 1,
        letters(end.0),
        end.1 + 1
    );
    let mut response = json!({"range": range, "majorDimension": "ROWS"});
    if !values.is_empty() {
        response["values"] = json!(values);
    }
    json(200, response)
}

/// The column and the row of a cell, from 0; either can be missing, e.g. in `B:C`.
fn cell(text: &str) -> Option<(Option<usize>, Option<usize>)> {
    let digits = text.find(|c: char| c.is_ascii_digit()).unwrap_or(text.len());
    let (column, row) = text.split_at(digits);
    let column = column.chars().try_fold(0, |number, c| {
        c.is_ascii_alphabetic()
            .then(|| number * 26 + (c.to_ascii_uppercase() as usize - 'A' as usize + 1))
    })?;
    let row = match row {
        "" => None,
        row => Some(row.parse::<usize>().ok()?.checked_sub(1)?),
    };
    Some((column.checked_sub(1), row))
}

fn letters(column: usize) -> String {
    let mut letters = String::new();
    let mut number = column + 1;
    while number > 0 {
        letters.insert(0, char::from(b'A' + ((number - 1) % 26) as u8));
        number = (number - 1) / 26;
    }
    letters
}

/// Decodes `%XX` and `+`.
fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes.get(at + 1..at + 3).and_then(|hex| std::str::from_utf8(hex).ok());
        match (bytes[at], hex.and_then(|hex| u8::from_str_radix(hex, 16).ok())) {
            (b'%', Some(byte)) => {
                decoded.push(byte);
                at += 3;
            }
            (b'+', _) => {
                decoded.push(b' ');
                at += 1;
            }
            (byte, _) => {
                decoded.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(decoded).unwrap()
}
