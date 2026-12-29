use std::collections::HashMap;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::sync::mpsc;

use super::*;

/// A made-up home folder, gone with the value.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pstr-complete-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("bin")).unwrap();
        Home(dir)
    }

    /// Folders end with a slash, and programs in `bin/` can be run.
    fn with(name: &str, entries: &[&str]) -> Self {
        let home = Self::new(name);
        for entry in entries {
            let path = home.0.join(entry);
            if entry.ends_with('/') {
                fs::create_dir_all(path).unwrap();
            } else {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, "").unwrap();
                if entry.starts_with("bin/") {
                    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
                }
            }
        }
        home
    }

    fn setup(&self, shell: &str) -> Setup {
        Setup {
            shell: shell.to_string(),
            path: self.0.join("bin").to_string_lossy().into_owned(),
            home: self.0.clone(),
            data: String::new(),
        }
    }

    fn completer(&self) -> Completer {
        Completer::with(Some(self.setup("bash")), Box::new(files::read))
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `at` has a `|` where the cursor is.
fn split(at: &str) -> (String, usize) {
    let cursor = at.find('|').expect("a cursor");
    (at.replacen('|', "", 1), cursor)
}

fn show(line: &str, cursor: usize) -> String {
    format!("{}|{}", &line[..cursor], &line[cursor..])
}

/// The last answer: the one with every link followed.
fn ask(completer: &Completer, at: &str) -> Answer {
    let (line, cursor) = split(at);
    let answers = completer.ask(&line, cursor);
    let mut last = Answer::default();
    while let Ok(answer) = answers.recv_blocking() {
        last = answer;
    }
    last
}

/// The line after one Tab; as it was when that adds nothing.
fn tab(completer: &Completer, at: &str) -> String {
    let answer = ask(completer, at);
    match answer.common {
        Some(edit) => show(&edit.apply(&answer.line), edit.cursor),
        None => at.to_string(),
    }
}

fn names(completer: &Completer, at: &str) -> Vec<String> {
    ask(completer, at)
        .list
        .into_iter()
        .map(|m| m.shown)
        .collect()
}

fn a_home(name: &str) -> Home {
    let home = Home::with(
        name,
        &[
            "Documents/Tax 2026/",
            "Documents/budget-2025.ods",
            "Documents/budget.ods",
            "Documents/it's.txt",
            "Downloads/",
            "Music/",
            "music.txt",
            "notes",
            ".hidden",
            "-rf",
            "bin/frobnicate",
            "bin/frobnosticate",
            "bin/garden",
        ],
    );
    fs::write(home.0.join("bin/readme-frob"), "").unwrap();
    std::os::unix::fs::symlink("Documents", home.0.join("papers")).unwrap();
    std::os::unix::fs::symlink("nowhere", home.0.join("broken")).unwrap();
    home
}

#[test]
fn tab_completes_the_word_at_the_cursor() {
    let home = a_home("tab");
    let c = home.completer();
    for (before, after) in [
        // Commands: all they have in common, then the one there is.
        ("fro|", "frobn|"),
        ("frobni|", "frobnicate |"),
        ("gar|", "garden |"),
        ("sudo -u root gar|", "sudo -u root garden |"),
        ("env A=b gar|", "env A=b garden |"),
        ("true && exec gar|", "true && exec garden |"),
        ("echo $(gar|", "echo $(garden |"),
        ("echo \"`gar|", "echo \"`garden |"),
        // A file in bin that cannot be run is not a command.
        ("readme|", "readme|"),
        // Files and folders.
        ("ls no|", "ls notes |"),
        ("ls Doc|", "ls Documents/|"),
        ("ls ~/Doc|", "ls ~/Documents/|"),
        ("ls $HOME/Doc|", "ls $HOME/Documents/|"),
        ("ls ${HOME}/Doc|", "ls ${HOME}/Documents/|"),
        ("ls ~|", "ls ~/|"),
        ("ls Do|", "ls Do|"),
        ("ls Documents/bud|", "ls Documents/budget|"),
        ("ls Documents/T|", "ls Documents/Tax\\ 2026/|"),
        ("ls \"Documents/T|", "ls \"Documents/Tax 2026/|"),
        ("ls \"Documents/T|\"", "ls \"Documents/Tax 2026/|\""),
        ("ls Documents/i|", "ls Documents/it\\'s.txt |"),
        ("ls 'Documents/i|", "ls 'Documents/it'\\''s.txt' |"),
        ("ls \"no|", "ls \"notes\" |"),
        ("cat <no|", "cat <notes |"),
        ("ls 2>no|", "ls 2>notes |"),
        ("tar --file=no|", "tar --file=notes |"),
        ("X=~/Doc|", "X=~/Documents/|"),
        // Links are what they lead to.
        ("ls pap|", "ls papers/|"),
        ("ls brok|", "ls broken |"),
        // Upper and lower case count only where they decide.
        ("ls doc|", "ls Documents/|"),
        ("ls mus|", "ls music.txt |"),
        ("ls Mus|", "ls Music/|"),
        ("ls documents/b|", "ls documents/b|"),
        // Hidden files, only after a dot.
        ("ls .h|", "ls .hidden |"),
        ("ls ..|", "ls ../|"),
        // In the middle of a line, and of a word.
        ("ls Doc| -l", "ls Documents/| -l"),
        ("ls no| -l", "ls notes |-l"),
        ("ls Doc|uments/budget.ods", "ls Documents/|budget.ods"),
        ("ls Doc|um", "ls Documents/|"),
        ("ls Doc|/budget.ods", "ls Documents/|budget.ods"),
        // cd takes folders, and a line that goes there looks there.
        ("cd no|", "cd no|"),
        ("cd pap|", "cd papers/|"),
        (
            "cd Documents && ls budget.|",
            "cd Documents && ls budget.ods |",
        ),
        ("(cd Documents); ls no|", "(cd Documents); ls notes |"),
        ("cd \"$(pwd)\"; ls no|", "cd \"$(pwd)\"; ls no|"),
    ] {
        assert_eq!(tab(&c, before), after, "{before}");
    }
    assert_eq!(tab(&c, "ls ;gar|"), "ls ;garden |");
    // After a pipe, whose bar is not the cursor.
    let answer = c.ask("ls | gar", 8).recv_blocking().unwrap();
    assert_eq!(answer.common.unwrap().apply("ls | gar"), "ls | garden ");
}

#[test]
fn a_word_that_the_shell_works_out_gets_nothing() {
    let home = a_home("unknown");
    let c = home.completer();
    for line in [
        "ls $(echo Doc|)umen",
        "ls `pwd`/Doc|",
        "ls $(pwd)/Doc|",
        "ls ${NOPE:-x}/Doc|",
        "ls $NOPE/Doc|",
        "ls *Doc|",
        "ls {a,Doc|",
        "HOME=/tmp; ls $HOME/Doc|",
        "ls # Doc|",
        "ls #| Doc",
        "cat <<no|",
        "ls 2>&no|",
        "ls -|",
        "sudo -u|",
        "sudo -u no| x",
        "ls Doc\\|",
        "echo $((no|",
        "|",
        "ls no;|",
    ] {
        if line == "ls $(echo Doc|)umen" {
            assert_eq!(tab(&c, line), "ls $(echo Documents/|)umen");
        } else {
            let answer = ask(&c, line);
            assert!(answer.list.is_empty() && answer.common.is_none(), "{line}");
        }
    }
}

#[test]
fn the_list_is_in_order_and_can_be_taken() {
    let home = a_home("list");
    let c = home.completer();
    assert_eq!(names(&c, "ls Do|"), ["Documents", "Downloads"]);
    assert_eq!(names(&c, "fro|"), ["frobnicate", "frobnosticate"]);
    let all = ask(&c, "ls |");
    assert!(all.quiet && all.hint.is_none());
    // A name that begins with a dash is a file, whatever the command thinks.
    let dash = all.list.iter().position(|m| m.shown == "-rf").unwrap();
    assert_eq!(all.take(dash).unwrap().apply(&all.line), "ls ./-rf ");
    assert!(!all.list.iter().any(|m| m.shown.starts_with('.')));
    let answer = ask(&c, "ls Do|c");
    assert_eq!(
        answer.take(1).unwrap().apply(&answer.line),
        "ls Downloads/c"
    );
    assert_eq!(answer.take(9), None);
    assert_eq!(ask(&c, "ls Doc|").hint.as_deref(), Some("uments/"));
    assert_eq!(ask(&c, "ls doc|").hint, None);
    assert_eq!(ask(&c, "ls Doc| -l").hint, None);
    assert_eq!(ask(&c, "gard|").hint.as_deref(), Some("en"));
}

#[test]
fn variables_complete_by_name_and_never_show_a_value() {
    let home = a_home("variables");
    let c = home.completer();
    let answer = ask(&c, "ls $CARGO_MANIFEST_DI|");
    if std::env::var_os("CARGO_MANIFEST_DIR").is_some() {
        assert_eq!(answer.list[0].shown, "CARGO_MANIFEST_DIR");
        assert_eq!(
            answer.common.unwrap().apply(&answer.line),
            "ls $CARGO_MANIFEST_DIR/"
        );
    }
}

/// Every shell there is here, with the name it is asked for by.
fn shells() -> Vec<(&'static str, Shell)> {
    let all = [
        ("bash", Shell::Bash),
        ("zsh", Shell::Zsh),
        ("fish", Shell::Fish),
        ("dash", Shell::Sh),
    ];
    let here = |(program, _): &(&str, _)| posture_base_core::process::on_path(program);
    all.into_iter().filter(here).collect()
}

/// A small generator, so that a failure can be repeated.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        ((self.0 >> 33) as usize) % sides
    }

    fn name(&mut self) -> Vec<u8> {
        const ODD: &[u8] =
            b" \t\n\r\x1b\x7f'\"\\$`!*?[]{}()<>|&;#~=%^-.,:@+aZ09nx\xc3\xa5\xff\xe2\x80\xae";
        loop {
            let length = 1 + self.roll(9);
            let name: Vec<u8> = (0..length).map(|_| ODD[self.roll(ODD.len())]).collect();
            if name != b"." && name != b".." {
                return name;
            }
        }
    }
}

#[test]
fn the_shell_reads_the_name_that_was_written() {
    let mut dice = Dice(11);
    let names: Vec<Vec<u8>> = (0..1500).map(|_| dice.name()).collect();
    for (program, shell) in shells() {
        let mut expected = Vec::new();
        let mut words = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let quote = [Quote::None, Quote::Single, Quote::Double][i % 3];
            let Some(text) = quote::write(name, shell, quote, true) else {
                assert_eq!(shell, Shell::Sh);
                continue;
            };
            assert!(!text.contains(|c: char| c.is_control()), "{text:?}");
            words.push(format!("{0}{text}{0}", quote.closer()));
            expected.extend_from_slice(name);
            expected.push(0);
        }
        let out = Command::new(program)
            .args(["-c", &format!("printf '%s\\0' {}", words.join(" "))])
            .output()
            .unwrap();
        let read: Vec<&[u8]> = out.stdout.split(|b| *b == 0).collect();
        for ((name, got), word) in expected.split(|b| *b == 0).zip(&read).zip(&words) {
            assert_eq!(&name, got, "{program}: {word}");
        }
        assert_eq!(out.stdout.len(), expected.len(), "{program}");
    }
}

fn read_word(line: &str, cursor: usize, shell: Shell) -> Option<Word> {
    let context = Context {
        shell,
        folder: Path::new("/home/robin"),
        var: &|name| (name == "HOME").then(|| "/home/robin".to_string()),
        home_of: &|_| None,
    };
    line::word_at(line, cursor, &context)
}

#[test]
fn a_written_name_is_read_back_here_too() {
    let mut dice = Dice(5);
    for i in 0..6000 {
        let name = dice.name();
        let shell = [Shell::Bash, Shell::Zsh, Shell::Fish, Shell::Sh][i % 4];
        let quote = [Quote::None, Quote::Single, Quote::Double][i % 3];
        let Some(text) = quote::write(&name, shell, quote, true) else {
            continue;
        };
        let line = format!("ls {}{text}", quote.closer());
        let word = read_word(&line, line.len(), shell).expect("a word");
        assert_eq!(word.text, name, "{shell:?} {line}");
        assert_eq!(word.quote, quote, "{shell:?} {line}");
    }
}

#[test]
fn no_line_makes_the_reader_panic() {
    const PIECES: &[&str] = &[
        " ", "  ", "'", "\"", "\\", "$", "$(", "$((", "${", "}", "{", "`", "(", ")", "|", "||",
        "&", "&&", ";", "<", ">", ">>", "2>", "<<<", "<(", "#", "~", "~/", "~x", "=", "A=",
        "$HOME", "$'", "\\x4", "\\u00e", "\\777", "cd", "sudo", "-u", "env", "ls", "/", "..", ".",
        "å", "日本", "*", "?", "[", "!", "\t", "\n", "a", "b c", "--x=", "$1", "$", "&>",
    ];
    let home = a_home("random");
    let mut dice = Dice(3);
    for round in 0..4000 {
        let length = 1 + dice.roll(9);
        let line: String = (0..length)
            .map(|_| PIECES[dice.roll(PIECES.len())])
            .collect();
        let shell = [Shell::Bash, Shell::Zsh, Shell::Fish, Shell::Sh][round % 4];
        for cursor in 0..=line.len() {
            let Some(word) = read_word(&line, cursor, shell) else {
                continue;
            };
            assert!(
                word.cursor <= word.end && word.end <= line.len(),
                "{line:?}"
            );
            for name in [&b"a b"[..], b"-x", b"\n", b"\xff"] {
                for tail in [Tail::Open, Tail::Folder, Tail::End] {
                    let mut full = word.name().to_vec();
                    full.extend_from_slice(name);
                    if let Some(edit) = place(&word, &line, shell, &full, tail) {
                        let after = edit.apply(&line);
                        assert!(after.is_char_boundary(edit.cursor), "{line:?}");
                    }
                }
            }
        }
    }
    // The same through the whole of it, in a real folder.
    let c = home.completer();
    for _ in 0..200 {
        let length = 1 + dice.roll(6);
        let line: String = (0..length)
            .map(|_| PIECES[dice.roll(PIECES.len())])
            .collect();
        let answers = c.ask(&line, line.len());
        while let Ok(answer) = answers.recv_blocking() {
            for i in 0..answer.list.len() {
                let _ = answer.take(i).map(|edit| edit.apply(&line));
            }
        }
    }
}

/// What a taken name does to the line, read by a real shell in the folder.
#[test]
fn a_taken_file_is_the_file_the_shell_opens() {
    let home = Home::new("odd");
    let mut dice = Dice(23);
    let mut made = HashMap::new();
    for i in 0..60 {
        let name = dice.name();
        let path = home.0.join(std::ffi::OsString::from_vec(name.clone()));
        if fs::write(path, format!("{i};")).is_ok() {
            made.insert(name, format!("{i};"));
        }
    }
    for (program, _) in shells() {
        let c = Completer::with(Some(home.setup(program)), Box::new(files::read));
        for at in ["cat |", "cat .|", "cat \"|", "cat '|\""] {
            let answer = ask(&c, at);
            for (i, m) in answer
                .list
                .iter()
                .enumerate()
                .filter(|(_, m)| m.kind == Kind::File)
            {
                let line = answer.take(i).unwrap().apply(&answer.line);
                assert!(!m.shown.contains(|c: char| c.is_control()), "{:?}", m.shown);
                if at.ends_with("|\"") {
                    continue;
                }
                let out = Command::new(program)
                    .args(["-c", &line])
                    .current_dir(&home.0)
                    .output()
                    .unwrap();
                let read = String::from_utf8_lossy(&out.stdout);
                assert_eq!(read, made[&m.name], "{program}: {line:?}");
            }
        }
    }
}

#[test]
fn a_folder_that_does_not_answer_holds_one_worker_and_nothing_else() {
    let home = a_home("stuck");
    let (release, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    let read = move |dir: &Path, stop: &dyn Fn() -> bool| {
        if dir.starts_with("/dead") {
            let _ = held.lock().unwrap().recv();
        }
        files::read(dir, stop)
    };
    let c = Completer::with(Some(home.setup("bash")), Box::new(read));
    let first = c.ask("ls /dead/a", 10);
    std::thread::sleep(STUCK_AFTER + Duration::from_millis(100));
    // More letters send no more workers there, and the rest goes on.
    for line in ["ls /dead/ab", "ls /dead/abc", "ls /dead/x/y"] {
        assert!(c.ask(line, line.len()).recv_blocking().is_err(), "{line}");
    }
    assert_eq!(tab(&c, "ls Doc|"), "ls Documents/|");
    assert_eq!(*c.shared.workers.lock().unwrap(), 1);
    release.send(()).unwrap();
    // It is not the latest question any more: no answer.
    assert!(first.recv_blocking().is_err());
}

#[test]
fn a_large_folder_lists_a_page_and_counts_the_rest() {
    let home = Home::new("large");
    for i in 0..3000 {
        fs::write(home.0.join(format!("file-{i:05}")), "").unwrap();
    }
    let answer = ask(&home.completer(), "ls fi|");
    assert_eq!((answer.list.len(), answer.total), (MAX_LISTED, 3000));
    assert_eq!(answer.common.unwrap().apply("ls fi"), "ls file-0");
}

/// A bash that has completion built in. The one that builds packages has not.
fn bash() -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::split_paths(&format!("{path}:/run/current-system/sw/bin:/usr/bin:/bin"))
        .map(|dir| dir.join("bash"))
        .find(|bash| {
            let mut c = Command::new(bash);
            c.args(["--norc", "-c", "complete -W a b"]);
            c.stderr(std::process::Stdio::null());
            c.status().is_ok_and(|s| s.success())
        })
}

const LIBRARY: &str = r#"
_comp_load() { [[ $2 == tool ]] && complete -F _tool tool; }
_tool() {
  case $3 in
    --size | =) COMPREPLY=($(compgen -W "small large" -- "${2#=}")) ;;
    where) compopt -o filenames; COMPREPLY=(Documents) ;;
    here) COMPREPLY=("$PWD") ;;
    slow) sleep 60 & echo $! >slow; wait ;;
    odd) COMPREPLY=($'a\nb' $'\e[31m' "" "it's") ;;
    *) compopt -o nospace
       COMPREPLY=($(compgen -W "--size= --silent start status" -- "$2"))
       COMPREPLY=("${COMPREPLY[@]/%t/t }") ;;
  esac
}
"#;

#[test]
fn a_program_is_asked_for_its_words_when_tab_is_pressed() {
    let Some(bash) = bash() else {
        eprintln!("skipped: no bash with completion here");
        return;
    };
    let home = Home::with("program", &["bin/tool", "Documents/", "library"]);
    fs::write(home.0.join("library"), LIBRARY).unwrap();
    let mut setup = home.setup("bash");
    setup.path = format!("{}:{}", setup.path, std::env::var("PATH").unwrap());
    let mut c = Completer::with(Some(setup), Box::new(files::read));
    Arc::get_mut(&mut c.shared).unwrap().source = Some(Source::Bash {
        bash,
        library: home.0.join("library"),
    });
    let program = |at: &str| {
        let (line, cursor) = split(at);
        let answer = c.ask_program(&line, cursor).recv_blocking().unwrap();
        let names: Vec<String> = answer.list.iter().map(|m| m.shown.clone()).collect();
        (names, answer)
    };
    let common = |a: &Answer| a.common.as_ref().map(|e| e.apply(&a.line));

    let (names, answer) = program("tool --s|");
    assert_eq!(names, ["--silent", "--size="]);
    assert_eq!(common(&answer).as_deref(), Some("tool --si"));
    // More letters go through the same words, and start nothing.
    let more = ask(&c, "tool --siz|");
    assert_eq!(common(&more).as_deref(), Some("tool --size="));
    assert_eq!(more.list[0].kind, Kind::Argument);
    assert!(ask(&c, "tool --x|").list.is_empty());

    let (names, answer) = program("tool --size=s|");
    assert_eq!(names, ["small"]);
    assert_eq!(common(&answer).as_deref(), Some("tool --size=small "));
    let (names, answer) = program("ls; env tool |");
    assert_eq!(names, ["--silent", "--size=", "start", "status"]);
    let taken = answer.take(1).unwrap().apply(&answer.line);
    assert_eq!(taken, "ls; env tool --size=", "an option, not a file");
    let taken = answer.take(2).unwrap().apply(&answer.line);
    assert_eq!(taken, "ls; env tool start ");

    // Files are ours to list, and what it offers is no more trusted.
    assert!(program("tool where |").0.is_empty());
    assert_eq!(program("tool odd |").0, ["it's"]);
    let (_, answer) = program("tool odd i|");
    assert_eq!(common(&answer).as_deref(), Some("tool odd it\\'s "));
    // It runs where the command would.
    let folder = home.0.canonicalize().unwrap().join("Documents");
    let names = program("cd Documents && tool here |").0;
    assert_eq!(names, [folder.to_string_lossy()]);
    // No question goes out with a word that a shell would work out.
    for at in [
        "tool $(touch x) |",
        "tool `id` |",
        "tool 'a b' |",
        "tool * |",
        "cd |",
        "tool \"|",
    ] {
        let (line, cursor) = split(at);
        let answer = c.ask_program(&line, cursor).recv_blocking();
        assert!(answer.is_ok_and(|a| a.list.is_empty()), "{at}");
        assert!(!ask(&c, at).can_ask, "{at}");
    }
    assert!(!home.0.join("x").exists());
    assert!(ask(&c, "tool -|").can_ask);

    // The next key ends it, with what it started.
    let slow = c.ask_program("tool slow ", 10);
    let pid = (0..100).find_map(|_| {
        std::thread::sleep(Duration::from_millis(20));
        fs::read_to_string(home.0.join("slow"))
            .ok()?
            .trim()
            .parse()
            .ok()
    });
    let pid: u32 = pid.expect("it started");
    let _ = ask(&c, "tool|");
    assert!(slow.recv_blocking().is_err());
    let gone = (0..100).any(|_| {
        std::thread::sleep(Duration::from_millis(20));
        !posture_base_core::process::is_alive(pid)
    });
    assert!(gone, "nothing is left behind");
}
