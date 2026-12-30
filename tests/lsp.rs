//! Drives `canon lsp` as an editor does, over its stdin and stdout.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

struct Editor {
    server: Child,
    said: BufReader<ChildStdout>,
    dir: PathBuf,
}

impl Editor {
    /// An editor on a package named `name`, its `src/` holding `files`.
    fn on(name: &str, files: &[(&str, &str)]) -> Editor {
        let root = env!("CARGO_MANIFEST_DIR");
        let dir = Path::new(root).join("target/lsp-tests").join(name);
        let _ = fs::remove_dir_all(&dir);
        let dir = dir.join("src");
        for (file, text) in files {
            let path = dir.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let mut server = Command::new(env!("CARGO_BIN_EXE_canon"))
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let said = BufReader::new(server.stdout.take().unwrap());
        Editor { server, said, dir }
    }

    fn uri(&self, file: &str) -> String {
        format!("file://{}", self.dir.join(file).display())
    }

    /// Sends one message and reads the one it brings back.
    fn send(&mut self, method: &str, params: &str) -> String {
        let id = if method.contains("/did") {
            ""
        } else {
            r#""id":1,"#
        };
        let message =
            format!(r#"{{"jsonrpc":"2.0",{id}"method":"{method}","params":{{{params}}}}}"#);
        let stdin = self.server.stdin.as_mut().unwrap();
        write!(stdin, "Content-Length: {}\r\n\r\n{message}", message.len()).unwrap();
        let mut head = String::new();
        self.said.read_line(&mut head).unwrap();
        let length = head.trim().strip_prefix("Content-Length: ").unwrap();
        let mut body = vec![0; length.parse::<usize>().unwrap() + 2];
        self.said.read_exact(&mut body).unwrap();
        String::from_utf8(body).unwrap()
    }

    /// Opens `file` as holding `text`, saved or not: what is wrong with it.
    fn open(&mut self, file: &str, text: &str) -> String {
        let uri = self.uri(file);
        let document = format!(r#""textDocument":{{"uri":"{uri}","text":{text:?}}}"#);
        self.send("textDocument/didOpen", &document)
    }

    /// Asks for `what` on the last letter of `before` in `text`, or behind
    /// it for the names to write there.
    fn ask(&mut self, what: &str, file: &str, text: &str, before: &str) -> String {
        let end = text.find(before).expect(before) + before.len();
        let line = text[..end].matches('\n').count();
        let character = text[..end].rsplit('\n').next().unwrap().len();
        let character = character - usize::from(what != "completion");
        let uri = self.uri(file);
        let place = format!(
            r#""textDocument":{{"uri":"{uri}"}},"position":{{"line":{line},"character":{character}}}"#
        );
        self.send(&format!("textDocument/{what}"), &place)
    }

    /// The names offered where `before` ends, in order.
    fn offered(&mut self, file: &str, text: &str, before: &str) -> Vec<String> {
        self.open(file, text);
        let said = self.ask("completion", file, text, before);
        let labels = said.split(r#"{"label":""#).skip(1);
        labels
            .map(|l| l.split('"').next().unwrap().to_string())
            .collect()
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

const PARCEL: &str = "Parcel = Name & Weight

Parcel -> Fee
  Fee = 5 when Weight(Parcel) <= 30
  Fee = 9 when Weight(Parcel) > 30

Size = Large | Small
Weight = Int

Weight -> Size | TooHeavy
  Size = Large when 10 < Weight <= 30
  Size = Small when Weight <= 10
  TooHeavy when Weight > 30
";

const MAIN: &str = r#"Label from tag

Name = Text

Run -> Nothing | Text ! Output
  ! new Output = old Output then "{Label("\"a\"\n")} {Fee(Parcel(Name = "b" & Weight = 3))}"
"#;

const TAG: &str = "Label = Text\n";

fn shop(name: &str) -> Editor {
    Editor::on(
        name,
        &[
            ("parcel.can", PARCEL),
            ("fee.can", "Fee = Int\n"),
            ("main.can", MAIN),
            ("tag/label.can", TAG),
        ],
    )
}

const NONE: &str = r#""diagnostics":[]"#;

#[test]
fn an_open_file_shows_what_canon_check_says() {
    let mut editor = shop("check");
    let fine = editor.open("main.can", MAIN);
    assert!(fine.contains(NONE), "{fine}");

    // What is written, not what is saved, and the words of the source.
    let wrong = editor.open("main.can", &MAIN.replace("Weight = 3", "Weight = \"c\""));
    assert!(
        wrong.contains("`Weight`") && !wrong.contains("String"),
        "{wrong}"
    );
    assert!(wrong.contains(r#""start":{"line":5,"#), "{wrong}");

    // Each declaration that does not read.
    let unread = editor.open(
        "tag/label.can",
        "Label = = Text\n\nOther = Text\n\nThird = )\n",
    );
    assert_eq!(unread.matches("expected").count(), 2, "{unread}");

    let loose = editor.open("tag/label.can", "Label   =   Text\n");
    assert!(loose.contains("not canonically formatted"), "{loose}");
}

/// A file that is no program is a part of one: `Name`, which the program's
/// own file declares, is known to it.
#[test]
fn a_part_of_a_program_is_checked_as_one() {
    let mut editor = shop("part");
    for (file, text) in [("parcel.can", PARCEL), ("tag/label.can", TAG)] {
        let said = editor.open(file, text);
        assert!(said.contains(NONE), "{file}: {said}");
    }
    let wrong = editor.open("parcel.can", &PARCEL.replace("Name &", "Nome &"));
    assert!(wrong.contains("`Nome`"), "{wrong}");
}

#[test]
fn the_files_of_the_prelude_and_of_a_dependency_are_left_alone() {
    let mut editor = shop("others");
    editor.dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("packages/canon/src");
    let map = fs::read_to_string(editor.dir.join("map.can")).unwrap();
    let said = editor.open("map.can", &map);
    assert!(said.contains(NONE), "{said}");
    let said = editor.open("ui@0.1.0/button.can", "Unit => Button {\n    \"b\"\n}\n");
    assert!(said.contains(NONE), "{said}");
}

#[test]
fn hover_shows_a_name_with_what_gives_it() {
    let mut editor = shop("hover");
    editor.open("main.can", MAIN);
    editor.open("parcel.can", PARCEL);
    let shown = [
        ("main.can", MAIN, "{Fee", r"Fee = Int\nParcel -> Fee\n```"),
        ("main.can", MAIN, "{Label", r"Label = Text\n"),
        ("main.can", MAIN, "! Output", r"Output"),
        ("parcel.can", PARCEL, "Parcel = Name", r"Name = Text\n"),
        (
            "parcel.can",
            PARCEL,
            "Size | TooHeavy",
            r"Weight -> Size | TooHeavy\n",
        ),
        ("parcel.can", PARCEL, "= Large", r"Size = Large | Small\n"),
        (
            "parcel.can",
            PARCEL,
            "Weight = Int",
            "`Int`: a whole number",
        ),
    ];
    for (file, text, at, expected) in shown {
        let said = editor.ask("hover", file, text, at);
        assert!(said.contains(expected), "{at}: {said}");
        assert!(!said.contains("=>"), "{at}: {said}");
    }
    let said = editor.ask("hover", "main.can", MAIN, "{Fee(Parcel(Name =");
    assert!(said.contains(r#""result":null"#), "{said}");
}

#[test]
fn a_definition_is_found_wherever_it_is() {
    let mut editor = shop("definition");
    editor.open("main.can", MAIN);
    editor.open("parcel.can", PARCEL);
    let found = [
        ("main.can", MAIN, "{Fee(Parcel", "/src/parcel.can", 0, 0),
        ("main.can", MAIN, "{Label", "/src/tag/label.can", 0, 0),
        ("parcel.can", PARCEL, "Parcel = Name", "/src/main.can", 2, 0),
        ("parcel.can", PARCEL, "  TooHeavy", "/src/parcel.can", 9, 17),
        (
            "parcel.can",
            PARCEL,
            "= Large | Small",
            "/src/parcel.can",
            6,
            15,
        ),
    ];
    for (file, text, at, path, line, character) in found {
        let said = editor.ask("definition", file, text, at);
        assert!(said.contains(&format!("{path}\"")), "{at}: {said}");
        let start = format!(r#""start":{{"line":{line},"character":{character}}}"#);
        assert!(said.contains(&start), "{at}: {said}");
    }
}

#[test]
fn a_binding_is_defined_in_the_wit_it_comes_from() {
    let bound = "../bindgen/wasi/clocks@0.3.3/monotonic-clock/main.can";
    let text = "GetResolution = Int\nMonotonicClock = Nothing\n\nMonotonicClock -> GetResolution\n  \"get-resolution\"\n";
    let wit = include_str!("fixtures/wit/monotonic-clock.wit");
    let files = [(bound, text), ("../wit/monotonic-clock.wit", wit)];
    let mut editor = Editor::on("binding", &files);
    editor.open(bound, text);
    let said = editor.ask("definition", bound, text, "-> GetResolution");
    assert!(said.contains("/wit/monotonic-clock.wit\""), "{said}");
    let line = wit.lines().position(|l| l.contains("get-resolution: func"));
    let start = format!(r#""start":{{"line":{},"#, line.unwrap());
    assert!(said.contains(&start), "{said}");
}

#[test]
fn completion_offers_first_what_a_name_is_taken_from() {
    let mut editor = shop("completion");
    // The declaration under the cursor does not read yet.
    let text = PARCEL.replace("Fee = 5 when Weight(Parcel) <= 30", "Fee = Weight(");
    let names = editor.offered("parcel.can", &text, "Fee = Weight(");
    assert_eq!(names[..2], ["Int", "Parcel"], "{names:?}");
    // Every other name follows: the package's, its cases, the prelude's, the world's.
    for name in ["Name", "Output", "Small", "Sorted", "Text"] {
        assert!(names.iter().any(|n| n == name), "{name}: {names:?}");
    }
    assert!(!names.iter().any(|n| n == "String"), "{names:?}");

    let names = editor.offered("main.can", MAIN, "{Fee(");
    assert_eq!(names[..2], ["Int", "Parcel"], "{names:?}");
    let names = editor.offered("main.can", MAIN, "{Fee(Parcel(");
    assert_eq!(names[..2], ["Name", "Weight"], "{names:?}");
    // Nothing goes in a text.
    let names = editor.offered("main.can", MAIN, "old Output then \"");
    assert!(names.is_empty(), "{names:?}");
}

#[test]
fn formatting_writes_the_canonical_form() {
    let mut editor = shop("formatting");
    let loose = "Second  =  Int\n\nFirst = Text\n";
    editor.open("tag/label.can", loose);
    let said = editor.ask("formatting", "tag/label.can", loose, "Second");
    assert!(
        said.contains(r#""newText":"First = Text\nSecond = Int\n""#),
        "{said}"
    );
}
