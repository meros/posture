//! Joins a Wi-Fi network as the panel does, for the machine in
//! nix/wifi-test.nix. It is in no package. Lines on standard input: a name, a
//! password, a security label, and `hidden`.

use posture_devices::network::{NmResult, join};

fn main() {
    let asked = std::io::read_to_string(std::io::stdin()).expect("text");
    let mut lines = asked.split('\n');
    let mut line = || lines.next().unwrap_or_default();
    let (name, password, security) = (line(), line(), line());
    match join::join(name, password, security, line() == "hidden") {
        NmResult::Success => println!("joined"),
        NmResult::Failure(why) => println!("{why}"),
    }
}
