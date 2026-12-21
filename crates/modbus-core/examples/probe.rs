//! Safe hardware probe for C5: reads, plus custom-FC requests aimed only at
//! unmapped addresses.
//!
//!     cargo run -p modbus-core --example probe -- COM5 115200
//!
//! Every request but FC 0x6A is a read. FC 0x6A (the test device's custom
//! write) goes only to the unmapped addresses below, where the device answers
//! exception 02 and nothing can land (the safe-probing oracle in
//! `src/modbus/AGENTS.md`). Nothing is ever sent to a mapped address except
//! FC 0x03 reads, and nothing is broadcast.

use modbus_core::{
    Client, Dir, Error, Event, LinkSettings, Parity, ReadRequest, ReadResult, SerialSettings,
    Settings, WriteRequest, WriteValues,
};

/// Unmapped on the test device: every request here answers exception 02.
const UNMAPPED: [u32; 4] = [0x9000, 0x7FFF, 0xEFFF, 0xFFFF];

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(port), Some(baud)) = (args.get(1), args.get(2).and_then(|b| b.parse().ok())) else {
        eprintln!("usage: probe <port> <baud>");
        std::process::exit(2);
    };
    let settings = |slave_id| Settings {
        link: LinkSettings::Rtu(SerialSettings {
            port: port.clone(),
            baud_rate: baud,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
        }),
        slave_id,
        timeout_ms: 1000,
    };
    match modbus_core::list_ports() {
        Ok(ports) => ports
            .iter()
            .for_each(|p| println!("port {} manufacturer {:?}", p.path, p.manufacturer)),
        Err(e) => println!("list_ports: {e}"),
    }

    let client = Client::new();
    let events = client.events();
    client
        .connect(settings(1))
        .wait_blocking()
        .expect("connect");
    let mut failures = 0;
    let mut check = |label: String, ok: bool| {
        println!("{} {label}", if ok { "PASS" } else { "FAIL" });
        failures += usize::from(!ok);
    };

    let fc3 = |address, count| {
        client
            .read(ReadRequest {
                function_code: 3,
                address,
                count,
            })
            .wait_blocking()
    };
    let model = fc3(0xF040, 8);
    let text = match &model {
        Ok(ReadResult::Registers(w)) => w
            .iter()
            .flat_map(|w| w.to_be_bytes())
            .filter(|b| *b != 0)
            .map(char::from)
            .collect::<String>(),
        other => format!("{other:?}"),
    };
    check(format!("FC03 0xF040 x8 -> {text:?}"), text == "AHB20261126");

    let exc02 = |e: Option<&Error>| matches!(e, Some(Error::Exception { code: 2, .. }));
    for address in UNMAPPED {
        let r = fc3(address, 1);
        check(
            format!("FC03 0x{address:04X} x1 -> {r:?}"),
            exc02(r.as_ref().err()),
        );
        assert!(UNMAPPED.contains(&address));
        let r = client
            .write(WriteRequest {
                function_code: 0x6A,
                address,
                values: WriteValues::Words(vec![0]),
            })
            .wait_blocking();
        check(
            format!("FC6A 0x{address:04X} x1 (unmapped) -> {r:?}"),
            exc02(r.as_ref().err()),
        );
    }

    // A wrong slave id fails once, after the timeout, and is not retried.
    client
        .connect(settings(2))
        .wait_blocking()
        .expect("connect");
    while events.try_recv().is_ok() {}
    let r = fc3(0x0000, 1);
    let tx = std::iter::from_fn(|| events.try_recv().ok())
        .filter(|e| matches!(e, Event::Frame { dir: Dir::Tx, .. }))
        .count();
    check(
        format!("slave 2 FC03 0x0000 x1 -> {r:?}, {tx} TX frame(s)"),
        r.is_err() && tx == 1,
    );
    client.disconnect().wait_blocking().unwrap();

    println!("{failures} failure(s)");
    if failures > 0 {
        std::process::exit(1);
    }
}
