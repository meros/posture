//! Adds, connects and removes a VPN as the Network page does, for the machine
//! in nix/vpn-test.nix. It is in no package.
//!
//!   vpn-file look FILE
//!   vpn-file add FILE NAME
//!   vpn-file list
//!   vpn-file up|down|remove|by-itself|when-asked NAME

use posture_base_core::logring::unnamed;
use posture_devices::network::{NmResult, snapshot, vpn, vpn_file};

fn main() {
    posture_base_core::logring::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["look", file] => match vpn_file::look(file.as_ref()) {
            Ok(f) => {
                println!("name: {}", f.name);
                println!("kind: {}", f.kind.name());
                println!("server: {}", f.servers.join(", "));
                println!("traffic: {}", f.traffic.words());
                println!("dns: {}", f.dns.join(", "));
                println!("commands: {}", f.commands.join(" | "));
                println!("ignored: {}", f.ignored.join(", "));
                println!("beside: {}", f.beside.join(", "));
            }
            Err(fault) => println!("{}", fault.words()),
        },
        ["add", file, name] => {
            let added = vpn_file::look(file.as_ref()).and_then(|f| vpn_file::add(&f, name));
            println!(
                "{}",
                added
                    .err()
                    .map_or("added".into(), |f| f.words().to_string())
            );
        }
        ["list"] => {
            for v in snapshot::read().vpns {
                let mut words = vec![v.name, v.vpn_type, v.details.server];
                for (is, word) in [
                    (v.active, "up"),
                    (v.temporary, "declared"),
                    (v.details.autoconnect, "by itself"),
                ] {
                    if is {
                        words.push(word.into());
                    }
                }
                println!("{}", words.join(", "));
            }
        }
        [what, name] => {
            let all = snapshot::read().vpns;
            let one = all.into_iter().find(|v| v.name == name);
            let path = one.and_then(|v| v.details.connection).expect("a VPN").path;
            let ended = match what {
                "up" => vpn::up(&path),
                "down" => vpn::down(&path),
                "remove" => vpn::remove(&path),
                "by-itself" => snapshot::set_autoconnect(&path, true),
                "when-asked" => snapshot::set_autoconnect(&path, false),
                _ => panic!("{what}?"),
            };
            // As the panel does with what went wrong.
            match ended {
                NmResult::Success => println!("done"),
                NmResult::Failure(why) => {
                    log::info!("network: {}", unnamed(&why));
                    println!("{why}");
                }
            }
        }
        _ => panic!("what?"),
    }
}
