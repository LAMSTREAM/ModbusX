//! The client against a tiny in-test Modbus TCP slave on 127.0.0.1.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use modbus_core::{
    Client, ConnState, Dir, Error, Event, LinkSettings, ReadRequest, ReadResult, Settings,
    WriteOutcome, WriteRequest, WriteValues,
};

/// Unmapped: answers exception 02.
const UNMAPPED: u16 = 0x9000;
/// Answers after first sending a reply with an older transaction id.
const STALE_FIRST: u16 = 0x0777;
/// Answers, then closes the socket while the client is idle.
const CLOSE_AFTER: u16 = 0x0CC0;

fn reply(stream: &mut TcpStream, txn: u16, unit: u8, pdu: &[u8]) {
    let mut frame = txn.to_be_bytes().to_vec();
    frame.extend_from_slice(&[0, 0]);
    frame.extend_from_slice(&(1 + pdu.len() as u16).to_be_bytes());
    frame.push(unit);
    frame.extend_from_slice(pdu);
    stream.write_all(&frame).unwrap();
}

/// Serves one connection: FC3 returns registers equal to their address, FC6
/// echoes, the special addresses above behave as documented.
fn spawn_slave() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut header = [0u8; 7];
        while s.read_exact(&mut header).is_ok() {
            let txn = u16::from_be_bytes([header[0], header[1]]);
            let len = usize::from(u16::from_be_bytes([header[4], header[5]])) - 1;
            let unit = header[6];
            let mut pdu = vec![0u8; len];
            s.read_exact(&mut pdu).unwrap();
            let fc = pdu[0];
            let addr = u16::from_be_bytes([pdu[1], pdu[2]]);
            let qty = u16::from_be_bytes([pdu[3], pdu[4]]);
            match (fc, addr) {
                (_, UNMAPPED) => reply(&mut s, txn, unit, &[fc | 0x80, 0x02]),
                (3, _) => {
                    let mut out = vec![3, (qty * 2) as u8];
                    for i in 0..qty {
                        out.extend_from_slice(&addr.wrapping_add(i).to_be_bytes());
                    }
                    if addr == STALE_FIRST {
                        reply(&mut s, txn.wrapping_sub(1), unit, &[3, 2, 0xDE, 0xAD]);
                    }
                    reply(&mut s, txn, unit, &out);
                    if addr == CLOSE_AFTER {
                        thread::sleep(Duration::from_millis(50));
                        return;
                    }
                }
                (6, _) => reply(&mut s, txn, unit, &pdu[..5]),
                _ => reply(&mut s, txn, unit, &[fc | 0x80, 0x01]),
            }
        }
    });
    port
}

fn connect(port: u16) -> Client {
    let client = Client::new();
    client
        .connect(Settings {
            link: LinkSettings::Tcp {
                host: "127.0.0.1".into(),
                port: u32::from(port),
            },
            slave_id: 1,
            timeout_ms: 1000,
        })
        .wait_blocking()
        .unwrap();
    client
}

fn read(client: &Client, address: u16, count: u32) -> modbus_core::Result<ReadResult> {
    client
        .read(ReadRequest {
            function_code: 3,
            address: u32::from(address),
            count,
        })
        .wait_blocking()
}

#[test]
fn tcp_read_write_exception_stale_reply_and_peer_close() {
    let client = connect(spawn_slave());
    let events = client.events();

    // Read.
    assert_eq!(
        read(&client, 10, 3).unwrap(),
        ReadResult::Registers(vec![10, 11, 12])
    );

    // Write.
    let outcome = client
        .write(WriteRequest {
            function_code: 6,
            address: 5,
            values: WriteValues::Word(0xBEEF),
        })
        .wait_blocking()
        .unwrap();
    assert_eq!(outcome, WriteOutcome::default());

    // Exception.
    assert_eq!(
        read(&client, UNMAPPED, 1),
        Err(Error::Exception {
            function_code: 3,
            code: 2
        })
    );

    // A reply with another transaction id is skipped.
    assert_eq!(
        read(&client, STALE_FIRST, 1).unwrap(),
        ReadResult::Registers(vec![STALE_FIRST])
    );

    // Every exchange was logged, TX before RX, with the MBAP transaction ids
    // counting up from 1.
    let mut txns = Vec::new();
    while let Ok(e) = events.try_recv() {
        if let Event::Frame {
            dir: Dir::Tx,
            bytes,
            ..
        } = e
        {
            txns.push(u16::from_be_bytes([bytes[0], bytes[1]]));
        }
    }
    assert_eq!(txns, vec![1, 2, 3, 4]);

    // The peer closes while the client is idle: Lost within one probe.
    read(&client, CLOSE_AFTER, 1).unwrap();
    let started = Instant::now();
    loop {
        match events.recv_blocking().unwrap() {
            Event::State(ConnState::Lost { reason }) => {
                println!("lost: {reason}");
                break;
            }
            Event::State(other) => panic!("unexpected state {other:?}"),
            Event::Frame { .. } => {}
        }
    }
    // 50 ms until the slave closes + at most one 250 ms probe, doubled for slow runners.
    assert!(
        started.elapsed() < Duration::from_millis(900),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(
        client.state().wait_blocking().unwrap(),
        ConnState::Lost {
            reason: "the connection was closed".into()
        }
    );
}

#[test]
fn tcp_connect_refused_reports_failure() {
    // Bind and drop to get a port nothing listens on.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let client = Client::new();
    let err = client
        .connect(Settings {
            link: LinkSettings::Tcp {
                host: "127.0.0.1".into(),
                port: u32::from(port),
            },
            slave_id: 1,
            timeout_ms: 1000,
        })
        .wait_blocking()
        .unwrap_err();
    assert!(err.to_string().starts_with("Connection failed: "), "{err}");
    assert_eq!(
        client.state().wait_blocking().unwrap(),
        ConnState::Disconnected
    );
}
