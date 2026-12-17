//! `read_gsheet` through `dbdcx-driver`, against the fake API of tests/fake.rs. The expected results are those of
//! test/sql/read_gsheet.test and types.test of duckdb_gsheets (https://github.com/evidence-dev/duckdb_gsheets, MIT
//! license, Copyright 2018-2024 Stichting DuckDB Foundation), with DuckDB's text of doubles, e.g. `30.0`.

mod fake;

use std::cell::RefCell;
use std::sync::{Arc, LazyLock};

use dbdcx::arrow_array::cast::AsArray;
use dbdcx::arrow_array::types::Float64Type;
use dbdcx::arrow_array::{Array, StringArray};
use dbdcx::arrow_schema::DataType;
use dbdcx_driver::{Argument, Call, Extension, Host, HttpRequest, HttpResponse, Kind, Output, Result};

use fake::{API_KEY, SPREADSHEET, TOKEN};

static GSHEETS: LazyLock<Extension> = LazyLock::new(|| {
    let path = std::env::var_os("GSHEETS_WASM").expect("GSHEETS_WASM is set by bazel test");
    Extension::load_file(path).unwrap()
});

const API: &str = "https://sheets.googleapis.com/v4/";

/// The parameters of `read_gsheet` in their order.
const PARAMETERS: [&str; 8] = [
    "spreadsheet",
    "token",
    "sheet",
    "range",
    "header",
    "all_varchar",
    "api_key",
    "api_url",
];

/// The fake API at the URL of the real one. It keeps the requests.
#[derive(Default)]
struct Api {
    requests: RefCell<Vec<HttpRequest>>,
}

impl Host for Api {
    fn http(&self, request: HttpRequest) -> Result<HttpResponse> {
        self.requests.borrow_mut().push(request.clone());
        let Some(path) = request.url.strip_prefix(API) else {
            panic!("a request to another URL: {}", request.url);
        };
        let response = fake::respond(&request.method, &format!("/v4/{path}"), &request.headers);
        Ok(HttpResponse {
            status: response.status,
            headers: vec![("Content-Type".into(), "application/json; charset=UTF-8".into())],
            body: response.body,
        })
    }
}

/// An argument by its parameter.
#[derive(Clone, Copy)]
enum Value<'a> {
    Text(&'a str),
    Bool(bool),
}

use Value::{Bool, Text};

/// Runs `read_gsheet` with these arguments, by their names, and the token unless they have one. Arguments before the
/// last one given are NULL if they are not; those after it are left out.
fn read_with(api: &Api, arguments: &[(&str, Value)]) -> Result<Output> {
    let mut named = arguments.to_vec();
    if !named.iter().any(|(name, _)| *name == "token") {
        named.push(("token", Text(TOKEN)));
    }
    let value = |parameter: &&str| {
        named
            .iter()
            .find(|(name, _)| name == parameter)
            .map(|(_, value)| *value)
    };
    let last = PARAMETERS
        .iter()
        .rposition(|parameter| value(parameter).is_some())
        .unwrap();
    let mut call = Call::new(Kind::Table, "read_gsheet");
    call.arguments = PARAMETERS[..=last]
        .iter()
        .map(|parameter| match value(parameter) {
            Some(Text(text)) => Argument::Text(text.into()),
            Some(Bool(flag)) => Argument::Boolean(flag),
            None => Argument::Constant(Arc::new(StringArray::from(vec![None::<&str>]))),
        })
        .collect();
    let output = GSHEETS.run(&call, api)?;
    assert_eq!(output.live_http_requests, 0, "every request was dropped");
    Ok(output)
}

fn read(arguments: &[(&str, Value)]) -> Result<Output> {
    read_with(&Api::default(), arguments)
}

fn error(arguments: &[(&str, Value)]) -> String {
    read(arguments).unwrap_err().0
}

/// The values as DuckDB shows them, None for NULL.
fn rows(output: &Output) -> Vec<Vec<Option<String>>> {
    let mut rows = Vec::new();
    for batch in output.batches().unwrap() {
        for row in 0..batch.num_rows() {
            let value = |column: &Arc<dyn Array>| {
                (!column.is_null(row)).then(|| match column.data_type() {
                    DataType::Float64 => format!("{:?}", column.as_primitive::<Float64Type>().value(row)),
                    DataType::Boolean => column.as_boolean().value(row).to_string(),
                    _ => column.as_string::<i32>().value(row).to_owned(),
                })
            };
            rows.push(batch.columns().iter().map(value).collect());
        }
    }
    rows
}

/// Rows of expected values, `NULL` for NULL.
fn expected(rows: &[&[&str]]) -> Vec<Vec<Option<String>>> {
    let value = |text: &&str| (*text != "NULL").then(|| text.to_string());
    rows.iter().map(|row| row.iter().map(value).collect()).collect()
}

fn url(rest: &str) -> String {
    format!("https://docs.google.com/spreadsheets/d/{SPREADSHEET}/edit{rest}")
}

const PEOPLE: &[&[&str]] = &[
    &["Alice", "30.0", "Toronto"],
    &["Bob", "25.0", "New York"],
    &["Charlie", "45.0", "Chicago"],
    &["Drake", "NULL", "NULL"],
    &["NULL", "NULL", "NULL"],
    &["Archie", "99.0", "NULL"],
];

const A2_B7: &[&[&str]] = &[
    &["Bob", "25.0"],
    &["Charlie", "45.0"],
    &["Drake", "NULL"],
    &["NULL", "NULL"],
    &["Archie", "99.0"],
];

#[test]
fn reads_the_first_sheet_by_id_or_url() {
    let result = read(&[("spreadsheet", Text(SPREADSHEET)), ("header", Bool(true))]).unwrap();
    assert_eq!(result.columns(), ["name", "age", "city"]);
    assert_eq!(rows(&result), expected(PEOPLE));
    let result = read(&[("spreadsheet", Text(&url("#gid=0"))), ("header", Bool(true))]).unwrap();
    assert_eq!(rows(&result), expected(PEOPLE));
}

#[test]
fn reads_a_sheet_by_name() {
    let result = read(&[("spreadsheet", Text(SPREADSHEET)), ("sheet", Text("Sheet2"))]).unwrap();
    assert_eq!(result.columns(), ["code", "high", "low", "city", "region"]);
    let first = expected(&[
        &["AGA", "57.5", "27.0", "Agana GU", "Pacific"],
        &["ALB", "49.0", "21.5", "Albany NY", "Northeast"],
        &["ABQ", "30.0", "15.5", "Albuquerque NM", "Southwest"],
        &["ANC", "26.5", "26.0", "Anchorage AK", "Pacific"],
        &["ATL", "53.0", "14.5", "Atlanta GA", "Southeast"],
        &["BAL", "19.0", "11.0", "Baltimore MD", "Mid-Atlantic"],
        &["BOI", "19.5", "15.0", "Boise ID", "Northwest"],
        &["BOS", "35.5", "23.0", "Boston MA", "Northeast"],
        &["BNY", "56.0", "24.5", "Brooklyn NY", "Northeast"],
        &["BUF", "32.5", "23.0", "Buffalo NY", "Northeast"],
    ]);
    assert_eq!(rows(&result)[..10], first);
}

#[test]
fn reads_a_range() {
    let sheet1 = [("spreadsheet", Text(SPREADSHEET)), ("sheet", Text("Sheet1"))];
    let result = read(&[&sheet1[..], &[("range", Text("A2:B7")), ("header", Bool(false))]].concat()).unwrap();
    assert_eq!(result.columns(), ["column1", "column2"]);
    assert_eq!(
        rows(&result),
        expected(&[&["Alice", "30.0"], A2_B7[0], A2_B7[1], A2_B7[2], A2_B7[3], A2_B7[4]])
    );
    let result = read(&[&sheet1[..], &[("range", Text("A2:B7"))]].concat()).unwrap();
    assert_eq!(result.columns(), ["Alice", "30"]);
    assert_eq!(rows(&result), expected(A2_B7));
}

#[test]
fn reads_a_range_of_the_sheet_argument() {
    for (sheet, range) in [
        ("'Sheet1!'", Some("A2:B7")),
        ("'Sheet1!'!A2:B7", None),
        ("Sheet1!A2:B7", None),
    ] {
        let mut arguments = vec![("spreadsheet", Text(SPREADSHEET)), ("sheet", Text(sheet))];
        arguments.extend(range.map(|range| ("range", Text(range))));
        assert_eq!(rows(&read(&arguments).unwrap()), expected(A2_B7), "{sheet}");
    }
}

#[test]
fn reads_a_single_value() {
    let a2 = [
        ("spreadsheet", Text(SPREADSHEET)),
        ("sheet", Text("Sheet1")),
        ("range", Text("A2")),
    ];
    let result = read(&a2).unwrap();
    assert_eq!(result.columns(), ["Alice"]);
    assert!(result.run.outputs.is_empty());
    let result = read(&[&a2[..], &[("header", Bool(false))]].concat()).unwrap();
    assert_eq!(rows(&result), expected(&[&["Alice"]]));
}

#[test]
fn reads_the_range_of_the_url() {
    let result = read(&[("spreadsheet", Text(&url("?gid=0#gid=0&range=B1:C7")))]).unwrap();
    assert_eq!(result.columns(), ["age", "city"]);
    let expected = expected(&[
        &["30.0", "Toronto"],
        &["25.0", "New York"],
        &["45.0", "Chicago"],
        &["NULL", "NULL"],
        &["NULL", "NULL"],
        &["99.0", "NULL"],
    ]);
    assert_eq!(rows(&result), expected);
}

#[test]
fn the_arguments_win_over_the_url() {
    let spreadsheet = ("spreadsheet", Text(&url("?gid=644613997#gid=644613997&range=A1:A3")));
    let result = read(&[spreadsheet, ("sheet", Text("Sheet1")), ("range", Text("A1:B3"))]).unwrap();
    assert_eq!(result.columns(), ["name", "age"]);
    let result = read(&[spreadsheet, ("sheet", Text("Sheet1!B1:C2")), ("range", Text("A1:B2"))]).unwrap();
    assert_eq!(result.columns(), ["name", "age"]);
    let result = read(&[spreadsheet, ("sheet", Text("Sheet1!B1:C2"))]).unwrap();
    assert_eq!(result.columns(), ["age", "city"]);
}

#[test]
fn numbers_are_doubles() {
    let result = read(&[("spreadsheet", Text(SPREADSHEET))]).unwrap();
    let age = result.one_batch().unwrap().column(1).clone();
    assert_eq!(age.data_type(), &DataType::Float64);
    let ages: Vec<_> = age.as_primitive::<Float64Type>().iter().collect();
    assert_eq!(ages, [Some(30.0), Some(25.0), Some(45.0), None, None, Some(99.0)]);
}

#[test]
fn empty_cells_are_null() {
    // Issue 34 of upstream: an empty cell in a column of numbers
    let result = read(&[("spreadsheet", Text(&url("?gid=732080485#gid=732080485")))]).unwrap();
    let expected_rows = expected(&[
        &["1.0", "value1", "blabla1"],
        &["2.0", "value2", "blabla2"],
        &["3.0", "value3", "blabla3"],
        &["NULL", "value4", "blabla4"],
    ]);
    assert_eq!(rows(&result), expected_rows);
}

#[test]
fn blanks_do_not_hide_columns() {
    // Issue 47 of upstream: blanks in the first row
    let result = read(&[("spreadsheet", Text(&url("?gid=1746330494#gid=1746330494")))]).unwrap();
    let expected_rows = expected(&[
        &["woot", "blah", "NULL", "NULL"],
        &["more wooting", "more blah", "NULL", "should get this!"],
    ]);
    assert_eq!(rows(&result), expected_rows);

    // Missing cells, with booleans and doubles
    let result = read(&[("spreadsheet", Text(&url("?gid=1961167280#gid=1961167280")))]).unwrap();
    let expected_rows = expected(&[
        &["woot", "blah", "NULL", "NULL", "true", "123.0", "should get this!"],
        &[
            "more wooting",
            "more blah",
            "should handle blank to the right",
            "NULL",
            "NULL",
            "NULL",
            "NULL",
        ],
        &[
            "more wooting",
            "more blah",
            "NULL",
            "NULL",
            "false",
            "456.789",
            "should get this!",
        ],
    ]);
    assert_eq!(rows(&result), expected_rows);

    // Missing names in the header
    let result = read(&[("spreadsheet", Text(&url("?gid=1108445818#gid=1108445818")))]).unwrap();
    assert_eq!(result.columns(), ["first", "second", "column3", "fourth"]);
    let expected_rows = expected(&[
        &["woot", "blah", "NULL", "should get this!"],
        &["more wooting", "more blah", "NULL", "should get this!"],
    ]);
    assert_eq!(rows(&result), expected_rows);
}

#[test]
fn a_header_without_rows_has_columns() {
    let result = read(&[("spreadsheet", Text(SPREADSHEET)), ("sheet", Text("62-header_only"))]).unwrap();
    assert_eq!(result.columns(), ["a", "b"]);
    assert!(result.run.outputs.is_empty());
}

#[test]
fn an_empty_range_is_an_error() {
    let error = error(&[("spreadsheet", Text(SPREADSHEET)), ("sheet", Text("62-empty"))]);
    assert_eq!(error, "Range '62-empty'!A1:Z1000 is empty");
}

#[test]
fn types_are_inferred_from_the_first_row() {
    let sheet = ("spreadsheet", Text(&url("?gid=1295634987#gid=1295634987")));
    let result = read(&[sheet]).unwrap();
    let batch = &result.batches().unwrap()[0];
    let types: Vec<_> = batch
        .schema()
        .fields()
        .iter()
        .map(|field| field.data_type().clone())
        .collect();
    // `1.80E+308` is too large for a double, and for `std::stod` of upstream: Varchar, as in its types.test
    let (bool, double, varchar) = (DataType::Boolean, DataType::Float64, DataType::Utf8);
    let expected_types = [
        &bool, &double, &double, &double, &varchar, &varchar, &varchar, &double, &varchar,
    ];
    assert_eq!(types.iter().collect::<Vec<_>>(), expected_types);
    let expected_rows = expected(&[
        &[
            "false",
            "-128.0",
            "-9.22337e18",
            "-1.70141e38",
            "5877642-06-25 (BC)",
            "0:00:00",
            "290309-12-22 (BC) 00:00:00",
            "-3.4e38",
            "-1.80E+308",
        ],
        &[
            "true",
            "127.0",
            "9.223372036854776e18",
            "1.7014118346046923e38",
            "5881580-07-10",
            "24:00:00",
            "294247-01-10 04:00:54.775806",
            "3.4e38",
            "1.80E+308",
        ],
    ]);
    assert_eq!(rows(&result), expected_rows);

    // all_varchar keeps the text
    let result = read(&[sheet, ("all_varchar", Bool(true))]).unwrap();
    let expected_rows = expected(&[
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
    ]);
    assert_eq!(rows(&result), expected_rows);
}

#[test]
fn a_later_value_of_another_type_is_an_error() {
    let error = error(&[
        ("spreadsheet", Text(SPREADSHEET)),
        ("sheet", Text("not a number later")),
    ]);
    assert_eq!(
        error,
        "Could not convert string 'three' to DOUBLE in column n, row 3 of the result"
    );
}

#[test]
fn flags_can_be_text() {
    let arguments = [
        ("spreadsheet", Text(SPREADSHEET)),
        ("range", Text("A2:B7")),
        ("header", Text("false")),
        ("all_varchar", Text("true")),
    ];
    let result = read(&arguments).unwrap();
    assert_eq!(rows(&result)[0], expected(&[&["Alice", "30"]])[0]);
    let error = error(&[("spreadsheet", Text(SPREADSHEET)), ("header", Text("yes"))]);
    assert_eq!(error, "header must be true or false");
}

#[test]
fn many_rows_become_many_outputs() {
    let result = read(&[("spreadsheet", Text(SPREADSHEET)), ("sheet", Text("numbers"))]).unwrap();
    assert_eq!(result.columns(), ["n", "name"]);
    let rows = rows(&result);
    assert_eq!(rows.len(), fake::NUMBERS);
    for (n, row) in rows.iter().enumerate() {
        assert_eq!(row, &[Some(format!("{n}.0")), Some(format!("the name of number {n}"))]);
    }
    assert!(result.run.outputs.len() > 1);
    assert_eq!(result.progress(), fake::NUMBERS as u64);
}

#[test]
fn requests_have_only_the_authorization_header() {
    let api = Api::default();
    read_with(&api, &[("spreadsheet", Text(SPREADSHEET))]).unwrap();
    let requests = api.requests.take();
    // Planning finds the sheet and reads the range, the execution reads it again
    let urls: Vec<_> = requests.iter().map(|request| request.url.as_str()).collect();
    let values = format!("{API}spreadsheets/{SPREADSHEET}/values/%27Sheet1%27");
    let sheets = format!("{API}spreadsheets/{SPREADSHEET}?fields=sheets.properties%28sheetId%2Ctitle%2Cindex%29");
    assert_eq!(urls, [&sheets, &values, &values]);
    for request in &requests {
        assert_eq!(request.method, "GET");
        assert_eq!(request.headers, [("Authorization".into(), format!("Bearer {TOKEN}"))]);
        assert!(request.body.is_empty());
    }
}

#[test]
fn a_public_sheet_is_read_with_an_api_key() {
    let api = Api::default();
    let arguments = [
        ("spreadsheet", Text(SPREADSHEET)),
        ("token", Text("")),
        ("api_key", Text(API_KEY)),
    ];
    let result = read_with(&api, &arguments).unwrap();
    assert_eq!(rows(&result), expected(PEOPLE));
    for request in api.requests.take() {
        assert!(request.headers.is_empty(), "{:?}", request.headers);
        assert!(request.url.ends_with(&format!("key={API_KEY}")), "{}", request.url);
    }
}

#[test]
fn errors_are_reported_when_the_query_is_planned() {
    let spreadsheet = ("spreadsheet", Text(SPREADSHEET));
    assert_eq!(
        error(&[spreadsheet, ("token", Text(""))]),
        "read_gsheet needs a token, an OAuth access token, or for a public sheet an api_key"
    );
    let unauthorized = error(&[spreadsheet, ("token", Text("expired"))]);
    assert!(
        unauthorized.starts_with("Google Sheets API error (401): Request is missing required authentication"),
        "{unauthorized}"
    );
    assert_eq!(
        error(&[("spreadsheet", Text("missing"))]),
        "Google Sheets API error (404): Requested entity was not found."
    );
    assert_eq!(
        error(&[spreadsheet, ("sheet", Text("Missing"))]),
        "Sheet not found: Missing"
    );
    assert_eq!(error(&[("spreadsheet", Text(&url("#gid=42")))]), "Sheet not found: 42");
    assert_eq!(
        error(&[("spreadsheet", Text("https://example.com/sheet"))]),
        "Invalid Google Sheets URL or ID"
    );
}
