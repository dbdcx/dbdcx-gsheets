// The functions in Hyper: SQL on the hyperdb-wasm of the SDK, which installs the extension like an application does.

export default ({ sql, server, assertEqual }) => {
    const read = (sheet, options = '') =>
        sql(`SELECT * FROM read_gsheet('11QdEasMWbETbFVxry-SsD8jVcdYIT1zBQszcF84MdE8', 'the-access-token', '${sheet}',
            api_url => '${server}/v4'${options})`);

    describe('read_gsheet in Hyper', () => {
        it('reads the first sheet', async () => {
            const { rows } = await read('');
            const people = [
                ['Alice', '30', 'Toronto'],
                ['Bob', '25', 'New York'],
                ['Charlie', '45', 'Chicago'],
                ['Drake', null, null],
                [null, null, null],
                ['Archie', '99', null],
            ];
            assertEqual(rows, people, 'the rows');
        });

        it('reads cells as text', async () => {
            const { rows } = await read('', ', all_varchar => true');
            assertEqual(rows[0], ['Alice', '30', 'Toronto'], 'the first row');
        });
    });
};
