use std::{mem::DropGuard, option, string, thread::sleep, time::Duration};

use anyhow::{Error, Result};
use interprocess::local_socket::Stream;

use ka3005p::Ka3005p;
use pixie_controller::{CustomCommand, SOCKET_NAME};

use {
    interprocess::local_socket::{GenericNamespaced, ListenerOptions, prelude::*},
    std::io::{self, BufReader, Read, prelude::*},
};

const IPC_BUFFER_SIZE: usize = 8;
const CMD_RETRY_COUNT: u64 = 3;

fn ipc_init(socket_name: &str) -> Result<LocalSocketListener, anyhow::Error> {
    let n = socket_name.to_ns_name::<GenericNamespaced>()?;
    let listener = match ListenerOptions::new().name(n).create_sync() {
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
            eprintln!(
                "Error: could not start server because the socket file is \
                occupied. Please check if {SOCKET_NAME} is in use by another \
                process and try again."
            );
            return Err(Into::into(e));
        }
        x => x?,
    };
    Ok(listener)
}

// TODO: clean up this code, make it more "rusty"
fn ipc_receive(conn: &mut BufReader<Stream>) -> Result<CustomCommand, Error> {
    let mut data = Vec::<u8>::new();
    loop {
        let mut buffer: [u8; IPC_BUFFER_SIZE] = [0; IPC_BUFFER_SIZE];

        let n = conn.read(&mut buffer)?;
        if n > 0 {
            for b in buffer {
                if b > 0 {
                    data.push(b);
                }
            }
        }
        if n < IPC_BUFFER_SIZE {
            break;
        }
    }
    Ok(serde_cbor::from_slice::<CustomCommand>(data.as_slice())?)
}

fn connect_psu() -> Option<Ka3005p> {
    let psu = ka3005p::find_serial_port();
    match &psu {
        anyhow::Result::Ok(_) => println!("connected to the power supply"),
        Err(e) => eprintln!("failed connecting with the power supply {}", e),
    };
    psu.ok()
}

fn send_psu(cmd: &CustomCommand, power_supply: &mut Ka3005p) -> Option<String> {
    match cmd.enum_to_func()(power_supply) {
        Err(e) => {
            eprintln!("error while executing command {:?} {}", cmd, e);
            // TODO: Find more "rusty-way" of handling this?
            None
        }
        Ok(val) => val,
    }
}

fn main() -> Result<()> {
    human_panic::setup_panic!();

    // connect with psu if its online.
    let mut power_supply = connect_psu();

    let listener = ipc_init(SOCKET_NAME)?;
    eprintln!("Server running at {SOCKET_NAME}");
    for mut conn in listener
        .incoming()
        .filter_map(|conn| {
            conn.map_err(|e| eprintln!("Incoming connection failed: {e}"))
                .ok()
        })
        .map(BufReader::new)
    {
        // block while waiting for ipc commands.
        let cmd = ipc_receive(&mut conn).unwrap();
        println!("received command {:?}", cmd);

        for i in 0..=CMD_RETRY_COUNT {
            let mut cmd_result = None;
            if let Some(psu) = &mut power_supply {
                println!("send command to psu");
                cmd_result = send_psu(&cmd, psu);
                if let Some(res) = &cmd_result {
                    println!("received {}", res);
                    conn.get_mut().write_all(res.as_bytes())?;
                    break;
                }
            }
            if let None = power_supply {
                power_supply = connect_psu();
            } else if let None = cmd_result {
                println!("deze");
                power_supply = connect_psu();
            }
            println!("sleeping for {}",i);
            sleep(Duration::from_secs(i));
        }

        // Avoid holding up resources.
        drop(conn);
    }
    Ok(())
}
