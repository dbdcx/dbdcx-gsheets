// `read_gsheet` in a browser against the fake API of tests/fake.rs: the extension runs on the browser test host of the
// SDK, each instance in a Web Worker, and its requests are sent with fetch. The page has another origin than the
// server, which allows only the header Authorization in a preflight, like the API. The same reads as natively
// (tests/read.rs).

export default ({ run, server, assert, assertEqual }) => {
    const spreadsheet = '11QdEasMWbETbFVxry-SsD8jVcdYIT1zBQszcF84MdE8';
    const url = rest => `https://docs.google.com/spreadsheets/d/${spreadsheet}/edit${rest}`;
    // spreadsheet, token, sheet, range, header, all_varchar, api_key, api_url; null is the default
    const read = (name, options = {}) =>
        run({
            name: 'read_gsheet',
            arguments: [
                options.spreadsheet ?? spreadsheet,
                options.token ?? 'the-access-token',
                name,
                options.range ?? null,
                options.header ?? null,
                options.allVarchar ?? null,
                options.apiKey ?? null,
                `${server}/v4`,
            ],
        });

    const failure = async promise => {
        try {
            await promise;
        } catch (error) {
            return error.message;
        }
        throw new Error('the read did not fail');
    };

    // Doubles as numbers, which their text may show with or without `.0`
    const numbers = (rows, ...columns) =>
        rows.map(row => row.map((value, index) => (columns.includes(index) && value !== null ? Number(value) : value)));

    const people = [
        ['Alice', 30, 'Toronto'],
        ['Bob', 25, 'New York'],
        ['Charlie', 45, 'Chicago'],
        ['Drake', null, null],
        [null, null, null],
        ['Archie', 99, null],
    ];

    describe('read_gsheet against a fake Google Sheets API', () => {
        it('reads the first sheet', async () => {
            const result = await read('');
            assertEqual(result.columns, ['name', 'age', 'city'], 'the columns are known when the query is planned');
            assertEqual(numbers(result.rows, 1), people, 'the rows of the sheet');
            assertEqual(result.liveRequests, 0, 'the extension dropped every request');
        });

        it('reads a range of a sheet without a header', async () => {
            const result = await read('Sheet1', { range: 'A2:B7', header: false });
            assertEqual(result.columns, ['column1', 'column2'], 'the columns are numbered');
            assertEqual(numbers(result.rows, 1), people.map(row => row.slice(0, 2)), 'the rows of the range');
        });

        it('reads the sheet and the range of a URL', async () => {
            const result = await read(null, { spreadsheet: url('?gid=0#gid=0&range=B1:C7') });
            assertEqual(result.columns, ['age', 'city'], 'the columns of the range');
            assertEqual(numbers(result.rows, 0), people.map(row => row.slice(1)), 'the rows of the range');
            const other = await read(null, { spreadsheet: url('?gid=644613997#gid=644613997') });
            const columns = ['code', 'high', 'low', 'city', 'region'];
            assertEqual(other.columns, columns, 'the columns of the sheet of the gid');
        });

        it('infers the types from the first row', async () => {
            const typed = await read('types');
            const [first] = typed.rows;
            assertEqual(first[0], 'false', 'a Bool');
            assertEqual(Number(first[1]), -128, 'a Double');
            assertEqual(first[4], '5877642-06-25 (BC)', 'a Varchar');
            const text = await read('types', { allVarchar: true });
            assertEqual(text.rows[0].slice(0, 3), ['FALSE', '-128', '-9.22337E+18'], 'the text with all_varchar');
        });

        it('returns every row of a large sheet once', async () => {
            const result = await read('numbers');
            const rows = numbers(result.rows, 0).sort(([a], [b]) => a - b);
            assert(rows.length === 20_000, `${rows.length} rows`);
            assert(rows.every(([n, name], i) => n === i && name === `the name of number ${i}`), 'the rows');
            assert(result.outputs.length > 1, 'in several outputs');
        });

        it('reads a public sheet with an API key, without a preflight', async () => {
            const result = await read('Sheet1', { token: '', apiKey: 'the-api-key' });
            assertEqual(numbers(result.rows, 1), people, 'the rows of the sheet');
        });

        // Errors of the API with an error status are tested natively only (tests/read.rs): WebKit logs such responses
        // to the console, which fails the browser tests
        it('reports errors', async () => {
            const missing = await failure(read('Missing'));
            assert(missing.includes('Sheet not found: Missing'), missing);
            const empty = await failure(read('62-empty'));
            assert(empty.includes("Range '62-empty'!A1:Z1000 is empty"), empty);
            const text = await failure(read('Sheet1', { header: 'false' }));
            assert(text.includes('argument 5 of read_gsheet, header, is Utf8 and not Boolean'), text);
        });
    });
};
