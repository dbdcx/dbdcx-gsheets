//! Serves the fake API of tests/fake.rs to the browser tests: prints its port and serves until stdin is closed.
//!
//! The page of the tests has another origin. Like the API, the server allows any origin, and in a preflight only the
//! header `Authorization`, so a request with other headers fails in the browser. It refuses the preflight of a request
//! with an API key, which needs none, so that one fails too if the browser sends it.

mod fake;

use std::io::{BufRead, BufReader, Read, Write, stdin};
use std::net::{TcpListener, TcpStream};
use std::thread;

fn serve(mut connection: TcpStream) -> std::io::Result<()> {
    let mut lines = BufReader::new(connection.try_clone()?).lines();
    let request = lines.next().transpose()?.unwrap_or_default();
    // The headers; the requests have no body
    let mut headers = Vec::new();
    while let Some(line) = lines.next().transpose()?.filter(|line| !line.is_empty()) {
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_owned(), value.trim().to_owned()));
        }
    }
    let mut parts = request.split(' ');
    let (method, path) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let (status, body, preflight) = match method {
        "OPTIONS" if path.contains("key=") => (403, Vec::new(), false),
        "OPTIONS" => (204, Vec::new(), true),
        _ => {
            let response = fake::respond(method, path, &headers);
            (response.status, response.body, false)
        }
    };
    let mut head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n",
        if status < 300 { "OK" } else { "Error" },
        body.len()
    );
    if preflight {
        head.push_str("Access-Control-Allow-Methods: GET\r\nAccess-Control-Allow-Headers: authorization\r\n");
    } else {
        head.push_str("Content-Type: application/json; charset=UTF-8\r\n");
    }
    head.push_str("\r\n");
    connection.write_all(head.as_bytes())?;
    connection.write_all(&body)
}

fn main() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    println!("{}", listener.local_addr().unwrap().port());
    thread::spawn(move || {
        for connection in listener.incoming().flatten() {
            thread::spawn(move || {
                if let Err(error) = serve(connection) {
                    eprintln!("a connection failed: {error}");
                }
            });
        }
    });
    let _ = stdin().read_to_end(&mut vec![]);
}
