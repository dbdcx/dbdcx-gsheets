//! What the arguments say about the cells to read: the spreadsheet as a URL or an id, the sheet by its name or by the
//! gid of the URL, and the range.
//!
//! Translated from `gsheets_utils.cpp` and `ReadSheetBind` of duckdb_gsheets
//! (https://github.com/evidence-dev/duckdb_gsheets), MIT license, Copyright 2018-2024 Stichting DuckDB Foundation.

use dbdcx::Error;

/// What the URL of a spreadsheet begins with, after the scheme.
const URL: &str = "docs.google.com/spreadsheets/d/";

/// The spreadsheet, the sheet and the range that a URL or an id names.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Spreadsheet {
    pub id: String,
    /// `gid=` of the URL: the id of a sheet
    pub gid: Option<i64>,
    /// `range=` of the URL, e.g. `B1:C7`
    pub range: Option<String>,
}

impl Spreadsheet {
    /// An id is anything without a slash. A URL has the id after `/d/`, and can name a sheet with `gid=` and a range
    /// with `range=`, also in its fragment.
    pub fn parse(input: &str) -> Result<Self, Error> {
        if input.is_empty() {
            return Err(Error::new("read_gsheet needs a spreadsheet, its URL or its id"));
        }
        if !input.contains('/') {
            return Ok(Self {
                id: input.to_owned(),
                ..Self::default()
            });
        }
        let invalid = || Error::new("Invalid Google Sheets URL or ID");
        if !input.contains(URL) {
            return Err(invalid());
        }
        let id = after(input, "/d/", |c| c.is_ascii_alphanumeric() || c == '-' || c == '_').ok_or_else(invalid)?;
        let gid = after(input, "gid=", |c| c.is_ascii_digit());
        let gid = match gid {
            Some(gid) => Some(gid.parse().map_err(|_| Error::new(format!("Sheet not found: {gid}")))?),
            None => None,
        };
        let range = after(input, "range=", |c| c != '&').map(percent_decode);
        Ok(Self {
            id: id.to_owned(),
            gid,
            range,
        })
    }
}

/// The first non-empty run of characters that are `allowed` after `marker`, like the regular expressions of upstream.
fn after<'a>(input: &'a str, marker: &str, allowed: impl Fn(char) -> bool) -> Option<&'a str> {
    input.match_indices(marker).find_map(|(at, _)| {
        let rest = &input[at + marker.len()..];
        let end = rest.find(|c| !allowed(c)).unwrap_or(rest.len());
        (end > 0).then(|| &rest[..end])
    })
}

/// The sheet argument: a name, or a name and a range in A1 notation, e.g. `Sheet1!A2:B7`. A name in single quotes can
/// have a `!` of its own, e.g. `'Sheet1!'!A2:B7`.
pub fn split_sheet(sheet: &str) -> (String, Option<String>) {
    let (name, range) = match sheet.strip_prefix('\'') {
        Some(quoted) => match quoted.split_once('\'') {
            Some((name, rest)) => (name, rest.strip_prefix('!')),
            None => (sheet, None),
        },
        None => match sheet.split_once('!') {
            Some((name, range)) => (name, Some(range)),
            None => (sheet, None),
        },
    };
    (
        name.to_owned(),
        range.filter(|range| !range.is_empty()).map(str::to_owned),
    )
}

/// The range in A1 notation for the API: the name of the sheet in single quotes, so that it can have any characters,
/// and the cells, if there is a range.
pub fn a1_range(sheet: &str, range: Option<&str>) -> String {
    let sheet = format!("'{}'", sheet.replace('\'', "''"));
    match range {
        Some(range) => format!("{sheet}!{range}"),
        None => sheet,
    }
}

/// Encodes a text for a path segment or a parameter of a URL.
pub fn percent_encode(value: &str) -> String {
    let encode = |byte: u8| match byte {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => char::from(byte).to_string(),
        _ => format!("%{byte:02X}"),
    };
    value.bytes().map(encode).collect()
}

/// Decodes `%XX`; leaves what is not such an escape as it is.
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escape = bytes.get(at + 1..at + 3).filter(|_| bytes[at] == b'%');
        match escape.and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()) {
            Some(byte) => {
                decoded.push(byte);
                at += 3;
            }
            None => {
                decoded.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "11QdEasMWbETbFVxry-SsD8jVcdYIT1zBQszcF84MdE8";

    #[test]
    fn an_id_is_anything_without_a_slash() {
        assert_eq!(Spreadsheet::parse(ID).unwrap().id, ID);
        assert_eq!(Spreadsheet::parse("gid=1").unwrap().gid, None);
        assert!(Spreadsheet::parse("").is_err());
    }

    #[test]
    fn a_url_has_the_id_the_sheet_and_the_range() {
        let url = format!("https://docs.google.com/spreadsheets/d/{ID}/edit");
        let expected = Spreadsheet {
            id: ID.into(),
            ..Spreadsheet::default()
        };
        assert_eq!(Spreadsheet::parse(&url).unwrap(), expected);
        let url = format!("https://docs.google.com/spreadsheets/d/{ID}/edit?gid=644613997#gid=644613997");
        assert_eq!(Spreadsheet::parse(&url).unwrap().gid, Some(644613997));
        let url = format!("https://docs.google.com/spreadsheets/d/{ID}/edit?gid=0#gid=0&range=B1:C7");
        let parsed = Spreadsheet::parse(&url).unwrap();
        assert_eq!((parsed.gid, parsed.range.as_deref()), (Some(0), Some("B1:C7")));
        let url = format!("https://docs.google.com/spreadsheets/d/{ID}/edit#range=B1%3AC7&gid=3");
        let parsed = Spreadsheet::parse(&url).unwrap();
        assert_eq!((parsed.gid, parsed.range.as_deref()), (Some(3), Some("B1:C7")));
    }

    #[test]
    fn other_urls_are_an_error() {
        let error = Spreadsheet::parse("https://example.com/spreadsheets/d/abc").unwrap_err();
        assert_eq!(error.0, "Invalid Google Sheets URL or ID");
        assert!(Spreadsheet::parse("https://docs.google.com/spreadsheets/d/").is_err());
    }

    #[test]
    fn a_sheet_can_have_a_range() {
        let split = |sheet| split_sheet(sheet);
        assert_eq!(split("Sheet1"), ("Sheet1".into(), None));
        assert_eq!(split("Sheet1!A2:B7"), ("Sheet1".into(), Some("A2:B7".into())));
        assert_eq!(split("'Sheet1!'"), ("Sheet1!".into(), None));
        assert_eq!(split("'Sheet1!'!A2:B7"), ("Sheet1!".into(), Some("A2:B7".into())));
        assert_eq!(split("'unclosed!A1"), ("'unclosed!A1".into(), None));
        assert_eq!(split("Sheet1!"), ("Sheet1".into(), None));
    }

    #[test]
    fn ranges_quote_the_sheet() {
        assert_eq!(a1_range("Sheet1", None), "'Sheet1'");
        assert_eq!(a1_range("Bob's!", Some("A1:B2")), "'Bob''s!'!A1:B2");
        assert_eq!(percent_encode("'Q 1'!A1:B2"), "%27Q%201%27%21A1%3AB2");
        assert_eq!(percent_decode("B1%3aC7%zz%"), "B1:C7%zz%");
    }
}
