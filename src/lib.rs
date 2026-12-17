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
use dbdcx::arrow_array::Array;
use dbdcx::arrow_array::cast::AsArray;
use dbdcx::arrow_buffer::Buffer;
use dbdcx::functions::{Description, Function, HostContext, Metadata, Scheduler, Task, Unit, Worker, read_batch};
use dbdcx::runtime::logging::{self, Level};
use dbdcx::schemas::functions as fb;
use serde::{Deserialize, Serialize};
use serde_json::json;

use api::Client;
use columns::{BatchBuilder, Column};
use input::Spreadsheet;

/// The parameters in their order. All but the first can be left out, NULL or empty.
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
        let count = metadata.root().arguments().map_or(0, |arguments| arguments.len());
        if count > PARAMETERS.len() {
            let parameters = PARAMETERS.join(", ");
            return Err(Error::new(format!("read_gsheet has the arguments {parameters}")));
        }
        // None for an argument that the call left out, NULL or empty
        let text = |position: usize| match position < count {
            true => Ok(metadata
                .optional_string_argument(position)?
                .filter(|value| !value.is_empty())),
            false => Ok::<_, Error>(None),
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
            header: flag(metadata, 4)?.unwrap_or(true),
            all_varchar: flag(metadata, 5)?.unwrap_or(false),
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

/// A Bool argument, or a text `true` or `false`; None if the call left it out, or it is NULL or empty.
fn flag(metadata: &Metadata, position: usize) -> Result<Option<bool>, Error> {
    let name = PARAMETERS[position];
    let invalid = || Error::new(format!("{name} must be true or false"));
    let root = metadata.root();
    let Some(argument) = root.arguments().filter(|arguments| position < arguments.len()) else {
        return Ok(None);
    };
    let argument = argument.get(position).data_as_scalar_argument().ok_or_else(invalid)?;
    if argument.source() != fb::ArgumentSource::Metadata || !argument.value_available() {
        return Err(Error::new(format!("{name} must be known when the query is planned")));
    }
    let constants = read_batch(root.scalar_arguments().ok_or_else(invalid)?.bytes())?;
    let value = constants.columns().get(argument.field() as usize).ok_or_else(invalid)?;
    if value.is_empty() || value.is_null(0) {
        return Ok(None);
    }
    if let Some(flags) = value.as_boolean_opt() {
        return Ok(Some(flags.value(0)));
    }
    match value.as_string_opt::<i32>().map(|texts| texts.value(0)) {
        Some("") => Ok(None),
        Some("true") => Ok(Some(true)),
        Some("false") => Ok(Some(false)),
        _ => Err(invalid()),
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

    async fn run(metadata: &Metadata, scheduler: &mut Scheduler) -> Result<(), Error> {
        scheduler.estimate(Plan::new(metadata)?.rows);
        scheduler
            .schedule_task(Task::new(read).constant_state(metadata.bytes()).produces_output())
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
