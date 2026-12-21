//! C3 check: six connect / read / disconnect cycles on one serial port.
//!
//!     cargo run -p modbus-core --example reconnect -- COM5 115200
//!
//! Read-only: each cycle reads FC 0x03 0xF040 x8 from slave 1. Every
//! disconnect is awaited before the next connect, so a port handle that
//! outlived its close would show up as "Access denied".

use std::time::Instant;

use modbus_core::{
    Client, LinkSettings, Parity, ReadRequest, ReadResult, SerialSettings, Settings,
};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(port), Some(baud)) = (args.get(1), args.get(2).and_then(|b| b.parse().ok())) else {
        eprintln!("usage: reconnect <port> <baud>");
        std::process::exit(2);
    };
    let settings = Settings {
        link: LinkSettings::Rtu(SerialSettings {
            port: port.clone(),
            baud_rate: baud,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
        }),
        slave_id: 1,
        timeout_ms: 1000,
    };
    let client = Client::new();
    let mut ok = 0;
    for cycle in 1..=6 {
        let started = Instant::now();
        if let Err(e) = client.connect(settings.clone()).wait_blocking() {
            println!("cycle {cycle}: connect failed: {e}");
            continue;
        }
        let opened = started.elapsed();
        let read_started = Instant::now();
        let read = client
            .read(ReadRequest {
                function_code: 3,
                address: 0xF040,
                count: 8,
            })
            .wait_blocking();
        let read_took = read_started.elapsed();
        client.disconnect().wait_blocking().unwrap();
        match read {
            Ok(ReadResult::Registers(words)) => {
                ok += 1;
                println!(
                    "cycle {cycle}: open {opened:?}, read {:?} in {read_took:?}, cycle {:?}",
                    ascii(&words),
                    started.elapsed()
                );
            }
            Ok(other) => println!("cycle {cycle}: unexpected {other:?}"),
            Err(e) => println!("cycle {cycle}: read failed: {e}"),
        }
    }
    println!("{ok}/6 OK");
    if ok != 6 {
        std::process::exit(1);
    }
}

fn ascii(words: &[u16]) -> String {
    words
        .iter()
        .flat_map(|w| w.to_be_bytes())
        .filter(|b| *b != 0)
        .map(|b| if b.is_ascii_graphic() { b as char } else { '.' })
        .collect()
}
