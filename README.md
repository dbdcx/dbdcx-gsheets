<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="misc/logo/banner-dark-theme.svg">
    <img src="misc/logo/banner-light-theme.svg" alt="dbdcx" width="180">
  </picture>
</p>
<p align="center"><strong>Google Sheets</strong></p>

---

A [dbdcx](https://github.com/dbdcx/dbdc-extension-sdk) extension that reads Google Sheets, a port of the DuckDB extension
[gsheets](https://github.com/evidence-dev/duckdb_gsheets): `read_gsheet(spreadsheet, token)` returns the rows of a sheet.
[More](docs/gsheets.md).

```sh
bazel build //:gsheets   # bazel-bin/gsheets.wasm
bazel test //...
```

`dbdcx.yaml` declares the extension. A tag `v<version>` publishes a signed release, with the workflow of the SDK.
