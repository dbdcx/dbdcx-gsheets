# gsheets

A [dbdcx](https://github.com/dbdcx/dbdc-extension-sdk) extension that reads Google Sheets with the
[Google Sheets API v4](https://developers.google.com/workspace/sheets/api/reference/rest). It is a port of `read_gsheet`
of the DuckDB community extension [gsheets](https://github.com/evidence-dev/duckdb_gsheets) by Evidence, and keeps its
name, its arguments in their order and its type inference, so queries carry over with few changes:

```sql
-- DuckDB, with a secret
FROM read_gsheet('11QdEasMWbETbFVxry-SsD8jVcdYIT1zBQszcF84MdE8', sheet='Sheet2', header=false);
-- dbdcx, with the token as an argument
SELECT * FROM read_gsheet('11QdEasMWbETbFVxry-SsD8jVcdYIT1zBQszcF84MdE8', '<token>', 'Sheet2', NULL, false);
```

1. Planning asks the API for the sheets of the spreadsheet, to find the sheet, then for the values of the range, for the
   names and the types of the columns.
2. Execution asks for the values of the range again, and one worker emits the rows. If the header changed in between,
   that is an error. More rows are fine.

## Arguments

`read_gsheet(spreadsheet, token, sheet, range, header, all_varchar, api_key, api_url)`. All but the first can be left
out or NULL, and the texts also empty.

| Argument | |
| --- | --- |
| `spreadsheet` | The URL of the spreadsheet, or its id: anything without a `/`. The URL can name a sheet with `gid=` and a range with `range=` |
| `token` | An OAuth access token with access to the spreadsheet, e.g. of `gcloud auth print-access-token --scopes=https://www.googleapis.com/auth/spreadsheets.readonly` |
| `sheet` | The name of the sheet, in its case. It can have a range in A1 notation, e.g. `Sheet1!A2:B7`, and be in single quotes if it has a `!` itself, e.g. `'Q1!'!A2:B7`. By default the sheet of `gid=`, else the first one |
| `range` | The cells in A1 notation, e.g. `A2:B7`, `B:C`, `2:7` or `A2`. By default the range of `sheet`, else of `range=`, else all cells of the sheet |
| `header` | Bool: whether the first row has the names of the columns. By default it has |
| `all_varchar` | Bool: whether every column is Varchar, without inferring types. By default it is not |
| `api_key` | An API key, instead of a token, for a spreadsheet that anyone with the link can view |
| `api_url` | The API, by default `https://sheets.googleapis.com/v4`. For tests, see below |

A call needs a token or an API key. The token is sent as `Authorization: Bearer`, the key as the parameter `key` of
the URL. Both are arguments like the others, and arguments are not secret: the host may show them in plans, logs and
listings. Access tokens expire after about an hour.

The host has to grant the origin of `api_url`, by default `https://sheets.googleapis.com`.

Columns without a name in the header, and all columns without a header, are called `column1`, `column2` and so on.
Repeated names get a number, e.g. `price_1`.

## Types

The API returns the values as the sheet shows them, as text. The type of a column is that of its value in the first row
after the header, like upstream:

| First value | Output |
| --- | --- |
| `TRUE` or `FALSE` | Bool |
| A number that C++ `std::stod` reads completely, e.g. `30`, `-1.5`, `1e5`, ` 7`, `inf` | Double |
| Anything else, also an empty or missing cell, e.g. `1,234`, `$5`, `30%`, a date, `1.80E+308` (too large for a double) | Varchar |

With `all_varchar` every column is Varchar. Empty cells, and cells after the end of a row, are NULL; cells after the
last column are not read. A later value of a Double column is read like DuckDB casts text to a double, with spaces
around it and within the range of a double, and of a Bool column like DuckDB casts text to a boolean: `true`, `t`, `yes`, `y`, `1` and `false`, `f`, `no`,
`n`, `0`, in any case. Another value is an error, as in DuckDB: `all_varchar` reads the column anyway.

## Differences from DuckDB's gsheets

- **Secrets.** dbdcx has no secrets, so the token or the API key is an argument (`token`, `api_key`) instead of a
  `gsheet` secret. The providers `oauth` (a token from a page that DuckDB opens in the browser) and `key_file` (a token
  that DuckDB signs with the private key of a service account, as a JWT) are dropped: the extension cannot open a
  browser or keep a key, and a host should not hand it a private key. Get a token elsewhere, e.g. with `gcloud`.
- **Named parameters.** `header`, `sheet`, `range` and `all_varchar` are named in DuckDB and positional here, in the
  order of the signature above.
- **`COPY TO` is dropped.** Extensions have scalar and table functions; writing a sheet would be a function with side
  effects, which the API of dbdcx does not have.
- **The replacement scan is dropped**: `FROM 'https://docs.google.com/spreadsheets/d/...'` without `read_gsheet`. Hosts
  decide what a string in `FROM` is.
- **HTTP proxy settings** (`http_proxy` and the `http` secret) are dropped: the host sends the requests.
- **Precedence.** `range` wins over a range in `sheet`, which wins over `range=` of the URL. Upstream applies them in
  an order that depends on its map of parameters.
- **Ranges.** The name of the sheet is sent in single quotes, so sheet names with characters like `!` or spaces work
  with a range. `range=` of the URL is percent-decoded.
- **Column names.** Upstream names a column without a name in the header with an empty name, and keeps repeated names.
  Here they are `column<n>` and get a number.
- **Hexadecimal numbers** like `0x1A`, which `std::stod` reads, are Varchar.
- **Errors** are those of the API with their message only, not the whole response, e.g.
  `Google Sheets API error (404): Requested entity was not found.`

## Browsers

Browser hosts send the requests with fetch, from the origin of their page. The API allows any origin (CORS). The
extension sends no headers but `Authorization`: a request with an API key is a simple request, one with a token needs a
preflight, which the API answers. The requests have no body and no `Content-Type` or `User-Agent`, unlike those of
upstream, which browsers would have to preflight or which they set themselves.

## Limits

- The extension has not run against Google yet, only against the fake API of the tests.
- The values of a range come in one response, as with upstream: planning and execution each have them in memory, as
  JSON and as text. The module declares 512 MiB, but hosts can give less, by default 64 MiB, which is enough for
  sheets of some 100000 cells. Set `range` for a part of a large sheet. Google limits a spreadsheet to 10 million cells.
- One worker reads the range: the API has no pages.
- Planning reads the whole range, also if only the first rows decide the columns, like upstream.

## Log

Events for the log of the host, for those who run it. The host adds the call and the time.

| Topic | Level | JSON |
| --- | --- | --- |
| `planned` | info | `spreadsheet`, `range`, `columns`, `rows`: what planning found |
| `read` | trace | `range`, `rows`: the rows that the execution emitted |
| `unexpected-response` | error | `status`, `body`: its first KiB, e.g. the page of a proxy; users get only the status |

## Build and test

`bazel build //:gsheets` builds `bazel-bin/gsheets.wasm`. `bazel test //...` runs it on the native and the browser test
host of the SDK, with rustfmt and clippy. `bazel run @dbdcx//bazel:rustfmt` formats the code.

The tests read a fake of the API (`tests/fake.rs`) with one spreadsheet: the sheets that the tests of upstream
(`test/sql/read_gsheet.test`, `types.test`) read from a real spreadsheet, made up from their expected results, and a
large one. It answers like the API: formatted values, without empty rows and cells at the end, errors as JSON.

- `unit_test` tests the URLs, the sheet argument, the inference and the conversion of values.
- `read_test` runs the compiled extension with `dbdcx-driver`, which answers its requests to
  `https://sheets.googleapis.com/v4` with the fake, in memory. It has the expected results of upstream and checks the
  requests, e.g. that they have no header but `Authorization`.
- `hyper_test_chromium` runs SQL on the extension in Hyper ([tests/hyper.mjs](../tests/hyper.mjs)), with the hyperdb-wasm
  of the SDK.
- `browser_test_chromium`, `browser_test_firefox` and `browser_test_webkit` read the fake from a browser, on the browser
  test host of the SDK. A local server (`tests/server.rs`) serves the fake on another origin than the page, and allows
  only the header `Authorization` in a preflight, so a request that the API would refuse fails there too. It refuses
  the preflight of a request with an API key, which needs none. The tests point the extension at it with `api_url`,
  the only argument that exists for tests. Errors with an error status are tested natively only: WebKit logs such
  responses to the console, which fails the browser tests. WebKit needs libraries of the system, see
  `install-webkit-libraries` in the SDK.

### How this repository uses the SDK

The SDK is the Bazel module `dbdcx`, pinned to a commit in `MODULE.bazel`. It brings the rule `dbdcx_rust`, the crate
`dbdcx` with its Arrow crates, the test hosts and the lint tests. Bazel reads some things only from the root module, so
this repository repeats them and has to update them with the pin:

- the Rust toolchain (`MODULE.bazel`)
- `.bazelversion`, and the flags of `.bazelrc`, e.g. for the isolated crates of the SDK
- the SDK workflow commit in `.github/workflows/build.yml` and `.github/workflows/release.yml`

To change the SDK and the extension together, point Bazel to a local checkout in `.bazelrc.user`, which git ignores:

```
common --override_module=dbdcx=/absolute/path/to/dbdc-extension-sdk
```

Afterwards push the SDK, update `commit` in `MODULE.bazel` and in both workflows, and test without the override.

## License

The extension ports code and tests of [duckdb_gsheets](https://github.com/evidence-dev/duckdb_gsheets), which is under
the MIT license:

```
Copyright 2018-2024 Stichting DuckDB Foundation

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

`src/input.rs`, `src/columns.rs`, `tests/fake.rs` and `tests/read.rs` say what they translate from it.
