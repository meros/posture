//! Joins a Wi-Fi network as the panel does, for the machine in
//! nix/wifi-test.nix. It is in no package. Lines on standard input: a name, a
//! password, a security label, and `hidden`. A company network has more: the
//! user name, the method, who vouches for the server (`system`, `unchecked`
//! or a file), the server's name, a certificate of one's own, the name for
//! strangers, and `everybody`.

use posture_base_core::logring::unnamed;
use posture_devices::network::company::{Authority, Company, Method};
use posture_devices::network::{NmResult, join};

fn main() {
    posture_base_core::logring::init();
    let asked = std::io::read_to_string(std::io::stdin()).expect("text");
    let mut lines = asked.split('\n');
    let mut line = || lines.next().unwrap_or_default().to_string();
    let (name, password, security) = (line(), line(), line());
    let hidden = line() == "hidden";
    let user = line();
    let go = false.into();
    let ended = if user.is_empty() {
        join::join(&name, &password, &security, hidden, &go)
    } else {
        let method = match line().as_str() {
            "ttls-pap" => Method::TtlsPap,
            "ttls-mschapv2" => Method::TtlsMschapv2,
            "certificate" => Method::Certificate,
            _ => Method::Peap,
        };
        let vouches = line();
        join::sign_in(
            &Company {
                ssid: name,
                hidden,
                user,
                password,
                method,
                authority: match vouches.as_str() {
                    "system" => Authority::System,
                    "unchecked" => Authority::Unchecked,
                    _ => Authority::File,
                },
                authority_file: vouches,
                server: line(),
                own_certificate: line(),
                stranger_name: line(),
                everybody: line() == "everybody",
            },
            &go,
        )
    };
    // As the panel does with what went wrong.
    match ended {
        NmResult::Success => println!("joined"),
        NmResult::Failure(why) => {
            log::info!("network: {}", unnamed(&why));
            println!("{why}");
        }
    }
}
