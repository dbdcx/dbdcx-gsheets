//! The table function `read_gsheet(spreadsheet, token, ...)`: reads a range of a Google Sheets spreadsheet with the
//! Google Sheets API.
//!
//! Planning finds the sheet and reads the range, for the names and the types of the columns. Execution reads the range
//! again and emits its rows. docs/gsheets.md has the arguments and the types. A port of the DuckDB extension
//! duckdb_gsheets (https://github.com/evidence-dev/duckdb_gsheets).

#![forbid(unsafe_code)]

mod api;
mod columns;
mod input;

use dbdcx::Error;
use dbdcx::arrow_buffer::Buffer;
use dbdcx::functions::{Description, Function, HostContext, Metadata, RunContext, TableWork, Unit, Worker};
use dbdcx::runtime::logging::{self, Level};
use serde::{Deserialize, Serialize};
use serde_json::json;

use api::Client;
use columns::{BatchBuilder, Column};
use input::Spreadsheet;

/// The arguments of a call.
struct Arguments {
    spreadsheet: Spreadsheet,
    client: Client,
    sheet: Option<String>,
    range: Option<String>,
    /// Whether the first row has the names of the columns; by default it has
    header: bool,
    all_varchar: bool,
}

/// What planning found out, for the execution. The plan data is this as JSON.
#[derive(Deserialize, Serialize)]
struct Plan {
    spreadsheet: String,
    /// The range in A1 notation, with the name of the sheet
    range: String,
    header: bool,
    columns: Vec<Column>,
    /// The rows without the header, an estimate for later executions
    rows: u64,
}

struct ReadGsheet;

/// Adds an event to the log of the host, for those who run it.
fn log(level: Level, topic: &str, json: serde_json::Value) {
    logging::log(level, topic, &json.to_string());
}

impl Arguments {
    fn new(metadata: &Metadata) -> Result<Self, Error> {
        // None for an argument that is NULL, also for an optional parameter that the call left out, or empty
        let text = |position: usize| {
            Ok::<_, Error>(
                metadata
                    .optional_string_argument(position)?
                    .filter(|value| !value.is_empty()),
            )
        };
        let spreadsheet = Spreadsheet::parse(&metadata.string_argument(0)?)?;
        let client = Client {
            url: text(7)?
                .unwrap_or_else(|| api::API_URL.into())
                .trim_end_matches('/')
                .into(),
            token: text(1)?,
            key: text(6)?,
        };
        if client.token.is_none() && client.key.is_none() {
            return Err(Error::new(
                "read_gsheet needs a token, an OAuth access token, or for a public sheet an api_key",
            ));
        }
        Ok(Self {
            spreadsheet,
            client,
            sheet: text(2)?,
            range: text(3)?,
            header: metadata.optional_boolean_argument(4)?.unwrap_or(true),
            all_varchar: metadata.optional_boolean_argument(5)?.unwrap_or(false),
        })
    }

    /// The range for the API: the sheet of the call, of the gid of the URL or the first one, and the range of the call,
    /// of the sheet argument or of the URL.
    async fn range(&self, cx: &HostContext) -> Result<String, Error> {
        let (name, range_of_sheet) = match &self.sheet {
            Some(sheet) => {
                let (name, range) = input::split_sheet(sheet);
                (Some(name), range)
            }
            None => (None, None),
        };
        let sheets = self.client.sheets(&self.spreadsheet.id, cx).await?;
        let sheet = match (&name, self.spreadsheet.gid) {
            (Some(name), _) => sheets.iter().find(|sheet| &sheet.title == name).ok_or(name.clone()),
            (None, Some(gid)) => sheets.iter().find(|sheet| sheet.sheet_id == gid).ok_or(gid.to_string()),
            (None, None) => sheets.iter().find(|sheet| sheet.index == 0).ok_or("0".into()),
        };
        let sheet = sheet.map_err(|sheet| Error::new(format!("Sheet not found: {sheet}")))?;
        let range = self.range.clone().or(range_of_sheet).or(self.spreadsheet.range.clone());
        Ok(input::a1_range(&sheet.title, range.as_deref()))
    }
}

impl Plan {
    /// The plan of a call that is executed.
    fn new(metadata: &Metadata) -> Result<Self, Error> {
        let plan = metadata.plan_data().ok_or("the call was not planned")?;
        serde_json::from_slice(plan).map_err(|e| Error::new(e.to_string()))
    }
}

impl Function for ReadGsheet {
    async fn describe_call(metadata: &Metadata, cx: &HostContext) -> Result<Description, Error> {
        let arguments = Arguments::new(metadata)?;
        let range = arguments.range(cx).await?;
        let values = arguments.client.values(&arguments.spreadsheet.id, &range, cx).await?;
        if values.is_empty() {
            // The range of the response has the end of the sheet
            let range = if values.range.is_empty() { &range } else { &values.range };
            return Err(Error::new(format!("Range {range} is empty")));
        }
        let rows = values.into_rows();
        let columns = columns::infer(&rows, arguments.header, arguments.all_varchar);
        let plan = Plan {
            spreadsheet: arguments.spreadsheet.id,
            range,
            header: arguments.header,
            rows: (rows.len() - usize::from(arguments.header)) as u64,
            columns,
        };
        let (spreadsheet, range, columns, rows) = (&plan.spreadsheet, &plan.range, plan.columns.len(), plan.rows);
        log(
            Level::Info,
            "planned",
            json!({"spreadsheet": spreadsheet, "range": range, "columns": columns, "rows": rows}),
        );
        let plan_data = serde_json::to_vec(&plan).map_err(|e| Error::new(e.to_string()))?;
        Ok(Description {
            plan_data: Some(plan_data),
            progress: Unit::Rows,
            ..Description::from_schema(&columns::schema(&plan.columns))?
        })
    }

    async fn run(metadata: &Metadata, scheduler: &mut RunContext) -> Result<(), Error> {
        scheduler.estimate(Plan::new(metadata)?.rows);
        scheduler
            .yield_work(TableWork::new(read).constant_state(metadata.bytes()).produces_output())
            .await?;
        Ok(())
    }
}

/// The only worker: reads the range again and emits its rows. The API returns a range in one response.
async fn read(metadata: &Buffer, worker: &mut Worker) -> Result<Vec<u8>, Error> {
    let metadata = Metadata::parse(metadata.to_vec())?;
    let client = Arguments::new(&metadata)?.client;
    let plan = Plan::new(&metadata)?;
    let rows = client.values(&plan.spreadsheet, &plan.range, worker).await?.into_rows();
    let mut rows = rows.iter();
    if plan.header
        && let Some(header) = rows.next()
    {
        let names: Vec<_> = plan.columns.iter().map(|column| column.name.clone()).collect();
        if columns::names(Some(header), names.len()) != names {
            return Err(Error::new(
                "the header of the range changed since the query was planned",
            ));
        }
    }
    let mut batch = BatchBuilder::new(&plan.columns);
    let mut read = 0;
    let mut rows = rows.peekable();
    while let Some(row) = rows.next() {
        batch.add(row)?;
        if batch.is_full() || rows.peek().is_none() {
            let output = batch.finish()?;
            worker.emit_rows(&output).await?;
            worker.progress(output.num_rows() as u64);
            read += output.num_rows();
        }
    }
    log(Level::Trace, "read", json!({"range": plan.range, "rows": read}));
    Ok(Vec::new())
}

dbdcx::export! {
    table "read_gsheet" => ReadGsheet,
}
