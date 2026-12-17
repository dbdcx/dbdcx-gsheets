//! The Google Sheets API v4: the sheets of a spreadsheet, and the values of a range.
//!
//! Requests have no headers but `Authorization` with a token, so a browser sends a request with an API key without a
//! preflight, and one with a token with one (docs/gsheets.md, Browsers).

use dbdcx::Error;
use dbdcx::functions::HostContext;
use dbdcx::runtime::http::{Request, Response};
use dbdcx::runtime::logging::Level;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::input::percent_encode;
use crate::log;

/// The API, unless the call names another one.
pub const API_URL: &str = "https://sheets.googleapis.com/v4";
/// Only what finding a sheet needs, of the properties of a spreadsheet.
const SHEET_FIELDS: &str = "sheets.properties(sheetId,title,index)";
/// The bytes of an unexpected response that the log gets
const LOGGED_BODY: usize = 1024;

/// Where the API is and how requests authenticate. Workers get it in the state of their task.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Client {
    /// Without a slash at the end
    pub url: String,
    /// An OAuth access token, sent as `Authorization: Bearer`
    pub token: Option<String>,
    /// An API key, sent as the parameter `key`; for sheets that anyone with the link can view
    pub key: Option<String>,
}

#[derive(Deserialize)]
struct Spreadsheet {
    #[serde(default)]
    sheets: Vec<Sheet>,
}

#[derive(Deserialize)]
struct Sheet {
    properties: SheetProperties,
}

/// The API leaves out fields with their default value, e.g. `index` 0.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SheetProperties {
    #[serde(default)]
    pub sheet_id: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub index: i64,
}

/// The cells of a range: rows of their formatted values. The API leaves out empty rows and cells at the end.
#[derive(Deserialize)]
pub struct ValueRange {
    /// The range in A1 notation, with the end of the sheet if the range was open
    #[serde(default)]
    pub range: String,
    #[serde(default)]
    values: Vec<Vec<Value>>,
}

/// The error of a response.
#[derive(Deserialize)]
struct ErrorResponse {
    error: ErrorDetails,
}

#[derive(Deserialize)]
struct ErrorDetails {
    message: String,
}

impl Client {
    /// The sheets of a spreadsheet, with their ids, titles and positions.
    pub async fn sheets(&self, spreadsheet: &str, cx: &HostContext) -> Result<Vec<SheetProperties>, Error> {
        let path = format!("/spreadsheets/{}", percent_encode(spreadsheet));
        let spreadsheet: Spreadsheet = self.get(&path, &[("fields", SHEET_FIELDS)], cx).await?;
        Ok(spreadsheet.sheets.into_iter().map(|sheet| sheet.properties).collect())
    }

    /// The values of a range in A1 notation.
    pub async fn values(&self, spreadsheet: &str, range: &str, cx: &HostContext) -> Result<ValueRange, Error> {
        let path = format!(
            "/spreadsheets/{}/values/{}",
            percent_encode(spreadsheet),
            percent_encode(range)
        );
        self.get(&path, &[], cx).await
    }

    async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        parameters: &[(&str, &str)],
        cx: &HostContext,
    ) -> Result<T, Error> {
        let mut url = format!("{}{path}", self.url);
        let key = self.key.as_deref().map(|key| ("key", key));
        for (at, (name, value)) in parameters.iter().copied().chain(key).enumerate() {
            let separator = if at == 0 { '?' } else { '&' };
            url.push_str(&format!("{separator}{name}={}", percent_encode(value)));
        }
        let mut request = Request::get(url);
        if let Some(token) = &self.token {
            request
                .headers
                .push(("Authorization".into(), format!("Bearer {token}")));
        }
        let response = cx.http(request).await?;
        if response.status != 200 {
            return Err(api_error(&response));
        }
        serde_json::from_slice(&response.body).map_err(|_| unexpected(&response))
    }
}

impl ValueRange {
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// The rows as text: formatted values are texts, other values become the text that the sheet shows.
    pub fn into_rows(self) -> Vec<Vec<String>> {
        let text = |value: Value| match value {
            Value::String(text) => text,
            Value::Bool(true) => "TRUE".into(),
            Value::Bool(false) => "FALSE".into(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        let row = |row: Vec<Value>| row.into_iter().map(text).collect();
        self.values.into_iter().map(row).collect()
    }
}

/// The error that the API describes in the response, like upstream: `Google Sheets API error (404): ...`.
fn api_error(response: &Response) -> Error {
    match serde_json::from_slice::<ErrorResponse>(&response.body) {
        Ok(ErrorResponse { error }) => Error::new(format!(
            "Google Sheets API error ({}): {}",
            response.status, error.message
        )),
        Err(_) => unexpected(response),
    }
}

/// A response that is not of the API, e.g. the page of a proxy. Its body is for those who run the host, not for users.
fn unexpected(response: &Response) -> Error {
    let body = &response.body[..response.body.len().min(LOGGED_BODY)];
    let body = String::from_utf8_lossy(body);
    log(
        Level::Error,
        "unexpected-response",
        json!({"status": response.status, "body": body}),
    );
    Error::new(format!(
        "unexpected response of the Google Sheets API with HTTP {}",
        response.status
    ))
}
