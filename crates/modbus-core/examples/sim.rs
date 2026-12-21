//! End-to-end check against the Electron repo's simulator
//! (`node scripts/modbus-sim.js`, 127.0.0.1:5502, 200 holding registers).
//!
//!     cargo run -p modbus-core --example sim -- [host:port]
//!
//! FC 0x03 reads 125 registers (the protocol ceiling, C4), then FC 0x06 and
//! FC 0x10 each write and read back, restoring the original values after.

use modbus_core::{
    Client, LinkSettings, ReadRequest, ReadResult, Settings, WriteRequest, WriteValues,
};

fn main() {
    let target = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:5502".into());
    let (host, port) = target.rsplit_once(':').expect("host:port");
    let client = Client::new();
    client
        .connect(Settings {
            link: LinkSettings::Tcp {
                host: host.into(),
                port: port.parse().expect("port"),
            },
            slave_id: 1,
            timeout_ms: 1000,
        })
        .wait_blocking()
        .expect("connect");

    let read = |address, count| match client
        .read(ReadRequest {
            function_code: 3,
            address,
            count,
        })
        .wait_blocking()
        .expect("read")
    {
        ReadResult::Registers(w) => w,
        other => panic!("{other:?}"),
    };
    let write = |function_code, address, values| {
        client
            .write(WriteRequest {
                function_code,
                address,
                values,
            })
            .wait_blocking()
            .expect("write")
    };

    let all = read(0, 125);
    assert_eq!(all.len(), 125);
    println!("FC03 0 x125 OK: first {:04X?}", &all[..4]);

    write(6, 10, WriteValues::Word(0xBEEF));
    assert_eq!(read(10, 1), vec![0xBEEF]);
    println!("FC06 10 <- 0xBEEF, read back OK");

    let words = vec![1, 2, 0xFFFF];
    write(0x10, 20, WriteValues::Words(words.clone()));
    assert_eq!(
        read(20, 3),
        words.iter().map(|&w| w as u16).collect::<Vec<_>>()
    );
    println!("FC16 20..22 <- [1, 2, 0xFFFF], read back OK");

    write(6, 10, WriteValues::Word(i64::from(all[10])));
    write(
        0x10,
        20,
        WriteValues::Words(all[20..23].iter().map(|&w| i64::from(w)).collect()),
    );
    assert_eq!(read(0, 125), all);
    println!("restored; sim OK");
}
