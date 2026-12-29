use super::*;

fn company() -> Company {
    Company {
        ssid: "Campus".into(),
        user: "ada@example.org".into(),
        password: "sesame-41".into(),
        server: "wifi.example.org".into(),
        ..Default::default()
    }
}

fn text(s: &Settings, section: &str, key: &str) -> Option<String> {
    s.get(section)?.get(key).and_then(dbus::as_string)
}

fn sent(c: &Company) -> Settings {
    c.connection("ada", None).unwrap_or_else(|e| panic!("{e}"))
}

/// A file that can be read, outside any home folder.
fn some_file() -> String {
    std::env::current_exe().unwrap().display().to_string()
}

#[test]
fn the_server_is_checked_by_its_name_and_an_authority() {
    let s = sent(&company());
    assert_eq!(
        text(&s, SECTION, "domain-suffix-match").as_deref(),
        Some("wifi.example.org")
    );
    assert_eq!(
        s[SECTION]["system-ca-certs"].downcast_ref::<bool>().ok(),
        Some(true)
    );
    assert!(!s[SECTION].contains_key("ca-cert"), "no file is named");
    assert!(!is_unchecked(&s));

    let own = Company {
        authority: Authority::File,
        authority_file: some_file(),
        ..company()
    };
    let s = sent(&own);
    let path = Vec::<u8>::try_from(s[SECTION]["ca-cert"].try_clone().unwrap()).unwrap();
    assert_eq!(path, format!("file://{}\0", some_file()).into_bytes());
    assert_eq!(
        text(&s, SECTION, "domain-suffix-match").as_deref(),
        Some("wifi.example.org")
    );
    assert!(!s[SECTION].contains_key("system-ca-certs"));
}

#[test]
fn nothing_is_made_without_a_name_and_an_authority() {
    let without = |change: fn(&mut Company)| {
        let mut c = company();
        change(&mut c);
        assert!(c.missing().is_some());
        assert_eq!(c.connection("ada", None).err().as_deref(), c.missing());
    };
    without(|c| c.server.clear());
    without(|c| c.server = "org".into());
    without(|c| c.server = ".org".into());
    // Anybody can have a name under it.
    without(|c| c.server = "co.uk".into());
    without(|c| c.server = "Com.AU".into());
    without(|c| c.server = "*.example.org".into());
    without(|c| c.server = "wifi.example.org;com".into());
    without(|c| c.authority = Authority::File);
    without(|c| {
        c.authority = Authority::File;
        c.authority_file = "/nowhere/at-all.pem".into();
    });
    // An authority of the company's own does not replace the name.
    without(|c| {
        c.authority = Authority::File;
        c.authority_file = some_file();
        c.server.clear();
    });
    without(|c| c.user.clear());
    without(|c| c.password.clear());
}

#[test]
fn only_who_asks_for_it_goes_unchecked() {
    let c = Company {
        authority: Authority::Unchecked,
        server: String::new(),
        ..company()
    };
    assert_eq!(c.missing(), None);
    let s = sent(&c);
    assert!(is_unchecked(&s));
    for key in ["ca-cert", "system-ca-certs", "domain-suffix-match"] {
        assert!(!s[SECTION].contains_key(key));
    }
    assert!(Company::default().authority == Authority::System);
}

#[test]
fn it_is_for_this_user_and_never_one_password_for_all() {
    for method in [
        Method::Peap,
        Method::TtlsPap,
        Method::TtlsMschapv2,
        Method::Certificate,
    ] {
        let c = Company {
            method,
            own_certificate: some_file(),
            ..company()
        };
        let s = sent(&c);
        assert_eq!(text(&s, SECURITY, "key-mgmt").as_deref(), Some("wpa-eap"));
        assert!(!s[SECURITY].contains_key("psk"));
        let who = Vec::<String>::try_from(s["connection"]["permissions"].try_clone().unwrap());
        assert_eq!(who.unwrap(), ["user:ada:"]);
    }
    let all = Company {
        everybody: true,
        ..company()
    };
    assert!(!sent(&all)["connection"].contains_key("permissions"));
    assert!(
        company().connection("", None).is_err(),
        "nobody to save it for"
    );
}

#[test]
fn for_everybody_a_file_has_to_be_where_everybody_reads() {
    let c = Company {
        everybody: true,
        method: Method::Certificate,
        own_certificate: some_file(),
        ..company()
    };
    assert_eq!(
        c.missing(),
        Some("A certificate of your own is for you only")
    );
    assert!(!everybody_reads("/root/ca.pem"));
    assert!(!everybody_reads("/home/ada/ca.pem"));
    assert!(everybody_reads("/etc/passwd"));
    let shared = std::env::temp_dir().join("posture-everybody.pem");
    std::fs::write(&shared, "").unwrap();
    let writable = std::fs::Permissions::from_mode(0o666);
    std::fs::set_permissions(&shared, writable).unwrap();
    assert!(
        !everybody_reads(&shared.display().to_string()),
        "anybody can change it"
    );
    let _ = std::fs::remove_file(&shared);
}

#[test]
fn each_way_to_sign_in_has_its_words() {
    let of = |method| {
        let s = sent(&Company {
            method,
            own_certificate: some_file(),
            ..company()
        });
        let eap = Vec::<String>::try_from(s[SECTION]["eap"].try_clone().unwrap()).unwrap();
        (
            eap.join(""),
            text(&s, SECTION, "phase2-auth"),
            text(&s, SECTION, "password"),
        )
    };
    let password = || Some("sesame-41".to_string());
    assert_eq!(
        of(Method::Peap),
        ("peap".into(), Some("mschapv2".into()), password())
    );
    assert_eq!(
        of(Method::TtlsPap),
        ("ttls".into(), Some("pap".into()), password())
    );
    assert_eq!(
        of(Method::TtlsMschapv2),
        ("ttls".into(), Some("mschapv2".into()), password())
    );
    assert_eq!(of(Method::Certificate), ("tls".into(), None, None));
}

#[test]
fn a_saved_sign_in_opens_again_without_its_password() {
    let c = Company {
        hidden: true,
        method: Method::TtlsPap,
        stranger_name: "anonymous@example.org".into(),
        everybody: true,
        ..company()
    };
    let read = Company::of("Campus", &sent(&c)).unwrap();
    // NetworkManager keeps the password to itself.
    assert!(read.password.is_empty());
    assert!(
        read == Company {
            password: String::new(),
            ..c
        }
    );
    let own = company();
    assert!(!Company::of("Campus", &sent(&own)).unwrap().everybody);
    assert!(Company::of("Kitchen", &Settings::new()).is_none());
}

#[test]
fn what_was_chosen_for_it_before_stays() {
    let mut before = sent(&company());
    let c = before.get_mut("connection").unwrap();
    c.insert("autoconnect".into(), owned(Value::from(false)).unwrap());
    c.insert("uuid".into(), owned(Value::from("1")).unwrap());
    c.insert("zone".into(), owned(Value::from("work")).unwrap());
    let old = owned(Value::from("nobody")).unwrap();
    let section = before.get_mut(SECTION).unwrap();
    section.insert("anonymous-identity".into(), old);
    let s = company().connection("ada", Some(&before)).ok().unwrap();
    assert_eq!(
        s["connection"]["autoconnect"].downcast_ref::<bool>().ok(),
        Some(false)
    );
    assert!(!s["connection"].contains_key("uuid"), "it is a new one");
    assert_eq!(text(&s, "connection", "zone").as_deref(), Some("work"));
    assert_eq!(text(&s, SECTION, "anonymous-identity"), None);
}

#[test]
fn a_network_that_any_server_passes_for_is_unchecked() {
    let mut s = sent(&company());
    s.get_mut(SECTION).unwrap().remove("domain-suffix-match");
    assert!(is_unchecked(&s), "any server with a real certificate");
    let own = Company {
        authority: Authority::File,
        authority_file: some_file(),
        ..company()
    };
    let mut s = sent(&own);
    s.get_mut(SECTION).unwrap().remove("domain-suffix-match");
    assert!(is_unchecked(&s), "an authority alone may be a public one");
    let name = owned(Value::from("wifi")).unwrap();
    let section = s.get_mut(SECTION).unwrap();
    section.insert("subject-match".into(), name);
    assert!(is_unchecked(&s), "words anywhere in a name are no name");
    assert!(!is_unchecked(&Settings::new()), "not a company network");
}

#[test]
fn an_error_never_repeats_who_or_with_what() {
    let c = Company {
        stranger_name: "nobody@example.org".into(),
        ..company()
    };
    for secret in [&c.user, &c.password, &c.stranger_name] {
        let e = c.without_secrets(format!("802-1x.identity: '{secret}' is invalid"));
        assert_eq!(e, "NetworkManager refused the settings");
    }
    let spaced = Company {
        user: " ada ".into(),
        ..company()
    };
    let e = spaced.without_secrets("bad identity 'ada'".into());
    assert_eq!(e, "NetworkManager refused the settings");
    assert_eq!(
        c.without_secrets("No Wi-Fi adapter".into()),
        "No Wi-Fi adapter"
    );
}

#[test]
fn the_systems_log_says_which_of_the_two_it_was() {
    const START: &str = "wlan0: CTRL-EVENT-EAP-STARTED EAP authentication started\n";
    const CERTIFICATE: &str =
        "wlan0: CTRL-EVENT-EAP-TLS-CERT-ERROR reason=7 depth=0 err='Domain suffix mismatch'\n";
    const FAILED: &str = "wlan0: CTRL-EVENT-EAP-FAILURE EAP authentication failed\n";
    let copy = [START, CERTIFICATE, FAILED].concat();
    let real = [START, FAILED].concat();
    assert_eq!(from_log(&copy, true), Some(NOT_PROVED));
    assert_eq!(
        from_log(&[START, CERTIFICATE].concat(), true),
        Some(NOT_PROVED)
    );
    assert_eq!(from_log(&real, true), Some(NOT_TAKEN));
    assert_eq!(from_log("", true), None);
    // One access point got the password: nobody is told that it was not sent.
    assert_eq!(from_log(&[copy.clone(), real].concat(), true), None);
    // The words are a certificate's own, on a network that nobody checks.
    let said =
        "wlan0: CTRL-EVENT-EAP-PEER-CERT depth=0 subject='/CN=x: CTRL-EVENT-EAP-TLS-CERT-ERROR'\n";
    assert_eq!(
        from_log(&[START, said, FAILED].concat(), true),
        Some(NOT_TAKEN)
    );
    assert_ne!(from_log(&copy, false), Some(NOT_PROVED));
}

#[test]
fn a_sign_in_replaces_only_its_owners_or_with_everybodys_everybodys() {
    let mine = company();
    let all = Company {
        everybody: true,
        ..company()
    };
    let home = Settings::from([("connection".to_string(), HashMap::new())]);
    assert!(mine.replaces(&sent(&mine), "ada"));
    assert!(!mine.replaces(&sent(&all), "ada"), "others use it");
    assert!(all.replaces(&sent(&all), "ada") && all.replaces(&sent(&mine), "ada"));
    assert!(!all.replaces(&sent(&mine), "bob"));
    assert!(!all.replaces(&home, "ada"), "one password for all");
}

#[test]
fn only_pap_opens_as_pap() {
    let mut s = sent(&Company {
        method: Method::TtlsPap,
        ..company()
    });
    assert!(Company::of("Campus", &s).unwrap().method == Method::TtlsPap);
    let section = s.get_mut(SECTION).unwrap();
    section.remove("phase2-auth");
    section.insert(
        "phase2-autheap".into(),
        owned(Value::from(vec!["mschapv2"])).unwrap(),
    );
    assert!(Company::of("Campus", &s).unwrap().method == Method::TtlsMschapv2);
}
